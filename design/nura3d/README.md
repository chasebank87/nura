# Nura in 3D

A 3D model of Nura, built in code from the same shapes and colors as `src/lib/nura/Nura.svelte`.
A point (x, y) in that component's 120 × 120 drawing is the point (x − 60, −y) in the model, so the front view lines up with the 2D Nura.

## Files

- `src/lib/nura/three/model.ts` builds the model with Three.js. Every mood and prop is a named node.
- `scripts/nura3d/render.ts` renders the layers the app uses and exports the GLB. Run `bun run nura3d [work dir]`. It needs `cwebp` and a local Chromium or Chrome (set `CHROME_PATH`, or use Playwright's download).
- `static/nura/3d/` holds the rendered layers, 640 × 640 WebP with transparency. There is one image per mood and one per prop, 108 KB in all.
- `src/lib/nura/Nura3d.svelte` stacks those layers. It takes the same `mood`, `prop` and `size` as `Nura.svelte`, so a call site can switch by changing the import.
- `design/nura3d/nura.glb` is the whole model for other uses, such as marketing art or a live viewer. It is not bundled with the app.
- `compare.webp` shows the 2D and 3D Nura side by side on the dark and light themes. `turntable.webp` is a turntable rendered from the GLB.

## How the app shows it

The app runs no WebGL. Each 3D Nura is two or three `<img>` tags. The cape layer goes under the mood layer, and any other prop goes on top.
Prop layers are rendered with Nura in the depth buffer, so the parts of a prop that she hides stay hidden.

The 2D Nura moves her eyes toward the pointer, blinks, and waves her flipper. The 3D layers are still images, so only the whole stack breathes. Callers keep `size <= 64` still, as before.

## GLB nodes

Show `figure`, then pick one of each set:

- face: `face-happy`, `face-wave`, `face-joy`, `face-sleep`, `face-worry`, `face-think`
- flippers: `fins-up` for wave and joy, `fins-down` for the other moods
- `dream` (the "z z") for sleep only
- under `props`: `prop-key`, `prop-cape`, `prop-box`, `prop-book`, `prop-calendar`, `prop-glass`, `prop-wrench`

The file stores 16-bit vertices with `KHR_mesh_quantization`, which Three.js, Blender and most glTF viewers read.
