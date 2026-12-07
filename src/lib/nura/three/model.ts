// Nura in 3D. Every part is placed with the numbers from Nura.svelte's 120×120 drawing:
// a point (x, y) there is (x - 60, -y) here, and z comes toward the viewer.
// So the front view lines up with the 2D Nura, and depth is added behind it.
import * as THREE from "three";
import { RoundedBoxGeometry } from "three/addons/geometries/RoundedBoxGeometry.js";
import { bounded, ellipsoid, meshSdf, normalAt, smin, sweep, traceFront, type Sdf, type Vec } from "./sdf";
import { samplePath, type Point } from "./svgpath";
import type { Mood, Prop } from "../Nura.svelte";

export const MOODS: Mood[] = ["happy", "wave", "joy", "sleep", "worry", "think"];
export const PROPS: Exclude<Prop, null>[] = ["key", "cape", "box", "book", "calendar", "glass", "wrench"];

// The same paths and colors as Nura.svelte.
const MOUTHS: Record<Mood, string> = {
  happy: "M45 79Q60 92 75 79",
  wave: "M45 79Q60 92 75 79",
  joy: "M46 79Q60 83 74 79Q71 94 60 94T46 79z",
  sleep: "M54 82q6 4 12 0",
  worry: "M51 87q9-7 18 0",
  think: "M52 83q8 5 15-2",
};
const C = {
  skinTop: "#fffdfa",
  skin: "#f4ecfb",
  skinLow: "#c9c3ec",
  belly: "#ffffff",
  blush: "#f6a9d0",
  fin: "#d8d0f2",
  tail: "#c3bbe6",
  fluke: "#d6cff1",
  ink: "#2b2438",
  joyMouth: "#a4476e",
  spout: "#8fcfe8",
  dream: "#e7c8ff",
  cape: "#f4b8e4",
};

const v = (x: number, y: number, z = 0) => new THREE.Vector3(x - 60, -y, z);

// ---------- Body ----------
// A cartoon beluga sculpted from soft ellipsoids: a round melon (forehead), a short snout under the smile,
// full cheeks and belly. The front view keeps the 2D outline: 88 wide, from y 6 to y 114.
const W = (x: number, y: number, z = 0): Vec => [x - 60, -y, z];
const smooth = (e0: number, e1: number, x: number) => {
  const t = Math.min(1, Math.max(0, (x - e0) / (e1 - e0)));
  return t * t * (3 - 2 * t);
};

const melon = ellipsoid(W(60, 36, 7), [38, 30, 33]);
const torso = ellipsoid(W(60, 76, -2), [44, 38, 36]);
const snout = ellipsoid(W(60, 86, 29), [21, 10.5, 13]);
const cheeks = [ellipsoid(W(33, 72, 12), [13, 11, 15]), ellipsoid(W(87, 72, 12), [13, 11, 15])];
const belly = ellipsoid(W(60, 98, 4), [36, 15, 32]);
const trunk: Sdf = (x, y, z) => {
  let d = smin(melon(x, y, z), torso(x, y, z), 16);
  d = smin(d, snout(x, y, z), 8);
  for (const cheek of cheeks) d = smin(d, cheek(x, y, z), 10);
  return smin(d, belly(x, y, z), 10);
};

// Paddle flippers: long, flat ellipsoids set into the sides. `turn` is [roll, tip forward, angle in the picture].
const paddle = (root: [number, number], tip: [number, number], z: number, forward: number) => {
  const [x0, y0] = root;
  const [x1, y1] = tip;
  const angle = Math.atan2(-(y1 - y0), x1 - x0);
  return ellipsoid(W((x0 + x1) / 2, (y0 + y1) / 2, z), [Math.hypot(x1 - x0, y1 - y0) / 2 + 3, 6.8, 3.4], [0.35, -forward, angle]);
};
const finLeft = paddle([25, 88], [5, 103], 12, 0.45);
const finRight = paddle([95, 88], [115, 103], 12, 0.45);
// Raised in front of the fluke, so the two read as separate shapes.
const finWave = paddle([94, 79], [114, 57], 22, 0.6);

// A whale's body runs on past the head: thick where it leaves her back, narrowing through the tail stock,
// then curling up at her lower right into a two-lobed fluke that faces the viewer, as in 2D.
// Points are (SVG x, SVG y, z) along the middle of the tail, each with its radius.
const SPINE: [number, number, number, number][] = [
  [62, 82, -10, 31], // its bottom, y 113, matches the 2D outline
  [74, 94, -28, 27],
  [90, 99, -40, 19],
  [105, 97, -44, 12.5],
  [114, 89, -41, 8.5],
  [116, 81, -36, 6],
  [114, 75, -33, 4.6],
];
const TAIL_ROOT = W(SPINE[0][0], SPINE[0][1], SPINE[0][2]);
const SPINE_SMOOTH = new THREE.CatmullRomCurve3(SPINE.map(([x, y, z]) => new THREE.Vector3(...W(x, y, z))), false, "centripetal");
// The radius runs along its own smooth curve with the same parameter, so the taper has no steps.
const RADIUS = new THREE.CatmullRomCurve3(SPINE.map(([, , , r]) => new THREE.Vector3(r, 0, 0)), false, "centripetal");
const spinePoints = SPINE_SMOOTH.getPoints(40).map((p): Vec => [p.x, p.y, p.z]);
const spineRadii = RADIUS.getPoints(40).map((p) => p.x);
const [tailEndX, tailEndY, tailEndZ] = SPINE[SPINE.length - 1];
const lobe = (tip: [number, number]) => {
  const angle = Math.atan2(-(tip[1] - tailEndY), tip[0] - tailEndX);
  const mid = W((tailEndX + tip[0]) / 2, (tailEndY + tip[1]) / 2, tailEndZ);
  return ellipsoid(mid, [Math.hypot(tip[0] - tailEndX, tip[1] - tailEndY) / 2 + 2, 6, 2.8], [0, 0.15, angle]);
};
const flukes = [lobe([96, 55]), lobe([128, 56])];
const tailShape = bounded(
  (() => {
    const stem = sweep(spinePoints, spineRadii);
    return (x: number, y: number, z: number) => smin(smin(stem(x, y, z), flukes[0](x, y, z), 4), flukes[1](x, y, z), 4);
  })(),
  [W(26, 0)[0], -134, -60],
  [W(140, 0)[0], -44, 26],
  // Wider than the blend into the body below, so the field has no step at the box's edge.
  14,
);

function figureSdf(up: boolean): Sdf {
  const right = up ? finWave : finRight;
  return (x, y, z) => {
    let d = trunk(x, y, z);
    d = smin(d, finLeft(x, y, z), 6);
    d = smin(d, right(x, y, z), 6);
    return smin(d, tailShape(x, y, z), 12);
  };
}
const FIGURE = { down: figureSdf(false), up: figureSdf(true) };
const bothPoses: Sdf = (x, y, z) => Math.min(FIGURE.down(x, y, z), FIGURE.up(x, y, z));

/** The point on her face straight behind SVG point (x, y), and the surface normal there. Flippers and tail are left out. */
export function onBody(x: number, y: number, lift = 0) {
  const [X, Y] = W(x, y);
  const z = traceFront(trunk, X, Y) ?? 0;
  const normal = normalAt(trunk, X, Y, z);
  const point = new THREE.Vector3(X, Y, z).addScaledVector(normal, lift);
  return { point, normal };
}

/** How far forward anything of hers reaches over the SVG box x0..x1, y0..y1, in either flipper pose. Props sit in front of it. */
function frontOf(x0: number, x1: number, y0: number, y1: number) {
  let most = -Infinity;
  for (let i = 0; i <= 6; i++)
    for (let j = 0; j <= 6; j++) {
      const [X, Y] = W(x0 + ((x1 - x0) * i) / 6, y0 + ((y1 - y0) * j) / 6);
      most = Math.max(most, traceFront(bothPoses, X, Y) ?? -Infinity);
    }
  return Number.isFinite(most) ? most : 0;
}

function ellipse(x: number, y: number, cx: number, cy: number, rx: number, ry: number) {
  return Math.hypot((x - cx) / rx, (y - cy) / ry);
}

/** Meshes one pose and paints it: the 2D gradient, belly, blush, flipper and tail colors, and soft shadow in the creases. */
function figureGeometry(up: boolean) {
  const sdf = up ? FIGURE.up : FIGURE.down;
  const geo = meshSdf(sdf, [-66, -128, -62], [80, -2, 46], 0.9);
  const fins = up ? [finLeft, finWave] : [finLeft, finRight];
  const pos = geo.attributes.position;
  const nor = geo.attributes.normal;
  const color = (hex: string) => new THREE.Color(hex);
  const [top, mid, low, belly, blush, fin, tailColor, flukeColor, crease] = [C.skinTop, C.skin, C.skinLow, C.belly, C.blush, C.fin, C.tail, C.fluke, "#b3abe0"].map(color);
  const colors = new Float32Array(pos.count * 3);
  const c = new THREE.Color();
  for (let i = 0; i < pos.count; i++) {
    const X = pos.getX(i);
    const Y = pos.getY(i);
    const Z = pos.getZ(i);
    const nz = nor.getZ(i);
    const x = X + 60;
    const y = -Y;
    // The 2D radial gradient: light from the top left, lavender underneath and behind.
    const g = Math.hypot((X + 9) / 75, (y - 27) / 95) - Math.min(nz, 0) * 0.35;
    c.copy(top).lerp(mid, smooth(0, 0.5, g)).lerp(low, smooth(0.45, 1, g));
    const facing = smooth(0.1, 0.45, nz);
    c.lerp(belly, 0.72 * facing * (1 - smooth(0.75, 1.05, ellipse(x, y, 60, 82, 29, 19))));
    const cheek = Math.min(ellipse(x, y, 28, 77, 7.5, 4.8), ellipse(x, y, 92, 77, 7.5, 4.8));
    c.lerp(blush, 0.75 * facing * (1 - smooth(0.6, 1.1, cheek)));
    // Flippers and tail take their own lavender where they leave the trunk.
    const body = trunk(X, Y, Z);
    const nearFin = Math.min(...fins.map((f) => f(X, Y, Z)));
    c.lerp(fin, smooth(0, 3, body - nearFin));
    // The tail is the same skin as her body, turning a little more lavender toward the fluke.
    c.lerp(tailColor, smooth(0, 3, body - tailShape(X, Y, Z)) * smooth(30, 60, Math.hypot(X - TAIL_ROOT[0], Z - TAIL_ROOT[2])) * 0.8);
    // The fluke is lighter than the stalk, as in 2D.
    c.lerp(flukeColor, 1 - smooth(0.5, 3, Math.min(flukes[0](X, Y, Z), flukes[1](X, Y, Z))));
    // Ambient occlusion from the field: creases at the neck, under the snout and round the flippers go a little darker.
    let occ = 0;
    let weight = 0;
    for (const [h, w] of [[1.5, 1], [4, 0.8], [8, 0.6], [14, 0.4]]) {
      occ += (w * Math.max(0, h - sdf(X + nor.getX(i) * h, Y + nor.getY(i) * h, Z + nz * h))) / h;
      weight += w;
    }
    const ao = Math.max(0, 1 - (1.5 * occ) / weight);
    c.lerp(crease, (1 - ao) * 0.55);
    colors.set([c.r, c.g, c.b], i * 3);
  }
  geo.setAttribute("color", new THREE.BufferAttribute(colors, 3));
  return geo;
}

// ---------- Materials ----------
function soft(color: string, extra: THREE.MeshPhysicalMaterialParameters = {}) {
  return new THREE.MeshPhysicalMaterial({
    color,
    roughness: 0.55,
    sheen: 0.6,
    sheenColor: new THREE.Color("#ffffff"),
    sheenRoughness: 0.6,
    clearcoat: 0.2,
    clearcoatRoughness: 0.5,
    ...extra,
  });
}
const glossy = (color: string) => new THREE.MeshPhysicalMaterial({ color, roughness: 0.25, clearcoat: 1, clearcoatRoughness: 0.15 });
const flat = (color: string) => new THREE.MeshBasicMaterial({ color, toneMapped: false });

// ---------- Helpers ----------
function named<T extends THREE.Object3D>(object: T, name: string) {
  object.name = name;
  return object;
}

/** A round-capped tube along SVG points lying on the body's front. */
function strokeOnBody(points: Point[], radius: number, material: THREE.Material, lift = -0.5) {
  const curve = new THREE.CatmullRomCurve3(points.map(([x, y]) => onBody(x, y, lift).point), false, "centripetal");
  return capped(curve, radius, material);
}
/** A round-capped tube along 3D points. */
function capped(curve: THREE.Curve<THREE.Vector3>, radius: number, material: THREE.Material, segments = 48) {
  const group = new THREE.Group();
  group.add(new THREE.Mesh(new THREE.TubeGeometry(curve, segments, radius, 12, false), material));
  for (const t of [0, 1]) {
    const cap = new THREE.Mesh(new THREE.SphereGeometry(radius, 16, 12), material);
    cap.position.copy(curve.getPoint(t));
    group.add(cap);
  }
  return group;
}
/** A puffy, rounded slab from a closed SVG path, facing the viewer. */
function puffy(d: string, depth: number, bevel: number, material: THREE.Material) {
  const pts = samplePath(d)[0];
  const shape = new THREE.Shape(pts.map(([x, y]) => new THREE.Vector2(x - 60, -y)));
  const geo = new THREE.ExtrudeGeometry(shape, {
    depth,
    bevelEnabled: true,
    bevelThickness: bevel,
    bevelSize: bevel * 0.9,
    bevelSegments: 6,
    curveSegments: 24,
  });
  geo.translate(0, 0, -depth / 2);
  geo.computeVertexNormals();
  return new THREE.Mesh(geo, material);
}

// ---------- Parts ----------

/** Body, flippers and tail as one smooth skin. There are two: flippers down, or the right one raised to wave. */
function figureMesh(up: boolean) {
  const skin = soft("#ffffff", { vertexColors: true, roughness: 0.42, clearcoat: 0.35, clearcoatRoughness: 0.35, sheen: 0.35 });
  return named(new THREE.Mesh(figureGeometry(up), skin), up ? "fins-up" : "fins-down");
}

function spout() {
  const group = named(new THREE.Group(), "spout");
  const material = soft(C.spout, { roughness: 0.3, clearcoat: 0.6, sheen: 0 });
  for (const run of samplePath("M60 3V-9M55 1Q50-9 42-7M65 1Q70-9 78-7")) {
    const pts = run.map(([x, y]) => v(x, y + 2, 3));
    const curve = new THREE.CatmullRomCurve3(pts.length > 2 ? pts : [pts[0], pts[0].clone().lerp(pts[1], 0.5), pts[1]]);
    group.add(capped(curve, 2, material, 24));
  }
  return group;
}

function eyes() {
  const group = named(new THREE.Group(), "eyes");
  const dark = glossy(C.ink);
  const shine = flat("#ffffff");
  for (const x of [39, 81]) {
    const eye = named(new THREE.Group(), x < 60 ? "eye-left" : "eye-right");
    const { point, normal } = onBody(x, 63);
    const ball = new THREE.Mesh(new THREE.SphereGeometry(5.8, 32, 24), dark);
    ball.scale.set(1, 1, 0.42);
    ball.position.copy(point).addScaledVector(normal, 0.6);
    ball.quaternion.setFromUnitVectors(new THREE.Vector3(0, 0, 1), normal);
    eye.add(ball);
    const glint = new THREE.Mesh(new THREE.SphereGeometry(2, 16, 12), shine);
    glint.scale.set(1, 1, 0.4);
    glint.position.copy(onBody(x + 2, 61, 3.4).point);
    eye.add(glint);
    group.add(eye);
  }
  return group;
}

function face(mood: Mood) {
  const group = named(new THREE.Group(), `face-${mood}`);
  const ink = glossy(C.ink);
  if (mood === "sleep") {
    for (const run of samplePath("M33 64q6 5 12 0M75 64q6 5 12 0")) group.add(strokeOnBody(run, 1.75, ink));
  } else if (mood === "joy") {
    for (const run of samplePath("M33 66q6-9 12 0M75 66q6-9 12 0")) group.add(strokeOnBody(run, 1.75, ink));
  } else {
    group.add(eyes());
  }
  if (mood === "worry") for (const run of samplePath("M32 52l10-4M88 52l-10-4")) group.add(strokeOnBody(run, 1.75, ink));

  const mouth = samplePath(MOUTHS[mood])[0];
  if (mood === "joy") {
    // An open smile: a filled shape laid on the face, with an ink rim.
    const shape = new THREE.Shape(mouth.map(([x, y]) => new THREE.Vector2(x - 60, -y)));
    // Split the fill into small triangles so it can follow the curve of her snout.
    const geo = new THREE.PlaneGeometry(30, 18, 60, 36).translate(0, -86.5, 0);
    const outline = new THREE.Path(shape.getPoints(48));
    const inside = (px: number, py: number) => {
      // Even-odd test against the mouth outline.
      const pts = outline.getPoints();
      let hit = false;
      for (let a = 0, b = pts.length - 1; a < pts.length; b = a++) {
        if (pts[a].y > py !== pts[b].y > py && px < ((pts[b].x - pts[a].x) * (py - pts[a].y)) / (pts[b].y - pts[a].y) + pts[a].x) hit = !hit;
      }
      return hit;
    };
    const kept: number[] = [];
    const tri = geo.index!;
    const gp = geo.attributes.position;
    for (let t = 0; t < tri.count; t += 3) {
      const ids = [tri.getX(t), tri.getX(t + 1), tri.getX(t + 2)];
      const cx = ids.reduce((sum, id) => sum + gp.getX(id), 0) / 3;
      const cy = ids.reduce((sum, id) => sum + gp.getY(id), 0) / 3;
      if (inside(cx, cy)) kept.push(...ids);
    }
    geo.setIndex(kept);
    const pos = geo.attributes.position;
    for (let i = 0; i < pos.count; i++) {
      const p = onBody(pos.getX(i) + 60, -pos.getY(i), 0.3).point;
      pos.setXYZ(i, p.x, p.y, p.z);
    }
    geo.computeVertexNormals();
    group.add(new THREE.Mesh(geo, soft(C.joyMouth, { sheen: 0, roughness: 0.4 })));
  }
  group.add(strokeOnBody(mouth, 2, ink));
  return group;
}

function dream() {
  // The sleeping "z z", drawn as two rounded zigzags.
  const group = named(new THREE.Group(), "dream");
  const material = soft(C.dream, { sheen: 0 });
  for (const [x, y, s] of [[98, 26, 20], [111, 10, 14]] as const) {
    const w = s * 0.5;
    const h = s * 0.55;
    const pts = [v(x, y - h, 12), v(x + w, y - h, 12), v(x, y, 12), v(x + w, y, 12)];
    for (let i = 0; i < 3; i++) group.add(capped(new THREE.LineCurve3(pts[i], pts[i + 1]), s * 0.09, material, 4));
  }
  return group;
}

// ---------- Props ----------
function props(prop: Exclude<Prop, null>) {
  const group = named(new THREE.Group(), `prop-${prop}`);
  if (prop === "cape") {
    const geo = new THREE.ExtrudeGeometry(
      new THREE.Shape(samplePath("M26 46Q-2 82 8 116Q36 106 60 108Q86 106 112 116Q122 82 94 46z")[0].map(([x, y]) => new THREE.Vector2(x - 60, -y))),
      { depth: 1, bevelEnabled: true, bevelThickness: 0.8, bevelSize: 0.8, bevelSegments: 3, curveSegments: 24 },
    );
    // Wrap it round her back.
    const pos = geo.attributes.position;
    for (let i = 0; i < pos.count; i++) {
      const x = pos.getX(i);
      const y = -pos.getY(i);
      const spread = 0.009 + 0.005 * smooth(46, 110, y);
      pos.setZ(i, pos.getZ(i) - 41 + spread * x * x); // just behind her back, which reaches z -38
    }
    geo.computeVertexNormals();
    group.add(new THREE.Mesh(geo, soft(C.cape, { side: THREE.DoubleSide, sheen: 0.8, sheenColor: new THREE.Color("#fff0fa") })));
  } else if (prop === "key") {
    const gold = new THREE.MeshPhysicalMaterial({ color: "#f2b743", metalness: 0.35, roughness: 0.3, clearcoat: 0.6 });
    const z = frontOf(96, 116, 68, 100) + 4;
    const bow = new THREE.Mesh(new THREE.TorusGeometry(5.2, 2.9, 20, 40), gold);
    bow.position.copy(v(104, 76, z));
    group.add(bow);
    const shaft = new THREE.Mesh(new RoundedBoxGeometry(5, 18, 3.6, 3, 1.2), gold);
    shaft.position.copy(v(104.5, 92, z));
    group.add(shaft);
    const tooth = new THREE.Mesh(new RoundedBoxGeometry(7, 4.4, 3.6, 3, 1.2), gold);
    tooth.position.copy(v(109.5, 94, z));
    group.add(tooth);
  } else if (prop === "glass") {
    const rim = soft("#5c4a86", { sheen: 0, roughness: 0.35, clearcoat: 0.8 });
    const z = frontOf(89, 118, 63, 95) + 4;
    const ring = new THREE.Mesh(new THREE.TorusGeometry(11, 2.5, 20, 48), rim);
    ring.position.copy(v(100, 74, z));
    group.add(ring);
    const lens = new THREE.Mesh(
      new THREE.SphereGeometry(11, 32, 16),
      new THREE.MeshPhysicalMaterial({ color: "#d7f1ff", transparent: true, opacity: 0.55, roughness: 0.05, clearcoat: 1 }),
    );
    lens.scale.set(1, 1, 0.18);
    lens.position.copy(v(100, 74, z));
    group.add(lens);
    group.add(capped(new THREE.LineCurve3(v(108, 83, z), v(118, 94, z)), 2.8, rim, 4));
  } else if (prop === "book") {
    const cover = soft("#8caaee", { sheen: 0.2 });
    const pages = soft("#f7f5ff", { sheen: 0.2 });
    const z = frontOf(37, 83, 92, 116) + 3;
    for (const side of [-1, 1]) {
      const half = new THREE.Group();
      const board = new THREE.Mesh(new RoundedBoxGeometry(24, 19, 1.6, 2, 0.7), cover);
      // She holds it open toward herself, so the viewer sees the blue covers, as in 2D.
      const leaf = new THREE.Mesh(new RoundedBoxGeometry(22, 17, 2.4, 2, 0.8), pages);
      leaf.position.z = -1.8;
      half.add(board, leaf);
      half.position.set(side * 11.5, 0, 0);
      const hinge = new THREE.Group();
      hinge.add(half);
      hinge.rotation.y = side * 0.28;
      hinge.position.copy(v(60, 104, z));
      group.add(hinge);
    }
    const spine = new THREE.Mesh(new THREE.CylinderGeometry(1.2, 1.2, 19, 12), soft("#4d65a8"));
    spine.position.copy(v(60, 104, z - 1));
    group.add(spine);
  } else if (prop === "box") {
    const card = soft("#efb37f", { sheen: 0.3 });
    // Held against her belly: the back of the box sinks into it.
    const z = frontOf(34, 86, 92, 122) - 6;
    const box = new THREE.Mesh(new RoundedBoxGeometry(52, 30, 26, 4, 5), card);
    box.position.copy(v(60, 107, z));
    group.add(box);
    const seam = soft("#a8682f", { sheen: 0 });
    const lid = new THREE.Mesh(new RoundedBoxGeometry(53, 2, 27, 2, 0.8), seam);
    lid.position.copy(v(60, 102, z));
    group.add(lid);
    const tape = new THREE.Mesh(new RoundedBoxGeometry(5, 12, 27.2, 2, 0.8), soft("#f6d3ae", { sheen: 0 }));
    tape.position.copy(v(60, 97, z));
    group.add(tape);
  } else if (prop === "calendar") {
    const z = frontOf(86, 116, 72, 102) + 3;
    const page = new THREE.Mesh(new RoundedBoxGeometry(30, 30, 4, 4, 1.8), soft("#ffffff"));
    page.position.copy(v(101, 87, z));
    group.add(page);
    const band = new THREE.Mesh(new RoundedBoxGeometry(30.4, 5, 4.4, 4, 1.8), soft("#8a66b3", { sheen: 0.2 }));
    // The 2D band is a 5-wide stroke at y 81, a little below the top edge.
    band.position.copy(v(101, 81, z));
    group.add(band);
    const dot = new THREE.Mesh(new THREE.SphereGeometry(4.5, 20, 14), soft(C.cape));
    dot.scale.z = 0.5;
    dot.position.copy(v(101, 92, z + 2));
    group.add(dot);
  } else if (prop === "wrench") {
    const metal = new THREE.MeshPhysicalMaterial({ color: "#9aa6d6", metalness: 0.45, roughness: 0.3, clearcoat: 0.5 });
    const wrench = puffy("M4 0v9h8V0q7 3 6 11-1 6-6 8v16H4V19q-6-2-6-8 0-8 6-11z", 1.6, 1.3, metal);
    // The path is drawn at the origin; move it to translate(94 68) rotate(20) as in 2D.
    wrench.position.set(60, 0, 0);
    const holder = new THREE.Group();
    holder.add(wrench);
    holder.rotation.z = -THREE.MathUtils.degToRad(20);
    holder.position.copy(v(94, 68, frontOf(86, 114, 66, 106) + 3));
    group.add(holder);
  }
  return group;
}

export type NuraModel = {
  root: THREE.Group;
  /** Shows one mood and one prop, hiding the rest. */
  pose(mood: Mood, prop: Prop): void;
};

/** Builds every mood and prop as named nodes under one root, so a GLB export carries them all. */
export function buildNura(): NuraModel {
  const root = named(new THREE.Group(), "nura");
  const figure = named(new THREE.Group(), "figure");
  figure.add(figureMesh(false), figureMesh(true), spout());
  for (const mood of MOODS) figure.add(face(mood));
  figure.add(dream());
  root.add(figure);
  const extras = named(new THREE.Group(), "props");
  for (const prop of PROPS) extras.add(props(prop));
  root.add(extras);
  root.traverse((o) => {
    if ((o as THREE.Mesh).isMesh) {
      o.castShadow = true;
      o.receiveShadow = true;
    }
  });

  function pose(mood: Mood, prop: Prop) {
    const up = mood === "wave" || mood === "joy";
    for (const child of figure.children) {
      if (child.name.startsWith("face-")) child.visible = child.name === `face-${mood}`;
    }
    figure.getObjectByName("fins-up")!.visible = up;
    figure.getObjectByName("fins-down")!.visible = !up;
    figure.getObjectByName("dream")!.visible = mood === "sleep";
    for (const child of extras.children) child.visible = child.name === `prop-${prop}`;
  }
  pose("happy", null);
  return { root, pose };
}
