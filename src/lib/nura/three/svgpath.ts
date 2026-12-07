// Samples the SVG path strings from Nura.svelte into points, so the 3D model reuses the 2D drawing exactly.
// Handles the commands those strings use: M L H V Q T C Z, absolute and relative.

export type Point = [number, number];

const STEPS = 12;

export function samplePath(d: string): Point[][] {
  const tokens = d.match(/[a-zA-Z]|-?(?:\d+\.?\d*|\.\d+)(?:e-?\d+)?/g) ?? [];
  const runs: Point[][] = [];
  let run: Point[] = [];
  let i = 0;
  let cmd = "";
  let x = 0;
  let y = 0;
  let startX = 0;
  let startY = 0;
  let ctrl: Point | null = null; // last quadratic control point, for T

  const num = () => {
    const n = Number(tokens[i++]);
    if (i > tokens.length || Number.isNaN(n)) throw new Error(`Missing number in ${d}`);
    return n;
  };
  const quad = (cx: number, cy: number, ex: number, ey: number) => {
    for (let s = 1; s <= STEPS; s++) {
      const t = s / STEPS;
      const u = 1 - t;
      run.push([u * u * x + 2 * u * t * cx + t * t * ex, u * u * y + 2 * u * t * cy + t * t * ey]);
    }
    ctrl = [cx, cy];
    x = ex;
    y = ey;
  };

  while (i < tokens.length) {
    if (/[a-zA-Z]/.test(tokens[i])) cmd = tokens[i++];
    const rel = cmd === cmd.toLowerCase();
    const ox = rel ? x : 0;
    const oy = rel ? y : 0;
    switch (cmd.toUpperCase()) {
      case "M": {
        if (run.length > 1) runs.push(run);
        x = ox + num();
        y = oy + num();
        startX = x;
        startY = y;
        run = [[x, y]];
        cmd = rel ? "l" : "L"; // extra pairs after M are lines
        ctrl = null;
        break;
      }
      case "L":
        x = ox + num();
        y = oy + num();
        run.push([x, y]);
        ctrl = null;
        break;
      case "H":
        x = ox + num();
        run.push([x, y]);
        ctrl = null;
        break;
      case "V":
        y = oy + num();
        run.push([x, y]);
        ctrl = null;
        break;
      case "Q": {
        const cx = ox + num();
        const cy = oy + num();
        quad(cx, cy, ox + num(), oy + num());
        break;
      }
      case "T": {
        const [cx, cy]: Point = ctrl ? [2 * x - ctrl[0], 2 * y - ctrl[1]] : [x, y];
        quad(cx, cy, ox + num(), oy + num());
        break;
      }
      case "C": {
        const c1x = ox + num();
        const c1y = oy + num();
        const c2x = ox + num();
        const c2y = oy + num();
        const ex = ox + num();
        const ey = oy + num();
        for (let s = 1; s <= STEPS; s++) {
          const t = s / STEPS;
          const u = 1 - t;
          run.push([
            u * u * u * x + 3 * u * u * t * c1x + 3 * u * t * t * c2x + t * t * t * ex,
            u * u * u * y + 3 * u * u * t * c1y + 3 * u * t * t * c2y + t * t * t * ey,
          ]);
        }
        x = ex;
        y = ey;
        ctrl = null;
        break;
      }
      case "Z":
        // Z takes no numbers, so a number after it would loop forever.
        if (i < tokens.length && !/[a-zA-Z]/.test(tokens[i])) throw new Error(`Number after Z in ${d}`);
        x = startX;
        y = startY;
        run.push([x, y]);
        ctrl = null;
        break;
      default:
        throw new Error(`Unsupported path command ${cmd} in ${d}`);
    }
  }
  if (run.length > 1) runs.push(run);
  return runs;
}
