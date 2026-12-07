// Runs in headless Chromium. Renders Nura's layers and exports the GLB for scripts/nura3d/render.ts.
import * as THREE from "three";
import { RoomEnvironment } from "three/addons/environments/RoomEnvironment.js";
import { GLTFExporter } from "three/addons/exporters/GLTFExporter.js";
import { buildNura } from "../../src/lib/nura/three/model";
import type { Mood, Prop } from "../../src/lib/nura/Nura.svelte";

// The frame, in Nura.svelte's 120×120 units: 14 extra on every side for the spout, tail, cape and props.
export const FRAME = { min: -14, max: 134 };

const renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true, preserveDrawingBuffer: true });
renderer.setClearColor(0x000000, 0);
renderer.toneMapping = THREE.NeutralToneMapping;
renderer.toneMappingExposure = 1;
renderer.shadowMap.enabled = true;
renderer.shadowMap.type = THREE.PCFSoftShadowMap;
document.body.appendChild(renderer.domElement);

const scene = new THREE.Scene();
const pmrem = new THREE.PMREMGenerator(renderer);
scene.environment = pmrem.fromScene(new RoomEnvironment(), 0.04).texture;
scene.environmentIntensity = 0.6;

// Light from the top left, like the highlight in the 2D gradient.
const key = new THREE.DirectionalLight("#fff8f0", 2.1);
key.position.set(-70, 110, 150);
key.castShadow = true;
key.shadow.mapSize.set(2048, 2048);
key.shadow.radius = 6;
key.shadow.bias = -0.0008;
key.shadow.normalBias = 0.4;
Object.assign(key.shadow.camera, { left: -90, right: 90, top: 30, bottom: -150, near: 1, far: 500 });
scene.add(key);
const rim = new THREE.DirectionalLight("#cfe8ff", 0.9);
rim.position.set(120, 40, -80);
scene.add(rim);
scene.add(new THREE.HemisphereLight("#ffffff", "#b9b0e6", 0.55));

const nura = buildNura();
scene.add(nura.root);

const half = (FRAME.max - FRAME.min) / 2;
const middle = (FRAME.min + FRAME.max) / 2; // 60, the middle of the 2D drawing
const camera = new THREE.OrthographicCamera(-half, half, half, -half, 1, 1000);

type Layer = { mood: Mood | null; prop: Prop; size: number; yaw?: number; pitch?: number };

/** Renders one layer as a PNG data URL: Nura in a mood, or (with mood null) just a prop. */
function render({ mood, prop, size, yaw = 0, pitch = 0 }: Layer) {
  renderer.setPixelRatio(1);
  renderer.setSize(size, size, false);
  nura.pose(mood ?? "happy", prop);
  // A prop layer keeps Nura in the depth buffer only, so the parts of the prop she hides stay hidden.
  // Her flippers are left out of it: they change with the mood, and the prop layer is shared by every mood.
  nura.root.getObjectByName("figure")!.traverse((o) => {
    const mesh = o as THREE.Mesh;
    if (mesh.isMesh) (mesh.material as THREE.Material).colorWrite = mood !== null;
  });
  if (mood === null) for (const name of ["fins-up", "fins-down"]) nura.root.getObjectByName(name)!.visible = false;
  // Orbit around the middle of the drawing.
  const target = new THREE.Vector3(middle - 60, -middle, 0);
  const distance = 400;
  camera.position.set(
    target.x + distance * Math.sin(yaw) * Math.cos(pitch),
    target.y + distance * Math.sin(pitch),
    distance * Math.cos(yaw) * Math.cos(pitch),
  );
  camera.lookAt(target);
  camera.updateProjectionMatrix();
  renderer.render(scene, camera);
  return renderer.domElement.toDataURL("image/png");
}

async function glb(): Promise<string> {
  nura.pose("happy", null);
  // Export with everything visible so every mood and prop is in the file; viewers toggle nodes by name.
  const hidden: THREE.Object3D[] = [];
  nura.root.traverse((o) => {
    if (!o.visible) {
      hidden.push(o);
      o.visible = true;
    }
  });
  const exporter = new GLTFExporter();
  const result = (await exporter.parseAsync(nura.root, { binary: true, onlyVisible: false })) as ArrayBuffer;
  for (const o of hidden) o.visible = false;
  let text = "";
  const bytes = new Uint8Array(result);
  for (let i = 0; i < bytes.length; i += 0x8000) text += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(text);
}

Object.assign(window, { nura3d: { render, glb, frame: FRAME } });
