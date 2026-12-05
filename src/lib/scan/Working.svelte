<script lang="ts">
  import { device } from "$lib/app/device";
  import { Button } from "$lib/components/ui/button";
  import Nura from "$lib/nura/Nura.svelte";
  import { vault } from "$lib/vault/api";
  import { scan } from "./api";
  // Covers everything with progress only, because idle lock waits while this runs.
  let { title, unit, detail }: { title: string; unit: string; detail: string } = $props();
  let progress = $state<{ done: number; total: number }>();
  let stopping = $state(false);
  let slow = $state(false);

  function cover(node: HTMLDialogElement) {
    node.showModal();
    const look = async () => (progress = await scan.progress().catch(() => progress));
    void look();
    const timer = setInterval(look, 300);
    // The Mac prepares its reader the first time, and that takes a while.
    const wait = setTimeout(() => (slow = true), 5000);
    return { destroy: () => { clearInterval(timer); clearTimeout(wait); } };
  }

  async function stop() {
    stopping = true;
    await scan.stop().catch(() => {});
  }
</script>

<dialog use:cover class="cover" aria-labelledby="scan-working" oncancel={(e) => e.preventDefault()}>
  <div class="grid max-w-md justify-items-center gap-4 text-center">
    <div class="reader"><Nura mood="think" size={150} /></div>
    <h1 id="scan-working">{title}</h1>
    <p role="status">{stopping ? "Stopping after this page" : progress && progress.total > 0 ? `${unit} ${Math.min(progress.done + 1, progress.total).toLocaleString()} of ${progress.total.toLocaleString()}` : "Getting ready"}</p>
    <progress class="w-72" max={Math.max(1, progress?.total ?? 1)} value={progress?.done ?? 0} aria-label={title}></progress>
    <p class="text-muted-foreground text-sm">{slow && !progress?.done ? `The ${device} is getting its text reader ready. The first page can take a minute.` : detail}</p>
    <div class="flex flex-wrap justify-center gap-2">
      <Button variant="secondary" disabled={stopping} onclick={stop}>Stop</Button>
      <Button variant="secondary" onclick={() => vault.lock()}>Stop and lock</Button>
    </div>
  </div>
</dialog>

<style>
  .cover { position: fixed; inset: 0; width: 100vw; height: 100dvh; max-width: none; max-height: none; display: grid; place-items: center; background: var(--background); color: var(--foreground); }
  @media (prefers-reduced-motion: no-preference) { .reader { animation: look 2.4s ease-in-out infinite; } }
  @keyframes look { 25% { transform: translateX(-9px) rotate(-3deg); } 75% { transform: translateX(9px) rotate(3deg); } }
</style>
