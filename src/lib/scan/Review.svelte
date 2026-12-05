<script lang="ts">
  import { Check, ChevronLeft, ChevronRight } from "@lucide/svelte";
  import { tick, untrack } from "svelte";
  import Ask from "$lib/app/Ask.svelte";
  import Chip from "$lib/app/Chip.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { day, plural, todayText } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { fieldNames, matchText, statuses, statusName } from "$lib/customers/api";
  import Nura, { type Mood } from "$lib/nura/Nura.svelte";
  import { prefs } from "$lib/settings/prefs.svelte";
  import { burst } from "$lib/today/burst";
  import { explainScan, scan, type Detail, type Difference, type Read, type Status, type Summary, type Unread as UnreadLine } from "./api";
  import Crop from "./Crop.svelte";
  import PageView from "./PageView.svelte";
  import { Pictures } from "./pictures.svelte";
  import Unread from "./Unread.svelte";
  import { centuries, choices, doubtText, markText, nextOpen } from "./words";

  let { status, onfinish, onmatch, reload }: { status: Status; onfinish: () => void; onmatch: () => void; reload: () => Promise<unknown> } = $props();

  const uid = $props.id();
  const pictures = new Pictures(6);
  let list = $state.raw<Summary[]>([]);
  let unread = $state.raw<UnreadLine[]>([]);
  let showUnread = $state(false);
  let loaded = $state(false);
  let id = $state("");
  let detail = $state.raw<Detail>();
  let drafts = $state<Record<string, string>>({});
  let errors = $state<Record<string, string>>({});
  let problem = $state("");
  let said = $state("");
  let focused = $state("");
  let busy = $state(false);
  let asking = $state(false);
  let happy = $state(false);
  let panel = $state<HTMLElement>();
  let cheer = $state<HTMLElement>();
  let bar = $state<HTMLElement>();
  let differences = $state<Record<string, Difference[]>>({});
  let chosen = $state<Record<string, string[]>>({});
  let updating = $state("");
  let extra = $state<string[]>([]);
  let which = $state<"all" | "look" | "approved" | "skipped">("all");

  const at = $derived(list.findIndex((r) => r.id === id));
  const current = $derived(list[at]);
  const decided = $derived(list.filter((r) => r.state !== "open").length);
  const clear = $derived(list.filter((r) => r.clear).length);
  const look = $derived(list.filter((r) => r.state === "open" && !r.clear).length);
  const approved = $derived(list.filter((r) => r.state === "approved").length);
  const shown = $derived(list.filter((r) => which === "all" || (which === "look" ? r.state === "open" && !r.clear : r.state === which)));
  const finished = $derived(detail?.state === "added" || detail?.state === "updated");
  const isOpen = (r: Read) => r.marks.length > 0 && !r.settled;
  const aboutOpen = $derived(!!detail && (detail.doubts.length > 0 || detail.seen) && !detail.checked);
  const openReads = $derived(detail?.reads.filter(isOpen) ?? []);
  const needsChoice = $derived(!!detail && detail.likely.length > 0 && !detail.action);
  const ready = $derived(!!detail && !finished && openReads.length === 0 && !aboutOpen && !needsChoice);
  const pageId = $derived.by(() => {
    const spots = detail?.reads.find((r) => r.field === focused)?.spots ?? [];
    return spots[0]?.page ?? current?.page ?? "";
  });
  const page = $derived(status.pages.find((p) => p.id === pageId));
  const mood = $derived<Mood>(happy ? "joy" : problem ? "worry" : decided === list.length ? "happy" : ready ? "happy" : "think");

  $effect(() => { if (page) void pictures.want(page); });
  // A value can go on over the next page, and its crop needs that picture.
  $effect(() => { for (const id of new Set(openReads.flatMap((r) => r.spots.map((s) => s.page)))) { const p = status.pages.find((q) => q.id === id); if (p) void pictures.want(p); } });

  let turn = 0;
  async function refresh() {
    const mine = ++turn;
    try {
      const [next, lines] = await Promise.all([scan.records(), scan.unread()]);
      if (mine !== turn) return;
      [list, unread] = [next, lines];
      if (!next.length && lines.length) showUnread = true;
      if (!next.some((r) => r.id === id)) id = next.find((r) => r.state === "open")?.id ?? next[0]?.id ?? "";
      loaded = true;
    } catch (error) {
      problem = explainScan(error);
      loaded = true;
    }
  }
  $effect(() => { untrack(() => void refresh().then(async () => {
    await tick();
    // In a small window the page and its values come first.
    if (innerHeight < 860) bar?.scrollIntoView({ block: "start" });
  })); });

  let reading = 0;
  async function open(next: string) {
    const mine = ++reading;
    try {
      const found = await scan.record(next);
      if (mine !== reading) return;
      // A reload must not take away what is being typed now.
      const old = detail?.id === next ? detail.reads.find((r) => r.field === focused) : undefined;
      const typing = old && drafts[focused] !== start(old) ? drafts[focused] : undefined;
      detail = found;
      drafts = Object.fromEntries(found.reads.map((r) => [r.field, r.field === old?.field && typing !== undefined ? typing : start(r)]));
      const name = found.reads.find((r) => r.field === "name");
      drafts.first_name = name?.first ?? "";
      drafts.last_name = name?.last ?? "";
      errors = {};
      updating = found.action === "update" ? (found.target ?? "") : "";
      if (updating) { chosen[updating] = found.fields; void compare(updating); }
    } catch (error) {
      problem = explainScan(error);
    }
  }
  $effect(() => {
    const next = id;
    untrack(() => { focused = ""; extra = []; differences = {}; chosen = {}; if (next) void open(next); });
  });

  /** What a field starts with. A date that isn't sure starts empty, and other text shows what was read. */
  function start(r: Read) {
    if (r.value !== null) return r.value;
    if (r.edited || ["hidden", "not_printed", "text_gateway"].some((m) => r.marks.includes(m)) || ["birth_date", "join_date", "status"].includes(r.field)) return "";
    return r.settled ? "" : r.read;
  }

  async function run(work: () => Promise<void>): Promise<boolean> {
    if (busy) return false;
    busy = true;
    problem = "";
    try {
      await work();
      return true;
    } catch (error) {
      problem = explainScan(error);
      return false;
    } finally {
      busy = false;
    }
  }

  async function again() {
    await Promise.all([refresh(), open(id)]);
  }

  async function edit(field: string, value: string | null) {
    const record = id;
    delete errors[field];
    try {
      await scan.edit(record, field, value);
      problem = "";
      await again();
      return true;
    } catch (raw) {
      errors[field] = explainScan(raw);
      return false;
    }
  }

  /** The first and last name are typed apart, and both answer for the name. */
  const home = (field: string) => (field === "first_name" || field === "last_name" ? "name" : field);

  /** What a field shows before the user types. */
  function initial(field: string) {
    const read = detail?.reads.find((r) => r.field === home(field));
    if (!read) return "";
    if (field === "first_name") return read.first ?? "";
    if (field === "last_name") return read.last ?? "";
    return start(read);
  }

  /** Saves a changed field when the cursor leaves it. */
  async function leave(field: string) {
    const typed = (drafts[field] ?? "").trim();
    if (!detail || finished || typed === initial(field)) return true;
    return edit(field, typed);
  }

  async function settle(field: string, right = true) {
    if (await run(() => scan.settle(id, field, right))) {
      await again();
      said = field === "record" ? "Marked as one customer" : `${fieldNames[field] ?? field} checked`;
      await nextDoubt();
    }
  }

  /** The next value of this record that needs a look. When there is none, the next record that does. */
  async function nextDoubt() {
    await tick();
    const order = openReads.map((r) => r.field);
    const next = order.find((f) => f !== focused) ?? order[0];
    if (next) return void focusField(next);
    if (aboutOpen) return void document.getElementById(`${uid}-about`)?.focus();
    if (needsChoice) return void document.getElementById(`${uid}-twin`)?.focus();
    focused = "";
    panel?.focus({ preventScroll: true });
  }

  async function nextMarked() {
    if (openReads.length || aboutOpen || needsChoice) return nextDoubt();
    const rest = [...list.slice(at + 1), ...list.slice(0, Math.max(0, at))];
    const next = rest.find((r) => r.state === "open" && !r.clear);
    if (next) { await go(next.id); await nextDoubt(); }
    else said = "No other record needs a look";
  }

  async function focusField(field: string) {
    focused = field;
    await tick();
    const input = document.getElementById(`${uid}-${field}`) as HTMLInputElement | null;
    input?.focus({ preventScroll: true });
    input?.scrollIntoView({ block: "nearest" });
    if (input instanceof HTMLInputElement && input.type === "text") input.select();
  }

  async function go(next: string) {
    if (focused && !(await leave(focused))) return;
    id = next;
    await open(next);
    panel?.focus({ preventScroll: true });
    document.getElementById(`${uid}-row-${next}`)?.scrollIntoView({ block: "nearest" });
  }
  const step = (by: number) => { const next = list[(at + by + list.length) % list.length]; if (next) void go(next.id); };

  let timer: ReturnType<typeof setTimeout> | undefined;
  function celebrate() {
    if (!prefs.celebrations) return;
    happy = true;
    burst(cheer, 8);
    clearTimeout(timer);
    timer = setTimeout(() => (happy = false), 900);
  }

  async function approve() {
    if (!detail || finished) return;
    if (focused && !(await leave(focused))) return;
    if (!ready) return nextDoubt();
    const { id: record, action, target } = detail;
    const fields = target ? (chosen[target] ?? []) : [];
    if (!(await run(() => scan.decide(record, { state: "approved", action, target, fields })))) return;
    celebrate();
    said = `${current?.name ?? "Record"} approved`;
    await after(record);
  }

  async function skip() {
    if (!detail || finished) return;
    const record = detail.id;
    if (!(await run(() => scan.decide(record, { state: detail!.state === "skipped" ? "open" : "skipped" })))) return;
    said = `${current?.name ?? "Record"} ${current?.state === "skipped" ? "is back" : "skipped"}`;
    await after(record);
  }

  async function after(record: string) {
    await refresh();
    const next = nextOpen(list, record);
    if (next && list.find((r) => r.id === record)?.state !== "open") await go(next);
    else await open(record);
    await tick();
    panel?.focus({ preventScroll: true });
  }

  async function choose(action: "add" | "update", target: string | null = null) {
    if (!detail) return;
    const fields = target ? (chosen[target] ?? []) : [];
    if (await run(() => scan.decide(detail!.id, { state: "open", action, target, fields }))) { await again(); await nextDoubt(); }
  }
  async function compare(customer: string) {
    const found = await scan.differences(id, customer).catch(() => []);
    differences[customer] = found;
    // Filling an empty field loses nothing. Replacing a value is a choice.
    chosen[customer] ??= found.filter((d) => d.now === null).map((d) => d.field);
  }
  async function startUpdate(customer: string) {
    updating = customer;
    await compare(customer);
  }
  function pick(customer: string, field: string, on: boolean) {
    const now = chosen[customer] ?? [];
    chosen[customer] = on ? [...now, field] : now.filter((f) => f !== field);
  }

  async function approveClear() {
    const count = clear;
    if (!(await run(() => scan.approveClear(count)))) return;
    celebrate();
    said = `${plural(count, "record")} approved`;
    await again();
    const next = nextOpen(list, id);
    if (next) await go(next);
  }

  const typing = (t: EventTarget | null) => t instanceof HTMLElement && t.matches("input:not([type=checkbox]), textarea, select");
  function keys(event: KeyboardEvent) {
    if (event.metaKey || event.ctrlKey || event.altKey || event.defaultPrevented || showUnread || document.querySelector("[role=dialog][data-state=open], dialog[open]")) return;
    const target = event.target as HTMLElement;
    const field = target.dataset?.field;
    if (field) {
      if (event.key === "Enter") { event.preventDefault(); void confirmField(field); }
      else if (event.key === "Escape") {
        event.preventDefault();
        drafts[field] = initial(field);
        delete errors[field];
        focused = "";
        panel?.focus({ preventScroll: true });
      }
      return;
    }
    if (typing(target) || event.repeat) return;
    const key = event.key.length === 1 ? event.key.toLowerCase() : event.key;
    if (key === "Enter" && target.closest("button, a, summary, label")) return;
    const does: Record<string, () => unknown> = {
      Enter: approve, s: skip, d: nextMarked, n: () => step(1), p: () => step(-1), j: () => step(1), k: () => step(-1), ArrowRight: () => step(1), ArrowLeft: () => step(-1),
      e: () => focusField(openReads[0]?.field ?? "name"),
    };
    if (target.closest("[role=region]") && key.startsWith("Arrow")) return;
    if (does[key]) { event.preventDefault(); void does[key](); }
  }

  /** Return in a field: a changed value is saved, and an unchanged one is confirmed as it is. */
  async function confirmField(field: string) {
    const read = detail?.reads.find((r) => r.field === home(field));
    const typed = (drafts[field] ?? "").trim();
    if (read && typed === initial(field) && isOpen(read)) {
      // What can't be saved as it is must be changed or left empty on purpose, never by a quick Return.
      if (read.value === null && typed !== "") return void edit(field, typed);
      if (read.field === "name" && read.value === null) return void (errors[field] = "A customer needs a first or last name.");
      if (read.value === null) return void document.getElementById(`${uid}-${field}-choices`)?.querySelector("button")?.focus();
      return void settle(read.field);
    }
    if (await leave(field)) await nextDoubt();
  }

  const others = $derived(choices.filter(([key]) => !["first_name", "last_name", "city", "state"].includes(key) && !detail?.reads.some((r) => r.field === key) && !extra.includes(key)));
  const type = (field: string) => (field.endsWith("_date") ? "date" : "text");
  const show = (field: string, value: string | null) => (value === null ? "Empty" : field.endsWith("_date") ? day(value) : field === "status" ? statusName(value) : value);
  const unmatched = $derived(status.groups.some((g) => !g.confirmed));
</script>

<svelte:document onkeydown={keys} />
<p class="sr-only" role="status">{said}</p>

{#if loaded && showUnread}
  <Unread {status} list={unread} onclose={() => (showUnread = false)} ondone={async () => { await refresh(); await reload(); }} />
{:else if loaded && list.length === 0}
  <section class="card"><Empty mood="think" title="No records yet" detail="Read some pages first. If a page was unclear, mark it by hand." /></section>
{:else if loaded}
  <section class="bar" aria-label="Progress" bind:this={bar}>
    <span class="face" bind:this={cheer}><Nura {mood} size={58} /></span>
    <div class="grid min-w-0 flex-1 gap-1.5">
      <p><b>{decided.toLocaleString()} of {list.length.toLocaleString()} decided.</b> <span class="text-muted-foreground">{plural(approved, "approved", "approved")}, {look.toLocaleString()} to look at, {clear.toLocaleString()} clear</span></p>
      <div class="meter" role="progressbar" aria-label="Records decided" aria-valuemin={0} aria-valuemax={list.length} aria-valuenow={decided}><i style="width:{(decided / list.length) * 100}%"></i></div>
    </div>
    {#if unread.length}<Button variant="secondary" onclick={() => (showUnread = true)}>{unread.some((u) => !u.decision) ? `${plural(unread.filter((u) => !u.decision).length, "line")} not read` : "Unread lines decided"}</Button>{/if}
    {#if clear}<Button variant="secondary" disabled={busy} onclick={() => (asking = true)}>Approve {clear.toLocaleString()} clear</Button>{/if}
    <Button onclick={onfinish}>Finish</Button>
  </section>
  {#if unmatched}<p class="note" role="status">Records can be approved once their columns are matched. <button type="button" class="underline" onclick={onmatch}>Match columns</button></p>{/if}
  {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
  <div class="review">
    <div class="left">
      {#if page && detail}<PageView {page} url={pictures.get(page)} {detail} {focused} onfield={focusField} />{/if}
      <p class="text-muted-foreground px-2 pt-2 text-sm">{page ? `Page ${status.pages.indexOf(page) + 1}, ${page.name}` : "The page of this record was removed."}</p>
    </div>
    {#if detail && current}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex -- keys work from here after an approval -->
      <section class="card panel" bind:this={panel} tabindex="-1" aria-label="Record {at + 1} of {list.length}">
        <div class="flex items-center gap-2">
          <div class="min-w-0 flex-1"><h2 class="truncate text-lg">{current.name || "No name yet"}</h2><p class="text-muted-foreground text-sm">Record {at + 1} of {list.length.toLocaleString()}</p></div>
          {#if detail.state === "approved"}<Chip tone="good">Approved</Chip>{:else if detail.state === "skipped"}<Chip>Skipped</Chip>{:else if finished}<Chip tone="good">{detail.state === "added" ? "Added" : "Updated"}</Chip>{:else if current.open || needsChoice}<Chip tone="warn">{plural(current.open + (needsChoice ? 1 : 0), "thing")} to check</Chip>{:else}<Chip tone="good">Clear</Chip>{/if}
          <button type="button" class="step" aria-label="Previous record" title="Previous (P)" onclick={() => step(-1)}><ChevronLeft size={18} aria-hidden="true" /></button>
          <button type="button" class="step" aria-label="Next record" title="Next (N)" onclick={() => step(1)}><ChevronRight size={18} aria-hidden="true" /></button>
        </div>

        {#if (detail.doubts.length || detail.seen) && !finished}
          <div class="about" class:done={!aboutOpen}>
            <ul class="grid gap-1 text-sm font-semibold">{#each detail.doubts as d (d)}<li>{doubtText[d]}</li>{/each}{#if detail.seen}<li>This was scanned and added before.</li>{/if}</ul>
            {#if aboutOpen}<Button id="{uid}-about" size="sm" variant="secondary" disabled={busy} onclick={() => settle("record")}>This is one customer</Button>{:else}<button type="button" class="text-sm underline" onclick={() => settle("record", false)}>Look again</button>{/if}
          </div>
        {/if}

        {#if detail.likely.length && !finished}
          <div class="note grid gap-3">
            <div class="flex items-center gap-3"><Nura mood="think" size={48} /><p><b>Possible duplicate.</b> {detail.action === "add" ? "You chose to add this as a new customer." : detail.action === "update" ? "You chose to update a customer." : "Choose what to do before you approve it."}</p></div>
            <ul class="grid gap-2">
              {#each detail.likely as l, i (l.id)}
                <li class="twin">
                  <p class="text-sm"><b>{l.name}</b> {l.id.startsWith("record:") ? "in this scan" : ""} has {l.why.length ? matchText(l) : "exactly the same text"}.</p>
                  {#if l.id.startsWith("record:")}
                    <button type="button" class="text-sm underline" onclick={() => go(l.id.slice(7))}>Show that record</button>
                  {:else}
                    <Button id={i === 0 ? `${uid}-twin` : undefined} size="sm" variant={updating === l.id ? "default" : "secondary"} disabled={busy} onclick={() => startUpdate(l.id)}>Update {l.name}</Button>
                  {/if}
                  {#if updating === l.id && differences[l.id]}
                    <div class="grid gap-2">
                      {#if differences[l.id].length === 0}<p class="text-sm">Nothing differs, so there is nothing to update. You can skip this record.</p>{/if}
                      {#each differences[l.id] as d (d.field)}
                        <label class="diff"><input type="checkbox" class="tick" checked={(chosen[l.id] ?? []).includes(d.field)} onchange={(e) => pick(l.id, d.field, e.currentTarget.checked)} /><span class="text-sm"><b>{fieldNames[d.field]}</b><br />{#if d.now !== null}<s>{show(d.field, d.now)}</s>{" "}{/if}{show(d.field, d.new)}</span></label>
                      {/each}
                      {#if differences[l.id].length}<Button size="sm" disabled={busy || !(chosen[l.id] ?? []).length} onclick={() => choose("update", l.id)}>{detail.action === "update" && detail.target === l.id ? "Change what is updated" : `Update ${plural((chosen[l.id] ?? []).length, "value")}`}</Button>{/if}
                    </div>
                  {/if}
                </li>
              {/each}
            </ul>
            <div class="flex flex-wrap gap-2"><Button id={detail.likely[0].id.startsWith("record:") ? `${uid}-twin` : undefined} size="sm" variant="secondary" disabled={busy} aria-pressed={detail.action === "add"} onclick={() => choose("add")}>{detail.action === "add" ? "Adding as a new customer" : "Add as a new customer"}</Button><Button size="sm" variant="ghost" disabled={busy} onclick={skip}>Skip this one</Button></div>
          </div>
        {/if}

        <div class="grid gap-3">
          {#each detail.reads as r (r.field)}
            {@const bad = isOpen(r)}
            <div class="field" class:bad>
              <div class="flex items-baseline gap-2">{#if r.field === "name"}<span class="font-bold">Name</span>{:else}<label class="font-bold" for="{uid}-{r.field}">{fieldNames[r.field]}</label>{/if}
                {#if r.edited}<span class="text-muted-foreground text-xs">Changed by you. <button type="button" class="underline" disabled={finished} onclick={() => edit(r.field, null)}>Use what was read</button></span>{:else if r.settled && r.marks.length}<span class="inline-flex items-center gap-1 text-xs font-semibold text-[var(--good)]"><Check size={13} aria-hidden="true" />Checked by you</span>{/if}
              </div>
              {#if r.field === "name"}
                <!-- The first name box has the name's id, so jumping to the name lands in it. -->
                <div class="two">
                  {#each [["first_name", "First name", `${uid}-name`], ["last_name", "Last name", `${uid}-last_name`]] as [part, label, box] (part)}
                    <div class="grid gap-1"><label class="text-muted-foreground text-sm" for={box}>{label}</label>
                      <Input id={box} data-field={part} disabled={finished} bind:value={drafts[part]} autocomplete="off" spellcheck={false} aria-invalid={!!errors[part] || bad} aria-describedby={bad || errors[part] ? `${uid}-name-note` : undefined} onfocus={() => (focused = "name")} onblur={() => leave(part)} />
                      {#if errors[part]}<p class="problem text-destructive" role="alert">{errors[part]}</p>{/if}</div>
                  {/each}
                </div>
              {:else if r.field === "status"}
                <select id="{uid}-{r.field}" data-field={r.field} class="select" disabled={finished} bind:value={drafts[r.field]} onfocus={() => (focused = r.field)} onchange={() => leave(r.field)}><option value="">Not set</option>{#each statuses as [key, label] (key)}<option value={key}>{label}</option>{/each}</select>
              {:else}
                <Input id="{uid}-{r.field}" data-field={r.field} type={type(r.field)} disabled={finished} bind:value={drafts[r.field]} autocomplete="off" spellcheck={false} aria-invalid={!!errors[r.field] || bad} aria-describedby={bad || errors[r.field] ? `${uid}-${r.field}-note` : undefined} onfocus={() => (focused = r.field)} onblur={() => leave(r.field)} />
              {/if}
              {#if errors[r.field]}<p id="{uid}-{r.field}-note" class="problem text-destructive" role="alert">{errors[r.field]}</p>{/if}
              {#if bad}
                <div class="grid gap-2" id={errors[r.field] ? undefined : `${uid}-${r.field}-note`}>
                  {#if page && !r.marks.includes("hidden")}{#each r.spots as spot, i (i)}{@const from = status.pages.find((p) => p.id === spot.page)}{@const url = from && pictures.get(from)}{#if from && url}<Crop page={from} {spot} {url} label={fieldNames[r.field]} />{/if}{/each}{/if}
                  <p class="text-sm">{#if r.read && !r.marks.includes("hidden")}Read as <b class="break-all">{r.read}</b>.{" "}{/if}{#if r.others.length}Also read as <b class="break-all">{r.others.join(", ")}</b>.{" "}{/if}{r.marks.map((m) => markText(m, r.field)).join(" ")}</p>
                  <div class="flex flex-wrap gap-2" id="{uid}-{r.field}-choices">
                    {#if r.marks.includes("two_digit_year")}{#each centuries(r.read, todayText()) as date (date)}<Button size="sm" variant="secondary" onclick={() => edit(r.field, date).then((ok) => { if (ok) void nextDoubt(); })}>{day(date)}</Button>{/each}{/if}
                    {#if !r.field.endsWith("_date") && r.field !== "status"}{#each r.others.filter((o) => o.trim()) as o (o)}<Button size="sm" variant="secondary" onclick={() => edit(r.field, o).then((ok) => { if (ok) void nextDoubt(); })}>{o}</Button>{/each}{/if}
                    {#if r.field !== "name" || r.value !== null}<Button size="sm" variant="secondary" disabled={busy} onclick={() => settle(r.field)}>{r.value === null ? (r.marks.includes("text_gateway") ? "Keep it as the email" : "Leave it empty") : "It's right"}</Button>{/if}
                  </div>
                </div>
              {:else if r.reordered}<p class="text-muted-foreground text-sm">Printed as {r.read}</p>{/if}
            </div>
          {/each}
          {#each extra as field (field)}
            <div class="field"><label class="font-bold" for="{uid}-{field}">{fieldNames[field]}</label>
              {#if field === "status"}<select id="{uid}-{field}" data-field={field} class="select" bind:value={drafts[field]} onfocus={() => (focused = field)} onchange={() => leave(field)}><option value="">Not set</option>{#each statuses as [key, label] (key)}<option value={key}>{label}</option>{/each}</select>
              {:else}<Input id="{uid}-{field}" data-field={field} type={type(field)} bind:value={drafts[field]} autocomplete="off" aria-invalid={!!errors[field]} onfocus={() => (focused = field)} onblur={() => leave(field)} />{/if}
              {#if errors[field]}<p class="problem text-destructive" role="alert">{errors[field]}</p>{/if}</div>
          {/each}
          {#if others.length && !finished}<select class="select" aria-label="Add a value that isn't on the page" value="" onchange={(e) => { const f = e.currentTarget.value; if (f) { drafts[f] = ""; extra = [...extra, f]; e.currentTarget.value = ""; void focusField(f); } }}><option value="">Add a value that isn't on the page</option>{#each others as [key, label] (key)}<option value={key}>{label}</option>{/each}</select>{/if}
        </div>

        {#if !finished}
          <div class="actions">
            <Button disabled={busy || detail.state === "approved"} onclick={approve}>{detail.state === "approved" ? "Approved" : ready ? "Approve" : "Next to check"} <kbd>return</kbd></Button>
            <Button variant="secondary" disabled={busy} onclick={skip}>{detail.state === "skipped" ? "Bring back" : "Skip"} <kbd>S</kbd></Button>
          </div>
        {/if}
      </section>
    {/if}
  </div>
  <p class="hints" aria-label="Keyboard shortcuts"><span><kbd>return</kbd> approve, or confirm a value</span><span><kbd>E</kbd> edit</span><span><kbd>D</kbd> next value to check</span><span><kbd>S</kbd> skip</span><span><kbd>N</kbd> <kbd>P</kbd> next, previous</span><span><kbd>esc</kbd> leave a field</span></p>
  <section class="card grid gap-3" aria-label="All records">
    <div class="flex flex-wrap gap-2" role="group" aria-label="Show">
      {#each [["all", "All", list.length], ["look", "To look at", look], ["approved", "Approved", approved], ["skipped", "Skipped", list.filter((r) => r.state === "skipped").length]] as [key, label, n] (key)}<button type="button" class="pill" aria-pressed={which === key} onclick={() => (which = key as typeof which)}>{label} {n.toLocaleString()}</button>{/each}
    </div>
    <ul class="all">
      {#each shown.slice(0, 500) as r (r.id)}
        <li><button type="button" id="{uid}-row-{r.id}" class="row" aria-current={r.id === id ? "true" : undefined} onclick={() => go(r.id)}><span class="truncate font-semibold">{r.name || "No name yet"}</span>
          {#if r.state === "approved"}<Chip tone="good">Approved</Chip>{:else if r.state === "skipped"}<Chip>Skipped</Chip>{:else if r.state !== "open"}<Chip tone="good">{r.state === "added" ? "Added" : "Updated"}</Chip>{:else if r.clear}<Chip tone="info">Clear</Chip>{:else if r.twins}<Chip tone="warn">Possible duplicate</Chip>{:else}<Chip tone="warn">{r.open ? `${r.open} to check` : "To match"}</Chip>{/if}</button></li>
      {/each}
    </ul>
    {#if shown.length > 500}<p class="text-muted-foreground text-sm">The first 500 of {shown.length.toLocaleString()} are listed. D goes to the next one that needs a look.</p>{/if}
  </section>
{/if}

<Ask bind:open={asking} title="Approve {plural(clear, 'record')}?" detail="None of these have a flagged value or match a customer you have.{look > 0 ? ` The ${look.toLocaleString()} that ${look === 1 ? 'needs' : 'need'} a look ${look === 1 ? 'stays' : 'stay'} in your list.` : ''} A misread digit can look right and go unflagged, so skim them first." action="Approve {clear.toLocaleString()}" onconfirm={approveClear} />

<style>
  .bar { display: flex; flex-wrap: wrap; align-items: center; gap: 14px; padding: 10px 18px; border-radius: 99px; background: var(--card); }
  .face { display: grid; min-width: 4px; }
  .meter { height: 10px; border-radius: 99px; background: var(--muted); overflow: hidden; }
  .meter i { display: block; height: 100%; border-radius: 99px; background: var(--section); transition: width 0.4s cubic-bezier(0.2, 1.2, 0.4, 1); }
  .review { display: grid; grid-template-columns: minmax(0, 1.35fr) minmax(310px, 1fr); gap: 14px; align-items: start; }
  .left { position: sticky; top: 0; min-width: 0; }
  .panel { display: grid; grid-template-columns: minmax(0, 1fr); gap: 14px; max-width: none; width: auto; min-width: 0; }
  .panel:focus { outline: none; }
  .step { display: grid; place-items: center; width: 34px; height: 34px; flex: none; border-radius: var(--pebble-1); background: var(--secondary); transition: border-radius 0.4s ease-out, scale 0.5s var(--ease-blubber); }
  .step + .step { border-radius: var(--pebble-3); }
  @media (hover: hover) { .step:hover { border-radius: var(--pebble-2); } }
  .field { display: grid; gap: 6px; padding: 4px 0; }
  .field :global(:is(input, select)) { scroll-margin: 70px 0 110px; }
  .field.bad { padding: 12px 14px; border-radius: 20px; background: color-mix(in srgb, var(--warn) 13%, var(--card)); box-shadow: inset 4px 0 0 var(--warn); }
  .about { display: grid; gap: 8px; justify-items: start; padding: 12px 14px; border-radius: 20px; background: color-mix(in srgb, var(--warn) 13%, var(--card)); }
  .about.done { background: var(--muted); }
  .twin { display: grid; gap: 8px; justify-items: start; padding: 10px 12px; border-radius: 18px; background: var(--card); }
  .diff { display: flex; gap: 10px; align-items: start; }
  .diff s { color: var(--muted-foreground); }
  .actions { position: sticky; bottom: 0; display: flex; flex-wrap: wrap; gap: 8px; margin: 0 -8px -8px; padding: 10px 8px; border-radius: 0 0 24px 24px; background: var(--card); }
  .actions :global([data-slot="button"]:first-child) { flex: 1; }
  kbd { padding: 1px 7px; border-radius: 7px; box-shadow: inset 0 0 0 1.5px color-mix(in srgb, currentColor 55%, transparent); font: inherit; font-size: 12px; font-weight: 700; }
  .hints { display: flex; flex-wrap: wrap; gap: 6px 18px; justify-content: center; font-size: 13px; color: var(--muted-foreground); }
  .all { display: grid; grid-template-columns: repeat(auto-fill, minmax(230px, 1fr)); gap: 6px; max-height: 320px; overflow: auto; padding: 4px; }
  .row { display: flex; gap: 8px; align-items: center; justify-content: space-between; width: 100%; min-width: 0; padding: 7px 8px 7px 14px; border-radius: 99px; background: var(--background); text-align: left; }
  .row[aria-current] { box-shadow: 0 0 0 2.5px var(--section); }
  @container page (width < 1000px) { .review { grid-template-columns: minmax(0, 1fr); } .left { position: static; } .left :global(.view) { max-height: 320px; } }
  @media (prefers-reduced-motion: reduce) { .meter i { transition: none; } }
</style>
