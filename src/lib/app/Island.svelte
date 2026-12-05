<script lang="ts">
  import Nura from "$lib/nura/Nura.svelte";
  import { Button } from "$lib/components/ui/button";
  import { ago, backups, type BackupStatus } from "$lib/settings/api";
  import { prefs } from "$lib/settings/prefs.svelte";
  import { vault } from "$lib/vault/api";
  import { undo, undos } from "./call";
  import { instant, plural } from "./format";
  import { Loaded } from "./load.svelte";
  // The state of the vault, always in words. It opens to a few facts and what can be undone.
  const status = new Loaded(backups.status);
  let open = $state(false);
  let root = $state<HTMLElement>();
  let button = $state<HTMLButtonElement>();
  const recent = $derived(open ? undos.list().slice(0, 5) : []);

  function say(s: BackupStatus | undefined): string {
    if (!s) return "Vault open";
    if (s.running) return "Backing up";
    if (s.warning === "never") return "No backup yet";
    if (s.warning === "failed") return "Backup didn't work";
    if (s.warning === "damaged_documents") return "Damaged document";
    if (s.warning === "old") return "Backup is old";
    return s.last_verified ? `Backed up ${ago(s.last_verified)}` : "Vault open";
  }
  const worried = $derived(!!status.data && status.data.warning !== "none");

  function keys(event: KeyboardEvent) {
    if (event.key !== "Escape" || !open) return;
    open = false;
    button?.focus();
  }
</script>

<svelte:document onpointerdown={(e) => { if (open && !root?.contains(e.target as Node)) open = false; }} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="island" bind:this={root} onkeydown={keys} onfocusout={(e) => { if (e.relatedTarget && !root?.contains(e.relatedTarget as Node)) open = false; }}>
  <button type="button" class="status" bind:this={button} aria-expanded={open} aria-controls="vault-status" onclick={() => (open = !open)}>
    <Nura mood={worried ? "worry" : "happy"} size={30} /><span>{say(status.data)}</span>
  </button>
  {#if open}
    <div id="vault-status" class="panel-in">
      <p><i class="lite" aria-hidden="true"></i><span>Vault open</span><Button size="sm" variant="secondary" onclick={() => vault.lock()}>Lock</Button></p>
      <p><i class="lite" aria-hidden="true"></i><span>Locks after {plural(prefs.idle_minutes, "idle minute")}</span></p>
      <p><i class="lite" class:off={worried} aria-hidden="true"></i><span>{status.data?.last_verified ? `Backup verified ${instant(status.data.last_verified)}` : "No verified backup"}</span><Button size="sm" variant="secondary" href="/settings/backup" onclick={() => (open = false)}>Open</Button></p>
      {#if recent.length}
        <h2>Changes since you unlocked</h2>
        {#each recent as c (c.batch)}<p><span>{c.label}</span><Button size="sm" variant="secondary" aria-label="Undo: {c.label}" onclick={() => { open = false; void undo(c.batch); }}>Undo</Button></p>{/each}
      {/if}
    </div>
  {/if}
</div>

<style>
  .island { position: relative; z-index: 4; flex: none; }
  .status { display: flex; align-items: center; gap: 8px; min-height: 42px; padding: 4px 16px 4px 8px; border-radius: 99px; background: var(--card); color: var(--muted-foreground); font-size: 14px; font-weight: 600; white-space: nowrap; box-shadow: var(--shadow-rest); transition: background-color 0.15s, color 0.15s, scale 0.5s var(--ease-blubber); }
  .status[aria-expanded="true"] { background: color-mix(in srgb, var(--section) 8%, var(--card)); color: var(--foreground); }
  @media (hover: hover) { .status:hover { background: color-mix(in srgb, var(--section) 8%, var(--card)); color: var(--foreground); } }
  .panel-in { position: absolute; right: 0; top: calc(100% + 8px); display: grid; gap: 10px; width: 320px; padding: 16px; border-radius: 28px; background: var(--popover); box-shadow: var(--shadow-float); animation: pop 0.35s cubic-bezier(0.3, 1.6, 0.5, 1); transform-origin: 85% 0; }
  .panel-in p { display: flex; align-items: center; gap: 10px; }
  .panel-in span { flex: 1; min-width: 0; overflow-wrap: anywhere; }
  .lite { flex: none; width: 10px; height: 10px; border-radius: 50%; background: var(--good); }
  .off { background: var(--warn); }
  @keyframes pop { from { opacity: 0; transform: scale(0.92); } }
  /* Phones: just Nura in the pill, so the search box keeps its room. The words stay for screen readers. */
  @container page (width < 500px) {
    .status { padding: 4px 8px; }
    .status span { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
    .panel-in { width: min(320px, calc(100vw - 24px)); }
  }
  @media (pointer: coarse) { .status { min-height: 44px; } }
  @media (prefers-reduced-motion: reduce) { .status { transition: none; } .panel-in { animation: none; } }
</style>
