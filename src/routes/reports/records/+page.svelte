<script lang="ts">
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import DataList, { type Column } from "$lib/app/DataList.svelte";
  import Empty from "$lib/app/Empty.svelte";
  import { day, instant, plural } from "$lib/app/format";
  import Hero from "$lib/app/Hero.svelte";
  import { Loaded } from "$lib/app/load.svelte";
  import Section from "$lib/app/Section.svelte";
  import Chip from "$lib/app/Chip.svelte";
  import { Button } from "$lib/components/ui/button";
  import { customers, statusName } from "$lib/customers/api";
  import { events } from "$lib/events/api";
  import { policies, stateText } from "$lib/policies/api";
  import { amount, groups, names, partIds, percent, period, records, reports, show, standings, type Figure, type Request } from "$lib/reports/api";
  import { isSeason, seasonName } from "$lib/reports/seasons";

  /** `customer` is whose record it is, for tasks. Events have none. */
  type Line = { id: string; name: string; about: string; status: string; date: string | null; sold: string | null; amount: number | null; href: string; customer: string | null };
  const query = page.url.searchParams;
  const pick = (key: string, from: [string, string][]) => from.find(([k]) => k === query.get(key))?.[0] ?? null;
  const request: Request = {
    report: (pick("report", names) ?? "overview") as Request["report"], from: query.get("from") ?? "", to: query.get("to") ?? "",
    group: pick("group", groups), status: pick("status", standings),
  };
  const part = query.get("part") ?? "counted";
  const key = query.get("figure") ?? "";
  // An AEP or OEP list sits under its year, and shows when each policy was sold.
  const season = isSeason(request.report) ? request.report : null;
  const back = `/reports?${new URLSearchParams({ report: request.report, from: request.from, to: request.to, ...(request.group ? { group: request.group } : {}), ...(request.status ? { status: request.status } : {}) })}`;

  async function lines(kind: Figure["kind"]): Promise<Line[]> {
    if (kind === "customer")
      return (await customers.list()).map((c) => ({ id: c.id, name: c.name, about: c.phone ?? c.email ?? "", status: statusName(c.status), date: c.join_date, sold: null, amount: null, href: `/customers/${c.id}`, customer: c.id }));
    if (kind === "event")
      return (await events.list()).map((e) => ({ id: e.id, name: e.name, about: e.location ?? "", status: e.status.replace("_", " ").replace(/^./, (l) => l.toUpperCase()), date: e.date, sold: null, amount: null, href: `/events/${e.id}`, customer: null }));
    return (await policies.list()).map((p) => ({ id: p.id, name: p.customer_name, about: `${p.plan_name}, ${p.carrier}`, status: stateText(p), date: p.effective_date, sold: p.sale_date, amount: null, href: `/policies/${p.id}`, customer: p.customer_id }));
  }

  // The figure is made again here, so the list and the value always belong together.
  const loaded = new Loaded(async () => {
    const report = await reports.run(request);
    const figure = report.figures.find((f) => f.key === key);
    const ids = figure && partIds(figure, part);
    if (!figure || !ids) return null;
    const known = new Map((await lines(figure.kind)).map((l) => [l.id, l]));
    const rows = ids.flatMap((id, i) => {
      const line = known.get(id);
      return line ? [{ ...line, amount: part === "counted" ? (figure.amounts[i] ?? null) : null }] : [];
    });
    return { report, figure, rows, left: figure.left_out.find((l) => l.reason === part) };
  });
  const dates = { customer: "Joined", policy: "Effective", event: "Date" } as const;
  const undated = { customer: "No join date", policy: "No effective date", event: "No date" } as const;
  const columns = (f: Figure): Column<Line>[] => [
    { key: "name", label: f.kind === "policy" ? "Customer" : "Name", value: (l) => l.name },
    { key: "about", label: f.kind === "policy" ? "Plan" : f.kind === "event" ? "Location" : "Contact", value: (l) => l.about },
    { key: "status", label: "Status", value: (l) => l.status },
    ...(season && f.kind === "policy" ? [{ key: "sold", label: "Sold", value: (l: Line) => l.sold }] : []),
    { key: "date", label: dates[f.kind], value: (l) => l.date },
    ...(part === "counted" && f.amounts.length ? [{ key: "amount", label: "Adds", value: (l: Line) => l.amount, numeric: true }] : []),
  ];
</script>

<Section from={loaded}>
  {#snippet children(data)}
    {#if !data}
      <section class="card"><Empty mood="worry" heading="h1" title="This figure is no longer available" detail="The records it counted have changed."><Button href={back}>Back to the report</Button></Empty></section>
    {:else}
      {@const f = data.figure}
      <Hero title={f.label} trail={season ? [{ label: "Reports", href: "/reports" }, { label: `${seasonName(season)} ${request.from.slice(0, 4)}`, href: back }, { label: f.label }] : [{ label: "Reports", href: back }, { label: f.label }]} detail={data.left ? `${data.rows.length.toLocaleString()} left out, ${data.left.label}` : part === "base" ? `The ${records(f.kind, data.rows.length)} it is a share of` : `${show(f)}${f.percent === null ? "" : `, ${percent(f.percent)}`} from ${records(f.kind, data.rows.length)}`}>
        {#snippet actions()}<Button variant="secondary" href={back}>Back to the report</Button>{/snippet}
      </Hero>
      <section class="card">
        <p>{f.how}</p>
        <dl class="facts">
          <dt>Formula</dt><dd>{f.formula_name}</dd><dt>Period</dt><dd>{period(f)}</dd>
          <dt>Left out</dt><dd>{f.left_out.map((l) => `${l.ids.length.toLocaleString()} ${l.label}`).join(", ") || "None"}</dd>
          <dt>Last calculated</dt><dd>{instant(data.report.calculated_at)}</dd>
        </dl>
      </section>
      <DataList name="figure:{f.key}" exports={f.kind === "customer" ? "customers" : f.kind === "event" ? "events" : "policies"} rows={data.rows} columns={columns(f)} find={(l) => `${l.name} ${l.about} ${l.status}`} href={(l) => l.href}>
        {#snippet cell(l, column)}
          {#if column === "date"}{day(l.date)}{:else if column === "sold"}{day(l.sold)}{:else if column === "amount"}{amount(f.unit, l.amount)}{:else if column === "about"}{l.about}{:else if column === "status"}{l.status}{:else}{l.name}{/if}
        {/snippet}
        {#snippet phoneCard(l)}
          <a href={l.href} class="card lift grid content-start gap-2">
            <span class="flex items-start gap-2"><b class="min-w-0 flex-1 break-words">{l.name}</b>{#if l.status}<Chip>{l.status}</Chip>{/if}</span>
            {#if l.about}<span class="text-muted-foreground truncate text-sm">{l.about}</span>{/if}
            <span class="text-sm">{season && f.kind === "policy" ? `Sold ${day(l.sold)}, ` : ""}{l.date ? `${dates[f.kind]} ${day(l.date)}` : undated[f.kind]}{l.amount !== null && part === "counted" ? `, adds ${amount(f.unit, l.amount)}` : ""}</span>
          </a>
        {/snippet}
        {#snippet selection(chosen)}
          <!-- Customers, or the customers who hold the chosen policies. Events have no one to give a task to. -->
          {@const people = [...new Set(chosen.flatMap((l) => (l.customer ? [l.customer] : [])))]}
          {#if f.kind !== "event"}<Button size="sm" onclick={() => goto("/tasks/group", { state: { customers: people } })}>{f.kind === "customer" ? "Add tasks" : `Add tasks for ${plural(people.length, "customer")}`}</Button>{/if}
        {/snippet}
        {#snippet empty()}<Empty title="No records" detail="This figure counted nothing in its period." />{/snippet}
      </DataList>
    {/if}
  {/snippet}
</Section>
