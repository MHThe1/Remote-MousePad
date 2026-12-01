/** Pairing key handling for the phone: read it from the QR link, remember it, send it. */

const KEY_STORAGE = "mr_pairing_key";
const WS_PORT = 9001;

/** The desktop QR code links to `http://<pc>:9000/#k=<key>`. */
export function keyFromHash(hash: string): string | null {
  const key = new URLSearchParams(hash.replace(/^#/, "")).get("k");
  return key ? key : null;
}

/** Add the pairing key to a ws:// or wss:// server address; null if the address is invalid. */
export function buildWsUrl(serverUrl: string, key: string): string | null {
  let url: URL;
  try {
    url = new URL(serverUrl.trim());
  } catch {
    return null;
  }
  if (url.protocol !== "ws:" && url.protocol !== "wss:") return null;
  url.searchParams.set("key", key.trim());
  return url.toString();
}

export function loadKey(): string | null {
  try {
    return localStorage.getItem(KEY_STORAGE);
  } catch {
    return null; // storage unavailable (private mode)
  }
}

export function saveKey(key: string): void {
  try {
    localStorage.setItem(KEY_STORAGE, key);
  } catch {
    // storage unavailable (private mode): the key only lasts for this page load
  }
}

/** Take the key from the QR link, remember it, and remove it from the address bar. */
export function takeKeyFromLocation(): string | null {
  const key = keyFromHash(window.location.hash);
  if (key) {
    saveKey(key);
    history.replaceState(null, "", window.location.pathname + window.location.search);
  }
  return key;
}

/** The page is served by the PC itself, so the WebSocket server is on the same host. */
export function defaultServerUrl(): string {
  return `ws://${window.location.hostname}:${WS_PORT}`;
}
