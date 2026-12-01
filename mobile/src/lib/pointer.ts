import type { Settings } from "./settings";

/** Acceleration factor range: precise at 0.6× for slow moves, up to 2.5× for fast flicks. */
const MIN_FACTOR = 0.6;
const MAX_FACTOR = 2.5;

/**
 * How far the cursor moves per pixel of finger movement.
 * @param speedPxPerMs finger speed in CSS pixels per millisecond (~1 is a normal swipe)
 */
export function pointerGain(
  speedPxPerMs: number,
  settings: Pick<Settings, "pointerSpeed" | "acceleration">,
): number {
  if (!settings.acceleration) return settings.pointerSpeed;
  const v = Number.isFinite(speedPxPerMs) ? Math.max(0, speedPxPerMs) : speedPxPerMs > 0 ? Infinity : 0;
  const factor = Math.min(MAX_FACTOR, Math.max(MIN_FACTOR, MIN_FACTOR + 0.4 * v));
  return settings.pointerSpeed * factor;
}
