<script lang="ts">
  import { day } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import { documents, kinds, why, type Kind, type Target } from "./api";

  let { taken, onpick }: { taken: { kind: Kind; id: string }[]; onpick: (target: Target) => void } = $props();

  const uid = $props.id();
  let text = $state("");
  let found = $state<Target[]>([]);
  let searched = $state("");
  let problem = $state("");

  $effect(() => {
    const wanted = text.trim();
    if (!wanted) return void ([found, searched, problem] = [[], "", ""]);
    const timer = setTimeout(async () => {
      try {
        const hits = await documents.targets(wanted);
        if (wanted === text.trim()) [found, searched, problem] = [hits, wanted, ""];
      } catch (error) {
        problem = why(error);
      }
    }, 120);
    return () => clearTimeout(timer);
  });

  const left = $derived(found.filter((f) => !taken.some((t) => t.kind === f.kind && t.id === f.id)));
  const detail = (t: Target) => (/^\d{4}-\d\d-\d\d$/.test(t.detail) ? day(t.detail) : t.detail);
</script>

<div class="grid gap-1.5">
  <Label for={uid}>Link to a record</Label>
  <Input id={uid} type="search" placeholder="Name of a person, plan, policy, event, task or activity" bind:value={text} autocomplete="off" />
  <div role="status">
    {#if problem}<p class="text-destructive text-sm">{problem}</p>
    {:else if searched && left.length === 0}<p class="text-muted-foreground text-sm">{found.length ? "Every match is already linked." : "No record matches."}</p>{/if}
  </div>
  {#if left.length}
    <ul class="grid max-h-64 gap-1 overflow-auto">
      {#each left as target (target.kind + target.id)}
        <li class="flex items-center gap-2">
          <span class="min-w-0 flex-1"><b class="block truncate">{target.title}</b><span class="text-muted-foreground text-sm">{kinds[target.kind].one}{target.detail ? `, ${detail(target)}` : ""}</span></span>
          <Button variant="secondary" aria-label="Link to {target.title}" onclick={() => onpick(target)}>Link</Button>
        </li>
      {/each}
    </ul>
  {/if}
</div>
