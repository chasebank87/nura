// Nura in 3D. Every part is placed with the numbers from Nura.svelte's 120×120 drawing:
// a point (x, y) there is (x - 60, -y) here, and z comes toward the viewer.
// So the front view lines up with the 2D Nura, and depth is added behind it.
import * as THREE from "three";
import { RoundedBoxGeometry } from "three/addons/geometries/RoundedBoxGeometry.js";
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
// Right half of the body outline in the SVG, as (distance from the middle, y).
const OUTLINE: Point[] = [
  [0, 6], [14, 7.4], [27, 12.5], [36, 22], [41, 34], [42, 44], [42.2, 50], [43.5, 57],
  [45.5, 66], [45.6, 74], [44.3, 83], [40.5, 94], [33.5, 104], [23, 110.5], [12, 112.8], [0, 113],
];
const profile = new THREE.CatmullRomCurve3(OUTLINE.map(([r, y]) => new THREE.Vector3(r, y, 0)), false, "centripetal");
const ROWS = 160;
const COLS = 128;
const RINGS = profile.getSpacedPoints(ROWS);

function radiusAt(y: number) {
  for (let i = 1; i < RINGS.length; i++) {
    const a = RINGS[i - 1];
    const b = RINGS[i];
    if (y >= a.y && y <= b.y) return a.x + ((y - a.y) / (b.y - a.y || 1)) * (b.x - a.x);
  }
  return 0;
}
const smooth = (e0: number, e1: number, x: number) => {
  const t = Math.min(1, Math.max(0, (x - e0) / (e1 - e0)));
  return t * t * (3 - 2 * t);
};
const bump = (x: number, at: number, width: number) => Math.exp(-(((x - at) / width) ** 2));
// How far the front and the back reach, as a share of the radius. The melon (forehead) bulges forward a little.
const front = (y: number) => 0.84 + 0.09 * bump(y, 34, 16) + 0.05 * bump(y, 82, 14);
const back = () => 0.78;

/** The point on the front of the body straight behind SVG point (x, y), and the surface normal there. */
export function onBody(x: number, y: number, lift = 0) {
  const X = x - 60;
  const r = radiusAt(y);
  const inside = Math.max(r * r - X * X, 0.0001);
  const z = front(y) * Math.sqrt(inside);
  // Normal by finite differences of the same surface.
  const e = 0.25;
  const zx = (front(y) * Math.sqrt(Math.max(r * r - (X + e) ** 2, 0.0001)) - z) / e;
  const ry = radiusAt(y + e);
  const zy = (front(y + e) * Math.sqrt(Math.max(ry * ry - X * X, 0.0001)) - z) / e;
  // Surface z = f(X, Y) with Y = -y, so dz/dY = -zy.
  const normal = new THREE.Vector3(-zx, zy, 1).normalize();
  const point = new THREE.Vector3(X, -y, z).addScaledVector(normal, lift);
  return { point, normal };
}

function ellipse(x: number, y: number, cx: number, cy: number, rx: number, ry: number) {
  return Math.hypot((x - cx) / rx, (y - cy) / ry);
}

function bodyGeometry() {
  const color = (hex: string) => new THREE.Color(hex);
  const top = color(C.skinTop);
  const mid = color(C.skin);
  const low = color(C.skinLow);
  const belly = color(C.belly);
  const blush = color(C.blush);
  const positions: number[] = [];
  const colors: number[] = [];
  const index: number[] = [];
  const c = new THREE.Color();

  for (let row = 0; row <= ROWS; row++) {
    const { x: r, y } = RINGS[row];
    for (let col = 0; col < COLS; col++) {
      const a = (col / COLS) * Math.PI * 2; // 0 is the front
      const X = Math.sin(a) * r;
      const cos = Math.cos(a);
      const Z = cos * r * (cos > 0 ? front(y) : back());
      positions.push(X, -y, Z);

      // The 2D radial gradient: light from the top left, lavender underneath and behind.
      const g = Math.hypot((X + 9) / 75, (y - 27) / 95) - Math.min(cos, 0) * 0.35;
      c.copy(top).lerp(mid, smooth(0, 0.5, g)).lerp(low, smooth(0.45, 1, g));
      if (cos > 0) {
        // Paler belly and pink cheeks, seen from the front only.
        const facing = smooth(0.1, 0.45, cos);
        c.lerp(belly, 0.72 * facing * (1 - smooth(0.75, 1.05, ellipse(X + 60, y, 60, 81, 29, 18))));
        const cheek = Math.min(ellipse(X + 60, y, 28, 77, 7.5, 4.8), ellipse(X + 60, y, 92, 77, 7.5, 4.8));
        c.lerp(blush, 0.75 * facing * (1 - smooth(0.6, 1.1, cheek)));
      }
      colors.push(c.r, c.g, c.b);
    }
  }
  for (let row = 0; row < ROWS; row++) {
    for (let col = 0; col < COLS; col++) {
      const a = row * COLS + col;
      const b = row * COLS + ((col + 1) % COLS);
      const d = (row + 1) * COLS + col;
      const e = (row + 1) * COLS + ((col + 1) % COLS);
      index.push(a, d, b, b, d, e);
    }
  }
  const geo = new THREE.BufferGeometry();
  geo.setAttribute("position", new THREE.Float32BufferAttribute(positions, 3));
  geo.setAttribute("color", new THREE.Float32BufferAttribute(colors, 3));
  geo.setIndex(index);
  geo.computeVertexNormals();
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
/** Turns `object` about the SVG point (x, y) on the given axis. */
function pivot(object: THREE.Object3D, x: number, y: number, z: number, axis: THREE.Vector3, angle: number) {
  const holder = new THREE.Group();
  holder.position.copy(v(x, y, z));
  object.position.sub(holder.position);
  holder.add(object);
  holder.rotateOnAxis(axis, angle);
  return holder;
}
const Y_AXIS = new THREE.Vector3(0, 1, 0);

// ---------- Parts ----------
function body() {
  return named(new THREE.Mesh(bodyGeometry(), soft("#ffffff", { vertexColors: true })), "body");
}

function tail() {
  const group = named(new THREE.Group(), "tail");
  const [p0, p1, p2] = [v(78, 102, -14), v(108, 108, -18), v(111, 76, -16)];
  const curve = new THREE.QuadraticBezierCurve3(p0, p1, p2);
  // A stalk that thins toward the fluke.
  const tube = new THREE.TubeGeometry(curve, 40, 7.5, 16, false);
  const pos = tube.attributes.position;
  const at = new THREE.Vector3();
  for (let i = 0; i < pos.count; i++) {
    const seg = Math.floor(i / 17) / 40;
    const center = curve.getPointAt(seg); // TubeGeometry spaces its rings by arc length
    at.fromBufferAttribute(pos, i).sub(center).multiplyScalar(1 - 0.35 * seg).add(center);
    pos.setXYZ(i, at.x, at.y, at.z);
  }
  tube.computeVertexNormals();
  group.add(new THREE.Mesh(tube, soft(C.tail)));
  const end = new THREE.Mesh(new THREE.SphereGeometry(7.5 * 0.65, 16, 12), soft(C.tail));
  end.position.copy(p2);
  group.add(end);
  const fluke = puffy("M111 79C96 76 91 64 95 55C104 55 110 60 112 67C114 59 121 54 130 55C132 66 125 77 111 79Z", 1.2, 1.6, soft(C.fluke));
  fluke.position.z = -16;
  group.add(fluke);
  return group;
}

function fins(up: boolean) {
  const group = named(new THREE.Group(), up ? "fins-up" : "fins-down");
  const material = soft(C.fin);
  const left = puffy("M19 84C8 84 2 94 4 103C13 106 23 100 25 92Z", 1.5, 2.4, material);
  group.add(pivot(left, 22, 90, 0, Y_AXIS, 0.5).translateZ(14));
  if (up) {
    const right = puffy("M99 82C110 82 119 73 118 62C108 59 97 68 95 77Z", 1.5, 2.4, material);
    // Raised to wave, so it sits further forward than the resting fins and stays in view.
    group.add(named(pivot(right, 97, 80, 0, Y_AXIS, -0.25).translateZ(24), "wave-fin"));
  } else {
    const right = puffy("M101 84C112 84 118 94 116 103C107 106 97 100 95 92Z", 1.5, 2.4, material);
    group.add(pivot(right, 98, 90, 0, Y_AXIS, -0.5).translateZ(14));
  }
  return group;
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
    const geo = new THREE.ShapeGeometry(shape, 24);
    const pos = geo.attributes.position;
    for (let i = 0; i < pos.count; i++) {
      const p = onBody(pos.getX(i) + 60, -pos.getY(i), 0.25).point;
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
      pos.setZ(i, pos.getZ(i) - 36 + spread * x * x);
    }
    geo.computeVertexNormals();
    group.add(new THREE.Mesh(geo, soft(C.cape, { side: THREE.DoubleSide, sheen: 0.8, sheenColor: new THREE.Color("#fff0fa") })));
  } else if (prop === "key") {
    const gold = new THREE.MeshPhysicalMaterial({ color: "#f2b743", metalness: 0.35, roughness: 0.3, clearcoat: 0.6 });
    const z = 26;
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
    const z = 26;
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
    const z = 30;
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
    const box = new THREE.Mesh(new RoundedBoxGeometry(52, 30, 26, 4, 5), card);
    box.position.copy(v(60, 107, 24));
    group.add(box);
    const seam = soft("#a8682f", { sheen: 0 });
    const lid = new THREE.Mesh(new RoundedBoxGeometry(53, 2, 27, 2, 0.8), seam);
    lid.position.copy(v(60, 102, 24));
    group.add(lid);
    const tape = new THREE.Mesh(new RoundedBoxGeometry(5, 12, 27.2, 2, 0.8), soft("#f6d3ae", { sheen: 0 }));
    tape.position.copy(v(60, 97, 24));
    group.add(tape);
  } else if (prop === "calendar") {
    const z = 26;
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
    holder.position.copy(v(94, 68, 26));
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
  figure.add(body(), tail(), spout(), fins(false), fins(true));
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
