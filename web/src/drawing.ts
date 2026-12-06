// Drawing block data: strokes as plain JSON, and how to draw and erase them.
// Pure functions (no React, no DOM), unit tested in drawing.test.ts.

import { getStroke } from "perfect-freehand";

/** Drawings use a fixed width of 1000 units and scale to the page width. */
export const DRAWING_WIDTH = 1000;
export const DEFAULT_HEIGHT = 400;
/** How much taller the drawing gets when a stroke ends near its bottom. */
export const GROW_BY = 250;
export const GROW_MARGIN = 80;

export const COLORS = ["default", "red", "blue", "green"] as const;
export type StrokeColor = (typeof COLORS)[number];
export const SIZES = [3, 6, 12] as const;
/** Stroke colours; "default" is the text colour on screen and dark grey in exports. */
export const COLOR_VALUES: Record<StrokeColor, string> = {
  default: "#222222",
  red: "#e03e3e",
  blue: "#2e7bd6",
  green: "#2f9e72",
};

export interface Stroke {
  color: StrokeColor;
  size: number;
  /** Flat list of x, y, pressure (0–1) triples. */
  points: number[];
  /** Mouse strokes have no real pressure; it is simulated from speed. */
  simulated?: boolean;
}

/** Strokes from a block's `strokes` prop; anything malformed is dropped. */
export function parseStrokes(json: string): Stroke[] {
  let value: unknown;
  try {
    value = JSON.parse(json || "[]");
  } catch {
    return [];
  }
  if (!Array.isArray(value)) return [];
  return value.filter(
    (s): s is Stroke =>
      !!s &&
      COLORS.includes(s.color) &&
      typeof s.size === "number" &&
      Array.isArray(s.points) &&
      s.points.length >= 3 &&
      s.points.length % 3 === 0 &&
      s.points.every((n: unknown) => typeof n === "number" && Number.isFinite(n)),
  );
}

/** One point, rounded so the stored JSON stays small. */
export function roundPoint(x: number, y: number, pressure: number): number[] {
  return [Math.round(x * 10) / 10, Math.round(y * 10) / 10, Math.round(pressure * 100) / 100];
}

/** A finished stroke. Pens without pressure (many third-party styluses)
 *  report the same value for every point; those get simulated pressure like
 *  a mouse, so their lines still vary in width. */
export function finishStroke(stroke: Stroke): Stroke {
  if (stroke.simulated || stroke.points.length < 6) return stroke;
  const first = stroke.points[2];
  for (let i = 5; i < stroke.points.length; i += 3) {
    if (stroke.points[i] !== first) return stroke;
  }
  return { ...stroke, simulated: true };
}

/** SVG path data for a stroke's smoothed outline (filled, not stroked). */
export function strokePath(stroke: Stroke): string {
  const input: number[][] = [];
  for (let i = 0; i < stroke.points.length; i += 3) {
    input.push([stroke.points[i], stroke.points[i + 1], stroke.points[i + 2]]);
  }
  const outline = getStroke(input, {
    size: stroke.size,
    thinning: 0.6,
    smoothing: 0.5,
    streamline: 0.4,
    simulatePressure: !!stroke.simulated,
    last: true,
  });
  if (!outline.length) return "";
  const f = (n: number) => Math.round(n * 10) / 10;
  let d = `M${f(outline[0][0])},${f(outline[0][1])}`;
  for (let i = 1; i < outline.length; i++) {
    d += `L${f(outline[i][0])},${f(outline[i][1])}`;
  }
  return d + "Z";
}

/** The strokes without those passing within `radius` of (x, y). */
export function eraseAt(strokes: Stroke[], x: number, y: number, radius: number): Stroke[] {
  return strokes.filter((s) => {
    const reach = radius + s.size / 2;
    for (let i = 0; i < s.points.length; i += 3) {
      if (Math.hypot(s.points[i] - x, s.points[i + 1] - y) <= reach) return false;
    }
    return true;
  });
}

/** The lowest point of any stroke (0 when empty). */
export function bottomOf(strokes: Stroke[]): number {
  let bottom = 0;
  for (const s of strokes) {
    for (let i = 1; i < s.points.length; i += 3) bottom = Math.max(bottom, s.points[i] + s.size);
  }
  return bottom;
}

/** A drawing as a standalone SVG file (for export); the theme colour becomes dark grey. */
export function drawingSvg(strokes: Stroke[], height: number): string {
  const paths = strokes.map((s) => `  <path d="${strokePath(s)}" fill="${COLOR_VALUES[s.color]}"/>`).join("\n");
  return (
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${DRAWING_WIDTH} ${height}" ` +
    `width="${DRAWING_WIDTH}" height="${height}">\n${paths}\n</svg>\n`
  );
}
