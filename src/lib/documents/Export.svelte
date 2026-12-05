<script lang="ts">
  import { toast } from "svelte-sonner";
  import Ask from "$lib/app/Ask.svelte";
  import { ios } from "$lib/app/device";
  import { plural } from "$lib/app/format";
  import { documents, why, type Exported, type ExportPlan } from "./api";

  // Give document ids for their current versions, or one version. One dialog covers every step.
  let { open = $bindable(), ids, version = null }: { open: boolean; ids: string[]; version?: string | null } = $props();

  let plan = $state<ExportPlan | null>(null);
  let clash = $state<"rename" | "replace">("rename");
  let report = $state<Exported | null>(null);
  let problem = $state("");

  $effect(() => {
    if (open) return;
    [plan, report, problem, clash] = [null, null, "", "rename"];
  });

  const left = $derived(report?.failed.some(([, error]) => error.code === "partial_left"));
  const title = $derived(
    report ? "Some files weren't exported"
      : plan ? `${plan.clashes.length === 1 ? "A file with this name is" : "Files with these names are"} already in ${plan.folder}`
        : ids.length > 1 ? `These ${ids.length.toLocaleString()} copies won't be encrypted` : "This copy won't be encrypted",
  );
  const detail = $derived(report || plan ? "" : `Anyone who ${ios ? "gets a copy" : "can open the folder"} can read it. The document in Nura stays encrypted.`);

  async function run(chosen: ExportPlan): Promise<boolean> {
    const result = await documents.runExport(chosen.token, chosen.clashes.length ? clash : "refuse");
    // iPhone and iPad export through the share sheet, so there is no folder to name.
    if (result.done) toast.success(`${plural(result.done, "copy", "copies")} exported${ios ? "" : ` to ${chosen.folder}`}`);
    report = result;
    return result.failed.length === 0;
  }

  async function next(): Promise<boolean> {
    if (report) return true;
    problem = "";
    try {
      if (plan) return await run(plan);
      const chosen = await documents.chooseExport(ids, version);
      if (!chosen || !open) return false;
      if (chosen.clashes.length) {
        plan = chosen;
        return false;
      }
      return await run(chosen);
    } catch (error) {
      plan = null;
      problem = why(error);
      return false;
    }
  }
</script>

<Ask bind:open {title} {detail} action={report ? "Done" : plan ? "Export" : ios ? "Share" : "Choose a folder"} onconfirm={next}>
  {#if report}
    <p>{report.done ? `${plural(report.done, "copy", "copies")} finished.` : "No copy was made."}{left ? "" : " No partial file was left behind."}</p>
    <ul class="grid max-h-52 gap-1 overflow-auto">{#each report.failed as [name, error] (name)}<li><b class="break-words">{name}</b><br /><span class="text-muted-foreground text-sm">{why(error)}</span></li>{/each}</ul>
  {:else if plan}
    <ul class="max-h-40 overflow-auto">{#each plan.clashes as name (name)}<li class="break-words font-semibold">{name}</li>{/each}</ul>
    <fieldset class="grid gap-2">
      <legend class="mb-1 font-bold">What should happen?</legend>
      <label class="flex items-center gap-2"><input type="radio" bind:group={clash} value="rename" /> Keep both and give the new copy another name</label>
      <label class="flex items-center gap-2"><input type="radio" bind:group={clash} value="replace" /> Replace what is there</label>
    </fieldset>
  {:else if problem}<p class="text-destructive" role="alert">{problem}</p>{/if}
</Ask>
