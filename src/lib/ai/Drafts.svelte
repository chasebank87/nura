<script lang="ts">
  // The review sheet for Nura's drafts (spec §7.4, §11.2). Rust fills each one in on this device and lints it. A block
  // stops the draft until the agent fixes it here; a flag is a note they can dismiss. Nura never sends a draft: the
  // agent copies it. Nothing on this sheet goes to the model.
  import { toast } from "svelte-sonner";
  import { asError, call, explain } from "$lib/app/call";
  import { Button } from "$lib/components/ui/button";
  import { Input } from "$lib/components/ui/input";
  import { Textarea } from "$lib/components/ui/textarea";
  import { canCopy, draftText, findingLine, flagKey, NEVER_SENT, openFlags, type Draft, type DraftRequest, type Drafts } from "./draft";

  let { request }: { request: DraftRequest } = $props();
  const uid = $props.id();

  let found = $state.raw<Drafts | null>(null);
  let problem = $state("");
  let dismissed = $state.raw<Set<string>>(new Set());
  // Drafts edited since their last lint. Copy stays off for them until Rust checks the new text.
  let checking = $state.raw<Set<string>>(new Set());
  // Plain bookkeeping for the re-lint delay, never shown.
  const timers = new Map<string, ReturnType<typeof setTimeout>>();

  $effect(() => void load(request));

  async function load(asked: DraftRequest) {
    found = null;
    checking = new Set();
    problem = "";
    try {
      found = await call<Drafts>("ai_draft_render", { request: asked });
    } catch (error) {
      problem = explain(asError(error));
    }
  }

  function replace(next: Draft) {
    if (!found) return;
    found = { ...found, drafts: found.drafts.map((d) => (d.customer === next.customer ? next : d)) };
  }

  /** The agent edited a draft: keep the text and lint it again shortly after they stop typing. */
  function edit(d: Draft, body: string, opt_out: string | null) {
    const typed = { ...d, body, opt_out };
    replace(typed);
    checking = new Set([...checking, d.customer]);
    clearTimeout(timers.get(d.customer));
    timers.set(
      d.customer,
      setTimeout(async () => {
        try {
          const checked = await call<Draft>("ai_draft_check", { customer: d.customer, channel: request.channel, purpose: request.purpose, body, optOut: opt_out, comparison: request.comparison ?? null });
          const now = found?.drafts.find((x) => x.customer === d.customer);
          if (now && now.body === body && now.opt_out === opt_out) {
            replace(checked);
            checking = new Set([...checking].filter((c) => c !== d.customer));
          }
        } catch (error) {
          // The draft stays in `checking`, so it can't be copied until an edit lints cleanly.
          problem = explain(asError(error));
        }
      }, 300),
    );
  }

  async function copy(d: Draft) {
    try {
      await navigator.clipboard.writeText(draftText(d));
      toast.success(`Copied the draft for ${d.name}`);
    } catch {
      problem = "Nura couldn't copy the draft. Select the text and copy it yourself.";
    }
  }

  const dismiss = (d: Draft, key: string) => (dismissed = new Set([...dismissed, key]));
</script>

<section class="grid gap-3" aria-labelledby="{uid}-title" aria-busy={!found && !problem}>
  <h3 id="{uid}-title" class="sr-only">Drafts</h3>
  {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
  {#if found}
    {#if found.setup.length}
      <div class="setup" role="alert">
        {#each found.setup as line (line)}<p>{line}</p>{/each}
        <div><Button size="sm" variant="secondary" href="/settings/nura#draft-details">Open Draft details</Button></div>
      </div>
    {:else if !found.drafts.length}
      <p class="text-muted-foreground text-sm">No drafts to show.</p>
    {/if}
    {#each found.drafts as d (d.customer)}
      {@const flags = openFlags(d, dismissed)}
      <article class="draft" aria-labelledby="{uid}-{d.customer}">
        <header class="flex items-center gap-2">
          <h4 id="{uid}-{d.customer}" class="flex-1 font-bold">{d.name}</h4>
          <Button size="sm" variant="secondary" disabled={!canCopy(d, checking)} onclick={() => copy(d)}>Copy</Button>
        </header>
        {#if d.marketing}<p class="label">{d.marketing}</p>{/if}
        {#if d.reminders.length}
          <ul class="reminders">{#each d.reminders as r (r)}<li>{r}</li>{/each}</ul>
        {/if}
        <Textarea aria-label={d.reminders.length ? `Checklist for ${d.name}, one item per line` : `Draft for ${d.name}`} rows={6} value={d.body} oninput={(e) => edit(d, e.currentTarget.value, d.opt_out)} />
        {#if d.opt_out !== null}
          <Input aria-label="Opt-out line for {d.name}" value={d.opt_out} oninput={(e) => edit(d, d.body, e.currentTarget.value)} />
        {/if}
        {#if d.disclaimer}<p class="fixed text-sm">{d.disclaimer}</p>{/if}
        {#if d.blocks.length}
          <ul class="blocks" aria-label="What stops this draft">
            {#each d.blocks as b (b.rule + (b.quote ?? ""))}<li><b>Blocked.</b> {findingLine(b)}</li>{/each}
          </ul>
        {/if}
        {#if flags.length}
          <ul class="flags" aria-label="Notes on this draft">
            {#each flags as f (flagKey(d, f))}
              <li class="flex items-start gap-2"><span class="flex-1">{findingLine(f)}</span><Button size="sm" variant="ghost" onclick={() => dismiss(d, flagKey(d, f))}>Dismiss</Button></li>
            {/each}
          </ul>
        {/if}
      </article>
    {/each}
    {#if found.drafts.length}<p class="text-muted-foreground text-xs">{NEVER_SENT}</p>{/if}
  {:else if !problem}
    <p class="text-muted-foreground text-sm" role="status">Filling in the drafts</p>
  {/if}
</section>

<style>
  .draft { display: grid; gap: 8px; padding: 12px 14px; border-radius: var(--pebble-3); background: var(--section-soft); }
  .setup { display: grid; gap: 4px; padding: 12px 14px; border-radius: var(--pebble-2); outline: 2px solid var(--section); font-weight: 700; }
  .label { font-size: 0.875rem; font-weight: 700; }
  .fixed { padding: 8px 12px; border-radius: var(--pebble-1); background: var(--background); }
  .reminders { display: grid; gap: 2px; padding-left: 1.1rem; list-style: disc; font-weight: 700; }
  .blocks { display: grid; gap: 4px; color: var(--destructive); font-size: 0.875rem; }
  .flags { display: grid; gap: 4px; font-size: 0.875rem; }
</style>
