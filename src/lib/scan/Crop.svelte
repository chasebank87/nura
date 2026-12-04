<script lang="ts">
  import type { Page, Spot } from "./api";
  // The part of the page that a value was read from.
  let { page, spot, url, label, height = 52 }: { page: Page; spot: Spot; url: string; label: string; height?: number } = $props();

  // Both directions are measured in page widths.
  const pad = $derived(spot.h * 0.45);
  const scale = $derived(Math.min(height / (spot.h + pad * 2), 460 / (spot.w + pad * 2)));
</script>

<span class="crop" role="img" aria-label="Picture of {label} on the page" style="width:{(spot.w + pad * 2) * scale}px;height:{(spot.h + pad * 2) * scale}px">
  <img src={url} alt="" style="width:{scale}px;height:{((page.height ?? 1) / (page.width ?? 1)) * scale}px;left:{-(spot.x - pad) * scale}px;top:{-(spot.y - pad) * scale}px" />
</span>

<style>
  .crop { position: relative; display: block; max-width: 100%; overflow: hidden; border-radius: 12px; background: #fff; border: 2px solid var(--warn); }
  img { position: absolute; max-width: none; }
</style>
