<script lang="ts">
  import Hero from "$lib/app/Hero.svelte";
  import { here } from "$lib/app/device";
  import { plural } from "$lib/app/format";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { instant } from "$lib/app/format";
  import { backups, bytes, settings, type Snapshot } from "$lib/settings/api";
  import PassphraseAsk from "$lib/settings/PassphraseAsk.svelte";
  import SettingsNav from "$lib/settings/SettingsNav.svelte";
  const usage = new Loaded(settings.storage);
  const snapshots = new Loaded(backups.snapshots);
  let target = $state<Snapshot>();
  let returning = $state(false);
</script>

<Hero title="Storage" />
<SettingsNav />
<Section from={usage}>
  {#snippet children(u)}
    <section class="card">
      <h2>On {here}</h2>
      <p class="my-2 text-4xl font-extrabold">{bytes(u.records + u.documents + u.replaced + u.other)}</p>
      <dl class="facts">
        <dt>Documents</dt><dd>{bytes(u.documents)}, {plural(u.document_files, "file")}</dd>
        <dt>Records and plan data</dt><dd>{bytes(u.records)}</dd>
        <dt>Replaced vaults</dt><dd>{bytes(u.replaced)}</dd>
        <dt>Keys and working files</dt><dd>{bytes(u.other)}</dd>
        <dt>Free on this disk</dt><dd>{bytes(u.free)}</dd>
      </dl>
      <p class="text-muted-foreground mt-4 text-sm">Backups in the folder you chose are not counted here.</p>
      <div class="mt-4 flex flex-wrap gap-2">
        <Button variant="secondary" href="/settings/trash">Open Trash</Button>
        {#if u.replaced > 0}<Button variant="secondary" href="/settings/backup">See replaced vaults</Button>{/if}
      </div>
    </section>
  {/snippet}
</Section>
<Section from={snapshots}>
  {#snippet children(list)}
    {#if list.length > 0}
      <section class="card">
        <h2>Copies from an update</h2>
        <p class="text-muted-foreground text-sm">Nura copies your encrypted records before an update changes how they are stored. A copy is kept for 7 days.</p>
        <ul class="mt-2 grid gap-3">
          {#each list as s (s.at)}
            <li class="flex flex-wrap items-center gap-3 border-t pt-3">
              <p class="min-w-60 flex-1"><b>{s.replaced ? "Before you restored a copy" : "Before an update"}, {instant(s.at)}</b><br /><span class="text-muted-foreground text-sm">{bytes(s.size)}, removed after {instant(s.delete_after)}</span></p>
              <Button size="sm" variant="secondary" onclick={() => { target = s; returning = true; }}>Go back to this copy</Button>
            </li>
          {/each}
        </ul>
      </section>
    {/if}
  {/snippet}
</Section>

<PassphraseAsk bind:open={returning} title="Go back to this copy?" action="Go back" detail="Your records go back to {target ? instant(target.at) : 'that time'}, and later changes are undone. Nura locks right away. It keeps your current records for 7 days so you can switch back. Trash and document cleanup pause for those 7 days."
  run={async (p) => { if (target) await backups.restoreSnapshot(target.at, p); }} />
