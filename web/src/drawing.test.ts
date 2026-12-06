import { describe, expect, it } from "vitest";

import { bottomOf, eraseAt, finishStroke, parseStrokes, roundPoint, strokePath, type Stroke } from "./drawing";

const line = (y: number, color: Stroke["color"] = "default"): Stroke => ({
  color,
  size: 6,
  points: [10, y, 0.5, 50, y, 0.6, 90, y, 0.7],
});

describe("drawing strokes", () => {
  it("round trips through the block's JSON", () => {
    const strokes = [line(20), { ...line(60, "red"), simulated: true }];
    expect(parseStrokes(JSON.stringify(strokes))).toEqual(strokes);
  });

  it("drops malformed data instead of failing", () => {
    expect(parseStrokes("")).toEqual([]);
    expect(parseStrokes("not json")).toEqual([]);
    expect(parseStrokes('{"a":1}')).toEqual([]);
    const bad = [
      { color: "purple", size: 6, points: [1, 2, 0.5] },
      { color: "red", size: "6", points: [1, 2, 0.5] },
      { color: "red", size: 6, points: [1, 2] },
      { color: "red", size: 6, points: [1, "x", 0.5] },
      null,
    ];
    expect(parseStrokes(JSON.stringify([...bad, line(5)]))).toEqual([line(5)]);
  });

  it("rounds points to keep the JSON small", () => {
    expect(roundPoint(12.3456, 7.891, 0.5678)).toEqual([12.3, 7.9, 0.57]);
  });

  it("draws a closed outline", () => {
    const d = strokePath(line(20));
    expect(d.startsWith("M")).toBe(true);
    expect(d.endsWith("Z")).toBe(true);
    expect(strokePath({ color: "default", size: 6, points: [5, 5, 0.5] })).not.toBe("");
  });

  it("erases only strokes near the pointer", () => {
    const strokes = [line(20), line(100)];
    expect(eraseAt(strokes, 50, 22, 5)).toEqual([line(100)]);
    expect(eraseAt(strokes, 50, 60, 5)).toEqual(strokes);
  });

  it("finds the lowest point", () => {
    expect(bottomOf([])).toBe(0);
    expect(bottomOf([line(20), line(100)])).toBe(106);
  });

  it("simulates pressure for pens that report none", () => {
    const flat: Stroke = { color: "default", size: 6, points: [0, 0, 0.5, 5, 5, 0.5, 9, 9, 0.5] };
    expect(finishStroke(flat).simulated).toBe(true);
    // A real pen's pressure changes along the stroke.
    expect(finishStroke(line(10)).simulated).toBeUndefined();
    // A single dot stays as it is.
    expect(finishStroke({ ...flat, points: [1, 1, 0.5] }).simulated).toBeUndefined();
  });
});
