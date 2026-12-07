// Signed distance fields and a surface-nets mesher. Nura's body, flippers and tail are sculpted as
// soft ellipsoids blended together, so the joins are smooth like skin instead of parts stuck on.
import * as THREE from "three";

/** Distance from a point to the surface: negative inside, positive outside. */
export type Sdf = (x: number, y: number, z: number) => number;
export type Vec = [number, number, number];

/**
 * An ellipsoid centred at `c` with radii `r` along its own axes, turned by `turn` (radians about x, y, z).
 * The distance is the usual bound from Inigo Quilez's ellipsoid approximation: exact on the surface, close nearby.
 */
export function ellipsoid(c: Vec, r: Vec, turn: Vec = [0, 0, 0]): Sdf {
  const m = new THREE.Matrix4().makeRotationFromEuler(new THREE.Euler(...turn, "ZYX")).invert().elements;
  const [cx, cy, cz] = c;
  const [rx, ry, rz] = r;
  return (x, y, z) => {
    const px = x - cx;
    const py = y - cy;
    const pz = z - cz;
    // Column-major: local = inverse(rotation) · p
    const lx = (m[0] * px + m[4] * py + m[8] * pz) / rx;
    const ly = (m[1] * px + m[5] * py + m[9] * pz) / ry;
    const lz = (m[2] * px + m[6] * py + m[10] * pz) / rz;
    const k0 = Math.hypot(lx, ly, lz);
    const k1 = Math.hypot(lx / rx, ly / ry, lz / rz);
    return k1 === 0 ? -Math.min(rx, ry, rz) : (k0 * (k0 - 1)) / k1;
  };
}

/**
 * A cone with round ends: a sphere of radius r1 at `a` swept to a sphere of radius r2 at `b`.
 * Exact distance, after Inigo Quilez's sdRoundCone.
 */
export function roundCone(a: Vec, b: Vec, r1: number, r2: number): Sdf {
  const [bax, bay, baz] = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
  const l2 = bax * bax + bay * bay + baz * baz;
  const rr = r1 - r2;
  const a2 = l2 - rr * rr;
  const il2 = 1 / l2;
  return (x, y, z) => {
    const pax = x - a[0];
    const pay = y - a[1];
    const paz = z - a[2];
    const t = pax * bax + pay * bay + paz * baz;
    const u = t - l2;
    const qx = pax * l2 - bax * t;
    const qy = pay * l2 - bay * t;
    const qz = paz * l2 - baz * t;
    const x2 = qx * qx + qy * qy + qz * qz;
    const y2 = t * t * l2;
    const z2 = u * u * l2;
    const k = Math.sign(rr) * rr * rr * x2;
    if (Math.sign(u) * a2 * z2 > k) return Math.sqrt(x2 + z2) * il2 - r2;
    if (Math.sign(t) * a2 * y2 < k) return Math.sqrt(x2 + y2) * il2 - r1;
    return (Math.sqrt(x2 * a2 * il2) + t * rr) * il2 - r1;
  };
}

/** A body that tapers along the points, with one radius per point. Round cones share end spheres, and a small blend fills the bends between them. */
export function sweep(points: Vec[], radii: number[], blend = 1.5): Sdf {
  const parts = points.slice(1).map((p, i) => roundCone(points[i], p, radii[i], radii[i + 1]));
  return (x, y, z) => {
    let d = Infinity;
    for (const part of parts) d = smin(d, part(x, y, z), blend);
    return d;
  };
}

/** A smooth minimum: joins two shapes with a fillet about `k` wide. */
export function smin(a: number, b: number, k: number) {
  if (!Number.isFinite(a)) return b;
  const h = Math.max(k - Math.abs(a - b), 0) / k;
  return Math.min(a, b) - h * h * k * 0.25;
}

/**
 * Skips an expensive shape for points well outside its box. Outside, the distance to the box is a safe lower bound.
 * Keep `margin` larger than any smin blend width used with the shape, or the blend shows a step at the box edge.
 */
export function bounded(sdf: Sdf, min: Vec, max: Vec, margin = 4): Sdf {
  return (x, y, z) => {
    const dx = Math.max(min[0] - x, 0, x - max[0]);
    const dy = Math.max(min[1] - y, 0, y - max[1]);
    const dz = Math.max(min[2] - z, 0, z - max[2]);
    const out = Math.hypot(dx, dy, dz);
    return out > margin ? out : sdf(x, y, z);
  };
}

/** The surface normal: the normalised gradient of the field. */
export function normalAt(sdf: Sdf, x: number, y: number, z: number, e = 0.05) {
  return new THREE.Vector3(
    sdf(x + e, y, z) - sdf(x - e, y, z),
    sdf(x, y + e, z) - sdf(x, y - e, z),
    sdf(x, y, z + e) - sdf(x, y, z - e),
  ).normalize();
}

/** Walks from z = `from` toward the back along the view ray at (x, y) and returns the first surface z, or null on a miss. */
export function traceFront(sdf: Sdf, x: number, y: number, from = 120, to = -120) {
  let z = from;
  for (let i = 0; i < 256 && z > to; i++) {
    const d = sdf(x, y, z);
    if (d < 0.005) return z;
    z -= Math.max(d * 0.8, 0.01);
  }
  return null;
}

/**
 * Meshes the zero surface of `sdf` inside the box with naive surface nets, then moves each vertex onto the surface.
 * Returns an indexed geometry with normals from the field.
 */
export function meshSdf(sdf: Sdf, min: Vec, max: Vec, step: number) {
  const nx = Math.ceil((max[0] - min[0]) / step) + 1;
  const ny = Math.ceil((max[1] - min[1]) / step) + 1;
  const nz = Math.ceil((max[2] - min[2]) / step) + 1;
  const at = (i: number, j: number, k: number) => i + nx * (j + ny * k);
  const field = new Float32Array(nx * ny * nz);
  for (let k = 0; k < nz; k++)
    for (let j = 0; j < ny; j++)
      for (let i = 0; i < nx; i++) field[at(i, j, k)] = sdf(min[0] + i * step, min[1] + j * step, min[2] + k * step);

  // The 12 cube edges as pairs of corners. Corner c sits at (c & 1, c >> 1 & 1, c >> 2 & 1).
  const edges: [number, number][] = [];
  for (let a = 0; a < 8; a++) for (const bit of [1, 2, 4]) if (!(a & bit)) edges.push([a, a | bit]);

  const cells = new Int32Array((nx - 1) * (ny - 1) * (nz - 1)).fill(-1);
  const cell = (i: number, j: number, k: number) => i + (nx - 1) * (j + (ny - 1) * k);
  const positions: number[] = [];
  const corner = new Float32Array(8);
  for (let k = 0; k < nz - 1; k++)
    for (let j = 0; j < ny - 1; j++)
      for (let i = 0; i < nx - 1; i++) {
        let mask = 0;
        for (let c = 0; c < 8; c++) {
          corner[c] = field[at(i + (c & 1), j + ((c >> 1) & 1), k + ((c >> 2) & 1))];
          if (corner[c] < 0) mask |= 1 << c;
        }
        if (mask === 0 || mask === 255) continue;
        let sx = 0;
        let sy = 0;
        let sz = 0;
        let n = 0;
        for (const [a, b] of edges) {
          if (corner[a] < 0 === corner[b] < 0) continue;
          const t = corner[a] / (corner[a] - corner[b]);
          sx += (a & 1) + t * ((b & 1) - (a & 1));
          sy += ((a >> 1) & 1) + t * (((b >> 1) & 1) - ((a >> 1) & 1));
          sz += ((a >> 2) & 1) + t * (((b >> 2) & 1) - ((a >> 2) & 1));
          n++;
        }
        let px = min[0] + (i + sx / n) * step;
        let py = min[1] + (j + sy / n) * step;
        let pz = min[2] + (k + sz / n) * step;
        // Two Newton steps put the vertex on the surface itself, so the shading is smooth.
        for (let s = 0; s < 2; s++) {
          const d = sdf(px, py, pz);
          const g = normalAt(sdf, px, py, pz);
          px -= g.x * d;
          py -= g.y * d;
          pz -= g.z * d;
        }
        cells[cell(i, j, k)] = positions.length / 3;
        positions.push(px, py, pz);
      }

  const index: number[] = [];
  // Winding is fixed afterwards from the field's normal.
  const quad = (a: number, b: number, c: number, d: number) => {
    if (a < 0 || b < 0 || c < 0 || d < 0) return;
    index.push(a, b, c, a, c, d);
  };
  for (let k = 1; k < nz - 1; k++)
    for (let j = 1; j < ny - 1; j++)
      for (let i = 1; i < nx - 1; i++) {
        const here = field[at(i, j, k)] < 0;
        // Each grid edge that crosses the surface becomes a quad of the four cells around it.
        if (here !== field[at(i + 1, j, k)] < 0)
          quad(cells[cell(i, j - 1, k - 1)], cells[cell(i, j, k - 1)], cells[cell(i, j, k)], cells[cell(i, j - 1, k)]);
        if (here !== field[at(i, j + 1, k)] < 0)
          quad(cells[cell(i - 1, j, k - 1)], cells[cell(i - 1, j, k)], cells[cell(i, j, k)], cells[cell(i, j, k - 1)]);
        if (here !== field[at(i, j, k + 1)] < 0)
          quad(cells[cell(i - 1, j - 1, k)], cells[cell(i, j - 1, k)], cells[cell(i, j, k)], cells[cell(i - 1, j, k)]);
      }

  const normals: number[] = [];
  for (let v = 0; v < positions.length; v += 3) {
    const g = normalAt(sdf, positions[v], positions[v + 1], positions[v + 2]);
    normals.push(g.x, g.y, g.z);
  }
  // Face every triangle outward, the way the field's gradient points.
  const a = new THREE.Vector3();
  const b = new THREE.Vector3();
  const c = new THREE.Vector3();
  for (let t = 0; t < index.length; t += 3) {
    const [i0, i1, i2] = [index[t] * 3, index[t + 1] * 3, index[t + 2] * 3];
    a.set(positions[i0], positions[i0 + 1], positions[i0 + 2]);
    b.set(positions[i1], positions[i1 + 1], positions[i1 + 2]).sub(a);
    c.set(positions[i2], positions[i2 + 1], positions[i2 + 2]).sub(a);
    const outward = b.cross(c).dot(new THREE.Vector3(normals[i0], normals[i0 + 1], normals[i0 + 2]));
    if (outward < 0) [index[t + 1], index[t + 2]] = [index[t + 2], index[t + 1]];
  }
  const geo = new THREE.BufferGeometry();
  geo.setAttribute("position", new THREE.Float32BufferAttribute(positions, 3));
  geo.setAttribute("normal", new THREE.Float32BufferAttribute(normals, 3));
  geo.setIndex(index);
  return geo;
}
