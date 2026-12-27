/**
 * Plays the PC's sound. It arrives in pieces of about 10 ms; each is scheduled right after the
 * one before, a little in the future so that Wi-Fi delays don't leave gaps.
 */

/** Sound message: [kind: u8][i16 little-endian, left and right alternating, 48 kHz]. */
export const FRAME_KIND_SOUND = 3;
const RATE = 48000;

const MIN_DELAY_S = 0.06;
const MAX_DELAY_S = 0.24;
const STEP_S = 0.04;
/** Sound further behind than this (on top of the delay) is skipped to catch up. */
const MAX_LAG_S = 0.12;
/** Gaps longer than this mean the PC was silent, not that the network was late. */
const SILENCE_S = 0.4;
/** After this long without a gap, try a shorter delay again. */
const CALM_S = 30;

/** Decides when each piece plays. Times are in seconds on the audio clock. */
export class SoundSchedule {
  private next = 0;
  private delay = MIN_DELAY_S;
  private lastGap = 0;

  /** When to play a piece that arrives now, or null to skip it. */
  place(now: number, duration: number): number | null {
    if (this.next < now) {
      const late = now - this.next;
      if (this.next > 0 && late < SILENCE_S) this.delay = Math.min(MAX_DELAY_S, this.delay + STEP_S);
      else if (now - this.lastGap > CALM_S) this.delay = Math.max(MIN_DELAY_S, this.delay - STEP_S);
      this.lastGap = now;
      this.next = now + this.delay;
    } else if (this.next - now > this.delay + MAX_LAG_S) {
      return null;
    }
    const at = this.next;
    this.next += duration;
    return at;
  }
}

/** Splits a sound message into left and right samples from -1 to 1; null if it isn't one. */
export function parseSound(data: ArrayBuffer): [Float32Array<ArrayBuffer>, Float32Array<ArrayBuffer>] | null {
  if (data.byteLength < 5 || new Uint8Array(data)[0] !== FRAME_KIND_SOUND) return null;
  const view = new DataView(data, 1);
  const frames = Math.floor(view.byteLength / 4);
  const left = new Float32Array(frames);
  const right = new Float32Array(frames);
  for (let i = 0; i < frames; i++) {
    left[i] = view.getInt16(i * 4, true) / 32768;
    right[i] = view.getInt16(i * 4 + 2, true) / 32768;
  }
  return [left, right];
}

export class PcSound {
  private context: AudioContext | null = null;
  private schedule = new SoundSchedule();

  /** Browsers only allow sound after a touch, so call this from one. Safe to repeat. */
  unlock() {
    try {
      this.context ??= new AudioContext({ sampleRate: RATE, latencyHint: "interactive" });
      if (this.context.state !== "running") void this.context.resume().catch(() => {});
    } catch {
      // No sound on this phone.
    }
  }

  /** Returns false if the message isn't sound. */
  play(data: ArrayBuffer): boolean {
    const channels = parseSound(data);
    if (!channels) return false;
    const { context } = this;
    if (context?.state !== "running") return true;
    const at = this.schedule.place(context.currentTime, channels[0].length / RATE);
    if (at === null) return true;
    const buffer = context.createBuffer(2, channels[0].length, RATE);
    buffer.copyToChannel(channels[0], 0);
    buffer.copyToChannel(channels[1], 1);
    const source = context.createBufferSource();
    source.buffer = buffer;
    source.connect(context.destination);
    source.start(at);
    return true;
  }

  close() {
    void this.context?.close().catch(() => {});
    this.context = null;
    this.schedule = new SoundSchedule();
  }
}
