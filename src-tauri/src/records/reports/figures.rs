//! The figures that come from policies and events. `records::money` does every total.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{Datelike, Months, NaiveDate};
use rusqlite::Connection;

use super::{
    super::{
        Row,
        events::{COSTS, results::ratio},
        money::{self, Policy, Total},
        parse_date, rows,
    },
    Figure, GroupBy, Kind, Period, Standing, Unit,
};
use crate::error::Result;

fn text(row: &Row, field: &str) -> String {
    row[field].as_str().unwrap_or_default().to_owned()
}

fn date(text: &Option<String>) -> Option<NaiveDate> {
    text.as_deref().and_then(parse_date)
}

/// A count of the policies in a total. A missing amount does not matter to a count.
pub(super) fn counted(
    key: impl Into<String>,
    label: impl Into<String>,
    formula: &'static str,
    total: &Total,
) -> Figure {
    let mut ids = total.policy_ids.clone();
    ids.extend(total.missing_ids.iter().filter(|id| !total.policy_ids.contains(id)).cloned());
    ids.sort();
    let figure =
        Figure::count(key, label, formula, Kind::Policy, ids).without("undated", total.undated_ids.clone());
    match (date(&total.from), date(&total.to)) {
        (Some(from), Some(to)) => figure.during(from, to),
        _ => figure,
    }
}

/// A sum of cents. `one` totals a single policy with the same formula.
pub(super) fn cents(
    key: impl Into<String>,
    label: impl Into<String>,
    formula: &'static str,
    total: &Total,
    policies: &[Policy],
    one: impl Fn(&[Policy]) -> Total,
) -> Figure {
    let wanted: HashSet<&String> = total.policy_ids.iter().collect();
    let amounts: HashMap<&String, i64> = policies
        .iter()
        .filter(|p| wanted.contains(&p.id))
        .map(|p| (&p.id, one(std::slice::from_ref(p)).cents))
        .collect();
    let mut figure = Figure::count(key, label, formula, Kind::Policy, total.policy_ids.clone())
        .without("undated", total.undated_ids.clone())
        .without("missing", total.missing_ids.clone());
    figure.unit = Unit::Cents;
    figure.amounts = total.policy_ids.iter().map(|id| amounts.get(id).copied().unwrap_or(0)).collect();
    figure.estimated.clone_from(&total.estimated_ids);
    // With every amount unknown, the total is unknown too.
    figure.value = (!total.policy_ids.is_empty() || total.missing_ids.is_empty()).then_some(total.cents);
    if let (Some(from), Some(to)) = (date(&total.from), date(&total.to)) {
        figure = figure.during(from, to);
    }
    figure
}

fn in_force(policies: &[Policy], day: NaiveDate) -> Figure {
    counted("in_force", "Policies in force", "in_force", &money::in_force(policies, day))
}

fn run_rate(policies: &[Policy], day: NaiveDate) -> Figure {
    let of = |p: &[Policy]| money::run_rate(p, day);
    cents("run_rate", "Expected monthly residual", "run_rate", &of(policies), policies, of)
}

fn commission(policies: &[Policy], from: NaiveDate, to: NaiveDate, today: NaiveDate) -> Figure {
    let of = |p: &[Policy]| money::commission(p, from, to, today);
    cents("commission", "Expected commission", "commission", &of(policies), policies, of)
}

fn residual(policies: &[Policy], from: NaiveDate, to: NaiveDate) -> Figure {
    let of = |p: &[Policy]| money::residual(p, from, to);
    cents("residual", "Expected residual", "residual", &of(policies), policies, of)
}

/// The same days one year earlier, or enough whole years earlier that the two don't overlap.
fn earlier(from: NaiveDate, to: NaiveDate) -> Option<(NaiveDate, NaiveDate)> {
    (1..=6).find_map(|years| {
        let back = Months::new(12 * years);
        let (a, b) = (from.checked_sub_months(back)?, to.checked_sub_months(back)?);
        (b < from).then_some((a, b))
    })
}

/// Whether any policy had started by the end of the earlier period.
fn has_data(policies: &[Policy], day: NaiveDate) -> bool {
    policies.iter().any(|p| p.started(day) == Some(true))
}

pub fn overview(db: &Connection, period: Period) -> Result<Vec<Figure>> {
    let Period { from, end, today, .. } = period;
    let policies = money::load(db)?;
    let customers = rows(
        db,
        "SELECT id, status, status_pinned FROM customer WHERE deleted_at IS NULL ORDER BY name COLLATE NOCASE",
        [],
    )?;
    let before = earlier(from, end);
    let compare = |figure: Figure, then: &dyn Fn(NaiveDate, NaiveDate) -> Figure| match before {
        Some((a, b)) => figure.against(&then(a, b), has_data(&policies, b)),
        None => figure,
    };
    let year_ago = earlier(today, today);
    let compare_day = |figure: Figure, then: &dyn Fn(NaiveDate) -> Figure| match year_ago {
        Some((_, day)) => figure.against(&then(day), has_data(&policies, day)),
        None => figure,
    };
    let pipeline = money::pipeline(&policies);
    let mut pending = counted("pending", "Pending", "pending", &pipeline).during(today, today);
    pending.left_out.clear();
    let mut waiting =
        cents("pipeline", "Pending commission", "pipeline", &pipeline, &policies, money::pipeline)
            .during(today, today);
    // An undated pending policy still counts.
    waiting.left_out.retain(|l| l.reason != "undated");
    let later = |p: &[Policy]| money::scheduled(p, today);
    let scheduled = counted("scheduled", "Scheduled", "scheduled", &later(&policies)).during(today, today);
    let starting = cents(
        "scheduled_commission",
        "Scheduled commission",
        "scheduled_commission",
        &later(&policies),
        &policies,
        later,
    )
    .during(today, today);
    let mut out = vec![
        compare_day(in_force(&policies, today), &|day| in_force(&policies, day))
            .section("Policies and money"),
        compare_day(run_rate(&policies, today), &|day| run_rate(&policies, day))
            .section("Policies and money"),
        compare(commission(&policies, from, end, today), &|a, b| commission(&policies, a, b, today))
            .section("Policies and money"),
        compare(residual(&policies, from, end), &|a, b| residual(&policies, a, b))
            .section("Policies and money"),
        pending.section("Not started yet"),
        waiting.section("Not started yet"),
        scheduled.section("Not started yet"),
        starting.section("Not started yet"),
    ];
    for (status, label) in
        [("lead", "Leads"), ("prospect", "Prospects"), ("client", "Clients"), ("inactive", "Inactive")]
    {
        let ids = customers.iter().filter(|c| c["status"] == status).map(|c| text(c, "id")).collect();
        out.push(
            Figure::count(format!("customers:{status}"), label, "customers", Kind::Customer, ids)
                .section("Customers by status")
                .during(today, today),
        );
    }
    out.push(uncovered_clients(db, &policies, &customers, today)?);
    Ok(out)
}

/// Clients with no policy in force today. Their status was entered, since the automatic rule only makes a
/// Client when coverage starts. A pinned status was chosen on purpose, and unknown coverage is not called none.
fn uncovered_clients(
    db: &Connection,
    policies: &[Policy],
    customers: &[Row],
    today: NaiveDate,
) -> Result<Figure> {
    let owner: HashMap<String, String> =
        rows(db, "SELECT id, customer_id FROM policy WHERE deleted_at IS NULL", [])?
            .iter()
            .map(|r| (text(r, "id"), text(r, "customer_id")))
            .collect();
    // For each customer: any policy in force today, and any whose coverage is unknown.
    let mut cover: HashMap<&str, (bool, bool)> = HashMap::new();
    for p in policies {
        if let Some(customer) = owner.get(&p.id) {
            let entry = cover.entry(customer.as_str()).or_default();
            match p.in_force(today) {
                Some(true) => entry.0 = true,
                None => entry.1 = true,
                Some(false) => {}
            }
        }
    }
    let ids = customers
        .iter()
        .filter(|c| c["status"] == "client" && c["status_pinned"] != 1)
        .map(|c| text(c, "id"))
        .filter(|id| cover.get(id.as_str()).is_none_or(|&(any, unknown)| !any && !unknown))
        .collect();
    Ok(Figure::count(
        "uncovered_clients",
        "Clients with no coverage today",
        "uncovered_clients",
        Kind::Customer,
        ids,
    )
    .section("Check")
    .during(today, today))
}

/// Whole months, so a month is never shown in part except the one that is running.
pub fn trends(db: &Connection, period: Period) -> Result<Vec<Figure>> {
    let Period { end, today, .. } = period;
    let policies = money::load(db)?;
    let mut out = vec![];
    let mut first = period.from.with_day(1).unwrap_or(period.from);
    while first <= end {
        let Some(next) = first.checked_add_months(Months::new(1)) else { break };
        let last = (next - chrono::Days::new(1)).min(today);
        let month = first.format("%Y-%m").to_string();
        let name = first.format("%B %Y");
        let mut months = [
            counted("", "Started", "started", &money::started(&policies, first, last, today)),
            counted("", "Ended", "ended", &money::ended(&policies, first, last, today)),
            in_force(&policies, first),
            commission(&policies, first, last, today),
            residual(&policies, first, last),
        ];
        for figure in &mut months {
            figure.key = format!("{}:{month}", figure.formula);
            figure.group.clone_from(&month);
            figure.group_label = name.to_string();
            figure.section = "By month";
            figure.label = format!("{}, {name}", figure.label);
        }
        out.extend(months);
        first = next;
    }
    Ok(out)
}

pub fn mix(db: &Connection, period: Period, by: GroupBy, status: Standing) -> Result<Vec<Figure>> {
    let policies = money::load(db)?;
    let details: HashMap<String, Row> = rows(
        db,
        "SELECT id, plan_type, carrier, plan_name, plan_year, sale_date FROM policy WHERE deleted_at IS NULL",
        [],
    )?
    .into_iter()
    .map(|r| (text(&r, "id"), r))
    .collect();
    let name = |id: &str| -> String {
        let Some(row) = details.get(id) else { return String::new() };
        match by {
            GroupBy::PlanType => text(row, "plan_type"),
            GroupBy::Carrier => text(row, "carrier"),
            GroupBy::Plan => match row["plan_year"].as_i64() {
                Some(year) => format!("{}, {}, {year}", text(row, "plan_name"), text(row, "carrier")),
                None => format!("{}, {}", text(row, "plan_name"), text(row, "carrier")),
            },
        }
    };
    let formula = match status {
        Standing::InForce => "mix_in_force",
        Standing::Pending => "mix_pending",
        Standing::Scheduled => "mix_scheduled",
        Standing::Cancelled => "mix_cancelled",
        Standing::Ended => "mix_ended",
    };
    let (mut all, mut undated) = (vec![], vec![]);
    let (from, to) = match status {
        Standing::InForce => (period.end, period.end),
        _ => (period.from, period.to),
    };
    for p in &policies {
        let wanted = match status {
            Standing::InForce => p.in_force(period.end),
            Standing::Pending | Standing::Scheduled | Standing::Cancelled | Standing::Ended => {
                let sold = || details[&p.id]["sale_date"].as_str().and_then(parse_date);
                let (now, state, day) = match status {
                    Standing::Pending => (p.status.as_str(), "pending", sold()),
                    Standing::Scheduled => (p.state(period.today), "scheduled", sold()),
                    Standing::Cancelled => (p.status.as_str(), "cancelled", p.end),
                    _ => (p.status.as_str(), "ended", p.end),
                };
                if now == state { day.map(|d| from <= d && d <= to) } else { Some(false) }
            }
        };
        match wanted {
            Some(true) => all.push(p.id.clone()),
            Some(false) => {}
            None => undated.push(p.id.clone()),
        }
    }
    // The order of the whole book, so colors stay with their group when the filter changes.
    let mut book: BTreeMap<String, usize> = BTreeMap::new();
    for p in &policies {
        *book.entry(name(&p.id)).or_default() += 1;
    }
    let mut order: Vec<(&String, &usize)> = book.iter().collect();
    order.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let total = Figure::count("total", "All policies in this mix", formula, Kind::Policy, all.clone())
        .section("Total")
        .during(from, to)
        .without("undated", undated);
    let mut groups: Vec<Figure> = order
        .iter()
        .enumerate()
        .filter_map(|(slot, (group, _))| {
            let ids: Vec<String> = all.iter().filter(|id| &name(id) == *group).cloned().collect();
            (!ids.is_empty()).then(|| {
                let mut figure =
                    Figure::count(format!("mix:{group}"), group.as_str(), formula, Kind::Policy, ids)
                        .section("Plan mix")
                        .group(group.as_str())
                        .during(from, to)
                        .of(all.clone());
                figure.slot = Some(slot);
                figure
            })
        })
        .collect();
    groups.sort_by(|a, b| b.value.cmp(&a.value).then(a.label.cmp(&b.label)));
    groups.insert(0, total);
    Ok(groups)
}

pub fn retention(db: &Connection, period: Period) -> Result<Vec<Figure>> {
    let first = period.from;
    let last = period.to.succ_opt().unwrap_or(period.to).min(period.today);
    let policies = money::load(db)?;
    let owner: HashMap<String, String> =
        rows(db, "SELECT id, customer_id FROM policy WHERE deleted_at IS NULL", [])?
            .iter()
            .map(|r| (text(r, "id"), text(r, "customer_id")))
            .collect();
    let (mut base, mut kept, mut unknown) = (vec![], vec![], vec![]);
    // For each customer: any policy in force, and any unknown, on each day.
    let mut people: BTreeMap<&String, [(bool, bool); 2]> = BTreeMap::new();
    for p in &policies {
        let days = [p.in_force(first), p.in_force(last)];
        match days {
            [Some(true), Some(then)] => {
                base.push(p.id.clone());
                if then {
                    kept.push(p.id.clone());
                }
            }
            [None, _] | [Some(true), None] => unknown.push(p.id.clone()),
            [Some(false), _] => {}
        }
        if let Some(customer) = owner.get(&p.id) {
            let entry = people.entry(customer).or_default();
            for (known, state) in days.iter().zip(entry) {
                state.0 |= *known == Some(true);
                state.1 |= known.is_none();
            }
        }
    }
    let (mut owners, mut stayed, mut unsure) = (vec![], vec![], vec![]);
    for (id, [start, end]) in people {
        let known = |(any, unknown): (bool, bool)| if any { Some(true) } else { (!unknown).then_some(false) };
        match (known(start), known(end)) {
            (Some(true), Some(then)) => {
                owners.push(id.clone());
                if then {
                    stayed.push(id.clone());
                }
            }
            (None, _) | (Some(true), None) => unsure.push(id.clone()),
            (Some(false), _) => {}
        }
    }
    let rate = |key: &'static str, label: &str, kind, ids: Vec<String>, base: Vec<String>, out| {
        let available = !base.is_empty();
        let mut figure = Figure::count(key, label, key, kind, ids)
            .section("Retention")
            .during(first, last)
            .of(base)
            .without("undated", out);
        if !available {
            figure.value = None;
        }
        figure
    };
    Ok(vec![
        rate("policy_retention", "Policies kept", Kind::Policy, kept, base, unknown),
        rate("customer_retention", "Customers kept", Kind::Customer, stayed, owners, unsure),
    ])
}

pub fn events(db: &Connection, period: Period) -> Result<Vec<Figure>> {
    let today = period.today;
    let policies = money::load(db)?;
    let found = rows(
        db,
        "SELECT * FROM event WHERE deleted_at IS NULL AND date BETWEEN ?1 AND ?2 ORDER BY date DESC, name COLLATE NOCASE, id",
        [period.from.to_string(), period.to.to_string()],
    )?;
    let links = rows(
        db,
        "SELECT l.event_id, l.policy_id, l.is_primary FROM event_policy l
         JOIN policy p ON p.id = l.policy_id AND p.deleted_at IS NULL
         JOIN event e ON e.id = l.event_id AND e.deleted_at IS NULL
         WHERE l.deleted_at IS NULL ORDER BY l.policy_id",
        [],
    )?;
    if found.is_empty() {
        return Ok(vec![]);
    }
    let figures = |of: &[&Row], group: &str, label: &str, section: &'static str| -> Vec<Figure> {
        let ids: HashSet<&str> = of.iter().filter_map(|e| e["id"].as_str()).collect();
        let linked = |primary: bool| -> Vec<String> {
            let mut out: Vec<String> = links
                .iter()
                .filter(|l| ids.contains(l["event_id"].as_str().unwrap_or_default()))
                .filter(|l| !primary || l["is_primary"] == 1)
                .map(|l| text(l, "policy_id"))
                .collect();
            out.dedup();
            out
        };
        let main: HashSet<String> = linked(true).into_iter().collect();
        let main: Vec<Policy> = policies.iter().filter(|p| main.contains(&p.id)).cloned().collect();
        let costs: Vec<i64> = of.iter().map(|e| COSTS.iter().filter_map(|c| e[*c].as_i64()).sum()).collect();
        let cost: i64 = costs.iter().sum();
        let events: Vec<String> = of.iter().map(|e| text(e, "id")).collect();
        let mut spent = Figure::count("", "Cost", "event_cost", Kind::Event, events);
        (spent.unit, spent.value, spent.amounts) = (Unit::Cents, Some(cost), costs);
        let spent = spent.during(period.from, period.to);
        let sold = Figure::count("", "Policies", "event_policies", Kind::Policy, linked(false))
            .during(period.from, period.to);
        let retitle = |mut f: Figure, formula: &'static str, label: &str| {
            (f.formula, f.measure) = (formula, formula);
            (f.formula_name, f.how) = (super::formula_name(formula), super::how(formula));
            f.label = label.to_owned();
            f
        };
        let mut earned = retitle(
            commission(&main, NaiveDate::MIN, today, today),
            "event_commission",
            "Expected commission",
        );
        earned.from = None;
        let monthly = retitle(run_rate(&main, today), "event_residual", "Expected monthly residual");
        let mut back = earned.clone();
        back = retitle(back, "event_ratio", "Commission for each dollar of cost");
        back.value = earned.value.and_then(|c| ratio(c * 100, cost, cost));
        [spent, sold, earned, monthly, back]
            .into_iter()
            .map(|mut f| {
                f.key = format!("{}:{group}", f.formula);
                f.group = if section == "All events" { String::new() } else { group.to_owned() };
                f.group_label = label.to_owned();
                f.label = format!("{}, {label}", f.label);
                f.section = section;
                f
            })
            .collect()
    };
    let mut out = figures(&found.iter().collect::<Vec<_>>(), "all", "all events", "All events");
    for event in &found {
        let label = format!("{} on {}", text(event, "name"), text(event, "date"));
        out.extend(figures(&[event], &text(event, "id"), &label, "Each event"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{
        super::{
            Name, Request, run,
            tests::{customer, d, find, policy, put, report, reproduces},
        },
        *,
    };
    use crate::{records::Batch, row, vault::db::memory};

    const TODAY: &str = "2026-06-10";

    fn set(db: &Connection, table: &str, id: &str, sql: &str) {
        db.execute(&format!("UPDATE {table} SET {sql} WHERE id = ?1"), [id]).unwrap();
    }

    fn overview(db: &Connection) -> super::super::Report {
        report(db, Name::Overview, "2026-01-01", "2026-12-31", TODAY)
    }

    #[test]
    fn dashboard_counts_exact_records_and_says_what_is_missing() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        let bea = customer(&mut db, "Bea");
        set(&db, "customer", &bea, "status = 'client'");
        let one = policy(&mut db, &bea, "active", "2026-01-01", "");
        let no_money = policy(&mut db, &bea, "active", "2026-02-01", "");
        set(&db, "policy", &no_money, "commission = NULL");
        db.execute("UPDATE policy_residual SET amount = NULL WHERE policy_id = ?1", [&no_money]).unwrap();
        let undated = policy(&mut db, &bea, "active", "", "");
        let pending = policy(&mut db, &ann, "pending", "", "");
        let gone = policy(&mut db, &ann, "active", "2026-01-01", "");
        let batch = Batch::begin(&mut db, "Delete").unwrap();
        batch.trash("policy", &gone).unwrap();
        batch.commit(None).unwrap();

        let r = overview(&db);
        reproduces(&r);
        assert_eq!(find(&r, "customers:lead").ids, [ann]);
        assert_eq!(find(&r, "customers:client").ids, [bea]);
        let mut both = vec![one.clone(), no_money.clone()];
        both.sort();
        assert_eq!(find(&r, "in_force").ids, both);
        assert_eq!(find(&r, "in_force").left_out[0].ids, std::slice::from_ref(&undated));
        assert_eq!(find(&r, "pending").ids, std::slice::from_ref(&pending));
        assert_eq!((find(&r, "pipeline").value, &find(&r, "pipeline").ids), (Some(1000), &vec![pending]));
        assert_eq!(find(&r, "pending").section, "Not started yet");
        assert_eq!(find(&r, "uncovered_clients").ids, Vec::<String>::new(), "Bea has coverage");
        let kathleen = customer(&mut db, "Kathleen");
        set(&db, "customer", &kathleen, "status = 'client'");
        policy(&mut db, &kathleen, "pending", "2027-01-01", "");
        let cara = customer(&mut db, "Cara");
        set(&db, "customer", &cara, "status = 'client', status_pinned = 1");
        let r = overview(&db);
        reproduces(&r);
        assert_eq!(find(&r, "uncovered_clients").ids, [kathleen], "a pinned status is left alone");
        assert!(find(&r, "scheduled").ids.is_empty());
        let commission = find(&r, "commission");
        assert_eq!((commission.value, &commission.ids), (Some(1000), &vec![one.clone()]));
        let left: Vec<_> = commission.left_out.iter().map(|l| (l.reason, l.ids.clone())).collect();
        assert_eq!(left, [("undated", vec![undated]), ("missing", vec![no_money])]);
        assert_eq!((commission.from.as_deref(), commission.to.as_deref()), (Some("2026-01-01"), Some(TODAY)));
        assert_eq!(find(&r, "run_rate").value, Some(100));
        let residual = find(&r, "residual");
        assert_eq!((residual.value, &residual.amounts), (Some(600), &vec![600]));
    }

    #[test]
    fn a_total_of_only_unknown_amounts_is_not_zero() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        let id = policy(&mut db, &ann, "active", "2026-01-01", "");
        set(&db, "policy", &id, "commission = NULL");
        assert_eq!(find(&overview(&db), "commission").value, None);
        let empty = memory();
        assert_eq!(find(&overview(&empty), "commission").value, Some(0));
    }

    #[test]
    fn comparisons_need_earlier_data_and_use_the_same_days() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        policy(&mut db, &ann, "active", "2026-01-01", "");
        assert_eq!(find(&overview(&db), "commission").change, None, "no earlier data");
        // Started before 2025, so 2025 has data, and its value is zero.
        policy(&mut db, &ann, "ended", "2024-03-01", "2024-12-31");
        let r = overview(&db);
        let change = find(&r, "commission").change.clone().unwrap();
        assert_eq!((change.value, change.difference, change.percent), (0, 1000, None));
        assert_eq!((change.from.as_str(), change.to.as_str()), ("2025-01-01", "2025-06-10"));
        // Later in 2025 than the same days, so it is not in the comparison.
        policy(&mut db, &ann, "active", "2025-06-11", "");
        policy(&mut db, &ann, "active", "2025-06-10", "");
        policy(&mut db, &ann, "active", "2025-01-01", "");
        let r = overview(&db);
        let change = find(&r, "commission").change.clone().unwrap();
        assert_eq!((change.value, change.difference, change.percent), (2000, -1000, Some(-500)));
        let change = find(&r, "in_force").change.clone().unwrap();
        assert_eq!((change.from.as_str(), change.value, change.difference), ("2025-06-10", 2, 2));
        assert!(find(&r, "customers:lead").change.is_none());
    }

    #[test]
    fn an_earlier_amount_that_is_unknown_gives_no_comparison() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        policy(&mut db, &ann, "active", "2026-01-01", "");
        let old = policy(&mut db, &ann, "active", "2025-01-01", "");
        set(&db, "policy", &old, "commission = NULL");
        assert_eq!(find(&overview(&db), "commission").change, None);
    }

    #[test]
    fn the_earlier_period_never_overlaps() {
        assert_eq!(earlier(d("2025-01-01"), d("2026-06-10")), Some((d("2023-01-01"), d("2024-06-10"))));
        assert_eq!(earlier(d("2024-02-29"), d("2024-02-29")), Some((d("2023-02-28"), d("2023-02-28"))));
    }

    #[test]
    fn trends_show_empty_months_as_zero_beside_the_undated() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        let first = policy(&mut db, &ann, "ended", "2026-01-01", "2026-03-31");
        let undated = policy(&mut db, &ann, "active", "", "");
        let r = report(&db, Name::Trends, "2026-01-15", "2026-12-31", TODAY);
        reproduces(&r);
        assert_eq!(r.figures.len(), 6 * 5, "January to the running month");
        assert_eq!(
            find(&r, "started:2026-01").ids,
            std::slice::from_ref(&first),
            "the first is in its own month"
        );
        assert_eq!(find(&r, "started:2026-01").from.as_deref(), Some("2026-01-01"));
        let empty = find(&r, "started:2026-02");
        assert_eq!((empty.value, &empty.left_out[0].ids), (Some(0), &vec![undated]));
        assert_eq!(find(&r, "commission:2026-02").value, Some(0));
        assert_eq!(find(&r, "ended:2026-03").ids, [first]);
        let months: Vec<_> =
            (1..=6).map(|m| find(&r, &format!("in_force:2026-0{m}")).value.unwrap()).collect();
        assert_eq!(months, [1, 1, 1, 0, 0, 0]);
        let residual: i64 = (1..=6).map(|m| find(&r, &format!("residual:2026-0{m}")).value.unwrap()).sum();
        assert_eq!(residual, 300);
        assert_eq!(find(&r, "started:2026-06").to.as_deref(), Some(TODAY));
    }

    #[test]
    fn mix_shares_use_the_chosen_set_and_keep_retired_plans() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        let plan = put(
            &mut db,
            "plan",
            row! { "name" => "Old", "plan_type_id" => "pt-drug", "carrier" => "Acme", "retired_on" => "2026-01-01", "retired_reason" => "x" },
        );
        let a = policy(&mut db, &ann, "active", "2026-01-01", "");
        set(&db, "policy", &a, &format!("plan_id = '{plan}', plan_type = 'Prescription Drug Plan'"));
        policy(&mut db, &ann, "active", "2026-01-01", "");
        policy(&mut db, &ann, "active", "2026-01-01", "");
        let undated = policy(&mut db, &ann, "active", "", "");
        policy(&mut db, &ann, "ended", "2025-01-01", "2026-02-01");
        let r = report(&db, Name::Mix, "2026-01-01", TODAY, TODAY);
        reproduces(&r);
        assert_eq!((find(&r, "total").value, &find(&r, "total").left_out[0].ids), (Some(3), &vec![undated]));
        let drug = find(&r, "mix:Prescription Drug Plan");
        assert_eq!((drug.value, drug.percent, drug.slot), (Some(1), Some(333), Some(1)));
        assert_eq!(find(&r, "mix:Medicare Advantage").percent, Some(667));
        let mut request = Request {
            report: Name::Mix,
            from: "2026-02-01".into(),
            to: "2026-02-28".into(),
            group: Some(GroupBy::Carrier),
            status: Some(Standing::Ended),
        };
        let r = run(&db, &request, d(TODAY)).unwrap();
        assert_eq!((find(&r, "mix:Acme").value, find(&r, "mix:Acme").percent), (Some(1), Some(1000)));
        let sold = policy(&mut db, &ann, "pending", "", "");
        (request.status, request.group) = (Some(Standing::Pending), Some(GroupBy::Plan));
        let r = run(&db, &request, d(TODAY)).unwrap();
        assert_eq!(find(&r, "total").left_out[0].ids, std::slice::from_ref(&sold));
        set(&db, "policy", &sold, "sale_date = '2026-02-03', plan_year = 2026");
        let r = run(&db, &request, d(TODAY)).unwrap();
        assert_eq!(find(&r, "mix:Plan, Acme, 2026").ids, [sold]);
        // Scheduled: active, not started yet, sold in the period.
        let later = policy(&mut db, &ann, "active", "2026-07-01", "");
        set(&db, "policy", &later, "sale_date = '2026-02-10'");
        let started = policy(&mut db, &ann, "active", "2026-06-01", "");
        set(&db, "policy", &started, "sale_date = '2026-02-10'");
        request.status = Some(Standing::Scheduled);
        let r = run(&db, &request, d(TODAY)).unwrap();
        reproduces(&r);
        assert_eq!(find(&r, "total").ids, [later]);
    }

    fn keep(db: &Connection, from: &str, to: &str, today: &str) -> [(Option<i64>, usize); 2] {
        let r = report(db, Name::Retention, from, to, today);
        reproduces(&r);
        ["policy_retention", "customer_retention"].map(|k| {
            let f = find(&r, k);
            (f.value, f.base.as_ref().unwrap().len())
        })
    }

    #[test]
    fn retention_counts_a_customer_once_and_needs_the_same_policy() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        for _ in 0..3 {
            policy(&mut db, &ann, "active", "2025-01-01", "");
        }
        assert_eq!(keep(&db, "2025-01-01", "2025-12-31", TODAY), [(Some(3), 3), (Some(1), 1)]);
        let bea = customer(&mut db, "Bea");
        policy(&mut db, &bea, "ended", "2025-01-01", "2025-12-31");
        policy(&mut db, &bea, "active", "2026-01-01", "");
        assert_eq!(keep(&db, "2025-01-01", "2025-12-31", TODAY), [(Some(3), 4), (Some(2), 2)]);
    }

    #[test]
    fn a_year_end_loss_is_zero_percent_and_an_empty_start_is_not_available() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        policy(&mut db, &ann, "ended", "2025-01-01", "2025-12-31");
        let r = report(&db, Name::Retention, "2025-01-01", "2025-12-31", TODAY);
        assert_eq!(find(&r, "policy_retention").percent, Some(0));
        assert_eq!(find(&r, "policy_retention").to.as_deref(), Some("2026-01-01"));
        assert_eq!(keep(&db, "2024-01-01", "2024-12-31", TODAY), [(None, 0), (None, 0)]);
        // A partial period ends today, so a policy that ends later is still kept.
        policy(&mut db, &ann, "active", "2026-01-01", "2026-06-10");
        assert_eq!(keep(&db, "2026-01-01", "2026-12-31", TODAY), [(Some(1), 1), (Some(1), 1)]);
        assert_eq!(keep(&db, "2026-01-01", "2026-12-31", "2026-06-11"), [(Some(0), 1), (Some(0), 1)]);
        assert_eq!(keep(&db, "2026-01-01", "2026-06-10", "2026-06-11"), [(Some(0), 1), (Some(0), 1)]);
    }

    #[test]
    fn retention_leaves_out_unknown_dates_with_a_count() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        let no_end = policy(&mut db, &ann, "ended", "2025-01-01", "");
        let r = report(&db, Name::Retention, "2025-01-01", "2025-12-31", TODAY);
        assert_eq!(find(&r, "policy_retention").left_out[0].ids, [no_end]);
        assert_eq!(find(&r, "customer_retention").left_out[0].ids, std::slice::from_ref(&ann));
        assert_eq!(find(&r, "policy_retention").value, None);
        // Another policy settles the customer, and the first stays left out.
        policy(&mut db, &ann, "active", "2025-01-01", "");
        assert_eq!(keep(&db, "2025-01-01", "2025-12-31", TODAY), [(Some(1), 1), (Some(1), 1)]);
    }

    #[test]
    fn event_money_counts_once_under_the_main_event() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        let sold = policy(&mut db, &ann, "active", "2026-03-01", "");
        let waiting = policy(&mut db, &ann, "pending", "", "");
        let event = |db: &mut Connection, name: &str, date: &str, cost: i64| {
            put(
                db,
                "event",
                row! { "name" => name, "kind" => "seminar", "date" => date, "cost_booth" => cost },
            )
        };
        let main = event(&mut db, "Open house", "2026-02-01", 500);
        let other = event(&mut db, "Coffee", "2026-02-02", 0);
        event(&mut db, "Last year", "2025-02-02", 9900);
        for (event, policy, primary) in [(&main, &sold, 1), (&other, &sold, 0), (&main, &waiting, 1)] {
            put(
                &mut db,
                "event_policy",
                row! { "event_id" => event, "policy_id" => policy, "kind" => "direct", "is_primary" => primary },
            );
        }
        let r = report(&db, Name::Events, "2026-01-01", "2026-12-31", TODAY);
        reproduces(&r);
        let value = |key: &str, id: &str| find(&r, &format!("{key}:{id}")).value;
        assert_eq!(value("event_commission", &main), Some(1000));
        assert_eq!(value("event_commission", &other), Some(0));
        assert_eq!(value("event_commission", "all"), Some(1000));
        assert_eq!(value("event_residual", "all"), Some(100));
        assert_eq!((value("event_cost", "all"), value("event_policies", "all")), (Some(500), Some(2)));
        assert_eq!(value("event_policies", &other), Some(1));
        assert_eq!(value("event_ratio", &main), Some(200), "cents for each dollar");
        assert_eq!(value("event_ratio", &other), None, "no cost");
        // With its main event in Trash the money goes to no event.
        let batch = Batch::begin(&mut db, "Delete").unwrap();
        batch.trash("event", &main).unwrap();
        batch.commit(None).unwrap();
        let r = report(&db, Name::Events, "2026-01-01", "2026-12-31", TODAY);
        assert_eq!(find(&r, "event_commission:all").value, Some(0));
    }
}
