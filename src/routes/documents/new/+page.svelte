<script lang="ts">
  import { beforeNavigate, goto } from "$app/navigation";
  import { page } from "$app/state";
  import { onDestroy, onMount } from "svelte";
  import { MediaQuery } from "svelte/reactivity";
  import { toast } from "svelte-sonner";
  import { act, asError } from "$lib/app/call";
  import { ios } from "$lib/app/device";
  import Ask from "$lib/app/Ask.svelte";
  import Chip from "$lib/app/Chip.svelte";
  import { askBeforeClose, carried, closeAnswered, closeKept } from "$lib/app/form.svelte";
  import { plural } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import Pick from "$lib/app/Pick.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import { categories, documents, folderChoices, folders, kinds, refusals, size, watchDrag, why, type Kind, type Picked, type Prepared, type Target } from "$lib/documents/api";
  import LinkPicker from "$lib/documents/LinkPicker.svelte";
  import Nura from "$lib/nura/Nura.svelte";
  import { prefs } from "$lib/settings/prefs.svelte";
  // A phone has no window to drop files on, so the box offers the picker instead.
  const touch = new MediaQuery("pointer: coarse");

  type Item = { token: string; file: string; name: string; description: string; result: Prepared | null; keep: boolean };
  const uid = $props.id();
  const list = new Loaded(documents.list);
  const all = new Loaded(folders.list);

  let items = $state<Item[]>([]);
  let category = $state("general");
  let folder = $state("");
  let links = $state<Target[]>([]);
  let problem = $state("");
  let over = $state(false);
  let picking = $state(false);
  let saving = $state(false);
  let done = false;
  let leaving = $state<URL | "close" | null>(null);
  // The page state of the navigation that was stopped, such as a quick log's hand-off.
  let carry: App.PageState | undefined;

  const kind = page.url.searchParams.get("kind");
  const linked = page.url.searchParams.get("id");
  if (kind && kind in kinds && linked) links = [{ kind: kind as Kind, id: linked, title: page.url.searchParams.get("title") ?? kinds[kind as Kind].one, detail: "" }];

  const ready = $derived(items.filter((i) => i.result?.state === "ready" && (!i.result.same || i.keep)));
  const working = $derived(items.some((i) => i.result === null));

  async function take(files: Picked[]) {
    for (const f of files) items.push({ token: f.token, file: f.name, name: f.name, description: "", result: null, keep: false });
    // One at a time, so a large file doesn't hold up the rest of the app.
    for (const f of files) {
      const item = items.find((i) => i.token === f.token);
      if (!item) continue;
      try {
        item.result = await documents.prepare(f.token);
      } catch (error) {
        if (asError(error).code !== "not_found") item.result = { state: "failed", size: null, same: null };
      }
    }
  }

  async function pick() {
    picking = true;
    problem = "";
    try {
      const files = await documents.pick(true);
      picking = false;
      await take(files);
    } catch (error) {
      problem = why(error);
    } finally {
      picking = false;
    }
  }

  async function camera() {
    picking = true;
    problem = "";
    try {
      const files = await documents.camera();
      picking = false;
      await take(files);
    } catch (error) {
      const e = asError(error);
      problem = e.code === "invalid" && e.field === "camera" ? "This device has no camera Nura can use. Choose files instead." : why(error);
    } finally {
      picking = false;
    }
  }

  async function drop() {
    try {
      await take(await documents.dropped());
    } catch (error) {
      problem = why(error);
    }
  }

  function discard(item: Item) {
    items = items.filter((i) => i.token !== item.token);
    void documents.discard([item.token]).catch(() => {});
  }

  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (saving || working || !ready.length) return;
    const unnamed = ready.find((i) => !i.name.trim());
    if (unnamed) {
      problem = "Every document needs a name.";
      document.getElementById(`${uid}-${unnamed.token}`)?.focus();
      return;
    }
    saving = true;
    problem = "";
    const files = ready.map((i) => ({ token: i.token, keep: i.keep, patch: { name: i.name, description: i.description || null, category, folder_id: folder || null } }));
    const added = files.length;
    let failure: unknown;
    const receipt = await act(() => documents.add(files, links.map(({ kind, id }) => ({ kind, id }))).catch((e) => { failure = e; throw e; }), `${plural(added, "document")} added. The originals weren't changed`);
    saving = false;
    if (!receipt) return void (problem = why(failure));
    done = true;
    items = items.filter((i) => !files.some((f) => f.token === i.token));
    const left = items.filter((i) => i.result?.state !== "ready").length;
    if (left) toast.info(`${plural(left, "file")} couldn't be added`);
    await goto(added === 1 ? `/documents/${receipt.id}` : "/documents");
  }

  const reopen = () => (done = false);

  function stay(next: boolean) {
    if (next) return;
    if (leaving === "close") closeKept();
    leaving = null;
  }

  function leave() {
    done = true;
    const to = leaving;
    leaving = null;
    // A form under a quick log or another guard may still ask before the window shuts.
    if (to === "close") closeAnswered(reopen);
    else if (to) void goto(to, { state: carry });
  }

  beforeNavigate((navigation) => {
    if (done || !items.length || !navigation.to) return;
    navigation.cancel();
    leaving = navigation.to.url;
    carry = carried(navigation.to.url);
  });
  // In the same line as the forms, so a quick log over this page asks first.
  onMount(() => askBeforeClose({ asks: () => !done && items.length > 0, ask: () => (leaving = "close"), reopen }));
  onDestroy(() => {
    const tokens = items.map((i) => i.token);
    if (tokens.length) void documents.discard(tokens).catch(() => {});
  });
  onMount(() => {
    void drop();
    return watchDrag((state) => {
      over = state === "over";
      if (state === "drop") void drop();
    });
  });
</script>

<form class="contents" onsubmit={save}>
  <Hero title="Add files" detail="Originals stay where they are." trail={[{ label: "Documents", href: "/documents" }, { label: "Add files" }]}>
    {#snippet actions()}
      <Button variant="secondary" href="/documents">Cancel</Button>
      <Button type="submit" disabled={saving || working || !ready.length}>{saving ? "Adding" : working ? "Encrypting" : ready.length ? `Add ${plural(ready.length, "document")}` : "Add documents"}</Button>
    {/snippet}
  </Hero>
  {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
  <section class="card drop" class:over>
    <Nura mood={over ? "joy" : "wave"} size={120} />
    <h2>{over ? "Let go to add" : touch.current ? "Choose files to add" : prefs.show_nura ? "Drop files on Nura" : "Drop files here"}</h2>
    <p class="text-muted-foreground">Up to 250 MB each.</p>
    <div class="flex flex-wrap justify-center gap-2">
      <Button variant="secondary" disabled={picking} onclick={pick}>Choose files</Button>
      <!-- The document camera finds the page edges and makes one PDF of every page. -->
      {#if ios}<Button variant="secondary" disabled={picking} onclick={camera}>Scan with the camera</Button>{/if}
    </div>
  </section>
  {#if items.length}
    <section class="card">
      <h2>Files</h2>
      <ul class="mt-3 grid gap-4">
        {#each items as item (item.token)}
          {@const r = item.result}
          <li class="grid gap-2">
            <div class="flex flex-wrap items-center gap-2">
              <span class="min-w-40 flex-1"><b class="break-words">{item.file}</b>{#if r?.size != null}<span class="text-muted-foreground ml-2 text-sm">{size(r.size)}</span>{/if}</span>
              <span role="status">
                {#if !r}<Chip>Encrypting</Chip>
                {:else if r.state !== "ready"}<Chip tone="bad">{refusals[r.state]}</Chip>
                {:else if r.same && !item.keep}<Chip tone="warn">Same content as {r.same.name}</Chip>
                {:else}<Chip tone="good">Ready</Chip>{/if}
              </span>
              {#if r?.same}
                {#if r.same.id}<Button variant="secondary" href="/documents/{r.same.id}">Open existing</Button>{/if}
                <Button variant="secondary" aria-pressed={item.keep} onclick={() => (item.keep = !item.keep)}>{item.keep ? "Skip this one" : "Keep both"}</Button>
              {/if}
              <Button variant="ghost" aria-label="Remove {item.file}" onclick={() => discard(item)}>Remove</Button>
            </div>
            {#if r?.state === "ready" && (!r.same || item.keep)}
              <div class="two">
                <div class="grid gap-1.5"><Label for="{uid}-{item.token}">Name <span class="text-muted-foreground font-normal">(required)</span></Label><Input id="{uid}-{item.token}" maxlength={200} bind:value={item.name} autocomplete="off" aria-invalid={!item.name.trim()} /></div>
                <div class="grid gap-1.5"><Label for="{uid}-d-{item.token}">Description</Label><Input id="{uid}-d-{item.token}" maxlength={5000} bind:value={item.description} autocomplete="off" /></div>
              </div>
            {/if}
          </li>
        {/each}
      </ul>
    </section>
    <section class="card grid gap-4">
      <h2>For all of them</h2>
      <div class="two">
        <div class="grid gap-1.5"><Label for="{uid}-c">Category</Label><Input id="{uid}-c" maxlength={60} list="{uid}-cl" bind:value={category} autocomplete="off" /><datalist id="{uid}-cl">{#each categories(list.data ?? []) as c (c)}<option value={c}></option>{/each}</datalist></div>
        <div class="grid gap-1.5"><Label for="{uid}-f">Folder</Label><Pick id="{uid}-f" bind:value={folder} options={folderChoices(all.data ?? [])} /></div>
      </div>
      {#if all.problem}<p class="text-destructive text-sm" role="alert">Folders didn't load. You can still add files without one.</p>{/if}
      {#if links.length}
        <ul class="grid gap-1" aria-label="Linked to">{#each links as l (l.kind + l.id)}<li class="flex items-center gap-2"><span class="flex-1"><b>{l.title}</b> <span class="text-muted-foreground text-sm">{kinds[l.kind].one}</span></span><Button variant="ghost" aria-label="Remove link to {l.title}" onclick={() => (links = links.filter((o) => o !== l))}>Remove</Button></li>{/each}</ul>
      {/if}
      <LinkPicker taken={links} onpick={(t) => (links = [...links, t])} />
    </section>
  {/if}
</form>

<Ask bind:open={() => leaving !== null, stay} title="Leave without adding these files?" detail="They won't be in Nura. The originals stay where they are." action="Leave" danger
  onconfirm={leave} />

<style>
  .drop { display: grid; justify-items: center; gap: 8px; padding: 24px; border: 3px dashed var(--border); text-align: center; }
  .over { border-color: var(--section); background: var(--section-soft); }
</style>
