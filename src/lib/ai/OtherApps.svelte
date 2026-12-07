<script lang="ts">
  // Settings › Other AI apps (spec §9.2). Off until the user agrees. Each app still asks once, by its code signature,
  // in Nura's own dialog. The snippet starts `nura-mcp`, which relays to this app.
  import { toast } from "svelte-sonner";
  import Ask from "$lib/app/Ask.svelte";
  import { asError, call, explain } from "$lib/app/call";
  import { here } from "$lib/app/device";
  import Chip from "$lib/app/Chip.svelte";
  import { Button } from "$lib/components/ui/button";
  import { Switch } from "$lib/components/ui/switch";
  import { aboutApps, clientText, KEEPS, NO_APPS, notHere, OPEN_NEEDED, snippet, type McpClient, type McpStatus } from "./mcp";

  const uid = $props.id();
  let status = $state.raw<McpStatus>();
  let asking = $state(false);
  let removing = $state<McpClient | null>(null);
  let problem = $state("");

  void call<McpStatus>("ai_mcp_status").then((s) => (status = s)).catch((error) => (problem = explain(asError(error))));

  async function change(command: string, args: Record<string, unknown>) {
    problem = "";
    try {
      status = await call<McpStatus>(command, args);
      return true;
    } catch (error) {
      problem = explain(asError(error));
      return false;
    }
  }

  function turn(on: boolean) {
    if (on) asking = true;
    else void change("ai_mcp_turn", { on: false });
  }

  const config = $derived(status?.helper ? snippet(status.helper) : "");

  async function copy() {
    try {
      await navigator.clipboard.writeText(config);
      toast.success("Copied");
    } catch {
      toast.error("Couldn't copy. Select the text and copy it instead.");
    }
  }
</script>

<section class="card grid gap-3" aria-labelledby="{uid}-h">
  <div class="flex items-start gap-3">
    <div class="flex-1">
      <h2 id="{uid}-h">Let other AI apps use Nura's tools</h2>
      <p class="text-muted-foreground text-sm">{status && !status.available ? notHere(here) : `${aboutApps(here)} ${OPEN_NEEDED}`}</p>
    </div>
    <Switch aria-label="Let other AI apps use Nura's tools" checked={status?.on ?? false} disabled={!status?.available} onCheckedChange={turn} />
  </div>
  {#if problem}<p class="note bad" role="alert">{problem}</p>{/if}

  {#if status?.on && config}
    <div class="grid gap-2">
      <p class="text-sm">Add this to <b>claude_desktop_config.json</b>, then restart Claude Desktop.</p>
      <pre class="snippet select-all">{config}</pre>
      <div><Button size="sm" variant="secondary" onclick={copy}>Copy</Button></div>
    </div>
  {/if}

  {#if status?.available}
    <h3>Apps</h3>
    {#if status.clients.length === 0}
      <p class="text-muted-foreground text-sm">{NO_APPS}</p>
    {:else}
      <ul class="grid gap-2">
        {#each status.clients as c (c.signer)}
          <li class="row">
            <div class="min-w-0 flex-1">
              <p class="font-semibold">{c.name} <Chip tone={c.allowed ? "good" : "bad"}>{c.allowed ? "Allowed" : "Denied"}</Chip></p>
              <p class="text-muted-foreground text-sm">{clientText(c)}</p>
            </div>
            <Button size="sm" variant="secondary" onclick={() => (removing = c)}>Remove</Button>
          </li>
        {/each}
      </ul>
    {/if}
  {/if}
</section>

<Ask bind:open={asking} title="Let other AI apps use Nura's tools?" action="Turn on" onconfirm={() => change("ai_mcp_turn", { on: true })}>
  <div class="grid gap-2 text-sm">
    <p>{aboutApps(here)}</p>
    <p>{KEEPS}</p>
    <p>They never see names, contact details or notes, and can't make changes. You can turn this off at any time.</p>
  </div>
</Ask>
<Ask
  bind:open={() => removing !== null, (open) => { if (!open) removing = null; }}
  title="Remove {removing?.name ?? 'this app'}?"
  detail="It asks again the next time it calls Nura."
  action="Remove"
  onconfirm={() => (removing ? change("ai_mcp_forget", { signer: removing.signer }) : true)}
/>

<style>
  .row { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; padding: 10px 12px; border-radius: 18px; background: var(--background); }
  .snippet { overflow: auto; padding: 12px; border-radius: 16px; background: var(--muted); font-size: 12px; white-space: pre-wrap; word-break: break-all; }
</style>
