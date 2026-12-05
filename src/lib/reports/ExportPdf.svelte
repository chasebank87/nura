<script lang="ts">
  import { toast } from "svelte-sonner";
  import Ask from "$lib/app/Ask.svelte";
  import { asError } from "$lib/app/call";
  import { saveAction, saved } from "$lib/app/device";
  import { Button } from "$lib/components/ui/button";
  import { exportProblem } from "./api";
  let { save, what }: { save: () => Promise<boolean>; what: string } = $props();
  let open = $state(false);
  let problem = $state("");

  async function run() {
    problem = "";
    try {
      const done = await save();
      if (done) toast.success(`PDF ${saved.toLowerCase()}. The file is not encrypted.`);
      return done;
    } catch (error) {
      problem = exportProblem(asError(error));
      return false;
    }
  }
</script>

<Button onclick={() => { problem = ""; open = true; }}>Export PDF</Button>
<Ask bind:open title="Export this report?" detail="{what} It will not be encrypted, so anyone who opens it can read it." action={saveAction} onconfirm={run}>
  {#if problem}<p class="problem text-destructive" role="alert">{problem}</p>{/if}
</Ask>
