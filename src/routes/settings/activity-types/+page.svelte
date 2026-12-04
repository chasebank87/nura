<script lang="ts">
  import { types, type Type } from "$lib/activities/api";
  import TypeForm from "$lib/activities/TypeForm.svelte";
  import TypeIcon from "$lib/activities/TypeIcon.svelte";
  import { act } from "$lib/app/call";
  import Ask from "$lib/app/Ask.svelte";
  import Chip from "$lib/app/Chip.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { plural } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import SettingsNav from "$lib/settings/SettingsNav.svelte";

  const list = new Loaded(types.list);
  let editing = $state<string | null>(null);
  let asking = $state(false);
  let target = $state<Type>();

  function ask(type: Type) {
    target = type;
    asking = true;
  }

  async function confirm() {
    const type = target!;
    const receipt = type.used ? await act(() => types.setActive(type.id, false), "Type is inactive") : await act(() => types.remove(type.id), "Moved to Trash");
    return receipt !== null;
  }
</script>

<Hero title="Activity types" detail="What you can choose when you log an activity.">
  {#snippet actions()}<Button onclick={() => (editing = "new")}>New type</Button>{/snippet}
</Hero>
<SettingsNav />
{#if editing === "new"}<TypeForm done={() => (editing = null)} />{/if}
<Section from={list}>
  {#snippet children(all)}
    {#each all as t (t.id)}
      {#if editing === t.id}
        <TypeForm type={t} done={() => (editing = null)} />
      {:else}
        <section class="card flex flex-wrap items-center gap-3">
          <TypeIcon icon={t.icon} color={t.color} />
          <div class="min-w-40 flex-1"><h2>{t.name}</h2><p class="text-muted-foreground text-sm">{[t.description, t.used ? `Used ${plural(t.used, "time")}` : "Not used yet"].filter(Boolean).join(". ")}</p></div>
          <Chip tone={t.active ? "good" : "plain"}>{t.active ? "Active" : "Inactive"}</Chip>
          <Button size="sm" variant="secondary" onclick={() => (editing = t.id)} aria-label="Edit {t.name}">Edit</Button>
          <Button size="sm" variant="secondary" aria-label="Make {t.name} {t.active ? 'inactive' : 'active'}" onclick={() => act(() => types.setActive(t.id, !t.active), t.active ? "Type is inactive" : "Type is active")}>{t.active ? "Make inactive" : "Make active"}</Button>
          <Button size="sm" variant="ghost" aria-label="Delete {t.name}" onclick={() => ask(t)}>Delete</Button>
        </section>
      {/if}
    {:else}
      <section class="card"><Empty title="No types" detail="Add one so you can log activities."><Button onclick={() => (editing = "new")}>New type</Button></Empty></section>
    {/each}
  {/snippet}
</Section>
{#if target}
  {#if target.used}
    <Ask bind:open={asking} title="{target.name} can't be deleted" detail="{plural(target.used, 'activity uses', 'activities use')} it, counting any in Trash. You can make it inactive, so it can't be chosen again and past activities keep it." action="Make inactive" disabled={!target.active} onconfirm={confirm} />
  {:else}
    <Ask bind:open={asking} title="Move {target.name} to Trash?" detail="You can restore it for 30 days." action="Move to Trash" danger onconfirm={confirm} />
  {/if}
{/if}
