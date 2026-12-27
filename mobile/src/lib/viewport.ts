/**
 * Zoom and pan of the PC's screen inside the box it is shown in. At zoom 1 the whole screen fits.
 * Offsets are CSS pixels from the box's top-left corner; "content" is the PC monitor in PC pixels.
 */

export interface Size { w: number; h: number }
export interface Point { x: number; y: number }
/** `x`, `y`: where the content's top-left corner sits in the box. */
export interface View { zoom: number; x: number; y: number }

const MIN_MAX_ZOOM = 8;
/** Always allow zooming in to at least this many CSS pixels per PC pixel (matters on 4K). */
const MAX_PIXEL_SIZE = 2;

export function fitScale(box: Size, content: Size): number {
  if (content.w <= 0 || content.h <= 0) return 1;
  return Math.min(box.w / content.w, box.h / content.h);
}

export function maxZoom(box: Size, content: Size): number {
  const fit = fitScale(box, content);
  return fit > 0 ? Math.max(MIN_MAX_ZOOM, MAX_PIXEL_SIZE / fit) : MIN_MAX_ZOOM;
}

/** CSS pixels per PC pixel. */
export function viewScale(view: View, box: Size, content: Size): number {
  return fitScale(box, content) * view.zoom;
}

/** Keep the content covering the box; centre it in a direction where it is smaller than the box. */
export function clampView(view: View, box: Size, content: Size): View {
  const scale = viewScale(view, box, content);
  const axis = (offset: number, boxLength: number, length: number) =>
    length <= boxLength ? (boxLength - length) / 2 : Math.min(0, Math.max(boxLength - length, offset));
  return {
    zoom: view.zoom,
    x: axis(view.x, box.w, content.w * scale),
    y: axis(view.y, box.h, content.h * scale),
  };
}

export function fitView(box: Size, content: Size): View {
  return clampView({ zoom: 1, x: 0, y: 0 }, box, content);
}

export function panBy(view: View, dx: number, dy: number, box: Size, content: Size): View {
  return clampView({ ...view, x: view.x + dx, y: view.y + dy }, box, content);
}

/** Change the zoom while the content under `focus` (a point in the box) stays put. */
export function zoomTo(view: View, zoom: number, focus: Point, box: Size, content: Size): View {
  const next = Math.min(maxZoom(box, content), Math.max(1, zoom));
  const ratio = next / view.zoom;
  return clampView(
    { zoom: next, x: focus.x - (focus.x - view.x) * ratio, y: focus.y - (focus.y - view.y) * ratio },
    box,
    content,
  );
}

/** Box position -> PC pixel (fractional), clamped to the monitor. */
export function boxToContent(p: Point, view: View, box: Size, content: Size): Point {
  const scale = viewScale(view, box, content) || 1;
  return {
    x: Math.min(content.w - 1, Math.max(0, (p.x - view.x) / scale)),
    y: Math.min(content.h - 1, Math.max(0, (p.y - view.y) / scale)),
  };
}

export function contentToBox(p: Point, view: View, box: Size, content: Size): Point {
  const scale = viewScale(view, box, content);
  return { x: view.x + p.x * scale, y: view.y + p.y * scale };
}

/** The box changed size (rotation, phone keyboard): keep the zoom and what was in the centre. */
export function resizeView(view: View, from: Size, to: Size, content: Size): View {
  if (from.w <= 0 || from.h <= 0) return fitView(to, content);
  const centre = boxToContent({ x: from.w / 2, y: from.h / 2 }, view, from, content);
  const scale = fitScale(to, content) * view.zoom;
  return clampView(
    { zoom: view.zoom, x: to.w / 2 - centre.x * scale, y: to.h / 2 - centre.y * scale },
    to,
    content,
  );
}

/** Pan just enough to keep PC pixel `p` out of the outer `margin` (0-0.5) of the box. */
export function followPoint(view: View, p: Point, margin: number, box: Size, content: Size): View {
  const at = contentToBox(p, view, box, content);
  const shift = (pos: number, length: number) =>
    Math.max(0, length * margin - pos) - Math.max(0, pos - length * (1 - margin));
  return panBy(view, shift(at.x, box.w), shift(at.y, box.h), box, content);
}
