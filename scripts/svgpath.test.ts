import { expect, test } from "bun:test";
import { samplePath } from "../src/lib/nura/three/svgpath";

const last = (run: [number, number][]) => run[run.length - 1];

test("splits each M into its own run", () => {
  const runs = samplePath("M60 3V-9M55 1Q50-9 42-7");
  expect(runs).toHaveLength(2);
  expect(runs[0]).toEqual([[60, 3], [60, -9]]);
  expect(runs[1][0]).toEqual([55, 1]);
  expect(last(runs[1])).toEqual([42, -7]);
});

test("reads relative commands from the current point", () => {
  const [run] = samplePath("M33 64q6 5 12 0");
  expect(last(run)).toEqual([45, 64]);
  // The middle of a quadratic is halfway between the ends and the control point.
  const mid = run[6]; // 12 steps per curve, after the start point
  expect(mid[0]).toBeCloseTo(39);
  expect(mid[1]).toBeCloseTo(66.5);
});

test("T reflects the last control point and Z closes the shape", () => {
  const [run] = samplePath("M46 79Q60 83 74 79Q71 94 60 94T46 79z");
  expect(last(run)).toEqual([46, 79]);
  // T reflects the control point (71, 94) through (60, 94) to (49, 94). Its middle point is then (51, 90.25).
  const mid = run[12 + 12 + 6]; // start point, two quadratics, then halfway along T
  expect(mid[0]).toBeCloseTo(51);
  expect(mid[1]).toBeCloseTo(90.25);
});

test("extra pairs after M are lines", () => {
  expect(samplePath("M32 52l10-4")[0]).toEqual([[32, 52], [42, 48]]);
});

test("rejects commands Nura's paths don't use", () => {
  expect(() => samplePath("M0 0A5 5 0 0 1 10 10")).toThrow("Unsupported");
});

test("rejects malformed paths instead of hanging or returning NaN", () => {
  expect(() => samplePath("M0 0L10 0Z 5 5")).toThrow("Number after Z");
  expect(() => samplePath("M0 0L1")).toThrow("Missing number");
});
