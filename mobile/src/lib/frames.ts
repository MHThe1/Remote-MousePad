/** Binary messages from the PC. The first byte says which kind; numbers are big-endian. */

/** Screen frame: [kind: u8][stream id: u32][JPEG bytes]. */
export const FRAME_KIND_JPEG = 1;
/** Pointer image: [kind: u8][shape id: u32][width, height, hotspot x, hotspot y: u16][RGBA]. */
export const FRAME_KIND_CURSOR = 2;

export interface Frame {
  streamId: number;
  jpeg: Uint8Array<ArrayBuffer>;
}

const HEADER_BYTES = 5;

export function parseFrame(data: ArrayBuffer): Frame | null {
  if (data.byteLength <= HEADER_BYTES) return null;
  const view = new DataView(data);
  if (view.getUint8(0) !== FRAME_KIND_JPEG) return null;
  return {
    streamId: view.getUint32(1), // big-endian by default
    jpeg: new Uint8Array(data, HEADER_BYTES),
  };
}

export interface CursorShape {
  id: number;
  width: number;
  height: number;
  /** The pixel that points at things (the arrow's tip). */
  hotX: number;
  hotY: number;
  rgba: Uint8ClampedArray<ArrayBuffer>;
}

const CURSOR_HEADER_BYTES = 13;

export function parseCursorShape(data: ArrayBuffer): CursorShape | null {
  if (data.byteLength <= CURSOR_HEADER_BYTES) return null;
  const view = new DataView(data);
  if (view.getUint8(0) !== FRAME_KIND_CURSOR) return null;
  const width = view.getUint16(5);
  const height = view.getUint16(7);
  if (data.byteLength !== CURSOR_HEADER_BYTES + width * height * 4) return null;
  return {
    id: view.getUint32(1),
    width,
    height,
    hotX: view.getUint16(9),
    hotY: view.getUint16(11),
    rgba: new Uint8ClampedArray(data, CURSOR_HEADER_BYTES),
  };
}
