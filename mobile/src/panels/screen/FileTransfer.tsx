import { useSyncExternalStore } from "react";
import { ClipboardCopy, Download, Upload } from "lucide-react";
import { ws } from "../../ws";
import { hapticTap } from "../../haptics";
import { formatSize, Transfer, uploadFile, type TransferState } from "../../lib/transfer";

/* Lives outside the component, so files keep going while the sheet or the tab is closed. */
let state: TransferState = { kind: "idle" };
const listeners = new Set<() => void>();
const transfer = new Transfer({
  send: (msg) => ws.send(msg),
  host: () => ws.host,
  upload: uploadFile,
  changed: (next) => {
    state = next;
    listeners.forEach((l) => l());
  },
});
ws.addMessageHandler((msg) => transfer.onMessage(msg));
ws.addStatusHandler((status) => {
  if (status !== "connected") transfer.reset();
});
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
};

function Status({ state }: { state: TransferState }) {
  switch (state.kind) {
    case "idle":
      return <p className="settings-hint">To fetch files, copy them on the PC first (Ctrl+C).</p>;
    case "sending":
      return (
        <div className="transfer-progress">
          <span className="settings-hint">
            Sending {state.name}{state.count > 1 && ` (${state.index + 1} of ${state.count})`}
          </span>
          <progress value={state.progress} max={1} />
        </div>
      );
    case "sent":
      return (
        <p className="settings-hint">
          {state.names.length === 1 ? `${state.names[0]} is` : `${state.names.length} files are`} in the PC's
          Downloads folder and ready to paste.
          {state.failed > 0 && ` ${state.failed} didn't arrive.`}
        </p>
      );
    case "asking":
      return <p className="settings-hint">Asking the PC…</p>;
    case "failed":
      return <p className="settings-hint transfer-error">{state.text}</p>;
    case "copied":
      return (
        <>
          {state.files.length > 0 && (
            <ul className="transfer-files">
              {state.files.map((f) => (
                <li key={f.url}>
                  <a href={f.url} download={f.name} onClick={hapticTap}>
                    <Download size={16} />
                    <span className="transfer-name">{f.name}</span>
                    <span className="settings-hint">{formatSize(f.size)}</span>
                  </a>
                </li>
              ))}
            </ul>
          )}
          {state.files.length === 0 && state.skipped === 0 && (
            <p className="settings-hint">No files are copied on the PC. Select some there, press Copy, and try again.</p>
          )}
          {state.skipped > 0 && <p className="settings-hint">Folders can't be fetched. Zip them on the PC first.</p>}
        </>
      );
  }
}

/** Send files to the PC, and fetch the ones copied there. */
export default function FileTransfer() {
  const current = useSyncExternalStore(subscribe, () => state);
  const busy = current.kind === "sending" || current.kind === "asking";
  return (
    <>
      <div className="transfer-actions">
        <label className={`keybar-key ${busy ? "disabled" : ""}`}>
          <Upload size={16} /> Send files to PC
          <input id="transfer-pick" type="file" multiple disabled={busy} onChange={(e) => {
            hapticTap();
            transfer.sendFiles([...(e.target.files ?? [])]);
            e.target.value = ""; // so that picking the same file again works
          }} />
        </label>
        <button id="transfer-get" className="keybar-key" disabled={busy}
          onClick={() => { hapticTap(); transfer.askForCopied(); }}>
          <ClipboardCopy size={16} /> Get copied files
        </button>
      </div>
      <div id="transfer-status" role="status"><Status state={current} /></div>
    </>
  );
}
