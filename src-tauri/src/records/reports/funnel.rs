//! The status funnel. It uses status history only.

use std::collections::HashMap;

use chrono::{DateTime, Local, NaiveDate};
use rusqlite::Connection;

use super::{super::rows, Figure, Kind, Period, Unit};
use crate::error::Result;

const CLIENT: &str = "client";

struct Step {
    old: String,
    new: String,
    /// The local day. None when the time is unknown.
    day: Option<NaiveDate>,
}

struct Person {
    id: String,
    status: String,
    /// Dated steps first, in order.
    steps: Vec<Step>,
}

impl Person {
    fn has(&self, status: &str) -> bool {
        self.steps.iter().any(|s| s.new == status)
    }

    /// Was in the status at some point, with no date for the start.
    fn unknown_start(&self, status: &str) -> bool {
        self.steps.iter().any(|s| s.new == status && s.day.is_none())
            || !self.has(status) && (self.status == status || self.steps.iter().any(|s| s.old == status))
    }

    fn ever_client(&self) -> bool {
        self.status == CLIENT || self.has(CLIENT)
    }
}

fn load(db: &Connection) -> Result<Vec<Person>> {
    let mut steps: HashMap<String, Vec<Step>> = HashMap::new();
    for row in rows(
        db,
        "SELECT customer_id, old_status, new_status, entered_at FROM status_history
         WHERE deleted_at IS NULL AND old_status IS NOT new_status
         ORDER BY entered_at IS NULL, entered_at, created_at, rowid",
        [],
    )? {
        let text = |field: &str| row[field].as_str().unwrap_or_default().to_owned();
        let day = row["entered_at"]
            .as_i64()
            .and_then(|at| DateTime::from_timestamp(at, 0))
            .map(|at| at.with_timezone(&Local).date_naive());
        steps.entry(text("customer_id")).or_default().push(Step {
            old: text("old_status"),
            new: text("new_status"),
            day,
        });
    }
    let found = rows(
        db,
        "SELECT id, status FROM customer WHERE deleted_at IS NULL ORDER BY name COLLATE NOCASE",
        [],
    )?;
    Ok(found
        .iter()
        .map(|row| {
            let id = row["id"].as_str().unwrap_or_default().to_owned();
            Person {
                steps: steps.remove(&id).unwrap_or_default(),
                status: row["status"].as_str().unwrap_or_default().to_owned(),
                id,
            }
        })
        .collect())
}

/// Tenths of a day.
fn median(mut days: Vec<i64>) -> Option<i64> {
    days.sort_unstable();
    let middle = days.len() / 2;
    match days.len() {
        0 => None,
        n if n % 2 == 1 => Some(days[middle] * 10),
        _ => Some((days[middle - 1] + days[middle]) * 5),
    }
}

pub fn funnel(db: &Connection, period: Period) -> Result<Vec<Figure>> {
    let people = load(db)?;
    let mut out = vec![];
    for (status, name) in
        [("lead", "Lead"), ("prospect", "Prospect"), (CLIENT, "Client"), ("inactive", "Inactive")]
    {
        let (mut entered, mut unknown, mut base) = (vec![], vec![], vec![]);
        let (mut became, mut days, mut direct) = (vec![], vec![], vec![]);
        let (mut no_client_date, mut no_start) = (vec![], vec![]);
        for p in &people {
            let first = p.steps.iter().position(|s| {
                s.new == status && s.day.is_some_and(|day| period.from <= day && day <= period.end)
            });
            let Some(at) = first else {
                if p.unknown_start(status) {
                    unknown.push(p.id.clone());
                    if p.ever_client() {
                        no_start.push(p.id.clone());
                    }
                }
                continue;
            };
            entered.push(p.id.clone());
            if status == CLIENT {
                continue;
            }
            let later =
                (at + 1..p.steps.len()).find(|i| p.steps[*i].new == CLIENT && p.steps[*i].day.is_some());
            match later {
                Some(to) => {
                    base.push(p.id.clone());
                    became.push(p.id.clone());
                    if let (Some(start), Some(end)) = (p.steps[at].day, p.steps[to].day) {
                        days.push((end - start).num_days());
                    }
                    if status == "lead" && !p.steps[at + 1..to].iter().any(|s| s.new == "prospect") {
                        direct.push(p.id.clone());
                    }
                }
                // Was a Client at an unknown time, so the order can't be told.
                None if p.unknown_start(CLIENT) => no_client_date.push(p.id.clone()),
                None => base.push(p.id.clone()),
            }
        }
        out.push(
            Figure::count(
                format!("entered:{status}"),
                format!("Entered {name}"),
                "entered",
                Kind::Customer,
                entered,
            )
            .section("Entered each status")
            .group(status)
            .during(period.from, period.end)
            .without("unknown_start", unknown.clone()),
        );
        if status == CLIENT {
            continue;
        }
        let mut share = Figure::count(
            format!("became:{status}"),
            format!("{name} to Client"),
            "became",
            Kind::Customer,
            became.clone(),
        )
        .section("Later became Client")
        .during(period.from, period.end)
        .of(base.clone())
        .without("unknown_start", unknown)
        .without("unknown_client", no_client_date.clone());
        if base.is_empty() {
            share.value = None;
        }
        out.push(share);
        if status == "lead" {
            out.push(
                Figure::count("direct", "Lead to Client without Prospect", "direct", Kind::Customer, direct)
                    .section("Later became Client")
                    .during(period.from, period.end)
                    .of(became.clone()),
            );
        }
        let mut middle = Figure::count(
            format!("median:{status}"),
            format!("Median time, {name} to Client"),
            "median",
            Kind::Customer,
            became,
        )
        .section("Time to Client")
        .during(period.from, period.end)
        .without("unknown_start", no_start)
        .without("unknown_client", no_client_date);
        middle.unit = Unit::Days;
        middle.amounts = days.iter().map(|d| d * 10).collect();
        middle.value = median(days);
        out.push(middle);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::{
        super::{
            Name, Report,
            tests::{customer, d, find, put, report, reproduces},
        },
        *,
    };
    use crate::{row, vault::db::memory};

    /// Noon on a local day. An empty day is unknown.
    fn step(db: &mut Connection, customer: &str, old: Option<&str>, new: &str, day: &str) {
        let at = (!day.is_empty())
            .then(|| Local.from_local_datetime(&d(day).and_hms_opt(12, 0, 0).unwrap()).unwrap().timestamp());
        put(
            db,
            "status_history",
            row! { "customer_id" => customer, "old_status" => old, "new_status" => new, "entered_at" => at },
        );
        db.execute("UPDATE customer SET status = ?2 WHERE id = ?1", [customer, new]).unwrap();
    }

    fn year(db: &Connection) -> Report {
        let r = report(db, Name::Funnel, "2026-01-01", "2026-12-31", "2026-06-10");
        reproduces(&r);
        r
    }

    #[test]
    fn a_direct_client_is_in_lead_to_client_and_not_in_prospect() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        step(&mut db, &ann, None, "lead", "2026-01-01");
        step(&mut db, &ann, Some("lead"), "client", "2026-01-11");
        let bea = customer(&mut db, "Bea");
        step(&mut db, &bea, None, "lead", "2026-01-01");
        step(&mut db, &bea, Some("lead"), "prospect", "2026-01-02");
        step(&mut db, &bea, Some("prospect"), "client", "2026-01-22");
        let cy = customer(&mut db, "Cy");
        step(&mut db, &cy, None, "lead", "2026-02-01");
        let r = year(&db);
        assert_eq!(find(&r, "entered:lead").ids, [ann.clone(), bea.clone(), cy]);
        assert_eq!(find(&r, "entered:prospect").ids, std::slice::from_ref(&bea));
        assert_eq!(find(&r, "became:lead").ids, [ann.clone(), bea]);
        assert_eq!(find(&r, "became:lead").percent, Some(667));
        assert_eq!(find(&r, "direct").ids, [ann]);
        assert_eq!(
            (find(&r, "median:lead").value, &find(&r, "median:lead").amounts),
            (Some(155), &vec![100, 210])
        );
        assert_eq!(find(&r, "median:prospect").value, Some(200));
    }

    #[test]
    fn unknown_starts_are_left_out_with_a_count() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        step(&mut db, &ann, None, "lead", "");
        step(&mut db, &ann, Some("lead"), "client", "2026-03-01");
        // Only the old status says this one was a lead.
        let bea = customer(&mut db, "Bea");
        step(&mut db, &bea, Some("lead"), "client", "2026-03-01");
        // No history at all.
        let cy = customer(&mut db, "Cy");
        let r = year(&db);
        assert_eq!(find(&r, "entered:lead").left_out[0].ids, [ann.clone(), bea.clone(), cy]);
        assert_eq!(find(&r, "became:lead").value, None);
        let median = find(&r, "median:lead");
        assert_eq!((median.value, &median.left_out[0].ids), (None, &vec![ann, bea]));
        assert_eq!(find(&r, "entered:client").value, Some(2));
    }

    #[test]
    fn a_client_date_that_is_unknown_leaves_the_customer_out_of_the_share() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        step(&mut db, &ann, None, "lead", "2026-01-01");
        step(&mut db, &ann, Some("lead"), "client", "");
        let share = find(&year(&db), "became:lead").clone();
        assert_eq!((share.value, share.left_out[0].reason), (None, "unknown_client"));
        assert_eq!(share.left_out[0].ids, [ann]);
    }

    #[test]
    fn only_entries_in_the_period_count_and_each_customer_once() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        step(&mut db, &ann, None, "lead", "2025-12-31");
        step(&mut db, &ann, Some("lead"), "prospect", "2026-01-01");
        step(&mut db, &ann, Some("prospect"), "lead", "2026-02-01");
        step(&mut db, &ann, Some("lead"), "prospect", "2026-06-10");
        step(&mut db, &ann, Some("prospect"), "prospect", "2026-06-10");
        let r = year(&db);
        assert_eq!((find(&r, "entered:lead").value, find(&r, "entered:prospect").value), (Some(1), Some(1)));
        // An earlier time as a Client is not "later".
        let bea = customer(&mut db, "Bea");
        step(&mut db, &bea, None, "client", "2025-01-01");
        step(&mut db, &bea, Some("client"), "inactive", "2026-01-01");
        let r = year(&db);
        assert_eq!(
            (find(&r, "became:inactive").value, find(&r, "became:inactive").percent),
            (Some(0), Some(0))
        );
    }

    #[test]
    fn median_of_an_even_count_is_halfway() {
        assert_eq!((median(vec![]), median(vec![3, 1, 2]), median(vec![4, 1])), (None, Some(20), Some(25)));
    }
}
