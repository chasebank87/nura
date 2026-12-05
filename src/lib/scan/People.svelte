<script lang="ts">
  import { Check, ChevronLeft, ChevronRight, Scissors } from "@lucide/svelte";
  import { tick, untrack } from "svelte";
  import Ask from "$lib/app/Ask.svelte";
  import Chip from "$lib/app/Chip.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { day, plural, todayText } from "$lib/app/format";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { fieldNames, matchText, statusName } from "$lib/customers/api";
  import Nura, { type Mood } from "$lib/nura/Nura.svelte";
  import { prefs } from "$lib/settings/prefs.svelte";
  import { burst } from "$lib/today/burst";
  import { explainScan, scan, type Detail, type Difference, type LineView, type Read, type Status, type Summary, type Unread as UnreadLine } from "./api";
  import Crop from "./Crop.svelte";
  import { Pictures } from "./pictures.svelte";
  import { firm, following, isOpen, questions, valueId, type Question } from "./questions";
  import Strip from "./Strip.svelte";
  import Unread from "./Unread.svelte";
  import { allowanceName, centuries, choices, doubtText, markText, meaningName, meanings, nextOpen, policyNames } from "./words";

  let { status, onfinish, onmatch, reload }: { status: Status; onfinish: () => void; onmatch: () => void; reload: () => Promise<unknown> } = $props();

  const uid = $props.id();
  const pictures = new Pictures(8);
  let list = $state.raw<Summary[]>([]);
  let unread = $state.raw<UnreadLine[]>([]);
  let showUnread = $state(false);
  let loaded = $state(false);
  let id = $state("");
  let detail = $state.raw<Detail>();
  /** The question that is shown: an open one, or a value that was opened to change it. */
  let at = $state("");
  let draft = $state("");
  // The name is typed in two parts.
  let first = $state("");
  let last = $state("");
  let error = $state("");
  let problem = $state("");
  let said = $state("");
  let busy = $state(false);
  let asking = $state(false);
  let happy = $state(false);
  let panel = $state<HTMLElement>();
  let cheer = $state<HTMLElement>();
  let differences = $state<Record<string, Difference[]>>({});
  let chosen = $state<Record<string, string[]>>({});
  let which = $state<"all" | "look" | "approved" | "skipped">("all");
  let find = $state("");

  const index = $derived(list.findIndex((r) => r.id === id));
  const current = $derived(list[index]);
  const decided = $derived(list.filter((r) => r.state !== "open").length);
  const clear = $derived(list.filter((r) => r.clear).length);
  const look = $derived(list.filter((r) => r.state === "open" && !r.clear).length);
  const approved = $derived(list.filter((r) => r.state === "approved").length);
  const missed = $derived(unread.filter((u) => !u.decision).length);
  const shown = $derived(list.filter((r) => (which === "all" || (which === "look" ? r.state === "open" && !r.clear : r.state === which)) && r.name.toLowerCase().includes(find.trim().toLowerCase())));
  const finished = $derived(detail?.state === "added" || detail?.state === "updated");
  const asked = $derived(detail && !finished ? questions(detail) : []);
  const question = $derived.by<Question | undefined>(() => {
    const open = asked.find((q) => q.id === at);
    if (open || !detail || !at) return open;
    // A value without a mark, opened to change it.
    for (const line of [null, ...detail.lines]) {
      const field = at.startsWith(`${line?.id ?? ""}:`) ? at.slice((line?.id ?? "").length + 1) : "";
      const read = (line ? line.reads : detail.reads).find((r) => r.field === field) ?? (field && (line || choices.some(([c]) => c === field)) ? blank(field) : undefined);
      if (read && (line || field in fieldNames)) return { kind: "value", id: at, line, read, open: false };
    }
  });
  const unmatched = $derived(status.groups.some((g) => !g.confirmed));
  const noCarrier = $derived(!!detail && detail.lines.some((l) => l.wants) && !detail.carrier);
  const ready = $derived(!!detail && !finished && asked.length === 0 && !noCarrier);
  const mood = $derived<Mood>(happy ? "joy" : problem ? "worry" : decided === list.length ? "happy" : ready ? "happy" : "think");
  const focus = $derived(question?.kind === "value" ? question.read.spots[0] : undefined);
  const MAIN = ["name", "birth_date", "member_id", "phone", "email"] as const;
  const blank = (field: string): Read => ({ field, read: "", value: null, marks: [], settled: false, edited: false, reordered: false, others: [], spots: [], first: null, last: null });
  const main = $derived(detail ? [...MAIN.map((f) => detail!.reads.find((r) => r.field === f) ?? blank(f)), ...detail.reads.filter((r) => !(MAIN as readonly string[]).includes(r.field))] : []);
  const others = $derived(choices.filter(([key]) => key in fieldNames && !main.some((r) => r.field === key)));
  const POLICY = ["product", "policy_number", "effective_date", "end_date", "sale_date", "policy_status", "allowance"] as const;
  const columns = $derived(detail ? POLICY.filter((f) => (f !== "allowance" && f !== "policy_number") || detail!.lines.some((l) => l.reads.some((r) => r.field === f))) : []);

  // The pages of this person and of the next one are ready before they are needed.
  $effect(() => {
    const pages = new Set([...(detail?.lines.flatMap((l) => l.spots.map((s) => s.page)) ?? []), list[index + 1]?.page, list[index + 2]?.page]);
    for (const p of status.pages) if (pages.has(p.id)) void pictures.want(p);
  });

  const label = (field: string) => policyNames[field] ?? fieldNames[field] ?? field;
  const short = (iso: string) => iso.replace(/^(\d{4})-(\d\d)-(\d\d)$/, "$2/$3/$1");
  function text(r: Read): string {
    if (r.value === null) return "";
    if (r.field.endsWith("_date")) return short(r.value);
    if (r.field === "policy_status") return meaningName(r.value);
    if (r.field === "allowance") return allowanceName(r.value);
    return r.field === "status" ? statusName(r.value) : r.value;
  }
  const isDate = (field: string) => field.endsWith("_date");

  let turn = 0;
  async function refresh() {
    const mine = ++turn;
    try {
      const [next, lines] = await Promise.all([scan.records(), scan.unread()]);
      if (mine !== turn) return;
      [list, unread] = [next, lines];
      if (!next.some((r) => r.id === id)) id = next.find((r) => r.state === "open" && !r.clear)?.id ?? next.find((r) => r.state === "open")?.id ?? next[0]?.id ?? "";
    } catch (raw) {
      problem = explainScan(raw);
    }
    loaded = true;
  }
  $effect(() => { untrack(() => void refresh()); });

  let reading = 0;
  async function open(next: string, keep = false) {
    const mine = ++reading;
    try {
      const found = await scan.record(next);
      if (mine !== reading) return;
      const before = asked;
      detail = found;
      error = "";
      if (keep) return void (await point(following(before, questions(found), at)?.id ?? ""));
      await point(found.state === "added" || found.state === "updated" ? "" : (questions(found)[0]?.id ?? ""));
    } catch (raw) {
      problem = explainScan(raw);
    }
  }
  $effect(() => {
    const next = id;
    untrack(() => { at = ""; differences = {}; chosen = {}; if (next) void open(next); });
  });

  function reset(r: Read) {
    draft = start(r);
    first = r.first ?? "";
    last = r.last ?? "";
  }
  /** True when a part of the name was typed and not saved yet. */
  const partsChanged = (r: Read) => r.field === "name" && (first.trim() !== (r.first ?? "") || last.trim() !== (r.last ?? ""));
  /** Whether there is typing to save. */
  const changed = (r: Read) => (r.field === "name" ? partsChanged(r) : draft.trim() !== start(r));

  /** What a value starts with. A date that isn't sure starts empty, and other text shows what was read. */
  function start(r: Read): string {
    if (r.value !== null) return r.value;
    if (r.edited || r.settled || ["hidden", "not_printed", "text_gateway"].some((m) => r.marks.includes(m)) || isDate(r.field) || ["status", "policy_status", "allowance"].includes(r.field)) return "";
    return r.read;
  }

  /** `take` puts the cursor in the field. Without it the keys of the review work at once. */
  async function point(next: string, take = false) {
    at = next;
    error = "";
    await tick();
    if (question?.kind === "value") reset(question.read);
    if (question?.kind === "familiar" && detail) for (const l of detail.likely) void compare(l.id);
    if (question?.kind === "existing") chosen[question.line.id] ??= question.line.existing?.differences.filter((d) => d.now === null).map((d) => d.field) ?? [];
    await tick();
    if (!take) return void panel?.focus({ preventScroll: true });
    const field = document.getElementById(`${uid}-answer`);
    if (field) {
      field.focus({ preventScroll: true });
      if (field instanceof HTMLInputElement && field.type === "text") field.select();
    } else panel?.focus({ preventScroll: true });
  }

  async function run(work: () => Promise<unknown>): Promise<boolean> {
    if (busy) return false;
    busy = true;
    problem = "";
    try {
      await work();
      return true;
    } catch (raw) {
      problem = explainScan(raw);
      return false;
    } finally {
      busy = false;
    }
  }

  async function again() {
    await refresh();
    if (id === detail?.id || !detail) await open(id, true);
  }
  const answer = async (work: () => Promise<unknown>) => { if (await run(work)) await again(); };

  async function save(value: string | null): Promise<boolean> {
    if (question?.kind !== "value" || !detail) return false;
    const { read, line } = question;
    error = "";
    try {
      await scan.edit(line?.id ?? detail.id, read.field, value);
      await again();
      return true;
    } catch (raw) {
      error = explainScan(raw);
      return false;
    }
  }
  /** Saves the typed parts of the name. Each part that changed is its own answer. */
  async function saveParts(): Promise<boolean> {
    if (question?.kind !== "value" || !detail) return false;
    const { read, line } = question;
    const at = line?.id ?? detail.id;
    error = "";
    try {
      if (first.trim() !== (read.first ?? "")) await scan.edit(at, "first_name", first.trim());
      if (last.trim() !== (read.last ?? "")) await scan.edit(at, "last_name", last.trim());
      await again();
      return true;
    } catch (raw) {
      error = explainScan(raw);
      await again();
      return false;
    }
  }
  const settle = (field: string, line: LineView | null = null) => answer(() => scan.settle(line?.id ?? detail!.id, field, true));

  /** Return: a changed value is saved, and an unchanged one is confirmed when that is enough. */
  async function confirm() {
    if (question?.kind !== "value") return;
    const { read, line } = question;
    const typed = draft.trim();
    if (read.field === "name" && partsChanged(read)) return void (await saveParts());
    if (read.field !== "name" && typed !== start(read)) return void (await save(typed));
    if (!question.open) return void point(asked[0]?.id ?? "");
    if (firm(read)) return void (error = read.field === "name" ? "A customer needs a first or last name." : "Choose or type a value first.");
    // What can't be saved as it is must be left empty on purpose, never by a quick Return.
    if (read.value === null && typed !== "") return void (await save(typed));
    if (read.value === null) return void (document.querySelector(`#${CSS.escape(uid)}-choices button`) as HTMLElement | null)?.focus();
    await settle(read.field, line);
  }

  /** Return outside a field: answers what one key may answer, and approves when nothing is left. */
  async function forward() {
    if (!question || finished || (question.kind === "value" && !question.open)) return approve();
    if (question.kind === "line" && !question.line.doubts.includes("unread")) return settle("record", question.line);
    if (question.kind === "value" && !firm(question.read) && question.read.value !== null) return settle(question.read.field, question.line);
    // Anything else needs a choice, so the cursor goes to it.
    await point(question.id, true);
  }

  async function go(next: string) {
    showUnread = false;
    if (next === id) return void point(asked[0]?.id ?? "");
    id = next;
    document.getElementById(`${uid}-row-${next}`)?.scrollIntoView({ block: "nearest" });
  }
  const step = (by: number) => { const next = list[(index + by + list.length) % list.length]; if (next) void go(next.id); };
  function nextMarked() {
    const rest = [...list.slice(index + 1), ...list.slice(0, Math.max(0, index))];
    const next = rest.find((r) => r.state === "open" && !r.clear);
    if (next) void go(next.id);
    else if (missed) showUnread = true;
    else said = "Nobody else needs a look";
  }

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
    if (asked.length) return void point(asked[0].id);
    const { id: person, action, target, fields } = detail;
    if (!(await run(() => scan.decide(person, { state: "approved", action, target, fields })))) return;
    celebrate();
    said = `${current?.name ?? "Person"} approved`;
    await after(person);
  }
  async function skip() {
    if (!detail || finished) return;
    const person = detail.id;
    if (!(await run(() => scan.decide(person, { state: detail!.state === "skipped" ? "open" : "skipped", action: detail!.action, target: detail!.target, fields: detail!.fields })))) return;
    said = `${current?.name ?? "Person"} ${current?.state === "skipped" ? "is back" : "skipped"}`;
    await after(person);
  }
  async function after(person: string) {
    await refresh();
    const rest = list.filter((r) => r.state === "open" && !r.clear);
    const from = list.findIndex((r) => r.id === person);
    const next = rest.find((r) => list.indexOf(r) > from)?.id ?? rest[0]?.id ?? nextOpen(list, person);
    if (next && next !== person && list[from]?.state !== "open") await go(next);
    else await open(person);
  }

  async function approveClear() {
    const count = clear;
    if (!(await run(() => scan.approveClear(count)))) return;
    celebrate();
    said = `${plural(count, "person", "people")} approved`;
    await after(id);
  }

  async function compare(customer: string) {
    const found = await scan.differences(detail!.id, customer).catch(() => []);
    differences[customer] = found;
    // Filling an empty field loses nothing. Replacing a value is a choice.
    chosen[customer] ??= found.filter((d) => d.now === null).map((d) => d.field);
  }
  function pick(key: string, field: string, on: boolean) {
    const now = chosen[key] ?? [];
    chosen[key] = on ? [...now, field] : now.filter((f) => f !== field);
  }
  const decide = (action: "add" | "update", target: string | null = null) => answer(() => scan.decide(detail!.id, { state: "open", action, target, fields: target ? (chosen[target] ?? []) : [] }));
  const policy = (line: LineView, action: "add" | "update" | "none" | null, fields: string[] = []) => answer(() => scan.policy(line.id, action, fields));
  const join = (other: string) => answer(() => scan.join(other, detail!.id));
  const showDifference = (d: Difference, value: string | null) => (value === null ? "Empty" : isDate(d.field) ? day(value) : d.field === "allowance" ? allowanceName(value) : d.field === "status" ? (value === "lead" ? statusName(value) : meaningName(value) || statusName(value)) : value);

  const typing = (t: EventTarget | null) => t instanceof HTMLElement && t.matches("input:not([type=checkbox]), textarea, select");
  function keys(event: KeyboardEvent) {
    if (event.metaKey || event.ctrlKey || event.altKey || event.defaultPrevented || showUnread || document.querySelector("[role=dialog][data-state=open], dialog[open]")) return;
    const target = event.target as HTMLElement;
    if (target.id === `${uid}-answer`) {
      if (event.key === "Enter") { event.preventDefault(); void confirm(); }
      else if (event.key === "Escape") { event.preventDefault(); if (question?.kind === "value") reset(question.read); error = ""; panel?.focus({ preventScroll: true }); }
      return;
    }
    if (typing(target) || event.repeat) return;
    const key = event.key.length === 1 ? event.key.toLowerCase() : event.key;
    if (key === "Enter" && target.closest("button, a, summary, label")) return;
    if (/^[1-9]$/.test(key)) {
      const all = document.querySelectorAll<HTMLButtonElement>(`#${CSS.escape(uid)}-choices button`);
      if (all[Number(key) - 1]) { event.preventDefault(); all[Number(key) - 1].click(); }
      return;
    }
    const does: Record<string, () => unknown> = {
      Enter: forward, s: skip, d: nextMarked, n: () => step(1), p: () => step(-1), j: () => step(1), k: () => step(-1), ArrowRight: () => step(1), ArrowLeft: () => step(-1),
      e: () => point(question?.kind === "value" ? question.id : (asked.find((q) => q.kind === "value")?.id ?? valueId(null, "name")), true),
    };
    if (does[key]) { event.preventDefault(); void does[key](); }
  }
  const title = (q: Question) => (q.kind === "value" ? `${label(q.read.field)}${q.line && detail && detail.lines.length > 1 ? `, line ${detail.lines.indexOf(q.line) + 1}` : ""}` : q.kind === "line" ? "About this line" : q.kind === "familiar" ? "Possible duplicate" : q.kind === "repeat" ? "Printed twice" : q.kind === "existing" ? "Policy is here already" : q.kind === "apart" ? "Same member ID, another person?" : "The same person?");
</script>

<svelte:document onkeydown={keys} />
<p class="sr-only" role="status">{said}</p>

{#if loaded && list.length === 0 && !unread.length}
  <section class="card"><Empty mood="think" title="No records yet" detail="Read some pages first. If a page was unclear, mark it by hand." /></section>
{:else if loaded}
  <section class="bar" aria-label="Progress">
    <span class="face" bind:this={cheer}><Nura {mood} size={44} /></span>
    <div class="grid min-w-0 flex-1 gap-1">
      <p class="text-sm"><b>{decided.toLocaleString()} of {plural(list.length, "person", "people")} decided.</b> <span class="text-muted-foreground">{approved.toLocaleString()} approved, {look.toLocaleString()} to look at, {clear.toLocaleString()} clear</span></p>
      <div class="meter" role="progressbar" aria-label="People decided" aria-valuemin={0} aria-valuemax={list.length} aria-valuenow={decided}><i style="width:{(decided / Math.max(1, list.length)) * 100}%"></i></div>
    </div>
    {#if unread.length}<button type="button" class="queue" class:open={missed > 0} aria-pressed={showUnread} onclick={() => (showUnread = !showUnread)}>{missed ? `${plural(missed, "line")} not read` : "Unread lines decided"}</button>{/if}
    {#if clear}<Button size="sm" variant="secondary" disabled={busy} onclick={() => (asking = true)}>Approve {clear.toLocaleString()} clear</Button>{/if}
    <Button size="sm" onclick={onfinish}>Finish</Button>
  </section>
  {#if unmatched || noCarrier}<p class="note py-2 text-sm" role="status">{unmatched ? "People can be approved once their columns are matched." : "Enter the carrier of these policies before you approve anyone."} <button type="button" class="underline" onclick={onmatch}>Match columns</button></p>{/if}
  {#if problem}<p class="note bad py-2" role="alert">{problem}</p>{/if}
  <div class="review">
    <section class="people" aria-label="All people">
      <div class="flex flex-wrap gap-1" role="group" aria-label="Show">
        {#each [["all", "All", list.length], ["look", "Look at", look], ["approved", "Approved", approved], ["skipped", "Skipped", list.filter((r) => r.state === "skipped").length]] as [key, name, n] (key)}<button type="button" class="pill tight" aria-pressed={which === key} onclick={() => (which = key as typeof which)}>{name} {n.toLocaleString()}</button>{/each}
      </div>
      <Input class="h-8" type="search" aria-label="Find a person in this scan" placeholder="Find a name" bind:value={find} />
      <ul class="rows">
        {#each shown.slice(0, 400) as r (r.id)}
          <li><button type="button" id="{uid}-row-{r.id}" class="row" aria-current={r.id === id && !showUnread ? "true" : undefined} onclick={() => go(r.id)}>
            <span class="min-w-0 flex-1 truncate">{r.name || "No name yet"}{#if r.lines > 1}<span class="text-muted-foreground ml-1.5 text-xs">{r.lines} lines</span>{/if}</span>
            {#if r.state === "approved"}<Check size={16} class="text-[var(--good)]" aria-label="Approved" />{:else if r.state === "skipped"}<span class="tag">Skipped</span>{:else if r.state !== "open"}<span class="tag good">{r.state === "added" ? "Added" : "Updated"}</span>{:else if r.clear}<span class="dot" role="img" aria-label="Clear"></span>{:else}<span class="tag warn" aria-label="{r.open + r.twins} to check">{r.open + r.twins || "Match"}</span>{/if}
          </button></li>
        {/each}
      </ul>
      {#if shown.length > 400}<p class="text-muted-foreground text-xs">The first 400 of {shown.length.toLocaleString()}.</p>{/if}
    </section>

    {#if showUnread}
      <Unread {status} list={unread} onclose={() => (showUnread = false)} ondone={async () => { await refresh(); await reload(); }} />
    {:else if detail && current}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex -- keys work from here after an approval -->
      <section class="card person" bind:this={panel} tabindex="-1" aria-label="Person {index + 1} of {list.length}">
        <div class="flex items-center gap-2">
          <h2 class="min-w-0 flex-1 truncate text-lg">{current.name || "No name yet"} <span class="text-muted-foreground text-sm font-normal">{index + 1} of {list.length.toLocaleString()}</span></h2>
          {#if detail.state === "approved"}<Chip tone="good">Approved</Chip>{:else if detail.state === "skipped"}<Chip>Skipped</Chip>{:else if finished}<Chip tone="good">{detail.state === "added" ? "Added" : "Updated"}</Chip>{:else if asked.length}<Chip tone="warn">{asked.length} to check</Chip>{:else if ready}<Chip tone="good">Clear</Chip>{/if}
          <button type="button" class="step" aria-label="Previous person" title="Previous (P)" onclick={() => step(-1)}><ChevronLeft size={17} aria-hidden="true" /></button>
          <button type="button" class="step" aria-label="Next person" title="Next (N)" onclick={() => step(1)}><ChevronRight size={17} aria-hidden="true" /></button>
        </div>

        <div class="strips">
          {#each detail.lines as l, i (l.id)}
            {@const page = status.pages.find((p) => p.id === l.spots[0]?.page)}
            {@const near = focus && l.spots.some((s) => s.page === focus.page && Math.abs(s.y + s.h / 2 - focus.y - focus.h / 2) < 0.012) ? focus : undefined}
            {#if page}<Strip {page} url={pictures.get(page)} spots={l.spots} focus={near} marks={near ? [] : [...l.reads, ...(i === 0 ? detail.reads : [])].filter(isOpen).flatMap((r) => r.spots)} label="Line {i + 1} as it is printed, page {status.pages.indexOf(page) + 1}" />
            {:else}<p class="text-muted-foreground text-sm">The page of this line was removed.</p>{/if}
          {/each}
        </div>

        <dl class="values">
          {#each main as r (r.field)}
            {@const key = valueId(null, r.field)}
            {#if r.field === "name"}
              <div><dt>First name</dt><dd>{@render value({ ...r, field: "first_name", value: r.first }, key)}</dd></div>
              <div><dt>Last name</dt><dd>{@render value({ ...r, field: "last_name", value: r.last, read: "" }, key)}</dd></div>
            {:else}
              <div class:wide={r.field === "email" || r.field === "address" || r.field === "notes"}><dt>{fieldNames[r.field]}</dt><dd>{@render value(r, key)}</dd></div>
            {/if}
          {/each}
        </dl>

        <div class="policies" role="region" aria-label="Policies of {current.name}">
          <table>
            <thead><tr>{#each columns as f (f)}<th scope="col" class={f}>{policyNames[f]}</th>{/each}<th><span class="sr-only">What happens</span></th></tr></thead>
            <tbody>
              {#each detail.lines as l, i (l.id)}
                <tr class:off={!l.wants || l.choice.action === "update"}>
                  {#each columns as f (f)}<td>{@render value(l.reads.find((r) => r.field === f) ?? blank(f), valueId(l, f), l)}</td>{/each}
                  <td class="end">
                    {#if !finished}
                      <select class="select h-[30px]" aria-label="What happens with the policy on line {i + 1}" value={l.choice.action ?? ""} onchange={(e) => { const v = e.currentTarget.value; e.currentTarget.value = l.choice.action ?? ""; if (v === "update") void point(`${l.id}:existing`); else void policy(l, (v || null) as "add" | "none" | null); }}>
                        {#if l.existing || l.repeat}<option value="">Choose</option><option value="add">Add anyway</option>{#if l.existing?.differences.length}<option value="update">Update</option>{/if}{:else}<option value="">Add</option>{/if}<option value="none">No policy</option>
                      </select>
                      {#if detail.lines.length > 1}<button type="button" class="step small" aria-label="Take line {i + 1} out, it is someone else" title="This line is someone else" disabled={busy} onclick={() => answer(() => scan.join(l.id, null))}><Scissors size={14} aria-hidden="true" /></button>{/if}
                    {/if}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
        <div class="flex flex-wrap items-center gap-x-3 gap-y-1">
          <p class="text-muted-foreground min-w-0 flex-1 text-xs">{#if detail.lines.some((l) => l.wants)}{detail.carrier || "No carrier yet"}. Amounts stay unknown.{columns.includes("allowance") ? " Allowance is kept as printed, with the date of this scan." : ""}{/if}</p>
          {#if others.length && !finished}<select class="select add" aria-label="Add a value that isn't on the page" value="" onchange={(e) => { const f = e.currentTarget.value; e.currentTarget.value = ""; if (f) void point(valueId(null, f), true); }}><option value="">Add a value</option>{#each others as [field, name] (field)}<option value={field}>{name}</option>{/each}</select>{/if}
        </div>

        {#if question && !finished}
          <div class="question" class:quiet={question.kind === "value" && !question.open}>
            <div class="flex items-baseline gap-2"><h3 class="font-extrabold">{title(question)}</h3>{#if question.kind !== "value" || question.open}<span class="text-muted-foreground text-xs">{asked.findIndex((q) => q.id === question.id) + 1} of {asked.length} to check</span>{/if}</div>
            {#if question.kind === "value"}
              {@const r = question.read}
              {@const line = question.line}
              <div class="edit">
                {#if !r.marks.includes("hidden") && r.spots.length}<div class="crops">{#each r.spots.slice(0, 3) as spot, i (i)}{@const from = status.pages.find((p) => p.id === spot.page)}{@const url = from && pictures.get(from)}{#if from && url}<Crop page={from} {spot} {url} label={label(r.field)} height={40} />{/if}{/each}</div>{/if}
                <div class="grid min-w-0 gap-1">
                  {#if r.field === "policy_status"}
                    <select id="{uid}-answer" class="select" aria-label={label(r.field)} bind:value={draft} onchange={() => save(draft)}><option value="">Choose what it means</option>{#each meanings as [m, name] (m)}<option value={m}>{name}</option>{/each}</select>
                  {:else if r.field === "allowance"}
                    <select id="{uid}-answer" class="select" aria-label={label(r.field)} bind:value={draft} onchange={() => save(draft)}><option value="">Unknown</option><option value="qualified">Qualified</option><option value="not_qualified">Not qualified</option></select>
                  {:else if r.field === "status"}
                    <select id="{uid}-answer" class="select" aria-label={label(r.field)} bind:value={draft} onchange={() => save(draft)}><option value="">Not set</option>{#each ["lead", "prospect", "client", "inactive"] as s (s)}<option value={s}>{statusName(s)}</option>{/each}</select>
                  {:else if r.field === "name"}
                    <div class="two"><Input id="{uid}-answer" aria-label="First name" placeholder="First name" bind:value={first} autocomplete="off" spellcheck={false} aria-invalid={!!error || question.open} aria-describedby="{uid}-why" /><Input aria-label="Last name" placeholder="Last name" bind:value={last} autocomplete="off" spellcheck={false} aria-invalid={!!error || question.open} aria-describedby="{uid}-why" /></div>
                  {:else}
                    <Input id="{uid}-answer" type={isDate(r.field) ? "date" : "text"} aria-label={label(r.field)} bind:value={draft} autocomplete="off" spellcheck={false} aria-invalid={!!error || question.open} aria-describedby="{uid}-why" />
                  {/if}
                  {#if error}<p class="problem text-destructive" role="alert">{error}</p>{/if}
                </div>
              </div>
              {#if question.open || r.edited || r.reordered}<p id="{uid}-why" class="text-sm">{#if r.read && !r.marks.includes("hidden")}Read as <b class="break-all">{r.read}</b>.{" "}{/if}{question.open ? [...new Set(r.marks.map((m) => markText(m, r.field)))].join(" ") : ""}</p>{/if}
              <div class="flex flex-wrap gap-1.5" id="{uid}-choices">
                {#if question.open && !r.marks.includes("hidden")}
                  {#if !firm(r) && r.value !== null}<Button size="sm" disabled={busy} onclick={() => settle(r.field, line)}>{text(r) === r.read ? "It's right" : `Use ${text(r)}`}</Button>{/if}
                  {#if r.marks.includes("text_gateway")}<Button size="sm" disabled={busy} onclick={() => save("")}>Leave it out</Button><Button size="sm" variant="secondary" disabled={busy} onclick={() => settle(r.field)}>Keep it as the email</Button>{/if}
                  {#if r.marks.includes("two_digit_year")}{#each centuries(r.read, todayText()) as date (date)}<Button size="sm" variant="secondary" disabled={busy} onclick={() => save(date)}>{day(date)}</Button>{/each}{/if}
                  {#if r.others.length && !isDate(r.field) && !["policy_status", "allowance"].includes(r.field)}{#each r.others.filter((o) => o.trim()) as o (o)}<Button size="sm" variant="secondary" disabled={busy} onclick={() => save(o)}>{o}</Button>{/each}
                  {:else if r.others.length}<span class="text-muted-foreground self-center text-sm">Also read as {r.others.join(", ")}</span>{/if}
                {/if}
                {#if changed(r)}<Button size="sm" disabled={busy} onclick={() => (r.field === "name" ? saveParts() : save(draft.trim()))}>Save</Button>{/if}
                {#if question.open && !firm(r) && r.value === null && !r.marks.includes("text_gateway")}<Button size="sm" variant="secondary" disabled={busy} onclick={() => save("")}>Leave it empty</Button>{/if}
                {#if question.open && line && firm(r)}<Button size="sm" variant="secondary" disabled={busy} onclick={() => policy(line, "none")}>No policy from this line</Button>{/if}
                {#if r.edited}<Button size="sm" variant="ghost" disabled={busy} onclick={() => save(null)}>Use what was read</Button>{/if}
                {#if !question.open && !changed(r)}<Button size="sm" variant="ghost" onclick={() => point(asked[0]?.id ?? "")}>Close</Button>{/if}
              </div>
            {:else if question.kind === "line"}
              <p class="text-sm">{[...question.line.doubts.map((d) => doubtText[d]), question.line.seen ? "This was scanned and added before." : ""].filter(Boolean).join(" ")}</p>
              <div class="flex flex-wrap gap-1.5" id="{uid}-choices"><Button id="{uid}-answer" size="sm" disabled={busy} onclick={() => settle("record", (question as { line: LineView }).line)}>{question.line.doubts.includes("unread") ? "I'll type it" : "This line is right"}</Button><Button size="sm" variant="secondary" disabled={busy} onclick={skip}>Skip {detail.lines.length > 1 ? "this person" : "it"}</Button></div>
            {:else if question.kind === "offer" || question.kind === "apart"}
              {@const near = question.near}
              <p class="text-sm">{question.kind === "offer" ? `${near.name || "Another line"} has the same name, and nothing else that is sure. ` : `${near.name || "Another line"} has the same member ID, with another name or birth date. `}<button type="button" class="underline" onclick={() => go(near.id)}>Show them</button></p>
              <div class="flex flex-wrap gap-1.5" id="{uid}-choices"><Button id="{uid}-answer" size="sm" variant={question.kind === "apart" ? "default" : "secondary"} disabled={busy} onclick={() => settle(`${question!.kind}:${near.id}`)}>Two people</Button><Button size="sm" variant="secondary" disabled={busy} onclick={() => join(near.id)}>One person, put together</Button></div>
            {:else if question.kind === "repeat" || question.kind === "existing"}
              {@const l = question.line}
              <p class="text-sm">{question.kind === "repeat" ? `An earlier line${l.repeat ? ` of ${l.repeat}` : ""} has the same policy.` : `${l.existing?.customer ?? "Someone"} has this policy with the same carrier, number, product and effective date.`}</p>
              {#if l.existing}
                <div class="flex flex-wrap gap-x-5 gap-y-1">{#each l.existing.differences as d (d.field)}<label class="diff"><input type="checkbox" class="tick" checked={(chosen[l.id] ?? []).includes(d.field)} onchange={(e) => pick(l.id, d.field, e.currentTarget.checked)} /><span class="text-sm"><b>{policyNames[d.field] ?? "Status"}</b> {#if d.now !== null}<s>{showDifference(d, d.now)}</s>{" "}{/if}{showDifference(d, d.new)}</span></label>{/each}</div>
              {/if}
              <div class="flex flex-wrap gap-1.5" id="{uid}-choices">
                {#if l.existing?.differences.length}<Button id="{uid}-answer" size="sm" disabled={busy || !(chosen[l.id] ?? []).length} onclick={() => policy(l, "update", chosen[l.id])}>Update {plural((chosen[l.id] ?? []).length, "value")}</Button>{/if}
                <Button size="sm" variant="secondary" disabled={busy} onclick={() => policy(l, "none")}>{l.existing && !l.existing.differences.length ? "Nothing differs, leave it" : "Leave it as it is"}</Button>
                <Button size="sm" variant="ghost" disabled={busy} onclick={() => policy(l, "add")}>Add a second one</Button>
              </div>
            {:else}
              <div class="grid gap-2">
                {#each detail.likely as l, i (l.id)}
                  <div class="twin">
                    <p class="text-sm"><b>{l.name}</b>, a customer you have, has {l.why.length ? matchText(l) : "one of these policies"}.</p>
                    {#if differences[l.id]?.length}<div class="flex flex-wrap gap-x-5 gap-y-1">{#each differences[l.id] as d (d.field)}<label class="diff"><input type="checkbox" class="tick" checked={(chosen[l.id] ?? []).includes(d.field)} onchange={(e) => pick(l.id, d.field, e.currentTarget.checked)} /><span class="text-sm"><b>{fieldNames[d.field]}</b> {#if d.now !== null}<s>{showDifference(d, d.now)}</s>{" "}{/if}{showDifference(d, d.new)}</span></label>{/each}</div>{/if}
                    <Button id={i === 0 ? `${uid}-answer` : undefined} size="sm" disabled={busy || !differences[l.id] || (!(chosen[l.id] ?? []).length && !detail.lines.some((x) => x.wants))} onclick={() => decide("update", l.id)}>{(chosen[l.id] ?? []).length ? `Update ${plural(chosen[l.id].length, "value")} of ${l.name}` : `Add the policies to ${l.name}`}</Button>
                  </div>
                {/each}
              </div>
              <div class="flex flex-wrap gap-1.5" id="{uid}-choices"><Button size="sm" variant="secondary" disabled={busy} onclick={() => decide("add")}>Someone new</Button></div>
            {/if}
          </div>
        {/if}

        {#if !finished}
          <div class="actions">
            <Button disabled={busy || detail.state === "approved" || noCarrier || unmatched} onclick={forward}>{detail.state === "approved" ? "Approved" : ready ? "Approve" : "Next to check"} <kbd>return</kbd></Button>
            {#if detail.action && detail.likely.length}<span class="text-muted-foreground text-sm">{detail.action === "add" ? "Adding as someone new." : `Updating ${detail.likely.find((l) => l.id === detail!.target)?.name ?? "a customer"}.`} <button type="button" class="underline" onclick={() => answer(() => scan.decide(detail!.id, { state: "open" }))}>Change</button></span>{/if}
            <Button variant="secondary" disabled={busy} onclick={skip}>{detail.state === "skipped" ? "Bring back" : "Skip"} <kbd>S</kbd></Button>
          </div>
        {/if}
        <p class="hints" aria-label="Keyboard shortcuts"><span><kbd>return</kbd> it's right, approve</span><span><kbd>1</kbd>–<kbd>9</kbd> choose</span><span><kbd>D</kbd> next to look at</span><span><kbd>E</kbd> edit</span><span><kbd>S</kbd> skip</span><span><kbd>N</kbd> <kbd>P</kbd> next, previous</span><span><kbd>esc</kbd> leave a field</span></p>
      </section>
    {/if}
  </div>
{/if}

{#snippet value(r: Read, key: string, line: LineView | null = null)}
  {@const bad = isOpen(r) && (!line || (line.wants && line.choice.action !== "update"))}
  <button type="button" class="value" class:bad class:now={question?.kind === "value" && question.id === key} disabled={finished} aria-label="{label(r.field)}: {text(r) || 'empty'}{bad ? ', to check' : ''}" onclick={() => point(key, true)}>
    <span class="truncate">{text(r) || (bad && r.read && !r.marks.includes("hidden") ? r.read : "")}{#if !text(r) && !(bad && r.read)}<span class="text-muted-foreground">{r.field === "allowance" ? "Unknown" : "Empty"}</span>{/if}</span>
    {#if !bad && (r.edited || (r.settled && r.marks.length))}<Check size={12} class="flex-none text-[var(--good)]" aria-hidden="true" />{/if}
  </button>
{/snippet}

<Ask bind:open={asking} title="Approve {plural(clear, 'person', 'people')}?" detail="None of these have a flagged value or match a customer you have.{look > 0 ? ` The ${look.toLocaleString()} that ${look === 1 ? 'needs' : 'need'} a look ${look === 1 ? 'stays' : 'stay'} in your list.` : ''} A misread digit can look right and go unflagged, so skim them first." action="Approve {clear.toLocaleString()}" onconfirm={approveClear} />

<style>
  .bar { display: flex; flex-wrap: wrap; align-items: center; gap: 12px; padding: 6px 16px 6px 12px; border-radius: 99px; background: var(--card); }
  .face { display: grid; min-width: 4px; }
  .meter { height: 7px; border-radius: 99px; background: var(--muted); overflow: hidden; }
  .meter i { display: block; height: 100%; border-radius: 99px; background: var(--section); transition: width 0.4s cubic-bezier(0.2, 1.2, 0.4, 1); }
  .queue { padding: 5px 13px; border-radius: 99px; font-size: 13px; font-weight: 700; background: var(--secondary); }
  .queue.open { color: var(--warn); box-shadow: inset 0 0 0 2px var(--warn); background: var(--card); }
  .review { display: grid; grid-template-columns: 216px minmax(0, 1fr); gap: 12px; align-items: start; }
  .people { position: sticky; top: 0; display: grid; gap: 7px; min-width: 0; }
  .tight { min-height: 25px; padding: 3px 8px; font-size: 12px; }
  .rows { display: grid; grid-template-columns: minmax(0, 1fr); gap: 2px; max-height: max(260px, calc(100dvh - 320px)); overflow: auto; padding: 3px; align-content: start; }
  .row { display: flex; gap: 8px; align-items: center; width: 100%; min-width: 0; padding: 4px 8px 4px 12px; border-radius: 99px; text-align: left; font-size: 14px; font-weight: 600; }
  @media (hover: hover) { .row:hover { background: var(--card); } }
  .row[aria-current] { background: var(--card); box-shadow: inset 0 0 0 2px var(--section); }
  .tag { flex: none; min-width: 22px; padding: 0 7px; border-radius: 99px; font-size: 12px; font-weight: 800; text-align: center; background: var(--muted); color: var(--muted-foreground); }
  .tag.warn { color: var(--warn); background: color-mix(in srgb, var(--warn) 16%, var(--card)); }
  .tag.good { color: var(--good); }
  .dot { flex: none; width: 9px; height: 9px; margin-right: 6px; border-radius: 50%; background: var(--info); }
  .person { container-type: inline-size; display: grid; grid-template-columns: minmax(0, 1fr); gap: 10px; min-width: 0; padding: 14px 18px; }
  .person:focus { outline: none; }
  .step { display: grid; place-items: center; width: 30px; height: 30px; flex: none; border-radius: var(--pebble-1); background: var(--secondary); transition: border-radius 0.4s ease-out, scale 0.5s var(--ease-blubber); }
  .step + .step { border-radius: var(--pebble-3); }
  @media (hover: hover) { .step:hover { border-radius: var(--pebble-2); } }
  .step.small { width: 26px; height: 26px; }
  .strips { display: grid; gap: 4px; }
  .values { display: grid; grid-template-columns: 1.35fr 0.8fr 0.95fr 1.7fr; gap: 6px 8px; }
  .values > div { min-width: 0; }
  .values .wide:not(:nth-child(4)) { grid-column: span 2; }
  .add { width: auto; height: 26px; font-size: 12.5px; }
  dt, th { font-size: 12px; font-weight: 600; color: var(--muted-foreground); text-align: left; }
  .value { display: flex; gap: 4px; align-items: center; width: 100%; min-width: 0; height: 30px; padding: 0 9px; border-radius: 10px; font-weight: 600; text-align: left; background: var(--background); }
  .value .truncate { flex: 1; min-width: 0; }
  .value.bad { background: color-mix(in srgb, var(--warn) 17%, var(--card)); box-shadow: inset 0 0 0 1.5px var(--warn); }
  .value.now { box-shadow: inset 0 0 0 2.5px var(--section); }
  .policies { overflow-x: auto; min-width: 0; }
  table { width: 100%; min-width: 660px; table-layout: fixed; border-collapse: separate; border-spacing: 3px; font-size: 12.5px; }
  table .value { padding: 0 6px; border-radius: 9px; }
  th { padding: 0 6px; white-space: nowrap; }
  th:last-child { width: 114px; }
  .product, .allowance { width: 13.2%; }
  .policy_number { width: 12.6%; }
  .effective_date, .end_date, .sale_date { width: 11.9%; }
  .policy_status { width: 10.3%; }
  td.end { white-space: nowrap; }
  td.end :global(.select) { width: 82px; font-size: 13px; padding: 0 4px; display: inline-block; vertical-align: middle; }
  td.end .step { display: inline-grid; vertical-align: middle; margin-left: 4px; }
  tr.off .value { color: var(--muted-foreground); text-decoration: line-through; }
  .question { display: grid; gap: 8px; padding: 11px 14px; border-radius: 18px; background: color-mix(in srgb, var(--warn) 12%, var(--card)); box-shadow: inset 4px 0 0 var(--warn); }
  .question.quiet { background: var(--background); box-shadow: none; }
  .edit { display: grid; grid-template-columns: minmax(0, auto) minmax(180px, 320px); gap: 12px; align-items: center; justify-content: start; }
  .edit > :only-child { grid-column: 1 / -1; min-width: 260px; }
  .crops { display: flex; flex-wrap: wrap; gap: 6px; min-width: 0; }
  .twin { display: grid; gap: 7px; justify-items: start; padding: 9px 12px; border-radius: 15px; background: var(--card); }
  .diff { display: flex; gap: 8px; align-items: center; }
  .diff s { color: var(--muted-foreground); }
  .actions { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .actions :global([data-slot="button"]:first-child) { flex: 1; }
  kbd { padding: 0 6px; border-radius: 7px; box-shadow: inset 0 0 0 1.5px color-mix(in srgb, currentColor 55%, transparent); font: inherit; font-size: 11.5px; font-weight: 700; }
  .hints { display: flex; flex-wrap: wrap; gap: 4px 15px; font-size: 12.5px; color: var(--muted-foreground); }
  @container (max-width: 600px) { .values { grid-template-columns: 1.3fr 1fr; } .values .wide:not(:nth-child(4)) { grid-column: auto; } .edit { grid-template-columns: minmax(0, 1fr); } }
  @container page (width < 1000px) { .review { grid-template-columns: minmax(0, 1fr); } .people { position: static; } .rows { max-height: 150px; } }
  @media (prefers-reduced-motion: reduce) { .meter i { transition: none; } }
</style>
