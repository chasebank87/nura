// Renders Nura's 3D layers and GLB. Run: bun scripts/nura3d/render.ts [work dir]
// Writes static/nura/3d/<mood>.webp, static/nura/3d/<prop>.webp and design/nura3d/nura.glb.
// Needs cwebp and a local Chromium or Chrome (CHROME_PATH, or Playwright's download).
import { chromium } from "playwright-core";
import { NodeIO } from "@gltf-transform/core";
import { ALL_EXTENSIONS } from "@gltf-transform/extensions";
import { dedup, prune, quantize, simplify, weld } from "@gltf-transform/functions";
import { MeshoptSimplifier } from "meshoptimizer";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { MOODS, PROPS } from "../../src/lib/nura/three/model";

const root = resolve(import.meta.dir, "../..");
const work = process.argv[2] ? resolve(process.argv[2]) : mkdtempSync(join(tmpdir(), "nura3d-"));
const out = join(root, "static/nura/3d");
const design = join(root, "design/nura3d");
// Rendered at twice the stored size, then scaled down, for smooth edges.
const STORED = 640;
// A slight three-quarter view from a little above, so her melon, snout and tail curl read as 3D.
const VIEW = { yaw: 0.2, pitch: 0.1 };
// What page.ts puts on window.
type Page = { nura3d: { render(layer: { mood: string | null; prop: string | null; size: number; yaw: number; pitch: number }): string; glb(): Promise<string> } };
mkdirSync(work, { recursive: true });
mkdirSync(out, { recursive: true });
mkdirSync(design, { recursive: true });

const built = await Bun.build({ entrypoints: [join(import.meta.dir, "page.ts")], format: "iife", minify: true, target: "browser" });
if (!built.success) throw new AggregateError(built.logs, "Building the render page failed");
writeFileSync(join(work, "page.js"), await built.outputs[0].text());
writeFileSync(join(work, "page.html"), '<!doctype html><meta charset="utf-8"><body style="margin:0"><script src="page.js"></script>');

const browser = await chromium.launch({
  executablePath: process.env.CHROME_PATH || undefined,
  args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"],
});
try {
  const page = await browser.newPage();
  // Fail on the page's first error, such as no WebGL, instead of waiting out a timeout.
  const failed = new Promise<never>((_, reject) => page.on("pageerror", (e) => reject(new Error(`Render page: ${e.message}`))));
  await page.goto(`file://${join(work, "page.html")}`);
  failed.catch(() => {}); // handled through guard() below
  const guard = <T>(work: Promise<T>) => Promise.race([work, failed]);
  await guard(page.waitForFunction(() => "nura3d" in window));

  async function layer(name: string, mood: string | null, prop: string | null) {
    const url = await guard(page.evaluate(([mood, prop, size, view]) => (window as unknown as Page).nura3d.render({ mood, prop, size, ...view }), [mood, prop, STORED * 2, VIEW] as const));
    const png = join(work, `${name}.png`);
    writeFileSync(png, Buffer.from(url.split(",")[1], "base64"));
    const webp = join(out, `${name}.webp`);
    const run = Bun.spawnSync(["cwebp", "-quiet", "-q", "86", "-alpha_q", "100", "-m", "6", "-resize", `${STORED}`, `${STORED}`, png, "-o", webp]);
    if (run.exitCode) throw new Error(`cwebp failed for ${name}: ${run.stderr}`);
    console.log(`${name}.webp ${(Bun.file(webp).size / 1024).toFixed(1)} KB`);
  }

  for (const mood of MOODS) await layer(mood, mood, null);
  for (const prop of PROPS) await layer(prop, null, prop);

  const glb = await guard(page.evaluate(() => (window as unknown as Page).nura3d.glb()));
  // Shared meshes, fewer triangles and 16-bit vertices (KHR_mesh_quantization, which every glTF viewer reads) keep the file small.
  const io = new NodeIO().registerExtensions(ALL_EXTENSIONS);
  const doc = await io.readBinary(new Uint8Array(Buffer.from(glb, "base64")));
  await MeshoptSimplifier.ready;
// The sculpted skin is dense for smooth renders; half the triangles is plenty for other uses of the file.
await doc.transform(dedup(), weld(), simplify({ simplifier: MeshoptSimplifier, ratio: 0.5, error: 0.0005 }), quantize(), prune());
  writeFileSync(join(design, "nura.glb"), await io.writeBinary(doc));
  console.log(`nura.glb ${(Bun.file(join(design, "nura.glb")).size / 1024).toFixed(1)} KB`);
  console.log(`Work files in ${work}`);
} finally {
  await browser.close();
}
