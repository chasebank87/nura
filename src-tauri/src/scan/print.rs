//! An invented spreadsheet print with everything that makes a real one hard to read. Nobody in it exists.

use serde_json::{Value, json};

/// Left and right edge of each column, in dots.
pub const EDGES: [(f64, f64); 12] = [
    (150.0, 390.0),
    (390.0, 580.0),
    (580.0, 745.0),
    (745.0, 915.0),
    (915.0, 1090.0),
    (1090.0, 1255.0),
    (1255.0, 1430.0),
    (1430.0, 1600.0),
    (1600.0, 2050.0),
    (2050.0, 2530.0),
    (2530.0, 2705.0),
    (2705.0, 2790.0),
];
pub const HEADINGS: [&str; 12] = [
    "Last Name",
    "First Name",
    "SalesProduct",
    "Member ID",
    "Effective Date",
    "Policy Status",
    "Inactive Date",
    "Signature Date",
    "Phone",
    "Email Address",
    "Birth Date",
    "HOA",
];
pub const SIZE: f64 = 30.0;

/// About how wide Helvetica prints a text at the size of the fixture.
pub fn width(text: &str) -> f64 {
    let em: f64 = text
        .chars()
        .map(|c| match c {
            'i' | 'j' | 'l' | '\'' => 0.222,
            ' ' | '/' | '.' | ',' | 'I' | 't' | 'f' => 0.278,
            '-' | 'r' => 0.333,
            'c' | 'k' | 's' | 'v' | 'x' | 'y' | 'z' | 'J' => 0.5,
            'm' => 0.833,
            'M' => 0.833,
            'w' => 0.722,
            'W' => 0.944,
            'A' | 'B' | 'E' | 'K' | 'P' | 'S' | 'V' | 'X' | 'Y' => 0.667,
            'C' | 'D' | 'H' | 'N' | 'R' | 'U' => 0.722,
            'G' | 'O' | 'Q' => 0.778,
            'F' | 'T' | 'L' | 'Z' => 0.611,
            '@' => 1.015,
            '_' => 0.556,
            _ => 0.556,
        })
        .sum();
    em * SIZE
}

#[derive(Clone, Debug)]
pub struct Row {
    /// What the cells hold in full.
    pub cells: [String; 12],
    /// The cell is cut off in print, so nobody can read all of it.
    pub cut: [bool; 12],
    pub page: usize,
}

pub const LASTS: [&str; 44] = [
    "Alder",
    "Birchwood",
    "Calloway",
    "Dunmore",
    "Ellerby",
    "Fairbanks",
    "Garrity",
    "Holloway",
    "Iverson",
    "Jessup",
    "Kettering",
    "Lockhart",
    "Merriweather",
    "Northcott",
    "Oakley",
    "Pemberton",
    "Quimby",
    "Ravenel",
    "Stanhope",
    "Thackeray",
    "Underhill",
    "Vandermeer",
    "Whitlock",
    "Yarrow",
    "Zeller",
    "Ashdown",
    "Bellamy",
    "Cromwell",
    "Dalrymple",
    "Everhart",
    "Fenwick",
    "Goodspeed",
    "Haverford",
    "Ingersoll",
    "Jardine",
    "Kimbrough",
    "Langford",
    "McAllister",
    "Nettleton",
    "O'Brannigan",
    "Prescott",
    "Rutherford",
    "Saltonstall",
    "Templeton",
];
pub const FIRSTS: [&str; 40] = [
    "Ada",
    "Bertram",
    "Cecily",
    "Desmond",
    "Edith",
    "Florence",
    "Gideon",
    "Harriet",
    "Imogen",
    "Jasper",
    "Katherine",
    "Leopold",
    "Mabel",
    "Nathaniel",
    "Opal",
    "Percival",
    "Rosalind",
    "Silas",
    "Theodora",
    "Ulysses",
    "Violet",
    "Winston",
    "Yvonne",
    "Zachary",
    "Agnes",
    "Barnaby",
    "Clementine",
    "Dorothea",
    "Ezekiel",
    "Francine",
    "Gregory",
    "Winifred",
    "Isadora",
    "Jeremiah",
    "Lucille",
    "Philippa",
    "Norbert",
    "Ophelia",
    "Quentin",
    "Rosemary",
];
pub const PRODUCTS: [&str; 7] = ["HMO", "LPPO", "HMO POS", "PDP", "Dental", "HMO SNP DE", "LPPO HNR"];

pub struct Dice(pub u64);

impl Dice {
    pub fn roll(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }
}

pub fn empty() -> [String; 12] {
    std::array::from_fn(|_| String::new())
}

/// 130 lines of 101 people: 4 pages.
pub fn rows() -> Vec<Row> {
    let mut dice = Dice(20_260_101);
    let mut out: Vec<Row> = vec![];
    let mut person = 0usize;
    let date = |dice: &mut Dice, from: u64, years: u64| {
        format!("{:02}/{:02}/{}", 1 + dice.roll(12), 1 + dice.roll(28), from + dice.roll(years))
    };
    while out.len() < 130 {
        let last = LASTS[person * 7 % LASTS.len()];
        let first = FIRSTS[(person * 11 + person / 40) % FIRSTS.len()];
        let mut base = empty();
        base[0] = match person % 17 {
            4 => format!("{last} JR"),
            9 => format!("{last}-Featherstonehaugh"),
            _ => last.to_owned(),
        };
        base[1] = first.into();
        base[8] = format!("555-{:03}-{:04}", 200 + dice.roll(700), dice.roll(10_000));
        base[10] = date(&mut dice, 1932, 26);
        base[11] = if dice.roll(3) == 0 { "Y" } else { "N" }.into();
        let id = format!("H{:08}", 10_000_000 + dice.roll(89_999_999));
        let plain: String = last.to_lowercase().chars().filter(char::is_ascii_alphabetic).collect();
        base[9] = match person % 13 {
            3 => format!("{}@vtext.com", base[8].replace('-', "")),
            7 => format!("{}.{plain}.household@postbox.example.com", first.to_lowercase()),
            11 => String::new(),
            5 => "Unavailable".into(),
            _ => format!("{}{plain}{}@example.com", &first.to_lowercase()[..1], 10 + dice.roll(89)),
        };
        if person % 19 == 6 {
            base[8] = "Unavailable".into();
        }
        if person % 23 == 8 {
            base[10] = String::new();
        }
        // The person before is the spouse: the same phone and email, and the next member ID or another one.
        let couple = person % 9 == 5 && out.last().is_some();
        if couple && let Some(spouse) = out.last() {
            base[0] = spouse.cells[0].clone();
            base[8] = spouse.cells[8].clone();
            base[9] = spouse.cells[9].clone();
        }
        let id = match (
            couple,
            person % 18 == 5,
            out.last().and_then(|r| r.cells[3].get(1..)?.parse::<u64>().ok()),
        ) {
            (true, true, Some(n)) => format!("H{:08}", n + 1),
            _ => id,
        };
        base[3] = if person % 21 == 10 { String::new() } else { id };
        let lines = match person % 10 {
            2 | 6 => 2,
            9 => 3,
            _ => 1,
        };
        for n in 0..lines {
            if out.len() == 130 {
                break;
            }
            let mut c = base.clone();
            c[2] = PRODUCTS[(person + 4 * n) % 7].into();
            c[7] = date(&mut dice, 2019, 6);
            c[4] = date(&mut dice, 2019, 6);
            match (person + n) % 6 {
                0 | 1 => c[5] = "Active Policy".into(),
                2 => {
                    c[5] = "Inactive Policy".into();
                    c[6] = date(&mut dice, 2025, 1);
                }
                3 => {
                    c[5] = "Future Active Policy".into();
                    c[4] = "01/01/2099".into();
                }
                4 => {
                    c[5] = "Active Policy".into();
                    c[6] = "12/31/2099".into();
                }
                _ => c[5] = "Application".into(),
            }
            if (person * 3 + n) % 29 == 12 {
                c[7] = "########".into();
            }
            if (person * 5 + n) % 31 == 3 && !c[6].is_empty() {
                c[6] = "########".into();
            }
            out.push(Row { cells: c, cut: [false; 12], page: 0 });
        }
        person += 1;
    }
    for (i, row) in out.iter_mut().enumerate() {
        row.page = match i {
            0..32 => 0,
            32..65 => 1,
            65..98 => 2,
            _ => 3,
        };
        for (at, edge) in EDGES.iter().enumerate() {
            let room = reach(&row.cells, at) - edge.0 - 4.0;
            row.cut[at] = !right_aligned(at) && width(&row.cells[at]) > room - 1.0;
        }
    }
    out
}

pub fn right_aligned(at: usize) -> bool {
    matches!(at, 4 | 6 | 7 | 10)
}

/// Text goes on over empty cells, and a cell that holds something cuts it off.
pub fn reach(cells: &[String; 12], at: usize) -> f64 {
    let mut next = at + 1;
    while next < 12 && cells[next].is_empty() {
        next += 1;
    }
    if next >= 12 { 3000.0 } else { EDGES[next].0 }
}

fn drawn(cells: &[String; 12], y: f64, gray: f64, bold: bool) -> Value {
    let all: Vec<Value> = (0..12)
        .filter(|at| !cells[*at].is_empty())
        .map(|at| {
            let end = right_aligned(at) && cells[at] != "########" && !bold;
            let (left, right) = (EDGES[at].0, if right_aligned(at) { EDGES[at].1 } else { reach(cells, at) });
            // Paler toward one side.
            let gray = gray + 0.10 * (left / 2800.0);
            json!({
                "x": if end { EDGES[at].1 - 5.0 } else { left + 5.0 }, "left": left, "right": right, "end": end,
                "text": cells[at], "gray": gray, "bold": bold || (gray < 0.1 && at % 2 == 0),
            })
        })
        .collect();
    json!({ "y": y, "cells": all })
}

/// The scan: page 2 lies on its side, and the others are moved, scaled and tilted, more at one end.
pub fn scan() -> Vec<u8> {
    let rows = rows();
    let pages = [
        (0.0, 0.5, 1.2, 1.12, 30.0, 40.0),
        (90.0, -0.2, 0.5, 1.10, 60.0, 80.0),
        (0.0, -1.6, -0.7, 1.15, -20.0, 10.0),
        (0.0, 1.0, 0.2, 1.08, 90.0, 60.0),
    ];
    let pages: Vec<Value> = pages
        .iter()
        .enumerate()
        .map(|(at, (turn, top, bottom, scale, dx, dy))| {
            let mut drawn_rows = vec![];
            let mut y = 130.0;
            if at == 0 {
                let heading: [String; 12] = std::array::from_fn(|i| HEADINGS[i].to_owned());
                drawn_rows.push(drawn(&heading, y, 0.15, true));
                y += 63.0;
            }
            for (i, row) in rows.iter().filter(|r| r.page == at).enumerate() {
                let gray = match (at, i) {
                    (0, _) => 0.05 + 0.012 * i as f64,
                    (3, 20..) => 0.5,
                    (2, _) => 0.35,
                    _ => 0.12,
                };
                drawn_rows.push(drawn(&row.cells, y, gray, false));
                y += 63.0;
            }
            let smudges = match at {
                1 => json!([[3100.0, 1300.0, 90.0, 0.3], [2000.0, 2430.0, 70.0, 0.4]]),
                3 => json!([[3180.0, 700.0, 80.0, 0.2]]),
                _ => json!([]),
            };
            let edges = match at {
                0 => json!([[3286.0, 10.0]]),
                2 => json!([[0.0, 14.0], [3270.0, 4.0]]),
                _ => json!([]),
            };
            json!({
                "turn": turn, "top": top, "bottom": bottom, "scale": scale, "dx": dx, "dy": dy, "rows": drawn_rows,
                "smudges": smudges, "edges": edges,
            })
        })
        .collect();
    super::vision::test::sheet(&json!({ "size": SIZE, "pages": pages }))
}

#[cfg(test)]
pub mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::{
        super::{layout::Word, tests::Bench, *},
        *,
    };

    /// The value that a line should give a field, from what is printed in full.
    pub fn want(row: &Row, field: &str) -> Option<String> {
        let text = |at: usize| row.cells[at].trim().to_owned();
        let date = |at: usize| {
            let t = text(at);
            let p: Vec<&str> = t.split('/').collect();
            (p.len() == 3).then(|| format!("{}-{}-{}", p[2], p[0], p[1]))
        };
        let some = |t: String| (!t.is_empty() && t != "Unavailable").then_some(t);
        match field {
            "name" => Some(format!("{} {}", text(1), text(0))),
            "phone" => some(text(8)),
            "email" => some(text(9)),
            "birth_date" => date(10),
            "product" => some(text(2)),
            "member_id" => some(text(3)),
            "effective_date" => date(4),
            "end_date" => date(6),
            "sale_date" => date(7),
            "policy_status" => Some(
                match text(5).as_str() {
                    "Inactive Policy" => "ended",
                    "Application" => "pending",
                    _ => "active",
                }
                .into(),
            ),
            _ => Some(if text(11) == "Y" { "qualified" } else { "not_qualified" }.into()),
        }
    }

    pub fn confirm(bench: &Bench) {
        let group = bench.db(|db| records::groups(db)).unwrap().remove(0);
        let mut extra = group.extra.clone();
        extra.carrier = "Example Health".into();
        for w in &group.statuses {
            extra.statuses.insert(w.text.clone(), w.meaning.clone());
        }
        for w in &group.products {
            let product = fields::Product { name: w.meaning.clone(), plan_type: w.plan_type.clone() };
            extra.products.insert(w.text.clone(), product);
        }
        bench.db(|db| records::matched(db, &group.signature, &group.mapping, Some(&extra))).unwrap();
    }

    pub const FIELDS: [&str; 11] = [
        "name",
        "phone",
        "email",
        "birth_date",
        "product",
        "member_id",
        "effective_date",
        "end_date",
        "sale_date",
        "policy_status",
        "allowance",
    ];

    /// Set SCAN_COUNTS to see how many values were read, marked and missed.
    #[test]
    fn a_hard_spreadsheet_print_is_read_without_a_silent_mistake() {
        let bench = Bench::new();
        let before = std::time::Instant::now();
        bench.scan(&[scan()]);
        let took = before.elapsed();
        let groups = bench.db(|db| records::groups(db)).unwrap();
        assert_eq!(groups.len(), 1, "{groups:?}");
        assert_eq!(groups[0].mapping.iter().flatten().count(), 12, "{:?}", groups[0].headings);
        // The words that the user confirms once: each is whole, or says that it is cut off.
        for w in &groups[0].statuses {
            let whole = ["Active Policy", "Inactive Policy", "Future Active Policy", "Application"]
                .contains(&&*w.text);
            assert!(whole || w.cut || w.text == "Application.", "{w:?}");
        }
        let cut: BTreeMap<String, bool> =
            groups[0].products.iter().map(|w| (w.text.clone(), w.cut)).collect();
        for (text, cut) in &cut {
            assert!(
                *cut || PRODUCTS.contains(&text.as_str()),
                "product: read {text:?}, not marked as cut off, expected one of {PRODUCTS:?}"
            );
        }
        confirm(&bench);
        let truth = rows();
        let all = bench.db(|db| records::all(db)).unwrap();
        assert_eq!(all.len(), truth.len(), "every line is a record");
        let (mut right, mut marked_right, mut marked_wrong, mut silent) = (0, 0, 0, vec![]);
        for (record, row) in all.iter().zip(&truth) {
            let customer =
                fields::read(&record.mapping, &record.cells, &Default::default(), &BTreeSet::new());
            for field in FIELDS {
                let read = customer.iter().chain(&record.policy).find(|r| r.field == field);
                let value = read.and_then(|r| r.value.clone());
                let asked =
                    field == "product" && read.is_some_and(|r| cut.get(&r.read).copied().unwrap_or(false));
                let marked = read.is_some_and(|r| !r.marks.is_empty());
                match (value == want(row, field), marked || asked) {
                    (true, false) => right += 1,
                    (true, true) => marked_right += 1,
                    (false, true) => marked_wrong += 1,
                    (false, false) => silent.push(format!(
                        "{field}: read {value:?} without a mark, expected {:?}, in the line {:?}",
                        want(row, field),
                        row.cells
                    )),
                }
            }
        }
        let t = bench.db(|db| accept::totals(db)).unwrap();
        let counts = format!(
            "{took:?} for 4 pages and 130 lines. Values: {right} right, {marked_right} right and marked, {marked_wrong} \
             not the full value and marked, {} wrong without a mark. Lines: {:?}",
            silent.len(),
            t.lines
        );
        if std::env::var("SCAN_COUNTS").is_ok() {
            use std::io::Write;
            writeln!(std::io::stderr(), "{counts}").unwrap();
        }
        assert_eq!(silent, Vec::<String>::new(), "values that are wrong without a mark. {counts}");
        assert!(right * 10 >= (right + marked_right + marked_wrong) * 8, "{right} of them need no look");
        // Nothing is lost: each printed line is in a record, left out with its reason, or unread. 130 and the heading.
        let l = &t.lines;
        assert_eq!((l.printed, l.records, l.left, l.unread, l.unclear), (131, 130, 1, 0, 0));
        // Columns were found on every page, and only the first one has names.
        let status = commands::status(&bench.shared).unwrap();
        let columns: Vec<_> = status.pages.iter().map(|p| p.columns.clone().unwrap()).collect();
        assert!(columns.iter().all(|c| c.sure && c.edges.len() == 12));
        assert_eq!(columns.iter().filter(|c| c.named).count(), 1);
    }

    /// Where values stand in the print that `paper` makes, in page widths. True for those that end there.
    const PLACES: [(f64, bool); 12] = [
        (0.0650, false),
        (0.1450, false),
        (0.2100, false),
        (0.2650, false),
        (0.3790, true),
        (0.3800, false),
        (0.4955, true),
        (0.5510, true),
        (0.5525, false),
        (0.7040, false),
        (0.9220, true),
        (0.9240, false),
    ];
    const HEADS: [&str; 12] = [
        "Last Name",
        "First Name",
        "SalesProdu",
        "Member ID",
        "Effective D",
        "Policy Sta",
        "Inactive D",
        "Signature D",
        "Phone",
        "Email",
        "Birth Date",
        "HOA",
    ];

    /// A page as the reader gives it, without a picture. An empty row is a line that it saw nothing on.
    fn paper(rows: &[[&str; 12]], heading: bool) -> (Vec<Word>, Vec<ink::Line>) {
        let (mut words, mut lines) = (vec![], vec![]);
        let all: Vec<&[&str; 12]> = heading.then_some(&HEADS).into_iter().chain(rows).collect();
        for (at, row) in all.iter().enumerate() {
            let y = 0.05 + 0.02 * at as f64;
            for ((x, end), text) in PLACES.iter().zip(row.iter()) {
                let size = |t: &str| t.chars().count() as f64 * 0.0052;
                let total: f64 = text.split(' ').map(size).sum::<f64>()
                    + 0.003 * text.split(' ').count().saturating_sub(1) as f64;
                let mut from = if *end && heading && at == 0 {
                    x - 0.054
                } else if *end {
                    x - total
                } else {
                    *x
                };
                for part in text.split(' ').filter(|t| !t.is_empty()) {
                    words.push(Word {
                        t: part.into(),
                        c: 1.0,
                        x: from,
                        y: y - 0.005,
                        w: size(part),
                        h: 0.01,
                        line: Some(at),
                        ..Word::default()
                    });
                    from += size(part) + 0.003;
                }
            }
            lines.push(ink::Line { a: y, h: 0.007, left: 0.06, right: 0.94, ..Default::default() });
        }
        (words, lines)
    }

    fn put(bench: &Bench, id: &str, position: i64, rows: &[[&str; 12]], heading: bool) {
        let (words, lines) = paper(rows, heading);
        bench.db(|db| {
            db.execute(
                "INSERT INTO scan_page (id, scan_id, position, name, source_hash, file, wrapped, size, state, words, lines)
                 SELECT ?1, id, ?2, 'p', ?1, ?1, x'', 0, 'read', ?3, ?4 FROM scan",
                params![id, position, json(&words).unwrap(), json(&lines).unwrap()],
            )
            .unwrap();
            records::rebuild(db).unwrap();
        });
    }

    fn scanned(rows: &[[&str; 12]]) -> Bench {
        let bench = Bench::new();
        bench.start();
        put(&bench, "a", 1, rows, true);
        confirm(&bench);
        bench
    }

    fn row<'a>(last: &'a str, first: &'a str, id: &'a str, birth: &'a str) -> [&'a str; 12] {
        [
            last,
            first,
            "HMO",
            id,
            "01/01/2024",
            "Active Policy",
            "",
            "11/02/2023",
            "555-555-0100",
            "home@example.com",
            birth,
            "N",
        ]
    }

    #[test]
    fn lines_are_one_person_only_when_everything_agrees() {
        let mut second = row("Alder", "Ada", "H10000001", "04/12/1950");
        second[2] = "Dental";
        let mut sure = row("Alder", "Ada", "H10000001", "04/12/1950");
        sure[2] = "PDP";
        let bench = scanned(&[
            row("Alder", "Ada", "H10000001", "04/12/1950"),
            second,
            sure,
            // A couple: the same phone and email, with the next number and with another one.
            row("Alder", "Bertram", "H10000002", "05/01/1948"),
            row("Alder", "Cecily", "H20000007", "06/01/1949"),
            // The same number for another name, and for another birth date.
            row("Finch", "Desmond", "H30000001", "01/01/1951"),
            row("Finch", "Edith", "H30000001", "01/01/1951"),
            row("Moss", "Flora", "H40000001", "01/01/1952"),
            row("Moss", "Flora", "H40000001", "01/01/1953"),
            // Only a name that is the same.
            row("Vale", "Gideon", "H50000001", "02/02/1955"),
            row("Vale", "Gideon", "", ""),
        ]);
        let list = bench.list();
        let of = |name: &str| list.iter().filter(|p| p.name == name).collect::<Vec<_>>();
        assert_eq!(list.len(), 9, "{list:?}");
        assert_eq!((of("Ada Alder")[0].lines, of("Ada Alder")[0].policies), (3, 3));
        assert!(of("Ada Alder")[0].clear && of("Bertram Alder")[0].clear && of("Cecily Alder")[0].clear);
        for name in ["Desmond Finch", "Edith Finch", "Flora Moss"] {
            let found = bench.db(|db| records::detail(db, &of(name)[0].id)).unwrap();
            assert_eq!((found.apart.len(), found.offers.len(), of(name)[0].clear), (1, 0, false), "{name}");
        }
        assert_eq!(of("Flora Moss").len(), 2);
        let gideon = bench.db(|db| records::detail(db, &of("Gideon Vale")[1].id)).unwrap();
        assert_eq!((gideon.offers.len(), gideon.apart.len()), (1, 0));
        // Saying no keeps them apart, and saying yes puts them together with every value they share.
        let (a, b) = (&of("Edith Finch")[0].id, &of("Desmond Finch")[0].id);
        bench.db(|db| records::settle(db, a, &format!("apart:{b}"), true)).unwrap();
        assert!(bench.list().iter().find(|p| p.name == "Desmond Finch").unwrap().clear);
        bench.db(|db| records::join(db, &of("Gideon Vale")[1].id, Some(&of("Gideon Vale")[0].id))).unwrap();
        let list = bench.list();
        let joined: Vec<_> = list.iter().filter(|p| p.name == "Gideon Vale").collect();
        assert_eq!((joined.len(), joined[0].lines, joined[0].clear), (1, 2, true), "{joined:?}");
        // Two lines of Flora with two birth dates, put together, ask which one is right.
        let flora: Vec<_> = list.iter().filter(|p| p.name == "Flora Moss").collect();
        bench.db(|db| records::join(db, &flora[1].id, Some(&flora[0].id))).unwrap();
        let found = bench.db(|db| records::detail(db, &flora[0].id)).unwrap();
        let birth = found.reads.iter().find(|r| r.field == "birth_date").unwrap();
        assert!(birth.open() && birth.marks.contains(&fields::Mark::LinesDiffer));
        assert_eq!(birth.others, ["1953-01-01"]);
        // A line can be taken out again.
        bench.db(|db| records::join(db, &found.lines[1].id, None)).unwrap();
        assert_eq!(bench.list().iter().filter(|p| p.name == "Flora Moss").count(), 2);
    }

    fn policies(bench: &Bench) -> Vec<crate::records::Row> {
        bench.db(|db| crate::records::policies::list(db, None)).unwrap()
    }

    fn line(bench: &Bench, name: &str) -> records::LineView {
        bench.detail(name).lines.remove(0)
    }

    fn marks(line: &records::LineView, field: &str) -> Vec<fields::Mark> {
        line.reads.iter().find(|r| r.field == field).map(|r| r.marks.clone()).unwrap_or_default()
    }

    #[test]
    fn lines_become_policies_with_their_status_and_one_undo_takes_all_back() {
        use fields::Mark;
        let with = |name: &'static str, id: &'static str, change: &[(usize, &'static str)]| {
            let mut out = row(name, "Ada", id, "04/12/1950");
            out[8] = "Unavailable";
            out[9] = "";
            for (at, text) in change {
                out[*at] = text;
            }
            out
        };
        let mut rows = vec![
            with("Active", "H10000001", &[(11, "Y")]),
            with("Future", "H10000002", &[(4, "01/01/2099"), (5, "Future Active Policy")]),
            with("Asked", "H10000003", &[(5, "Application")]),
            with("Ended", "H10000004", &[(5, "Inactive Poli"), (6, "12/31/2024"), (11, "")]),
            with("Wrong", "H10000005", &[(5, "Inactive Poli"), (6, "12/31/2021")]),
            with("Signs", "H10000006", &[(4, "########")]),
            with("Odd", "H10000007", &[(11, "Q")]),
            with("Text", "H10000008", &[(9, "5555550100@vtext.com")]),
            with("Open", "H10000009", &[(5, "Inactive Poli")]),
        ];
        rows.push(with("Active", "H10000001", &[(11, "Y")]));
        let bench = scanned(&rows);
        for (name, field, mark) in [
            ("Ada Wrong", "end_date", Mark::Order),
            ("Ada Signs", "effective_date", Mark::Missing),
            ("Ada Open", "end_date", Mark::Missing),
            ("Ada Odd", "allowance", Mark::NotAllowed),
        ] {
            let found = line(&bench, name);
            assert!(marks(&found, field).contains(&mark), "{name} {:?}", found.reads);
            assert!(found.open > 0);
        }
        // Saying that it is right is not enough for dates that can't be.
        let wrong = line(&bench, "Ada Wrong");
        bench.db(|db| records::settle(db, &wrong.id, "end_date", true)).unwrap();
        assert!(line(&bench, "Ada Wrong").open > 0);
        bench.db(|db| records::choose_policy(db, &wrong.id, Some("none"), &[])).unwrap();
        assert_eq!(line(&bench, "Ada Wrong").open, 0);
        let signs = line(&bench, "Ada Signs");
        assert!(marks(&signs, "effective_date").contains(&Mark::NotPrinted));
        bench.db(|db| records::edit(db, &signs.id, "effective_date", Some("2024-02-01"))).unwrap();
        // The address of a text message stays out unless the user keeps it.
        let text = bench.detail("Ada Text");
        let email = text.reads.iter().find(|r| r.field == "email").unwrap();
        assert_eq!((email.value.as_deref(), email.marks.as_slice()), (None, &[Mark::TextGateway][..]));
        bench.db(|db| records::settle(db, &text.id, "email", true)).unwrap();
        // The same policy twice in one printout asks.
        let twice = bench.detail("Ada Active");
        assert_eq!(twice.lines.len(), 2);
        assert!(twice.lines[1].repeat.is_some() && twice.lines[0].repeat.is_none());
        bench.db(|db| records::choose_policy(db, &twice.lines[1].id, Some("none"), &[])).unwrap();
        let odd = line(&bench, "Ada Odd");
        bench.db(|db| records::settle(db, &odd.id, "allowance", true)).unwrap();
        // A date that touches an empty cell of letters may have hidden one, so the user says that it is empty.
        let ended = line(&bench, "Ada Ended");
        assert_eq!(marks(&ended, "allowance"), [Mark::Unread]);
        bench.db(|db| records::settle(db, &ended.id, "allowance", true)).unwrap();
        for person in bench.list() {
            if person.name != "Ada Open" {
                bench
                    .approve(&person.id)
                    .unwrap_or_else(|e| panic!("{} {e:?} {:?}", person.name, bench.detail(&person.name)));
            }
        }
        assert!(bench.approve(&bench.detail("Ada Open").id).is_err());
        let outcome = bench.finish(false, false);
        assert!(!outcome.complete);
        let t = &outcome.totals;
        assert_eq!((t.people, t.added, t.open, t.found), (9, 9, 1, 10));
        assert_eq!((t.policies_added, t.policies_none), (7, 2));
        let all = policies(&bench);
        // The member ID belongs to the customer, and the policy has no number of its own.
        assert!(all.iter().all(|p| p["policy_number"].is_null()));
        let people = bench.customers();
        let of = |number: &str| {
            let who = people.iter().find(|c| c["member_id"] == number).unwrap_or_else(|| panic!("{number}"));
            all.iter().find(|p| p["customer_id"] == who["id"]).unwrap()
        };
        for (number, state, start, end) in [
            ("H10000001", "active", Some("2024-01-01"), None),
            ("H10000002", "scheduled", Some("2099-01-01"), None),
            ("H10000003", "pending", Some("2024-01-01"), None),
            ("H10000004", "ended", Some("2024-01-01"), Some("2024-12-31")),
            ("H10000006", "active", Some("2024-02-01"), None),
        ] {
            let p = of(number);
            assert_eq!(p["state"], state, "{number}");
            assert_eq!((p["effective_date"].as_str(), p["end_date"].as_str()), (start, end), "{number}");
            assert_eq!(
                (&p["carrier"], &p["plan_name"], &p["sale_date"]),
                (&"Example Health".into(), &"HMO".into(), &"2023-11-02".into())
            );
            assert!(p["commission"].is_null() && p["residual"].is_null(), "amounts stay unknown");
        }
        assert_eq!(all.len(), 7);
        let ended = of("H10000004")["id"].as_str().unwrap();
        let shown = bench.db(|db| crate::records::allowance::get(db, ended)).unwrap();
        assert_eq!(shown, (None, Some(crate::records::today().to_string())), "an empty cell is unknown");
        let customers = bench.customers();
        assert_eq!(customers.len(), 8);
        let kept = customers.iter().find(|c| c["name"] == "Ada Text").unwrap();
        assert_eq!(
            (&kept["email"], &kept["permission"]),
            (&"5555550100@vtext.com".into(), &"unknown".into())
        );
        assert!(customers.iter().all(|c| c["phone"].is_null()), "a placeholder is no value");
        let batch = outcome.receipt.unwrap().batch;
        bench.db(|db| crate::records::undo(db, &batch)).unwrap();
        assert!(policies(&bench).is_empty() && bench.customers().is_empty());
        let t = bench.db(|db| accept::totals(db)).unwrap();
        assert_eq!((t.added, t.approved, t.policies_added), (0, 9, 0));
        // It can be done again.
        assert_eq!(bench.finish(false, false).totals.policies_added, 7);
    }

    #[test]
    fn a_newer_printout_offers_to_update_and_allowance_stays_out_of_everything_else() {
        use crate::records::{self as app, allowance};
        let mut one = row("Alder", "Ada", "H10000001", "04/12/1950");
        one[11] = "Y";
        let mut other = one;
        other[2] = "Dental";
        other[11] = "N";
        let bench = scanned(&[one, other]);
        let list = bench.list();
        bench.db(|db| super::super::records::approve_clear(db, 1)).unwrap();
        assert_eq!(list[0].policies, 2);
        bench.finish(false, true);
        let all = policies(&bench);
        let id = |product: &str| {
            all.iter().find(|p| p["plan_name"] == product).unwrap()["id"].as_str().unwrap().to_owned()
        };
        let value = |id: &str| bench.db(|db| allowance::get(db, id)).unwrap();
        let today = app::today().to_string();
        // Each policy keeps its own.
        assert_eq!(value(&id("HMO")), (Some("qualified".into()), Some(today.clone())));
        assert_eq!(value(&id("Dental")).0.as_deref(), Some("not_qualified"));

        // The next printout says something else, and ends the policy.
        one[11] = "N";
        one[6] = "12/31/2099";
        bench.start();
        put(&bench, "b", 1, &[one], true);
        let groups = bench.db(|db| super::super::records::groups(db)).unwrap();
        assert!(groups[0].remembered && groups[0].statuses.iter().all(|w| w.confirmed));
        assert_eq!(groups[0].extra.carrier, "Example Health");
        bench.confirm();
        let found = line(&bench, "Ada Alder");
        let existing = found.existing.clone().unwrap();
        let differ: Vec<_> = existing.differences.iter().map(|d| (d.field, d.new.as_str())).collect();
        assert_eq!(differ, [("end_date", "2099-12-31"), ("allowance", "not_qualified")]);
        let me = bench.detail("Ada Alder");
        let target = me.likely[0].id.clone();
        assert!(
            bench.decide(&me.id, "approved", "update", Some(&target), &[]).is_err(),
            "asks about the policy"
        );
        bench
            .db(|db| {
                super::super::records::choose_policy(db, &found.id, Some("update"), &["allowance".into()])
            })
            .unwrap();
        bench
            .decide(&me.id, "approved", "update", Some(&target), &[])
            .unwrap_or_else(|e| panic!("{e:?} {:?}", bench.detail("Ada Alder")));
        let outcome = bench.finish(false, false);
        assert_eq!((outcome.totals.updated, outcome.totals.policies_updated), (1, 1));
        assert_eq!(value(&id("HMO")).0.as_deref(), Some("not_qualified"));
        assert_eq!(policies(&bench).len(), 2, "no second policy");
        assert!(policies(&bench).iter().all(|p| p["end_date"].is_null()), "only the chosen value changed");
        bench.db(|db| app::undo(db, &outcome.receipt.unwrap().batch)).unwrap();
        assert_eq!(value(&id("HMO")), (Some("qualified".into()), Some(today)));

        // History names the field. No image, list or record page of another kind holds the value.
        let changes = bench.db(|db| app::rows(db, "SELECT * FROM change", []).unwrap());
        let text = serde_json::to_string(&changes).unwrap();
        assert!(text.contains("allowance") && !text.contains("qualified"), "{text}");
        let lists = serde_json::to_string(&policies(&bench)).unwrap();
        assert!(!lists.contains("allowance") && !lists.contains("qualified"));
        let page = bench.db(|db| app::live(db, "policy", &id("HMO"))).unwrap();
        assert!(!page.contains_key("allowance") && !page.contains_key("allowance_on"));
        let shown = serde_json::to_value(bench.db(|db| app::policies::get(db, &id("HMO"))).unwrap()).unwrap();
        assert_eq!(shown["allowance"]["value"], "qualified");
        let customer = policies(&bench)[0]["customer_id"].as_str().unwrap().to_owned();
        for found in [
            bench.db(|db| serde_json::to_string(&app::customers::get(db, &customer).unwrap()).unwrap()),
            bench.db(|db| serde_json::to_string(&app::commands::find(db, "qualified").unwrap()).unwrap()),
            bench.db(|db| serde_json::to_string(&app::commands::find(db, "H10000001").unwrap()).unwrap()),
        ] {
            assert!(!found.contains("qualified") && !found.contains("allowance"), "{found}");
        }
        // A page that is kept as a document has the letter painted over.
        bench.start();
        put(&bench, "c", 1, &[one], true);
        bench.confirm();
        let mut spots = bench.db(|db| super::super::records::allowance_spots(db)).unwrap();
        spots.retain(|s| s.page == "c");
        assert_eq!(spots.len(), 1);
        assert!((spots[0].x - 0.924).abs() < 0.01 && spots[0].w > 0.0, "{spots:?}");
        // An undo record ends with the images.
        bench.db(|db| app::forget_images(db)).unwrap();
        let left: i64 =
            bench.db(|db| db.query_row("SELECT count(*) FROM allowance_undo", [], |r| r.get(0)).unwrap());
        assert_eq!(left, 0);
    }

    #[test]
    fn lines_that_the_reader_missed_are_listed_and_wait_for_a_decision() {
        let pdf = scan();
        let file = vision::File::open(&pdf).unwrap();
        let image = file.page(1).unwrap();
        let mut text = vision::read(&image, 0, true).unwrap();
        let inked = ink::lines(&text.gray);
        assert_eq!(inked.len(), 33);
        // The reader loses every third line.
        let hidden: Vec<usize> = (0..inked.len()).filter(|i| i % 3 == 1).collect();
        for part in &mut text.readings {
            part.words.retain(|w| {
                !hidden
                    .iter()
                    .any(|i| (inked[*i].at(w.x + w.w / 2.0) - (w.y + w.h / 2.0)).abs() < 1.2 * inked[*i].h)
            });
        }
        let height = f64::from(text.height) / f64::from(text.width);
        let merged = pieces::merge(&text.readings, inked.clone(), height);
        let empty: Vec<usize> =
            (0..merged.lines.len()).filter(|i| merged.words.iter().all(|w| w.line != Some(*i))).collect();
        assert_eq!(empty, hidden);
        // Looking again at those places finds them.
        let picture = text.picture.as_deref().map_or(&image[..], |p| &p[..]);
        let whole = look(picture, &text).unwrap();
        assert!((0..whole.lines.len()).all(|i| whole.words.iter().any(|w| w.line == Some(i))));

        // When nothing helps, they are listed with their place.
        let bench = scanned(&[row("Alder", "Ada", "H10000001", "04/12/1950"), [""; 12], [""; 12]]);
        let unread = bench.db(|db| records::unread(db)).unwrap();
        assert_eq!(unread.len(), 2);
        assert!(unread[0].spot.y < unread[1].spot.y && unread.iter().all(|u| u.spot.w > 0.8));
        assert!(bench.list()[0].clear, "{:?}", bench.detail("Ada Alder"));
        bench.db(|db| records::approve_clear(db, 1)).unwrap();
        assert!(!bench.finish(false, false).complete);
        bench.db(|db| records::decide_line(db, &unread[0].id, Some("dismissed"))).unwrap();
        bench.db(|db| records::decide_line(db, &unread[1].id, Some("typed"))).unwrap();
        // A typed line is a record that still needs its values.
        let typed = bench.list().into_iter().find(|p| p.state == "open").unwrap();
        for (field, value) in [
            ("name", "Bertram Vale"),
            ("product", "PDP"),
            ("effective_date", "2024-01-01"),
            ("policy_status", "active"),
        ] {
            bench.db(|db| records::edit(db, &typed.id, field, Some(value))).unwrap();
        }
        bench.db(|db| records::settle(db, &typed.id, "record", true)).unwrap();
        // Another rebuild keeps what was typed.
        bench.db(records::rebuild).unwrap();
        bench.approve(&typed.id).unwrap();
        let outcome = bench.finish(false, true);
        assert!(outcome.complete);
        let l = outcome.totals.lines;
        assert_eq!((l.printed, l.records, l.left, l.typed, l.dismissed, l.unread), (4, 1, 1, 1, 1, 0));
        assert_eq!(policies(&bench).len(), 2);
    }

    #[test]
    fn a_page_that_fits_badly_asks_and_a_page_of_something_else_is_left_alone() {
        let people: Vec<[&str; 12]> = (0..6)
            .map(|i| {
                let ids = ["H10000001", "H10000002", "H10000003", "H10000004", "H10000005", "H10000006"];
                row("Alder", ["Ada", "Bo", "Cy", "Di", "Ed", "Flo"][i], ids[i], "04/12/1950")
            })
            .collect();
        let bench = scanned(&people);
        put(&bench, "b", 2, &people[..1], false);
        let status = commands::status(&bench.shared).unwrap();
        assert!(status.pages[0].columns.as_ref().unwrap().sure);
        // One line says too little about where the columns are.
        assert!(!status.pages[1].columns.as_ref().unwrap().sure);
        assert_eq!(status.pages[1].columns.as_ref().unwrap().edges.len(), 12);
        let doubtful = bench.db(|db| records::all(db)).unwrap();
        let last = doubtful.last().unwrap();
        assert!(last.doubts.contains(&layout::Doubt::Fit));
        bench.db(|db| records::columns_fit(db, &["b".into()])).unwrap();
        let all = bench.db(|db| records::all(db)).unwrap();
        assert!(all.last().unwrap().doubts.is_empty());
        // A letter with a date and a phone is not one more page of it.
        let (mut words, _) = paper(&people[..1], false);
        words.retain(|w| w.t.contains('-') || w.t == "01/01/2024");
        words.iter_mut().for_each(|w| w.x = 0.9 - w.x);
        bench.db(|db| {
            db.execute("UPDATE scan_page SET words = ?1 WHERE id = 'b'", [json(&words).unwrap()]).unwrap();
            records::rebuild(db).unwrap();
        });
        let status = commands::status(&bench.shared).unwrap();
        assert!(status.pages[1].columns.is_none());
        assert_eq!(bench.db(|db| records::all(db)).unwrap().len(), 6);
    }

    #[test]
    fn any_words_on_any_lines_never_panic() {
        let mut dice = Dice(99);
        let bits = [
            "Last Name",
            "SalesProdu",
            "Member ID",
            "Effective D",
            "H12345678",
            "01/02/2024",
            "########",
            "Y",
            "a@b.co",
            "555-555-0100",
            "ł",
            "10/29/2026555-555-0100",
            "Unavailable",
            "É",
            "-",
            "Alder",
        ];
        for _ in 0..400 {
            let (mut words, lines) = paper(&[row("Alder", "Ada", "H10000001", "04/12/1950"); 4], true);
            for word in &mut words {
                if dice.roll(4) == 0 {
                    word.t = bits[dice.roll(bits.len() as u64) as usize].into();
                }
                if dice.roll(5) == 0 {
                    word.x = dice.roll(100) as f64 / 100.0;
                }
                if dice.roll(9) == 0 {
                    word.w = 0.3;
                }
                if dice.roll(7) == 0 {
                    word.alts = vec![bits[dice.roll(bits.len() as u64) as usize].into()];
                }
                if dice.roll(11) == 0 {
                    word.line = Some(dice.roll(9) as usize);
                }
            }
            let page = layout::Page { id: "a".into(), words, lines, ..Default::default() };
            let found = layout::find(&[page]);
            assert!(
                json(&found.columns).is_ok()
                    && found.columns.iter().flat_map(|c| &c.edges).all(|e| e.0.is_finite())
            );
        }
    }

    #[test]
    fn a_second_scan_finds_policies_without_a_number_or_with_a_cut_off_product() {
        let mut cut = row("Alder", "Ada", "H10000001", "04/12/1950");
        cut[2] = "HMO SNP DE";
        let mut none = row("Birch", "Bo", "", "05/01/1951");
        none[8] = "555-555-0101";
        none[9] = "bo@example.com";
        let bench = scanned(&[cut, none]);
        bench.db(|db| records::approve_clear(db, 2)).unwrap();
        assert_eq!(bench.finish(false, true).totals.policies_added, 2);
        cut[2] = "HMO SNP D";
        bench.start();
        put(&bench, "b", 1, &[cut, none], true);
        bench.confirm();
        for name in ["Ada Alder", "Bo Birch"] {
            let found = line(&bench, name);
            assert!(found.existing.is_some(), "{name} {found:?}");
            assert!(found.open > 0, "the user says whether it is the same policy");
        }
    }

    /// 200 pages of 30 lines. Set SCAN_TIMES to see how long each step takes.
    #[test]
    #[ignore = "slow in a debug build"]
    fn two_hundred_pages_stay_quick() {
        let numbers: Vec<String> = (0..6000).map(|i| format!("H{:08}", 10_000_000 + i / 2)).collect();
        let names: Vec<String> = (0..6000).map(|i| format!("Name{}", i / 2)).collect();
        let phones: Vec<String> =
            (0..6000).map(|i| format!("555-{:03}-{:04}", 200 + i / 2000, i / 2 % 10_000)).collect();
        let bench = Bench::new();
        bench.start();
        let clock = std::time::Instant::now();
        let mut times = vec![];
        for page in 0..200 {
            let rows: Vec<[&str; 12]> = (0..30)
                .map(|i| {
                    let at = page * 30 + i;
                    let mut out = row(&names[at], "Ada", &numbers[at], "04/12/1950");
                    out[8] = &phones[at];
                    out
                })
                .collect();
            let (words, lines) = paper(&rows, page == 0);
            bench.db(|db| {
                db.execute(
                    "INSERT INTO scan_page (id, scan_id, position, name, source_hash, file, wrapped, size, state, words, lines)
                     SELECT ?1, id, ?2, 'p', ?1, ?1, x'', 0, 'read', ?3, ?4 FROM scan",
                    params![format!("p{page}"), page as i64, json(&words).unwrap(), json(&lines).unwrap()],
                )
                .unwrap();
            });
        }
        bench.db(records::rebuild).unwrap();
        times.push(("rebuild", clock.elapsed()));
        confirm(&bench);
        times.push(("match", clock.elapsed()));
        let list = bench.list();
        times.push(("list", clock.elapsed()));
        assert_eq!(list.len(), 3000);
        bench.db(|db| records::detail(db, &list[1500].id)).unwrap();
        times.push(("one person", clock.elapsed()));
        bench.db(|db| records::settle(db, &list[1500].id, "record", true)).unwrap();
        times.push(("one answer", clock.elapsed()));
        let clear = list.iter().filter(|s| s.clear).count();
        bench.db(|db| records::approve_clear(db, clear)).unwrap();
        times.push(("approve", clock.elapsed()));
        let outcome = bench.finish(false, false);
        times.push(("add", clock.elapsed()));
        assert_eq!(outcome.totals.policies_added, clear * 2);
        if std::env::var("SCAN_TIMES").is_ok() {
            use std::io::Write;
            writeln!(std::io::stderr(), "{times:?}").unwrap();
        }
    }
}
