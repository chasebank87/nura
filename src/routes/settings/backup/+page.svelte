<script lang="ts">
  import { toast } from "svelte-sonner";
  import Chip from "$lib/app/Chip.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { ios } from "$lib/app/device";
  import Hero from "$lib/app/Hero.svelte";
  import { changed } from "$lib/app/call";
  import { instant, plural } from "$lib/app/format";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { ago, backups, bytes, say, type Backup, type BackupStatus, type Chosen, type Replaced, type Schedule } from "$lib/settings/api";
  import Notices from "$lib/settings/Notices.svelte";
  import PassphraseAsk from "$lib/settings/PassphraseAsk.svelte";
  import Restore from "$lib/settings/Restore.svelte";
  import SettingsNav from "$lib/settings/SettingsNav.svelte";
  import Working from "$lib/settings/Working.svelte";

  const status = new Loaded(backups.status);
  const replaced = new Loaded(backups.replaced);
  let working = $state<"" | "backup" | "check">("");
  let restoring = $state(false);
  let known = $state<Chosen | null>(null);
  let target = $state<Replaced>();
  let deleting = $state(false);
  let returning = $state(false);

  const schedules = [["off", "Off"], ["daily", "Daily"], ["weekly", "Weekly"]] as const;
  const kinds = { manual: "Manual", daily: "Daily", weekly: "Weekly" };
  const refresh = () => void changed.dispatchEvent(new Event("change"));

  // A scheduled backup runs without this page, so look again until it ends.
  $effect(() => {
    if (!status.data?.running || working) return;
    const timer = setInterval(status.reload, 2000);
    return () => clearInterval(timer);
  });

  async function attempt(work: () => Promise<unknown>, about: "vault" | "backup" = "vault") {
    try {
      return await work();
    } catch (error) {
      toast.error(say(error, about));
      return undefined;
    }
  }

  async function choose() {
    if (await attempt(backups.chooseFolder)) { toast.success("Backup folder changed"); refresh(); return true; }
    return false;
  }

  async function run(s: BackupStatus) {
    if ((!s.folder || !s.folder_available) && !(await choose())) return;
    working = "backup";
    await attempt(async () => { await backups.run(); toast.success("Backup made and checked"); });
    working = "";
    refresh();
  }

  async function check(b: Backup) {
    working = "check";
    await attempt(async () => {
      const opened = await backups.check(b.id);
      const damaged = (await backups.status()).backups.find((x) => x.id === b.id)?.damaged_documents;
      if (!opened) toast.error(`${b.name} is damaged. Don't rely on it.`);
      else if (damaged) toast.warning(`${b.name} opened, but it has ${plural(damaged, "damaged document")}.`);
      else toast.success(`${b.name} opened correctly`);
    }, "backup");
    working = "";
    refresh();
  }

  async function restore(b: Backup) {
    const chosen = (await attempt(() => backups.chooseKnown(b.id), "backup")) as Chosen | undefined;
    if (chosen) { known = chosen; restoring = true; }
  }

  async function setSchedule(s: BackupStatus, value: Schedule) {
    if (value !== "off" && !s.folder && !(await choose())) return;
    await attempt(() => backups.schedule(value));
    refresh();
  }
</script>

<Hero title="Backup" />
<SettingsNav />
<Notices action={false} />
{#if restoring}
  {#key known}<Restore chosen={known} hasVault cancel={() => { restoring = false; known = null; }} />{/key}
{/if}
<Section from={status}>
  {#snippet children(s)}
    <!-- iPhone and iPad have no folder to keep backups in, so the Mac makes them (spec, open question 11). -->
    {#if ios}
      <section class="card grid gap-3">
        <h2>Your Mac makes the backups</h2>
        <p>Turn them on in Nura on your Mac, under Settings, Backup. To bring a backup here, restore it from its file.</p>
        <div><Button variant="secondary" onclick={() => { known = null; restoring = true; }}>Restore from a file</Button></div>
      </section>
    {:else}
    <div class="split">
      <section class="card grid gap-5">
        <div class="flex flex-wrap items-center gap-3">
          <div class="min-w-40 flex-1">
            <h2>Last verified backup</h2>
            <p>{s.last_verified ? `${instant(s.last_verified)}, ${ago(s.last_verified)}` : "None yet"}</p>
          </div>
          {#if s.running}<Chip tone="info">Running now</Chip>
          {:else if s.warning !== "none"}<Chip tone="warn">Needs attention</Chip>
          {:else if s.last_verified}<Chip tone="good">Healthy</Chip>{/if}
        </div>
        <div>
          <h2>Folder</h2>
          <p class="break-words">{s.folder ?? "Not chosen yet"}</p>
          {#if s.folder && !s.folder_available}<p class="text-destructive text-sm">This folder isn't connected right now.</p>{/if}
          <Button class="mt-2" variant="secondary" onclick={choose}>{s.folder ? "Choose another folder" : "Choose a folder"}</Button>
        </div>
        <div>
          <h2 id="schedule">Schedule</h2>
          <div class="mt-2 flex flex-wrap gap-1.5" role="group" aria-labelledby="schedule">
            {#each schedules as [value, name] (value)}<button type="button" class="pill" aria-pressed={s.schedule === value} onclick={() => setSchedule(s, value)}>{name}</button>{/each}
          </div>
          <p class="text-muted-foreground mt-2 text-sm">Scheduled backups run while Nura is unlocked. A missed one runs after the next unlock. The newest 7 daily and 4 weekly ones are kept. The first one each week counts as weekly.</p>
        </div>
        <div class="flex flex-wrap gap-2">
          <Button disabled={s.running || !!working} onclick={() => run(s)}>Back up now</Button>
          <Button variant="secondary" disabled={s.running || !!working} onclick={() => { known = null; restoring = true; }}>Restore</Button>
        </div>
      </section>
      <section class="card">
        {#if s.last_verified && s.warning === "none"}<Empty mood="sleep" title="Backup verified" detail="Your newest backup opened correctly when tested." />
        {:else if s.warning === "damaged_documents"}<Empty mood="worry" title="A document is damaged" detail="Look for a good copy in an older backup, or add the file again. Then make a new backup." />
        {:else}<Empty mood="worry" title="Make a new backup" detail="Keep it on another drive, so one accident can't take both copies." />{/if}
        <p class="text-muted-foreground text-sm">A backup opens with the passphrase you have when you make it. A later passphrase change doesn't change earlier backups.</p>
      </section>
    </div>
    <section class="card">
      <h2>Backups</h2>
      {#if s.backups.length === 0}
        <p class="text-muted-foreground mt-2">No backup has been made from this vault yet.</p>
      {:else}
        <ul class="mt-2 grid gap-3">
          {#each s.backups as b (b.id)}
            <li class="flex flex-wrap items-center gap-3 border-t pt-3">
              <div class="min-w-60 flex-1">
                <b class="break-words">{b.name}</b>
                <p class="text-muted-foreground text-sm">
                  {kinds[b.kind]}, {instant(b.at)}, {bytes(b.size)}. {plural(b.customers, "customer")}, {plural(b.policies, "policy", "policies")}, {plural(b.documents, "document")}, {plural(b.records, "record")} in all.
                </p>
                {#if b.missing_documents}<p class="text-destructive text-sm">{plural(b.missing_documents, "document file was", "document files were")} already missing from the vault.</p>{/if}
                {#if b.damaged_documents}<p class="text-destructive text-sm">{plural(b.damaged_documents, "document was", "documents were")} already damaged in the vault. The rest of this backup opens.</p>{/if}
              </div>
              {#if b.damaged}<Chip tone="bad">Damaged</Chip>{:else if !b.available}<Chip>Not connected</Chip>{:else}<Chip tone="good">Verified {ago(b.checked_at)}</Chip>{/if}
              {#if b.available}
                <Button size="sm" variant="secondary" disabled={s.running || !!working} aria-label="Check {b.name}" onclick={() => check(b)}>Check</Button>
                {#if !b.damaged}<Button size="sm" variant="secondary" disabled={s.running || !!working} aria-label="Restore {b.name}" onclick={() => restore(b)}>Restore</Button>{/if}
              {/if}
            </li>
          {/each}
        </ul>
      {/if}
    </section>
    {/if}
  {/snippet}
</Section>
<Section from={replaced}>
  {#snippet children(list)}
    {#if list.length > 0}
      <section class="card">
        <h2>Replaced vaults</h2>
        <p class="text-muted-foreground text-sm">A vault that a restore replaced is kept for 30 days. It still opens with its own passphrase.</p>
        <ul class="mt-2 grid gap-3">
          {#each list as r (r.id)}
            <li class="flex flex-wrap items-center gap-3 border-t pt-3">
              <p class="min-w-60 flex-1"><b>Replaced {instant(r.at)}</b><br /><span class="text-muted-foreground text-sm">{bytes(r.size)}, removed after {instant(r.delete_after)}</span></p>
              <Button size="sm" variant="secondary" onclick={() => { target = r; returning = true; }}>Go back to this one</Button>
              <Button size="sm" variant="ghost" onclick={() => { target = r; deleting = true; }}>Delete</Button>
            </li>
          {/each}
        </ul>
      </section>
    {/if}
  {/snippet}
</Section>

{#if working}<Working title={working === "backup" ? "Backing up" : "Checking the backup"} passes={working === "backup" ? ["Writing the encrypted backup", "Opening the backup to check it"] : ["Opening the backup to check it"]} />{/if}
<PassphraseAsk bind:open={deleting} title="Delete this replaced vault?" action="Delete" detail="This can't be undone. Enter the passphrase for the vault that's open now."
  run={async (p) => { if (target) await backups.deleteReplaced(target.id, p); refresh(); }} />
<PassphraseAsk bind:open={returning} title="Go back to this vault?" action="Go back" detail="Enter the passphrase for the vault that's open now. Nura then locks and switches to the replaced vault, which opens with its own passphrase. The vault that's open now is kept for 30 days."
  run={async (p) => { if (target) await backups.returnReplaced(target.id, p); }} />
