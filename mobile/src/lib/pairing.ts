/** Pairing key handling for the phone: read it from the QR link, remember it, send it. */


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

/** Page address that carries the key, e.g. "/?k=a1b2-c3d4". */
export function pageUrlWithKey(pathname: string, key: string): string {
  return `${pathname}?k=${encodeURIComponent(key)}`;
}

/**
 * Keep the key in the address bar as `?k=`. A home screen icon saves the address, and on
 * iPhones the home screen app gets its own storage, so this is how it stays paired.
 */
export function showKeyInAddress(key: string): void {
  history.replaceState(null, "", pageUrlWithKey(window.location.pathname, key));
}
