/**
 * Files to and from the PC. The WebSocket hands out a ticket per file; the bytes go over HTTP
 * (src-tauri/src/files.rs).
 */

import type { ServerMessage } from "../ws";

export interface CopiedFile {
  name: string;
  size: number;
  url: string;
}

export type TransferState =
  | { kind: "idle" }
  | { kind: "sending"; name: string; index: number; count: number; progress: number }
  | { kind: "sent"; names: string[]; failed: number }
  | { kind: "asking" }
  | { kind: "copied"; files: CopiedFile[]; skipped: number }
  | { kind: "failed"; text: string };

export interface TransferDeps {
  send(msg: object): void;
  /** The PC being controlled. */
  host(): string;
  /** Sends one file; rejects if it doesn't arrive. */
  upload(url: string, file: File, onProgress: (fraction: number) => void): Promise<void>;
  changed(state: TransferState): void;
}

/** The PC answers at once unless it has gone or runs an older version. */
const ANSWER_TIMEOUT_MS = 6000;

export class Transfer {
  private readonly deps: TransferDeps;
  private files: File[] = [];
  private busy = false;
  private failed = 0;
  private timer: ReturnType<typeof setTimeout> | undefined;

  constructor(deps: TransferDeps) {
    this.deps = deps;
  }

  sendFiles(files: File[]) {
    if (this.busy || files.length === 0) return;
    this.busy = true;
    this.files = files;
    this.failed = 0;
    this.deps.changed({ kind: "sending", name: files[0].name, index: 0, count: files.length, progress: 0 });
    this.deps.send({ type: "send_files", names: files.map((f) => f.name) });
    this.expectAnswer();
  }

  askForCopied() {
    if (this.busy) return;
    this.busy = true;
    this.deps.changed({ kind: "asking" });
    this.deps.send({ type: "get_copied_files" });
    this.expectAnswer();
  }

  /** The connection dropped: nothing further will be answered. */
  reset() {
    if (this.busy) this.fail("The connection was lost. Try again.");
  }

  onMessage(msg: ServerMessage) {
    if (!this.busy) return;
    if (msg.type === "upload_ready") {
      clearTimeout(this.timer);
      void this.uploadAll(`http://${this.deps.host()}:${msg.port}/api/files/`, msg.tickets);
    } else if (msg.type === "files_saved") {
      this.finish(
        msg.names.length > 0
          ? { kind: "sent", names: msg.names, failed: this.failed }
          : { kind: "failed", text: "Nothing arrived on the PC. Is its disk full?" },
      );
    } else if (msg.type === "copied_files") {
      const base = `http://${this.deps.host()}:${msg.port}/api/files/`;
      const files = msg.files.map(({ name, size, ticket }) => ({ name, size, url: base + ticket }));
      this.finish({ kind: "copied", files, skipped: msg.skipped });
    }
  }

  private async uploadAll(base: string, tickets: string[]) {
    const { files } = this;
    const sent: string[] = [];
    for (const [index, ticket] of tickets.entries()) {
      const file = files[index];
      const progress = (fraction: number) => {
        if (this.files !== files || !this.busy) return;
        this.deps.changed({ kind: "sending", name: file.name, index, count: files.length, progress: fraction });
      };
      progress(0);
      try {
        await this.deps.upload(base + ticket, file, progress);
        sent.push(ticket);
      } catch {
        // Carry on with the rest; the result says how many are missing.
      }
      if (this.files !== files || !this.busy) return; // given up meanwhile
    }
    this.failed = files.length - sent.length;
    this.deps.send({ type: "files_sent", tickets: sent });
    this.expectAnswer();
  }

  private expectAnswer() {
    clearTimeout(this.timer);
    this.timer = setTimeout(() => this.fail("The PC didn't answer. Is MouseRemote up to date there?"), ANSWER_TIMEOUT_MS);
  }

  private fail(text: string) {
    this.finish({ kind: "failed", text });
  }

  private finish(state: TransferState) {
    clearTimeout(this.timer);
    this.busy = false;
    this.files = [];
    this.deps.changed(state);
  }
}

/** Upload with progress, which fetch can't report. */
export function uploadFile(url: string, file: File, onProgress: (fraction: number) => void): Promise<void> {
  return new Promise((resolve, reject) => {
    const request = new XMLHttpRequest();
    request.open("POST", url);
    request.upload.onprogress = (e) => onProgress(e.total > 0 ? e.loaded / e.total : 0);
    request.onload = () => (request.status < 300 ? resolve() : reject(new Error(String(request.status))));
    request.onerror = () => reject(new Error("network"));
    request.send(file);
  });
}

export function formatSize(bytes: number): string {
  const units = ["KB", "MB", "GB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  return `${value < 10 ? Math.max(0.1, value).toFixed(1) : Math.round(value)} ${units[unit]}`;
}
