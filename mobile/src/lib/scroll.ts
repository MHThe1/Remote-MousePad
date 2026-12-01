/** Wheel units: 120 = one notch of a physical mouse wheel. Positive dy scrolls down. */
export const WHEEL_NOTCH = 120;
/** Two-finger scroll speed: wheel units per CSS pixel of finger movement (30px ≈ 1 notch). */
export const SCROLL_UNITS_PER_PX = 4;
/** Scroll buttons move 3 notches per tap. */
const BUTTON_NOTCHES = 3;

/**
 * Turns fractional movement into whole units to send, carrying the leftover fraction to the
 * next call so slow, small movements still add up instead of rounding away to zero.
 */
export class Accumulator {
  private rest = 0;

  take(value: number): number {
    this.rest += value;
    // The epsilon absorbs float noise such as 0.9 * 10 summing to 8.999999999.
    const whole = Math.trunc(this.rest + Math.sign(this.rest) * 1e-9);
    if (whole === 0) return 0; // also turns Math.trunc's -0 into 0
    this.rest -= whole;
    return whole;
  }

  reset(): void {
    this.rest = 0;
  }
}

export function scrollButtonDelta(direction: "up" | "down"): number {
  return (direction === "down" ? 1 : -1) * BUTTON_NOTCHES * WHEEL_NOTCH;
}

/**
 * Wheel units for a two-finger move. Natural scrolling (the default): content follows the
 * fingers, so moving them up scrolls down. `speed` multiplies the result.
 */
export function twoFingerScrollUnits(
  prevY: number,
  currY: number,
  { speed = 1, natural = true }: { speed?: number; natural?: boolean } = {},
): number {
  return (prevY - currY) * SCROLL_UNITS_PER_PX * speed * (natural ? 1 : -1);
}
