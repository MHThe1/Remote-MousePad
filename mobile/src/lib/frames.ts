/** Binary screen frames from the PC: [kind: u8][stream id: u32 big-endian][JPEG bytes]. */

export const FRAME_KIND_JPEG = 1;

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
