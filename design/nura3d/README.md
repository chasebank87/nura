# Nura in 3D

A 3D model of Nura, built in code from the 2D Nura in `src/lib/nura/Nura.svelte`.
A point (x, y) in that component's 120 × 120 drawing is the point (x − 60, −y) in the model, so her face, flippers, tail and props sit where they do in 2D.

## Where the app uses it

`Nura.svelte` shows the 3D Nura at 100 px and up: setup, the lock screen, the Today scene, section heroes, empty states and the scan screens.
Below 100 px she stays 2D, as in the sidebar, the status pill and inline notes. The favicon and the app icon are 2D too.

## Files

- `src/lib/nura/three/sdf.ts` holds the signed distance fields and the surface-nets mesher.
- `src/lib/nura/three/model.ts` sculpts her from soft ellipsoids and round cones blended together: a round melon (forehead), a short snout under the smile, full cheeks and belly, and paddle flippers. Her body runs on behind her as a whale's does, narrowing to the tail stock and curling up at her lower right into a two-lobed fluke. It colors the skin from the 2D gradient and darkens the creases with ambient occlusion from the field. Every mood and prop is a named node.
- `scripts/nura3d/render.ts` renders the layers the app uses and exports the GLB. Run `bun run nura3d [work dir]`. It needs `cwebp` and a local Chromium or Chrome (set `CHROME_PATH`, or use Playwright's download). A run takes about 30 seconds.
- `static/nura/3d/` holds the rendered layers as 640 × 640 WebP with transparency, one per mood and one per prop, about 130 KB in all.
- `src/lib/nura/Nura3d.svelte` stacks those layers. It takes the same `mood`, `prop` and `size` as `Nura.svelte`.
- `design/nura3d/nura.glb` is the whole model for other uses, such as marketing art or a live viewer. The app does not bundle it.
- `compare.webp` shows the 2D and 3D Nura side by side on the dark and light themes. `mockup.webp` shows app screens before and after the swap. `turntable.webp` is a turntable rendered from the GLB.

## How the app shows it

The app runs no WebGL. Each 3D Nura is two or three `<img>` tags. The cape layer goes under the mood layer, and any other prop goes on top.
The layers are rendered from a slight three-quarter view, 11° to the side and 6° from above, so her shape reads as 3D.
Props sit in front of both flipper poses, so one prop layer works with every mood.

The 2D Nura blinks, follows the pointer with her eyes, and waves her flipper. The 3D layers are still images, so the whole stack breathes instead.

## GLB nodes

Show `figure`, then pick one of each set:

- skin: `fins-down` for most moods, or `fins-up` for wave and joy. Each is the whole body with its flippers and tail.
- face: `face-happy`, `face-wave`, `face-joy`, `face-sleep`, `face-worry`, `face-think`
- `dream` (the "z z") for sleep only
- under `props`: `prop-key`, `prop-cape`, `prop-box`, `prop-book`, `prop-calendar`, `prop-glass`, `prop-wrench`

The file stores 16-bit vertices with `KHR_mesh_quantization`, which Three.js, Blender and most glTF viewers read.
