//! Invented spreadsheet prints that differ by a seed, to measure how often a value is wrong without a mark.
//! SCAN_SEEDS=1,2,3 cargo test random_prints -- --ignored --nocapture

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{Value, json};

/// What a measuring run found, on standard error.
macro_rules! say {
    ($($arg:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}

use super::{
    print::{
        Dice, EDGES, FIRSTS, HEADINGS, LASTS, PRODUCTS, Row, empty, reach, right_aligned,
        tests::{FIELDS, confirm, want},
    },
    tests::Bench,
    *,
};

struct Made {
    row: Row,
    person: usize,
}

fn pick<'a>(dice: &mut Dice, from: &[&'a str]) -> &'a str {
    from[dice.roll(from.len() as u64) as usize]
}

fn lines(dice: &mut Dice, count: usize) -> Vec<Made> {
    let caps = dice.roll(3) == 0;
    let mut out: Vec<Made> = vec![];
    let mut person = 0;
    let date = |dice: &mut Dice, from: u64, years: u64| {
        format!("{:02}/{:02}/{}", 1 + dice.roll(12), 1 + dice.roll(28), from + dice.roll(years))
    };
    while out.len() < count {
        let mut base = empty();
        let last = match dice.roll(12) {
            0 => format!("{} JR", pick(dice, &LASTS)),
            1 => format!("{}-{}", pick(dice, &LASTS), pick(dice, &LASTS)),
            2 => format!("{} {}", pick(dice, &["Van", "De La", "St"]), pick(dice, &LASTS)),
            3 => format!("{}{}", pick(dice, &["Mac", "Ill", "Fitz"]), pick(dice, &LASTS).to_lowercase()),
            _ => pick(dice, &LASTS).into(),
        };
        let first = match dice.roll(9) {
            0 => format!("{} {}", pick(dice, &FIRSTS), pick(dice, &["A", "J", "L", "M"])),
            _ => pick(dice, &FIRSTS).to_owned(),
        };
        base[0] = if caps { last.to_uppercase() } else { last };
        base[1] = if caps { first.to_uppercase() } else { first.clone() };
        base[8] = match dice.roll(14) {
            0 => "Unavailable".into(),
            1 => String::new(),
            _ => format!("{}-555-{:04}", 201 + dice.roll(780), dice.roll(10_000)),
        };
        base[10] = if dice.roll(16) == 0 { String::new() } else { date(dice, 1930, 30) };
        base[11] = if dice.roll(3) == 0 { "Y" } else { "N" }.into();
        let tidy =
            |t: &str| -> String { t.to_lowercase().chars().filter(char::is_ascii_alphabetic).collect() };
        let (f, l) = (tidy(&first), tidy(&base[0]));
        base[9] = match dice.roll(12) {
            0 => String::new(),
            1 => "Unavailable".into(),
            2 => format!("{:010}@vtext.com", 2_015_550_000 + dice.roll(9_999)),
            3 => format!("{f}.{l}.household@postbox.example.com"),
            4 => format!("{f}_{l}{}@mail.example.com", dice.roll(100)),
            5 => format!("{l}{}@example.net", 1930 + dice.roll(60)),
            6 if caps => format!("{f}{l}@example.com").to_uppercase(),
            _ => format!("{}{l}{}@example.com", &f[..1], dice.roll(99)),
        };
        base[3] = if dice.roll(14) == 0 {
            String::new()
        } else {
            format!("H{:08}", 10_000_000 + dice.roll(89_999_999))
        };
        if dice.roll(9) == 0
            && let Some(spouse) = out.last().map(|m| m.row.cells.clone())
        {
            (base[0], base[8], base[9]) = (spouse[0].clone(), spouse[8].clone(), spouse[9].clone());
            if let (0, Some(n)) = (dice.roll(2), spouse[3].get(1..).and_then(|n| n.parse::<u64>().ok())) {
                base[3] = format!("H{:08}", n + 1);
            }
        }
        let many = [1, 1, 1, 1, 2, 2, 3][dice.roll(7) as usize];
        for _ in 0..many {
            let mut c = base.clone();
            c[2] = pick(dice, &PRODUCTS).into();
            c[7] = date(dice, 2019, 6);
            c[4] = date(dice, 2019, 6);
            match dice.roll(7) {
                0 | 1 => c[5] = "Active Policy".into(),
                2 | 3 => {
                    c[5] = "Inactive Policy".into();
                    c[6] = date(dice, 2025, 1);
                }
                4 => {
                    c[5] = "Future Active Policy".into();
                    c[4] = "01/01/2099".into();
                }
                5 => {
                    c[5] = "Active Policy".into();
                    c[6] = "12/31/2099".into();
                }
                _ => c[5] = "Application".into(),
            }
            for at in [4, 6, 7] {
                if !c[at].is_empty() && dice.roll(30) == 0 {
                    c[at] = "########".into();
                }
            }
            if out.len() < count {
                out.push(Made { row: Row { cells: c, cut: [false; 12], page: 0 }, person });
            }
        }
        person += 1;
    }
    out
}

fn print(seed: u64) -> (Vec<u8>, Vec<Made>) {
    let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 77);
    for _ in 0..8 {
        dice.roll(2);
    }
    let per = 30;
    let mut made = lines(&mut dice, 2 * per);
    for (i, m) in made.iter_mut().enumerate() {
        m.row.page = i / per;
    }
    let font = ["Helvetica", "Arial", "Helvetica", "Verdana", "Tahoma"][dice.roll(5) as usize];
    let size = match font {
        "Verdana" => 24.0,
        "Tahoma" => 27.0,
        _ => 27.0 + dice.roll(5) as f64,
    };
    let turned = dice.roll(2) as usize;
    let pages: Vec<Value> = (0..2)
        .map(|at| {
            let some = |dice: &mut Dice, from: f64, to: f64| from + (to - from) * dice.roll(1000) as f64 / 1000.0;
            let gray = some(&mut dice, 0.0, 0.3);
            let mut drawn = vec![];
            let mut y = 130.0;
            let mut put = |cells: &[String; 12], bold: bool, y: f64| {
                let all: Vec<Value> = (0..12)
                    .filter(|i| !cells[*i].is_empty())
                    .map(|i| {
                        let end = right_aligned(i) && cells[i] != "########" && !bold;
                        let right = if right_aligned(i) { EDGES[i].1 } else { reach(cells, i) };
                        json!({ "x": if end { EDGES[i].1 - 5.0 } else { EDGES[i].0 + 5.0 }, "left": EDGES[i].0, "right": right,
                            "end": end, "text": cells[i], "gray": gray, "bold": bold })
                    })
                    .collect();
                drawn.push(json!({ "y": y, "cells": all }));
            };
            if at == 0 {
                put(&std::array::from_fn(|i| HEADINGS[i].to_owned()), true, y);
                y += 63.0;
            }
            for m in made.iter().filter(|m| m.row.page == at) {
                put(&m.row.cells, false, y);
                y += 63.0;
            }
            let top = some(&mut dice, -1.8, 1.8);
            let fades: Vec<[f64; 4]> = (0..4)
                .map(|_| {
                    [
                        some(&mut dice, 0.0, 3300.0),
                        some(&mut dice, 0.0, 2550.0),
                        some(&mut dice, 250.0, 900.0),
                        some(&mut dice, 0.35, 1.5),
                    ]
                })
                .collect();
            let smudges: Vec<[f64; 4]> = (0..dice.roll(3))
                .map(|_| [some(&mut dice, 200.0, 3200.0), some(&mut dice, 200.0, 2400.0), 80.0, 0.4])
                .collect();
            json!({
                "turn": if at == turned && dice.roll(2) == 0 { 90.0 } else { 0.0 }, "top": top,
                "bottom": top + some(&mut dice, -0.9, 0.9), "scale": some(&mut dice, 1.04, 1.13),
                "dx": some(&mut dice, -20.0, 70.0), "dy": some(&mut dice, 0.0, 70.0), "rows": drawn,
                "smudges": smudges, "edges": if dice.roll(2) == 0 { json!([[3287.0, 9.0]]) } else { json!([]) },
                "bow": some(&mut dice, -8.0, 8.0), "grain": some(&mut dice, 5.0, 45.0), "soft": dice.roll(4), "fades": fades,
            })
        })
        .collect();
    let spec = json!({ "size": size, "font": font, "seed": seed + 1, "pages": pages });
    (super::vision::test::sheet(&spec), made)
}

/// Which printed line each record is, in order. A line without a record was lost, or is on the list of unread ones.
fn align(found: &[BTreeMap<&str, Option<String>>], made: &[Made]) -> Vec<(Option<usize>, Option<usize>)> {
    let (n, m) = (found.len(), made.len());
    let alike = |a: usize, b: usize| {
        FIELDS.iter().filter(|f| found[a][**f].is_some() && found[a][**f] == want(&made[b].row, f)).count()
            as i64
    };
    let mut best = vec![vec![0i64; m + 1]; n + 1];
    for a in 0..n {
        for b in 0..m {
            best[a + 1][b + 1] = best[a][b + 1].max(best[a + 1][b]).max(best[a][b] + alike(a, b) + 1);
        }
    }
    let (mut a, mut b) = (n, m);
    let mut out = vec![];
    while a > 0 || b > 0 {
        if a > 0 && b > 0 && best[a][b] == best[a - 1][b - 1] + alike(a - 1, b - 1) + 1 {
            (a, b) = (a - 1, b - 1);
            out.push((Some(a), Some(b)));
        } else if a > 0 && best[a][b] == best[a - 1][b] {
            a -= 1;
            out.push((Some(a), None));
        } else {
            b -= 1;
            out.push((None, Some(b)));
        }
    }
    out.reverse();
    out
}

#[test]
#[ignore = "reads many pages, to measure"]
fn random_prints() {
    let seeds = std::env::var("SCAN_SEEDS").unwrap_or_else(|_| "1".into());
    let (mut sum, mut silent) = ([0usize; 5], vec![]);
    for seed in seeds.split(',').filter_map(|s| s.parse().ok()) {
        measure(seed, &mut sum, &mut silent);
    }
    say!("all seeds {seeds}: {sum:?}");
    for s in &silent {
        say!("  {s}");
    }
    if std::env::var("SCAN_STRICT").is_ok() {
        assert_eq!((sum[3], sum[4]), (0, 0), "silent mistakes and lost lines: {silent:#?}");
    }
}

/// Once the reader put the emails of this print in a column of its own, and lost all of them without a mark.
#[test]
fn a_random_print_has_no_silent_mistake() {
    let (mut sum, mut silent) = ([0usize; 5], vec![]);
    measure(36, &mut sum, &mut silent);
    assert_eq!((sum[3], sum[4]), (0, 0), "{sum:?} {silent:#?}");
    assert!(sum[0] * 10 >= (sum[0] + sum[1] + sum[2]) * 8, "{sum:?}");
}

/// Adds the values that are right, right and marked, wrong and marked, and wrong without a mark or people put
/// together or apart without a question, and the lines that were lost without being listed.
fn measure(seed: u64, sum: &mut [usize; 5], silent: &mut Vec<String>) {
    {
        super::vision::test::tape::part(&format!("seed{seed}"));
        let (pdf, made) = print(seed);
        if let Ok(dir) = std::env::var("SCAN_SAVE") {
            std::fs::write(format!("{dir}/{seed}.pdf"), &pdf).unwrap();
        }
        let bench = Bench::new();
        bench.scan(&[pdf]);
        let groups = bench.db(|db| records::groups(db)).unwrap();
        if groups.len() != 1 || !matches!(groups[0].kind, layout::Kind::Sheet) {
            say!(
                "seed {seed}: groups {:?}",
                groups.iter().map(|g| (g.kind, g.records, &g.headings)).collect::<Vec<_>>()
            );
            sum[3] += 1;
            silent.push(format!("seed {seed}: the print was not read as one spreadsheet"));
            return;
        }
        say!(
            "seed {seed}: {:?} of 12 columns, {:?}",
            groups[0].mapping.iter().flatten().count(),
            groups[0].headings
        );
        for w in groups[0].statuses.iter().chain(&groups[0].products) {
            say!("  word {:?} x{} cut {} -> {:?}", w.text, w.count, w.cut, w.meaning);
        }
        let cut: BTreeMap<String, bool> =
            groups[0].products.iter().map(|w| (w.text.clone(), w.cut)).collect();
        if groups[0].extra.carrier.is_empty() {
            confirm(&bench);
        }
        let all = bench.db(|db| records::all(db)).unwrap();
        let reads: Vec<Vec<fields::Read>> = all
            .iter()
            .map(|r| {
                let mut out = fields::read(&r.mapping, &r.cells, &Default::default(), &BTreeSet::new());
                out.extend(r.policy.clone());
                out
            })
            .collect();
        let values: Vec<BTreeMap<&str, Option<String>>> = reads
            .iter()
            .map(|all| {
                let of = |f: &str| all.iter().find(|r| r.field == f).and_then(|r| r.value.clone());
                FIELDS.iter().map(|f| (*f, of(f))).collect()
            })
            .collect();
        let t = bench.db(|db| accept::totals(db)).unwrap();
        say!("  {:?}", t.lines);
        let list = bench.list();
        let mut whose: HashMap<String, BTreeSet<usize>> = HashMap::new();
        let mut leads: HashMap<usize, BTreeSet<String>> = HashMap::new();
        let mut lost = 0;
        for (record, line) in align(&values, &made) {
            let (Some(a), Some(b)) = (record, line) else {
                lost += usize::from(record.is_none());
                say!(
                    "  no pair: record {:?} line {:?}",
                    record.map(|a| &values[a]),
                    line.map(|b| &made[b].row.cells)
                );
                continue;
            };
            whose.entry(all[a].lead.clone()).or_default().insert(made[b].person);
            leads.entry(made[b].person).or_default().insert(all[a].lead.clone());
            for field in FIELDS {
                let read = reads[a].iter().find(|r| r.field == field);
                let truth = want(&made[b].row, field);
                let asked =
                    field == "product" && read.is_some_and(|r| cut.get(&r.read).copied().unwrap_or(false));
                let marked = read.is_some_and(|r| !r.marks.is_empty())
                    || asked
                    || all[a].doubts.iter().any(|d| *d != layout::Doubt::Alone);
                match (values[a][field] == truth, marked) {
                    (true, false) => sum[0] += 1,
                    (true, true) => sum[1] += 1,
                    (false, true) => sum[2] += 1,
                    (false, false) => {
                        sum[3] += 1;
                        silent.push(format!(
                            "seed {seed}: {field}: read {:?} without a mark, expected {truth:?}, in the line {:?}",
                            values[a][field], made[b].row.cells
                        ));
                        say!(
                            "  {:?}",
                            all[a]
                                .cells
                                .iter()
                                .map(|c| (&c.text, c.spots.iter().map(|s| (s.x, s.w)).collect::<Vec<_>>()))
                                .collect::<Vec<_>>()
                        );
                        say!(
                            "  SILENT {field} {:?} read {:?} for {truth:?} in {:?}",
                            values[a][field],
                            read.map(|r| &r.read),
                            made[b].row.cells
                        );
                    }
                }
            }
        }
        sum[4] += lost.saturating_sub(t.lines.unread);
        if lost > t.lines.unread {
            silent.push(format!(
                "seed {seed}: {lost} printed lines have no record and {} are listed",
                t.lines.unread
            ));
        }
        for (lead, people) in whose.iter().filter(|w| w.1.len() > 1) {
            say!("  MERGED {people:?} {:?}", list.iter().find(|s| s.id == *lead).map(|s| &s.name));
            silent.push(format!("seed {seed}: people {people:?} were put together without a question"));
            sum[3] += 1;
        }
        for (person, ids) in leads.iter().filter(|l| l.1.len() > 1) {
            let clear = list.iter().filter(|s| ids.contains(&s.id) && s.clear).count();
            if clear > 1 {
                say!("  SPLIT {person} {clear}");
                silent.push(format!("seed {seed}: person {person} was split in {clear} without a question"));
                sum[3] += 1;
            }
        }
        say!(
            "  sum right {} right+marked {} wrong+marked {} SILENT {} lost {}",
            sum[0],
            sum[1],
            sum[2],
            sum[3],
            sum[4]
        );
    }
}
