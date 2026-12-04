//! Prints of a wide spreadsheet: a heading on one page only, pages that lie differently, and cells that are cut
//! off or touch. Columns are learned from the heading, and fitted to every page by what their cells hold.

use super::{
    ink, layout,
    layout::{Cell, Columns, Doubt, LeftOut, Page, Spot, Why, Word, plain},
    pieces,
};

/// What a column of such a print holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Last,
    First,
    Name,
    Product,
    /// The carrier's number for the person.
    Id,
    /// The number of one policy.
    Policy,
    Effective,
    Status,
    Inactive,
    Signed,
    Phone,
    Email,
    Birth,
    Allowance,
    Other,
}

const ROLES: &[(Role, &str, &[&str])] = &[
    (Role::Last, "last", &["lastname", "memberlastname", "surname"]),
    (Role::First, "first", &["firstname", "memberfirstname", "givenname"]),
    (Role::Name, "name", &["membername", "fullname", "customername", "clientname"]),
    (Role::Product, "product", &["salesproduct", "productname", "product", "planname", "plantype"]),
    (Role::Id, "id", &["memberid", "membernumber", "subscriberid", "carrierid"]),
    (Role::Policy, "policy", &["policynumber", "policyid", "contractnumber"]),
    (Role::Effective, "effective", &["effectivedate", "effdate", "coverageeffective", "coveragestart"]),
    (Role::Status, "status", &["policystatus", "memberstatus", "enrollmentstatus", "status"]),
    (
        Role::Inactive,
        "inactive",
        &["inactivedate", "inactivationdate", "termdate", "terminationdate", "enddate"],
    ),
    (Role::Signed, "signed", &["signaturedate", "signeddate", "saledate", "applicationdate", "writtendate"]),
    (Role::Phone, "phone", &["phone", "phonenumber", "homephone", "primaryphone", "telephone"]),
    (Role::Email, "email", &["email", "emailaddress"]),
    (Role::Birth, "birth", &["birthdate", "dateofbirth", "dob"]),
    (Role::Allowance, "allowance", &["hoa", "hoaflag", "hoaqualified", "healthyoptionsallowance", "hoaind"]),
    (Role::Other, "address", &["address", "streetaddress", "mailingaddress"]),
    (Role::Other, "city", &["city"]),
    (Role::Other, "state", &["state"]),
    (Role::Other, "zip", &["zip", "zipcode"]),
    (Role::Other, "county", &["county"]),
    (Role::Other, "agent", &["agentname", "agentid", "writingagent"]),
    (Role::Other, "premium", &["premium"]),
    (Role::Other, "secret", &["ssn", "socialsecurity", "medicareid", "mbi"]),
];

impl Role {
    pub fn name(self) -> &'static str {
        ROLES.iter().find(|r| r.0 == self).map_or("other", |r| r.1)
    }

    fn holds(self) -> Holds {
        match self {
            Self::Effective | Self::Inactive | Self::Signed | Self::Birth => Holds::Date,
            Self::Id | Self::Policy => Holds::Id,
            Self::Phone => Holds::Phone,
            Self::Email => Holds::Email,
            Self::Allowance => Holds::Flag,
            Self::Other => Holds::Any,
            _ => Holds::Text,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Holds {
    Date,
    Id,
    Phone,
    Email,
    Flag,
    Text,
    Any,
}

/// Letters that look alike in small print count as the same one.
fn alike(c: char) -> char {
    match c {
        'l' | '1' | 'ı' | 'í' | 'ł' | 'j' => 'i',
        '0' => 'o',
        c => c,
    }
}

/// Words that can stand before the name of a column without changing what it holds, as in "MbrLastName".
const MEMBER: &[&str] = &["mbr", "mem", "member"];
/// Carriers put their name before the member ID, as in "Humana ID".
const CARRIERS: &[&str] = &["humana", "aetna", "uhc", "anthem", "cigna", "wellcare", "devoted", "carrier"];

/// The longest start of a known name that a text begins with: the role, its length, and whether it is whole.
fn known(text: &str) -> Option<(Role, usize, bool)> {
    let starts = |words: &'static [&'static str], carrier: bool| {
        words.iter().filter(|w| text.starts_with(*w)).map(move |w| (w.len(), carrier))
    };
    let mut best: Option<(Role, usize, bool)> = None;
    for (skip, carrier) in
        std::iter::once((0, false)).chain(starts(MEMBER, false)).chain(starts(CARRIERS, true))
    {
        for (role, _, names) in ROLES {
            if carrier && *role != Role::Id {
                continue;
            }
            for name in *names {
                // "MbrLastName" is "LastName", and "Humana ID" or "MbrID" is "MemberID".
                let name = if skip > 0 { name.strip_prefix("member").unwrap_or(name) } else { name };
                let same = name
                    .chars()
                    .map(alike)
                    .zip(text[skip..].chars().map(alike))
                    .take_while(|(a, b)| a == b)
                    .count();
                let whole = same == name.len();
                let n = skip + same;
                // A cut-off name still needs enough letters to tell it from the others.
                if (whole || same >= 6) && best.is_none_or(|b| (n, whole) > (b.1, b.2)) {
                    best = Some((*role, n, whole));
                }
            }
        }
    }
    best
}

pub fn role(heading: &str) -> Option<Role> {
    let text = plain(heading);
    known(&text).filter(|(_, n, _)| n + 3 >= text.len()).map(|(r, ..)| r)
}

#[derive(Clone, Debug)]
struct Column {
    name: String,
    role: Role,
    holds: Holds,
    /// Where it starts, in the measure of the heading page.
    left: f64,
    /// Where its values usually start and end.
    start: Option<f64>,
    end: Option<f64>,
}

pub struct Sheet {
    columns: Vec<Column>,
    page: String,
    line: usize,
}

#[derive(Debug)]
pub struct Row {
    pub cells: Vec<Cell>,
    pub doubts: Vec<Doubt>,
}

pub struct Read {
    pub rows: Vec<Row>,
    pub left_out: Vec<LeftOut>,
    pub columns: Columns,
}

// Content

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Content {
    Date,
    Phone,
    Id,
    Email,
    Flag,
    /// Only number signs, because the column was too narrow to print the value.
    Signs,
    /// A word that stands for no value.
    Nothing,
    /// Digits with something wrong about them.
    Digits,
    Text,
}

pub fn placeholder(text: &str) -> bool {
    matches!(
        plain(text).as_str(),
        "unavailable"
            | "notavailable"
            | "na"
            | "none"
            | "null"
            | "unknown"
            | "notprovided"
            | "nophone"
            | "noemail"
    )
}

pub fn signs(text: &str) -> bool {
    let count = text.chars().filter(|c| *c == '#').count();
    let all = text.chars().filter(|c| !c.is_whitespace()).count();
    // Cut and smeared number signs read as an H or two.
    count >= 3 && count * 10 >= all * 6 && !text.chars().any(|c| c.is_ascii_digit())
}

/// True for words among which a value of another column stands, such as a date.
pub fn foreign(text: &str) -> bool {
    let odd = |t: &String| {
        matches!(
            content(t.trim()),
            Content::Date | Content::Phone | Content::Id | Content::Email | Content::Signs
        )
    };
    text.contains('#') || text.split_whitespace().flat_map(parts).any(|t| odd(&t))
}

fn content(text: &str) -> Content {
    let digits = text.chars().filter(char::is_ascii_digit).count();
    let chars = text.chars().count();
    if signs(text) {
        Content::Signs
    } else if placeholder(text) {
        Content::Nothing
    } else if text.contains('@') {
        Content::Email
    } else if date(text) {
        Content::Date
    } else if layout::phone_like(text) {
        Content::Phone
    } else if super::secret::member_id(text) {
        Content::Id
    } else if chars == 1 && text.chars().all(char::is_alphabetic) {
        Content::Flag
    } else if digits >= 4 && digits * 2 >= chars {
        Content::Digits
    } else {
        Content::Text
    }
}

fn date(text: &str) -> bool {
    layout::date_like(text) && text.len() >= 8 && text.contains('/')
}

/// What it costs to say that a column holds this content.
fn misfit(holds: Holds, content: Content) -> f64 {
    const NEVER: f64 = 0.06;
    match (holds, content) {
        (Holds::Any, _) | (_, Content::Nothing) => 0.0,
        (Holds::Date, Content::Date | Content::Signs) => 0.0,
        (Holds::Id, Content::Id) | (Holds::Phone, Content::Phone) => 0.0,
        (Holds::Email, Content::Email) | (Holds::Flag, Content::Flag) => 0.0,
        (Holds::Date | Holds::Id | Holds::Phone, Content::Digits) => 0.004,
        (Holds::Text, Content::Text) => 0.0,
        (Holds::Text, Content::Flag) => 0.004,
        (Holds::Email, Content::Text) => 0.012,
        (Holds::Flag, Content::Text) => 0.03,
        // A row of number signs can stand for a number of any kind.
        (Holds::Id | Holds::Phone, Content::Signs) => 0.03,
        _ => NEVER,
    }
}

/// Where the parts of a run of text begin: dates, phones, member IDs and number signs end what comes before them.
fn seams(text: &str) -> Vec<usize> {
    let chars: Vec<char> = text.chars().collect();
    let digit = |i: usize| chars.get(i).is_some_and(char::is_ascii_digit);
    let run = |from: usize, n: usize| (from..from + n).all(digit);
    let is = |i: usize, c: char| chars.get(i) == Some(&c);
    let mut out = vec![];
    let mut i = 0;
    while i < chars.len() {
        let date = [(2, 2), (1, 2), (2, 1), (1, 1)].into_iter().find(|(m, d)| {
            run(i, *m)
                && is(i + m, '/')
                && run(i + m + 1, *d)
                && is(i + m + d + 1, '/')
                && run(i + m + d + 2, 4)
        });
        let phone = run(i, 3) && is(i + 3, '-') && run(i + 4, 3) && is(i + 7, '-') && run(i + 8, 4);
        let id = chars[i].is_ascii_uppercase() && run(i + 1, 8) && !digit(i + 9);
        let mut signs = 0;
        while is(i + signs, '#') {
            signs += 1;
        }
        let size = match (date, phone, id) {
            (Some((m, d)), ..) => m + d + 6,
            (_, true, _) => 12,
            (_, _, true) => 9,
            _ if signs >= 4 => signs,
            _ => 0,
        };
        if size > 0 {
            out.push(i);
            out.push(i + size);
            i += size;
        } else {
            i += 1;
        }
    }
    out.retain(|at| *at > 0 && *at < chars.len());
    out.dedup();
    out
}

/// The parts of a run of text.
pub fn parts(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut ends = vec![0];
    ends.extend(seams(text));
    ends.push(chars.len());
    ends.windows(2).map(|p| chars[p[0]..p[1]].iter().collect()).collect()
}

/// A rough width of each letter, to tell where in a word a part begins.
fn weight(c: char) -> f64 {
    match c {
        'i' | 'l' | 'j' | '\'' | '.' | ',' | '/' | 'I' | 't' | 'f' | '!' | '|' => 0.5,
        'r' | '-' => 0.6,
        'm' | 'w' | 'M' | 'W' | '@' => 1.5,
        c if c.is_uppercase() => 1.25,
        _ => 1.0,
    }
}

/// The word in parts, each where it stands on the page.
fn split(word: &Word, at: &[usize]) -> Vec<Word> {
    let chars: Vec<char> = word.t.chars().collect();
    let total: f64 = chars.iter().map(|c| weight(*c)).sum();
    let x = |n: usize| word.x + word.w * chars[..n].iter().map(|c| weight(*c)).sum::<f64>() / total.max(1e-6);
    let mut edges = vec![0];
    edges.extend_from_slice(at);
    edges.push(chars.len());
    let alts: Vec<Vec<char>> = word.alts.iter().map(|a| a.chars().collect()).collect();
    edges
        .windows(2)
        .enumerate()
        .map(|(n, pair)| {
            let part: String = chars[pair[0]..pair[1]].iter().collect();
            let mut out = Word { t: part.clone(), x: x(pair[0]), ..word.clone() };
            out.w = x(pair[1]) - out.x;
            out.loose = n == 0 && word.loose;
            out.alts = vec![];
            for other in &alts {
                let parts = seams(&other.iter().collect::<String>());
                let same = parts.len() == at.len();
                let mut ends = vec![0];
                ends.extend(parts);
                ends.push(other.len());
                if same {
                    let text: String = other[ends[n]..ends[n + 1]].iter().collect();
                    if text.trim() != part {
                        out.alts.push(text.trim().to_owned());
                    }
                } else {
                    // Which part the other reading differs in can't be told.
                    out.unsure = true;
                }
            }
            out
        })
        .collect()
}

#[derive(Clone, Debug)]
struct Piece {
    word: Word,
    content: Content,
    /// Where it starts and ends in the measure of the heading page.
    from: f64,
    to: f64,
}

/// Puts a page in the measure of the heading page: x becomes `a + b x + c y + d x y`.
#[derive(Clone, Copy, Debug)]
struct Fit {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
}

impl Fit {
    const SAME: Self = Self { a: 0.0, b: 1.0, c: 0.0, d: 0.0 };

    fn at(&self, x: f64, y: f64) -> f64 {
        self.a + self.b * x + self.c * y + self.d * x * y
    }

    /// The place on the page for a place on the heading page.
    fn back(&self, at: f64, y: f64) -> f64 {
        (at - self.a - self.c * y) / (self.b + self.d * y).max(0.1)
    }

    /// Least squares. Fewer points get fewer freedoms.
    fn solve(points: &[(f64, f64, f64)]) -> Option<Self> {
        let free = match points.len() {
            0..3 => return None,
            3..12 => 2,
            12..40 => 3,
            _ => 4,
        };
        let row = |x: f64, y: f64| [1.0, x, y, x * y];
        let mut m = [[0.0f64; 5]; 4];
        for (x, y, want) in points {
            let r = row(*x, *y);
            for i in 0..free {
                for j in 0..free {
                    m[i][j] += r[i] * r[j];
                }
                m[i][4] += r[i] * want;
            }
        }
        for i in 0..free {
            let pivot = (i..free).max_by(|a, b| m[*a][i].abs().total_cmp(&m[*b][i].abs()))?;
            m.swap(i, pivot);
            if m[i][i].abs() < 1e-9 {
                return None;
            }
            for k in 0..free {
                if k != i {
                    let f = m[k][i] / m[i][i];
                    let from = m[i];
                    m[k].iter_mut().zip(from).for_each(|(a, b)| *a -= f * b);
                }
            }
        }
        let v = |i: usize| if i < free { m[i][4] / m[i][i] } else { 0.0 };
        let fit = Self { a: v(0), b: v(1), c: v(2), d: v(3) };
        (0.4..2.5).contains(&fit.b).then_some(fit)
    }
}

impl Sheet {
    /// Finds the heading of a spreadsheet print and learns its columns.
    pub fn learn(pages: &[Page]) -> Option<Self> {
        pages.iter().filter(|p| p.manual.is_none() && !p.lines.is_empty()).find_map(|page| {
            (0..page.lines.len().min(8)).find_map(|line| {
                let columns = headings(&on_line(page, line))?;
                let mut sheet = Self { columns, page: page.id.clone(), line };
                sheet.learn_places(page)?;
                Some(sheet)
            })
        })
    }

    pub fn headings(&self) -> Vec<String> {
        self.columns.iter().map(|c| c.name.clone()).collect()
    }

    /// Where values stand in their columns, from the page that has the heading.
    fn learn_places(&mut self, page: &Page) -> Option<()> {
        let mut fit = Fit::SAME;
        for round in 0..3 {
            let mut found: Vec<Vec<(f64, f64)>> = vec![vec![]; self.columns.len()];
            for line in self.line + 1..page.lines.len() {
                let mut taken = vec![false; self.columns.len()];
                for piece in split_line(page, line, &fit) {
                    let holds = match piece.content {
                        Content::Date => Holds::Date,
                        Content::Id => Holds::Id,
                        Content::Phone => Holds::Phone,
                        Content::Email => Holds::Email,
                        Content::Flag => Holds::Flag,
                        _ => continue,
                    };
                    let middle = (piece.from + piece.to) / 2.0;
                    // The edge of a column is not known yet, so the nearest of its kind has it.
                    let at = (0..self.columns.len())
                        .filter(|i| self.columns[*i].holds == holds && !taken[*i])
                        .min_by(|a, b| {
                            let far = |i: usize| {
                                let right = self.columns.get(i + 1).map_or(1.0, |c| c.left);
                                match round {
                                    0 if holds == Holds::Date => {
                                        (middle - (self.columns[i].left + right) / 2.0).abs()
                                    }
                                    0 => (piece.from - self.columns[i].left).abs(),
                                    _ => (middle - self.middle(i)).abs(),
                                }
                            };
                            far(*a).total_cmp(&far(*b))
                        });
                    if let Some(at) = at {
                        taken[at] = true;
                        found[at].push((piece.from, piece.to));
                    }
                }
            }
            for (column, places) in self.columns.iter_mut().zip(&found) {
                if !places.is_empty() {
                    column.start = Some(layout::median(places.iter().map(|p| p.0).collect()));
                    column.end = Some(layout::median(places.iter().map(|p| p.1).collect()));
                }
            }
            self.learn_text(page, &fit);
            fit = self.fit(page, fit)?.0;
            if round == 1 {
                self.add_unnamed(page, &fit);
            }
        }
        let known = self.columns.iter().filter(|c| c.holds != Holds::Text && c.start.is_some()).count();
        (known >= 2).then_some(())
    }

    /// Words start at the left of their column.
    fn learn_text(&mut self, page: &Page, fit: &Fit) {
        const REACH: f64 = 0.032;
        let starts: Vec<f64> = (self.line + 1..page.lines.len())
            .flat_map(|l| split_line(page, l, fit))
            .filter(|p| matches!(p.content, Content::Text | Content::Nothing))
            .map(|p| p.from)
            .collect();
        let rows = page.lines.len().saturating_sub(self.line + 1);
        let mut before = -1.0;
        for column in &mut self.columns {
            if matches!(column.holds, Holds::Text | Holds::Any) {
                let near = |at: f64| starts.iter().filter(move |s| (**s - at).abs() < 0.0035);
                // The reader guesses where a name of a column stands, and the values below it know.
                let best = starts
                    .iter()
                    .filter(|s| (**s - column.left).abs() < REACH && **s > before + 0.012)
                    .map(|s| (near(*s).count() as f64 * (1.0 - (s - column.left).abs() / (1.4 * REACH)), *s))
                    .max_by(|a, b| a.0.total_cmp(&b.0));
                column.start = best
                    .filter(|(score, _)| *score >= 2.0_f64.min(0.6 * rows as f64))
                    .map(|(_, at)| layout::median(near(at).copied().collect()));
            }
            before = column.start.unwrap_or(column.left);
        }
    }

    /// A name that the reader missed still has values below it, and they make a column that the user can match.
    fn add_unnamed(&mut self, page: &Page, fit: &Fit) {
        let kinds = [
            (Content::Date, Holds::Date),
            (Content::Phone, Holds::Phone),
            (Content::Email, Holds::Email),
            (Content::Id, Holds::Id),
        ];
        for (content, holds) in kinds {
            let mut stray: Vec<(f64, f64)> = (self.line + 1..page.lines.len())
                .flat_map(|l| split_line(page, l, fit))
                .filter(|p| p.content == content)
                .filter(|p| {
                    let middle = (p.from + p.to) / 2.0;
                    let near = |c: &Column| {
                        let far = |(a, b): (f64, f64)| {
                            let all = (middle - (a + b) / 2.0).abs();
                            // A long or short value still starts in the same place.
                            if holds == Holds::Date { all } else { all.min((p.from - a).abs()) }
                        };
                        c.holds == holds && c.start.zip(c.end).is_some_and(|c| far(c) < 0.02)
                    };
                    !self.columns.iter().any(near)
                })
                .map(|p| (p.from, p.to))
                .collect();
            stray.sort_by(|a, b| a.0.total_cmp(&b.0));
            while !stray.is_empty() {
                let first = stray[0].0;
                let (group, rest): (Vec<_>, Vec<_>) = stray.into_iter().partition(|p| p.0 < first + 0.02);
                stray = rest;
                if group.len() < 4 {
                    continue;
                }
                let start = layout::median(group.iter().map(|p| p.0).collect());
                let end = layout::median(group.iter().map(|p| p.1).collect());
                let at = self.columns.iter().position(|c| c.left > start).unwrap_or(self.columns.len());
                let name = format!("Column {}", at + 1);
                let left = start - 0.004;
                self.columns.insert(
                    at,
                    Column { name, role: Role::Other, holds, left, start: Some(start), end: Some(end) },
                );
            }
        }
    }

    fn middle(&self, at: usize) -> f64 {
        let c = &self.columns[at];
        match (c.start, c.end) {
            (Some(a), Some(b)) => (a + b) / 2.0,
            _ => (c.left + self.columns.get(at + 1).map_or(1.0, |n| n.left)) / 2.0,
        }
    }

    /// Fits a page onto the columns by its dates, phones, member IDs and emails. Also says how well it fits.
    fn fit(&self, page: &Page, start: Fit) -> Option<(Fit, bool)> {
        let mut fit = start;
        let mut sure = false;
        for round in 0..6 {
            let reach = if round < 2 { 0.03 } else { 0.012 };
            let mut points = vec![];
            let (mut typed, mut matched, mut off) = (0usize, 0usize, 0.0f64);
            for line in 0..page.lines.len() {
                if page.id == self.page && line <= self.line {
                    continue;
                }
                for piece in split_line(page, line, &fit) {
                    let (holds, by_end) = match piece.content {
                        Content::Date => (Holds::Date, true),
                        Content::Id => (Holds::Id, false),
                        Content::Phone => (Holds::Phone, false),
                        Content::Email => (Holds::Email, false),
                        _ => continue,
                    };
                    typed += 1;
                    let place = if by_end { piece.to } else { piece.from };
                    let target = self
                        .columns
                        .iter()
                        .filter(|c| c.holds == holds)
                        .filter_map(|c| if by_end { c.end } else { c.start })
                        .min_by(|a, b| (a - place).abs().total_cmp(&(b - place).abs()))
                        .filter(|t| (t - place).abs() < reach);
                    if let Some(target) = target {
                        matched += 1;
                        off += (target - place).powi(2);
                        let w = &piece.word;
                        let x = if by_end { w.x + w.w } else { w.x };
                        points.push((x, page.lines[line].at(x), target));
                    }
                }
            }
            // A page of something else has a date or a phone here and there.
            if round == 5 && matched * 2 < typed {
                return None;
            }
            fit = Fit::solve(&points)?;
            let spread = (off / matched.max(1) as f64).sqrt();
            // Under its own names a single row is enough.
            let enough = if page.id == self.page { 3 } else { 12 };
            sure = matched >= enough && matched * 10 >= typed * 8 && spread < 0.004;
        }
        Some((fit, sure))
    }

    /// A first guess for a page that lies somewhere else: kinds that only one column has say where it is.
    fn guess(&self, page: &Page) -> Option<Fit> {
        let mut points = vec![];
        for (holds, content) in
            [(Holds::Id, Content::Id), (Holds::Phone, Content::Phone), (Holds::Email, Content::Email)]
        {
            let mut all = self.columns.iter().filter(|c| c.holds == holds);
            let (Some(only), None) = (all.next(), all.next()) else { continue };
            let Some(start) = only.start else { continue };
            let places: Vec<f64> = (0..page.lines.len())
                .flat_map(|l| split_line(page, l, &Fit::SAME))
                .filter(|p| p.content == content)
                .map(|p| p.word.x)
                .collect();
            if !places.is_empty() {
                points.push((layout::median(places), start));
            }
        }
        // The last date of a row stands in the last column of dates.
        if let Some(end) = self.columns.iter().rev().find(|c| c.holds == Holds::Date).and_then(|c| c.end) {
            let places: Vec<f64> = (0..page.lines.len())
                .filter_map(|l| {
                    split_line(page, l, &Fit::SAME).into_iter().rfind(|p| p.content == Content::Date)
                })
                .map(|p| p.word.x + p.word.w)
                .collect();
            if !places.is_empty() {
                let mut sorted = places;
                sorted.sort_by(f64::total_cmp);
                points.push((sorted[sorted.len() * 3 / 4], end));
            }
        }
        let n = points.len() as f64;
        if points.len() < 2 {
            return None;
        }
        let (mx, mt) =
            (points.iter().map(|p| p.0).sum::<f64>() / n, points.iter().map(|p| p.1).sum::<f64>() / n);
        let sxx: f64 = points.iter().map(|p| (p.0 - mx).powi(2)).sum();
        let b = points.iter().map(|p| (p.0 - mx) * (p.1 - mt)).sum::<f64>() / sxx.max(1e-9);
        (0.4..2.5).contains(&b).then_some(Fit { a: mt - b * mx, b, c: 0.0, d: 0.0 })
    }

    /// The rows of a page, or `None` when the page is something else.
    pub fn read(&self, page: &Page) -> Option<Read> {
        if page.lines.is_empty() {
            return None;
        }
        let named = page.id == self.page;
        // A page with names of its own is another table, unless they are the same ones.
        let roles = |all: &[Column]| all.iter().map(|c| c.role).collect::<Vec<_>>();
        let other = |line| headings(&on_line(page, line)).is_some_and(|h| roles(&h) != roles(&self.columns));
        if !named && (0..page.lines.len().min(8)).any(other) {
            return None;
        }
        let (fit, sure) = if named { self.fit(page, Fit::SAME)? } else { self.fit(page, self.guess(page)?)? };
        let sure = sure || page.fits;
        let bottom = page.lines.last().map_or(1.0, |l| l.at(0.5));
        let mut out = Read {
            rows: vec![],
            left_out: vec![],
            columns: Columns {
                page: page.id.clone(),
                edges: (0..self.columns.len())
                    .map(|i| (fit.back(self.edge(i), 0.0), fit.back(self.edge(i), bottom)))
                    .collect(),
                named,
                sure,
            },
        };
        let mut lines = vec![];
        for line in 0..page.lines.len() {
            let words = on_line(page, line);
            if words.is_empty() {
                continue;
            }
            let as_line =
                layout::Line { words: words.clone(), y: page.lines[line].at(0.5), h: page.lines[line].h };
            let mut leave = |why| {
                out.left_out.push(LeftOut { page: page.id.clone(), text: layout::line_text(&as_line), why });
            };
            if named && line < self.line {
                leave(Why::Title);
                continue;
            }
            if named && line == self.line || headings(&words).is_some() {
                leave(Why::Heading);
                continue;
            }
            let pieces = self.pieces(page, line, &fit);
            let typed = pieces
                .iter()
                .filter(|p| !matches!(p.content, Content::Text | Content::Flag | Content::Nothing));
            if typed.count() == 0
                && let Some(why) = layout::furniture(&as_line)
            {
                leave(why);
                continue;
            }
            let mut row = self.row(page, line, &fit, pieces);
            if !sure {
                row.doubts.push(Doubt::Fit);
            }
            if layout::filled(&row.cells) <= 2 {
                row.doubts.push(Doubt::Alone);
            }
            out.rows.push(row);
            lines.push(line);
        }
        // A column that has a value on most lines may have lost it where it is empty and ink is there.
        for at in 0..self.columns.len() {
            let filled = out.rows.iter().filter(|r| !r.cells[at].spots.is_empty()).count();
            if out.rows.len() < 8 || filled * 4 < out.rows.len() * 3 || self.columns[at].holds == Holds::Any {
                continue;
            }
            let (from, to) = (self.edge(at), self.right(at).min(self.edge(at) + 0.08));
            for (row, line) in out.rows.iter_mut().zip(&lines) {
                let printed = &page.lines[*line];
                let y = printed.at(0.5);
                let x = fit.back(from, y);
                let w = fit.back(to, y) - x;
                let inked = printed.runs.iter().any(|r| r.0 < x + w - 0.003 && r.1 > x + 0.003);
                let cell = &mut row.cells[at];
                if cell.spots.is_empty() && inked {
                    cell.unread = true;
                    cell.spots.push(Spot {
                        page: page.id.clone(),
                        x,
                        y: y - printed.h,
                        w,
                        h: 2.0 * printed.h,
                    });
                }
            }
        }
        (!out.rows.is_empty()).then_some(out)
    }

    /// Where a column starts. Values that stand at the left of it say it better than its name.
    fn edge(&self, at: usize) -> f64 {
        let c = &self.columns[at];
        match (c.holds, c.start) {
            (Holds::Id | Holds::Phone | Holds::Email, Some(start)) => (start - 0.002).min(c.left + 0.004),
            // The date before stands at the right of its own column.
            _ => match at.checked_sub(1).map(|b| &self.columns[b]) {
                Some(Column { holds: Holds::Date, end: Some(end), .. }) => end + 0.001,
                _ => {
                    c.start.filter(|_| c.holds != Holds::Date && c.holds != Holds::Flag).unwrap_or(c.left)
                        - 0.002
                }
            },
        }
    }

    fn right(&self, at: usize) -> f64 {
        if at + 1 < self.columns.len() { self.edge(at + 1) } else { 9.0 }
    }

    /// The pieces of a line. A word over the line between two names is taken apart there.
    fn pieces(&self, page: &Page, line: usize, fit: &Fit) -> Vec<Piece> {
        let mut out = vec![];
        for piece in split_line(page, line, fit) {
            let at = (0..self.columns.len()).find(|i| {
                let (left, right) = (self.edge(*i), self.right(*i));
                piece.content == Content::Text
                    && matches!(self.columns[*i].role, Role::Last)
                    && self.columns.get(i + 1).is_some_and(|c| c.role == Role::First)
                    && piece.from < right - 0.012
                    && piece.from > left - 0.02
                    && piece.to > right + 0.012
            });
            let Some(at) = at else {
                out.push(piece);
                continue;
            };
            let chars: Vec<char> = piece.word.t.chars().collect();
            if chars.len() < 2 {
                out.push(piece);
                continue;
            }
            let share = (self.right(at) - piece.from) / (piece.to - piece.from);
            let guess = (chars.len() as f64 * share).round() as usize;
            // A big letter after a small one near there starts the first name.
            let seam = (1..chars.len())
                .filter(|i| chars[*i].is_uppercase() && chars[i - 1].is_lowercase() && i.abs_diff(guess) <= 3)
                .min_by_key(|i| i.abs_diff(guess))
                .unwrap_or(guess.clamp(1, chars.len().saturating_sub(1).max(1)));
            for mut word in split(&piece.word, &[seam]) {
                // No look agrees about where one name ends.
                word.unsure = true;
                let (from, to) = span(&word, page.lines[line].at(word.x), fit);
                out.push(Piece { content: content(&word.t), word, from, to });
            }
        }
        out
    }

    /// What it costs to put a piece in a column, by where it stands and what it holds. `before` is the column of the
    /// piece before it, and `gap` the space between the two.
    fn cost(&self, piece: &Piece, at: usize, before: Option<usize>, gap: f64) -> f64 {
        let c = &self.columns[at];
        let (left, right) = (self.edge(at), self.right(at));
        let middle = (piece.from + piece.to) / 2.0;
        let outside = |x: f64| (left - x).max(0.0) + (x - right).max(0.0);
        let place = match c.holds {
            Holds::Date | Holds::Flag => match c.start.zip(c.end) {
                Some((a, b)) => (outside(middle)).max((middle - (a + b) / 2.0).abs() - 0.008),
                None => outside(middle),
            },
            // A value that runs on over empty cells starts in its own, one space after the word before.
            _ if before == Some(at) => {
                let starts = |c: &Column| c.start.is_some_and(|s| (s - piece.from).abs() < 0.006);
                let other = self.columns[at + 1..].iter().any(|c| c.holds == Holds::Text && starts(c));
                (left - piece.from).max(0.0)
                    + 0.25 * (piece.from - right).max(0.0)
                    + 1.5 * (gap - 0.006).max(0.0)
                    + if other { 0.01 } else { 0.0 }
            }
            _ => match c.start {
                Some(start) => (piece.from - start).abs().min(0.05),
                None => outside(piece.from),
            },
        };
        let twice = before == Some(at) && !matches!(c.holds, Holds::Text | Holds::Any);
        place.max(0.0) + misfit(c.holds, piece.content) + if twice { 0.03 } else { 0.0 }
    }

    /// The cheapest columns from left to right. `not` forbids one column for one piece.
    fn assign(&self, pieces: &[Piece], not: Option<(usize, usize)>) -> (f64, Vec<usize>) {
        let n = self.columns.len();
        let mut best: Vec<Vec<(f64, usize)>> = vec![];
        for (i, piece) in pieces.iter().enumerate() {
            let row = (0..n)
                .map(|at| {
                    if not == Some((i, at)) {
                        return (f64::INFINITY, 0);
                    }
                    match best.last() {
                        None => (self.cost(piece, at, None, 0.0), 0),
                        Some(up) => (0..=at)
                            .map(|b| {
                                let gap = piece.from - pieces[i - 1].to;
                                (up[b].0 + self.cost(piece, at, Some(b), gap), b)
                            })
                            .min_by(|a, b| a.0.total_cmp(&b.0))
                            .unwrap_or((f64::INFINITY, 0)),
                    }
                })
                .collect();
            best.push(row);
        }
        let Some(last) = best.last() else { return (0.0, vec![]) };
        let mut at = (0..n).min_by(|a, b| last[*a].0.total_cmp(&last[*b].0)).unwrap_or(0);
        let total = last[at].0;
        let mut out = vec![0; pieces.len()];
        for i in (0..pieces.len()).rev() {
            out[i] = at;
            at = best[i][at].1;
        }
        (total, out)
    }

    fn row(&self, page: &Page, line: usize, fit: &Fit, pieces: Vec<Piece>) -> Row {
        let n = self.columns.len();
        let mut cells = vec![Cell::default(); n];
        let (total, columns) = self.assign(&pieces, None);
        // Another way that is nearly as good means that nobody can be sure.
        for i in 0..pieces.len() {
            let (other, ways) = self.assign(&pieces, Some((i, columns[i])));
            if other - total < 0.005 {
                cells[columns[i]].crosses = true;
                cells[ways[i]].crosses = true;
            }
        }
        let spot = |p: &Piece| {
            let w = &p.word;
            Spot { page: page.id.clone(), x: w.x, y: w.y, w: w.w, h: w.h }
        };
        let filled: Vec<bool> = (0..n).map(|at| columns.contains(&at)).collect();
        for (piece, at) in pieces.iter().zip(&columns) {
            if self.columns[*at].holds != Holds::Text {
                continue;
            }
            // A date among words belongs to an empty column beside it, which must not look empty.
            let stray = |i: &usize| !filled[*i] && misfit(self.columns[*i].holds, piece.content) < 0.01;
            let typed = !matches!(piece.content, Content::Text | Content::Flag | Content::Nothing);
            if let Some(i) = (at + 1..n.min(at + 4)).find(stray).filter(|_| typed) {
                cells[i].unread = true;
                cells[i].spots.push(spot(piece));
            }
        }
        for at in 1..n {
            let c = &self.columns[at];
            if filled[at] {
                continue;
            }
            // Text that ran on to the place of a letter may have taken the letter with it.
            let over = pieces.iter().zip(&columns).find(|(p, _)| {
                c.holds == Holds::Flag && c.start.is_some_and(|s| p.from < s && p.to > s - 0.003)
            });
            if let Some((piece, _)) = over {
                cells[at].unread = true;
                cells[at].spots.push(spot(piece));
            }
            // A second word of a name, or the end of one that runs on, may be the value of an empty cell beside it.
            let before: Vec<&Piece> =
                pieces.iter().zip(&columns).filter(|(_, b)| **b + 1 == at).map(|p| p.0).collect();
            let runs_on = before.iter().any(|p| c.start.is_some_and(|s| p.to > s + 0.004));
            if c.holds == Holds::Text
                && self.columns[at - 1].holds == Holds::Text
                && (before.len() > 1 || runs_on)
            {
                cells[at - 1].crosses = true;
            }
        }
        let mut ends: Vec<Option<(f64, f64)>> = vec![None; n];
        for (piece, at) in pieces.iter().zip(&columns) {
            let cell = &mut cells[*at];
            layout::add_word(cell, &page.id, &piece.word);
            cell.crosses |= piece.word.unsure;
            let end = ends[*at].get_or_insert((piece.from, piece.to));
            end.1 = end.1.max(piece.to);
        }
        for at in 0..n {
            let Some((_, end)) = ends[at] else { continue };
            let holds = self.columns[at].holds;
            let Some(next) = (at + 1..n).find(|i| ends[*i].is_some()) else { continue };
            // It ends where the next value begins, so the rest of it was not printed.
            let wall = self.edge(next);
            let text = matches!(holds, Holds::Text | Holds::Email | Holds::Any);
            if text && end > wall - 0.0075 && !placeholder(&cells[at].text) {
                cells[at].cut = true;
            }
        }
        // Ink that nothing was read from.
        let printed: &ink::Line = &page.lines[line];
        let words: Vec<&Word> = page.words.iter().filter(|w| w.line == Some(line)).collect();
        for (from, to) in pieces::uncovered(printed, &words) {
            let y = printed.at((from + to) / 2.0);
            let (a, b) = (fit.at(from, y), fit.at(to, y));
            // Dust and the edge of the paper lie outside the table.
            if b < self.edge(0)
                || a > self.columns[n - 1].end.unwrap_or(self.columns[n - 1].left + 0.06) + 0.02
            {
                continue;
            }
            let middle = (a + b) / 2.0;
            let at = (0..n).rfind(|i| self.edge(*i) <= middle).unwrap_or(0);
            let cell = &mut cells[at];
            cell.unread = true;
            cell.spots.push(Spot {
                page: page.id.clone(),
                x: from,
                y: y - printed.h,
                w: to - from,
                h: 2.0 * printed.h,
            });
        }
        Row { cells, doubts: vec![] }
    }
}

fn on_line(page: &Page, line: usize) -> Vec<Word> {
    let mut words: Vec<Word> = page
        .words
        .iter()
        .enumerate()
        .filter(|(_, w)| w.line == Some(line))
        .map(|(i, w)| Word { i, ..w.clone() })
        .collect();
    words.sort_by(|a, b| a.x.total_cmp(&b.x));
    words
}

fn span(word: &Word, y: f64, fit: &Fit) -> (f64, f64) {
    (fit.at(word.x, y), fit.at(word.x + word.w, y))
}

/// The words of a line, taken apart where two cells touch.
fn split_line(page: &Page, line: usize, fit: &Fit) -> Vec<Piece> {
    let mut out = vec![];
    for word in on_line(page, line) {
        let y = page.lines[line].at(word.x + word.w / 2.0);
        let at = if word.hidden { vec![] } else { seams(&word.t) };
        for part in if at.is_empty() { vec![word] } else { split(&word, &at) } {
            let (from, to) = span(&part, y, fit);
            out.push(Piece { content: content(&part.t), word: part, from, to });
        }
    }
    // Number signs are read with spaces between them.
    let only = |p: &Piece| p.word.t.chars().all(|c| c == '#') && !p.word.hidden;
    let mut joined: Vec<Piece> = vec![];
    for piece in out {
        let last =
            joined.last_mut().filter(|l| only(l) && only(&piece) && piece.from - l.to < 2.0 * piece.word.h);
        match last {
            Some(last) => {
                last.word.t.push_str(&piece.word.t);
                last.word.w = piece.word.x + piece.word.w - last.word.x;
                last.word.c = last.word.c.min(piece.word.c);
                last.word.once |= piece.word.once;
                last.to = piece.to;
                last.content = content(&last.word.t);
            }
            None => joined.push(piece),
        }
    }
    joined
}

/// Names of columns, cut off and touching as they may be. Enough of them must be about policies.
fn headings(words: &[Word]) -> Option<Vec<Column>> {
    if words.len() < 5 || words.iter().any(|w| w.t.chars().filter(char::is_ascii_digit).count() > 2) {
        return None;
    }
    // Every letter with the place where it stands, whether it begins a word, and whether a space is before it.
    let mut letters: Vec<(char, f64, bool, char, bool)> = vec![];
    for word in words {
        let chars: Vec<char> = word.t.chars().collect();
        let total: f64 = chars.iter().map(|c| weight(*c)).sum();
        let mut at = word.x;
        for (i, c) in chars.iter().enumerate() {
            if c.is_alphanumeric() {
                let spaced = i == 0 || chars[i - 1] == ' ';
                letters.extend(c.to_lowercase().map(|l| (l, at, i == 0, *c, spaced)));
            }
            at += word.w * weight(*c) / total;
        }
    }
    let text = |from: usize, to: usize| letters[from..to].iter().map(|l| l.0).collect::<String>();
    let mut out: Vec<Column> = vec![];
    let mut from = 0;
    let mut spare = 0;
    while from < letters.len() {
        let rest = text(from, letters.len().min(from + 30));
        match known(&rest).filter(|k| letters[from].2 || letters[from].3.is_uppercase() || k.1 >= 8) {
            Some((role, n, _)) => {
                let holds = if role == Role::Other { Holds::Any } else { role.holds() };
                let name = printed(&letters[from..from + n]);
                out.push(Column { name, role, holds, left: letters[from].1, start: None, end: None });
                from += n;
                spare = 0;
            }
            None => {
                // A few letters left over are the end of a name that was cut.
                spare += 1;
                let begins = letters[from].2
                    && spare == 1
                    && out.last().is_none_or(|_| from > 0 && letters[from].1 - letters[from - 1].1 > 0.02);
                if begins {
                    let word: String = words
                        .iter()
                        .find(|w| (w.x - letters[from].1).abs() < 1e-9)
                        .map(|w| w.t.clone())
                        .unwrap_or_default();
                    if word.chars().filter(|c| c.is_alphabetic()).count() >= 3 {
                        out.push(Column {
                            name: word,
                            role: Role::Other,
                            holds: Holds::Any,
                            left: letters[from].1,
                            start: None,
                            end: None,
                        });
                    }
                }
                from += 1;
            }
        }
    }
    // A part of a name that a look saw beside the whole one.
    let names: Vec<(String, f64)> = out.iter().map(|c| (layout::plain(&c.name), c.left)).collect();
    let mut at = 0;
    out.retain(|c| {
        at += 1;
        let near = |i: usize| {
            names.get(i).is_some_and(|(n, left)| n.contains(&names[at - 1].0) && (left - c.left).abs() < 0.02)
        };
        c.role != Role::Other || !(near(at) || at >= 2 && near(at - 2))
    });
    let count = |roles: &[Role]| out.iter().filter(|c| roles.contains(&c.role)).count();
    let people = count(&[Role::Last, Role::First, Role::Name]);
    let policy = count(&[
        Role::Product,
        Role::Id,
        Role::Policy,
        Role::Effective,
        Role::Status,
        Role::Inactive,
        Role::Signed,
        Role::Allowance,
    ]);
    (out.len() >= 6 && people >= 1 && policy >= 3).then_some(out)
}

fn printed(letters: &[(char, f64, bool, char, bool)]) -> String {
    let mut out = String::new();
    for (i, l) in letters.iter().enumerate() {
        if i > 0 && l.4 {
            out.push(' ');
        }
        out.push(l.3);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touching_values_come_apart_by_what_they_hold() {
        let parts = |t: &str| {
            let word = Word { t: t.into(), w: 1.0, h: 0.1, ..Word::default() };
            split(&word, &seams(t)).into_iter().map(|w| w.t).collect::<Vec<_>>()
        };
        assert_eq!(parts("10/29/2026555-555-0100"), ["10/29/2026", "555-555-0100"]);
        assert_eq!(parts("DEH12345678"), ["DE", "H12345678"]);
        assert_eq!(parts("Poli########01/02/2026"), ["Poli", "########", "01/02/2026"]);
        assert_eq!(parts("01/02/1950Y"), ["01/02/1950", "Y"]);
        assert_eq!(parts("Merriweather"), ["Merriweather"]);
        for (text, want) in [
            ("########", Content::Signs),
            ("####H##", Content::Signs),
            ("Unavailable", Content::Nothing),
            ("1O/29/2026", Content::Digits),
            ("H12345678", Content::Id),
            ("Y", Content::Flag),
            ("a@b.co", Content::Email),
        ] {
            assert_eq!(content(text), want, "{text}");
        }
        for (text, want) in [
            ("Active Policy 12/31/2099", true),
            ("Inactive Poli ## #", true),
            ("Dental H38126694", true),
            ("HMO SNP DE", false),
            ("Plan 2024", false),
        ] {
            assert_eq!(foreign(text), want, "{text}");
        }
    }

    #[test]
    fn cut_off_names_of_columns_are_still_known() {
        for (text, want) in [
            ("SalesProdu", Some(Role::Product)),
            ("Effective D", Some(Role::Effective)),
            ("Inactive Dat", Some(Role::Inactive)),
            ("Policy Stati", Some(Role::Status)),
            ("HOA", Some(Role::Allowance)),
            ("Signature D", Some(Role::Signed)),
            ("MbrLastName", Some(Role::Last)),
            ("MbrFirstName", Some(Role::First)),
            ("Member ID", Some(Role::Id)),
            ("Humana ID", Some(Role::Id)),
            ("MbrID", Some(Role::Id)),
            ("Policy Number", Some(Role::Policy)),
            ("Humana Status", None),
            ("Favorite Color", None),
        ] {
            assert_eq!(role(text), want, "{text}");
        }
    }

    #[test]
    fn names_that_touch_under_a_short_prefix_are_two_columns() {
        let word = |t: &str, x: f64, w: f64| Word { t: t.into(), x, w, h: 0.01, ..Word::default() };
        let words = [
            word("MbrLastName MbrFirstName", 0.05, 0.12),
            word("SalesProd", 0.18, 0.04),
            word("Humana ID", 0.23, 0.05),
            word("Effective D", 0.3, 0.05),
            word("Status", 0.36, 0.03),
            word("Inactive Date", 0.42, 0.06),
            word("Phone", 0.6, 0.03),
            word("Birth Date", 0.9, 0.05),
        ];
        let columns = headings(&words).unwrap();
        let found: Vec<(&str, Role)> = columns.iter().map(|c| (c.name.as_str(), c.role)).collect();
        assert_eq!(
            found[..4],
            [
                ("MbrLastName", Role::Last),
                ("MbrFirstName", Role::First),
                ("SalesProd", Role::Product),
                ("Humana ID", Role::Id),
            ]
        );
        assert!(columns[1].left > columns[0].left + 0.04, "the first name starts where it is printed");
    }

    #[test]
    fn a_fit_takes_back_a_shift_a_scale_and_a_lean() {
        let want = Fit { a: 0.03, b: 1.12, c: -0.02, d: 0.01 };
        let points: Vec<(f64, f64, f64)> = (0..60)
            .map(|i| {
                let (x, y) = (f64::from(i % 10) / 10.0, f64::from(i / 10) / 8.0);
                (x, y, want.at(x, y))
            })
            .collect();
        let fit = Fit::solve(&points).unwrap();
        assert!((fit.at(0.33, 0.4) - want.at(0.33, 0.4)).abs() < 1e-6);
        assert!((fit.back(fit.at(0.5, 0.2), 0.2) - 0.5).abs() < 1e-9);
        assert!(Fit::solve(&points[..2]).is_none());
    }
}
