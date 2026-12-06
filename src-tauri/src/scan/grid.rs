//! Photos of a spreadsheet on a computer screen. Row numbers down the left say that a page is one, and where each
//! row is. A photo leans and narrows, so a row is not a level line: it is found from the row numbers and the
//! words that line up with them, and every word goes to the row whose line is nearest. A word between two rows is
//! marked, so a value never moves to another person without a mark.
//!
//! Browser and spreadsheet chrome above the column names, the row numbers and column letters, and the sheet tabs
//! below the last row are left out. A photo without the column names goes on under those of the photo before,
//! matched by the column letters that both show.

use super::layout::{self, Cell, Columns, Doubt, LeftOut, Page, Why, Word, plain};

/// Least squares with weights. Each row is the coefficients, the wanted value and its weight.
fn least(rows: &[(Vec<f64>, f64, f64)], n: usize) -> Option<Vec<f64>> {
    let mut m = vec![vec![0.0; n + 1]; n];
    for (r, want, weight) in rows {
        for i in 0..n {
            for j in 0..n {
                m[i][j] += weight * r[i] * r[j];
            }
            m[i][n] += weight * r[i] * want;
        }
    }
    for i in 0..n {
        let pivot = (i..n).max_by(|a, b| m[*a][i].abs().total_cmp(&m[*b][i].abs()))?;
        m.swap(i, pivot);
        if m[i][i].abs() < 1e-12 {
            return None;
        }
        for k in 0..n {
            if k != i {
                let f = m[k][i] / m[i][i];
                let row = m[i].clone();
                m[k].iter_mut().zip(row).for_each(|(a, b)| *a -= f * b);
            }
        }
    }
    let out: Vec<f64> = (0..n).map(|i| m[i][n] / m[i][i]).collect();
    out.iter().all(|v| v.is_finite()).then_some(out)
}

// Names of columns

/// Words that stand before the name of a column without changing what it holds, as in "MbrLastName",
/// "Mail ZipCd" or "Resident City". The longest comes first.
const LEADS: &[&str] = &[
    "subscriber",
    "residence",
    "resident",
    "physical",
    "customer",
    "mailing",
    "primary",
    "insured",
    "member",
    "client",
    "home",
    "mail",
    "mbr",
    "mem",
    "res",
    "sub",
];
/// Carriers put their name before the member ID, as in "Humana ID".
const CARRIERS: &[&str] = &["wellcare", "devoted", "carrier", "humana", "anthem", "aetna", "cigna", "uhc"];

/// What a column holds, by its name: a customer field, or "county", which no field has yet.
pub fn name_of(heading: &str) -> Option<&'static str> {
    named(heading).or_else(|| {
        // A short lead that was misread, as "Mall ZipCd".
        let (lead, rest) = heading.trim().split_once(' ')?;
        (plain(lead).len() <= 5 && !lead.chars().any(|c| c.is_ascii_digit())).then(|| named(rest)).flatten()
    })
}

fn named(heading: &str) -> Option<&'static str> {
    let mut rest = plain(heading);
    let mut led = false;
    let mut leads: Vec<&str> = vec![];
    // Only a member's or a carrier's ID is the member ID. A client's ID is the agency's own.
    let mut member = false;
    for _ in 0..2 {
        let lead = LEADS.iter().chain(CARRIERS).find(|l| rest.starts_with(**l) && rest.len() > l.len());
        let Some(lead) = lead.filter(|l| !leads.contains(l)) else { break };
        // A carrier's name stands only before its member ID.
        if CARRIERS.contains(lead) && !matches!(&rest[lead.len()..], "id" | "idno" | "idnumber" | "memberid")
        {
            return None;
        }
        leads.push(lead);
        member |= CARRIERS.contains(lead) || ["member", "mbr", "mem", "subscriber", "sub"].contains(lead);
        rest = rest[lead.len()..].to_owned();
        led = true;
    }
    Some(match rest.as_str() {
        "lastname" | "lname" | "last" | "surname" | "familyname" => "last_name",
        "firstname" | "fname" | "first" | "givenname" => "first_name",
        "name" | "fullname" if led => "name",
        "id" | "idno" | "idnumber" | "number" | "no" if member => "member_id",
        "memberid" | "mbrid" | "membernumber" | "subscriberid" => "member_id",
        "zip" | "zipcd" | "zipcode" | "zip5" | "postal" | "postalcode" | "postcode" => "zip",
        "cnty" | "county" | "countyname" => "county",
        "address" | "addr" | "address1" | "addr1" | "addressline1" | "line1" | "street" | "streetaddress" => {
            "address"
        }
        "address2" | "addr2" | "addressline2" | "line2" => "address_2",
        "address3" | "addr3" | "addressline3" | "line3" => "address_3",
        "city" | "cityname" | "town" => "city",
        "state" | "st" | "statecd" | "statecode" => "state",
        "dob" | "birthdate" | "dateofbirth" | "birthdt" | "dobdate" | "bdate" | "birthday" => "birth_date",
        "phone" | "phonenumber" | "phoneno" | "telephone" | "cellphone" | "mobile" => "phone",
        "email" | "emailaddress" => "email",
        _ => return None,
    })
}

fn known(text: &str) -> bool {
    named(text).is_some() || layout::known(text)
}

// Rows

/// A row number in the margin.
#[derive(Clone, Copy, Debug)]
struct Number {
    value: f64,
    x: f64,
    right: f64,
    y: f64,
    word: usize,
}

fn numbers(words: &[Word]) -> Vec<Number> {
    words
        .iter()
        .enumerate()
        .filter(|(_, w)| (1..=4).contains(&w.t.len()) && w.t.chars().all(|c| c.is_ascii_digit()))
        .filter_map(|(i, w)| {
            let value: f64 = w.t.parse().ok()?;
            (value >= 1.0).then_some(Number {
                value,
                x: w.x + w.w / 2.0,
                right: w.right(),
                y: w.middle(),
                word: i,
            })
        })
        .collect()
}

/// The row numbers down the left: a line of numbers that go up by one at an even step.
struct Gutter {
    members: Vec<Number>,
    /// The middle of row `v` at the margin is `a + b v + c v²`.
    shape: [f64; 3],
    /// The middle of the numbers across is `p + k y`.
    p: f64,
    k: f64,
    /// How far right of that the numbers end.
    right: f64,
}

impl Gutter {
    fn find(all: &[Number]) -> Option<Self> {
        let mut best: Option<Self> = None;
        for i in all {
            for j in all {
                let (dv, dy) = (j.value - i.value, j.y - i.y);
                if !(1.0..=12.0).contains(&dv) || dy <= 0.0 {
                    continue;
                }
                let step = dy / dv;
                let k = (j.x - i.x) / dy;
                if !(0.004..0.08).contains(&step) || k.abs() > 0.2 {
                    continue;
                }
                let start = Self {
                    members: vec![],
                    shape: [i.y - step * i.value, step, 0.0],
                    p: i.x - k * i.y,
                    k,
                    right: 0.0,
                };
                if let Some(found) = start.grow(all)
                    && best.as_ref().is_none_or(|b| found.members.len() > b.members.len())
                {
                    best = Some(found);
                }
            }
        }
        let best = best?;
        let mut values: Vec<i64> = best.members.iter().map(|n| n.value as i64).collect();
        values.dedup();
        let span = values.last()? - values.first()?;
        (best.members.len() >= 5 && span >= 5).then_some(best)
    }

    fn at(&self, v: f64) -> f64 {
        self.shape[0] + self.shape[1] * v + self.shape[2] * v * v
    }

    fn step(&self, v: f64) -> f64 {
        self.shape[1] + 2.0 * self.shape[2] * v
    }

    /// The numbers that fit, then a better fit from them, a few times over.
    fn grow(mut self, all: &[Number]) -> Option<Self> {
        for _ in 0..4 {
            let mut members: Vec<Number> = all
                .iter()
                .filter(|n| {
                    let step = self.step(n.value);
                    step > 0.0
                        && (n.y - self.at(n.value)).abs() < 0.3 * step
                        && (n.x - (self.p + self.k * n.y)).abs() < 0.02
                })
                .copied()
                .collect();
            members.sort_by(|a, b| a.value.total_cmp(&b.value).then(a.y.total_cmp(&b.y)));
            // One number for each row.
            members.dedup_by(|b, a| a.value == b.value);
            if members.len() < 3 {
                return None;
            }
            let curved = members.len() >= 8;
            let n = if curved { 3 } else { 2 };
            let rows: Vec<(Vec<f64>, f64, f64)> = members
                .iter()
                .map(|m| (vec![1.0, m.value, m.value * m.value][..n].to_vec(), m.y, 1.0))
                .collect();
            let shape = least(&rows, n)?;
            self.shape = [shape[0], shape[1], if curved { shape[2] } else { 0.0 }];
            let across: Vec<(Vec<f64>, f64, f64)> =
                members.iter().map(|m| (vec![1.0, m.y], m.x, 1.0)).collect();
            let line = least(&across, 2)?;
            (self.p, self.k) = (line[0], line[1]);
            self.right = members.iter().map(|m| m.right - (self.p + self.k * m.y)).fold(0.0, f64::max);
            self.members = members;
        }
        Some(self)
    }
}

/// Where each row runs across the page. Row lines meet at one far point, as they do in a photo that leans or
/// narrows: the middle of row `v` at `dx` right of the margin is `y(v) + (s0 + s1 y(v)) dx + q dx²`.
#[derive(Clone, Debug)]
struct Rows {
    shape: [f64; 3],
    p: f64,
    k: f64,
    s0: f64,
    s1: f64,
    q: f64,
    /// Words in cells stand a little higher or lower than the numbers.
    o: f64,
    /// How far words are from the middle of their rows, in rows.
    spread: f64,
    /// The first and last row number that was read.
    first: f64,
    last: f64,
}

impl Rows {
    fn left(&self, v: f64) -> f64 {
        self.shape[0] + self.shape[1] * v + self.shape[2] * v * v
    }

    fn step(&self, v: f64) -> f64 {
        self.shape[1] + 2.0 * self.shape[2] * v
    }

    /// Which row a point is on, as a number with a fraction.
    fn v(&self, x: f64, y: f64) -> f64 {
        let dx = x - (self.p + self.k * y);
        let left = (y - self.o - self.s0 * dx - self.q * dx * dx) / (1.0 + self.s1 * dx);
        let [a, b, c] = self.shape;
        let straight = (left - a) / b;
        if c.abs() < 1e-12 {
            return straight;
        }
        let disc = b * b - 4.0 * c * (a - left);
        if disc < 0.0 {
            return straight;
        }
        let roots = [(-b + disc.sqrt()) / (2.0 * c), (-b - disc.sqrt()) / (2.0 * c)];
        roots
            .into_iter()
            .min_by(|r, s| (r - straight).abs().total_cmp(&(s - straight).abs()))
            .unwrap_or(straight)
    }

    /// Fits the lines to the words right of the margin.
    fn fit(gutter: &Gutter, words: &[Word], skip: &[bool]) -> Option<Self> {
        let first = gutter.members.first()?.value;
        let last = gutter.members.last()?.value;
        let mut rows = Self {
            shape: gutter.shape,
            p: gutter.p,
            k: gutter.k,
            s0: 0.0,
            s1: 0.0,
            q: 0.0,
            o: 0.0,
            spread: 1.0,
            first,
            last,
        };
        let edge = |w: &Word| w.x + w.w / 2.0 - (gutter.p + gutter.k * w.middle());
        let (top, bottom) = (gutter.at(first - 1.5) - 0.12, gutter.at(last + 2.0) + 0.12);
        let points: Vec<(f64, f64)> = words
            .iter()
            .enumerate()
            .filter(|(i, w)| !skip[*i] && edge(w) > gutter.right && (top..bottom).contains(&w.middle()))
            .map(|(_, w)| (w.x + w.w / 2.0, w.middle()))
            .collect();
        if points.len() < 8 {
            return None;
        }
        // How well the words fall on whole rows, whatever the small shift between words and numbers.
        let score = |rows: &Self| {
            let (mut re, mut im) = (0.0, 0.0);
            for (x, y) in &points {
                let turn = std::f64::consts::TAU * rows.v(*x, *y);
                re += turn.cos();
                im += turn.sin();
            }
            re.hypot(im)
        };
        let mut best = (f64::NEG_INFINITY, 0.0, 0.0);
        for s1 in (-30..=30).map(|i| f64::from(i) * 0.01) {
            for s0 in (-60..=60).map(|i| f64::from(i) * 0.002) {
                let found = score(&Self { s0, s1, ..rows.clone() });
                if found > best.0 {
                    best = (found, s0, s1);
                }
            }
        }
        let (mut s0, mut s1) = (best.1, best.2);
        for s1_near in (-5..=5).map(|i| s1 + f64::from(i) * 0.002) {
            for s0_near in (-5..=5).map(|i| s0 + f64::from(i) * 0.0004) {
                let found = score(&Self { s0: s0_near, s1: s1_near, ..rows.clone() });
                if found > best.0 {
                    best = (found, s0_near, s1_near);
                }
            }
        }
        (s0, s1) = (best.1, best.2);
        rows.s0 = s0;
        rows.s1 = s1;
        // The shift between the numbers and the words, from where the words fall.
        let (mut re, mut im) = (0.0, 0.0);
        for (x, y) in &points {
            let turn = std::f64::consts::TAU * rows.v(*x, *y);
            re += turn.cos();
            im += turn.sin();
        }
        rows.o = -im.atan2(re) / std::f64::consts::TAU * rows.step((first + last) / 2.0);
        // Then each word on its row, and the lines from all of them together with the numbers.
        let numbers: Vec<(f64, f64)> = gutter.members.iter().map(|n| (n.y, n.value)).collect();
        for round in 0..6 {
            let mut eq: Vec<(Vec<f64>, f64, f64)> = vec![];
            for (y, value) in &numbers {
                eq.push((vec![1.0, *value, value * value, 0.0, 0.0, 0.0, 0.0], *y, 4.0));
            }
            let reach = if round < 2 { 0.3 } else { 0.25 };
            for (x, y) in &points {
                let v = rows.v(*x, *y);
                let r = v.round();
                if (v - r).abs() > reach || r < first - 0.5 || r > last + 1.5 {
                    continue;
                }
                let left = rows.left(r);
                let dx = x - (rows.p + rows.k * left);
                eq.push((vec![1.0, r, r * r, 1.0, dx, left * dx, dx * dx], *y, 1.0));
            }
            let solved = least(&eq, 7)?;
            rows.shape = [solved[0], solved[1], solved[2]];
            rows.o = solved[3];
            rows.s0 = solved[4];
            rows.s1 = solved[5];
            rows.q = solved[6];
            if rows.step(first) <= 0.0 || rows.step(last) <= 0.0 {
                return None;
            }
        }
        let off: Vec<f64> = points
            .iter()
            .map(|(x, y)| rows.v(*x, *y))
            .filter(|v| (first - 0.5..last + 1.5).contains(v))
            .map(|v| (v - v.round()).abs())
            .collect();
        rows.spread = layout::median(off);
        Some(rows)
    }
}

// Columns

/// Column lines lean too: `x = u + (t0 + t1 u) (v - from)`, where `u` is where the column is on the row
/// `from`, and `v` is the row.
#[derive(Clone, Copy, Debug)]
struct Lean {
    t0: f64,
    t1: f64,
    from: f64,
}

impl Lean {
    fn u(&self, x: f64, v: f64) -> f64 {
        let d = v - self.from;
        (x - self.t0 * d) / (1.0 + self.t1 * d)
    }

    fn x(&self, u: f64, v: f64) -> f64 {
        u + (self.t0 + self.t1 * u) * (v - self.from)
    }
}

/// One word, placed.
#[derive(Clone, Debug)]
struct Placed {
    word: usize,
    v: f64,
    row: i64,
}

/// What a photo with the column names says, so a photo without them can go on under them.
#[derive(Clone, Debug)]
pub struct Memory {
    pub headings: Vec<String>,
    /// Where each column starts, on the row of names.
    starts: Vec<f64>,
    /// Column letters and where their middles are, on the same row.
    letters: Vec<(String, f64)>,
}

pub struct Row {
    pub cells: Vec<Cell>,
    pub doubts: Vec<Doubt>,
}

pub struct Read {
    pub headings: Vec<String>,
    pub rows: Vec<Row>,
    pub left_out: Vec<LeftOut>,
    pub columns: Columns,
    pub memory: Memory,
}

/// A column letter: its number, its text, where its middle is, its row and its word.
type Letter = (usize, String, f64, f64, usize);

/// A column letter as a number: A is 0, Z is 25 and AA is 26.
fn letter_number(text: &str) -> Option<usize> {
    if text.is_empty() || text.len() > 2 || !text.chars().all(|c| c.is_ascii_uppercase()) {
        return None;
    }
    Some(text.bytes().fold(0usize, |n, b| n * 26 + usize::from(b - b'A' + 1)) - 1)
}

/// Words next to each other with no wide gap, in a row from left to right.
fn runs(words: &[&Word], gap: f64) -> Vec<Vec<usize>> {
    let mut order: Vec<usize> = (0..words.len()).collect();
    order.sort_by(|a, b| words[*a].x.total_cmp(&words[*b].x));
    let mut out: Vec<Vec<usize>> = vec![];
    for i in order {
        match out.last_mut() {
            Some(run) if words[i].x - words[*run.last().unwrap_or(&i)].right() < gap => run.push(i),
            _ => out.push(vec![i]),
        }
    }
    out
}

/// The column names of a row. Looks can read a name twice, in other places and with other letters, so known names
/// are taken first, longest first, from words that follow each other, and words over them are dropped. What is
/// left makes names that are not known.
fn names(words: &[&Word], h: f64) -> Vec<Vec<usize>> {
    let mut order: Vec<usize> = (0..words.len()).collect();
    order.sort_by(|a, b| words[*a].x.total_cmp(&words[*b].x));
    let text = |p: &[usize]| p.iter().map(|i| words[*i].t.as_str()).collect::<Vec<_>>().join(" ");
    let span = |p: &[usize]| (words[p[0]].x, words[*p.last().unwrap_or(&p[0])].right());
    // Every way to read up to four words in a row as one known name.
    let mut known_parts: Vec<Vec<usize>> = vec![];
    let mut open: Vec<Vec<usize>> = order.iter().map(|i| vec![*i]).collect();
    while let Some(part) = open.pop() {
        if known(&text(&part)) {
            known_parts.push(part.clone());
        }
        if part.len() == 4 {
            continue;
        }
        let last = words[*part.last().unwrap_or(&part[0])];
        for next in &order {
            let w = words[*next];
            // The next word, which a box that is a little too wide may cover the start of.
            let after = w.x > last.x + 0.6 * last.w && w.right() > last.right() - 0.3 * w.w;
            // Never over a word between, or "Member ID ZIP Code" would make "Member ZIP Code" and lose the ID.
            let skips = || {
                order.iter().any(|o| {
                    let b = words[*o];
                    !part.contains(o)
                        && o != next
                        && b.x >= last.right() - 0.3 * b.w
                        && b.right() <= w.x + 0.3 * b.w
                })
            };
            if after && w.x - last.right() < 2.5 * h && !skips() {
                open.push([&part[..], &[*next]].concat());
            }
        }
    }
    let letters = |p: &[usize]| plain(&text(p)).len();
    let sure = |p: &[usize]| p.iter().map(|i| words[*i].c).sum::<f64>();
    known_parts.sort_by(|a, b| letters(b).cmp(&letters(a)).then(sure(b).total_cmp(&sure(a))));
    let over = |a: (f64, f64), b: (f64, f64)| a.1.min(b.1) - a.0.max(b.0) > 0.3 * (a.1 - a.0).min(b.1 - b.0);
    let mut out: Vec<Vec<usize>> = vec![];
    for part in known_parts {
        let (x, right) = span(&part);
        let taken = out.iter().any(|o| {
            over(span(o), (x, right))
                || plain(&text(o)) == plain(&text(&part)) && (span(o).0 - x).abs() < 0.04
        });
        if !taken {
            out.push(part);
        }
    }
    let used: Vec<(f64, f64)> = out.iter().map(|p| span(p)).collect();
    let mut rest: Vec<usize> = vec![];
    for i in order {
        let w = words[i];
        let again = |j: &usize| plain(&words[*j].t) == plain(&w.t) && (words[*j].x - w.x).abs() < 0.04;
        let read = out.iter().flatten().any(again);
        if !read
            && !used.iter().any(|u| over(*u, (w.x, w.right())))
            && !rest.iter().any(|r| over((words[*r].x, words[*r].right()), (w.x, w.right())))
        {
            rest.push(i);
        }
    }
    let refs: Vec<&Word> = rest.iter().map(|i| words[*i]).collect();
    let unknown: Vec<Vec<usize>> =
        runs(&refs, 0.9 * h).into_iter().map(|r| r.into_iter().map(|i| rest[i]).collect()).collect();
    for part in unknown {
        let letters = plain(&text(&part)).chars().filter(|c| c.is_alphabetic()).count();
        // A letter or two is a smudge, or a piece of a name that another look read whole.
        if letters < 3 {
            continue;
        }
        // One word that touches a known name is a lead that was misread, as "Mall" in "Mall ZipCd".
        let end = words[part[part.len() - 1]].right();
        let touches = out.iter_mut().find(|o| (words[o[0]].x - end).abs() < 0.6 * h);
        match touches {
            Some(known) if part.len() == 1 => known.insert(0, part[0]),
            _ => out.push(part),
        }
    }
    out.sort_by(|a, b| words[a[0]].x.total_cmp(&words[b[0]].x));
    out
}

/// Reads a photo of a spreadsheet, or says that the page is not one. `before` is what the photo before had.
pub fn read(page: &Page, before: Option<&Memory>) -> Option<Read> {
    let mut words = page.words.clone();
    let gutter = Gutter::find(&numbers(&words))?;
    let mut skip = vec![false; words.len()];
    for n in &gutter.members {
        skip[n.word] = true;
    }
    let rows = Rows::fit(&gutter, &words, &skip)?;
    let h = layout::median(words.iter().map(|w| w.h).collect());
    twice(&mut words, &mut skip, &rows);
    let words = &words;
    let margin = |w: &Word| w.right() - (gutter.p + gutter.k * w.middle()) < gutter.right + 0.3 * h;
    let placed: Vec<Placed> = words
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let v = rows.v(w.x + w.w / 2.0, w.middle());
            Placed { word: i, v, row: v.round() as i64 }
        })
        .collect();
    let first = rows.first as i64;
    let on = |row: i64| -> Vec<usize> {
        placed
            .iter()
            .filter(|p| p.row == row && !skip[p.word] && !margin(&words[p.word]))
            .map(|p| p.word)
            .collect()
    };
    // The column letters, in the band above a row.
    let letters_above = |row: f64| -> Vec<Letter> {
        let mut all: Vec<Letter> = placed
            .iter()
            .filter(|p| (row - 2.6..row - 0.4).contains(&p.v) && !margin(&words[p.word]))
            .filter_map(|p| {
                let w = &words[p.word];
                letter_number(&w.t).map(|n| (n, w.t.clone(), w.x + w.w / 2.0, p.v, p.word))
            })
            .collect();
        all.sort_by(|a, b| a.2.total_cmp(&b.2));
        rising(all)
    };
    let mut letters = letters_above(rows.first);
    // The column names are on one of the first rows. The numbers of the rows above the first one read can be cut
    // off or too small to read, so rows above it count too, and the row with the most known names wins. Without
    // them the photo goes on under the photo before.
    let candidates = ((first - 12).max(0)..first + 3).filter_map(|row| {
        let all = on(row);
        let refs: Vec<&Word> = all.iter().map(|i| &words[*i]).collect();
        let parts = names(&refs, h);
        let text = |p: &[usize]| p.iter().map(|i| refs[*i].t.as_str()).collect::<Vec<_>>().join(" ");
        let found = parts.iter().filter(|p| known(&text(p))).count();
        (found >= 2 && found * 2 >= parts.len()).then(|| {
            let named: Vec<(String, f64, f64)> =
                parts.iter().map(|p| (text(p), refs[p[0]].x, refs[p[0]].middle())).collect();
            (found, row, named)
        })
    });
    let heading = candidates
        .max_by_key(|(found, row, _)| (*found, -(row - (first - 1)).abs()))
        .map(|(_, row, named)| (row, named));
    if let Some((row, _)) = &heading
        && *row < first - 1
    {
        letters = letters_above(*row as f64 + 1.0);
    }
    let lean0 = Lean { t0: gutter.k * rows.step(rows.first), t1: 0.0, from: rows.first };
    let (from, headings, mut starts) = match (&heading, before) {
        (Some((row, named)), _) => {
            let lean = Lean { from: *row as f64, ..lean0 };
            let starts: Vec<f64> = named.iter().map(|(_, x, y)| lean.u(*x, rows.v(*x, *y))).collect();
            (*row, named.iter().map(|n| n.0.clone()).collect::<Vec<_>>(), starts)
        }
        (None, Some(memory)) => {
            // The same letters on both photos say how one lies over the other.
            let lean = Lean { from: rows.first - 1.0, ..lean0 };
            let pairs: Vec<(f64, f64)> = memory
                .letters
                .iter()
                .filter_map(|(t, at)| letters.iter().find(|l| l.1 == *t).map(|l| (*at, lean.u(l.2, l.3))))
                .collect();
            if pairs.len() < 2 {
                return None;
            }
            let n = if pairs.len() >= 6 { 3 } else { 2 };
            let eq: Vec<(Vec<f64>, f64, f64)> =
                pairs.iter().map(|(a, b)| (vec![1.0, *a, a * a][..n].to_vec(), *b, 1.0)).collect();
            let map = least(&eq, n)?;
            let to = |u: f64| map[0] + map[1] * u + if n == 3 { map[2] * u * u } else { 0.0 };
            if !(0.3..3.0).contains(&map[1]) {
                return None;
            }
            let starts: Vec<f64> = memory.starts.iter().map(|s| to(*s)).collect();
            (first - 1, memory.headings.clone(), starts)
        }
        (None, None) => return None,
    };
    let mut lean = Lean { from: from as f64, ..lean0 };
    // The last row that is whole: the sheet tabs below cover part of the next one.
    let tabs = placed
        .iter()
        .filter(|p| p.v > rows.first + 2.0)
        .filter(|p| {
            let t = plain(&words[p.word].t);
            t.starts_with("sheet") && t.len() <= 7
        })
        .map(|p| rows.v(words[p.word].x, words[p.word].y))
        .fold(f64::INFINITY, f64::min);
    let end = if tabs.is_finite() { tabs - 0.75 } else { rows.last + 1.5 };
    let body: Vec<i64> = ((from + 1)..=(end.ceil() as i64)).collect();
    // Where columns start, from the words that start cells, and how they lean.
    let column = |starts: &[f64], s: f64| -> Option<usize> {
        let edge = |c: usize| {
            let before = if c == 0 { starts[0] - 0.2 } else { starts[c - 1] };
            starts[c] - (0.4 * (starts[c] - before)).min(1.5 * h)
        };
        (0..starts.len()).rev().find(|c| edge(*c) <= s)
    };
    let named = heading.is_some();
    for _ in 0..3 {
        // Where values start, on the row of names.
        let mut points: Vec<(f64, f64, f64)> = vec![];
        for row in &body {
            let all = on(*row);
            let refs: Vec<&Word> = all.iter().map(|i| &words[*i]).collect();
            for run in runs(&refs, 0.9 * h) {
                let w = refs[run[0]];
                let v = rows.v(w.x + w.w / 2.0, w.middle());
                points.push((lean.u(w.x, v), v - lean.from, w.x));
            }
        }
        // Values start where their column does, and a name can be read a little aside. Each column moves to the
        // nearest place where several values start.
        let mut at: Vec<f64> = points.iter().map(|p| p.0).collect();
        at.sort_by(f64::total_cmp);
        let mut places: Vec<(f64, usize)> = vec![];
        let mut group: Vec<f64> = vec![];
        for u in at.iter().copied().chain([f64::INFINITY]) {
            if group.last().is_some_and(|l| u - l > 0.6 * h) {
                if group.len() >= 3 {
                    places.push((layout::median(group.clone()), group.len()));
                }
                group.clear();
            }
            group.push(u);
        }
        let mut pairs: Vec<(f64, usize, usize)> = vec![];
        for (c, start) in starts.iter().enumerate() {
            let room = |o: Option<&f64>| o.map_or(f64::INFINITY, |o| 0.45 * (o - start).abs());
            let reach = (5.0 * h)
                .min(room(c.checked_sub(1).and_then(|b| starts.get(b))))
                .min(room(starts.get(c + 1)));
            for (k, place) in places.iter().enumerate() {
                if (place.0 - start).abs() < reach {
                    pairs.push(((place.0 - start).abs(), c, k));
                }
            }
        }
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut moved, mut taken) = (vec![false; starts.len()], vec![false; places.len()]);
        for (_, c, k) in pairs {
            if !moved[c] && !taken[k] {
                starts[c] = places[k].0;
                (moved[c], taken[k]) = (true, true);
            }
        }
        let mut found: Vec<Vec<(f64, f64)>> = vec![vec![]; starts.len()];
        for (u, d, x) in &points {
            if let Some(c) = column(&starts, *u) {
                found[c].push((*d, *x));
            }
        }
        let mut eq = vec![];
        for (c, points) in found.iter().enumerate() {
            if points.len() < 4 {
                continue;
            }
            let line = least(&points.iter().map(|(d, x)| (vec![1.0, *d], *x, 1.0)).collect::<Vec<_>>(), 2);
            if let Some(line) = line {
                eq.push((vec![1.0, starts[c]], line[1], points.len() as f64));
            }
        }
        lean = match eq.len() {
            0 => lean,
            1 => Lean { t0: eq[0].1, t1: 0.0, ..lean },
            _ => match least(&eq, 2) {
                Some(t) => Lean { t0: t[0], t1: t[1], ..lean },
                None => lean,
            },
        };
    }
    let mut out = Read {
        headings: headings.clone(),
        rows: vec![],
        left_out: vec![],
        columns: Columns { page: page.id.clone(), edges: vec![], named, sure: rows.spread < 0.1 },
        memory: Memory { headings: headings.clone(), starts: starts.clone(), letters: vec![] },
    };
    out.memory.letters = letters.iter().map(|l| (l.1.clone(), lean.u(l.2, l.3))).collect();
    let bottom = words.iter().map(|w| w.y + w.h).fold(0.0, f64::max);
    out.columns.edges = (0..starts.len())
        .map(|c| {
            let u = starts[c] - 0.3 * h;
            let (top, low) = (rows.v(u, 0.0), rows.v(u, bottom));
            (lean.x(u, top), lean.x(u, low))
        })
        .collect();
    // What is not in the list: chrome above it, its names, and the tabs below.
    let mut leave = |all: Vec<usize>, why: Why| {
        let refs: Vec<Word> = all.iter().map(|i| words[*i].clone()).collect();
        for line in layout::lines(&refs) {
            out.left_out.push(LeftOut { page: page.id.clone(), text: layout::line_text(&line), why });
        }
    };
    let used: Vec<bool> = placed
        .iter()
        .map(|p| skip[p.word] || margin(&words[p.word]) || letters.iter().any(|l| l.4 == p.word))
        .collect();
    leave(
        placed.iter().filter(|p| !used[p.word] && p.v < from as f64 - 0.5).map(|p| p.word).collect(),
        Why::Title,
    );
    if heading.is_some() {
        leave(on(from), Why::Heading);
    }
    leave(placed.iter().filter(|p| !used[p.word] && p.v >= end + 0.5).map(|p| p.word).collect(), Why::Footer);
    let typical = h;
    // Where the first word of each cell starts, by row and column.
    let mut lead: Vec<Vec<Option<f64>>> = vec![];
    for row in body {
        let all = on(row);
        if all.is_empty() {
            continue;
        }
        let cut = row as f64 + 0.5 > end;
        let refs: Vec<&Word> = all.iter().map(|i| &words[*i]).collect();
        let mut cells = vec![Cell::default(); starts.len()];
        let mut last: Option<(usize, f64)> = None;
        let mut ends: Vec<Option<f64>> = vec![None; starts.len()];
        let mut firsts: Vec<Option<f64>> = vec![None; starts.len()];
        for run in runs(&refs, 0.9 * typical) {
            for (k, i) in run.iter().enumerate() {
                let w = refs[*i];
                let v = rows.v(w.x + w.w / 2.0, w.middle());
                let own = column(&starts, lean.u(w.x, v));
                let at = match (own, last) {
                    // A word right after another one runs on from its cell, over the empty cells beside it.
                    (Some(c), Some((b, right))) if k > 0 && c != b && w.x - right < 0.45 * typical => {
                        cells[b].crosses = true;
                        cells[c].crosses = true;
                        b
                    }
                    (Some(c), Some((b, right))) if c != b && w.x - right < 0.8 * typical => {
                        cells[b].crosses = true;
                        cells[c].crosses = true;
                        c
                    }
                    (Some(c), _) => c,
                    (None, _) => continue,
                };
                let u = lean.u(w.x, v);
                let cell = &mut cells[at];
                match ends[at] {
                    // Values start where their column does. One that starts far into it may be of the next one.
                    None if u - starts[at] > 3.0 * typical => cell.crosses = true,
                    // A wide gap inside a cell can be between two values.
                    Some(end) if w.x - end > 1.2 * typical => cell.crosses = true,
                    _ => {}
                }
                if ends[at].is_none() {
                    firsts[at] = Some(u);
                }
                ends[at] = Some(w.right());
                layout::add_word(cell, &page.id, w);
                // Above the first row number that was read, the rows are only drawn on from below.
                if (v - v.round()).abs() > 0.3 || rows.spread > 0.12 || row < first {
                    cell.between = true;
                }
                if cut || w.h < 0.7 * typical && w.t.chars().count() > 2 {
                    cell.cut = true;
                }
                last = Some((at, w.right()));
            }
        }
        if layout::filled(&cells) == 0 {
            continue;
        }
        let mut doubts = vec![];
        if layout::filled(&cells) == 1 {
            doubts.push(Doubt::Alone);
        }
        lead.push(firsts);
        if rows.spread > 0.12 {
            doubts.push(Doubt::Fit);
        }
        out.rows.push(Row { cells, doubts });
    }
    // Values of a column start together. When they don't, the lean of the photo was not followed well and some may
    // be of the column beside: a column whose values spread is marked, and so is a value far from the others.
    for c in 0..starts.len() {
        let mut us: Vec<f64> = lead.iter().filter_map(|l| l[c]).collect();
        if us.len() < 4 {
            continue;
        }
        us.sort_by(f64::total_cmp);
        let at = |q: f64| us[((us.len() - 1) as f64 * q).round() as usize];
        let (low, middle, high) = (at(0.1), at(0.5), at(0.9));
        let spread = high - low > 1.2 * typical;
        for (row, l) in out.rows.iter_mut().zip(&lead) {
            if let Some(u) = l[c]
                && (spread || (u - middle).abs() > 1.5 * typical)
            {
                row.cells[c].crosses = true;
            }
        }
    }
    (!out.rows.is_empty()).then_some(out)
}

/// Letters to change to make one text the other.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut before = row[0];
        row[0] = i + 1;
        for j in 0..b.len() {
            let next = (before + usize::from(ca != b[j])).min(row[j] + 1).min(row[j + 1] + 1);
            before = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

/// Two looks can put one word on two printed lines, or a little aside. On its row it is one word: the reading
/// that more looks saw stays, and one that says something else is kept beside it.
fn twice(words: &mut [Word], skip: &mut [bool], rows: &Rows) {
    let v: Vec<f64> = words.iter().map(|w| rows.v(w.x + w.w / 2.0, w.middle())).collect();
    for i in 0..words.len() {
        for j in 0..words.len() {
            if i == j || skip[i] || skip[j] || (v[i] - v[j]).abs() > 0.4 {
                continue;
            }
            let (a, b) = (&words[i], &words[j]);
            let wide = a.w.max(b.w);
            let overlap = a.right().min(b.right()) - a.x.max(b.x);
            let (pa, pb) = (plain(&a.t), plain(&b.t));
            let alike = distance(&pa, &pb) * 3 <= pa.chars().count().max(pb.chars().count());
            let near = (a.x + a.w / 2.0 - b.x - b.w / 2.0).abs() < 0.75 * wide;
            if overlap < 0.6 * wide && !(alike && near) {
                continue;
            }
            // The word that stays: one that more looks saw, holds the other, or is surer or longer.
            let rank = |w: &Word, p: &str, other: &str| {
                (!w.once, p.contains(other), (w.c * 100.0) as i64, p.chars().count())
            };
            let keep_a = (rank(a, &pa, &pb), i) > (rank(b, &pb, &pa), j);
            if !keep_a {
                continue;
            }
            if !pa.contains(&pb) {
                let other = words[j].t.clone();
                words[i].alts.push(other);
            }
            skip[j] = true;
        }
    }
}

/// The letters that go up from left to right, the longest such run.
fn rising(all: Vec<Letter>) -> Vec<Letter> {
    let n = all.len();
    let mut best: Vec<(usize, Option<usize>)> = vec![(1, None); n];
    for i in 0..n {
        for j in 0..i {
            if all[j].0 < all[i].0 && best[j].0 + 1 > best[i].0 {
                best[i] = (best[j].0 + 1, Some(j));
            }
        }
    }
    let Some(mut at) = (0..n).max_by_key(|i| best[*i].0) else { return vec![] };
    let mut out = vec![all[at].clone()];
    while let Some(prev) = best[at].1 {
        out.push(all[prev].clone());
        at = prev;
    }
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spreadsheet_names_with_a_lead_are_known() {
        for (text, want) in [
            ("MbrLastName", Some("last_name")),
            ("MbrFirstName", Some("first_name")),
            ("Humana ID", Some("member_id")),
            ("Mail ZipCd", Some("zip")),
            ("Mail Cnty", Some("county")),
            ("Resident Address", Some("address")),
            ("Resident Address 2", Some("address_2")),
            ("Resident Address 3", Some("address_3")),
            ("Resident City", Some("city")),
            ("Resident State", Some("state")),
            ("ZIP Code", Some("zip")),
            ("Postal", Some("zip")),
            ("Mbr DOB", Some("birth_date")),
            ("Date of Birth", Some("birth_date")),
            ("ID", None),
            ("Client ID", None),
            ("Mbr ID", Some("member_id")),
            ("Mail", None),
            ("Favorite Color", None),
        ] {
            assert_eq!(name_of(text), want, "{text}");
        }
    }

    /// A photo that leans and narrows: rows drop more at the top than at the bottom, and much more than a row
    /// from the first column to the last.
    fn leaning(extra: &[(&str, f64, f64)]) -> Page {
        let row_y = |r: f64, x: f64| {
            let left = 0.1 + 0.022 * r;
            left + (0.05 - 0.04 * left) * (x - 0.03)
        };
        let word = |t: &str, x: f64, y: f64| Word {
            t: t.into(),
            c: 1.0,
            x,
            y: y - 0.006,
            w: 0.0065 * t.len() as f64,
            h: 0.012,
            ..Word::default()
        };
        let mut words = vec![];
        let starts = [0.08, 0.25, 0.4, 0.8, 0.9];
        let heads = ["MbrLastName", "MbrFirstName", "Mail ZipCd", "Resident City", "Resident State"];
        for r in 1..=30 {
            let r = f64::from(r);
            words.push(word(&format!("{r}"), 0.025, row_y(r, 0.03)));
            for (c, x) in starts.iter().enumerate() {
                let text = if r == 1.0 {
                    heads[c].to_owned()
                } else {
                    format!("{}{}", ["L", "F", "Z", "C", "S"][c], r)
                };
                let mut at = *x;
                for part in text.split(' ') {
                    words.push(word(part, at, row_y(r, at + 0.02)));
                    at += 0.0065 * part.len() as f64 + 0.004;
                }
            }
        }
        for (t, x, r) in extra {
            words.push(word(t, *x, row_y(*r, *x)));
        }
        Page { id: "p".into(), words, ..Page::default() }
    }

    #[test]
    fn rows_follow_the_lean_of_the_photo_and_a_word_between_two_is_marked() {
        let read = read(&leaning(&[("ZZZ", 0.4, 12.5)]), None).unwrap();
        assert_eq!(
            read.headings,
            ["MbrLastName", "MbrFirstName", "Mail ZipCd", "Resident City", "Resident State"]
        );
        assert_eq!(read.rows.len(), 29);
        for (at, row) in read.rows.iter().enumerate() {
            let r = at + 2;
            for (c, lead) in ["L", "F", "Z", "C", "S"].iter().enumerate() {
                let cell = &row.cells[c];
                let want = format!("{lead}{r}");
                if cell.text != want {
                    assert!(cell.between || cell.crosses, "row {r} column {c}: {} is not marked", cell.text);
                }
            }
            assert!(!row.cells[3].between, "the city of row {r} is sure");
        }
        let marked =
            read.rows.iter().flat_map(|r| &r.cells).filter(|c| c.text.contains("ZZZ")).all(|c| c.between);
        assert!(marked, "a word between two rows is marked");
    }

    #[test]
    fn a_page_without_row_numbers_is_not_a_screen() {
        let mut page = leaning(&[]);
        page.words.retain(|w| !w.t.chars().all(|c| c.is_ascii_digit()));
        assert!(read(&page, None).is_none());
    }

    #[test]
    fn a_name_is_never_made_over_a_word_between() {
        let words: Vec<Word> =
            [("Member", 0.173, 0.202), ("ID", 0.203, 0.213), ("ZIP", 0.219, 0.231), ("Code", 0.232, 0.253)]
                .iter()
                .map(|(t, x, right)| Word {
                    t: (*t).into(),
                    c: 1.0,
                    x: *x,
                    y: 0.1,
                    w: right - x,
                    h: 0.012,
                    ..Word::default()
                })
                .collect();
        let refs: Vec<&Word> = words.iter().collect();
        let found: Vec<String> = names(&refs, 0.012)
            .iter()
            .map(|p| p.iter().map(|i| words[*i].t.as_str()).collect::<Vec<_>>().join(" "))
            .collect();
        assert_eq!(found, ["Member ID", "ZIP Code"]);
    }

    #[test]
    fn letters_count_like_a_spreadsheet() {
        assert_eq!(letter_number("A"), Some(0));
        assert_eq!(letter_number("Y"), Some(24));
        assert_eq!(letter_number("AA"), Some(26));
        assert_eq!(letter_number("a"), None);
        assert_eq!(letter_number("OHIO"), None);
    }
}
