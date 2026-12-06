<script lang="ts">
  // Settings › Nura assistant (spec §10.6). Off until the user agrees in the consent dialog. Later tickets fill in the
  // parts shown here as not available yet: draft details (16), market news (17), web research (19), other AI apps (21).
  import { toast } from "svelte-sonner";
  import Ask from "$lib/app/Ask.svelte";
  import { asError, call, explain } from "$lib/app/call";
  import { here } from "$lib/app/device";
  import Hero from "$lib/app/Hero.svelte";
  import Pick from "$lib/app/Pick.svelte";
  import Consent from "$lib/ai/Consent.svelte";
  import { ABOUT, CHECKLIST, OFF } from "$lib/ai/copy";
  import KeyConnect from "$lib/ai/KeyConnect.svelte";
  import { panel } from "$lib/ai/chat.svelte";
  import SentList from "$lib/ai/SentList.svelte";
  import { capText, costText, dayText, type BudgetStatus } from "$lib/ai/sent";
  import { complete, priceText, QUESTIONS, RELEASE_TEXT, type AiPrefs, type Answer, type ModelChoice, type ReleaseRecord } from "$lib/ai/settings";
  import { Button } from "$lib/components/ui/button";
  import { Checkbox } from "$lib/components/ui/checkbox";
  import { Input } from "$lib/components/ui/input";
  import { Label } from "$lib/components/ui/label";
  import { Switch } from "$lib/components/ui/switch";
  import { Textarea } from "$lib/components/ui/textarea";
  import { sync, type Device } from "$lib/settings/api";
  import SettingsNav from "$lib/settings/SettingsNav.svelte";

  const uid = $props.id();
  let prefs = $state.raw<AiPrefs>();
  let budget = $state.raw<BudgetStatus>();
  let models = $state.raw<ModelChoice[] | null>(null);
  let devices = $state.raw<Device[]>([]);
  let problem = $state("");
  let note = $state("");
  let consenting = $state(false);
  let deleting = $state(false);
  let cap = $state("");

  async function load() {
    try {
      prefs = await call<AiPrefs>("ai_prefs_get");
      budget = await call<BudgetStatus>("ai_budget_get");
      cap = String(budget.cap);
    } catch (error) {
      problem = explain(asError(error));
    }
    devices = await sync.devices().catch(() => []);
    await loadModels();
  }
  void load();

  /** The model list comes from OpenRouter, so it is asked for only while Nura is on (R8). */
  async function loadModels() {
    if (!prefs?.enabled) return void (models = null);
    const listed = await call<{ models: ModelChoice[]; stale: boolean } | null>("ai_models").catch(() => null);
    models = listed?.models ?? null;
  }

  /** Runs a change that returns the new values. */
  async function change(command: string, args: Record<string, unknown>, done = "") {
    problem = "";
    try {
      prefs = await call<AiPrefs>(command, args);
      if (done) note = done;
      return true;
    } catch (error) {
      problem = explain(asError(error));
      return false;
    }
  }

  async function turn(on: boolean) {
    if (on) return void (consenting = true);
    try {
      await call<boolean>("ai_enabled_set", { on: false });
      panel.enabled = false;
      note = OFF;
      prefs = await call<AiPrefs>("ai_prefs_get");
      models = null;
    } catch (error) {
      problem = explain(asError(error));
    }
  }

  function tick(check: string, on: boolean) {
    if (!prefs) return;
    const ticked = on ? [...prefs.checklist, check] : prefs.checklist.filter((c) => c !== check);
    void change("ai_checklist_set", { ticked });
  }

  async function saveCap(event: SubmitEvent) {
    event.preventDefault();
    try {
      budget = await call<BudgetStatus>("ai_budget_set", { dollars: Number(cap) });
      note = `The monthly budget on ${here} is ${costText(budget.cap)}.`;
    } catch (error) {
      problem = explain(asError(error));
    }
  }

  async function insights(on: boolean) {
    try {
      await call("insights_set", { on });
      prefs = await call<AiPrefs>("ai_prefs_get");
    } catch (error) {
      problem = explain(asError(error));
    }
  }

  async function deleteAll() {
    try {
      const n = await call<number>("ai_conversations_delete_all");
      panel.fresh();
      toast.success(n === 1 ? "1 conversation deleted" : `${n} conversations deleted`);
      return true;
    } catch (error) {
      problem = explain(asError(error));
      return false;
    }
  }

  // The release record: how counsel's questions were answered.
  const today = new Date().toISOString().slice(0, 10);
  const blank = (): Answer => ({ by: "counsel", text: "", on: today });
  let recording = $state(false);
  let record = $state<ReleaseRecord>({ q1: blank(), q2: blank(), q10: blank() });
  function startRecord() {
    record = prefs?.record ? structuredClone($state.snapshot(prefs.record)) : { q1: blank(), q2: blank(), q10: blank() };
    recording = true;
  }
  async function saveRecord(event: SubmitEvent) {
    event.preventDefault();
    if (!complete(record)) return void (problem = "Answer Q1, Q2 and Q10, each with a date, before switching.");
    if (await change("ai_release_set", { to: "full", record: $state.snapshot(record) }, "Nura now uses the full release config on every device.")) recording = false;
  }

  const narrators = $derived.by(() => {
    if (!prefs) return [];
    const listed: [string, string][] = devices.map((d) => [d.id, d.this ? `${d.name} (${here})` : d.name]);
    if (!listed.some(([id]) => id === prefs!.this_device)) listed.unshift([prefs.this_device, here[0].toUpperCase() + here.slice(1)]);
    return listed;
  });
  const modelChoices = $derived.by(() => {
    if (!prefs) return [];
    const listed: [string, string][] = (models ?? []).map((m) => [m.id, `${m.name}, ${priceText(m)}`]);
    if (!listed.some(([id]) => id === prefs!.model)) listed.unshift([prefs.model, prefs.model]);
    return listed;
  });
</script>

<Hero title="Nura assistant" mood="think" />
<SettingsNav />

{#if prefs}
  {@const p = prefs}
  <section class="card grid gap-3" aria-labelledby="{uid}-on">
    <div class="flex items-start gap-3">
      <div class="flex-1">
        <h2 id="{uid}-on">Ask Nura</h2>
        <p>Ask questions about your book and the Medicare market. Nura uses OpenRouter for the language model. It's off until you turn it on, on each device.</p>
      </div>
      <Switch aria-label="Use Nura with OpenRouter on {here}" checked={p.enabled} onCheckedChange={turn} />
    </div>
    {#if note}<p class="note" role="status">{note}</p>{/if}
    {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}
  </section>

  <section class="card grid gap-3" aria-labelledby="{uid}-account">
    <h2 id="{uid}-account">Your OpenRouter account</h2>
    <p class="text-muted-foreground text-sm">Nura can't read these settings. Check each one on openrouter.ai, then tick it here. Nura also limits every request to zero-retention providers itself.</p>
    <ul class="grid gap-2">
      {#each CHECKLIST as [id, text, url] (id)}
        <li class="flex items-start gap-3">
          <Checkbox id="{uid}-{id}" checked={p.checklist.includes(id)} onCheckedChange={(on) => tick(id, on === true)} />
          <div><Label for="{uid}-{id}">{text}</Label><p class="text-muted-foreground text-xs break-all select-all">{url}</p></div>
        </li>
      {/each}
    </ul>
  </section>

  <!-- The key's limits come from OpenRouter, so its status is read again when Nura turns on. -->
  {#key p.enabled}<KeyConnect />{/key}

  <section class="card grid gap-4" aria-labelledby="{uid}-model">
    <h2 id="{uid}-model">Model and budget</h2>
    <div class="grid gap-1.5">
      <Label for="{uid}-pick">Model</Label>
      <Pick id="{uid}-pick" value={p.model} controlled options={modelChoices} onchange={(id) => change("ai_model_set", { id })} />
      <p class="text-muted-foreground text-sm">{!p.enabled ? "Turn Nura on to see the models OpenRouter offers." : models === null ? "Nura couldn't get the model list from OpenRouter. The model you picked stays." : "Only models with a zero-retention provider that isn't Safety Retention are listed."}</p>
    </div>
    {#if budget}
      <form class="flex flex-wrap items-end gap-2" onsubmit={saveCap}>
        <div class="grid gap-1.5"><Label for="{uid}-cap">Monthly budget on {here}, in dollars</Label><Input id="{uid}-cap" type="number" min="1" max="100" step="1" bind:value={cap} class="w-32" /></div>
        <Button type="submit" variant="secondary">Save budget</Button>
      </form>
      <p class="text-sm">Spent this month: {costText(budget.spent)}{budget.held ? `, plus ${costText(budget.held)} held for requests whose cost isn't known yet` : ""}. It resets on {dayText(budget.resets_on)}.</p>
      {#if budget.reached}<p class="note">{capText(budget.cap, budget.resets_on)}</p>{/if}
    {/if}
  </section>

  <section class="card grid gap-3" aria-labelledby="{uid}-send">
    <h2 id="{uid}-send">What Nura may send</h2>
    <div class="flex items-start gap-3">
      <div class="flex-1"><Label for="{uid}-commission">Include my commission figures</Label><p class="text-muted-foreground text-sm">Totals only, never per client. This setting is the same on all your devices.</p></div>
      <Switch id="{uid}-commission" checked={p.commission} onCheckedChange={(on) => change("ai_commission_set", { on })} />
    </div>
    <div class="flex items-start gap-3 opacity-60">
      <div class="flex-1"><Label for="{uid}-news">Market news</Label><p class="text-muted-foreground text-sm">Not available yet.</p></div>
      <Switch id="{uid}-news" checked={false} disabled />
    </div>
    <div class="flex items-start gap-3 opacity-60">
      <div class="flex-1"><Label for="{uid}-web">Web research</Label><p class="text-muted-foreground text-sm">Not available yet.</p></div>
      <Switch id="{uid}-web" checked={false} disabled />
    </div>
  </section>

  <section class="card grid gap-3" aria-labelledby="{uid}-insights">
    <h2 id="{uid}-insights">Insights</h2>
    <div class="flex items-start gap-3">
      <div class="flex-1"><Label for="{uid}-ins">Weekly insights</Label><p class="text-muted-foreground text-sm">Built on each device from your book. This setting is the same on all your devices.</p></div>
      <Switch id="{uid}-ins" checked={p.insights} onCheckedChange={insights} />
    </div>
    <div class="grid gap-1.5">
      <Label for="{uid}-narrator">Device that writes the weekly summary</Label>
      <Pick id="{uid}-narrator" value={p.narrator ?? ""} placeholder="None yet" controlled options={narrators} onchange={(device) => change("ai_narrator_set", { device })} />
    </div>
  </section>

  <section class="card grid gap-2 opacity-60" aria-labelledby="{uid}-draft">
    <h2 id="{uid}-draft">Draft details</h2>
    <p class="text-muted-foreground text-sm">Your name, phone, email and website for drafts, and your TPMO counts per county. Not available yet.</p>
  </section>

  <section class="card grid gap-3" aria-labelledby="{uid}-keep">
    <h2 id="{uid}-keep">Conversations</h2>
    <div class="grid gap-1.5">
      <Label for="{uid}-retention">Keep conversations for</Label>
      <Pick id="{uid}-retention" value={p.retention} controlled options={[["30", "30 days"], ["90", "90 days"], ["365", "A year"], ["never", "Until I delete them"]]} onchange={(keep) => change("ai_retention_set", { keep })} />
      <p class="text-muted-foreground text-sm">Conversations sync, so this applies on all your devices. Saved insights stay until you delete them.</p>
    </div>
    <div><Button variant="ghost" onclick={() => (deleting = true)}>Delete all conversations</Button></div>
  </section>

  <SentList />

  <section class="card grid gap-3 opacity-60" aria-labelledby="{uid}-mcp">
    <div class="flex items-start gap-3">
      <div class="flex-1"><h2 id="{uid}-mcp">Let other AI apps use Nura's tools</h2><p class="text-muted-foreground text-sm">Not available yet.</p></div>
      <Switch aria-label="Let other AI apps use Nura's tools" checked={false} disabled />
    </div>
  </section>

  <section class="card grid gap-3" aria-labelledby="{uid}-about">
    <h2 id="{uid}-about">About</h2>
    {#each ABOUT as line (line)}<p>{line}</p>{/each}
    <p class="text-sm"><b>Release config.</b> {RELEASE_TEXT[p.release]} It is the same on all your devices.</p>
    {#if p.release === "full"}
      <div><Button variant="secondary" onclick={() => change("ai_release_set", { to: "restricted", record: null }, "Nura now uses the restricted release config on every device.")}>Switch to restricted</Button></div>
    {:else if !recording}
      <p class="text-muted-foreground text-sm">Nura switches to full only after you record how counsel answered Q1, Q2 and Q10, or your written acceptance of the risk.</p>
      <div><Button variant="secondary" onclick={startRecord}>Record answers</Button></div>
    {:else}
      <form class="grid gap-4" onsubmit={saveRecord}>
        {#each QUESTIONS as [key, name, question] (key)}
          <fieldset class="grid gap-2">
            <legend class="font-semibold">{name}. {question}</legend>
            <Pick aria-label="Who answered {name}" bind:value={record[key].by} options={[["counsel", "Counsel's answer"], ["owner_accepts", "My written acceptance of the risk"]]} />
            <Textarea aria-label="{name} answer" bind:value={record[key].text} rows={2} />
            <Input aria-label="{name} date" type="date" bind:value={record[key].on} class="w-44" />
          </fieldset>
        {/each}
        <div class="flex flex-wrap gap-2">
          <Button type="button" variant="secondary" onclick={() => (recording = false)}>Cancel</Button>
          <Button type="submit" disabled={!complete(record)}>Switch to full</Button>
        </div>
      </form>
    {/if}
  </section>
{:else if problem}
  <p class="note bad" role="alert">{problem}</p>
{/if}

<Consent bind:open={consenting} onturned={async (on) => { panel.enabled = on; note = ""; prefs = await call<AiPrefs>("ai_prefs_get"); await loadModels(); }} />
<Ask bind:open={deleting} title="Delete all conversations?" detail="They go to Trash on all your devices. Saved insights and digests stay." action="Delete all" danger onconfirm={deleteAll} />
