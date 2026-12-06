//! Turns the cells of a record into customer fields. It marks what it doubts and never corrects a value.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    layout::{Cell, Group, Kind, Spot, plain},
    secret,
    sheet::{self, Role},
};
use crate::{
    error::{AppError, Reason, Result, invalid},
    records::{Row, csv, customers, parse_date},
};

/// Parts that make one field together.
const NAME_PARTS: [&str; 2] = ["first_name", "last_name"];
const ADDRESS_PARTS: [&str; 5] = ["address", "address2", "address3", "city", "state"];
/// Below this, the reader was not sure. It says 0.3, 0.5 or 1.
const SURE: f64 = 0.8;

/// What a line says about a policy.
pub const POLICY: [&str; 7] =
    ["product", "policy_number", "effective_date", "end_date", "sale_date", "policy_status", "allowance"];

pub fn allowed(field: &str) -> bool {
    csv::FIELDS.contains(&field)
        || POLICY.contains(&field)
        || NAME_PARTS.contains(&field)
        || matches!(field, "city" | "state" | "address2" | "address3" | "county")
}

/// Why a value needs a look.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    /// The reader was not sure.
    LowConfidence,
    /// A character that doesn't belong in this field.
    StrayCharacter,
    TwoDigitYear,
    /// It fails a rule of the customer form.
    Format,
    /// A US phone number has ten digits.
    PhoneLength,
    Future,
    TooLong,
    NotAllowed,
    /// It looks like a protected number, so it was not kept.
    Hidden,
    /// It may belong to the column beside it.
    CrossesColumn,
    /// It stands between two rows of a photo, so it may belong to the person above or below.
    BetweenRows,
    /// There is no name.
    Required,
    /// The first or the last name was not read.
    NamePart,
    /// Two looks at the same place read it differently.
    Disagree,
    /// Its end is missing on paper.
    CutOff,
    /// Only number signs were printed.
    NotPrinted,
    /// The address of a text message and not an email.
    TextGateway,
    /// There is print in this cell that was not read.
    Unread,
    /// A word that has no meaning yet.
    Word,
    /// A policy with this status needs it.
    Missing,
    /// The last day is before the first.
    Order,
    /// It doesn't go with the status.
    Conflict,
    /// The lines of this person say different things.
    LinesDiffer,
    /// The name and the email spell the same part with letters that look alike, such as i and l.
    Lookalike,
}

impl Mark {
    /// Saying that it is right is not enough: the value has to change, or no policy is added.
    fn firm(self) -> bool {
        matches!(self, Self::Missing | Self::Order | Self::Conflict | Self::Word)
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Read {
    pub field: &'static str,
    /// What the page says.
    pub read: String,
    /// What would be saved. Empty when the app refuses to guess.
    pub value: Option<String>,
    pub marks: Vec<Mark>,
    /// The user changed the value or said that it is right.
    pub settled: bool,
    pub edited: bool,
    /// The name is proposed in another order than it is printed.
    pub reordered: bool,
    /// Other readings of the same place, to choose from.
    pub others: Vec<String>,
    pub spots: Vec<Spot>,
    /// How many words of the name are the first name, when the page shows where it ends.
    #[serde(skip)]
    pub first_words: Option<usize>,
    /// The parts of the name that the customer would get. Only the name has them.
    pub first: Option<String>,
    pub last: Option<String>,
}

impl Read {
    pub fn open(&self) -> bool {
        !self.marks.is_empty() && !self.settled
    }
}

/// Names of columns for the town and the state of an address.
const PLACES: [(&str, &[&str]); 2] = [("city", &["city", "town"]), ("state", &["state", "st"])];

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
/// Leads that say the ID after them is the member's own.
const MEMBER_LEADS: &[&str] = &["member", "mbr", "mem", "subscriber", "sub"];
/// Carriers put their name before the member ID, as in "Humana ID".
const CARRIERS: &[&str] = &["wellcare", "devoted", "carrier", "humana", "anthem", "aetna", "cigna", "uhc"];
/// Words before "ID" that name something other than a carrier.
const NOT_CARRIERS: &[&str] = &[
    "policy",
    "plan",
    "contract",
    "agent",
    "writing",
    "broker",
    "producer",
    "medicare",
    "tax",
    "employee",
    "group",
    "application",
    "app",
    "customer",
    "client",
    "record",
    "row",
    "case",
    "user",
    "npi",
    "order",
    "account",
    "claim",
    "provider",
    "pcp",
    "payer",
    "rx",
    "lead",
    "sale",
    "ref",
    "reference",
    "batch",
    "file",
    "system",
    "internal",
    "unique",
    "email",
    "county",
    "state",
    "zip",
    // Numbers of the person that aren't a carrier's member ID, some of them protected.
    "medicaid",
    "mbi",
    "hicn",
    "hic",
    "beneficiary",
    "bene",
    "rrb",
    "ssa",
    "tin",
    "itin",
    "ssn",
    "social",
    "patient",
    "employer",
    "student",
    "driver",
    "license",
    "passport",
    "national",
    "agency",
    "vendor",
    "invoice",
    "transaction",
];

/// The field a column name holds, after up to two leads such as Mail, Resident, Mbr or a carrier: "MbrLastName",
/// "Mail ZipCd", "Resident Address 2", "Humana ID". "county" has no field of a customer: the fill finds the county
/// of a ZIP with it. A bare "ID" or a client's ID is no member ID.
pub fn named(heading: &str) -> Option<&'static str> {
    let mut rest = plain(heading);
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
        member |= CARRIERS.contains(lead) || MEMBER_LEADS.contains(lead);
        rest = rest[lead.len()..].to_owned();
    }
    let led = !leads.is_empty();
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
        "address2" | "addr2" | "addressline2" | "line2" => "address2",
        "address3" | "addr3" | "addressline3" | "line3" => "address3",
        "city" | "cityname" | "town" => "city",
        "state" | "st" | "statecd" | "statecode" => "state",
        "dob" | "birthdate" | "dateofbirth" | "birthdt" | "dobdate" | "bdate" | "birthday" => "birth_date",
        "phone" | "phonenumber" | "phoneno" | "telephone" | "cellphone" | "mobile" => "phone",
        "email" | "emailaddress" => "email",
        _ if !led => return carrier_id(heading),
        _ => return None,
    })
}

/// "Zing ID" names a carrier the list above doesn't know, so it is a member ID. A word that names anything else
/// before "ID", such as Policy, Medicaid or Client, is not.
fn carrier_id(heading: &str) -> Option<&'static str> {
    let words: Vec<String> = heading
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let [carrier, id] = &words[..] else { return None };
    (id == "id"
        && carrier.len() > 1
        && carrier.chars().all(|c| c.is_ascii_alphabetic())
        && !NOT_CARRIERS.contains(&carrier.as_str())
        && !LEADS.contains(&carrier.as_str()))
    .then_some("member_id")
}

/// The field of a column name, allowing for a short lead that was misread, as "Mall ZipCd" for "Mail ZipCd". Only
/// a word one letter away from a known lead counts, so "Agent Phone" is never the customer's phone.
pub fn name_of(heading: &str) -> Option<&'static str> {
    named(heading).or_else(|| {
        let (lead, rest) = heading.trim().split_once(' ')?;
        let lead = plain(lead);
        let near = LEADS.iter().any(|l| l.len() >= 4 && super::grid::distance(&lead, l) <= 1);
        (lead.len() <= 5 && near && !lead.chars().any(|c| c.is_ascii_digit())).then(|| named(rest)).flatten()
    })
}

/// The field of a column name whose short lead is glued on and misread, as "MorFirstName" for "MbrFirstName". It
/// counts only when another column of the same list is that lead and a field read rightly, as "MbrLastName" is, so
/// a word that is no lead, as in "RepFirstName", stays unknown. "ResidentZipCd" vouches for "resident", not "res".
pub fn name_beside(heading: &str, others: &[String]) -> Option<&'static str> {
    let whole = plain(heading);
    LEADS
        .iter()
        .filter(|l| {
            others.iter().any(|o| {
                let o = plain(o);
                o != whole && o.strip_prefix(**l).is_some_and(|after| named(after).is_some())
            })
        })
        .find_map(|l| {
            let (lead, rest) = (whole.get(..l.len())?, whole.get(l.len()..)?);
            let near = lead != *l && super::grid::distance(lead, l) <= 1;
            (near && !lead.chars().any(|c| c.is_ascii_digit())).then(|| named(rest)).flatten()
        })
}

/// Gives the columns that are still open a field from `name_of`, once each. Separate parts of a name don't join a
/// whole one.
fn guess_more(group: &Group, out: &mut [Option<String>]) {
    let mut used: BTreeSet<String> = out.iter().flatten().cloned().collect();
    for (at, field) in out.iter_mut().enumerate() {
        if field.is_some() || group.secret[at] {
            continue;
        }
        let heading = &group.headings[at];
        let found = name_of(heading).or_else(|| name_beside(heading, &group.headings));
        let Some(found) = found.filter(|f| allowed(f)) else { continue };
        if NAME_PARTS.contains(&found) && used.contains("name") {
            continue;
        }
        if used.insert(found.to_owned()) {
            *field = Some(found.to_owned());
        }
    }
}

/// Suggests a field for each column. Secret columns get none.
pub fn guess(group: &Group) -> Vec<Option<String>> {
    let mut out = guess_known(group);
    if !(group.kind == Kind::Manual && group.headings.iter().all(|h| h.starts_with("Column "))) {
        guess_more(group, &mut out);
    }
    out
}

fn guess_known(group: &Group) -> Vec<Option<String>> {
    let mut out: Vec<Option<String>> = vec![None; group.headings.len()];
    if group.kind == Kind::Sheet {
        let mut used = BTreeSet::new();
        for (field, (heading, secret)) in out.iter_mut().zip(group.headings.iter().zip(&group.secret)) {
            *field = sheet::role(heading)
                .and_then(|r| {
                    Some(match r {
                        Role::Last => "last_name",
                        Role::First => "first_name",
                        Role::Name => "name",
                        Role::Product => "product",
                        Role::Id => "member_id",
                        Role::Policy => "policy_number",
                        Role::Effective => "effective_date",
                        Role::Status => "policy_status",
                        Role::Inactive => "end_date",
                        Role::Signed => "sale_date",
                        Role::Phone => "phone",
                        Role::Email => "email",
                        Role::Birth => "birth_date",
                        Role::Allowance => "allowance",
                        Role::Other => return None,
                    })
                })
                .filter(|f| !secret && used.insert(*f))
                .map(str::to_owned);
        }
        // A spreadsheet print has no role for where people live, so those columns take the names an import knows.
        let csv = csv::guess(&group.headings);
        for (at, field) in out.iter_mut().enumerate() {
            if field.is_some()
                || group.secret[at]
                || sheet::role(&group.headings[at]).is_some_and(|r| r != Role::Other)
            {
                continue;
            }
            let heading = plain(&group.headings[at]);
            let named = ["zip", "address"].into_iter().find(|f| csv.get(*f) == Some(&at)).or_else(|| {
                PLACES.iter().find(|(_, names)| names.contains(&heading.as_str())).map(|(f, _)| *f)
            });
            if let Some(found) = named.filter(|f| used.insert(*f)) {
                *field = Some(found.to_owned());
            }
        }
        return out;
    }
    if group.kind == Kind::Manual && group.headings.iter().all(|h| h.starts_with("Column ")) {
        return out;
    }
    let extra: &[(&str, &[&str])] = &[
        ("first_name", &["firstname", "first", "fname", "givenname"]),
        ("last_name", &["lastname", "last", "surname", "lname"]),
        ("name", &["member", "membername", "insured", "insuredname", "policyholder", "beneficiary"]),
        ("phone", &["phoneno", "cellphone", "homephone", "primaryphone", "tel", "phone1"]),
        ("address", &["addr", "address1", "homeaddress"]),
        PLACES[0],
        PLACES[1],
        ("birth_date", &["birth", "bdate", "dateofbirthdob"]),
    ];
    let mut used = BTreeSet::new();
    for (field, at) in csv::guess(&group.headings) {
        // The status of a policy is not the status of a customer.
        if plain(&group.headings[at]) != "policystatus" {
            used.insert(field.clone());
            out[at] = Some(field);
        }
    }
    for (field, names) in extra {
        let whole = matches!(*field, "first_name" | "last_name") && used.contains("name");
        let at = group
            .headings
            .iter()
            .enumerate()
            .position(|(i, h)| out[i].is_none() && names.contains(&plain(h).as_str()));
        if let Some(at) = at
            && !whole
            && used.insert((*field).to_owned())
        {
            out[at] = Some((*field).to_owned());
        }
    }
    for (field, secret) in out.iter_mut().zip(&group.secret) {
        if *secret {
            *field = None;
        }
    }
    out
}

/// Refuses a matching that uses a secret column, an unknown field, or one field twice.
pub fn check_matching(group: &Group, mapping: &[Option<String>]) -> Result<()> {
    let mut seen = BTreeSet::new();
    if mapping.len() != group.headings.len() {
        return invalid("mapping", Reason::Format);
    }
    for (field, secret) in mapping.iter().zip(&group.secret) {
        let Some(field) = field else { continue };
        if *secret || !allowed(field) || !seen.insert(field) {
            return invalid("mapping", Reason::NotAllowed);
        }
    }
    let has = |f: &str| seen.contains(&f.to_owned());
    if has("name") && NAME_PARTS.iter().any(|p| has(p)) {
        return invalid("mapping", Reason::NotAllowed);
    }
    if !has("name") && !NAME_PARTS.iter().any(|p| has(p)) {
        return invalid("name", Reason::Required);
    }
    Ok(())
}

/// "LAST, FIRST" in the order it is spoken. `None` when there is anything else to it.
fn spoken(name: &str) -> Option<String> {
    let (last, first) = name.split_once(',')?;
    let (last, first) = (last.trim(), first.trim());
    let suffix =
        |w: &str| matches!(plain(w).as_str(), "jr" | "sr" | "ii" | "iii" | "iv" | "md" | "phd" | "esq");
    (!last.is_empty() && !first.is_empty() && !first.contains(',') && !suffix(first))
        .then(|| format!("{first} {last}"))
}

fn stray(field: &str, value: &str) -> bool {
    let ok = |c: char| match field {
        "name" => c.is_alphabetic() || " '’-.,".contains(c),
        "phone" => c.is_ascii_digit() || " ()+-.".contains(c),
        "zip" => c.is_ascii_digit() || c == '-',
        "member_id" => c.is_ascii_alphanumeric() || c == '-',
        "email" => c.is_ascii() && !c.is_whitespace() && !c.is_control(),
        "address" => c.is_alphanumeric() || " .,#-/'’&½".contains(c),
        _ => !c.is_control() && !matches!(c, '|' | '~' | '\u{fffd}' | '¦'),
    };
    // An extension is the one place where a phone number has letters.
    let value = match field {
        "phone" => match value.to_lowercase().find(['x', 'e']) {
            Some(at)
                if value.is_char_boundary(at)
                    && ["x", "ext", "ext."].contains(
                        &value[at..]
                            .to_lowercase()
                            .trim_end_matches(|c: char| c.is_ascii_digit() || c == ' '),
                    ) =>
            {
                &value[..at]
            }
            _ => value,
        },
        _ => value,
    };
    !value.chars().all(ok)
}

/// One letter and eight digits with a letter among the digits, such as an O read for a 0.
fn misread_id(field: &str, value: &str) -> bool {
    let chars: Vec<char> = value.chars().collect();
    let digits = chars.iter().skip(1).filter(|c| c.is_ascii_digit()).count();
    field == "member_id" && chars.len() == 9 && chars[0].is_ascii_uppercase() && (6..8).contains(&digits)
}

/// A big I between small letters, or a small l where a name begins, is often the other one.
fn lookalike(field: &str, value: &str) -> bool {
    let chars: Vec<char> = value.chars().collect();
    let small = |i: usize| chars.get(i).is_some_and(|c| c.is_lowercase());
    let letter = |i: usize| i.checked_sub(1).and_then(|b| chars.get(b)).is_some_and(|c| c.is_alphabetic());
    match field {
        "email" => value.contains('I') && chars.iter().any(|c| c.is_lowercase()),
        "name" => (0..chars.len()).any(|i| match chars[i] {
            'I' => {
                // Two of them, or one beside a small l, before small letters.
                matches!(chars.get(i + 1), Some('I' | 'l')) && chars.iter().any(|c| c.is_lowercase())
                    || letter(i) && small(i - 1) && small(i + 1)
                    || !letter(i) && chars.get(i + 1) == Some(&'I') && small(i + 2)
            }
            'l' => !letter(i) && (small(i + 1) || chars.get(i + 1).is_some_and(|c| c.is_uppercase())),
            _ => false,
        }),
        _ => false,
    }
}

enum Day {
    Full(String),
    TwoDigitYear,
    Unknown,
}

fn day(text: &str) -> Day {
    let text = text.trim();
    // Rust reads "+4" as a number.
    if text.contains('+') {
        return Day::Unknown;
    }
    let plain = csv::plain_date(&text.replace(['-', '.'], "/"));
    if parse_date(&plain).is_some() {
        return Day::Full(plain);
    }
    if parse_date(text).is_some() {
        return Day::Full(text.to_owned());
    }
    for form in ["%b %d, %Y", "%B %d, %Y", "%d %b %Y", "%d %B %Y", "%d-%b-%Y"] {
        if let Ok(date) = chrono::NaiveDate::parse_from_str(text, form)
            && text.rsplit([' ', '-']).next().is_some_and(|y| y.len() == 4)
        {
            return Day::Full(date.to_string());
        }
    }
    let parts: Vec<&str> = text.split(['/', '-', '.']).collect();
    let digits = |p: &str| p.chars().all(|c| c.is_ascii_digit());
    match parts[..] {
        [m, d, y]
            if y.len() == 2 && digits(y) && (1..=2).contains(&m.len()) && (1..=2).contains(&d.len()) =>
        {
            let real = |m: &str, d: &str| {
                // Either century will do, because a leap day may be in only one of them.
                [1900, 2000].iter().any(|c| {
                    matches!((m.parse(), d.parse(), y.parse::<i32>()), (Ok(m), Ok(d), Ok(y))
                        if chrono::NaiveDate::from_ymd_opt(c + y, m, d).is_some())
                })
            };
            if real(m, d) { Day::TwoDigitYear } else { Day::Unknown }
        }
        _ => Day::Unknown,
    }
}

/// The rule of the customer form for one field.
fn rule(field: &str, value: &str) -> std::result::Result<(), Reason> {
    let mut row = Row::new();
    row.insert("name".into(), "x".into());
    row.insert(field.into(), value.into());
    match customers::check_new(&mut row) {
        Err(AppError::Invalid { reason, .. }) => Err(reason),
        _ => Ok(()),
    }
}

fn mark_of(reason: Reason) -> Mark {
    match reason {
        Reason::Future => Mark::Future,
        Reason::TooLong => Mark::TooLong,
        Reason::NotAllowed => Mark::NotAllowed,
        Reason::Required => Mark::Required,
        _ => Mark::Format,
    }
}

/// Doubts about a value, and the value itself when the app can be sure what it means.
fn check(field: &str, text: &str) -> (Option<String>, Vec<Mark>) {
    let mut marks = vec![];
    let value = match field {
        "birth_date" | "join_date" => match day(text) {
            Day::Full(date) => date,
            Day::TwoDigitYear => return (None, vec![Mark::TwoDigitYear]),
            Day::Unknown => return (None, vec![Mark::Format]),
        },
        "status" => text.to_lowercase(),
        _ => text.to_owned(),
    };
    if stray(field, &value) || lookalike(field, &value) || misread_id(field, &value) {
        marks.push(Mark::StrayCharacter);
    }
    if let Err(reason) = rule(field, &value) {
        marks.push(mark_of(reason));
        return (None, marks);
    }
    if field == "phone" {
        let main = value.to_lowercase();
        let main = main.split(['x', 'e']).next().unwrap_or_default();
        let digits: String = main.chars().filter(char::is_ascii_digit).collect();
        if digits.len() != 10 && !(digits.len() == 11 && digits.starts_with('1')) {
            marks.push(Mark::PhoneLength);
        }
    }
    if field == "birth_date"
        && parse_date(&value).is_some_and(|d| crate::records::today().years_since(d) > Some(115))
    {
        marks.push(Mark::Format);
    }
    (Some(value), marks)
}

/// Domains that turn an email into a text message, or the other way round.
const GATEWAYS: &[&str] = &[
    "vtext.com",
    "vzwpix.com",
    "txt.att.net",
    "mms.att.net",
    "tmomail.net",
    "messaging.sprintpcs.com",
    "pm.sprint.com",
    "sms.myboostmobile.com",
    "myboostmobile.com",
    "sms.cricketwireless.net",
    "mms.cricketwireless.net",
    "mymetropcs.com",
    "email.uscc.net",
    "mms.uscc.net",
    "msg.fi.google.com",
    "vmobl.com",
    "vmpix.com",
    "text.republicwireless.com",
    "message.alltel.com",
    "mypixmessages.com",
    "mmst5.tracfone.com",
    "txt.bell.ca",
];

/// True for an address that ends as most do. One that was cut off, or that touches a letter, does not.
fn whole(email: &str) -> bool {
    const ENDS: [&str; 15] =
        ["com", "net", "org", "edu", "gov", "mil", "us", "info", "biz", "me", "tv", "ca", "uk", "name", "io"];
    email.rsplit('.').next().is_some_and(|end| ENDS.contains(&end.to_lowercase().as_str()))
}

/// True for an address that reaches a phone as a text message.
pub fn gateway(email: &str) -> bool {
    let email = email.to_lowercase();
    let Some((user, domain)) = email.split_once('@') else { return false };
    GATEWAYS.contains(&domain)
        || user.len() == 10
            && user.bytes().all(|b| b.is_ascii_digit())
            && ["sms", "mms", "txt", "text", "pcs"].iter().any(|w| domain.contains(w))
}

/// True when a cell has a doubt, such as a word between two rows of a photo that may be a neighbour's.
pub fn doubted(cell: &Cell) -> bool {
    !doubts(&[cell], " ").0.is_empty()
}

/// Doubts that come from reading, and what else was read there.
fn doubts(from: &[&Cell], join: &str) -> (Vec<Mark>, Vec<String>) {
    let mut marks = vec![];
    let any = |test: fn(&Cell) -> bool| from.iter().any(|c| test(c));
    if any(|c| c.sure < SURE || c.once) {
        marks.push(Mark::LowConfidence);
    }
    if any(|c| c.crosses) {
        marks.push(Mark::CrossesColumn);
    }
    if any(|c| c.between) {
        marks.push(Mark::BetweenRows);
    }
    if any(|c| !c.alts.is_empty()) {
        marks.push(Mark::Disagree);
    }
    if any(|c| c.cut) {
        marks.push(Mark::CutOff);
    }
    if any(|c| c.unread) {
        marks.push(Mark::Unread);
    }
    let mut others: Vec<String> = vec![];
    for (at, cell) in from.iter().enumerate() {
        for alt in &cell.alts {
            let text: Vec<&str> =
                from.iter().enumerate().map(|(i, c)| if i == at { alt } else { c.text.trim() }).collect();
            let text = text.join(join);
            if !others.contains(&text) && others.len() < 4 {
                others.push(text);
            }
        }
    }
    (marks, others)
}

/// What the user changed: an empty value clears a field.
pub type Edits = BTreeMap<String, String>;

/// Checks a value that the user typed.
pub fn check_edit(field: &str, value: &str) -> Result<String> {
    let Some(field) = csv::FIELDS.iter().chain(&POLICY).chain(&NAME_PARTS).find(|f| **f == field) else {
        return invalid("field", Reason::NotAllowed);
    };
    let value = value.trim();
    if value.is_empty() {
        return if *field == "name" { invalid("name", Reason::Required) } else { Ok(String::new()) };
    }
    // Typing a protected number here would store it outside its sealed place.
    if secret::looks_secret(value) || secret::inside(value) {
        return invalid(field, Reason::NotAllowed);
    }
    let ok = |fine: bool, reason| if fine { Ok(value.to_owned()) } else { invalid(field, reason) };
    match *field {
        "effective_date" | "end_date" | "sale_date" => ok(parse_date(value).is_some(), Reason::Format),
        "policy_status" => ok(MEANINGS.contains(&value), Reason::NotAllowed),
        "allowance" => ok(matches!(value, "qualified" | "not_qualified"), Reason::NotAllowed),
        "product" => ok(value.chars().count() <= 200, Reason::TooLong),
        "policy_number" => ok(value.chars().count() <= 100, Reason::TooLong),
        _ => match rule(field, value) {
            Ok(()) => Ok(value.to_owned()),
            Err(reason) => invalid(field, reason),
        },
    }
}

/// What a status word of a printout can mean. "none" adds no policy.
pub const MEANINGS: [&str; 5] = ["active", "ended", "pending", "cancelled", "none"];

fn gather<'a>(mapping: &[Option<String>], cells: &'a [Cell], parts: &[&str]) -> Vec<&'a Cell> {
    parts
        .iter()
        .filter_map(|p| mapping.iter().position(|m| m.as_deref() == Some(p)))
        .filter_map(|at| cells.get(at))
        .filter(|c| !c.spots.is_empty())
        .collect()
}

/// Every field that the matching fills or the user typed. The name is always there.
pub fn read(
    mapping: &[Option<String>],
    cells: &[Cell],
    edits: &Edits,
    checked: &BTreeSet<String>,
) -> Vec<Read> {
    let mut out = vec![];
    for field in csv::FIELDS {
        let parts: &[&str] = match *field {
            "name" if !mapping.iter().any(|m| m.as_deref() == Some("name")) => &NAME_PARTS,
            "address" => &ADDRESS_PARTS,
            _ => std::slice::from_ref(field),
        };
        let mut from = gather(mapping, cells, parts);
        // A town or state without a street is no address.
        if *field == "address"
            && gather(mapping, cells, &["address"]).iter().all(|c| c.text.trim().is_empty() && !c.hidden)
        {
            from.clear();
        }
        let edit = edits.get(*field);
        if from.is_empty() && edit.is_none() && *field != "name" {
            continue;
        }
        let join = if *field == "address" { ", " } else { " " };
        // Address lines that are empty leave no gap.
        let text =
            from.iter().map(|c| c.text.trim()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(join);
        let hidden = from.iter().any(|c| c.hidden);
        let mut read = Read {
            field,
            read: text.clone(),
            value: None,
            marks: vec![],
            settled: false,
            edited: edit.is_some(),
            reordered: false,
            others: vec![],
            spots: from.iter().flat_map(|c| c.spots.clone()).collect(),
            first_words: None,
            first: None,
            last: None,
        };
        let nothing = *field != "name" && *field != "notes" && sheet::placeholder(&text);
        if hidden {
            read.marks.push(Mark::Hidden);
        } else if sheet::signs(&text) {
            read.marks.push(Mark::NotPrinted);
        } else if !text.is_empty() && !nothing {
            let order = (*field == "name").then(|| spoken(&text)).flatten();
            read.reordered = order.is_some();
            let words = |s: &str| s.split_whitespace().count();
            read.first_words = match (&order, from.as_slice()) {
                (Some(_), _) => text.split_once(',').map(|(_, first)| words(first)),
                (None, [first, _]) if parts == NAME_PARTS => Some(words(&first.text)),
                _ => None,
            };
            let (value, marks) = check(field, order.as_deref().unwrap_or(&text));
            read.value = value;
            read.marks = marks;
            // More than one comma can mean anything.
            if *field == "name" && order.is_none() && text.contains(',') {
                read.marks.push(Mark::StrayCharacter);
            }
            if *field == "email" && read.value.is_some() && !whole(&text) {
                read.marks.push(Mark::CutOff);
            }
            if *field == "email" && gateway(&text) {
                read.marks.push(Mark::TextGateway);
                // Only the user can say that it belongs here.
                if !checked.contains("email") {
                    read.value = None;
                }
            }
        }
        if parts == NAME_PARTS
            && !from.is_empty()
            && NAME_PARTS.iter().all(|p| mapping.iter().any(|m| m.as_deref() == Some(p)))
            && from.len() < NAME_PARTS.len()
        {
            read.marks.push(Mark::NamePart);
        }
        if !hidden {
            let (marks, others) = doubts(&from, join);
            read.marks
                .extend(marks.into_iter().filter(|m| !nothing || *m == Mark::Unread || *m == Mark::Disagree));
            read.others = others;
        }
        if let Some(edit) = edit {
            read.value = (!edit.is_empty()).then(|| edit.clone());
            read.reordered = false;
            read.first_words = None;
        }
        if *field == "name" && read.value.is_none() {
            // Nothing but a name settles this.
            read.marks.push(Mark::Required);
        } else {
            read.settled = edit.is_some() || checked.contains(*field);
        }
        if *field == "name" {
            name_parts(&mut read, edits);
        }
        out.push(read);
    }
    let text = |out: &[Read], field: &str| {
        out.iter().find(|r| r.field == field && !r.edited && !r.read.is_empty()).map(|r| r.read.clone())
    };
    if let (Some(name), Some(email)) = (text(&out, "name"), text(&out, "email"))
        && clash(&name, &email)
    {
        for read in out.iter_mut().filter(|r| r.field == "name" || r.field == "email") {
            read.marks.push(Mark::Lookalike);
        }
    }
    out
}

/// Letters that the reader takes for each other in small print.
fn fold(c: char) -> char {
    match c.to_lowercase().next().unwrap_or(c) {
        'i' | 'l' | '1' | '|' | '!' => '|',
        other => other,
    }
}

/// True when the name and the email of a line spell a part of the name with letters that look alike, such as
/// "Dalrymple" and "dairymple", or an initial "i" and "l". One of them was misread, and both looks can agree on it.
fn clash(name: &str, email: &str) -> bool {
    let Some((user, _)) = email.split_once('@') else { return false };
    // The letters of the address, without the numbers that end its parts.
    let letters: Vec<char> = user
        .split(|c: char| !c.is_alphanumeric())
        .flat_map(|part| part.trim_end_matches(|c: char| c.is_ascii_digit()).chars())
        .flat_map(char::to_lowercase)
        .collect();
    let folded: Vec<char> = letters.iter().map(|c| fold(*c)).collect();
    let words: Vec<Vec<char>> = name
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .map(|w| w.chars().flat_map(char::to_lowercase).collect())
        .collect();
    for word in words.iter().filter(|w| w.len() >= 3) {
        let shape: Vec<char> = word.iter().map(|c| fold(*c)).collect();
        for at in 0..letters.len().saturating_sub(word.len() - 1) {
            if folded[at..at + word.len()] != shape[..] {
                continue;
            }
            if letters[at..at + word.len()] != word[..] {
                return true;
            }
            // An initial before it, such as the "i" of "iingersoll" for Isadora Ingersoll.
            if at == 1 {
                let first = letters[0];
                let initial = words.iter().any(|w| w[0] == first);
                let alike = words.iter().any(|w| fold(w[0]) == fold(first));
                if !initial && alike {
                    return true;
                }
            }
        }
    }
    false
}

/// What the user said about the words of a layout, once for all its lines.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Extra {
    pub carrier: String,
    /// A status word as it is printed, and what it means.
    pub statuses: BTreeMap<String, String>,
    /// A product as it is printed, with its name and its plan type.
    pub products: BTreeMap<String, Product>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Product {
    pub name: String,
    pub plan_type: String,
}

impl Extra {
    /// The meaning of another reading of a status: known words that it starts like, when they all mean the same.
    fn meaning(&self, text: &str) -> Option<&str> {
        if let Some(meaning) = self.statuses.get(text) {
            return Some(meaning);
        }
        let word = plain(text);
        let mut found = self.statuses.iter().filter(|(known, _)| {
            let known = plain(known);
            word.len() >= 5 && (known.starts_with(&word) || word.starts_with(&known))
        });
        let first = found.next()?.1;
        found.all(|(_, m)| m == first).then_some(first)
    }
}

pub fn has_policy(mapping: &[Option<String>]) -> bool {
    mapping.iter().flatten().any(|f| POLICY.contains(&f.as_str()))
}

/// What a line says about its policy. `numbered` says that the numbers of this layout are one letter and eight
/// digits, so any other is doubtful.
pub fn policy(
    mapping: &[Option<String>],
    cells: &[Cell],
    edits: &Edits,
    checked: &BTreeSet<String>,
    extra: &Extra,
    numbered: bool,
) -> Vec<Read> {
    let mut out: Vec<Read> = vec![];
    for field in POLICY {
        let mapped = mapping.iter().any(|m| m.as_deref() == Some(field));
        let edit = edits.get(field);
        let needed = matches!(field, "product" | "effective_date" | "policy_status");
        if !mapped && edit.is_none() && !needed {
            continue;
        }
        let from = gather(mapping, cells, &[field]);
        let text = from.iter().map(|c| c.text.trim()).collect::<Vec<_>>().join(" ");
        let (mut marks, others) = doubts(&from, " ");
        let mut value = None;
        if from.iter().any(|c| c.hidden) {
            marks = vec![Mark::Hidden];
        } else if text.is_empty() || sheet::placeholder(&text) {
            marks.retain(|m| matches!(m, Mark::Unread | Mark::Disagree));
        } else if sheet::signs(&text) {
            marks.push(Mark::NotPrinted);
        } else {
            match field {
                "effective_date" | "end_date" | "sale_date" => match day(&text) {
                    Day::Full(date) => {
                        let year: i32 = date.get(..4).and_then(|y| y.parse().ok()).unwrap_or(0);
                        if !(1965..=2100).contains(&year) {
                            marks.push(Mark::Format);
                        } else if field == "sale_date"
                            && parse_date(&date).is_some_and(|d| d > crate::records::today())
                        {
                            marks.push(Mark::Future);
                        }
                        value = Some(date);
                    }
                    Day::TwoDigitYear => marks.push(Mark::TwoDigitYear),
                    Day::Unknown => marks.push(Mark::Format),
                },
                // A value of another column is in it, so it is no word that can mean anything.
                "policy_status" | "product" if sheet::foreign(&text) => marks.push(Mark::StrayCharacter),
                "policy_status" => {
                    let meaning = |t: &str| extra.meaning(t);
                    value = extra.statuses.get(&text).cloned();
                    if value.is_none() {
                        marks.push(Mark::Word);
                    } else {
                        // The user said what this cut-off word means, and all looks agree on that.
                        let agree = from.iter().flat_map(|c| &c.alts).all(|a| meaning(a) == value.as_deref());
                        marks.retain(|m| match m {
                            Mark::CutOff => false,
                            Mark::Disagree | Mark::CrossesColumn => !agree,
                            _ => true,
                        });
                    }
                }
                "product" => match extra.products.get(&text) {
                    Some(product) => {
                        let agree = from.iter().flat_map(|c| &c.alts).all(|a| plain(a) == plain(&text));
                        marks.retain(|m| *m != Mark::CutOff && (*m != Mark::Disagree || !agree));
                        value = Some(product.name.clone());
                    }
                    None => value = Some(text.clone()),
                },
                "allowance" => match text.as_str() {
                    "Y" | "y" => value = Some("qualified".into()),
                    "N" | "n" => value = Some("not_qualified".into()),
                    _ => marks.push(Mark::NotAllowed),
                },
                _ => {
                    let odd = |c: char| !(c.is_ascii_alphanumeric() || c == '-');
                    if text.chars().any(odd) || numbered && !secret::member_id(&text) {
                        marks.push(Mark::StrayCharacter);
                    }
                    value = Some(text.clone());
                }
            }
        }
        if let Some(edit) = edit {
            value = (!edit.is_empty()).then(|| edit.clone());
        }
        out.push(Read {
            field,
            read: text,
            value,
            marks,
            settled: edit.is_some() || checked.contains(field),
            edited: edit.is_some(),
            reordered: false,
            others,
            spots: from.iter().flat_map(|c| c.spots.clone()).collect(),
            first_words: None,
            first: None,
            last: None,
        });
    }
    consistent(&mut out);
    out
}

/// Marks what a policy with this status can't be added with.
fn consistent(reads: &mut [Read]) {
    let get = |f: &str| reads.iter().find(|r| r.field == f).and_then(|r| r.value.clone());
    let today = crate::records::today().to_string();
    let (status, start, end) = (get("policy_status"), get("effective_date"), get("end_date"));
    let mut add = vec![];
    if status.as_deref() != Some("none") {
        if status.is_none() {
            add.push(("policy_status", Mark::Missing));
        }
        if get("product").is_none() {
            add.push(("product", Mark::Missing));
        }
        if start.is_none() && matches!(status.as_deref(), Some("active" | "ended")) {
            add.push(("effective_date", Mark::Missing));
        }
        if start.is_some() && end.is_some() && end < start {
            add.push(("end_date", Mark::Order));
        }
        match status.as_deref() {
            Some("ended") if end.is_none() => add.push(("end_date", Mark::Missing)),
            Some("ended") if end > Some(today.clone()) => add.push(("end_date", Mark::Conflict)),
            Some("active") if end.as_ref().is_some_and(|e| *e < today) => {
                add.push(("policy_status", Mark::Conflict));
            }
            _ => {}
        }
    }
    for (field, mark) in add {
        match reads.iter_mut().find(|r| r.field == field) {
            Some(read) if !read.marks.contains(&Mark::Word) => read.marks.push(mark),
            Some(_) => {}
            // The last day of a policy has no column in this printout.
            None => {
                if let Some(read) = reads.iter_mut().find(|r| r.field == "policy_status") {
                    read.marks.push(mark);
                }
            }
        }
    }
    let none = status.as_deref() == Some("none");
    for read in reads.iter_mut() {
        // A word that the user gave a meaning for this line only has nothing to settle.
        if read.edited {
            read.marks.retain(|m| *m != Mark::Word);
        }
        if read.marks.iter().any(|m| m.firm()) {
            read.settled = false;
        }
        if none && read.field != "policy_status" {
            read.settled = true;
        }
    }
}

/// Puts what several lines say about one person together. Nothing is chosen where they differ.
pub fn together(
    lines: &[(&[Option<String>], &[Cell])],
    edits: &Edits,
    checked: &BTreeSet<String>,
) -> Vec<Read> {
    let all: Vec<Vec<Read>> =
        lines.iter().map(|(mapping, cells)| read(mapping, cells, &Edits::new(), &BTreeSet::new())).collect();
    let mut out = vec![];
    for field in csv::FIELDS {
        let mut found: Vec<Read> = all.iter().flatten().filter(|r| r.field == *field).cloned().collect();
        // What is sure says more than what isn't, and a value more than none.
        found.sort_by_key(|r| (r.value.is_none(), r.marks.len()));
        let Some(mut best) = found.first().cloned() else {
            if let Some(edit) = edits.get(*field) {
                let mut typed = read(&[], &[], &Edits::from([((*field).to_owned(), edit.clone())]), checked);
                typed.retain(|r| r.field == *field);
                out.extend(typed);
            }
            continue;
        };
        let same = |a: &str, b: &str| plain(a) == plain(b);
        let mut others: Vec<String> = best.others.clone();
        for other in &found[1..] {
            let text = other.value.clone().unwrap_or_else(|| other.read.clone());
            let mine = best.value.clone().unwrap_or_else(|| best.read.clone());
            let empty = text.is_empty() || sheet::placeholder(&text);
            // A doubtful reading of the same thing is no second answer, unless it is one.
            if !empty && !same(&text, &mine) {
                if !best.marks.contains(&Mark::LinesDiffer) {
                    best.marks.push(Mark::LinesDiffer);
                }
                if !others.contains(&text) {
                    others.push(text);
                }
            }
        }
        best.others = others;
        if *field == "email" && checked.contains("email") && best.marks.contains(&Mark::TextGateway) {
            best.value = Some(best.read.clone());
        }
        if let Some(edit) = edits.get(*field) {
            best.edited = true;
            best.reordered = false;
            best.first_words = None;
            best.value = (!edit.is_empty()).then(|| edit.clone());
            best.marks.retain(|m| *m != Mark::Required || best.value.is_none());
        }
        best.settled = (best.edited || checked.contains(*field)) && !best.marks.contains(&Mark::Required);
        if *field == "name" {
            name_parts(&mut best, edits);
        }
        out.push(best);
    }
    out
}

/// The customer that a record would make.
pub fn row(reads: &[Read]) -> Row {
    let filled = |r: &Read| r.value.clone().map(|v| (r.field.to_owned(), Value::from(v)));
    let mut row: Row = reads.iter().filter_map(filled).collect();
    if let Some(name) = reads.iter().find(|r| r.field == "name" && r.value.is_some()) {
        row.insert("first_name".into(), name.first.clone().into());
        row.insert("last_name".into(), name.last.clone().into());
    }
    row
}

/// Works out the first and last name of a name that was read: where the page shows the first name ends, or by
/// the rules for a whole name. A part the user typed takes the place of the part that was read.
fn name_parts(read: &mut Read, edits: &Edits) {
    let proposed = read.value.as_deref().map_or((None, None), |value| {
        let words: Vec<&str> = value.split_whitespace().collect();
        match read.first_words {
            Some(n) if n > 0 && n < words.len() => (Some(words[..n].join(" ")), Some(words[n..].join(" "))),
            _ => customers::split(value),
        }
    });
    let typed = |field: &str| edits.get(field).map(|v| Some(v.trim().to_owned()).filter(|v| !v.is_empty()));
    let (first, last) = (typed("first_name").unwrap_or(proposed.0), typed("last_name").unwrap_or(proposed.1));
    if NAME_PARTS.iter().any(|p| edits.contains_key(*p)) {
        let whole = customers::join(first.as_deref(), last.as_deref());
        read.value = (!whole.is_empty()).then_some(whole);
        read.edited = true;
        read.reordered = false;
        if read.value.is_some() {
            read.marks.retain(|m| *m != Mark::Required);
            read.settled = true;
        } else {
            if !read.marks.contains(&Mark::Required) {
                read.marks.push(Mark::Required);
            }
            read.settled = false;
        }
    }
    (read.first, read.last) = if read.value.is_some() { (first, last) } else { (None, None) };
}

/// The name of the pretend field that settles doubts about the record itself.
pub const RECORD: &str = "record";

/// How many things about a record still need an answer.
#[cfg(test)]
pub fn open_marks(
    reads: &[Read],
    doubts: &[super::layout::Doubt],
    seen: bool,
    checked: &BTreeSet<String>,
) -> usize {
    let about = usize::from((!doubts.is_empty() || seen) && !checked.contains(RECORD));
    reads.iter().filter(|r| r.open()).count() + about
}

#[cfg(test)]
mod tests {
    use super::{super::layout::Doubt, *};

    fn cell(text: &str, sure: f64) -> Cell {
        Cell {
            text: text.into(),
            sure,
            spots: vec![Spot { page: "a".into(), x: 0.0, y: 0.0, w: 0.1, h: 0.1 }],
            ..Cell::default()
        }
    }

    fn one(field: &str, text: &str) -> Read {
        let mapping = vec![Some("name".to_owned()), Some(field.to_owned())];
        let cells = [cell("Ann Lee", 1.0), cell(text, 1.0)];
        let all = read(&mapping, &cells, &Edits::new(), &BTreeSet::new());
        all.into_iter().find(|r| r.field == field).unwrap()
    }

    #[test]
    fn spreadsheet_names_with_a_lead_are_known() {
        for (text, want) in [
            ("MbrLastName", Some("last_name")),
            ("MbrFirstName", Some("first_name")),
            ("Humana ID", Some("member_id")),
            ("Mail ZipCd", Some("zip")),
            ("Mail Cnty", Some("county")),
            ("Resident Address", Some("address")),
            ("Resident Address 2", Some("address2")),
            ("Resident Address 3", Some("address3")),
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
            // A misread lead, and words that are no lead.
            ("Mall ZipCd", Some("zip")),
            ("Maii Cnty", Some("county")),
            ("Agent Phone", None),
            ("Spouse DOB", None),
            ("Mail ID", None),
        ] {
            assert_eq!(name_of(text), want, "{text}");
        }
    }

    /// Vision on macOS 15 read "MbrFirstName" as "MorFirstName" in a photo of a screen at 70% zoom.
    #[test]
    fn a_glued_lead_misread_is_known_by_the_columns_beside_it() {
        let list: Vec<String> = ["MbrLastName", "MorFirstName", "Humana ID", "RepFirstName", "Mail ZipCd"]
            .map(String::from)
            .to_vec();
        assert_eq!(name_of("MorFirstName"), None);
        assert_eq!(name_beside("MorFirstName", &list), Some("first_name"));
        assert_eq!(name_beside("RepFirstName", &list), None, "no column starts with a lead near Rep");
        assert_eq!(name_beside("MorFirstName", &list[1..]), None, "no column starts with Mbr");
        assert_eq!(name_beside("MbrFirstName", &list), None, "read rightly, name_of knows it");
        assert_eq!(name_beside("M0rFirstName", &list), None);
        let resident: Vec<String> = ["Resident ZipCd", "RepFirstName"].map(String::from).to_vec();
        assert_eq!(name_beside("RepFirstName", &resident), None, "Resident is not the lead Res");
        let res: Vec<String> = ["ResZipCd", "RepFirstName"].map(String::from).to_vec();
        assert_eq!(name_beside("RepFirstName", &res), Some("first_name"), "a Res column vouches for Res");
    }

    /// A town column alone is no address, so a list with City and no street never writes a town as an address.
    #[test]
    fn a_town_without_a_street_is_no_address() {
        let cells = [cell("Ann Lee", 1.0), cell("Mason", 1.0), cell("", 1.0)];
        let town = vec![Some("name".to_owned()), Some("city".to_owned())];
        let all = read(&town, &cells[..2], &Edits::new(), &BTreeSet::new());
        assert!(all.iter().all(|r| r.field != "address"), "{all:#?}");
        let both = vec![Some("name".to_owned()), Some("city".to_owned()), Some("address".to_owned())];
        let all = read(&both, &cells, &Edits::new(), &BTreeSet::new());
        assert!(all.iter().all(|r| r.field != "address"), "an empty street cell: {all:#?}");
        let cells = [cell("Ann Lee", 1.0), cell("Mason", 1.0), cell("9 Oak Ave", 1.0)];
        let all = read(&both, &cells, &Edits::new(), &BTreeSet::new());
        let address = all.iter().find(|r| r.field == "address").unwrap();
        assert_eq!(address.value.as_deref(), Some("9 Oak Ave, Mason"));
    }

    /// Invented headings of a spreadsheet print. Where people live has no sheet role, so the import names count.
    #[test]
    fn a_spreadsheet_print_guesses_zip_and_address_columns() {
        let sheet = |headings: &[&str], secret: Vec<bool>| Group {
            kind: Kind::Sheet,
            headings: headings.iter().map(|h| (*h).to_owned()).collect(),
            secret,
        };
        let group = sheet(&["Last Name", "First Name", "Zip Code", "City"], vec![false; 4]);
        let found: Vec<Option<String>> = guess(&group);
        assert_eq!(
            found.iter().map(|m| m.as_deref()).collect::<Vec<_>>(),
            [Some("last_name"), Some("first_name"), Some("zip"), Some("city")]
        );
        let group = sheet(&["Member Name", "Street Address", "ST", "Zip"], vec![false, false, false, true]);
        assert_eq!(
            guess(&group).iter().map(|m| m.as_deref()).collect::<Vec<_>>(),
            [Some("name"), Some("address"), Some("state"), None]
        );
    }

    /// The headings of a carrier's Excel export, and the shorter ones that lists use. Each column is guessed the same
    /// on a spreadsheet print and on a plain table.
    #[test]
    fn a_carrier_export_guesses_names_member_id_and_where_people_live() {
        let headings = [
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
        ];
        let want = [
            Some("last_name"),
            Some("first_name"),
            Some("member_id"),
            Some("zip"),
            Some("county"),
            Some("address"),
            Some("address2"),
            Some("address3"),
            Some("city"),
            Some("state"),
        ];
        for kind in [Kind::Sheet, Kind::Table] {
            let group = Group {
                kind,
                headings: headings.iter().map(|h| (*h).to_owned()).collect(),
                secret: vec![false; headings.len()],
            };
            assert_eq!(guess(&group).iter().map(|m| m.as_deref()).collect::<Vec<_>>(), want, "{kind:?}");
        }
        let one = |heading: &str| {
            let group = Group { kind: Kind::Table, headings: vec![heading.to_owned()], secret: vec![false] };
            guess(&group).remove(0)
        };
        for (heading, field) in [
            ("LastName", Some("last_name")),
            ("First", Some("first_name")),
            ("Member ID", Some("member_id")),
            ("Mbr ID", Some("member_id")),
            ("Subscriber ID", Some("member_id")),
            ("Zing ID", Some("member_id")),
            ("ZipCd", Some("zip")),
            ("ZIP Code", Some("zip")),
            ("Postal", Some("zip")),
            ("Cnty", Some("county")),
            ("County", Some("county")),
            ("ID", None),
            ("Policy ID", None),
            ("Agent ID", None),
            ("Customer ID", None),
            ("Medicaid ID", None),
            ("Patient ID", None),
            ("Beneficiary ID", None),
            ("HIC ID", None),
        ] {
            assert_eq!(one(heading).as_deref(), field, "{heading}");
        }
        // Empty address lines leave no gap.
        let mapping: Vec<Option<String>> =
            ["name", "address", "address2", "city"].iter().map(|f| Some((*f).to_owned())).collect();
        let cells = [cell("Ann Lee", 1.0), cell("12 Elm St", 1.0), cell("", 1.0), cell("Mason", 1.0)];
        let all = read(&mapping, &cells, &Edits::new(), &BTreeSet::new());
        let address = all.iter().find(|r| r.field == "address").unwrap();
        assert_eq!(address.value.as_deref(), Some("12 Elm St, Mason"));
    }

    /// Invented people. The page shows where the first name ends, and an edit leaves it to the saving rules.
    #[test]
    fn a_printed_order_or_separate_columns_keep_the_parts_of_a_name() {
        let parts = |reads: &[Read]| {
            let row = row(reads);
            [row.get("first_name"), row.get("last_name")]
                .map(|v| v.and_then(Value::as_str).map(str::to_owned))
        };
        let mapping = vec![Some("name".to_owned())];
        let all = read(&mapping, &[cell("VAN DER BERG, MARY ANN", 1.0)], &Edits::new(), &BTreeSet::new());
        assert_eq!(all[0].value.as_deref(), Some("MARY ANN VAN DER BERG"));
        assert_eq!(parts(&all), [Some("MARY ANN".into()), Some("VAN DER BERG".into())]);

        let mapping = vec![Some("first_name".to_owned()), Some("last_name".to_owned())];
        let cells = [cell("Mary Ann", 1.0), cell("Van Der Berg", 1.0)];
        let all = read(&mapping, &cells, &Edits::new(), &BTreeSet::new());
        assert_eq!(parts(&all), [Some("Mary Ann".into()), Some("Van Der Berg".into())]);

        let mut edits = Edits::new();
        edits.insert("name".into(), "Mary Berg".into());
        let all = read(&mapping, &cells, &edits, &BTreeSet::new());
        assert_eq!(parts(&all), [Some("Mary".into()), Some("Berg".into())]);
        assert_eq!(row(&all)["name"], "Mary Berg");

        // Lines of one person, with the name typed again.
        let line = (mapping.as_slice(), cells.as_slice());
        let all = together(&[line, line], &edits, &BTreeSet::new());
        assert_eq!(parts(&all), [Some("Mary".into()), Some("Berg".into())]);
    }

    /// Invented people. The review has a box for each part, and a typed part takes the place of the one read.
    #[test]
    fn a_member_id_with_a_letter_among_its_digits_is_marked() {
        assert_eq!(check("member_id", "H12345678"), (Some("H12345678".into()), vec![]));
        assert!(check("member_id", "H1234O678").1.contains(&Mark::StrayCharacter));
        assert!(check("member_id", "H1234/678").1.contains(&Mark::StrayCharacter));
        assert_eq!(check("member_id", "XYZ123456789").1, vec![], "another carrier's shape");
        assert!(check_edit("member_id", "123-45-6789").is_err(), "a protected number");
    }

    #[test]
    fn a_typed_part_of_the_name_replaces_the_part_that_was_read() {
        let mapping = vec![Some("name".to_owned())];
        let cells = [cell("VAN DER BERG, MARY ANN", 1.0)];
        let typed = |pairs: &[(&str, &str)]| -> Edits {
            pairs.iter().map(|(f, v)| ((*f).to_owned(), (*v).to_owned())).collect()
        };
        let name = |edits: &Edits| {
            let all = read(&mapping, &cells, edits, &BTreeSet::new());
            all.into_iter().find(|r| r.field == "name").unwrap()
        };
        let r = name(&Edits::new());
        assert_eq!((r.first.as_deref(), r.last.as_deref()), (Some("MARY ANN"), Some("VAN DER BERG")));
        assert!(!r.edited);

        let r = name(&typed(&[("last_name", "Vanderberg")]));
        assert_eq!(r.value.as_deref(), Some("MARY ANN Vanderberg"));
        assert_eq!((r.first.as_deref(), r.last.as_deref()), (Some("MARY ANN"), Some("Vanderberg")));
        assert!(r.edited && r.settled && !r.reordered);

        let r = name(&typed(&[("first_name", ""), ("last_name", "Vanderberg")]));
        assert_eq!((r.value.as_deref(), r.first.as_deref()), (Some("Vanderberg"), None));

        let r = name(&typed(&[("first_name", ""), ("last_name", " ")]));
        assert_eq!(r.value, None);
        assert!(r.marks.contains(&Mark::Required) && !r.settled);

        let row = row(&[name(&typed(&[("first_name", "Mae")]))]);
        assert_eq!(
            (&row["first_name"], &row["last_name"], &row["name"]),
            (&"Mae".into(), &"VAN DER BERG".into(), &"Mae VAN DER BERG".into())
        );
        assert_eq!(check_edit("first_name", "  Mae ").unwrap(), "Mae");
        assert_eq!(check_edit("last_name", "").unwrap(), "");
        assert!(check_edit("last_name", &"x".repeat(101)).is_err());
    }

    /// Invented people. Both looks can agree on an l where an i is printed, so the name and the email are compared.
    #[test]
    fn a_name_and_an_email_that_differ_in_lookalike_letters_are_marked() {
        for (name, email, alike) in [
            ("Silas Dairymple", "silas_dalrymple10@mail.example.com", true),
            ("INGERSOLL-NETTLETON, ISADORA", "lingersollnettleton57@example.com", true),
            ("Ivy Quill", "iquiii4@example.com", true),
            ("Silas Dalrymple", "silas_dalrymple10@mail.example.com", false),
            ("INGERSOLL-NETTLETON, ISADORA", "iingersollnettleton57@example.com", false),
            ("Lisa Ingersoll", "lingersoll@example.com", false),
            ("Ivy Quill", "IVYQUILL@EXAMPLE.COM", false),
            ("Ann Lee", "someone@example.com", false),
        ] {
            let mapping = vec![Some("name".to_owned()), Some("email".to_owned())];
            let all = read(&mapping, &[cell(name, 1.0), cell(email, 1.0)], &Edits::new(), &BTreeSet::new());
            for r in &all {
                assert_eq!(r.marks.contains(&Mark::Lookalike), alike, "{name} {email} {r:?}");
            }
        }
    }

    #[test]
    fn dates_are_read_or_left_empty() {
        for (text, value) in [
            ("04/12/1958", "1958-04-12"),
            ("4-12-1958", "1958-04-12"),
            ("1958-04-12", "1958-04-12"),
            ("Apr 12, 1958", "1958-04-12"),
        ] {
            let r = one("birth_date", text);
            assert_eq!((r.value.as_deref(), r.marks.is_empty()), (Some(value), true), "{text}");
        }
        for (text, mark) in [
            ("04/12/58", Mark::TwoDigitYear),
            ("2/29/48", Mark::TwoDigitYear),
            ("O4/12/1958", Mark::Format),
            ("13/40/1958", Mark::Format),
            ("+4/12/1958", Mark::Format),
            ("04/12/19581", Mark::Format),
            ("04/12/2199", Mark::Future),
        ] {
            let r = one("birth_date", text);
            assert_eq!((r.value.as_deref(), r.marks.as_slice(), r.read.as_str()), (None, &[mark][..], text));
            assert!(r.open());
        }
        assert_eq!(one("birth_date", "01/01/1880").marks, [Mark::Format]);
    }

    #[test]
    fn stray_characters_are_marked_and_never_taken_out() {
        for (field, text) in [
            ("phone", "(555) 555-01O2"),
            ("phone", "555-555-0142ł"),
            ("name", "Ann L3e"),
            ("name", "Ann | Lee"),
        ] {
            let r = if field == "name" {
                read(&[Some("name".into())], &[cell(text, 1.0)], &Edits::new(), &BTreeSet::new()).remove(0)
            } else {
                one(field, text)
            };
            assert!(r.marks.contains(&Mark::StrayCharacter), "{text}");
            assert_eq!(r.read, text);
        }
        assert_eq!(one("phone", "555-555-014").marks, [Mark::PhoneLength]);
        // An address that was cut off, or that touches the letter beside it, does not end as addresses do.
        for text in ["ann@mail.example.co", "ann@example.comN", "ann@mail.example"] {
            assert_eq!(one("email", text).marks, [Mark::CutOff], "{text}");
        }
        assert_eq!((one("zip", "4504O").value, one("email", "a@b").value), (None, None));
        for (field, text) in [
            ("phone", "(555) 555-0142"),
            ("phone", "1-555-555-0142 ext 12"),
            ("phone", "5555550142x9"),
            ("zip", "45040-1234"),
            ("email", "r@e.com"),
            ("address", "12½ Elm St, #4"),
            ("status", "Client"),
        ] {
            assert!(one(field, text).marks.is_empty(), "{text} {:?}", one(field, text));
        }
        assert_eq!(one("status", "Active").marks, [Mark::NotAllowed]);
    }

    #[test]
    fn names_are_proposed_in_spoken_order_with_the_printed_form() {
        let name = |t: &str| {
            read(&[Some("name".into())], &[cell(t, 1.0)], &Edits::new(), &BTreeSet::new()).remove(0)
        };
        let r = name("ALVAREZ, RUTH");
        assert_eq!(
            (r.value.as_deref(), r.read.as_str(), r.reordered),
            (Some("RUTH ALVAREZ"), "ALVAREZ, RUTH", true)
        );
        assert!(r.marks.is_empty());
        assert_eq!(name("O'Brien-Smith Jr., María").value.as_deref(), Some("María O'Brien-Smith Jr."));
        let r = name("Ruth Alvarez, Jr.");
        assert_eq!((r.value.as_deref(), r.reordered), (Some("Ruth Alvarez, Jr."), false));
        assert!(r.open());
        assert!(name("A, B, C").open());
    }

    #[test]
    fn low_confidence_hidden_and_crossing_values_are_marked() {
        let mapping = vec![Some("name".to_owned()), Some("phone".to_owned())];
        let mut cells = [cell("Ann Lee", 0.5), cell("•••", 1.0)];
        cells[1].hidden = true;
        cells[0].crosses = true;
        let all = read(&mapping, &cells, &Edits::new(), &BTreeSet::new());
        assert_eq!(all[0].marks, [Mark::LowConfidence, Mark::CrossesColumn]);
        let phone = all.iter().find(|r| r.field == "phone").unwrap();
        assert_eq!((phone.value.as_deref(), phone.marks.as_slice()), (None, &[Mark::Hidden][..]));
        let checked = BTreeSet::from(["name".to_owned(), "phone".to_owned()]);
        let all = read(&mapping, &cells, &Edits::new(), &checked);
        assert_eq!(open_marks(&all, &[], false, &checked), 0);
        assert_eq!(open_marks(&all, &[Doubt::Alone], false, &checked), 1);
        assert!(!row(&all).contains_key("phone"), "a hidden value is never saved");
    }

    #[test]
    fn parts_join_and_unmatched_columns_stay_out() {
        let group = Group {
            kind: Kind::Table,
            headings: [
                "Last Name",
                "First Name",
                "Address",
                "City",
                "ST",
                "Zip",
                "Premium",
                "SSN",
                "Policy Status",
            ]
            .map(String::from)
            .to_vec(),
            secret: vec![false, false, false, false, false, false, false, true, false],
        };
        let mapping = guess(&group);
        let want = [
            Some("last_name"),
            Some("first_name"),
            Some("address"),
            Some("city"),
            Some("state"),
            Some("zip"),
            None,
            None,
            None,
        ];
        assert_eq!(mapping.iter().map(|m| m.as_deref()).collect::<Vec<_>>(), want);
        check_matching(&group, &mapping).unwrap();
        let cells = ["Lee", "Ann", "12 Elm St", "Mason", "OH", "45040", "99.10", "•••", "Active"]
            .map(|t| cell(t, 1.0));
        let all = read(&mapping, &cells, &Edits::new(), &BTreeSet::new());
        let row = row(&all);
        assert_eq!(
            serde_json::to_string(&row).unwrap(),
            r#"{"address":"12 Elm St, Mason, OH","first_name":"Ann","last_name":"Lee","name":"Ann Lee","zip":"45040"}"#
        );
        let mut half = cells.clone();
        half[1] = Cell::default();
        let name = read(&mapping, &half, &Edits::new(), &BTreeSet::new()).remove(0);
        assert_eq!((name.value.as_deref(), name.marks), (Some("Lee"), vec![Mark::NamePart]));
        for (at, field) in [(7, "notes"), (6, "name"), (6, "zip"), (6, "ssn")] {
            let mut bad = mapping.clone();
            bad[at] = Some(field.into());
            assert!(check_matching(&group, &bad).is_err(), "{field}");
        }
        let mut none = mapping.clone();
        none[0] = None;
        none[1] = None;
        assert_eq!(check_matching(&group, &none), invalid("name", Reason::Required));
    }

    #[test]
    fn edits_win_and_follow_the_form() {
        let mapping = vec![Some("name".to_owned()), Some("birth_date".to_owned())];
        let cells = [cell("Ann Lee", 1.0), cell("04/12/58", 1.0)];
        let edits = Edits::from([
            ("birth_date".to_owned(), "1958-04-12".to_owned()),
            ("email".to_owned(), "a@b.co".to_owned()),
        ]);
        let all = read(&mapping, &cells, &edits, &BTreeSet::new());
        assert_eq!(open_marks(&all, &[], false, &BTreeSet::new()), 0);
        assert_eq!(row(&all)["birth_date"], "1958-04-12");
        assert_eq!(row(&all)["email"], "a@b.co");
        assert!(check_edit("birth_date", "4/12/58").is_err());
        assert!(check_edit("ssn", "x").is_err());
        assert!(check_edit("name", " ").is_err());
        assert!(check_edit("notes", "123-45-6789").is_err());
        assert!(check_edit("notes", "SSN 123-45-6789, call first").is_err());
        assert_eq!(check_edit("zip", " 45040 ").unwrap(), "45040");
        // A record without a name can't be settled by saying that it is right.
        let all = read(&mapping, &[], &Edits::new(), &BTreeSet::from(["name".to_owned()]));
        assert!(all[0].open());
    }
}
