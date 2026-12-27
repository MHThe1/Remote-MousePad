export type ConnStatus = "connecting" | "connected" | "unauthorized";

/** Server close code: the pairing key is missing, wrong, or was reset on the PC. */
export const CLOSE_UNAUTHORIZED = 4001;
const RECONNECT_DELAY_MS = 2000;
/**
 * The PC sends something at least every 3 seconds (HEARTBEAT_INTERVAL in ws_server.rs). Quiet for
 * this long, it's gone: asleep, crashed or off the network, none of which closes the connection.
 */
const SILENCE_MS = 8000;
/** After the phone itself slept, the connection has this long to show it survived. */
const WAKE_MS = 4000;
/** Give up on an attempt to connect that gets no answer at all. */
const CONNECT_TIMEOUT_MS = 8000;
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
  /** Sent every few seconds, so that silence means the PC is gone. */
  | { type: "alive" }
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
  /** Windows is hiding its screen from us: the lock screen or an admin prompt. */
  | { type: "screen_blocked"; stream_id: number; blocked: boolean }
  /** The streamed monitor was unplugged or changed resolution: start a new stream. */
  | { type: "stream_ended"; stream_id: number }
  /** Live video (lib/liveVideo.ts): the PC's reply to our offer, or that it has none to give. */
  | { type: "video_answer"; stream_id: number; sdp: string }
  | { type: "video_failed"; stream_id: number }
  /** The PC's pointer, in pixels of the streamed monitor. `shape` is the id of a pointer image. */
  | { type: "cursor"; x: number; y: number; visible: boolean; shape: number }
  /** File transfer (lib/transfer.ts): tickets for sending, what was saved, and what can be fetched. */
  | { type: "upload_ready"; port: number; tickets: string[] }
  | { type: "files_saved"; names: string[] }
  | { type: "copied_files"; port: number; skipped: number; files: { name: string; size: number; ticket: string }[] }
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
  private watchdog: ReturnType<typeof setTimeout> | null = null;
  /** This PC says when it's alive (older versions don't), so its silence means something. */
  private expectsLife = false;
  private handlers: Set<MessageHandler> = new Set();
  private binaryHandlers: Set<BinaryHandler> = new Set();
  private _status: ConnStatus = "connecting";
  private onStatusChange: StatusHandler | null = null;
  private statusHandlers: Set<StatusHandler> = new Set();
  private readonly createSocket: (url: string) => SocketLike;

  constructor(createSocket: (url: string) => SocketLike = (url) => new WebSocket(url)) {
    this.createSocket = createSocket;
  }

  get status(): ConnStatus {
    return this._status;
  }

  /** The PC's address, without port. */
  get host(): string {
    return this.url ? new URL(this.url).hostname : "";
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
    if (this.connected && this.expectsLife) this.expectWithin(WAKE_MS);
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

  /** For panels that must react to reconnecting. Returns a function that removes the handler. */
  addStatusHandler(handler: StatusHandler) {
    this.statusHandlers.add(handler);
    return () => {
      this.statusHandlers.delete(handler);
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
    this.expectsLife = false;
    this.expectWithin(CONNECT_TIMEOUT_MS);

    socket.onopen = () => {
      this.clearTimer();
      this.stopWatchdog();
      this.setStatus("connected");
    };

    socket.onmessage = (e) => {
      if (this.expectsLife) this.expectWithin(SILENCE_MS);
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
      if (msg.type === "alive") {
        this.expectsLife = true;
        this.expectWithin(SILENCE_MS);
        return;
      }
      this.handlers.forEach((h) => h(msg));
    };

    socket.onclose = (e) => {
      if (this.ws !== socket) return;
      this.ws = null;
      this.stopWatchdog();
      if (e.code === CLOSE_UNAUTHORIZED) {
        this.setStatus("unauthorized");
        return;
      }
      this.setStatus("connecting");
      this.openLater();
    };

    socket.onerror = () => {
      // A close event always follows an error; reconnecting is handled there.
    };
  }

  private openLater() {
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      this.open();
    }, RECONNECT_DELAY_MS);
  }

  /** Treat the connection as lost unless something arrives (or it opens) within `ms`. */
  private expectWithin(ms: number) {
    this.stopWatchdog();
    const due = Date.now() + ms;
    this.watchdog = setTimeout(() => {
      this.watchdog = null;
      // Far too late means the phone slept, so what the PC sent meanwhile is only now coming in.
      if (Date.now() - due > 2000) return this.expectWithin(WAKE_MS);
      const wasConnected = this.connected;
      this.detach();
      this.setStatus("connecting");
      if (wasConnected) this.open();
      else this.openLater();
    }, ms);
  }

  private stopWatchdog() {
    if (this.watchdog) clearTimeout(this.watchdog);
    this.watchdog = null;
  }

  private detach() {
    this.stopWatchdog();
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
    this.statusHandlers.forEach((h) => h(status, previous));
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
