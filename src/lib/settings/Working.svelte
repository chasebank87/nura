<script lang="ts">
  import { Button } from "$lib/components/ui/button";
  import Nura from "$lib/nura/Nura.svelte";
  import { vault } from "$lib/vault/api";
  import { backups, bytes, type Progress } from "./api";
  // Covers everything with progress only, because idle lock waits while this runs.
  let { title, passes }: { title: string; passes: string[] } = $props();
  let progress = $state<Progress>();

  function cover(node: HTMLDialogElement) {
    node.showModal();
    const look = async () => (progress = await backups.progress().catch(() => progress));
    void look();
    const timer = setInterval(look, 400);
    return { destroy: () => clearInterval(timer) };
  }
</script>

<dialog use:cover class="cover" aria-labelledby="working-title" oncancel={(e) => e.preventDefault()}>
  <div class="grid max-w-md justify-items-center gap-4 text-center">
    <Nura size={150} />
    <h1 id="working-title">{title}</h1>
    <p role="status">{passes[Math.max(0, Math.min(passes.length, progress?.pass ?? 0) - 1)]}</p>
    {#if progress && progress.total > 0}
      <progress class="w-72" max={progress.total} value={Math.min(progress.done, progress.total)} aria-label={title}></progress>
      <p class="text-muted-foreground text-sm">{bytes(Math.min(progress.done, progress.total))} of {bytes(progress.total)}</p>
    {/if}
    <Button variant="secondary" onclick={() => vault.lock()}>Stop and lock</Button>
  </div>
</dialog>

<style>
  .cover { position: fixed; inset: 0; width: 100vw; height: 100vh; max-width: none; max-height: none; display: grid; place-items: center; background: var(--background); color: var(--foreground); }
  progress { accent-color: var(--primary); }
</style>
