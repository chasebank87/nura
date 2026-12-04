<script lang="ts">
  import { onMount } from "svelte";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import Ask from "./Ask.svelte";
  import { call } from "./call";
  import { addView, parseViews, sameView, type SavedView } from "./views";
  // Named filters, sorting and search for one list, kept encrypted.
  let { name, now, apply }: { name: string; now: unknown; apply: (state: never) => void } = $props();

  const uid = $props.id();
  let views = $state.raw<SavedView[]>([]);
  let naming = $state(false);
  let label = $state("");
  let problem = $state("");
  const current = $derived(views.find((v) => sameView(v.state, now)));
  const key = $derived(`views:${name}`);

  onMount(async () => {
    views = parseViews(await call<string | null>("draft_load", { key }).catch(() => null));
  });

  async function store(next: SavedView[]) {
    try {
      await call("draft_save", { key, body: next.length ? JSON.stringify(next) : null });
      views = next;
      return true;
    } catch {
      problem = "The view wasn't saved. Try again.";
      return false;
    }
  }
</script>

<div class="flex flex-wrap gap-1.5" role="group" aria-label="Saved views">
  {#each views as v (v.label)}<button type="button" class="pill saved" aria-pressed={current === v} onclick={() => apply(v.state as never)}>{v.label}</button>{/each}
  {#if current}<button type="button" class="pill" onclick={() => store(views.filter((v) => v !== current))}>Remove view</button>
  {:else}<button type="button" class="pill" onclick={() => { label = problem = ""; naming = true; }}>Save view</button>{/if}
</div>
{#if problem && !naming}<p class="problem text-destructive" role="alert">{problem}</p>{/if}

<Ask bind:open={naming} title="Save this view" detail="It keeps the search, filters, sorting and layout you see now. A view with the same name is replaced." action="Save view" disabled={!label.trim()}
  onconfirm={() => store(addView(views, label, now))}>
  <div class="grid gap-1.5"><Label for="{uid}-name">Name</Label><Input id="{uid}-name" maxlength={40} bind:value={label} autocomplete="off" /></div>
  <p class="problem text-destructive" role="alert">{problem}</p>
</Ask>

