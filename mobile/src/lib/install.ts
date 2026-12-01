/** "Add to Home Screen" tip: which phone this is, and whether to show the tip. */

export type InstallPlatform = "ios" | "android";

const DISMISSED_KEY = "mr_install_hint_dismissed";

/** iPads in desktop mode report a Mac user agent; touch support tells them apart. */
export function installPlatform(userAgent: string, maxTouchPoints: number): InstallPlatform | null {
  if (/iPhone|iPad|iPod/.test(userAgent)) return "ios";
  if (/Macintosh/.test(userAgent) && maxTouchPoints > 1) return "ios";
  if (/Android/.test(userAgent)) return "android";
  return null;
}

export function shouldShowInstallHint(s: {
  platform: InstallPlatform | null;
  standalone: boolean;
  dismissed: boolean;
}): boolean {
  return s.platform !== null && !s.standalone && !s.dismissed;
}

/** True when opened from the home screen rather than in a browser tab. */
export function isStandalone(): boolean {
  return (
    window.matchMedia?.("(display-mode: standalone)").matches ||
    (navigator as Navigator & { standalone?: boolean }).standalone === true
  );
}

export function isHintDismissed(): boolean {
  try {
    return localStorage.getItem(DISMISSED_KEY) === "1";
  } catch {
    return false;
  }
}

export function dismissHint(): void {
  try {
    localStorage.setItem(DISMISSED_KEY, "1");
  } catch {
    // storage unavailable: the tip comes back next time
  }
}
