<script lang="ts">
  import { instant } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import * as Dialog from "$lib/components/ui/dialog";
  import { changeText, href, percent, period, records, show, type Figure, type Request } from "./api";
  // How a figure is made. The lists it opens reproduce the value.
  let { figure = $bindable(), request, at }: { figure: Figure | undefined; request: Request; at: number } = $props();
</script>

<Dialog.Root open={!!figure} onOpenChange={(open) => { if (!open) figure = undefined; }}>
  <Dialog.Content>
    {#if figure}
      {@const f = figure}
      <Dialog.Header>
        <Dialog.Title>{f.label}</Dialog.Title>
        <Dialog.Description>{f.how}</Dialog.Description>
      </Dialog.Header>
      <dl class="facts">
        <dt>Value</dt><dd>{show(f)}</dd>
        {#if f.base}<dt>Share</dt><dd>{f.ids.length.toLocaleString()} of {f.base.length.toLocaleString()}, {percent(f.percent)}</dd>{/if}
        <dt>Formula</dt><dd>{f.formula_name}</dd>
        <dt>Period</dt><dd>{period(f)}</dd>
        <dt>Counted</dt><dd>{records(f.kind, f.ids.length)}</dd>
        {#if f.estimated?.length}<dt>Estimated</dt><dd>{f.estimated.length.toLocaleString()} from stand-in amounts</dd>{/if}
        {#each f.left_out as l (l.reason)}<dt>Left out</dt><dd>{l.ids.length.toLocaleString()} {l.label}</dd>{/each}
        {#if f.change}<dt>Change</dt><dd>{changeText(f)}</dd>{#if f.change.left_out}<dt>Left out then</dt><dd>{f.change.left_out.toLocaleString()}</dd>{/if}{/if}
        <dt>Last calculated</dt><dd>{instant(at)}</dd>
      </dl>
      <div class="flex flex-wrap gap-2">
        {#if f.ids.length}<Button href={href(request, f)}>Open the {records(f.kind, f.ids.length)}</Button>{/if}
        {#if f.base?.length}<Button variant="secondary" href={href(request, f, "base")}>Open the {records(f.kind, f.base.length)} it is a share of</Button>{/if}
        {#each f.left_out as l (l.reason)}<Button variant="secondary" href={href(request, f, l.reason)}>Open {l.ids.length.toLocaleString()} {l.label}</Button>{/each}
        <Button variant="ghost" onclick={() => (figure = undefined)}>Close</Button>
      </div>
    {/if}
  </Dialog.Content>
</Dialog.Root>
