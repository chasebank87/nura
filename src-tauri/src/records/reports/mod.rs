//! Reports. Every figure names its formula and period, and lists the records it counted and left out.

pub mod email;
mod enrollment;
pub mod export;
mod figures;
mod funnel;
pub mod pdf;

use std::collections::HashSet;

use chrono::{Months, NaiveDate};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::{parse_date, today};
use crate::{
    app::{App, read},
    error::{Reason, Result, invalid},
    vault::attempts::now,
};

/// Long enough for trends, short enough to list every record of every month.
const MAX_MONTHS: u32 = 60;

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Name {
    Overview,
    Trends,
    Mix,
    Funnel,
    Retention,
    Events,
    Aep,
    Oep,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum GroupBy {
    PlanType,
    Carrier,
    Plan,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    InForce,
    Pending,
    Scheduled,
    Cancelled,
    Ended,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Request {
    pub report: Name,
    pub from: String,
    pub to: String,
    pub group: Option<GroupBy>,
    pub status: Option<Standing>,
}

/// The days the user chose. `end` is the last of them that has come.
#[derive(Clone, Copy, Debug)]
struct Period {
    from: NaiveDate,
    to: NaiveDate,
    end: NaiveDate,
    today: NaiveDate,
}

impl Period {
    fn new(from: &str, to: &str, today: NaiveDate) -> Result<Self> {
        let Some(from) = parse_date(from) else { return invalid("from", Reason::Format) };
        let Some(to) = parse_date(to) else { return invalid("to", Reason::Format) };
        if to < from {
            return invalid("to", Reason::Order);
        }
        if from > today {
            return invalid("from", Reason::Future);
        }
        if from.checked_add_months(Months::new(MAX_MONTHS)).is_none_or(|last| to >= last) {
            return invalid("to", Reason::TooLong);
        }
        Ok(Self { from, to, end: to.min(today), today })
    }
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Count,
    Cents,
    /// Tenths of a day.
    Days,
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Customer,
    Policy,
    Event,
}

#[derive(Serialize, Clone, PartialEq, Eq, Debug)]
pub struct LeftOut {
    pub reason: &'static str,
    /// Reads after a count, such as "3 without an effective date".
    pub label: &'static str,
    pub ids: Vec<String>,
}

/// The same formula over an earlier period that has data.
#[derive(Serialize, Clone, PartialEq, Eq, Debug)]
pub struct Change {
    pub from: String,
    pub to: String,
    pub value: i64,
    pub difference: i64,
    /// Tenths of a percent. None when the earlier value is zero.
    pub percent: Option<i64>,
    pub left_out: usize,
}

#[derive(Serialize, Clone, PartialEq, Eq, Debug)]
pub struct Figure {
    /// Unique in its report, so a list can ask for it again.
    pub key: String,
    pub section: &'static str,
    /// The month, share or event this belongs to.
    pub group: String,
    pub group_label: String,
    pub measure: &'static str,
    pub label: String,
    pub formula: &'static str,
    /// The formula in words. Its code means nothing to a reader.
    pub formula_name: &'static str,
    pub how: &'static str,
    pub from: Option<String>,
    pub to: Option<String>,
    pub unit: Unit,
    /// None means not available, which is different from zero.
    pub value: Option<i64>,
    pub kind: Kind,
    pub ids: Vec<String>,
    /// What each record in `ids` adds, in the figure's unit. Empty when each one counts as one.
    pub amounts: Vec<i64>,
    /// The records the value is a share of.
    pub base: Option<Vec<String>>,
    /// Tenths of a percent of `base`.
    pub percent: Option<i64>,
    pub left_out: Vec<LeftOut>,
    /// Records whose amount in the value is a plan type's stand-in, not their own.
    pub estimated: Vec<String>,
    pub change: Option<Change>,
    /// A fixed place in the color order, so a filter never repaints a group.
    pub slot: Option<usize>,
}

impl Figure {
    fn count(
        key: impl Into<String>,
        label: impl Into<String>,
        formula: &'static str,
        kind: Kind,
        ids: Vec<String>,
    ) -> Self {
        Self {
            key: key.into(),
            section: "",
            group: String::new(),
            group_label: String::new(),
            measure: formula,
            label: label.into(),
            formula,
            formula_name: formula_name(formula),
            how: how(formula),
            from: None,
            to: None,
            unit: Unit::Count,
            value: Some(ids.len() as i64),
            kind,
            ids,
            amounts: vec![],
            base: None,
            percent: None,
            left_out: vec![],
            estimated: vec![],
            change: None,
            slot: None,
        }
    }

    fn during(mut self, from: NaiveDate, to: NaiveDate) -> Self {
        (self.from, self.to) = (Some(from.to_string()), Some(to.to_string()));
        self
    }

    fn section(mut self, section: &'static str) -> Self {
        self.section = section;
        self
    }

    fn group(mut self, group: impl Into<String>) -> Self {
        self.group = group.into();
        self.group_label.clone_from(&self.group);
        self
    }

    fn of(mut self, base: Vec<String>) -> Self {
        self.percent = permille(self.ids.len() as i64, base.len() as i64);
        self.base = Some(base);
        self
    }

    fn without(mut self, reason: &'static str, ids: Vec<String>) -> Self {
        if !ids.is_empty() {
            self.left_out.push(LeftOut { reason, label: left_label(reason), ids });
        }
        self
    }

    /// Distinct records that were left out.
    fn left(&self) -> usize {
        self.left_out.iter().flat_map(|l| &l.ids).collect::<HashSet<_>>().len()
    }

    /// Adds the change from the same figure over an earlier period.
    fn against(mut self, earlier: &Self, has_data: bool) -> Self {
        if let (true, Some(now), Some(then), Some(from), Some(to)) =
            (has_data, self.value, earlier.value, &earlier.from, &earlier.to)
            && self.formula == earlier.formula
        {
            self.change = Some(Change {
                from: from.clone(),
                to: to.clone(),
                value: then,
                difference: now - then,
                percent: permille(now - then, then),
                left_out: earlier.left(),
            });
        }
        self
    }
}

/// Tenths of a percent, rounded half away from zero. None when there is nothing to divide by.
fn permille(top: i64, bottom: i64) -> Option<i64> {
    if bottom == 0 {
        return None;
    }
    let (top, bottom) = (i128::from(top) * 1000, i128::from(bottom));
    let sign = if (top < 0) == (bottom < 0) { 1 } else { -1 };
    Some((sign * ((top.abs() * 2 + bottom.abs()) / (bottom.abs() * 2))) as i64)
}

fn left_label(reason: &str) -> &'static str {
    match reason {
        "undated" => "without a date it needs",
        "missing" => "with an amount missing",
        "unknown_start" => "with an unknown start date",
        "no_sale_date" => "without a sale date",
        "no_effective_date" => "without an effective date",
        "sold_later" => "with a sale date still to come",
        _ => "with an unknown Client date",
    }
}

/// The name of a formula in words.
fn formula_name(formula: &str) -> &'static str {
    match formula {
        "customers" => "Customers by status",
        "in_force" => "Policies in force",
        "pending" => "Pending policies",
        "scheduled" => "Scheduled policies",
        "uncovered_clients" => "Clients with no coverage today",
        "scheduled_commission" => "Scheduled commission",
        "run_rate" => "Monthly residual in force",
        "commission" => "Expected commission",
        "residual" => "Expected residual",
        "pipeline" => "Pending commission",
        "started" => "Policies started",
        "ended" => "Policies ended",
        "mix_in_force" => "Mix of policies in force",
        "mix_pending" => "Mix of pending policies",
        "mix_scheduled" => "Mix of scheduled policies",
        "mix_cancelled" => "Mix of cancelled policies",
        "mix_ended" => "Mix of ended policies",
        "entered" => "Entered a status",
        "became" => "Became a Client",
        "direct" => "Lead to Client with no Prospect step",
        "median" => "Middle number of days to Client",
        "policy_retention" => "Policy retention",
        "customer_retention" => "Customer retention",
        "event_cost" => "Event cost",
        "event_policies" => "Policies from events",
        "event_commission" => "Expected commission from events",
        "event_residual" => "Expected residual from events",
        "event_ratio" => "Commission for each dollar of cost",
        "aep_sold" => "Policies sold in the AEP",
        "oep_sold" => "Policies sold in the OEP",
        "sold_state" => "Where the period's policies stand",
        "sold_commission" => "Expected commission of the period's sales",
        "sold_pipeline" => "Pending commission of the period's sales",
        "first_residual" => "Monthly residual at start",
        _ => "",
    }
}

/// How a figure is made, in words the user can check.
fn how(formula: &str) -> &'static str {
    match formula {
        "customers" => "Customers who have this status today.",
        "in_force" => {
            "Policies that started on or before the day and whose last day had not passed. An open end date counts only while the policy is active. In force means covered on the day, whatever the status, so a cancelled policy counts until its last day."
        }
        "pending" => "Policies whose status is Pending today. They are sold but not yet marked approved.",
        "scheduled" => {
            "Policies marked Active whose effective date is still to come. They are approved and start later."
        }
        "uncovered_clients" => {
            "Customers whose status is Client but who have no policy in force today, and none whose coverage is unknown. Nura makes a customer a Client when a policy comes into force, so these got the status by hand or from an import. A pinned status is left out."
        }
        "scheduled_commission" => {
            "The expected commission of every scheduled policy, added up. It moves into Expected commission once the policy starts."
        }
        "run_rate" => "The expected monthly residual of each policy in force on the day, added up.",
        "commission" => {
            "The expected commission of each started policy whose effective date is in the period, added up. A later cancellation does not take it away."
        }
        "residual" => {
            "The expected monthly residual of each policy, once for every month in the period whose first day it was in force."
        }
        "pipeline" => "The expected commission of every pending policy, added up. It is in no other total.",
        "started" => "Started policies whose effective date is in the period.",
        "ended" => "Started policies whose last day is in the period and has passed.",
        "mix_in_force" => {
            "Policies in force on the last day of the period, by group. Shares are of these policies only."
        }
        "mix_pending" => {
            "Policies that are Pending today with a sale date in the period, by group. Shares are of these policies only."
        }
        "mix_scheduled" => {
            "Policies that are Scheduled today with a sale date in the period, by group. Shares are of these policies only."
        }
        "mix_cancelled" => {
            "Policies that are Cancelled today with a last day in the period, by group. Shares are of these policies only."
        }
        "mix_ended" => {
            "Policies that are Ended today with a last day in the period, by group. Shares are of these policies only."
        }
        "entered" => {
            "Customers whose status history shows them entering this status in the period. Each customer counts once."
        }
        "became" => {
            "Of the customers who entered this status in the period, those who became a Client later, up to today."
        }
        "direct" => {
            "Of the customers who went from Lead to Client, those with no Prospect entry between the two."
        }
        "median" => "The middle number of days from entering this status in the period to becoming a Client.",
        "policy_retention" => {
            "Of the policies in force on the first day, the same policies in force on the day after the period ends, or today if that comes first."
        }
        "customer_retention" => {
            "Of the customers with any policy in force on the first day, those with any policy in force on the day after the period ends, or today if that comes first."
        }
        "event_cost" => "The costs recorded on events with a date in the period, added up.",
        "event_policies" => "Policies linked to events with a date in the period. Each policy counts once.",
        "event_commission" => {
            "The expected commission of started policies, counted once under their main event."
        }
        "event_residual" => {
            "The expected monthly residual of policies in force today, counted once under their main event."
        }
        "event_ratio" => "Expected commission for each dollar of recorded cost.",
        "aep_sold" => {
            "Policies sold from October 15 to December 7 that take effect January 1 of the next year, whatever their status now. While the period is open, the comparison is with the year before up to the same day. The year before is counted with its policies as they stand today."
        }
        "oep_sold" => {
            "Policies sold from January 1 to March 31, whatever their status or effective date now. While the period is open, the comparison is with the year before up to the same day. The year before is counted with its policies as they stand today."
        }
        "sold_state" => {
            "The period's policies by where they stand today. Pending is sold but not yet marked approved. Scheduled is approved and starts later. In force is covered today, whatever the status. Cancelled and Ended hold the rest by status, including an active policy whose last day has passed. An active policy without the date it needs is left out of In force. Shares are of the policies sold."
        }
        "sold_commission" => {
            "The expected commission of each of the period's policies that has started or is set to start, added up, including those that start later. A later cancellation does not take it away. Pending policies are in Pending commission instead. The year before is counted with its policies as they stand today."
        }
        "sold_pipeline" => {
            "The expected commission of each of the period's policies that is Pending today, added up. It is in no other total here."
        }
        "first_residual" => {
            "The expected monthly residual of each of the period's policies that has started or is set to start, for the month it starts, added up. The year before is counted with its policies as they stand today."
        }
        _ => "",
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct Report {
    pub from: String,
    pub to: String,
    pub today: String,
    pub calculated_at: u64,
    pub figures: Vec<Figure>,
}

pub fn run(db: &Connection, request: &Request, today: NaiveDate) -> Result<Report> {
    let period = Period::new(&request.from, &request.to, today)?;
    let figures = match request.report {
        Name::Overview => figures::overview(db, period)?,
        Name::Trends => figures::trends(db, period)?,
        Name::Mix => figures::mix(
            db,
            period,
            request.group.unwrap_or(GroupBy::PlanType),
            request.status.unwrap_or(Standing::InForce),
        )?,
        Name::Funnel => funnel::funnel(db, period)?,
        Name::Retention => figures::retention(db, period)?,
        Name::Events => figures::events(db, period)?,
        Name::Aep => enrollment::report(db, enrollment::Season::Aep, period)?,
        Name::Oep => enrollment::report(db, enrollment::Season::Oep, period)?,
    };
    Ok(Report {
        from: period.from.to_string(),
        to: period.to.to_string(),
        today: today.to_string(),
        calculated_at: now(),
        figures,
    })
}

#[tauri::command]
pub async fn report_run(shared: App<'_>, request: Request) -> Result<Report> {
    read(&shared, move |db| run(db, &request, today())).await
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::{
        error::AppError,
        records::{Batch, Row, money},
        row,
        vault::db::memory,
    };

    pub fn d(text: &str) -> NaiveDate {
        parse_date(text).unwrap()
    }

    pub fn put(db: &mut Connection, table: &str, row: Row) -> String {
        let batch = Batch::begin(db, "Add").unwrap();
        let id = batch.create(table, row).unwrap();
        batch.commit(None).unwrap();
        id
    }

    pub fn customer(db: &mut Connection, name: &str) -> String {
        put(db, "customer", row! { "name" => name })
    }

    /// An empty date is none. Amounts are 1000 cents each unless set.
    pub fn policy(db: &mut Connection, customer: &str, status: &str, start: &str, end: &str) -> String {
        let date = |text: &str| (!text.is_empty()).then(|| text.to_owned());
        let id = put(
            db,
            "policy",
            row! {
                "customer_id" => customer, "plan_name" => "Plan", "plan_type" => "Medicare Advantage", "carrier" => "Acme",
                "status" => status, "ever_active" => i64::from(status != "pending"), "commission" => 1000,
                "effective_date" => date(start), "end_date" => date(end),
            },
        );
        put(
            db,
            "policy_residual",
            row! { "policy_id" => id, "from_month" => money::ORIGINAL_MONTH, "amount" => 100 },
        );
        id
    }

    pub fn report(db: &Connection, name: Name, from: &str, to: &str, today: &str) -> Report {
        let request = Request { report: name, from: from.into(), to: to.into(), group: None, status: None };
        run(db, &request, d(today)).unwrap()
    }

    pub fn find<'a>(report: &'a Report, key: &str) -> &'a Figure {
        report.figures.iter().find(|f| f.key == key).unwrap_or_else(|| panic!("{key}"))
    }

    /// Any figure's records, amounts and share must give its value again.
    pub fn reproduces(report: &Report) {
        let mut keys = HashSet::new();
        for f in &report.figures {
            assert!(keys.insert(&f.key), "{} is not unique", f.key);
            assert!(!f.how.is_empty(), "{} has no explanation", f.formula);
            assert!(!f.formula_name.is_empty(), "{} has no name", f.formula);
            let distinct: HashSet<_> = f.ids.iter().collect();
            assert_eq!(distinct.len(), f.ids.len(), "{}", f.key);
            let Some(value) = f.value else { continue };
            match (f.unit, f.amounts.is_empty()) {
                (Unit::Count, true) => assert_eq!(value, f.ids.len() as i64, "{}", f.key),
                (Unit::Cents, false) if f.formula != "event_ratio" => {
                    assert_eq!(value, f.amounts.iter().sum::<i64>(), "{}", f.key);
                    assert_eq!(f.ids.len(), f.amounts.len());
                }
                _ => {}
            }
        }
    }

    #[test]
    fn periods_are_checked() {
        let new = |from, to| Period::new(from, to, d("2026-06-10")).err();
        let bad = |field, reason| Some(AppError::Invalid { field, reason });
        assert_eq!(new("", "2026-01-01"), bad("from", Reason::Format));
        assert_eq!(new("2026-02-01", "2026-01-01"), bad("to", Reason::Order));
        assert_eq!(new("2026-06-11", "2026-07-01"), bad("from", Reason::Future));
        assert_eq!(new("2020-01-01", "2025-01-01"), bad("to", Reason::TooLong));
        assert_eq!(new("2020-01-01", "2024-12-31"), None);
        assert_eq!(Period::new("2026-01-01", "2026-12-31", d("2026-06-10")).unwrap().end, d("2026-06-10"));
    }

    #[test]
    fn percent_rounds_and_needs_a_base() {
        assert_eq!(
            (permille(1, 3), permille(2, 3), permille(-1, 2), permille(5, 0)),
            (Some(333), Some(667), Some(-500), None)
        );
    }

    #[test]
    fn every_report_reproduces_its_figures() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        policy(&mut db, &ann, "active", "2026-01-01", "");
        policy(&mut db, &ann, "active", "", "");
        policy(&mut db, &ann, "pending", "", "");
        policy(&mut db, &ann, "ended", "2025-01-01", "2026-03-01");
        for name in [Name::Overview, Name::Trends, Name::Mix, Name::Funnel, Name::Retention, Name::Events] {
            let report = report(&db, name, "2026-01-01", "2026-12-31", "2026-06-10");
            assert!(!report.figures.is_empty() || name == Name::Events, "{name:?}");
            reproduces(&report);
        }
        for (name, from, to) in
            [(Name::Aep, "2025-10-15", "2025-12-07"), (Name::Oep, "2026-01-01", "2026-03-31")]
        {
            let report = report(&db, name, from, to, "2026-06-10");
            assert!(!report.figures.is_empty() || name == Name::Events, "{name:?}");
            reproduces(&report);
        }
    }
}
