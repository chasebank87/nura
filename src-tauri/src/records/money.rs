//! The one place that totals expected money. Every figure is integer cents and says what it left out.
//!
//! The functions take loaded policies and dates, so they have no clock and no database of their own.

use std::collections::{HashMap, HashSet};

use chrono::{Datelike, Months, NaiveDate};
use rusqlite::Connection;
use serde::Serialize;

use super::{Row, parse_date, rows, today};
use crate::{
    app::{App, read},
    error::Result,
};

/// Review marks on an amount that the user has not confirmed. It counts as missing.
pub const COMMISSION_UNVERIFIED: &str = "commission_unverified";
pub const RESIDUAL_UNVERIFIED: &str = "residual_unverified";

pub const ORIGINAL_MONTH: &str = "0000-00";

/// What the totals need to know about a policy.
#[derive(Debug, Clone, Default)]
pub struct Policy {
    pub id: String,
    pub status: String,
    pub ever_active: bool,
    pub effective: Option<NaiveDate>,
    pub end: Option<NaiveDate>,
    /// None is unknown, which is different from zero.
    pub commission: Option<i64>,
    /// Month and amount, oldest first. `ORIGINAL_MONTH` sorts first.
    pub residuals: Vec<(String, Option<i64>)>,
    /// Estimates for an unknown amount: the plan's, or else the stand-in of the plan type. Totals that use one
    /// say so.
    pub commission_stand_in: Option<i64>,
    pub residual_stand_in: Option<i64>,
}

impl Policy {
    /// Whether coverage is in force on `day`, or None when a date it depends on is missing.
    pub fn in_force(&self, day: NaiveDate) -> Option<bool> {
        if !self.ever_active || self.status == "pending" {
            return Some(false);
        }
        if self.end.is_some_and(|end| end < day) {
            return Some(false);
        }
        match (self.effective, self.end) {
            (None, _) => None,
            (Some(start), _) if day < start => Some(false),
            (Some(_), Some(_)) => Some(true),
            (Some(_), None) => (self.status == "active").then_some(true),
        }
    }

    /// Started, on or before `day`. None when the effective date is missing.
    pub fn started(&self, day: NaiveDate) -> Option<bool> {
        if !self.ever_active || self.status == "pending" {
            return Some(false);
        }
        // A policy that ended before its effective date never started.
        self.effective.map(|start| start <= day && self.end.is_none_or(|end| end >= start))
    }

    /// Started, or active and set to start on a day still to come. None when the effective date is missing.
    pub fn starts(&self) -> Option<bool> {
        self.started(self.effective.unwrap_or(NaiveDate::MAX))
    }

    pub fn residual_in(&self, day: NaiveDate) -> Option<i64> {
        let month = day.format("%Y-%m").to_string();
        self.residuals.iter().rev().find(|(from, _)| *from <= month).and_then(|(_, amount)| *amount)
    }

    /// The commission, or its estimate. True when it is an estimate.
    pub fn commission_or_estimate(&self) -> (Option<i64>, bool) {
        match self.commission {
            Some(cents) => (Some(cents), false),
            None => (self.commission_stand_in, self.commission_stand_in.is_some()),
        }
    }

    /// The residual of a month, or its estimate. True when it is an estimate.
    pub fn residual_or_estimate(&self, day: NaiveDate) -> (Option<i64>, bool) {
        match self.residual_in(day) {
            Some(cents) => (Some(cents), false),
            None => (self.residual_stand_in, self.residual_stand_in.is_some()),
        }
    }

    /// The word the interface shows: the status, except that a future active policy is scheduled.
    pub fn state(&self, day: NaiveDate) -> &'static str {
        match (self.status.as_str(), self.effective) {
            ("active", Some(start)) if start > day => "scheduled",
            ("active", _) => "active",
            ("cancelled", _) => "cancelled",
            ("ended", _) => "ended",
            _ => "pending",
        }
    }
}

/// A figure with the facts its label must state. `missing` policies belong in the figure but have no amount.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Total {
    pub formula: &'static str,
    pub from: Option<String>,
    pub to: Option<String>,
    pub statuses: &'static [&'static str],
    pub cents: i64,
    pub undated: usize,
    pub missing: usize,
    pub policy_ids: Vec<String>,
    pub undated_ids: Vec<String>,
    pub missing_ids: Vec<String>,
    /// Policies whose amount in `cents` is a stand-in, not their own.
    pub estimated: usize,
    pub estimated_ids: Vec<String>,
}

impl Total {
    fn new(
        formula: &'static str,
        statuses: &'static [&'static str],
        from: Option<NaiveDate>,
        to: Option<NaiveDate>,
    ) -> Self {
        let text = |d: Option<NaiveDate>| d.map(|d| d.to_string());
        Self {
            formula,
            from: text(from),
            to: text(to),
            statuses,
            cents: 0,
            undated: 0,
            missing: 0,
            policy_ids: vec![],
            undated_ids: vec![],
            missing_ids: vec![],
            estimated: 0,
            estimated_ids: vec![],
        }
    }

    fn add_maybe_estimated(&mut self, policy: &Policy, (amount, estimated): (Option<i64>, bool)) {
        self.add(policy, amount);
        // A policy's months come one after another, so its ID is last when it was counted already.
        if estimated && self.estimated_ids.last() != Some(&policy.id) {
            self.estimated_ids.push(policy.id.clone());
            self.estimated += 1;
        }
    }

    fn undated(&mut self, policy: &Policy) {
        if self.undated_ids.last() != Some(&policy.id) {
            self.undated_ids.push(policy.id.clone());
            self.undated += 1;
        }
    }

    fn add(&mut self, policy: &Policy, amount: Option<i64>) {
        match amount {
            Some(cents) => {
                self.cents = self.cents.saturating_add(cents);
                if self.policy_ids.last() != Some(&policy.id) {
                    self.policy_ids.push(policy.id.clone());
                }
            }
            None if self.missing_ids.last() != Some(&policy.id) => {
                self.missing_ids.push(policy.id.clone());
                self.missing += 1;
            }
            None => {}
        }
    }
}

const STARTED: &[&str] = &["active", "cancelled", "ended"];

/// Policies in force on one day. The cents are their monthly residual in that month.
/// A policy with no amount is in `missing_ids` and is still in force.
pub fn in_force(policies: &[Policy], day: NaiveDate) -> Total {
    let mut total = Total::new("in_force", STARTED, Some(day), Some(day));
    for p in policies {
        match p.in_force(day) {
            None => total.undated(p),
            Some(true) => total.add_maybe_estimated(p, p.residual_or_estimate(day)),
            Some(false) => {}
        }
    }
    total
}

pub fn run_rate(policies: &[Policy], today: NaiveDate) -> Total {
    Total { formula: "run_rate", ..in_force(policies, today) }
}

/// Commission of policies whose effective date is in the period and has come.
pub fn commission(policies: &[Policy], from: NaiveDate, to: NaiveDate, today: NaiveDate) -> Total {
    let mut total = Total::new("commission", STARTED, Some(from), Some(to));
    for p in policies {
        match (p.started(today), p.effective) {
            (None, _) => total.undated(p),
            (Some(true), Some(start)) if from <= start && start <= to => {
                total.add_maybe_estimated(p, p.commission_or_estimate());
            }
            _ => {}
        }
    }
    total
}

/// The monthly amount once for each month in the period whose first day the policy is in force.
pub fn residual(policies: &[Policy], from: NaiveDate, to: NaiveDate) -> Total {
    let mut total = Total::new("residual", STARTED, Some(from), Some(to));
    let days = month_starts(from, to);
    for p in policies {
        for &day in &days {
            match p.in_force(day) {
                None => total.undated(p),
                Some(true) => total.add_maybe_estimated(p, p.residual_or_estimate(day)),
                Some(false) => {}
            }
        }
    }
    total
}

/// Policies whose effective date is in the period and has come. A count, so it has no cents.
pub fn started(policies: &[Policy], from: NaiveDate, to: NaiveDate, today: NaiveDate) -> Total {
    let mut total = Total::new("started", STARTED, Some(from), Some(to));
    for p in policies {
        match (p.started(today), p.effective) {
            (None, _) => total.undated(p),
            (Some(true), Some(start)) if from <= start && start <= to => total.add(p, Some(0)),
            _ => {}
        }
    }
    total
}

/// Started policies whose last day is in the period and has passed. A count, so it has no cents.
pub fn ended(policies: &[Policy], from: NaiveDate, to: NaiveDate, today: NaiveDate) -> Total {
    let mut total = Total::new("ended", STARTED, Some(from), Some(to));
    for p in policies {
        let in_period = p.end.is_some_and(|end| from <= end && end <= to && end < today);
        let no_end = p.end.is_none() && p.status != "active";
        match p.started(today) {
            None if in_period || no_end => total.undated(p),
            Some(true) if in_period => total.add(p, Some(0)),
            Some(true) if no_end => total.undated(p),
            _ => {}
        }
    }
    total
}

/// Commission of policies that have started or are set to start, whenever that is. Unlike `commission`, a
/// policy that starts next year counts now. A later cancellation does not take it away.
pub fn sold_commission(policies: &[Policy]) -> Total {
    let mut total = Total::new("sold_commission", STARTED, None, None);
    for p in policies {
        match p.starts() {
            None => total.undated(p),
            Some(true) => total.add_maybe_estimated(p, p.commission_or_estimate()),
            Some(false) => {}
        }
    }
    total
}

/// The monthly residual of each policy that has started or is set to start, in the month it starts.
pub fn first_residual(policies: &[Policy]) -> Total {
    let mut total = Total::new("first_residual", STARTED, None, None);
    for p in policies {
        match (p.starts(), p.effective) {
            (Some(true), Some(start)) => total.add_maybe_estimated(p, p.residual_or_estimate(start)),
            (Some(false), _) => {}
            _ => total.undated(p),
        }
    }
    total
}

/// Commission of scheduled policies: active, with an effective date after `today`. `commission` counts them
/// once they start.
pub fn scheduled(policies: &[Policy], today: NaiveDate) -> Total {
    let mut total = Total::new("scheduled", &["active"], None, None);
    for p in policies.iter().filter(|p| p.state(today) == "scheduled") {
        total.add_maybe_estimated(p, p.commission_or_estimate());
    }
    total
}

/// Commission of pending policies. It is in no other total.
pub fn pipeline(policies: &[Policy]) -> Total {
    let mut total = Total::new("pipeline", &["pending"], None, None);
    for p in policies.iter().filter(|p| p.status == "pending") {
        if p.effective.is_none() {
            total.undated(p);
        }
        total.add_maybe_estimated(p, p.commission_or_estimate());
    }
    total
}

/// The first day of each month that falls in the period.
pub fn month_starts(from: NaiveDate, to: NaiveDate) -> Vec<NaiveDate> {
    let mut day = from.with_day(1).unwrap_or(from);
    let mut out = vec![];
    while day <= to {
        if day >= from {
            out.push(day);
        }
        let Some(next) = day.checked_add_months(Months::new(1)) else { break };
        day = next;
    }
    out
}

/// Every live policy, in a fixed order.
pub fn load(db: &Connection) -> Result<Vec<Policy>> {
    let mut residuals: HashMap<String, Vec<(String, Option<i64>)>> = HashMap::new();
    for row in rows(
        db,
        "SELECT policy_id, from_month, amount FROM policy_residual WHERE deleted_at IS NULL
         ORDER BY policy_id, from_month",
        [],
    )? {
        residuals
            .entry(text(&row, "policy_id"))
            .or_default()
            .push((text(&row, "from_month"), row["amount"].as_i64()));
    }
    // A plan's amount that nobody confirmed is no estimate either. A linked policy finds its type through the
    // plan, so a renamed type keeps its stand-ins; one without a plan only has the type's name.
    let found = rows(
        db,
        "SELECT p.id, p.status, p.ever_active, p.effective_date, p.end_date, p.commission, p.review,
            CASE WHEN pl.review LIKE '%default_commission_unverified%' OR pl.default_commission < 0 THEN NULL
                ELSE pl.default_commission END AS plan_commission,
            CASE WHEN pl.review LIKE '%default_residual_unverified%' OR pl.default_residual < 0 THEN NULL
                ELSE pl.default_residual END AS plan_residual,
            t.stand_in_commission, t.stand_in_residual
         FROM policy p
         LEFT JOIN plan pl ON pl.id = p.plan_id AND pl.deleted_at IS NULL
         LEFT JOIN plan_type t ON t.deleted_at IS NULL
            AND (t.id = pl.plan_type_id OR (pl.id IS NULL AND t.name = p.plan_type))
         WHERE p.deleted_at IS NULL ORDER BY p.id",
        [],
    )?;
    Ok(found
        .iter()
        .map(|row| {
            let id = text(row, "id");
            let date = |field: &str| row[field].as_str().and_then(parse_date);
            let marks = review(row);
            // An amount of its own that nobody confirmed stays missing, so the user is led to confirm it.
            let unsure = |mark: &str| marks.iter().any(|m| m == mark);
            let stand_in = |mark: &str, plan: &str, kind: &str| {
                (!unsure(mark)).then(|| row[plan].as_i64().or(row[kind].as_i64())).flatten()
            };
            let mut own = residuals.remove(&id).unwrap_or_default();
            if marks.iter().any(|m| m == RESIDUAL_UNVERIFIED) {
                own.retain(|(month, _)| month != ORIGINAL_MONTH);
            }
            Policy {
                id,
                status: text(row, "status"),
                ever_active: row["ever_active"] == 1,
                effective: date("effective_date"),
                end: date("end_date"),
                commission: row["commission"]
                    .as_i64()
                    .filter(|_| !marks.iter().any(|m| m == COMMISSION_UNVERIFIED)),
                residuals: own,
                commission_stand_in: stand_in(
                    COMMISSION_UNVERIFIED,
                    "plan_commission",
                    "stand_in_commission",
                ),
                residual_stand_in: stand_in(RESIDUAL_UNVERIFIED, "plan_residual", "stand_in_residual"),
            }
        })
        .collect())
}

/// The given policies only.
pub fn load_only(db: &Connection, ids: &[String]) -> Result<Vec<Policy>> {
    let wanted: HashSet<&String> = ids.iter().collect();
    Ok(load(db)?.into_iter().filter(|p| wanted.contains(&p.id)).collect())
}

pub fn review(row: &Row) -> Vec<String> {
    row["review"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default()
}

fn text(row: &Row, field: &str) -> String {
    row[field].as_str().unwrap_or_default().to_owned()
}

#[derive(Serialize)]
pub struct Totals {
    in_force: usize,
    commission: Total,
    residual: Total,
    run_rate: Total,
    pipeline: Total,
}

pub fn totals(policies: &[Policy], today: NaiveDate) -> Totals {
    let start = today.with_ordinal(1).unwrap_or(today);
    let run_rate = run_rate(policies, today);
    Totals {
        in_force: run_rate.policy_ids.len() + run_rate.missing,
        commission: commission(policies, start, today, today),
        residual: residual(policies, start, today),
        run_rate,
        pipeline: pipeline(policies),
    }
}

/// Totals of a filtered set of policies, for this year to date.
#[tauri::command]
pub async fn policy_totals(shared: App<'_>, ids: Vec<String>) -> Result<Totals> {
    read(&shared, move |db| Ok(totals(&load_only(db, &ids)?, today()))).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> NaiveDate {
        parse_date(text).unwrap()
    }

    fn policy(status: &str, start: &str, end: &str) -> Policy {
        Policy {
            id: format!("{status}{start}{end}"),
            status: status.into(),
            ever_active: status != "pending",
            effective: parse_date(start),
            end: parse_date(end),
            commission: Some(1000),
            residuals: vec![(ORIGINAL_MONTH.into(), Some(1000))],
            commission_stand_in: None,
            residual_stand_in: None,
        }
    }

    #[test]
    fn a_stand_in_fills_an_unknown_amount_and_is_counted_as_an_estimate() {
        let day = d("2026-06-10");
        let mut guessed = policy("active", "2026-03-01", "");
        guessed.commission = None;
        guessed.residuals = vec![(ORIGINAL_MONTH.into(), None)];
        guessed.commission_stand_in = Some(500);
        guessed.residual_stand_in = Some(30);
        let mut own = policy("active", "2026-02-01", "");
        own.commission_stand_in = Some(9);
        own.residual_stand_in = Some(9);
        let all = [guessed.clone(), own];
        let c = commission(&all, d("2026-01-01"), day, day);
        assert_eq!((c.cents, c.missing, c.estimated_ids.clone()), (1500, 0, vec![guessed.id.clone()]));
        let r = residual(&all, d("2026-04-01"), d("2026-06-30"));
        assert_eq!((r.cents, r.estimated), (3 * 1000 + 3 * 30, 1), "an estimated policy counts once");
        assert_eq!(run_rate(&all, day).estimated_ids, [guessed.id.clone()]);
        guessed.commission_stand_in = None;
        let c = commission(&[guessed], d("2026-01-01"), day, day);
        assert_eq!((c.cents, c.missing, c.estimated), (0, 1, 0), "without a stand-in it stays missing");
    }

    #[test]
    fn in_force_by_status_and_date() {
        let today = "2026-06-10";
        let cases = [
            ("active", "2026-01-01", "", Some(true)),
            ("active", "2026-06-10", "", Some(true)),
            ("active", "2026-06-11", "", Some(false)),
            ("active", "2026-01-01", "2026-06-10", Some(true)),
            ("active", "2026-01-01", "2026-06-09", Some(false)),
            ("active", "", "", None),
            ("cancelled", "2026-01-01", "2026-06-10", Some(true)),
            ("cancelled", "2026-01-01", "2026-06-09", Some(false)),
            ("cancelled", "2026-01-01", "", None),
            ("ended", "2026-01-01", "", None),
            ("ended", "", "2026-01-01", Some(false)),
            ("pending", "2026-01-01", "", Some(false)),
        ];
        for (status, start, end, expected) in cases {
            assert_eq!(policy(status, start, end).in_force(d(today)), expected, "{status} {start} {end}");
        }
        let last = policy("ended", "2026-01-01", "2026-06-10");
        assert_eq!(last.in_force(d("2026-06-11")), Some(false), "not the day after the last day");
    }

    #[test]
    fn never_started_is_never_in_force_or_in_commission() {
        let mut p = policy("cancelled", "2026-01-01", "");
        p.ever_active = false;
        assert_eq!(p.in_force(d("2026-06-10")), Some(false));
        let t = commission(&[p], d("2026-01-01"), d("2026-12-31"), d("2026-06-10"));
        assert_eq!((t.cents, t.undated, t.missing), (0, 0, 0));
    }

    #[test]
    fn commission_counts_started_policies_only() {
        let today = d("2026-06-10");
        let mut unknown = policy("active", "2026-03-01", "");
        unknown.commission = None;
        let all = [
            policy("active", "2026-01-01", ""),
            policy("cancelled", "2026-02-01", "2026-03-01"),
            policy("active", "2025-12-31", ""),
            policy("active", "2026-06-11", ""),
            policy("active", "2026-06-10", "2026-06-30"),
            policy("pending", "2026-01-01", ""),
            policy("active", "", ""),
            unknown.clone(),
        ];
        let t = commission(&all, d("2026-01-01"), today, today);
        assert_eq!((t.cents, t.undated, t.missing), (3000, 1, 1));
        assert_eq!(t.missing_ids, [unknown.id]);
        assert_eq!((t.from.as_deref(), t.to.as_deref()), (Some("2026-01-01"), Some("2026-06-10")));
        let whole_year = commission(&all, d("2026-01-01"), d("2026-12-31"), today);
        assert_eq!(whole_year.cents, 3000, "a policy that has not started is not counted ahead");
        let p = pipeline(&all);
        assert_eq!((p.cents, p.policy_ids.len()), (1000, 1));
    }

    #[test]
    fn zero_is_an_amount_and_null_is_missing() {
        let mut zero = policy("active", "2026-01-01", "");
        zero.commission = Some(0);
        let t = commission(&[zero], d("2026-01-01"), d("2026-12-31"), d("2026-12-31"));
        assert_eq!((t.cents, t.missing, t.policy_ids.len()), (0, 0, 1));
    }

    #[test]
    fn residual_counts_first_days() {
        let months = |p: &Policy, from, to| residual(std::slice::from_ref(p), d(from), d(to)).cents / 1000;
        let mid = policy("active", "2026-03-15", "");
        assert_eq!(months(&mid, "2026-03-01", "2026-03-31"), 0);
        assert_eq!(months(&mid, "2026-04-01", "2026-04-30"), 1);
        let first = policy("ended", "2026-01-01", "2026-06-01");
        assert_eq!(months(&first, "2026-06-01", "2026-06-30"), 1);
        assert_eq!(months(&first, "2026-07-01", "2026-07-31"), 0);
        assert_eq!(months(&first, "2026-01-01", "2026-12-31"), 6);
        assert_eq!(months(&first, "2026-01-02", "2026-03-31"), 2, "a partial month has no first day");
    }

    #[test]
    fn residual_uses_the_amount_of_each_month() {
        let mut p = policy("active", "2026-01-01", "");
        p.residuals.push(("2027-01".into(), Some(1200)));
        assert_eq!(p.residual_in(d("2026-12-31")), Some(1000));
        assert_eq!(p.residual_in(d("2027-01-01")), Some(1200));
        assert_eq!(residual(&[p.clone()], d("2026-12-01"), d("2027-01-31")).cents, 2200);
        p.residuals.push(("2027-02".into(), None));
        let t = residual(&[p], d("2027-01-01"), d("2027-03-31"));
        assert_eq!((t.cents, t.missing), (1200, 1), "a policy is counted missing once");
    }

    #[test]
    fn run_rate_is_in_force_today_with_gaps_counted() {
        let mut unknown = policy("active", "2026-01-01", "");
        unknown.residuals.clear();
        let all = [
            policy("active", "2026-01-02", ""),
            policy("active", "2026-06-10", "2026-06-10"),
            policy("active", "2026-07-01", ""),
            policy("cancelled", "2026-01-01", ""),
            unknown,
        ];
        let t = run_rate(&all, d("2026-06-10"));
        assert_eq!((t.cents, t.policy_ids.len(), t.undated, t.missing), (2000, 2, 1, 1));
        assert_eq!(totals(&all, d("2026-06-10")).in_force, 3);
    }

    #[test]
    fn started_and_ended_count_each_policy_once_and_name_what_is_undated() {
        let today = d("2026-06-10");
        let all = [
            policy("active", "2026-06-01", ""),
            policy("ended", "2026-01-01", "2026-06-09"),
            policy("active", "2026-01-02", "2026-06-10"),
            policy("ended", "2026-01-03", ""),
            policy("ended", "", "2026-06-02"),
            policy("ended", "", "2026-05-02"),
            policy("pending", "2026-06-02", ""),
            policy("cancelled", "2026-06-09", "2026-06-01"),
        ];
        let t = started(&all, d("2026-06-01"), today, today);
        assert_eq!((t.policy_ids.len(), t.undated), (1, 2));
        let t = ended(&all, d("2026-06-01"), today, today);
        assert_eq!((&t.policy_ids, t.undated), (&vec![all[1].id.clone()], 2), "a last day today is not over");
        assert_eq!(ended(&all, d("2026-06-01"), today, d("2026-06-11")).policy_ids.len(), 2);
    }

    #[test]
    fn a_policy_set_to_start_counts_before_its_effective_date() {
        let mut scheduled = policy("active", "2027-01-01", "");
        scheduled.residuals.push(("2027-02".into(), Some(1300)));
        let mut cancelled_first = policy("cancelled", "2027-01-01", "2026-12-20");
        cancelled_first.ever_active = true;
        let mut never = policy("cancelled", "2027-01-01", "");
        never.ever_active = false;
        let mut guessed = policy("active", "2027-01-01", "");
        guessed.id = "guessed".into();
        (guessed.commission, guessed.residuals) = (None, vec![]);
        (guessed.commission_stand_in, guessed.residual_stand_in) = (Some(400), Some(40));
        let all = [
            scheduled.clone(),
            policy("ended", "2025-01-01", "2025-06-30"),
            cancelled_first,
            never,
            policy("pending", "2027-01-01", ""),
            guessed.clone(),
        ];
        assert_eq!(scheduled.starts(), Some(true));
        assert_eq!(policy("active", "", "").starts(), None);
        let today = d("2026-12-06");
        assert_eq!(commission(&all, d("2027-01-01"), d("2027-01-31"), today).cents, 0, "commission waits");
        let c = sold_commission(&all);
        assert_eq!(
            (c.cents, c.policy_ids.len(), c.estimated_ids.clone()),
            (2400, 3, vec![guessed.id.clone()])
        );
        let r = first_residual(&all);
        assert_eq!((r.cents, r.policy_ids.len(), r.estimated), (2040, 3, 1), "the amount of the first month");
        let mut undated = policy("active", "", "");
        undated.id = "undated".into();
        assert_eq!(first_residual(&[undated.clone()]).undated_ids, [undated.id.clone()]);
        assert_eq!(sold_commission(&[undated]).undated, 1);
    }

    #[test]
    fn scheduled_commission_waits_for_the_start_and_leaves_pending_out() {
        let today = d("2026-12-06");
        let later = policy("active", "2027-01-01", "");
        let all = [later.clone(), policy("active", "2026-12-06", ""), policy("pending", "2027-01-01", "")];
        let t = scheduled(&all, today);
        assert_eq!((t.cents, t.policy_ids.clone()), (1000, vec![later.id]));
        assert_eq!(scheduled(&all, d("2027-01-01")).cents, 0, "it has started");
    }

    #[test]
    fn scheduled_is_shown_until_the_effective_date() {
        let p = policy("active", "2026-07-01", "");
        assert_eq!(p.state(d("2026-06-30")), "scheduled");
        assert_eq!(p.state(d("2026-07-01")), "active");
    }

    #[test]
    fn totals_cover_every_filtered_policy() {
        let all: Vec<Policy> = (0..250)
            .map(|i| Policy { id: format!("{i:03}"), ..policy("active", "2026-01-01", "") })
            .collect();
        let t = totals(&all, d("2026-06-10"));
        assert_eq!((t.in_force, t.commission.cents, t.residual.cents), (250, 250_000, 1_500_000));
    }
}
