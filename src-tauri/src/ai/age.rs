//! Birthdays and turning 65, as the Today page works them out in `src/lib/today/birthdays.ts`. The book
//! tools count with these, so a count the model gets matches the list the user sees.
//!
//! A birth date is read as its year, month and day, like the page does. 29 February falls on 1 March in a
//! year that isn't a leap year.

use chrono::NaiveDate;

/// The year, month and day of an ISO date, such as `1962-02-29`. The parts aren't checked against a
/// calendar, so a 29 February from any year still reads.
fn parts(iso: &str) -> Option<(i32, u32, u32)> {
    let bytes = iso.as_bytes();
    let digits = |r: std::ops::Range<usize>| bytes[r].iter().all(u8::is_ascii_digit);
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' || !digits(0..4) || !digits(5..7) {
        return None;
    }
    if !digits(8..10) {
        return None;
    }
    Some((iso[..4].parse().ok()?, iso[5..7].parse().ok()?, iso[8..].parse().ok()?))
}

fn leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// The next birthday on or after `today`, and the age it brings. `None` when the birth date doesn't read,
/// or the birthday isn't a real day, such as 31 April.
pub fn next_birthday(birth: &str, today: NaiveDate) -> Option<(NaiveDate, i32)> {
    let (born, month, day) = parts(birth)?;
    let this = chrono::Datelike::year(&today);
    for year in [this, this + 1] {
        let (m, d) = if (month, day) == (2, 29) && !leap(year) { (3, 1) } else { (month, day) };
        // The page can't count days to a day that isn't real, so it never lists one either.
        let on = NaiveDate::from_ymd_opt(year, m, d)?;
        if on >= today {
            return Some((on, year - born));
        }
    }
    None
}

/// A birthday within the window: the day, the age it brings and the days until it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Upcoming {
    pub on: NaiveDate,
    pub age: i32,
    pub days: i64,
}

/// The birthday within `days` days of `today`, when there is one.
pub fn upcoming(birth: &str, today: NaiveDate, days: i64) -> Option<Upcoming> {
    let (on, age) = next_birthday(birth, today)?;
    let left = (on - today).num_days();
    (left <= days).then_some(Upcoming { on, age, days: left })
}

/// The 65th birthday, when it is within `days` days of `today`.
pub fn turning_65(birth: &str, today: NaiveDate, days: i64) -> Option<Upcoming> {
    upcoming(birth, today, days).filter(|u| u.age == 65)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::Value;

    use super::*;

    fn day(text: &str) -> NaiveDate {
        crate::records::parse_date(text).unwrap()
    }

    #[test]
    fn the_next_birthday_is_this_year_or_next_and_29_february_falls_on_1_march() {
        let next = |birth, today| next_birthday(birth, day(today)).map(|(on, age)| (on.to_string(), age));
        assert_eq!(next("1961-12-10", "2026-12-04"), Some(("2026-12-10".into(), 65)));
        assert_eq!(next("1961-12-04", "2026-12-04"), Some(("2026-12-04".into(), 65)));
        assert_eq!(next("1950-01-02", "2026-12-04"), Some(("2027-01-02".into(), 77)));
        assert_eq!(next("1960-02-29", "2026-12-04"), Some(("2027-03-01".into(), 67)));
        assert_eq!(next("1960-02-29", "2027-12-04"), Some(("2028-02-29".into(), 68)));
        assert_eq!(next("1962-02-29", "2026-12-05"), Some(("2027-03-01".into(), 65)));
        assert_eq!(next("not a date", "2026-12-04"), None);
    }

    #[test]
    fn turning_65_counts_29_february_1962_on_1_march_2027() {
        let found = turning_65("1962-02-29", day("2026-12-05"), 90).unwrap();
        assert_eq!((found.on, found.age, found.days), (day("2027-03-01"), 65, 86));
        assert_eq!(turning_65("1962-02-29", day("2026-12-05"), 85), None);
    }

    /// The fixture `scripts/birthdays.test.ts` writes from `birthdays.ts`: the same 200 synthetic birth
    /// dates on several days.
    fn fixture() -> Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/ai-fixtures/birthdays.json");
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn the_port_matches_birthdays_ts_on_200_synthetic_birth_dates() {
        let fixture = fixture();
        let births: Vec<&str> =
            fixture["births"].as_array().unwrap().iter().map(|b| b.as_str().unwrap()).collect();
        assert_eq!(births.len(), 200);
        assert!(births.contains(&"1962-02-29"));
        let mut checked = 0;
        for case in fixture["days"].as_array().unwrap() {
            let today = day(case["today"].as_str().unwrap());
            for (birth, expected) in births.iter().zip(case["next"].as_array().unwrap()) {
                let ours = next_birthday(birth, today)
                    .map(|(on, age)| serde_json::json!({ "on": on.to_string(), "age": age }))
                    .unwrap_or(Value::Null);
                assert_eq!(&ours, expected, "{birth} on {today}");
                checked += 1;
            }
            for window in case["turning65"].as_array().unwrap() {
                let days = window["days"].as_i64().unwrap();
                let mut ours: Vec<(i64, usize)> = births
                    .iter()
                    .enumerate()
                    .filter_map(|(i, b)| turning_65(b, today, days).map(|u| (u.days, i)))
                    .collect();
                ours.sort_unstable();
                let ids: Vec<Value> = ours.iter().map(|(_, i)| Value::from(format!("b{i:03}"))).collect();
                assert_eq!(&Value::from(ids), &window["ids"], "{today} within {days}");
            }
        }
        assert!(checked >= 1000, "{checked}");
        let feb = fixture["days"].as_array().unwrap().iter().find(|c| c["today"] == "2026-12-05").unwrap();
        let at = births.iter().position(|b| *b == "1962-02-29").unwrap();
        assert_eq!(feb["next"][at], serde_json::json!({ "on": "2027-03-01", "age": 65 }));
    }
}
