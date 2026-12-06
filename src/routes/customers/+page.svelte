<script lang="ts">
  import { goto } from "$app/navigation";
  import { toast } from "svelte-sonner";
  import Ask from "$lib/app/Ask.svelte";
  import { asError, explain } from "$lib/app/call";
  import Chip from "$lib/app/Chip.svelte";
  import DataList, { type Column, type Filter } from "$lib/app/DataList.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { saveAction, saved } from "$lib/app/device";
  import { age, day, plural, todayText } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { keep, recall } from "$lib/app/kept";
  import MoreFilters from "$lib/app/MoreFilters.svelte";
  import { refine, tidy, type Chosen, type Field } from "$lib/app/refine";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import { Button } from "$lib/components/ui/button";
  import { consent, contact, counties, countyName, countyText, customers, list as parse, stateText, statuses, statusName, statusTone, whyName, type Listed, type Review } from "$lib/customers/api";
  import { exportProblem } from "$lib/reports/api";
  import CustomerCard from "$lib/customers/CustomerCard.svelte";

  const list = new Loaded(customers.list);
  const types = new Loaded(customers.planTypes);
  const places = new Loaded(counties);
  const county = (c: Listed) => countyName(places.data, c.county_fips);
  const columns: Column<Listed>[] = [
    // In order of last name, as a book of customers is kept.
    { key: "name", label: "Name", value: (c) => c.name, sortBy: (c) => `${c.last_name ?? c.first_name ?? ""}\u0000${c.first_name ?? ""}` },
    { key: "status", label: "Status", value: (c) => statusName(c.status) },
    { key: "consent", label: "Consent", value: (c) => consent(c).text },
    { key: "county", label: "County", value: county },
    { key: "follow", label: "Follow-up", value: (c) => c.next_follow_up },
    { key: "in_force", label: "In force", value: (c) => c.in_force, numeric: true },
  ];
  const filters = $derived<Filter<Listed>[]>([
    ...statuses.map(([key, label]) => ({ label, match: (c: Listed) => c.status === key })),
    { label: "Follow-up due", match: (c) => c.next_follow_up !== null && c.next_follow_up <= todayText() },
    { label: "Needs review", match: (c) => parse(c.review).length > 0 },
    { label: "County unknown", match: (c) => !c.county_fips },
    ...(types.data ?? []).filter((t) => t.active || list.data?.some((c) => parse(c.interests).includes(t.id)))
      .map((t) => ({ key: t.id, label: `Interested in ${t.name}`, match: (c: Listed) => parse(c.interests).includes(t.id) })),
  ]);

  const today = todayText();
  const ptc: Record<string, string> = { granted: "Granted", denied: "Denied", unknown: "Unknown", unverified: "Unverified" };
  const more = $derived<Field<Listed>[]>([
    { key: "state", label: "State", kind: "select", value: (c) => c.county_fips?.slice(0, 2), name: (v) => stateText(places.data, v), none: "No county" },
    { key: "county", label: "County", kind: "select", value: (c) => c.county_fips, name: (v) => countyText(places.data, v), none: "No county" },
    { key: "zip", label: "ZIP", kind: "text-prefix", value: (c) => c.zip },
    { key: "age", label: "Age", kind: "number-range", value: (c) => age(c.birth_date, today) },
    { key: "interest", label: "Interested in", kind: "select", value: (c) => parse(c.interests), name: (v) => types.data?.find((t) => t.id === v)?.name ?? "Unknown type", none: "None listed" },
    { key: "in_force", label: "Policy in force", kind: "yes-no", value: (c) => c.in_force > 0 },
    { key: "ptc", label: "PTC", kind: "select", value: (c) => c.permission, name: (v) => ptc[v] ?? v },
    { key: "member_id", label: "Has member ID", kind: "yes-no", value: (c) => !!c.member_id?.trim() },
    { key: "joined", label: "Joined", kind: "date-range", value: (c) => c.join_date },
  ]);
  let limits = $state<Chosen>(recall<Chosen>("customers:more") ?? {});
  const extra = $derived(tidy(more, limits));
  $effect(() => keep("customers:more", extra));

  let exporting = $state(false);
  let chosen = $state<string[]>([]);
  let review = $state<Review>();
  let problem = $state("");
  const reasons = $derived(Object.entries((review?.excluded ?? []).reduce<Record<string, number>>((n, p) => ({ ...n, [p.why]: (n[p.why] ?? 0) + 1 }), {})));

  async function askExport(rows: Listed[]) {
    chosen = rows.map((r) => r.id);
    review = undefined;
    problem = "";
    exporting = true;
    try {
      review = await contact.mailing(chosen);
    } catch (error) {
      problem = explain(asError(error));
    }
  }

  async function save() {
    try {
      const done = await contact.exportMailing(chosen);
      if (done) toast.success(`${saved} ${plural(done.included.length, "customer")}. ${done.excluded.length.toLocaleString()} left out.`);
      return done !== null;
    } catch (error) {
      problem = exportProblem(asError(error));
      return false;
    }
  }
</script>

<Hero title="Customers" detail={list.data ? plural(list.data.length, "person", "people") : ""} mood="wave">
  {#snippet actions()}<Button variant="secondary" href="/customers/scan?mode=add">Scan printouts</Button><Button variant="secondary" href="/customers/scan?mode=fill">Fill in missing info</Button><Button variant="secondary" href="/customers/import">Import CSV</Button><Button href="/customers/new">New customer</Button>{/snippet}
</Hero>
<Section from={list}>
  {#snippet children(rows)}
    {#if rows.length}<MoreFilters fields={more} {rows} bind:chosen={limits} />{/if}
    <DataList name="customers" rows={refine(rows, more, limits)} {extra} onextra={(e) => (limits = e)} {columns} {filters} find={(c) => `${c.name} ${c.email ?? ""} ${c.phone ?? ""} ${c.member_id ?? ""}`} href={(c) => `/customers/${c.id}`}>
      {#snippet card(c)}<CustomerCard customer={c} county={county(c)} />{/snippet}
      {#snippet cell(c, key)}
        {#if key === "status"}<Chip tone={statusTone(c.status)}>{statusName(c.status)}</Chip>
        {:else if key === "consent"}<Chip tone={consent(c).tone}>{consent(c).text}</Chip>
        {:else if key === "county"}{county(c) ?? "Unknown"}
        {:else if key === "follow"}{c.next_follow_up ? day(c.next_follow_up) : "None"}
        {:else if key === "in_force"}{c.in_force}{:else}{c.name}{/if}
      {/snippet}
      {#snippet selection(picked)}<Button size="sm" variant="secondary" onclick={() => askExport(picked)}>Mailing export</Button><Button size="sm" onclick={() => goto("/tasks/group", { state: { customers: picked.map((c) => c.id) } })}>Add tasks</Button>{/snippet}
      {#snippet empty()}{#if rows.length}<Empty mood="happy" title="Nothing matches" detail="Try other filters."><Button variant="secondary" onclick={() => (limits = {})}>Clear filters</Button></Empty>
      {:else}<Empty title="No customers yet" detail="Add a customer or import a list."><Button href="/customers/new">New customer</Button><Button variant="secondary" href="/customers/import">Import CSV</Button></Empty>{/if}{/snippet}
    </DataList>
  {/snippet}
</Section>

<Ask bind:open={exporting} title="Export a mailing list?" detail="The file has names, addresses, ZIPs and counties. It will not be encrypted, so anyone who opens it can read it." action={saveAction} disabled={!review || review.included.length === 0} onconfirm={save}>
  {#if problem}<p class="problem text-destructive" role="alert">{problem}</p>{/if}
  {#if review}
    <p><b>{plural(review.included.length, "customer")} included.</b> Only people who allow mail and have an address.</p>
    {#if reasons.length}<p>Left out: {review.excluded.length.toLocaleString()}</p><ul class="list-disc pl-5">{#each reasons as [why, n] (why)}<li>{whyName[why]}: {n.toLocaleString()}</li>{/each}</ul>{/if}
  {:else if !problem}<p role="status">Checking permission</p>{/if}
</Ask>
