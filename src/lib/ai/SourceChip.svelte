<script lang="ts">
  // A figure's source chip on a comparison card: the `src_` handle, filled in on the device, and its contract year.
  import { call } from "$lib/app/call";

  type Rendered = { kind: "source"; chip: { label: string } } | { kind: string; text?: string };
  let { conversation, handle, year }: { conversation: string; handle: string; year: number } = $props();
  let label = $state("");

  $effect(() => {
    const asked = handle;
    void call<Rendered>("ai_render_token", { conversation, token: asked, reveal: false }).then(
      (r) => { if (asked === handle) label = "chip" in r ? r.chip.label : "CMS"; },
      () => { if (asked === handle) label = "CMS"; },
    );
  });
</script>

<span class="src">{label || "CMS"} · {year}</span>

<style>
  .src { display: inline-flex; align-items: center; padding: 0 8px; border-radius: var(--pebble-1); background: var(--muted); color: var(--muted-foreground); font-size: 11px; font-weight: 700; white-space: nowrap; }
</style>
