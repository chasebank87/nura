<script lang="ts">
  import { todayText } from "$lib/app/format";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { keepFresh } from "$lib/tasks/api";
  import { changeText, href, reports, show, type Figure, type Request } from "./api";
  import FigureDetails from "./FigureDetails.svelte";
  import LeftOut from "./LeftOut.svelte";
  // The money card on Today. It stays away until there is a policy.
  const make = (): Request => ({ report: "overview", from: `${todayText().slice(0, 4)}-01-01`, to: todayText(), group: null, status: null });
  let request = $state.raw(make());
  const book = new Loaded(() => reports.run((request = make())));
  $effect(() => keepFresh(book.reload));
  const keys = ["in_force", "run_rate", "commission", "pending"];
  const labels: Record<string, string> = { in_force: "policies in force", run_rate: "expected residual a month", commission: "expected commission this year", pending: "pending policies" };
  let details = $state<Figure>();
</script>

<Section from={book}>
  {#snippet children(r)}
    {@const figures = r.figures.filter((f) => keys.includes(f.key))}
    {#if r.figures.some((f) => f.kind === "policy" && (f.ids.length || f.left_out.length))}
      <section class="card" aria-labelledby="book">
        <div class="flex items-center gap-2"><h2 id="book" class="flex-1">Your book</h2><Button size="sm" variant="secondary" href="/reports">Reports</Button></div>
        {#each figures as f (f.key)}
          <div class="mt-3">
            <p><a class="text-3xl font-extrabold hover:underline" href={href(request, f)} aria-label="{f.label}: {show(f)}. Open the list">{show(f)}</a></p>
            <p class="text-muted-foreground text-sm">{labels[f.key]}. <button type="button" class="underline" onclick={() => (details = f)} aria-label="How {f.label} is calculated">How it's calculated</button></p>
            {#if f.change}<p class="text-sm font-semibold">{changeText(f)}</p>{/if}
            <LeftOut figure={f} {request} />
          </div>
        {/each}
        <FigureDetails bind:figure={details} {request} at={r.calculated_at} />
      </section>
    {/if}
  {/snippet}
</Section>
