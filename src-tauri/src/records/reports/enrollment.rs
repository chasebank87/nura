//! The enrollment periods, one year at a time: the Annual Enrollment Period (AEP) and the Medicare Advantage
//! Open Enrollment Period (OEP). A period holds the policies sold in its window, including those that start later.

use std::collections::{BTreeMap, HashMap};

use chrono::{Datelike, Days, Months, NaiveDate};
use rusqlite::Connection;

use super::{
    super::{
        Row,
        money::{self, Policy},
        parse_date, rows,
    },
    Figure, Kind, Period,
    figures::{cents, counted},
};
use crate::error::{Reason, Result, invalid};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Season {
    Aep,
    Oep,
}

/// Where one policy falls.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Place {
    In(i32),
    /// It may belong to the year, but a date the rule needs is missing.
    LeftOut(i32, &'static str),
    Out,
}

impl Season {
    pub fn name(self) -> &'static str {
        match self {
            Self::Aep => "AEP",
            Self::Oep => "OEP",
        }
    }

    pub fn formula(self) -> &'static str {
        match self {
            Self::Aep => "aep_sold",
            Self::Oep => "oep_sold",
        }
    }

    /// The first and last day of sales in `year`.
    pub fn window(self, year: i32) -> Option<(NaiveDate, NaiveDate)> {
        let day = |month, day| NaiveDate::from_ymd_opt(year, month, day);
        match self {
            Self::Aep => Some((day(10, 15)?, day(12, 7)?)),
            Self::Oep => Some((day(1, 1)?, day(3, 31)?)),
        }
    }

    fn holds(self, sale: NaiveDate) -> bool {
        self.window(sale.year()).is_some_and(|(from, to)| from <= sale && sale <= to)
    }

    /// AEP: sold in the window and effective January 1 of the next year. OEP: sold in the window; each one
    /// starts the first of the next month. Without a sale date, a policy that starts when the period's sales
    /// start is left out, so the user can add the date.
    fn place(self, sale: Option<NaiveDate>, start: Option<NaiveDate>) -> Place {
        let first = |d: NaiveDate| d.day() == 1;
        match (self, sale, start) {
            (Self::Aep, Some(sale), start) if self.holds(sale) => match start {
                None => Place::LeftOut(sale.year(), "no_effective_date"),
                Some(start) if first(start) && start.month() == 1 && start.year() == sale.year() + 1 => {
                    Place::In(sale.year())
                }
                Some(_) => Place::Out,
            },
            (Self::Oep, Some(sale), _) if self.holds(sale) => Place::In(sale.year()),
            (Self::Aep, None, Some(start)) if first(start) && start.month() == 1 => {
                Place::LeftOut(start.year() - 1, "no_sale_date")
            }
            (Self::Oep, None, Some(start)) if first(start) && (2..=4).contains(&start.month()) => {
                Place::LeftOut(start.year(), "no_sale_date")
            }
            _ => Place::Out,
        }
    }

    /// The first day a policy of this year can be in force.
    fn first_start(self, year: i32) -> Option<NaiveDate> {
        match self {
            Self::Aep => NaiveDate::from_ymd_opt(year + 1, 1, 1),
            Self::Oep => NaiveDate::from_ymd_opt(year, 2, 1),
        }
    }
}

/// The policies of one year, with when each was sold, and those left out by reason.
#[derive(Default, Clone)]
struct Year {
    sold: Vec<(Policy, NaiveDate)>,
    /// By reason, with the sale date when there is one.
    left_out: BTreeMap<&'static str, Vec<(String, Option<NaiveDate>)>>,
}

impl Year {
    fn policies(&self) -> Vec<Policy> {
        self.sold.iter().map(|(p, _)| p.clone()).collect()
    }

    fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.sold.iter().map(|(p, _)| p.id.clone()).collect();
        ids.sort();
        ids
    }

    /// Sold up to and including `day` only. A left-out policy without a sale date can't be placed by day, so
    /// it stays.
    fn until(&self, day: NaiveDate) -> Self {
        let left_out = self
            .left_out
            .iter()
            .map(|(reason, all)| {
                (
                    *reason,
                    all.iter().filter(|(_, sale)| sale.is_none_or(|sale| sale <= day)).cloned().collect(),
                )
            })
            .collect();
        Self { sold: self.sold.iter().filter(|(_, sale)| *sale <= day).cloned().collect(), left_out }
    }

    fn has_data(&self) -> bool {
        !self.sold.is_empty() || self.left_out.values().any(|ids| !ids.is_empty())
    }

    /// A sale dated after today is not in a figure that ends today. It is listed instead.
    fn sold_by(&mut self, today: NaiveDate) {
        let (later, by): (Vec<_>, Vec<_>) = self.sold.drain(..).partition(|(_, sale)| *sale > today);
        self.sold = by;
        if !later.is_empty() {
            let ids = later.into_iter().map(|(p, sale)| (p.id, Some(sale)));
            self.left_out.entry("sold_later").or_default().extend(ids);
        }
    }
}

fn text(row: &Row, field: &str) -> String {
    row[field].as_str().unwrap_or_default().to_owned()
}

/// The same day a year earlier. February 29 becomes February 28.
fn year_before(day: NaiveDate) -> Option<NaiveDate> {
    day.checked_sub_months(Months::new(12))
}

pub fn report(db: &Connection, season: Season, period: Period) -> Result<Vec<Figure>> {
    let Period { today, .. } = period;
    let year = period.from.year();
    let Some((from, to)) = season.window(year) else { return invalid("from", Reason::Format) };
    if (period.from, period.to) != (from, to) {
        return invalid("from", Reason::Format);
    }
    let policies = money::load(db)?;
    let details: HashMap<String, Row> =
        rows(db, "SELECT id, sale_date, carrier, plan_type FROM policy WHERE deleted_at IS NULL", [])?
            .into_iter()
            .map(|r| (text(&r, "id"), r))
            .collect();
    let mut years: BTreeMap<i32, Year> = BTreeMap::new();
    for p in &policies {
        let Some(row) = details.get(&p.id) else { continue };
        let sale = row["sale_date"].as_str().and_then(parse_date);
        match season.place(sale, p.effective) {
            Place::In(y) => years.entry(y).or_default().sold.push((p.clone(), sale.unwrap_or(from))),
            Place::LeftOut(y, reason) => {
                years.entry(y).or_default().left_out.entry(reason).or_default().push((p.id.clone(), sale));
            }
            Place::Out => {}
        }
    }
    // A window that has not opened has nothing to show, even when a mistyped date points at it.
    years.retain(|&y, _| season.window(y).is_some_and(|(start, _)| start <= today));
    years.values_mut().for_each(|y| y.sold_by(today));
    let chosen = years.remove(&year).unwrap_or_default();
    let end = to.min(today);
    let before = years.get(&(year - 1)).cloned();
    let earlier_window = season.window(year - 1);
    // While the window is open, last year's figure stops at the same day.
    let earlier_end = year_before(end);
    let earlier = before.as_ref().zip(earlier_end).map(|(y, day)| y.until(day));

    let name = season.name();
    let mut out = vec![];
    let sold = |y: &Year, key: String, label: String, start: NaiveDate, last: NaiveDate| -> Figure {
        let mut figure =
            Figure::count(key, label, season.formula(), Kind::Policy, y.ids()).during(start, last);
        for (reason, all) in &y.left_out {
            figure = figure.without(reason, all.iter().map(|(id, _)| id.clone()).collect());
        }
        figure.measure = "sold";
        figure
    };
    let commission = |y: &Year, key: String, label: String| {
        let set = y.policies();
        let mut figure =
            cents(key, label, "sold_commission", &money::sold_commission(&set), &set, money::sold_commission);
        figure.measure = "sold_commission";
        figure
    };
    let first_month = |y: &Year, key: String, label: String| {
        let set = y.policies();
        let mut figure =
            cents(key, label, "first_residual", &money::first_residual(&set), &set, money::first_residual);
        figure.measure = "first_residual";
        figure
    };
    // Last year counts as having data when its whole window had sales, even if none came by the same day.
    let had_sales = before.as_ref().is_some_and(|y| !y.sold.is_empty());
    let compare =
        |figure: Figure, then: &dyn Fn(&Year) -> Figure| match (&earlier, earlier_window, earlier_end) {
            (Some(y), Some((start, _)), Some(last)) => {
                let has_data = had_sales;
                figure.against(&then(y).during(start, last), has_data)
            }
            _ => figure,
        };

    // The chosen year.
    out.push(
        compare(sold(&chosen, "sold".into(), "Policies sold".into(), from, end), &|y| {
            sold(y, String::new(), String::new(), from, end)
        })
        .section("Sales"),
    );
    out.push(
        compare(commission(&chosen, "sold_commission".into(), "Expected commission".into()), &|y| {
            commission(y, String::new(), String::new())
        })
        .during(from, end)
        .section("Sales"),
    );
    let set = chosen.policies();
    let mut waiting = cents(
        "sold_pipeline",
        "Pending commission",
        "sold_pipeline",
        &money::pipeline(&set),
        &set,
        money::pipeline,
    );
    // A pending policy without an effective date still counts.
    waiting.left_out.retain(|l| l.reason != "undated");
    out.push(waiting.during(from, end).section("Sales"));
    out.push(
        compare(first_month(&chosen, "first_residual".into(), "Monthly residual at start".into()), &|y| {
            first_month(y, String::new(), String::new())
        })
        .during(from, end)
        .section("Sales"),
    );
    if season.first_start(year).is_some_and(|day| day <= today) {
        out.push(
            counted("in_force", "In force today", "in_force", &money::in_force(&set, today))
                .during(today, today)
                .section("Sales"),
        );
    }

    // Where the chosen year's policies stand today.
    let all = chosen.ids();
    // Each policy in one place: not started, covered today, or the rest by status. An active policy whose
    // coverage today is unknown is in none, and is listed as left out of In force.
    let stands = |p: &Policy| match (p.state(today), p.in_force(today)) {
        ("pending", _) => Some("pending"),
        ("scheduled", _) => Some("scheduled"),
        (_, Some(true)) => Some("in_force"),
        ("cancelled", _) => Some("cancelled"),
        ("active", None) => None,
        _ => Some("ended"),
    };
    let mut unknown: Vec<String> =
        chosen.sold.iter().filter(|(p, _)| stands(p).is_none()).map(|(p, _)| p.id.clone()).collect();
    unknown.sort();
    for (state, label) in [
        ("pending", "Pending"),
        ("scheduled", "Scheduled"),
        ("in_force", "In force"),
        ("cancelled", "Cancelled"),
        ("ended", "Ended"),
    ] {
        let mut ids: Vec<String> =
            chosen.sold.iter().filter(|(p, _)| stands(p) == Some(state)).map(|(p, _)| p.id.clone()).collect();
        ids.sort();
        let mut figure = Figure::count(format!("state:{state}"), label, "sold_state", Kind::Policy, ids)
            .section("Where they stand today")
            .group(state)
            .during(today, today)
            .of(all.clone());
        if state == "in_force" {
            figure = figure.without("undated", unknown.clone());
        }
        out.push(figure);
    }

    // Every year, newest first. The chosen year and the latest window that has opened are always there.
    let latest = if season.window(today.year()).is_some_and(|(start, _)| start <= today) {
        today.year()
    } else {
        today.year() - 1
    };
    years.entry(latest).or_default();
    years.insert(year, chosen.clone());
    for (&y, data) in years.iter().rev() {
        if y != year && y != latest && !data.has_data() {
            continue;
        }
        let Some((start, last)) = season.window(y) else { continue };
        let label = format!("{name} {y}");
        let mut row = [
            sold(data, format!("sold:{y}"), format!("Policies sold, {label}"), start, last.min(today)),
            commission(data, format!("sold_commission:{y}"), format!("Expected commission, {label}"))
                .during(start, last.min(today)),
            first_month(data, format!("first_residual:{y}"), format!("Monthly residual at start, {label}"))
                .during(start, last.min(today)),
        ];
        for figure in &mut row {
            figure.section = "Every year";
            figure.group = y.to_string();
            figure.group_label.clone_from(&label);
        }
        out.extend(row);
    }

    // Week by week, against the same weeks a year earlier.
    let weeks = (to - from).num_days() / 7 + 1;
    let whole_before = before.as_ref().filter(|y| !y.sold.is_empty());
    for week in 0..weeks {
        let Some(start) = from.checked_add_days(Days::new(7 * week as u64)) else { break };
        let last = (start + Days::new(6)).min(to);
        let group = format!("{week:02}");
        let label = format!("{} to {}", start.format("%b %-d"), last.format("%b %-d"));
        let in_week = |y: &Year, a: NaiveDate, b: NaiveDate| {
            let mut ids: Vec<String> = y
                .sold
                .iter()
                .filter(|(_, sale)| a <= *sale && *sale <= b)
                .map(|(p, _)| p.id.clone())
                .collect();
            ids.sort();
            ids
        };
        let mut row = vec![];
        if start <= today {
            let last = last.min(today);
            let mut figure = Figure::count(
                format!("week_now:{group}"),
                format!("Sold {label}, {name} {year}"),
                season.formula(),
                Kind::Policy,
                in_week(&chosen, start, last),
            )
            .during(start, last);
            figure.measure = "week_now";
            row.push(figure);
        }
        if let (Some(y), Some((then_from, then_to))) = (whole_before, earlier_window) {
            let a = then_from + Days::new(7 * week as u64);
            let b = (a + Days::new(6)).min(then_to);
            let mut figure = Figure::count(
                format!("week_then:{group}"),
                format!("Sold {} to {}, {name} {}", a.format("%b %-d"), b.format("%b %-d"), year - 1),
                season.formula(),
                Kind::Policy,
                in_week(y, a, b),
            )
            .during(a, b);
            figure.measure = "week_then";
            row.push(figure);
        }
        for mut figure in row {
            figure.section = "Week by week";
            figure.group.clone_from(&group);
            figure.group_label.clone_from(&label);
            out.push(figure);
        }
    }

    // What sold, by carrier and by plan type.
    for (section, field, prefix) in
        [("By carrier", "carrier", "carrier"), ("By plan type", "plan_type", "type")]
    {
        let mut groups: BTreeMap<String, Year> = BTreeMap::new();
        for (p, sale) in &chosen.sold {
            let group = details.get(&p.id).map(|r| text(r, field)).filter(|g| !g.is_empty());
            let group = group.unwrap_or_else(|| "Not set".into());
            groups.entry(group).or_default().sold.push((p.clone(), *sale));
        }
        let mut order: Vec<(&String, &Year)> = groups.iter().collect();
        order.sort_by(|a, b| b.1.sold.len().cmp(&a.1.sold.len()).then(a.0.cmp(b.0)));
        for (group, data) in order {
            let count = Figure::count(
                format!("{prefix}:{group}"),
                format!("Policies sold, {group}"),
                season.formula(),
                Kind::Policy,
                data.ids(),
            )
            .during(from, end)
            .of(all.clone());
            let money = commission(
                data,
                format!("{prefix}_commission:{group}"),
                format!("Expected commission, {group}"),
            )
            .during(from, end);
            for mut figure in [count, money] {
                if figure.measure == season.formula() {
                    figure.measure = "sold";
                }
                figure.section = section;
                figure.group.clone_from(group);
                figure.group_label.clone_from(group);
                out.push(figure);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{
        super::{
            Name, Request, run,
            tests::{customer, d, find, policy, reproduces},
        },
        *,
    };
    use crate::{error::AppError, vault::db::memory};

    const TODAY: &str = "2026-12-06";

    /// The assistant's `enrollment_sales` keeps its own copy of the rule, since it may not reach this
    /// module. Both place every pair of a sale date and a start date, over two years and with either missing,
    /// the same way.
    #[test]
    fn the_assistant_places_policies_by_the_same_rule() {
        use crate::ai::tools::book::{Place as Theirs, SeasonName};
        let days: Vec<Option<NaiveDate>> = std::iter::once(None)
            .chain(
                (0..=760).step_by(3).map(|n| d("2025-09-01").checked_add_days(Days::new(n))).chain(
                    ["2026-01-01", "2026-02-01", "2026-04-01", "2027-01-01", "2026-10-15", "2026-12-07"]
                        .map(|t| Some(d(t))),
                ),
            )
            .collect();
        let same = |ours: Place, theirs: Theirs| match (ours, theirs) {
            (Place::In(a), Theirs::In(b)) => a == b,
            (Place::LeftOut(a, x), Theirs::LeftOut(b, y)) => a == b && x == y,
            (Place::Out, Theirs::Out) => true,
            _ => false,
        };
        for (season, theirs) in [(Season::Aep, SeasonName::Aep), (Season::Oep, SeasonName::Oep)] {
            for sale in &days {
                for start in &days {
                    let (ours, other) = (season.place(*sale, *start), theirs.place(*sale, *start));
                    assert!(same(ours, other), "{season:?} {sale:?} {start:?}: {ours:?} {other:?}");
                }
                assert_eq!(season.window(2026), theirs.window(2026));
            }
        }
    }

    fn sold(db: &Connection, id: &str, on: &str) {
        db.execute("UPDATE policy SET sale_date = ?2 WHERE id = ?1", [id, on]).unwrap();
    }

    fn aep(db: &Connection, year: i32, today: &str) -> super::super::Report {
        let request = Request {
            report: Name::Aep,
            from: format!("{year}-10-15"),
            to: format!("{year}-12-07"),
            group: None,
            status: None,
        };
        run(db, &request, d(today)).unwrap()
    }

    fn oep(db: &Connection, year: i32, today: &str) -> super::super::Report {
        let request = Request {
            report: Name::Oep,
            from: format!("{year}-01-01"),
            to: format!("{year}-03-31"),
            group: None,
            status: None,
        };
        run(db, &request, d(today)).unwrap()
    }

    #[test]
    fn aep_needs_a_sale_in_the_window_and_a_january_start() {
        let place = |sale: &str, start: &str| Season::Aep.place(parse_date(sale), parse_date(start));
        assert_eq!(place("2026-10-15", "2027-01-01"), Place::In(2026));
        assert_eq!(place("2026-12-07", "2027-01-01"), Place::In(2026));
        assert_eq!(place("2026-10-14", "2027-01-01"), Place::Out);
        assert_eq!(place("2026-12-08", "2027-01-01"), Place::Out);
        assert_eq!(place("2026-11-01", "2026-12-01"), Place::Out, "an SEP sale in the window");
        assert_eq!(place("2026-11-01", "2028-01-01"), Place::Out);
        assert_eq!(place("2026-11-01", ""), Place::LeftOut(2026, "no_effective_date"));
        assert_eq!(place("", "2027-01-01"), Place::LeftOut(2026, "no_sale_date"));
        assert_eq!(place("", "2027-02-01"), Place::Out);
        assert_eq!(place("", ""), Place::Out);
    }

    #[test]
    fn oep_needs_only_a_sale_in_the_window() {
        let place = |sale: &str, start: &str| Season::Oep.place(parse_date(sale), parse_date(start));
        assert_eq!(place("2026-01-01", "2026-02-01"), Place::In(2026));
        assert_eq!(place("2026-03-31", ""), Place::In(2026));
        assert_eq!(place("2026-04-01", "2026-05-01"), Place::Out);
        assert_eq!(place("2025-12-31", "2026-01-01"), Place::Out);
        assert_eq!(place("", "2026-04-01"), Place::LeftOut(2026, "no_sale_date"));
        assert_eq!(place("", "2026-05-01"), Place::Out);
        assert_eq!(place("", "2026-03-15"), Place::Out);
    }

    #[test]
    fn the_open_aep_counts_policies_that_start_next_year() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        let scheduled = policy(&mut db, &ann, "active", "2027-01-01", "");
        sold(&db, &scheduled, "2026-11-02");
        let pending = policy(&mut db, &ann, "pending", "2027-01-01", "");
        sold(&db, &pending, "2026-12-04");
        let undated = policy(&mut db, &ann, "pending", "", "");
        sold(&db, &undated, "2026-10-20");
        let unsold = policy(&mut db, &ann, "active", "2027-01-01", "");
        let sep = policy(&mut db, &ann, "active", "2026-12-01", "");
        sold(&db, &sep, "2026-11-10");
        let last = policy(&mut db, &ann, "active", "2026-01-01", "");
        sold(&db, &last, "2025-11-03");
        let late = policy(&mut db, &ann, "active", "2026-01-01", "");
        sold(&db, &late, "2025-12-07");
        let ahead = policy(&mut db, &ann, "pending", "2027-01-01", "");
        sold(&db, &ahead, "2026-12-07");
        policy(&mut db, &ann, "active", "2026-01-01", "");

        let r = aep(&db, 2026, TODAY);
        reproduces(&r);
        let mut both = vec![scheduled.clone(), pending.clone()];
        both.sort();
        let count = find(&r, "sold");
        assert_eq!(count.ids, both);
        let left: Vec<_> = count.left_out.iter().map(|l| (l.reason, l.ids.clone())).collect();
        assert_eq!(
            left,
            [
                ("no_effective_date", vec![undated.clone()]),
                ("no_sale_date", vec![unsold.clone()]),
                ("sold_later", vec![ahead.clone()])
            ]
        );
        assert_eq!((count.from.as_deref(), count.to.as_deref()), (Some("2026-10-15"), Some(TODAY)));
        let change = count.change.clone().unwrap();
        assert_eq!((change.from.as_str(), change.to.as_str()), ("2025-10-15", "2025-12-06"));
        assert_eq!((change.value, change.difference), (1, 1), "the sale on December 7 2025 comes later");
        assert_eq!(change.left_out, 1, "last year's policy without a sale date");
        assert_eq!(find(&r, "sold_commission").ids, std::slice::from_ref(&scheduled), "pending is not in it");
        assert_eq!(find(&r, "sold_commission").value, Some(1000));
        assert_eq!(find(&r, "sold_pipeline").ids, std::slice::from_ref(&pending));
        assert_eq!(find(&r, "first_residual").value, Some(100));
        assert!(r.figures.iter().all(|f| f.key != "in_force"), "nothing can be in force before January");
        assert_eq!(find(&r, "state:scheduled").ids, std::slice::from_ref(&scheduled));
        assert_eq!(find(&r, "state:pending").percent, Some(500));
        assert_eq!(find(&r, "sold:2025").value, Some(2), "the whole earlier window");
        assert_eq!(find(&r, "sold:2026").ids, both);
        assert!(r.figures.iter().all(|f| f.section != "Every year" || f.group != "2024"));
        assert_eq!(find(&r, "week_now:02").ids, std::slice::from_ref(&scheduled), "October 29 to November 4");
        assert_eq!(find(&r, "week_now:07").ids, [pending], "December 3 to the 6th");
        assert_eq!(find(&r, "week_then:07").ids, [late]);
        assert_eq!(find(&r, "carrier:Acme").value, Some(2));
        assert_eq!(find(&r, "type_commission:Medicare Advantage").value, Some(1000));
    }

    #[test]
    fn early_in_the_window_last_year_still_compares_at_zero() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        let then = policy(&mut db, &ann, "active", "2026-01-01", "");
        sold(&db, &then, "2025-11-03");
        let change = find(&aep(&db, 2026, "2026-10-20"), "sold").change.clone().unwrap();
        assert_eq!((change.value, change.to.as_str()), (0, "2025-10-20"));
    }

    #[test]
    fn a_closed_aep_compares_whole_windows_and_shows_who_is_in_force() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        let kept = policy(&mut db, &ann, "active", "2026-01-01", "");
        sold(&db, &kept, "2025-12-07");
        let gone = policy(&mut db, &ann, "ended", "2026-01-01", "2026-05-31");
        sold(&db, &gone, "2025-10-15");
        let r = aep(&db, 2025, TODAY);
        reproduces(&r);
        assert_eq!(find(&r, "sold").to.as_deref(), Some("2025-12-07"));
        assert_eq!(find(&r, "sold").change, None, "AEP 2024 has no data");
        assert_eq!(find(&r, "in_force").ids, std::slice::from_ref(&kept));
        assert_eq!(find(&r, "state:in_force").ids, [kept]);
        assert_eq!(find(&r, "state:ended").ids, [gone]);
        assert_eq!(find(&r, "sold_commission").value, Some(2000), "an ended policy keeps its commission");
        assert!(r.figures.iter().any(|f| f.key == "sold:2026"), "the open year is listed");
        assert!(r.figures.iter().all(|f| !f.key.starts_with("week_then")));
    }

    #[test]
    fn oep_years_and_an_empty_book() {
        let mut db = memory();
        let r = oep(&db, 2026, TODAY);
        reproduces(&r);
        assert_eq!((find(&r, "sold").value, find(&r, "sold_commission").value), (Some(0), Some(0)));
        assert!(find(&r, "sold").left_out.is_empty());
        assert_eq!(r.figures.iter().filter(|f| f.section == "Every year").count(), 3, "only the chosen year");
        assert!(r.figures.iter().all(|f| f.section != "By carrier"));
        let ann = customer(&mut db, "Ann");
        let switched = policy(&mut db, &ann, "active", "2026-03-01", "");
        sold(&db, &switched, "2026-02-10");
        let unknown = policy(&mut db, &ann, "active", "2026-04-01", "");
        let r = oep(&db, 2026, TODAY);
        reproduces(&r);
        assert_eq!(find(&r, "sold").ids, std::slice::from_ref(&switched));
        assert_eq!(find(&r, "sold").left_out[0].ids, [unknown]);
        assert_eq!(find(&r, "in_force").ids, std::slice::from_ref(&switched));
        // Saving refuses this, but an older or synced record can have it.
        let undated = policy(&mut db, &ann, "active", "", "");
        sold(&db, &undated, "2026-03-02");
        let r = oep(&db, 2026, TODAY);
        reproduces(&r);
        let in_force = find(&r, "state:in_force");
        assert_eq!((&in_force.ids, &in_force.left_out[0].ids), (&vec![switched], &vec![undated]));
        assert!(find(&r, "state:ended").ids.is_empty(), "an undated policy is not called ended");
    }

    #[test]
    fn a_window_must_be_whole_and_started() {
        let db = memory();
        let bad = |from: &str, to: &str, today: &str| {
            let request =
                Request { report: Name::Aep, from: from.into(), to: to.into(), group: None, status: None };
            run(&db, &request, d(today)).err()
        };
        let format = Some(AppError::Invalid { field: "from", reason: Reason::Format });
        assert_eq!(bad("2026-10-01", "2026-12-07", TODAY), format);
        assert_eq!(bad("2026-10-15", "2026-12-31", TODAY), format);
        let future = Some(AppError::Invalid { field: "from", reason: Reason::Future });
        assert_eq!(bad("2026-10-15", "2026-12-07", "2026-10-14"), future);
        assert_eq!(bad("2026-10-15", "2026-12-07", "2026-10-15"), None);
    }
}
