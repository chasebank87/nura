<script lang="ts">
  import { changeText, href, period, percent, show, type Figure, type Request } from "./api";
  import LeftOut from "./LeftOut.svelte";
  let { figure, request, ondetails }: { figure: Figure; request: Request; ondetails: (f: Figure) => void } = $props();
</script>

<section class="card figure" aria-label={figure.label}>
  <h3 class="text-muted-foreground text-sm font-semibold">{figure.label}</h3>
  <p><a class="text-3xl font-extrabold hover:underline" href={href(request, figure)} aria-label="{figure.label}: {show(figure)}. Open the list">{show(figure)}</a></p>
  {#if figure.base}<p class="text-sm font-semibold">{figure.ids.length.toLocaleString()} of {figure.base.length.toLocaleString()}, {percent(figure.percent)}</p>{/if}
  <p class="text-muted-foreground text-sm">{period(figure)}</p>
  {#if figure.change}<p class="text-sm font-semibold">{changeText(figure)}</p>{/if}
  <LeftOut {figure} {request} />
  <button type="button" class="pill how" onclick={() => ondetails(figure)} aria-label="How {figure.label} is calculated">How it's calculated</button>
</section>

<style>
  .figure { display: grid; align-content: start; gap: 4px; }
  .how { justify-self: start; margin-top: 8px; background: var(--secondary); }
</style>
