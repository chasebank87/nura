//! Photos of a spreadsheet on a computer screen, taken with a phone or a tablet: browser and spreadsheet chrome
//! around the cells, hidden columns, a screen's moiré, a lens that leans and a last row that is cut off. Everyone in
//! these pictures is invented, and their member IDs start with a Y, which no carrier uses.
//!
//! The pictures are drawn by Swift (macos/ScanTest.swift) from a plain list of rectangles and texts made here, then
//! photographed: put on a skewed quad, blurred, with moiré, noise and a bezel.
//!
//! SCAN_SCREEN_SAVE=<folder> keeps the drawn pictures. SCAN_SCREEN_PHOTO and SCAN_SCREEN_TRUTH measure a real photo
//! that never enters the repository; only totals are printed.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{
    layout::{Cell, Doubt, plain},
    print::Dice,
    tests::Bench,
    *,
};

/// What a measuring run found, on standard error.
macro_rules! say {
    ($($arg:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}

/// The columns of the photographed list, in the order the truth keeps them.
pub const COLUMNS: [&str; 10] =
    ["last", "first", "id", "zip", "county", "address", "address2", "address3", "city", "state"];

/// What the photographed list holds.
#[derive(Clone, Debug, Default)]
pub struct Truth {
    pub rows: Vec<TruthRow>,
    /// Columns that are in the picture at all.
    pub shown: Vec<usize>,
    /// Columns that the edge of the screen cuts, so their values can't be read whole.
    pub partial: Vec<usize>,
}

#[derive(Clone, Debug)]
pub struct TruthRow {
    pub cells: [String; 10],
    /// The row is cut off by the edge of the screen or the picture, so nobody can read all of it.
    pub cut: bool,
}

/// Which truth column a heading names. Spreadsheets shorten these in many ways.
fn column_of(heading: &str) -> Option<usize> {
    let h = plain(heading);
    let has = |s: &str| h.contains(s);
    Some(if has("last") {
        0
    } else if has("first") {
        1
    } else if has("zip") || has("postal") {
        3
    } else if has("cnty") || has("county") {
        4
    } else if has("address3") || has("addr3") || has("line3") {
        7
    } else if has("address2") || has("addr2") || has("line2") {
        6
    } else if has("address") || has("addr") || has("street") {
        5
    } else if has("city") {
        8
    } else if has("state") || h == "st" {
        9
    } else if h.ends_with("id") || has("member") || has("humana") {
        2
    } else {
        return None;
    })
}

fn same(a: &str, b: &str) -> bool {
    let tidy = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ").to_uppercase();
    tidy(a) == tidy(b)
}

/// Counts for one column: right, right and marked, wrong and marked, wrong without a mark, missed (printed and not
/// read), and a value from another row without a mark.
#[derive(Clone, Copy, Debug, Default)]
pub struct Counts {
    pub right: usize,
    pub right_marked: usize,
    pub wrong_marked: usize,
    pub silent: usize,
    pub missed: usize,
    pub other_row: usize,
}

#[derive(Debug, Default)]
pub struct Report {
    pub words: usize,
    /// Printed values whose every word the reader saw somewhere on the page, of all printed values.
    pub ocr_seen: [usize; 10],
    pub ocr_all: [usize; 10],
    pub groups: Vec<(layout::Kind, usize)>,
    /// Truth column of each heading of the biggest group, and the field it is matched to.
    pub headings: Vec<(Option<usize>, Option<String>)>,
    pub records: usize,
    pub paired: usize,
    /// Printed rows with a name that no record has.
    pub lost: usize,
    /// Records that no printed row has, such as chrome read as a row.
    pub extra: usize,
    pub columns: [Counts; 10],
    /// Rows that had a value of another row, marked or not.
    pub shifted_rows: usize,
    /// Rows that had a wrong value without any mark.
    pub silent_rows: usize,
}

impl Report {
    pub fn silent(&self) -> usize {
        self.columns.iter().map(|c| c.silent).sum()
    }

    pub fn say(&self, name: &str) {
        say!("{name}: {} words read, groups {:?}", self.words, self.groups);
        let heads: Vec<String> = self
            .headings
            .iter()
            .map(|(c, f)| format!("{}->{}", c.map_or("?", |c| COLUMNS[c]), f.as_deref().unwrap_or("-")))
            .collect();
        say!("  headings {}", heads.join(" "));
        say!(
            "  records {} paired {} lost {} extra {} rows with a value of another row {} rows with a silent mistake {}",
            self.records,
            self.paired,
            self.lost,
            self.extra,
            self.shifted_rows,
            self.silent_rows
        );
        say!("  column     ocr-seen  right  right+mark  wrong+mark  SILENT  missed  other-row");
        for (at, c) in self.columns.iter().enumerate() {
            say!(
                "  {:<9} {:>4}/{:<4} {:>6} {:>10} {:>11} {:>7} {:>7} {:>9}",
                COLUMNS[at],
                self.ocr_seen[at],
                self.ocr_all[at],
                c.right,
                c.right_marked,
                c.wrong_marked,
                c.silent,
                c.missed,
                c.other_row
            );
        }
    }
}

/// Which printed row each record is, by the order of both and how many of their values agree.
fn pair(found: &[Vec<Option<String>>], truth: &Truth) -> Vec<(Option<usize>, Option<usize>)> {
    let (n, m) = (found.len(), truth.rows.len());
    let alike = |a: usize, b: usize| -> i64 {
        (0..10)
            .map(|c| {
                let t = &truth.rows[b].cells[c];
                let hit = found[a][c].as_deref().is_some_and(|f| !t.is_empty() && same(f, t));
                i64::from(hit) * if c < 2 { 8 } else { 2 }
            })
            .sum::<i64>()
            // The same person on a whole row and on the cut row below goes with the whole one.
            .saturating_sub(i64::from(truth.rows[b].cut))
            .max(0)
    };
    let mut best = vec![vec![0i64; m + 1]; n + 1];
    for a in 0..n {
        for b in 0..m {
            let both = best[a][b] + alike(a, b);
            best[a + 1][b + 1] = best[a][b + 1].max(best[a + 1][b]).max(both);
        }
    }
    let (mut a, mut b) = (n, m);
    let mut out = vec![];
    while a > 0 || b > 0 {
        if a > 0 && b > 0 && alike(a - 1, b - 1) > 0 && best[a][b] == best[a - 1][b - 1] + alike(a - 1, b - 1)
        {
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

fn marked(cell: &Cell, doubts: &[Doubt]) -> bool {
    cell.sure < 0.8
        || cell.once
        || cell.crosses
        || cell.between
        || cell.cut
        || cell.unread
        || !cell.alts.is_empty()
        || doubts.iter().any(|d| *d != Doubt::Alone)
}

/// Why a value is marked or wrong, without its text: SCAN_SCREEN_WHY=1 prints this for each one.
fn why(got: &Cell, want: &str, doubts: &[Doubt]) -> String {
    let (g, w) = (plain(&got.text), plain(want));
    let how = if !want.is_empty() && same(&got.text, want) {
        "right"
    } else if w.is_empty() {
        "wrong, printed empty"
    } else if w.contains(&g) {
        "wrong, part of it"
    } else if g.contains(&w) {
        "wrong, more than it"
    } else {
        "wrong"
    };
    let shape: String = got
        .text
        .chars()
        .map(|c| match c {
            '0'..='9' => 'd',
            c if c.is_ascii_alphabetic() => 'a',
            c if c.is_alphabetic() => 'U',
            ' ' => '_',
            c => c,
        })
        .collect();
    let flags = [
        ("unsure", got.sure < 0.8),
        ("once", got.once),
        ("crosses", got.crosses),
        ("between", got.between),
        ("cut", got.cut),
        ("unread", got.unread),
        ("alts", !got.alts.is_empty()),
        ("doubt", doubts.iter().any(|d| *d != Doubt::Alone)),
    ];
    let on: Vec<&str> = flags.iter().filter(|f| f.1).map(|f| f.0).collect();
    format!("{how}, shape {shape}, marks {}", on.join(","))
}

/// Scans one picture and compares what was found with what it shows. Prints nothing.
pub fn measure(picture: &[u8], truth: &Truth) -> Report {
    measure_all(&[picture.to_vec()], truth)
}

/// Scans pictures together, in order, and compares what was found with the rows they show, in order.
pub fn measure_all(pictures: &[Vec<u8>], truth: &Truth) -> Report {
    let bench = Bench::new();
    bench.scan(pictures);
    let mut report = Report::default();
    // What the reader saw, as plain words.
    let words: Vec<layout::Word> = bench.db(|db| {
        let all: Vec<String> = db
            .prepare("SELECT coalesce(words, '[]') FROM scan_page")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        all.iter().flat_map(|w| from_json::<Vec<layout::Word>>(w).unwrap()).collect()
    });
    report.words = words.len();
    if std::env::var("SCAN_SCREEN_STAGES").is_ok() {
        stages(&words, truth);
    }
    let seen: std::collections::BTreeSet<String> = words.iter().map(|w| plain(&w.t)).collect();
    for row in &truth.rows {
        for (at, value) in row.cells.iter().enumerate() {
            if value.is_empty() || row.cut || truth.partial.contains(&at) {
                continue;
            }
            report.ocr_all[at] += 1;
            if value.split_whitespace().all(|w| plain(w).is_empty() || seen.contains(&plain(w))) {
                report.ocr_seen[at] += 1;
            }
        }
    }
    let groups = bench.db(|db| records::groups(db)).unwrap();
    report.groups = groups.iter().map(|g| (g.kind, g.records)).collect();
    let Some(group) = groups.iter().max_by_key(|g| g.records) else {
        report.lost = truth.rows.iter().filter(|r| !r.cut && !r.cells[0].is_empty()).count();
        return report;
    };
    let which: Vec<Option<usize>> = group.headings.iter().map(|h| column_of(h)).collect();
    report.headings = which.iter().copied().zip(group.mapping.iter().cloned()).collect();
    let all = bench.db(|db| records::all(db)).unwrap();
    let all: Vec<&records::Record> = all.iter().filter(|r| r.signature == group.signature).collect();
    report.records = all.len();
    // Each record as the ten columns of the truth.
    let found: Vec<Vec<Option<String>>> = all
        .iter()
        .map(|r| {
            let mut out = vec![None; 10];
            for (cell, at) in r.cells.iter().zip(&which) {
                if let Some(at) = at
                    && !cell.spots.is_empty()
                {
                    out[*at] = Some(cell.text.clone());
                }
            }
            out
        })
        .collect();
    let cell_of = |record: &records::Record, column: usize| -> Option<Cell> {
        which.iter().position(|w| *w == Some(column)).and_then(|i| record.cells.get(i).cloned())
    };
    for (a, b) in pair(&found, truth) {
        match (a, b) {
            (Some(a), None) => {
                report.extra += 1;
                if std::env::var("SCAN_SCREEN_WHY").is_ok() {
                    let cells: Vec<&Cell> = all[a].cells.iter().filter(|c| !c.spots.is_empty()).collect();
                    let marked = cells.iter().filter(|c| marked(c, &all[a].doubts) || c.hidden).count();
                    say!("  extra record {a}: {} values, {marked} marked", cells.len());
                }
            }
            (None, Some(b)) => {
                let row = &truth.rows[b];
                if !row.cut && !row.cells[0].is_empty() {
                    report.lost += 1;
                    if std::env::var("SCAN_SCREEN_WHY").is_ok() {
                        let twin = b > 0 && truth.rows[b - 1].cells[..2] == row.cells[..2]
                            || truth.rows.get(b + 1).is_some_and(|n| n.cells[..2] == row.cells[..2]);
                        let filled = row.cells.iter().filter(|c| !c.is_empty()).count();
                        say!("  lost row {b}: {filled} values, the same name beside it {twin}");
                    }
                }
            }
            (Some(a), Some(b)) => {
                report.paired += 1;
                let row = &truth.rows[b];
                let (mut shifted, mut silent) = (false, false);
                // `column` indexes the truth row, the report and COLUMNS together, so a range reads clearest.
                #[allow(clippy::needless_range_loop)]
                for column in 0..10 {
                    let want = &row.cells[column];
                    let cell = cell_of(all[a], column);
                    let got = cell.as_ref().filter(|c| !c.spots.is_empty());
                    let c = &mut report.columns[column];
                    let whole = !row.cut && !truth.partial.contains(&column);
                    let Some(got) = got else {
                        if !want.is_empty() && whole && truth.shown.contains(&column) {
                            c.missed += 1;
                        }
                        continue;
                    };
                    let mark = marked(got, &all[a].doubts) || got.hidden;
                    let right = !want.is_empty() && same(&got.text, want);
                    // A value that another row near this one has.
                    let other = !right
                        && (b.saturating_sub(4)..(b + 5).min(truth.rows.len()))
                            .any(|o| o != b && same(&got.text, &truth.rows[o].cells[column]));
                    shifted |= other;
                    if std::env::var("SCAN_SCREEN_WHY").is_ok() && (mark || !right) {
                        say!("  {} row {b}: {}", COLUMNS[column], why(got, want, &all[a].doubts));
                    }
                    match (right, mark) {
                        (true, false) => c.right += 1,
                        (true, true) => c.right_marked += 1,
                        (false, true) => c.wrong_marked += 1,
                        (false, false) => {
                            c.silent += 1;
                            silent = true;
                            if other {
                                c.other_row += 1;
                            }
                        }
                    }
                }
                report.shifted_rows += usize::from(shifted);
                report.silent_rows += usize::from(silent);
            }
            (None, None) => {}
        }
    }
    report
}

/// Reads a truth kept outside the repository: a row number, then the ten columns, by tabs. A row number with a "!"
/// after it is cut off.
fn truth_from(text: &str) -> Truth {
    let rows = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let mut parts = line.split('\t');
            let number = parts.next().unwrap_or_default();
            let cells: Vec<String> = parts.map(|p| p.trim().to_owned()).collect();
            TruthRow {
                cells: std::array::from_fn(|i| cells.get(i).cloned().unwrap_or_default()),
                cut: number.ends_with('!'),
            }
        })
        .collect();
    Truth { rows, shown: (0..10).collect(), partial: vec![] }
}

/// A real photo of a screen, measured against a truth made by looking at it. Both stay outside the repository, and
/// only totals are printed: SCAN_SCREEN_PHOTO=<jpeg> SCAN_SCREEN_TRUTH=<tsv>.
#[test]
#[ignore = "needs a photo that is not in the repository"]
fn a_real_photo_of_a_screen() {
    let (Ok(photo), Ok(truth)) = (std::env::var("SCAN_SCREEN_PHOTO"), std::env::var("SCAN_SCREEN_TRUTH"))
    else {
        say!("SCAN_SCREEN_PHOTO and SCAN_SCREEN_TRUTH are not set");
        return;
    };
    vision::test::tape::part("real_screen");
    let truth = truth_from(&std::fs::read_to_string(truth).unwrap());
    let report = measure(&std::fs::read(photo).unwrap(), &truth);
    report.say("real photo");
}

/// Where the reading goes wrong for one photo, by column: words found below each heading, in order, are paired
/// with the printed rows that have a value there. Then each value's line is compared with the line of its row's
/// last name, as the plain lines of a table find it and as the printed ink finds it. Prints totals only.
fn stages(words: &[layout::Word], truth: &Truth) {
    let lines = layout::lines(words);
    let mut plain_line = vec![usize::MAX; words.len()];
    for (at, line) in lines.iter().enumerate() {
        for w in &line.words {
            plain_line[w.i] = at;
        }
    }
    let p: Vec<String> = words.iter().map(|w| plain(&w.t)).collect();
    // The word before another one on its plain line.
    let before = |i: usize| -> Option<usize> {
        let line = &lines[plain_line[i]];
        let at = line.words.iter().position(|w| w.i == i)?;
        at.checked_sub(1).map(|b| line.words[b].i)
    };
    // The first word of a heading such as "Resident City", which may be on a plain line of its own.
    let start = |i: usize, lead: &str| {
        before(i).filter(|b| p[*b] == lead).unwrap_or_else(|| {
            let w = &words[i];
            (0..words.len())
                .find(|j| {
                    let o = &words[*j];
                    p[*j] == lead
                        && (o.middle() - w.middle()).abs() < 1.5 * w.h
                        && (0.0..0.02).contains(&(w.x - o.right()))
                })
                .unwrap_or(i)
        })
    };
    let find = |name: &str| {
        (0..words.len()).filter(|i| p[*i] == name).min_by(|a, b| words[*a].y.total_cmp(&words[*b].y))
    };
    let mut heads: Vec<Option<usize>> = vec![None; 10];
    heads[0] = find("mbrlastname");
    heads[1] = find("mbrfirstname");
    heads[2] = find("humana");
    heads[3] = find("zipcd").map(|i| start(i, "mail"));
    heads[4] = find("cnty").map(|i| start(i, "mail"));
    let mut addresses: Vec<usize> = (0..words.len()).filter(|i| p[*i] == "address").collect();
    addresses.sort_by(|a, b| words[*a].x.total_cmp(&words[*b].x));
    for (k, at) in addresses.iter().take(3).enumerate() {
        heads[5 + k] = Some(start(*at, "resident"));
    }
    heads[8] = find("city").map(|i| start(i, "resident"));
    heads[9] = find("state").map(|i| start(i, "resident"));
    say!(
        "  stage headings: {} of 10 found on {} plain lines; {} plain lines in all",
        heads.iter().flatten().count(),
        {
            let mut l: Vec<usize> = heads.iter().flatten().map(|i| plain_line[*i]).collect();
            l.sort_unstable();
            l.dedup();
            l.len()
        },
        lines.len()
    );
    if let (Some(a), Some(b)) = (heads[0], heads[9]) {
        say!(
            "  stage lean: the heading drops {:.1} letter heights from the first to the last column",
            (words[b].middle() - words[a].middle()) / words[a].h
        );
    }
    if std::env::var("SCAN_SCREEN_GEOMETRY").is_ok() {
        for (c, h) in heads.iter().enumerate() {
            if let Some(h) = h {
                say!("  head {} x {:.3} y {:.3}", COLUMNS[c], words[*h].x, words[*h].y);
            }
        }
        let mut hist: BTreeMap<i64, usize> = BTreeMap::new();
        for w in words.iter().filter(|w| w.y > 0.2) {
            *hist.entry((w.x * 100.0).round() as i64).or_default() += 1;
        }
        say!("  word starts by x%: {hist:?}");
    }
    // Chrome: what stands above the headings, left of the first column, and below the sheet.
    let top = heads.iter().flatten().map(|h| words[*h].y).fold(f64::INFINITY, f64::min) - 0.01;
    let first = heads[0].map_or(0.0, |h| words[h].x) - 0.02;
    let bottom =
        (0..words.len()).filter(|i| p[*i] == "sheet").map(|i| words[i].y).fold(f64::INFINITY, f64::min);
    let above = words.iter().filter(|w| w.y < top).count();
    let left = words.iter().filter(|w| w.y >= top && w.x < first).count();
    let below = words.iter().filter(|w| w.y >= bottom - 0.005).count();
    say!(
        "  stage chrome: {above} words above the headings, {left} in the row numbers, {below} at the sheet tabs and below"
    );
    let mut order: Vec<(f64, usize)> =
        heads.iter().enumerate().filter_map(|(c, h)| h.map(|h| (words[h].x, c))).collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    // The first word of each value in a column, from the top down.
    let mut values: Vec<Vec<usize>> = vec![vec![]; 10];
    for (k, (x, c)) in order.iter().enumerate() {
        // Columns lean in a photo, so a value can start a little left of its heading.
        let right = order.get(k + 1).map_or(1.0, |n| n.0) - 0.02;
        let head = &words[heads[*c].unwrap()];
        let chrome = ["sheet", "workbook", "statistics"];
        let mut inside: Vec<usize> = (0..words.len())
            .filter(|i| {
                let w = &words[*i];
                w.x >= x - 0.02
                    && w.x < right
                    && w.middle() > head.middle() + 0.6 * head.h
                    && (*c > 1 || w.t.chars().any(char::is_alphabetic))
                    && !chrome.contains(&p[*i].as_str())
                    && w.y < bottom - 0.005
            })
            .collect();
        inside.sort_by(|a, b| words[*a].middle().total_cmp(&words[*b].middle()));
        for i in inside {
            match values[*c].last() {
                Some(l) if (words[*l].middle() - words[i].middle()).abs() < 0.5 * words[i].h => {
                    if words[i].x < words[*l].x {
                        *values[*c].last_mut().unwrap() = i;
                    }
                }
                _ => values[*c].push(i),
            }
        }
    }
    let rows: Vec<Vec<Option<usize>>> = (0..10)
        .map(|c| {
            let printed: Vec<usize> =
                (0..truth.rows.len()).filter(|r| !truth.rows[*r].cells[c].is_empty()).collect();
            let mut out = vec![None; truth.rows.len()];
            for (r, w) in printed.iter().zip(&values[c]) {
                out[*r] = Some(*w);
            }
            if printed.len() != values[c].len() {
                say!(
                    "  stage column {}: {} values below its heading, {} printed",
                    COLUMNS[c],
                    values[c].len(),
                    printed.len()
                );
            }
            out
        })
        .collect();
    say!("  stage rows: values on the plain line / ink line of their row's last name, of all");
    for c in 1..10 {
        let (mut plain_same, mut ink_same, mut all, mut wrong_plain, mut wrong_ink) = (0, 0, 0, 0, 0);
        for r in 0..truth.rows.len() {
            let (Some(anchor), Some(value)) = (rows[0][r], rows[c][r]) else { continue };
            if truth.rows[r].cut {
                continue;
            }
            all += 1;
            plain_same += usize::from(plain_line[anchor] == plain_line[value]);
            ink_same += usize::from(words[anchor].line.is_some() && words[anchor].line == words[value].line);
            // The value is on the line of another row's name.
            let other = |line: &dyn Fn(usize) -> Option<usize>| {
                (0..truth.rows.len()).any(|o| {
                    o != r && rows[0][o].is_some_and(|a| line(a).is_some() && line(a) == line(value))
                })
            };
            wrong_plain += usize::from(other(&|i| Some(plain_line[i])));
            wrong_ink += usize::from(other(&|i| words[i].line));
        }
        say!(
            "    {:<9} plain {:>2}/{:<2} (on another row's line {:>2})  ink {:>2}/{:<2} (on another row's line {:>2})",
            COLUMNS[c],
            plain_same,
            all,
            wrong_plain,
            ink_same,
            all,
            wrong_ink
        );
    }
}

// The generator

/// What kind of screen is photographed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// Excel for the web in a browser on an iPad, held in landscape: the design target.
    ExcelWeb,
    GoogleSheets,
    DesktopExcel,
    /// Excel for the web in dark mode.
    Dark,
    /// An iPhone held upright: only the first columns fit.
    Portrait,
    /// Scrolled down, so the row of headings is off the screen.
    Scrolled,
    /// Apple Numbers on a Mac with the table chosen, so its row numbers and column letters show, and the format
    /// pane on the right.
    Numbers,
    /// Apple Numbers with nothing chosen: no row numbers and no column letters.
    NumbersPlain,
}

/// What else differs in a photo, for screens the reader was not tuned on. The default changes nothing.
#[derive(Clone, Copy, Debug)]
pub struct Twist {
    /// Screen dots for each dot of the drawing: 0.8 is a 1080p screen, 1.6 a 4K one.
    pub scale: f64,
    /// The spreadsheet's zoom: 0.7 draws cells and text smaller, and more rows fit.
    pub zoom: f64,
    /// Turn, narrowing and side lean of the photo, in place of the random ones.
    pub lean: Option<[f64; 3]>,
    /// Rows filled with colours.
    pub fills: bool,
    /// The first column is frozen and the sheet is scrolled right, so the next two columns are out of view.
    pub frozen: bool,
    /// A title merged across the top, and counties merged down over two people who share one, centered.
    pub merged: bool,
    /// The shadow of a hand over the lower left.
    pub shadow: bool,
    /// How far the screen sits right of the middle of the photo, as a part of the photo's width. Below zero the
    /// photo cuts off the row numbers, as the owner's photo of a list on a laptop did.
    pub aside: f64,
}

impl Default for Twist {
    fn default() -> Self {
        Self {
            scale: 1.0,
            zoom: 1.0,
            lean: None,
            fills: false,
            frozen: false,
            merged: false,
            shadow: false,
            aside: 0.0,
        }
    }
}

type Rgb = [u8; 3];

struct Theme {
    page: Rgb,
    text: Rgb,
    grid: Rgb,
    head: Rgb,
    head_text: Rgb,
    bar: Rgb,
    bar_text: Rgb,
    accent: Rgb,
    /// The column of the chosen cell, at the top.
    lit: Rgb,
    font: &'static str,
}

impl Look {
    fn theme(self) -> Theme {
        let excel = Theme {
            page: [255, 255, 255],
            text: [20, 20, 20],
            grid: [218, 220, 224],
            head: [245, 245, 245],
            head_text: [80, 80, 80],
            bar: [243, 242, 241],
            bar_text: [50, 50, 50],
            accent: [16, 124, 65],
            lit: [198, 230, 206],
            font: "Helvetica",
        };
        match self {
            Self::GoogleSheets => Theme {
                grid: [226, 227, 227],
                head: [248, 249, 250],
                head_text: [95, 99, 104],
                bar: [249, 251, 253],
                accent: [26, 115, 232],
                lit: [211, 227, 253],
                font: "Arial",
                ..excel
            },
            Self::DesktopExcel => Theme {
                grid: [212, 212, 212],
                head: [238, 238, 238],
                bar: [33, 115, 70],
                bar_text: [255, 255, 255],
                font: "Helvetica Neue",
                ..excel
            },
            Self::Dark => Theme {
                page: [31, 31, 31],
                text: [228, 228, 228],
                grid: [62, 62, 62],
                head: [43, 43, 43],
                head_text: [190, 190, 190],
                bar: [41, 41, 41],
                bar_text: [220, 220, 220],
                lit: [40, 90, 60],
                ..excel
            },
            _ => excel,
        }
    }
}

/// Things to draw, in screen dots from the top left.
#[derive(Default)]
struct Ops(Vec<Value>);

impl Ops {
    fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, c: Rgb) {
        self.0.push(json!({ "k": "rect", "r": [x, y, w, h], "c": c }));
    }

    fn frame(&mut self, x: f64, y: f64, w: f64, h: f64, c: Rgb, width: f64) {
        self.0.push(json!({ "k": "box", "r": [x, y, w, h], "c": c, "w": width }));
    }

    fn line(&mut self, x1: f64, y1: f64, x2: f64, y2: f64, c: Rgb, width: f64) {
        self.0.push(json!({ "k": "line", "p": [x1, y1, x2, y2], "c": c, "w": width }));
    }

    #[allow(clippy::too_many_arguments)]
    /// Text with its baseline at y. `align` is 0 for left, 1 for centered and 2 for right.
    fn text(
        &mut self,
        x: f64,
        y: f64,
        size: f64,
        t: &str,
        c: Rgb,
        font: &str,
        align: u8,
        clip: Option<[f64; 4]>,
    ) {
        let mut op = json!({ "k": "text", "x": x, "y": y, "s": size, "t": t, "c": c, "f": font,
            "end": align == 2, "mid": align == 1 });
        if let Some(clip) = clip {
            op["clip"] = json!(clip);
        }
        self.0.push(op);
    }
}

const STREETS: [&str; 16] = [
    "WILLOW",
    "HARBOR",
    "QUAIL RUN",
    "LANTERN",
    "BIRCHWOOD",
    "COPPER HILL",
    "MEADOWLARK",
    "STILLWATER",
    "FOXGLOVE",
    "TIMBERLINE",
    "ORCHARD VIEW",
    "BRAMBLE",
    "SPARROW",
    "WESTWIND",
    "MILLSTONE",
    "HEATHER",
];
const SUFFIXES: [&str; 7] = ["RD", "DR", "ST", "AVE", "CT", "LN", "WAY"];
/// Invented places: zip, county, city and state.
const PLACES: [(&str, &str, &str, &str); 12] = [
    ("45901", "ALDER", "BRAMBLEFORD", "OH"),
    ("45902", "ALDER", "OAKHOLLOW", "OH"),
    ("45917", "BIRCH", "FENWICK FALLS", "OH"),
    ("45933", "CEDAR", "MILLBROOK", "OH"),
    ("45948", "CEDAR", "ASHGROVE", "OH"),
    ("45960", "DUNMORE", "RIVERBEND", "OH"),
    ("60911", "ELMWOOD", "STONEHAVEN", "IL"),
    ("60924", "ELMWOOD", "PINECREST", "IL"),
    ("60937", "FARROW", "LAKE TEMPLETON", "IL"),
    ("46912", "GARNET", "NORTH QUIMBY", "IN"),
    ("41908", "HAZEL", "SALTONSTALL", "KY"),
    ("45971", "IVYDALE", "HAVERFORD MILLS", "OH"),
];

/// Invented member IDs start with a Y. An X would read as a masked digit, as in XXX-XX-1234.
fn member(dice: &mut Dice) -> String {
    format!("Y{:08}", dice.roll(100_000_000))
}

/// Rows of a customer list as the owner's sheet has them: sorted by last name, in capitals, with people who have
/// only a name, people twice, and addresses split over two columns.
pub fn people(dice: &mut Dice, count: usize) -> Vec<[String; 10]> {
    let mut lasts: Vec<String> =
        (0..count).map(|_| super::print::LASTS[dice.roll(44) as usize].to_uppercase()).collect();
    lasts.sort();
    let mut out: Vec<[String; 10]> = vec![];
    for last in lasts {
        if out.len() >= count {
            break;
        }
        let first = super::print::FIRSTS[dice.roll(40) as usize].to_uppercase();
        let mut row: [String; 10] = std::array::from_fn(|_| String::new());
        row[0] = if dice.roll(12) == 0 { format!("{last} JR") } else { last };
        row[1] = first;
        if dice.roll(4) != 0 {
            let place = PLACES[dice.roll(PLACES.len() as u64) as usize];
            row[2] = member(dice);
            row[3] = place.0.into();
            row[4] = place.1.to_uppercase();
            let street = format!(
                "{} {} {}",
                1 + dice.roll(9_000),
                STREETS[dice.roll(16) as usize],
                SUFFIXES[dice.roll(7) as usize]
            );
            match dice.roll(14) {
                0 => {
                    row[5] = format!("APT {}", 1 + dice.roll(40));
                    row[6] = street;
                }
                1 => row[5] = format!("{street} APT {}", 1 + dice.roll(90)),
                _ => row[5] = street,
            }
            // Some rows have an address and no zip, county or city.
            if dice.roll(16) == 0 {
                (row[3], row[4]) = (String::new(), String::new());
            } else {
                row[8] = place.2.into();
                row[9] = place.3.into();
            }
        }
        out.push(row.clone());
        // The same person twice, or a spouse at the same address.
        match dice.roll(9) {
            0 => out.push(row),
            1 if !row[2].is_empty() => {
                row[1] = super::print::FIRSTS[dice.roll(40) as usize].to_uppercase();
                row[2] = member(dice);
                out.push(row);
            }
            _ => {}
        }
    }
    out.truncate(count);
    out
}

/// A sheet column: its letter, heading, the truth column it holds and its width in dots.
struct Column {
    letter: &'static str,
    heading: &'static str,
    holds: usize,
    width: f64,
}

fn columns(look: Look) -> Vec<Column> {
    let heads: [&str; 10] = match look {
        Look::GoogleSheets => [
            "Last Name",
            "First Name",
            "Member ID",
            "Zip",
            "County",
            "Address",
            "Address 2",
            "Address 3",
            "City",
            "State",
        ],
        Look::Numbers | Look::NumbersPlain => [
            "Last Name",
            "First Name",
            "Member ID",
            "ZIP Code",
            "County",
            "Street Address",
            "Address 2",
            "Address 3",
            "City",
            "ST",
        ],
        _ => [
            "MbrLastName",
            "MbrFirstName",
            "Humana ID",
            "Mail ZipCd",
            "Mail Cnty",
            "Resident Address",
            "Resident Address 2",
            "Resident Address 3",
            "Resident City",
            "Resident State",
        ],
    };
    // Excel lists hide the columns between, as the owner's does.
    let letters: [&str; 10] = match look {
        Look::GoogleSheets | Look::Numbers | Look::NumbersPlain => {
            ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J"]
        }
        _ => ["A", "B", "E", "S", "T", "U", "V", "W", "X", "Y"],
    };
    let widths = [290.0, 172.0, 148.0, 130.0, 184.0, 362.0, 356.0, 216.0, 258.0, 150.0];
    // Numbers leaves room for its format pane on the right.
    let narrow = if matches!(look, Look::Numbers | Look::NumbersPlain) { 0.8 } else { 1.0 };
    (0..10)
        .map(|i| Column { letter: letters[i], heading: heads[i], holds: i, width: widths[i] * narrow })
        .collect()
}

/// A screen drawn, and what it shows.
pub struct Screen {
    pub spec: Value,
    pub truth: Truth,
}

/// Solves a homography from four points to four points: x' = (h0 x + h1 y + h2) / (h6 x + h7 y + 1).
fn homography(from: [[f64; 2]; 4], to: [[f64; 2]; 4]) -> [f64; 9] {
    let mut m = [[0.0f64; 9]; 8];
    for i in 0..4 {
        let ([x, y], [u, v]) = (from[i], to[i]);
        m[2 * i] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
        m[2 * i + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
    }
    for i in 0..8 {
        let pivot = (i..8).max_by(|a, b| m[*a][i].abs().total_cmp(&m[*b][i].abs())).unwrap();
        m.swap(i, pivot);
        for k in 0..8 {
            if k != i {
                let f = m[k][i] / m[i][i];
                let row = m[i];
                m[k].iter_mut().zip(row).for_each(|(a, b)| *a -= f * b);
            }
        }
    }
    let h: Vec<f64> = (0..8).map(|i| m[i][8] / m[i][i]).collect();
    [h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], 1.0]
}

fn apply(h: &[f64; 9], x: f64, y: f64) -> (f64, f64) {
    let z = h[6] * x + h[7] * y + h[8];
    ((h[0] * x + h[1] * y + h[2]) / z, (h[3] * x + h[4] * y + h[5]) / z)
}

fn some(dice: &mut Dice, from: f64, to: f64) -> f64 {
    from + (to - from) * dice.roll(10_000) as f64 / 10_000.0
}

/// Browser and app chrome above the sheet. Returns where the sheet starts.
fn chrome(ops: &mut Ops, look: Look, t: &Theme, sw: f64) -> f64 {
    let dark: Rgb = [38, 38, 40];
    let light: Rgb = [235, 235, 235];
    match look {
        Look::Numbers | Look::NumbersPlain => {
            // The window's title and toolbar with labeled buttons, the sheet tabs, then the table's title.
            ops.rect(0.0, 0.0, sw, 120.0, [236, 236, 236]);
            for (i, c) in [[255, 95, 87], [254, 188, 46], [40, 200, 64]].iter().enumerate() {
                ops.rect(24.0 + 30.0 * i as f64, 18.0, 18.0, 18.0, *c);
            }
            ops.text(sw / 2.0, 32.0, 20.0, "All Customers", [60, 60, 60], "Helvetica", 1, None);
            let mut x = 40.0;
            for button in [
                "View",
                "Zoom",
                "Add Category",
                "Pivot Table",
                "Insert",
                "Table",
                "Chart",
                "Text",
                "Shape",
                "Media",
                "Comment",
                "Collaborate",
                "Format",
                "Organize",
            ] {
                ops.rect(x + 20.0, 52.0, 34.0, 30.0, [150, 150, 150]);
                ops.text(x + 37.0, 106.0, 15.0, button, [70, 70, 70], "Helvetica", 1, None);
                x += 160.0;
            }
            ops.text(57.0, 76.0, 17.0, "125%", [40, 40, 40], "Helvetica", 1, None);
            ops.rect(0.0, 120.0, sw, 44.0, [246, 246, 246]);
            ops.rect(14.0, 124.0, 160.0, 40.0, [255, 255, 255]);
            ops.text(94.0, 151.0, 18.0, "Sheet 1", [30, 30, 30], "Helvetica", 1, None);
            ops.text(200.0, 151.0, 22.0, "+", [90, 90, 90], "Helvetica", 0, None);
            ops.text(70.0, 222.0, 30.0, "Customers", [30, 30, 30], "Helvetica Neue", 0, None);
            244.0
        }
        Look::Portrait => {
            ops.rect(0.0, 0.0, sw, 110.0, [248, 248, 248]);
            ops.text(80.0, 70.0, 30.0, "9:41", [10, 10, 10], "Helvetica", 0, None);
            ops.text(sw - 60.0, 70.0, 26.0, "5G", [10, 10, 10], "Helvetica", 2, None);
            ops.rect(0.0, 110.0, sw, 90.0, t.bar);
            ops.text(40.0, 168.0, 30.0, "All Customers", t.bar_text, t.font, 0, None);
            ops.text(sw - 40.0, 168.0, 26.0, "Share", t.accent, t.font, 2, None);
            ops.rect(0.0, 200.0, sw, 60.0, [250, 250, 250]);
            ops.rect(10.0, 208.0, 120.0, 44.0, [255, 255, 255]);
            ops.frame(10.0, 208.0, 120.0, 44.0, [200, 200, 200], 1.0);
            ops.text(22.0, 240.0, 22.0, "C12", [60, 60, 60], t.font, 0, None);
            ops.text(150.0, 240.0, 24.0, "fx", [90, 90, 90], "Times New Roman", 0, None);
            270.0
        }
        Look::GoogleSheets => {
            ops.rect(0.0, 0.0, sw, 96.0, [222, 225, 230]);
            for (i, tab) in
                ["Inbox", "Calendar", "All Customers - Google Sheets", "Quotes"].iter().enumerate()
            {
                let x = 20.0 + 330.0 * i as f64;
                if i == 2 {
                    ops.rect(x, 40.0, 320.0, 56.0, [255, 255, 255]);
                }
                ops.text(
                    x + 20.0,
                    78.0,
                    20.0,
                    tab,
                    [60, 60, 60],
                    "Helvetica",
                    0,
                    Some([x, 40.0, 300.0, 56.0]),
                );
            }
            ops.rect(0.0, 96.0, sw, 64.0, [255, 255, 255]);
            ops.rect(160.0, 106.0, 1400.0, 44.0, [241, 243, 244]);
            ops.text(
                190.0,
                137.0,
                22.0,
                "docs.example.com/spreadsheets/d/1aBcD",
                [60, 60, 60],
                "Helvetica",
                0,
                None,
            );
            ops.rect(0.0, 160.0, sw, 150.0, t.bar);
            ops.rect(24.0, 172.0, 40.0, 54.0, [15, 157, 88]);
            ops.text(84.0, 206.0, 28.0, "All Customers", [32, 33, 36], "Arial", 0, None);
            let mut x = 84.0;
            for menu in ["File", "Edit", "View", "Insert", "Format", "Data", "Tools", "Extensions", "Help"] {
                ops.text(x, 246.0, 21.0, menu, [60, 64, 67], "Arial", 0, None);
                x += 30.0 + 11.5 * menu.len() as f64;
            }
            ops.rect(sw - 220.0, 180.0, 180.0, 50.0, [194, 231, 255]);
            ops.text(sw - 130.0, 213.0, 22.0, "Share", [0, 29, 53], "Arial", 1, None);
            ops.rect(16.0, 262.0, sw - 32.0, 44.0, [237, 242, 250]);
            let mut x = 40.0;
            for tool in ["100%", "$", "%", ".0", "123", "Default (Ari...", "10", "B", "I", "A"] {
                ops.text(x, 292.0, 19.0, tool, [68, 71, 70], "Arial", 0, None);
                x += 50.0 + 10.0 * tool.len() as f64;
            }
            ops.rect(0.0, 310.0, sw, 40.0, [255, 255, 255]);
            ops.text(20.0, 338.0, 19.0, "V23", [60, 60, 60], "Arial", 0, None);
            ops.text(130.0, 338.0, 20.0, "fx", [120, 120, 120], "Times New Roman", 0, None);
            350.0
        }
        Look::DesktopExcel => {
            ops.rect(0.0, 0.0, sw, 70.0, t.bar);
            ops.text(sw / 2.0, 46.0, 24.0, "All Customers - Excel", t.bar_text, t.font, 1, None);
            ops.rect(0.0, 70.0, sw, 48.0, t.bar);
            let mut x = 30.0;
            for menu in [
                "File",
                "Home",
                "Insert",
                "Draw",
                "Page Layout",
                "Formulas",
                "Data",
                "Review",
                "View",
                "Help",
            ] {
                ops.text(x, 102.0, 21.0, menu, t.bar_text, t.font, 0, None);
                x += 40.0 + 11.0 * menu.len() as f64;
            }
            ops.rect(0.0, 118.0, sw, 150.0, [243, 243, 243]);
            let mut x = 30.0;
            for group in
                ["Clipboard", "Font", "Alignment", "Number", "Styles", "Cells", "Editing", "Analysis"]
            {
                ops.rect(x, 136.0, 60.0, 60.0, [210, 210, 210]);
                ops.text(x + 120.0, 252.0, 18.0, group, [90, 90, 90], t.font, 1, None);
                ops.line(x + 260.0, 130.0, x + 260.0, 258.0, [210, 210, 210], 1.0);
                x += 280.0;
            }
            ops.rect(0.0, 268.0, sw, 44.0, [255, 255, 255]);
            ops.frame(6.0, 274.0, 160.0, 32.0, [190, 190, 190], 1.0);
            ops.text(16.0, 298.0, 19.0, "V23", [40, 40, 40], t.font, 0, None);
            ops.text(200.0, 298.0, 20.0, "fx", [100, 100, 100], "Times New Roman", 0, None);
            318.0
        }
        _ => {
            // Edge on an iPad: dark tabs, the address, then Excel's own bars.
            ops.rect(0.0, 0.0, sw, 156.0, dark);
            ops.text(40.0, 30.0, 20.0, "9:41", light, "Helvetica", 0, None);
            ops.text(sw - 40.0, 30.0, 20.0, "VPN 5G", light, "Helvetica", 2, None);
            for (i, tab) in [
                "Sign in/Create",
                "Session expired",
                "Dashboard",
                "All Customers",
                "Quote tool",
                "Policies",
                "All Custo",
            ]
            .iter()
            .enumerate()
            {
                let x = 150.0 + 330.0 * i as f64;
                ops.rect(x, 44.0, 22.0, 22.0, [90 + 20 * i as u8, 120, 160]);
                ops.text(
                    x + 36.0,
                    64.0,
                    20.0,
                    tab,
                    [200, 200, 200],
                    "Helvetica",
                    0,
                    Some([x, 40.0, 290.0, 36.0]),
                );
                ops.line(x + 310.0, 46.0, x + 310.0, 70.0, [80, 80, 80], 2.0);
            }
            ops.text(sw / 2.0, 128.0, 25.0, "agency-my.sharepoint.example", light, "Helvetica", 1, None);
            ops.text(200.0, 128.0, 28.0, "<", light, "Helvetica", 0, None);
            let bar: Rgb = if look == Look::Dark { [41, 41, 41] } else { t.bar };
            let text: Rgb = if look == Look::Dark { [220, 220, 220] } else { [50, 50, 50] };
            ops.rect(0.0, 156.0, sw, 160.0, bar);
            ops.text(150.0, 200.0, 21.0, "All Customers", text, t.font, 0, None);
            ops.rect(90.0, 180.0, 30.0, 30.0, [16, 124, 65]);
            ops.rect(
                840.0,
                172.0,
                460.0,
                42.0,
                if look == Look::Dark { [60, 60, 60] } else { [255, 255, 255] },
            );
            ops.text(
                880.0,
                200.0,
                20.0,
                "Search for tools, help, and more (Option + Q)",
                [120, 120, 120],
                t.font,
                0,
                None,
            );
            let mut x = 30.0;
            for menu in [
                "File",
                "Home",
                "Insert",
                "Share",
                "Page Layout",
                "Formulas",
                "Data",
                "Review",
                "View",
                "Automate",
                "Help",
                "Draw",
            ] {
                ops.text(x, 254.0, 21.0, menu, text, t.font, 0, None);
                x += 40.0 + 10.5 * menu.len() as f64;
            }
            for (i, button) in ["Comments", "Catch up", "Viewing"].iter().enumerate() {
                let x = 1500.0 + 160.0 * i as f64;
                ops.frame(x, 232.0, 150.0, 36.0, [180, 180, 180], 1.0);
                ops.text(x + 75.0, 257.0, 18.0, button, text, t.font, 1, None);
            }
            ops.rect(1990.0, 232.0, 120.0, 36.0, t.accent);
            ops.text(2050.0, 257.0, 18.0, "Share", [255, 255, 255], t.font, 1, None);
            ops.frame(10.0, 278.0, 190.0, 30.0, [170, 170, 170], 1.0);
            ops.text(20.0, 300.0, 18.0, "V23", [150, 150, 150], t.font, 0, None);
            ops.text(230.0, 300.0, 18.0, "X", [150, 150, 150], t.font, 0, None);
            ops.text(270.0, 300.0, 18.0, "fx", [150, 150, 150], "Times New Roman", 0, None);
            ops.frame(320.0, 278.0, sw - 340.0, 30.0, [200, 200, 200], 1.0);
            326.0
        }
    }
}

struct Drawn {
    ops: Ops,
    size: [f64; 2],
    /// The box of each row of people that is drawn, and which row of people it is.
    bands: Vec<[f64; 4]>,
    kept: Vec<usize>,
    /// Columns that fit on the screen, and those that are cut by its edge.
    shown: Vec<usize>,
    partial: Vec<usize>,
    /// Where the sheet tabs start.
    tabs: f64,
    /// Rows of people whose county is in the merged cell above.
    blanked: Vec<usize>,
}

/// Draws the screen: chrome, column letters, row numbers, gridlines, the headings when they are in view, and the
/// rows. `first` is the number of the first row in view, from 1. Also says which rows can be read whole.
fn draw(look: Look, rows: &[[String; 10]], first: usize, dice: &mut Dice, twist: &Twist) -> Drawn {
    let t = look.theme();
    let numbers = matches!(look, Look::Numbers | Look::NumbersPlain);
    // Numbers shows its row numbers and column letters only while the table is chosen.
    let refs = look != Look::NumbersPlain;
    let z = twist.zoom;
    let (sw, sh) = if look == Look::Portrait { (1170.0, 2530.0) } else { (2400.0, 1700.0) };
    let (size, height) = if look == Look::Portrait { (27.0 * z, 38.0 * z) } else { (20.0 * z, 28.0 * z) };
    let mut ops = Ops::default();
    ops.rect(0.0, 0.0, sw, sh, t.page);
    let top = chrome(&mut ops, look, &t, sw);
    let gutter = if numbers {
        46.0
    } else if look == Look::Portrait {
        56.0 * z.max(0.8)
    } else {
        62.0 * z.max(0.8)
    };
    let letters = top
        + if !refs {
            0.0
        } else if look == Look::Portrait {
            36.0 * z.max(0.8)
        } else {
            28.0 * z.max(0.8)
        };
    let grid_top = letters + 2.0;
    // The sheet tabs cover part of the last row.
    let room = sh - grid_top - if look == Look::Portrait { 220.0 } else { 100.0 };
    let whole = (room / height).floor();
    let tabs = grid_top + whole * height + some(dice, 0.3, 0.7) * height;
    let all = columns(look);
    let scale = if look == Look::Portrait { 1.25 * z } else { z };
    let width = |c: &Column| c.width * scale;
    let mut x = gutter;
    let mut places: Vec<(f64, &Column)> = vec![];
    for column in &all {
        // A frozen first column, and the sheet scrolled right past the next two.
        if twist.frozen && (1..3).contains(&column.holds) {
            continue;
        }
        places.push((x, column));
        x += width(column);
    }
    // Numbers' format pane covers the right of the screen.
    let right = if numbers { sw - 440.0 } else { sw };
    let shown: Vec<usize> =
        places.iter().filter(|(x, c)| x + width(c) <= right).map(|(_, c)| c.holds).collect();
    let partial: Vec<usize> =
        places.iter().filter(|(x, c)| *x < right && x + width(c) > right).map(|(_, c)| c.holds).collect();
    // The chosen cell, in an empty column of a row in the middle.
    let chosen_row = 6 + dice.roll((whole as u64).saturating_sub(12).max(1)) as usize;
    let chosen_column = if look == Look::Portrait { 2 } else { 6 + dice.roll(2) as usize };
    // Column letters.
    if refs {
        ops.rect(0.0, top, sw, letters - top, t.head);
        for (x, c) in &places {
            let w = width(c);
            if c.holds == chosen_column {
                ops.rect(*x, top, w, letters - top, t.lit);
                ops.rect(*x, letters - 4.0, w, 4.0, t.accent);
            }
            ops.text(x + w / 2.0, letters - 7.0, size * 0.85, c.letter, t.head_text, t.font, 1, None);
            ops.line(*x, top, *x, letters, t.grid, 1.0);
        }
        // Hidden columns leave a double line.
        for (i, (x, c)) in places.iter().enumerate().skip(1) {
            let (Some(a), Some(b)) = (places[i - 1].1.letter.bytes().next(), c.letter.bytes().next()) else {
                continue;
            };
            if b > a + 1 && !(twist.frozen && i == 1) {
                ops.line(x - 3.0, top + 4.0, x - 3.0, letters - 4.0, t.head_text, 1.5);
                ops.line(x + 2.0, top + 4.0, x + 2.0, letters - 4.0, t.head_text, 1.5);
            }
        }
        ops.rect(0.0, letters, gutter, tabs - letters, t.head);
    }
    // The row of names, after a title merged across the top.
    let names_row = if twist.merged { 2 } else { 1 };
    // Counties of two people in a row that are one merged cell, and the second person's county, which is empty.
    let mut merges: Vec<(f64, f64, f64, String)> = vec![];
    let mut blanked: Vec<usize> = vec![];
    let fills: [Option<Rgb>; 5] =
        [None, Some([31, 56, 100]), Some([36, 80, 50]), Some([100, 36, 36]), Some([150, 100, 20])];
    let mut bands = vec![];
    let mut kept = vec![];
    let mut r = 0usize;
    loop {
        let y = grid_top + r as f64 * height;
        if y > tabs {
            break;
        }
        let number = first + r;
        let base = y + height * 0.76;
        // Gridlines and the row number.
        ops.line(0.0, y + height, sw, y + height, t.grid, 1.0);
        let lit = number == chosen_row;
        if refs {
            if lit {
                ops.rect(0.0, y, gutter, height, t.lit);
            }
            ops.text(gutter - 8.0, base, size * 0.85, &number.to_string(), t.head_text, t.font, 2, None);
        }
        let person = number.checked_sub(names_row + 1);
        if twist.merged && number == 1 {
            ops.rect(gutter + 1.0, y + 1.0, x - gutter - 2.0, height - 2.0, t.page);
            ops.text(gutter + 300.0, base, size * 1.1, "All Customers 2026", t.text, t.font, 1, None);
            r += 1;
            continue;
        }
        if number > names_row
            && twist.fills
            && let Some(fill) = fills[dice.roll(5) as usize]
        {
            ops.rect(gutter, y, x - gutter, height, fill);
        }
        if numbers && number == names_row {
            ops.rect(gutter, y, x - gutter, height, [232, 232, 232]);
        }
        let row: Option<[String; 10]> = if number == names_row {
            Some(std::array::from_fn(|i| all[i].heading.to_owned()))
        } else {
            person.and_then(|p| rows.get(p).cloned())
        };
        if let Some(cells) = &row {
            for (i, (x, c)) in places.iter().enumerate() {
                let mut text = cells[c.holds].clone();
                if let Some(p) = person
                    && c.holds == 4
                {
                    if blanked.contains(&p) {
                        continue;
                    }
                    let next = rows.get(p + 1).map(|n| &n[4]);
                    if twist.merged && !text.is_empty() && next == Some(&text) {
                        merges.push((*x, y, width(c), std::mem::take(&mut text)));
                        blanked.push(p + 1);
                    }
                }
                if text.is_empty() {
                    continue;
                }
                // Text runs on over empty cells to the right, as spreadsheets show it.
                let mut reach = x + width(c);
                for (nx, nc) in places.iter().skip(i + 1) {
                    if cells[nc.holds].is_empty() {
                        reach = nx + width(nc);
                    } else {
                        break;
                    }
                }
                let font = if numbers && number == names_row { "Helvetica-Bold" } else { t.font };
                ops.text(x + 6.0, base, size, &text, t.text, font, 0, Some([*x, y, reach - x - 2.0, height]));
            }
            if let Some(p) = person {
                bands.push([gutter, y, right.min(x), y + height]);
                kept.push(p);
            }
        }
        r += 1;
    }
    // A merged cell has no line inside, and its text is in its middle.
    for (x, y, w, text) in &merges {
        ops.rect(x + 1.0, y + 1.0, w - 2.0, 2.0 * height - 2.0, t.page);
        ops.text(
            x + 6.0,
            y + height * 1.26,
            size,
            text,
            t.text,
            t.font,
            0,
            Some([*x, *y, w - 2.0, 2.0 * height]),
        );
    }
    for (i, (x, _)) in places.iter().enumerate() {
        let frozen = twist.frozen && i == 1;
        let (c, w) = if frozen { ([140, 140, 140], 3.0) } else { (t.grid, 1.0) };
        ops.line(*x, letters, *x, tabs, c, w);
    }
    if let Some((x, c)) = places.iter().find(|(_, c)| c.holds == chosen_column) {
        let y = grid_top + (chosen_row.saturating_sub(first)) as f64 * height;
        if chosen_row >= first {
            ops.frame(x + 1.0, y + 1.0, width(c) - 2.0, height - 2.0, t.accent, 3.0);
        }
    }
    if numbers {
        // The bottom of the window, and the format pane.
        ops.rect(0.0, tabs, sw, sh - tabs, [236, 236, 236]);
        ops.rect(right, 120.0, sw - right, sh - 120.0, [246, 246, 246]);
        ops.line(right, 120.0, right, sh, [200, 200, 200], 1.0);
        let mut x = right + 30.0;
        for tab in ["Table", "Cell", "Text", "Arrange"] {
            ops.text(x, 170.0, 19.0, tab, [40, 40, 40], "Helvetica", 0, None);
            x += 100.0;
        }
        let mut y = 240.0;
        for line in [
            "Table Styles",
            "Table Options",
            "Table Name",
            "Title",
            "Caption",
            "Headers & Footer",
            "1        0        0",
            "Table Font Size",
            "Gridlines",
            "Alternating Row Color",
            "Row & Column Size",
            "Height 0.31 in",
        ] {
            ops.text(right + 30.0, y, 18.0, line, [60, 60, 60], "Helvetica", 0, None);
            y += 64.0;
        }
        return Drawn { ops, size: [sw, sh], bands, kept, shown, partial, tabs, blanked };
    }
    // Sheet tabs and the status bar.
    let bar: Rgb = if look == Look::Dark { [36, 36, 36] } else { [246, 246, 246] };
    let bar_text: Rgb = if look == Look::Dark { [210, 210, 210] } else { [60, 60, 60] };
    ops.rect(0.0, tabs, sw, sh - tabs, bar);
    ops.line(0.0, tabs, sw, tabs, t.grid, 1.0);
    let name = if look == Look::GoogleSheets { "Sheet1" } else { "Sheet 1" };
    let size = size / z;
    ops.text(30.0, tabs + 36.0, size, "<   >", bar_text, t.font, 0, None);
    ops.text(170.0, tabs + 36.0, size, name, bar_text, t.font, 0, None);
    ops.rect(170.0, tabs + 44.0, 80.0, 3.0, t.accent);
    ops.text(300.0, tabs + 36.0, size, "+", bar_text, t.font, 0, None);
    ops.text(
        30.0,
        sh - 22.0,
        size * 0.85,
        if look == Look::DesktopExcel { "Ready" } else { "Workbook Statistics" },
        bar_text,
        t.font,
        0,
        None,
    );
    let zoom = format!("-   {:.0}%   +", 100.0 * z);
    ops.text(sw - 120.0, sh - 22.0, size * 0.85, &zoom, bar_text, t.font, 2, None);
    Drawn { ops, size: [sw, sh], bands, kept, shown, partial, tabs, blanked }
}

/// The same screen with more or fewer dots: everything drawn is `k` times as big.
fn scaled(mut drawn: Drawn, k: f64) -> Drawn {
    if (k - 1.0).abs() < 1e-9 {
        return drawn;
    }
    for op in &mut drawn.ops.0 {
        for key in ["r", "p", "clip"] {
            if let Some(all) = op.get_mut(key).and_then(Value::as_array_mut) {
                for v in all.iter_mut() {
                    *v = json!(v.as_f64().unwrap_or(0.0) * k);
                }
            }
        }
        for key in ["x", "y", "s", "w"] {
            if let Some(v) = op.get(key).and_then(Value::as_f64) {
                op[key] = json!(v * k);
            }
        }
    }
    drawn.size = drawn.size.map(|s| (s * k).round());
    for band in &mut drawn.bands {
        *band = band.map(|v| v * k);
    }
    drawn.tabs *= k;
    drawn
}

/// Photographs a drawn screen: where its corners land, and what the camera adds.
fn shot(
    look: Look,
    drawn: Drawn,
    rows: &[[String; 10]],
    seed: u64,
    dice: &mut Dice,
    twist: &Twist,
) -> Screen {
    let [sw, sh] = drawn.size;
    let (pw, ph) = if look == Look::Portrait { (1500.0, 2000.0) } else { (2000.0, 1500.0) };
    // The owner's photo turns about 1.5 degrees and leans like a screen seen from below and the left.
    let mut turn = some(dice, 0.5, 2.2) * if dice.roll(3) == 0 { -1.0 } else { 1.0 };
    let mut narrow = some(dice, 0.0, 0.05);
    let mut side = some(dice, -0.04, 0.04);
    if let Some([t, n, s]) = twist.lean {
        (turn, narrow, side) = (t, n, s);
    }
    let fill = some(dice, 0.95, 1.01);
    let (hw, hh) = if look == Look::Portrait {
        let hh = fill * ph / 2.0;
        (hh * sw / sh, hh)
    } else {
        let hw = fill * pw / 2.0;
        (hw, hw * sh / sw)
    };
    // Higher in the picture, so the browser's top is cut, as in the owner's photo.
    let (cx, cy) =
        (pw / 2.0 + some(dice, -25.0, 25.0) + twist.aside * pw, ph / 2.0 - some(dice, 0.0, 0.06) * ph);
    let (sin, cos) = turn.to_radians().sin_cos();
    let place = |x: f64, y: f64| [cx + x * cos - y * sin, cy + x * sin + y * cos];
    let quad = [
        place(-hw * (1.0 - narrow), -hh * (1.0 - side)),
        place(hw * (1.0 - narrow), -hh * (1.0 + side)),
        place(hw, hh * (1.0 + side)),
        place(-hw, hh * (1.0 - side)),
    ];
    let corners = [[0.0, 0.0], [sw, 0.0], [sw, sh], [0.0, sh]];
    let to_photo = homography(corners, quad);
    let to_screen = homography(quad, corners);
    let inside = |x: f64, y: f64| {
        let (u, v) = apply(&to_photo, x, y);
        (2.0..pw - 2.0).contains(&u) && (2.0..ph - 2.0).contains(&v)
    };
    let mut truth = Truth { rows: vec![], shown: drawn.shown.clone(), partial: vec![] };
    truth.shown.extend(&drawn.partial);
    for (band, at) in drawn.bands.iter().zip(&drawn.kept) {
        let [x0, y0, x1, y1] = *band;
        let all = [inside(x0, y0), inside(x1, y0), inside(x1, y1), inside(x0, y1)];
        if all.iter().all(|i| !i) {
            continue;
        }
        let whole = all.iter().all(|i| *i) && y1 <= drawn.tabs;
        let mut cells = rows[*at].clone();
        for (i, cell) in cells.iter_mut().enumerate() {
            if !drawn.shown.contains(&i) && !drawn.partial.contains(&i) {
                cell.clear();
            }
        }
        // A merged cell keeps its value in its first row only.
        if drawn.blanked.contains(at) {
            cells[4].clear();
        }
        truth.rows.push(TruthRow { cells, cut: !whole });
    }
    truth.partial = drawn.partial.clone();
    let page = look.theme().page;
    // In the order the dice rolled them before twists, so the photos of the tests stay the same.
    let grid = some(dice, 0.08, 0.3);
    let moire = [some(dice, 0.01, 0.045), some(dice, 9.0, 40.0), some(dice, -60.0, 60.0)];
    let (blur, noise) = (1 + dice.roll(3), some(dice, 2.0, 8.0));
    let mut light =
        [some(dice, 0.0, pw), some(dice, 0.0, ph * 0.4), some(dice, 300.0, 900.0), some(dice, 0.0, 0.18)];
    if twist.shadow {
        light = [pw * 0.18, ph * 0.82, 700.0, -0.6];
    }
    let spec = json!({
        "screen": [sw as i64, sh as i64], "background": page, "ops": drawn.ops.0,
        "photo": [pw as i64, ph as i64], "matrix": to_screen,
        "grid": grid, "moire": moire, "blur": blur, "noise": noise, "light": light,
        "bezel": [18.0, 18.0, 20.0], "desk": [some(dice, 30.0, 70.0), some(dice, 28.0, 60.0), some(dice, 26.0, 55.0)],
        "rim": some(dice, 40.0, 90.0), "quality": some(dice, 0.78, 0.9), "seed": seed + 1,
    });
    Screen { spec, truth }
}

/// A photo of a screen with invented people. `first` is the row at the top of the screen, from 1.
pub fn screen_of(look: Look, rows: &[[String; 10]], first: usize, seed: u64) -> Screen {
    twisted_of(look, rows, first, seed, &Twist::default())
}

/// The same, with a twist.
pub fn twisted_of(look: Look, rows: &[[String; 10]], first: usize, seed: u64, twist: &Twist) -> Screen {
    let mut dice = Dice((seed ^ (look as u64) << 40).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5C5E);
    for _ in 0..4 {
        dice.roll(2);
    }
    let drawn = scaled(draw(look, rows, first, &mut dice, twist), twist.scale);
    shot(look, drawn, rows, seed, &mut dice, twist)
}

/// The rows of people for a seed.
pub fn rows_of(seed: u64) -> Vec<[String; 10]> {
    people(&mut Dice(seed ^ 0x0BAD_5EED), 90)
}

/// A photo of a screen for a seed. A scrolled screen starts further down.
pub fn screen(look: Look, seed: u64) -> Screen {
    let rows = rows_of(seed);
    let first = if look == Look::Scrolled { 30 + (seed as usize % 9) } else { 1 };
    screen_of(look, &rows, first, seed)
}

fn picture(look: Look, seed: u64, shot: &Screen) -> Vec<u8> {
    let jpeg = vision::test::screen(&shot.spec);
    if let Ok(dir) = std::env::var("SCAN_SCREEN_SAVE") {
        std::fs::write(format!("{dir}/{look:?}-{seed}.jpg"), &jpeg).unwrap();
    }
    jpeg
}

/// What a photo of a screen must give: one list with its columns matched, every row that is whole, and no value
/// that is wrong without a mark. Returns what is wrong.
fn judge(look: Look, seed: u64, report: &Report, fields: &[&str]) -> Vec<String> {
    let mut wrong = vec![];
    let name = format!("{look:?} seed {seed}");
    report.say(&name);
    let mapped: Vec<&str> = report.headings.iter().filter_map(|h| h.1.as_deref()).collect();
    for field in fields {
        if !mapped.contains(field) {
            wrong.push(format!("{name}: no column is matched to {field}"));
        }
    }
    if report.silent() > 0 {
        wrong.push(format!(
            "{name}: {} values are wrong without a mark, {} of them from another row",
            report.silent(),
            report.columns.iter().map(|c| c.other_row).sum::<usize>()
        ));
    }
    if report.lost > 0 {
        wrong.push(format!("{name}: {} rows were lost", report.lost));
    }
    let printed: usize = report.ocr_all.iter().sum();
    let right: usize = report.columns.iter().map(|c| c.right + c.right_marked).sum();
    if right * 10 < printed * 9 {
        wrong.push(format!("{name}: {right} of {printed} values are right"));
    }
    wrong
}

const FIELDS_WIDE: [&str; 6] = ["last_name", "first_name", "member_id", "zip", "city", "state"];

fn photos(look: Look, seeds: &[u64], fields: &[&str]) {
    let mut wrong = vec![];
    for seed in seeds {
        vision::test::tape::part(&format!("screen_{look:?}_{seed}"));
        let shot = screen(look, *seed);
        let jpeg = picture(look, *seed, &shot);
        wrong.extend(judge(look, *seed, &measure(&jpeg, &shot.truth), fields));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_photo_of_excel_on_the_web_reads_like_paper() {
    photos(Look::ExcelWeb, &[1, 2, 3], &FIELDS_WIDE);
}

#[test]
fn a_photo_of_google_sheets_reads_like_paper() {
    photos(Look::GoogleSheets, &[4, 5], &FIELDS_WIDE);
}

#[test]
fn a_photo_of_desktop_excel_reads_like_paper() {
    photos(Look::DesktopExcel, &[6, 7], &FIELDS_WIDE);
}

#[test]
fn a_photo_of_a_dark_screen_reads_like_paper() {
    photos(Look::Dark, &[8, 9], &FIELDS_WIDE);
}

#[test]
fn an_upright_iphone_photo_with_fewer_columns_reads_like_paper() {
    photos(Look::Portrait, &[10, 11], &["last_name", "first_name", "member_id", "zip"]);
}

/// A long list takes several photos. The second one has no headings, so it goes on under those of the first, and
/// the rows that both show are the same people.
#[test]
fn a_scrolled_photo_goes_on_under_the_headings_of_the_one_before() {
    let seed = 12;
    vision::test::tape::part("screen_scrolled");
    let rows = rows_of(seed);
    let top = screen_of(Look::ExcelWeb, &rows, 1, seed);
    let below = screen_of(Look::Scrolled, &rows, top.truth.rows.len() - 2, seed + 100);
    let pictures = [picture(Look::ExcelWeb, seed, &top), picture(Look::Scrolled, seed, &below)];
    let truth = Truth {
        rows: [&top.truth.rows[..], &below.truth.rows[..]].concat(),
        shown: top.truth.shown.clone(),
        partial: vec![],
    };
    let report = measure_all(&pictures, &truth);
    let wrong = judge(Look::Scrolled, seed, &report, &FIELDS_WIDE);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Measures many seeds and looks: SCAN_SEEDS=1,2,3 SCAN_LOOKS=ExcelWeb,Dark.
#[test]
#[ignore = "reads many pages, to measure"]
fn random_screens() {
    let seeds: Vec<u64> = std::env::var("SCAN_SEEDS")
        .unwrap_or_else(|_| "1".into())
        .split(',')
        .filter_map(|s| s.parse().ok())
        .collect();
    let looks = std::env::var("SCAN_LOOKS").unwrap_or_else(|_| "ExcelWeb".into());
    let mut wrong = vec![];
    for look in
        [Look::ExcelWeb, Look::GoogleSheets, Look::DesktopExcel, Look::Dark, Look::Portrait, Look::Scrolled]
    {
        if !looks.split(',').any(|l| l == format!("{look:?}")) {
            continue;
        }
        for seed in &seeds {
            vision::test::tape::part(&format!("screen_{look:?}_{seed}"));
            let shot = screen(look, *seed);
            let jpeg = picture(look, *seed, &shot);
            wrong.extend(judge(look, *seed, &measure(&jpeg, &shot.truth), &["last_name", "first_name"]));
        }
    }
    for w in &wrong {
        say!("  {w}");
    }
}

/// Screens and photos that the reader was not tuned on: other seeds, Numbers, other pixel pitches, a strong lean the
/// other way, coloured fills in the dark, a smaller zoom, a frozen column, merged cells and a hand's shadow.
fn unseen() -> Vec<(&'static str, Look, u64, Twist)> {
    let none = Twist::default();
    vec![
        ("seed", Look::ExcelWeb, 41, none),
        ("seed", Look::ExcelWeb, 42, none),
        ("seed", Look::GoogleSheets, 43, none),
        ("seed", Look::DesktopExcel, 44, none),
        ("seed", Look::Dark, 45, none),
        ("seed", Look::Portrait, 46, none),
        ("numbers", Look::Numbers, 50, none),
        ("numbers", Look::Numbers, 51, none),
        ("numbers-plain", Look::NumbersPlain, 52, none),
        ("4k", Look::ExcelWeb, 53, Twist { scale: 1.6, ..none }),
        ("1080p", Look::ExcelWeb, 54, Twist { scale: 0.8, ..none }),
        ("keystone", Look::ExcelWeb, 55, Twist { lean: Some([-2.5, -0.12, 0.09]), ..none }),
        ("keystone", Look::DesktopExcel, 56, Twist { lean: Some([-1.5, -0.1, -0.08]), ..none }),
        ("dark-fills", Look::Dark, 57, Twist { fills: true, ..none }),
        ("dark-fills", Look::Dark, 58, Twist { fills: true, ..none }),
        ("zoom70", Look::ExcelWeb, 59, Twist { zoom: 0.7, ..none }),
        ("zoom70", Look::DesktopExcel, 60, Twist { zoom: 0.7, ..none }),
        ("frozen", Look::ExcelWeb, 61, Twist { frozen: true, ..none }),
        ("merged", Look::ExcelWeb, 62, Twist { merged: true, ..none }),
        ("merged", Look::ExcelWeb, 63, Twist { merged: true, ..none }),
        ("shadow", Look::ExcelWeb, 64, Twist { shadow: true, ..none }),
        ("cut", Look::Portrait, 65, Twist { aside: -0.205, lean: Some([2.5, 0.02, 0.0]), ..none }),
        ("cut", Look::Portrait, 66, Twist { aside: -0.205, lean: Some([-2.5, 0.02, 0.0]), ..none }),
        ("cut", Look::Portrait, 67, Twist { aside: -0.21, lean: Some([-2.0, 0.04, 0.03]), ..none }),
        ("cut", Look::Portrait, 68, Twist { aside: -0.2, lean: Some([-3.0, 0.0, -0.03]), ..none }),
        ("cut", Look::Portrait, 69, Twist { aside: -0.215, lean: Some([3.0, 0.03, 0.0]), ..none }),
        ("cut", Look::Portrait, 70, Twist { aside: -0.22, lean: Some([3.5, 0.0, 0.03]), ..none }),
        ("cut", Look::Portrait, 71, Twist { aside: -0.212, lean: Some([4.5, 0.06, 0.0]), ..none }),
    ]
}

/// Photos that once went wrong: in Numbers "Member ID ZIP Code" read as one name and the IDs went into the zip
/// column; with the first row numbers cut off or too small no list was found; a strong lean put cities into the
/// empty column beside them; and a state was read in Cyrillic letters, all without a mark.
#[test]
fn photos_the_reader_was_not_tuned_on_have_no_silent_mistake() {
    let mut wrong = vec![];
    for (name, look, seed, twist) in unseen() {
        if ![50, 56, 57, 59].contains(&seed) {
            continue;
        }
        vision::test::tape::part(&format!("unseen_{name}_{look:?}_{seed}"));
        let shot = twisted_of(look, &rows_of(seed), 1, seed, &twist);
        let jpeg = vision::test::screen(&shot.spec);
        wrong.extend(judge(look, seed, &measure(&jpeg, &shot.truth), &["last_name", "first_name"]));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A photo whose edge cuts the row numbers off partway, at the top or at the bottom, as the owner's photo of a list
/// on a laptop did: the rows are followed through the words beyond the numbers, and none is taken for a print note.
#[test]
fn a_photo_that_cuts_off_the_row_numbers_reads_like_paper() {
    let mut wrong = vec![];
    for (name, look, seed, twist) in unseen() {
        if ![66, 70].contains(&seed) {
            continue;
        }
        vision::test::tape::part(&format!("unseen_{name}_{look:?}_{seed}"));
        let shot = twisted_of(look, &rows_of(seed), 1, seed, &twist);
        let jpeg = vision::test::screen(&shot.spec);
        let report = measure(&jpeg, &shot.truth);
        if report.extra > 1 {
            wrong.push(format!("{look:?} seed {seed}: {} records that no printed row has", report.extra));
        }
        wrong.extend(judge(look, seed, &report, &["last_name", "first_name", "member_id", "zip"]));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Measures the unseen screens: SCAN_TWISTS=numbers,4k picks some.
#[test]
#[ignore = "reads many pages, to measure"]
fn unseen_screens() {
    let pick = std::env::var("SCAN_TWISTS").ok();
    let mut wrong = vec![];
    for (name, look, seed, twist) in unseen() {
        if pick.as_ref().is_some_and(|p| !p.split(',').any(|n| n == name)) {
            continue;
        }
        vision::test::tape::part(&format!("unseen_{name}_{look:?}_{seed}"));
        let rows = rows_of(seed);
        let shot = twisted_of(look, &rows, 1, seed, &twist);
        let jpeg = vision::test::screen(&shot.spec);
        if let Ok(dir) = std::env::var("SCAN_SCREEN_SAVE") {
            std::fs::write(format!("{dir}/unseen-{name}-{look:?}-{seed}.jpg"), &jpeg).unwrap();
        }
        say!("== {name}");
        let fields: &[&str] =
            if twist.frozen { &["last_name", "zip", "city"] } else { &["last_name", "first_name"] };
        wrong.extend(judge(look, seed, &measure(&jpeg, &shot.truth), fields));
    }
    for w in &wrong {
        say!("  {w}");
    }
}

/// Cheap, and runs every time: the pictures hold only invented people, and the hard cases are in them.
#[test]
fn screen_photos_hold_only_invented_people_and_the_hard_cases() {
    let (mut blank, mut twice, mut split, mut cut) = (0, 0, 0, 0);
    for seed in 1..6 {
        for look in [
            Look::ExcelWeb,
            Look::GoogleSheets,
            Look::DesktopExcel,
            Look::Dark,
            Look::Portrait,
            Look::Scrolled,
        ] {
            let shot = screen(look, seed);
            assert!(shot.truth.rows.len() >= 20, "{look:?} {seed}: {} rows", shot.truth.rows.len());
            for (i, row) in shot.truth.rows.iter().enumerate() {
                let id = &row.cells[2];
                assert!(id.is_empty() || id.starts_with('Y') && id.len() == 9, "{id}");
                blank += usize::from(row.cells[2..].iter().all(String::is_empty));
                twice += usize::from(i > 0 && shot.truth.rows[i - 1].cells[..2] == row.cells[..2]);
                split += usize::from(row.cells[5].starts_with("APT ") && !row.cells[6].is_empty());
                cut += usize::from(row.cut);
            }
            let text = shot.spec.to_string();
            assert!(!text.contains("\"H0") && !text.contains("\"H1"), "no carrier-like member IDs");
        }
    }
    assert!(blank > 50 && twice > 10 && split > 3 && cut >= 25, "{blank} {twice} {split} {cut}");
}
