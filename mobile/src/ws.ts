export type ConnStatus = "connecting" | "connected" | "unauthorized";

/** Server close code: the pairing key is missing, wrong, or was reset on the PC. */
export const CLOSE_UNAUTHORIZED = 4001;
const RECONNECT_DELAY_MS = 2000;
const OPEN = 1; // WebSocket.OPEN

export type SocketLike = Pick<
  WebSocket,
  "readyState" | "binaryType" | "send" | "close" | "onopen" | "onclose" | "onmessage" | "onerror"
>;

export interface MonitorInfo {
  index: number;
  name: string;
  width: number;
  height: number;
  is_primary: boolean;
}

export interface WindowInfo {
  id: number;
  title: string;
}

export type ServerMessage =
  | { type: "monitors_list"; monitors: MonitorInfo[] }
  | {
      type: "screen_info";
      /** Matches the id in each binary frame header; frame acks echo it back. */
      stream_id: number;
      width: number;
      height: number;
      monitor_index: number;
      monitor_name: string;
      monitor_count: number;
    }
  | { type: "windows_list"; windows: WindowInfo[] }
  | { type: "clipboard_text"; text: string };

type MessageHandler = (msg: ServerMessage) => void;
/** Binary messages (screen frames), see lib/frames.ts. */
type BinaryHandler = (data: ArrayBuffer) => void;
type StatusHandler = (status: ConnStatus, previous: ConnStatus) => void;

export class WSClient {
  private ws: SocketLike | null = null;
  private url = "";
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private handlers: Set<MessageHandler> = new Set();
  private binaryHandlers: Set<BinaryHandler> = new Set();
  private _status: ConnStatus = "connecting";
  private onStatusChange: StatusHandler | null = null;
  private readonly createSocket: (url: string) => SocketLike;

  constructor(createSocket: (url: string) => SocketLike = (url) => new WebSocket(url)) {
    this.createSocket = createSocket;
  }

  get status(): ConnStatus {
    return this._status;
  }

  get connected(): boolean {
    return this._status === "connected";
  }

  connect(url: string) {
    this.url = url;
    this.setStatus("connecting");
    this.open();
  }

  /** Skip the wait before the next retry (e.g. the phone woke up or rejoined Wi-Fi). */
  reconnectNow() {
    if (!this.reconnectTimer) return;
    this.clearTimer();
    this.open();
  }

  send(msg: object) {
    if (this.ws && this.ws.readyState === OPEN) {
      this.ws.send(JSON.stringify(msg));
    }
  }

  addMessageHandler(handler: MessageHandler) {
    this.handlers.add(handler);
    return () => {
      this.handlers.delete(handler);
    };
  }

  addBinaryHandler(handler: BinaryHandler) {
    this.binaryHandlers.add(handler);
    return () => {
      this.binaryHandlers.delete(handler);
    };
  }

  /** Called only when the status actually changes, never on repeated failed retries. */
  setStatusChangeHandler(fn: StatusHandler) {
    this.onStatusChange = fn;
  }

  disconnect() {
    this.clearTimer();
    this.detach();
    this._status = "connecting";
  }

  private open() {
    this.detach();
    const socket = this.createSocket(this.url);
    socket.binaryType = "arraybuffer";
    this.ws = socket;

    socket.onopen = () => {
      this.clearTimer();
      this.setStatus("connected");
    };

    socket.onmessage = (e) => {
      if (e.data instanceof ArrayBuffer) {
        const data = e.data;
        this.binaryHandlers.forEach((h) => h(data));
        return;
      }
      let msg: ServerMessage;
      try {
        msg = JSON.parse(e.data);
      } catch {
        return; // not JSON; ignore
      }
      this.handlers.forEach((h) => h(msg));
    };

    socket.onclose = (e) => {
      if (this.ws !== socket) return;
      this.ws = null;
      if (e.code === CLOSE_UNAUTHORIZED) {
        this.setStatus("unauthorized");
        return;
      }
      this.setStatus("connecting");
      this.reconnectTimer = setTimeout(() => {
        this.reconnectTimer = null;
        this.open();
      }, RECONNECT_DELAY_MS);
    };

    socket.onerror = () => {
      // A close event always follows an error; reconnecting is handled there.
    };
  }

  private detach() {
    const socket = this.ws;
    if (!socket) return;
    socket.onopen = null;
    socket.onclose = null;
    socket.onmessage = null;
    socket.onerror = null;
    socket.close();
    this.ws = null;
  }

  private clearTimer() {
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
  }

  private setStatus(status: ConnStatus) {
    if (status === this._status) return;
    const previous = this._status;
    this._status = status;
    this.onStatusChange?.(status, previous);
  }
}

export const ws = new WSClient();

// Phones suspend pages in the background; retry as soon as the page or network comes back.
if (typeof document !== "undefined") {
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible") ws.reconnectNow();
  });
  window.addEventListener("online", () => ws.reconnectNow());
}
