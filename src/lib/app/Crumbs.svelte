<script lang="ts" module>
  /** One step on the way to a page. The last step is the page itself and has no link. */
  export type Crumb = { label: string; href?: string };
</script>

<script lang="ts">
  import * as Breadcrumb from "$lib/components/ui/breadcrumb";

  // Where a page sits: Customers › Jane Doe › Policy. Steps that aren't known yet are left out.
  let { trail }: { trail: (Crumb | null | undefined | false)[] } = $props();
  const steps = $derived(trail.filter((c): c is Crumb => !!c && !!c.label));
</script>

{#if steps.length > 1}
  <div class="crumbs"><Breadcrumb.Root aria-label="Breadcrumb">
    <Breadcrumb.List class="gap-1 text-[13px] font-semibold">
      {#each steps as step, i (i)}
        {#if i > 0}<Breadcrumb.Separator />{/if}
        <Breadcrumb.Item class="min-w-0">
          {#if i < steps.length - 1 && step.href}<Breadcrumb.Link href={step.href} class="step" title={step.label}>{step.label}</Breadcrumb.Link>
          {:else if i < steps.length - 1}<span class="step" title={step.label}>{step.label}</span>
          {:else}<Breadcrumb.Page class="step here" title={step.label}>{step.label}</Breadcrumb.Page>{/if}
        </Breadcrumb.Item>
      {/each}
    </Breadcrumb.List>
  </Breadcrumb.Root></div>
{/if}

<style>
  .crumbs { margin-bottom: 4px; }
  /* A long name keeps the trail on one line. The full name is on the page below it. */
  .crumbs :global(.step) { display: block; max-width: 22ch; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; padding: 2px 8px; margin: -2px -8px; border-radius: var(--pebble-2); }
  .crumbs :global(a.step) { color: var(--muted-foreground); text-decoration: none; }
  @media (hover: hover) { .crumbs :global(a.step:hover) { color: var(--foreground); background: color-mix(in srgb, var(--section) 12%, transparent); } }
  .crumbs :global(a.step:focus-visible) { outline: 2px solid var(--section); outline-offset: 1px; }
  .crumbs :global(.here) { color: var(--foreground); }
  /* Phones: the earlier steps shrink first so the page's own name stays readable. */
  @media (max-width: 700px) {
    .crumbs :global(.step) { max-width: 14ch; }
  }
    /* 13px text on a 1.5 line plus 12px above and below makes a 44px target. */
  @media (pointer: coarse) { .crumbs :global(a.step) { padding-block: 12px; margin-block: -12px; } }
</style>
