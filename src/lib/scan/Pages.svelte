<script lang="ts">
  import { Camera, ChevronLeft, ChevronRight, FilePlus, FileText, RotateCw, ScanLine, Smartphone, Trash2 } from "@lucide/svelte";
  import { onDestroy, onMount } from "svelte";
  import Chip from "$lib/app/Chip.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { ios, phone } from "$lib/app/device";
  import { instant, plural } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import { documents, watchDrag, type Listed, type Picked } from "$lib/documents/api";
  import { sync } from "$lib/settings/api";
  import { explainScan, scan, type Devices, type Page, type Status } from "./api";
  import { Pictures } from "./pictures.svelte";
  import Working from "./Working.svelte";
  import { deviceProblem, refused, screenTip } from "./words";

  let { status, reload, onread, onmark }: { status: Status; reload: () => Promise<unknown>; onread: () => void; onmark: (page: Page) => void } = $props();

  const pictures = new Pictures(60);
  let problems = $state<string[]>([]);
  let adding = $state("");
  let busy = $state(false);
  let over = $state(false);
  let showDevices = $state(false);
  let devices = $state<Devices>();
  let deviceFailed = $state("");
  let said = $state("");
  const pages = $derived(status.pages);

  async function addFiles(work: () => Promise<Picked[]>) {
    if (busy) return;
    busy = true;
    problems = [];
    try {
      const picked = await work();
      for (const file of picked) {
        adding = file.name;
        const done = await scan.add(file.token);
        if (done.problem) problems = [...problems, `${file.name} ${refused[done.problem] ?? "couldn't be added."}`];
        if (done.problem === "stopped") { await documents.discard(picked.map((p) => p.token)); break; }
      }
    } catch (error) {
      problems = [...problems, explainScan(error)];
    } finally {
      adding = "";
      busy = false;
      await reload();
    }
  }

  async function change(work: () => Promise<void>, done: string) {
    if (busy) return;
    busy = true;
    try {
      await work();
      said = done;
    } catch (error) {
      problems = [explainScan(error)];
    } finally {
      await reload();
      busy = false;
    }
  }

  onMount(() => watchDrag((state) => {
    over = state === "over";
    if (state === "drop") void addFiles(documents.dropped);
  }));

  // Devices are looked for only while this part is open.
  let timer: ReturnType<typeof setTimeout> | undefined;
  let closed = false;
  async function poll() {
    try {
      devices = await scan.devices();
      deviceFailed = "";
      if (devices.added) { said = `${plural(devices.added, "page")} added`; await reload(); }
      for (const p of devices.problems) problems = [...problems, `A page from the device ${refused[p] ?? "couldn't be added."}`];
    } catch (error) {
      deviceFailed = explainScan(error);
    }
    if (showDevices && !closed) timer = setTimeout(poll, 1000);
  }
  function toggleDevices() {
    showDevices = !showDevices;
    if (showDevices) void poll();
    else { clearTimeout(timer); void scan.closeDevices().catch(() => {}); }
  }
  onDestroy(() => {
    closed = true;
    clearTimeout(timer);
    if (showDevices) void scan.closeDevices().catch(() => {});
  });

  // iPhone and iPad: the document camera. Its pages come in through the same poll as a scanner's.
  // Polling stops once the camera closed and every page it took is in.
  let cameraSeen = false;
  async function openCamera() {
    cameraSeen = false;
    if (!showDevices) { showDevices = true; void poll(); }
    await device(scan.camera);
  }
  $effect(() => {
    if (!ios || !devices || !showDevices) return;
    if (devices.state === "scanning") cameraSeen = true;
    else if ((cameraSeen || devices.problem) && !devices.waiting && !devices.added) {
      // The status line goes with the poll, so a problem moves to the list that stays.
      if (devices.problem) problems = [...problems, deviceProblem[devices.problem] ?? "The camera stopped."];
      showDevices = false; clearTimeout(timer); void scan.closeDevices().catch(() => {});
    }
  });

  // Pages from a document, such as a scan an iPhone sent. Offered on iPhone and iPad, and on a Mac that
  // syncs, so a Mac without sync looks as it always has.
  let fromDocuments = $state(ios);
  let showDocuments = $state(false);
  let papers = $state.raw<Listed[]>();
  if (!ios) void sync.status().then((s) => (fromDocuments = s.enabled)).catch(() => {});
  async function toggleDocuments() {
    showDocuments = !showDocuments;
    if (!showDocuments) return;
    try {
      const all = await documents.list();
      papers = all.filter((d) => d.mime === "application/pdf" || d.mime.startsWith("image/")).sort((a, b) => b.added_at - a.added_at).slice(0, 12);
    } catch (error) {
      problems = [explainScan(error)];
    }
  }
  async function addDocument(d: Listed) {
    if (busy) return;
    busy = true;
    problems = [];
    adding = d.name;
    try {
      const done = await scan.addDocument(d.current_version_id);
      if (done.problem) problems = [`${d.name} ${refused[done.problem] ?? "couldn't be added."}`];
      else { said = `${plural(done.pages, "page")} added from ${d.name}`; showDocuments = false; }
    } catch (error) {
      problems = [explainScan(error)];
    } finally {
      adding = "";
      busy = false;
      await reload();
    }
  }

  async function device(work: () => Promise<void>) {
    deviceFailed = "";
    try { await work(); } catch (error) { deviceFailed = explainScan(error); }
  }

  /** Pictures load when their place comes into view. */
  function seen(node: HTMLElement, page: Page) {
    let current = page;
    const watch = new IntersectionObserver((all) => { if (all.some((e) => e.isIntersecting)) void pictures.want(current); }, { rootMargin: "300px" });
    watch.observe(node);
    return { update(next: Page) { current = next; watch.unobserve(node); watch.observe(node); }, destroy: () => watch.disconnect() };
  }
</script>

{#if adding}<Working title="Adding {adding}" unit="Page" detail="The file you chose is not changed." />{/if}
<p class="sr-only" role="status">{said}</p>
{#if problems.length}<div class="note bad" role="alert">{#each problems as p, i (i)}<p>{p}</p>{/each}</div>{/if}

<section class="card grid gap-4" class:over>
  <div class="flex flex-wrap items-center gap-2">
    <h2 class="mr-auto">{pages.length ? plural(pages.length, "page") : "Add pages"}</h2>
    <Button disabled={busy} onclick={() => addFiles(() => documents.pick(true))}><FilePlus size={17} aria-hidden="true" />Add files</Button>
    {#if ios}<Button variant="secondary" disabled={busy} onclick={openCamera}><Camera size={17} aria-hidden="true" />Scan with the camera</Button>
    {:else}<Button variant="secondary" aria-expanded={showDevices} aria-controls="scan-devices" onclick={toggleDevices}><ScanLine size={17} aria-hidden="true" />Scanner, iPhone or iPad</Button>{/if}
    {#if fromDocuments}<Button variant="secondary" aria-expanded={showDocuments} aria-controls="scan-documents" onclick={toggleDocuments}><FileText size={17} aria-hidden="true" />From Documents</Button>{/if}
  </div>
  {#if ios}<p class="text-muted-foreground text-sm">{screenTip}</p>{/if}
  {#if showDocuments}
    <div id="scan-documents" class="devices grid gap-2">
      <p class="text-muted-foreground text-sm">PDFs and pictures in Documents, newest first. A scan sent from an iPhone is here.</p>
      {#if !papers}<p role="status" class="text-sm">Looking in Documents</p>
      {:else if papers.length === 0}<p class="text-sm">There are no PDFs or pictures in Documents yet.</p>
      {:else}
        <ul class="grid gap-2">{#each papers as d (d.id)}<li class="flex flex-wrap items-center gap-2"><span class="min-w-0 flex-1"><b class="block truncate">{d.name}</b><span class="text-muted-foreground text-sm">Added {instant(d.added_at)}{d.local === "cloud" ? ", in iCloud" : ""}</span></span><Button variant="secondary" size="sm" disabled={busy} onclick={() => addDocument(d)}>Add pages</Button></li>{/each}</ul>
      {/if}
    </div>
  {/if}
  {#if showDevices && ios}
    <div id="scan-devices" class="grid gap-1" role="status">
      {#if devices?.state === "scanning"}<p class="text-sm font-semibold">The camera is open. Select Save when every page is in.</p>
      {:else if devices?.waiting}<p class="text-sm font-semibold">Adding {plural(devices.waiting, "page")}</p>{/if}
      {#if deviceFailed || devices?.problem}<p class="problem text-destructive" role="alert">{deviceFailed || (deviceProblem[devices?.problem ?? ""] ?? "The camera stopped.")}</p>{/if}
    </div>
  {:else if showDevices}
    <div id="scan-devices" class="devices grid gap-3">
      <div class="two">
        <div class="grid justify-items-start gap-2">
          <h2 class="flex items-center gap-2"><Smartphone size={17} aria-hidden="true" />iPhone or iPad</h2>
          <p class="text-muted-foreground text-sm">macOS shows your devices that are nearby, unlocked and signed in to your Apple Account. Choose Scan Documents there.</p>
          <p class="text-muted-foreground text-sm">{screenTip}</p>
          <Button variant="secondary" size="sm" onclick={() => device(scan.camera)}>Choose a device</Button>
        </div>
        <div class="grid justify-items-start gap-2">
          <h2 class="flex items-center gap-2"><ScanLine size={17} aria-hidden="true" />Scanner</h2>
          {#if !devices}<p role="status" class="text-sm">Looking for scanners</p>
          {:else if devices.state !== "idle"}<p role="status" class="text-sm font-semibold">{devices.state === "opening" ? "Getting the scanner ready" : "Scanning"}</p><Button variant="secondary" size="sm" onclick={() => device(scan.stop)}>Stop the scanner</Button>
          {:else if devices.scanners.length === 0}<p class="text-muted-foreground text-sm">No scanner is connected to this Mac with a cable. Nura doesn't look on the network. You can still add files.</p>
          {:else}{#each devices.scanners as s (s.id)}<Button variant="secondary" size="sm" onclick={() => device(() => scan.scanner(s.id))}>Scan with {s.name}</Button>{/each}{/if}
        </div>
      </div>
      {#if deviceFailed || devices?.problem}<p class="problem text-destructive" role="alert">{deviceFailed || (deviceProblem[devices?.problem ?? ""] ?? "The device stopped.")}</p>{/if}
    </div>
  {/if}
  {#if pages.length === 0}
    <Empty mood="happy" prop="box" title="Put your printout here" detail={ios ? "Scan the pages with the camera, or choose PDFs or pictures. Up to 200 pages in one scan." : "Drop PDFs or pictures on this window, or choose them. Up to 200 pages in one scan."} />
  {:else}
    <ol class="pages">
      {#each pages as page, i (page.id)}
        {@const url = pictures.get(page)}
        <li use:seen={page}>
          <div class="thumb">
            {#if url}<span class="sheet" style="transform:rotate({page.turn}deg)"><img src={url} alt="Page {i + 1}, {page.name}" />{#each page.hidden as [x, y, w, h], n (n)}<i style="left:{x * 100}%;top:{((y * (page.width ?? 1)) / (page.height ?? 1)) * 100}%;width:{w * 100}%;height:{((h * (page.width ?? 1)) / (page.height ?? 1)) * 100}%"></i>{/each}</span>
            {:else}<span class="text-muted-foreground text-sm">{url === "" ? "No picture" : ""}</span>{/if}
          </div>
          <div class="flex flex-wrap items-center gap-1.5"><b>Page {i + 1}</b>
            {#if page.state === "waiting"}<Chip>Not read yet</Chip>
            {:else if page.state === "unread"}<Chip tone="warn">No text found</Chip>
            {:else if page.unclear}<Chip tone="warn">Unclear</Chip>
            {:else}<Chip tone="good">Read</Chip>{/if}
            {#if page.seen}<Chip tone="warn">Scanned before</Chip>{/if}
            {#if page.twin}<Chip tone="warn">Here twice</Chip>{/if}
          </div>
          <p class="text-muted-foreground truncate text-sm" title={page.name}>{page.name}</p>
          <div class="tools" role="group" aria-label="Page {i + 1}">
            <button type="button" disabled={busy || i === 0} aria-label="Move page {i + 1} earlier" title="Earlier" onclick={() => change(() => scan.move(page.id, i - 1), `Page ${i + 1} is now page ${i}`)}><ChevronLeft size={16} aria-hidden="true" /></button>
            <button type="button" disabled={busy || i === pages.length - 1} aria-label="Move page {i + 1} later" title="Later" onclick={() => change(() => scan.move(page.id, i + 1), `Page ${i + 1} is now page ${i + 2}`)}><ChevronRight size={16} aria-hidden="true" /></button>
            <button type="button" disabled={busy} aria-label="Turn page {i + 1}" title="Turn" onclick={() => change(() => scan.turn(page.id), `Page ${i + 1} turned. It will be read again`)}><RotateCw size={16} aria-hidden="true" /></button>
            <button type="button" disabled={busy} aria-label="Remove page {i + 1}" title="Remove" onclick={() => change(() => scan.removePage(page.id), `Page ${i + 1} removed`)}><Trash2 size={16} aria-hidden="true" /></button>
          </div>
          <!-- Marking by hand is part of review, which an iPhone leaves to an iPad or Mac (owner decision 10). -->
          {#if page.state === "read" && !phone}<button type="button" class="pill bg-secondary justify-self-start" onclick={() => onmark(page)}>{page.manual ? "Change your marks" : "Mark by hand"}</button>
          {:else if page.unclear && phone}<p class="text-sm">Nura couldn't find the rows on this page. Turn it, or take it again.</p>{/if}
        </li>
      {/each}
    </ol>
  {/if}
  {#if pages.some((p) => p.seen)}<p class="note text-sm">Some of these pages were scanned and added before. Their records wait for a choice, so nobody is added twice by accident.</p>{/if}
  {#if pages.some((p) => p.state === "unread")}<p class="note text-sm">A page with no text makes no record. Turn it, or scan it again with more light.</p>{/if}
  {#if status.totals.waiting}
    <p class="text-muted-foreground text-sm">Put the pages in order first. A table can go on from one page to the next.</p>
    <!-- Stays in reach above the tab bar, so a tap never lands on it. -->
    <div class="read" data-sticky-bar><Button size="lg" disabled={busy} onclick={onread}>Read {plural(status.totals.waiting, "page")}</Button></div>
  {/if}
</section>

<style>
  .over { outline: 3px dashed var(--section); outline-offset: -8px; }
  .devices { border-radius: 24px; padding: 16px; background: var(--background); }
  .pages { display: grid; grid-template-columns: repeat(auto-fill, minmax(168px, 1fr)); gap: 16px; }
  .pages li { display: grid; gap: 6px; align-content: start; min-width: 0; }
  .thumb { position: relative; display: grid; place-items: center; height: 190px; overflow: hidden; border-radius: 18px; background: var(--muted); }
  .sheet { position: relative; display: block; width: fit-content; }
  .sheet i { position: absolute; border-radius: 2px; background: #352d48; }
  .thumb img { display: block; max-width: 152px; max-height: 174px; border-radius: 6px; background: #fff; box-shadow: 0 4px 14px rgb(0 0 0 / 0.18); }
  .tools { display: flex; gap: 4px; }
  .read { position: sticky; z-index: 5; bottom: var(--bar-inset, max(12px, env(safe-area-inset-bottom))); display: flex; padding: 8px; margin: -8px; border-radius: 26px; background: color-mix(in srgb, var(--card) 88%, transparent); box-shadow: var(--shadow-float); backdrop-filter: blur(20px) saturate(1.3); -webkit-backdrop-filter: blur(20px) saturate(1.3); }
  @media (max-width: 700px) { .read :global([data-slot="button"]) { flex: 1; } }
  .tools button { display: grid; place-items: center; width: 32px; height: 32px; border-radius: var(--pebble-1); background: var(--secondary); transition: border-radius 0.4s ease-out, scale 0.5s var(--ease-blubber); }
  .tools button:nth-child(even) { border-radius: var(--pebble-3); }
  @media (hover: hover) { .tools button:hover:not(:disabled) { border-radius: var(--pebble-2); } }
  @media (hover: hover) { .tools button:hover:not(:disabled) { background: var(--accent); } }
  .tools button:disabled { color: var(--muted-foreground); opacity: 0.55; }
</style>
