/** Finding MouseRemote PCs on the Wi-Fi and deciding which one to connect to. */

const DEFAULT_WS_PORT = 9001;
const HTTP_PORT = 9000;
const SAVED_PC_KEY = "mr_pc";

/** A PC to connect to. `name` is known once the PC has answered /api/hello. */
export interface PcTarget {
  host: string;
  wsPort: number;
  key: string;
  name?: string;
}

export type FoundPc = PcTarget & { name: string };

/** Parse a PC's /api/hello answer; null if it isn't a MouseRemote PC. */
export function parseHello(json: unknown, host: string): FoundPc | null {
  if (json === null || typeof json !== "object") return null;
  const r = json as Record<string, unknown>;
  if (r.app !== "MouseRemote" || typeof r.key !== "string" || typeof r.name !== "string") return null;
  const wsPort = typeof r.ws_port === "number" ? r.ws_port : DEFAULT_WS_PORT;
  return { host, name: r.name, wsPort, key: r.key };
}

/**
 * Addresses to check: every host in the page's /24 network, the page's own PC first.
 * If the page wasn't opened by IPv4 address, only its own host.
 */
export function subnetHosts(hostname: string): string[] {
  const m = hostname.match(/^(\d{1,3}\.\d{1,3}\.\d{1,3})\.(\d{1,3})$/);
  if (!m) return [hostname];
  const others = Array.from({ length: 254 }, (_, i) => `${m[1]}.${i + 1}`).filter((h) => h !== hostname);
  return [hostname, ...others];
}

/** Ask every host for /api/hello, a few at a time; hosts that don't answer are skipped. */
export async function scanForPcs(
  hosts: string[],
  fetchHello: (host: string) => Promise<unknown>,
  { concurrency, onFound }: { concurrency: number; onFound?: (pc: FoundPc) => void },
): Promise<FoundPc[]> {
  const found: FoundPc[] = [];
  let next = 0;
  const worker = async () => {
    while (next < hosts.length) {
      const host = hosts[next++];
      try {
        const pc = parseHello(await fetchHello(host), host);
        if (pc) {
          found.push(pc);
          onFound?.(pc);
        }
      } catch {
        // nothing there, or not reachable in time
      }
    }
  };
  await Promise.all(Array.from({ length: Math.min(concurrency, hosts.length) }, worker));
  return found.sort((a, b) => a.name.localeCompare(b.name));
}

/**
 * Which PC to connect to when the remote opens: a fresh QR scan, else the PC used last time,
 * else the key in a home screen icon's address. Null means: ask the PC that served the page.
 */
export function chooseStartTarget(s: {
  hashKey: string | null;
  queryKey: string | null;
  saved: PcTarget | null;
  servingHost: string;
}): PcTarget | null {
  if (s.hashKey) return { host: s.servingHost, wsPort: DEFAULT_WS_PORT, key: s.hashKey };
  if (s.saved) return s.saved;
  if (s.queryKey) return { host: s.servingHost, wsPort: DEFAULT_WS_PORT, key: s.queryKey };
  return null;
}

/* ── Browser helpers (not unit tested: they need fetch / localStorage) ── */

/** Fetch a PC's /api/hello, giving up after `timeoutMs`. */
export async function fetchHello(host: string, timeoutMs = 1500): Promise<unknown> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeoutMs);
  try {
    const r = await fetch(`http://${host}:${HTTP_PORT}/api/hello`, { signal: controller.signal, cache: "no-store" });
    return r.ok ? await r.json() : null;
  } finally {
    clearTimeout(timer);
  }
}

/** Ask the PC that served this page for its name and key (pairing needs no confirmation). */
export async function helloFromServingPc(): Promise<FoundPc | null> {
  try {
    const r = await fetch("/api/hello", { cache: "no-store" });
    return r.ok ? parseHello(await r.json(), window.location.hostname) : null;
  } catch {
    return null;
  }
}

export function wsAddress(pc: PcTarget): string {
  return `ws://${pc.host}:${pc.wsPort}`;
}

export function loadSavedPc(): PcTarget | null {
  try {
    const raw = JSON.parse(localStorage.getItem(SAVED_PC_KEY) ?? "null");
    return raw && typeof raw.host === "string" && typeof raw.key === "string" && typeof raw.wsPort === "number"
      ? raw
      : null;
  } catch {
    return null;
  }
}

export function savePc(pc: PcTarget): void {
  try {
    localStorage.setItem(SAVED_PC_KEY, JSON.stringify(pc));
  } catch {
    // storage unavailable: pair again next time (automatic)
  }
}
