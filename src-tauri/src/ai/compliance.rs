//! The enrollment calendar and the rules Nura reminds the agent of (spec §11.3), each with its citation, and
//! the two contact checks every action that proposes contact runs (spec §11.1): `contact_gate` and
//! `oep_guard`. They decide in code who is included, before anything is written.
//!
//! Citations, checked against the regulation text on 2026-12-05:
//! - AEP, October 15 to December 7: 42 CFR 422.62(a)(2)(iii).
//! - MA open enrollment, the first 3 months of the year: 42 CFR 422.62(a)(3)(i).
//! - The new-enrollee OEP, from the month of entitlement through the third month: 42 CFR 422.62(a)(3)(ii).
//! - Marketing for the next year from October 1: 42 CFR 422.2263(a).
//! - The Initial Enrollment Period, 7 months starting 3 months before the month of eligibility:
//!   42 CFR 407.14(a)(1).
//! - Scope of Appointment before a personal marketing appointment, in writing when in person:
//!   42 CFR 422.2264(c)(3)(i). The CY2027 changes (12 months, no 48-hour wait from October 1, 2026) are in
//!   the CMS marketing changes notice.

use chrono::{Datelike, Months, NaiveDate};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

use super::{
    outbound::Sent,
    project,
    tools::{Code, Ctx, Mcp, Tool, args, book::category, refuse, schema as s},
    wire::{Outcome, Period, Year, YearMonth, wire_types},
};
use crate::{
    error::Result,
    records::{
        Row,
        consent::{self, Channel, Why},
        parse_date,
    },
};

pub const ECFR_422_62: &str =
    "https://www.ecfr.gov/current/title-42/chapter-IV/subchapter-B/part-422/subpart-B/section-422.62";
pub const ECFR_422_2263: &str =
    "https://www.ecfr.gov/current/title-42/chapter-IV/subchapter-B/part-422/subpart-V/section-422.2263";
pub const ECFR_422_2264: &str =
    "https://www.ecfr.gov/current/title-42/chapter-IV/subchapter-B/part-422/subpart-V/section-422.2264";
pub const ECFR_407_14: &str =
    "https://www.ecfr.gov/current/title-42/chapter-IV/subchapter-B/part-407/subpart-B/section-407.14";
pub const CMS_MARKETING_CHANGES: &str = "https://www.cms.gov/files/document/changes-medicare-advantage-organization-medicare-drug-plan-sponsors-marketing-guidelines.pdf";

/// The AEP, as (month, day) for its start and end.
pub const AEP: ((u32, u32), (u32, u32)) = ((10, 15), (12, 7));
/// Marketing for the next plan year starts on this day.
pub const MARKETING_START: (u32, u32) = (10, 1);
/// The MA open enrollment period.
pub const MA_OEP: ((u32, u32), (u32, u32)) = ((1, 1), (3, 31));
/// Months of the Initial Enrollment Period before and after the eligibility month.
pub const IEP_AROUND: u32 = 3;

/// A public calendar date, such as the first day of the AEP. Never a date about a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Day(NaiveDate);

impl Serialize for Day {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.collect_str(&self.0.format("%Y-%m-%d"))
    }
}

/// Where a window or rule comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Citation {
    #[serde(rename = "42 CFR 422.62(a)(2)(iii)")]
    Aep,
    #[serde(rename = "42 CFR 422.62(a)(3)(i)")]
    MaOep,
    #[serde(rename = "42 CFR 422.62(a)(3)(ii)")]
    NewEnrolleeOep,
    #[serde(rename = "42 CFR 422.2263(a)")]
    MarketingStart,
    #[serde(rename = "42 CFR 407.14(a)(1)")]
    Iep,
    #[serde(rename = "42 CFR 422.2264(c)(3)(i)")]
    ScopeOfAppointment,
    #[serde(rename = "42 CFR 422.2264(a)")]
    UnsolicitedContact,
    #[serde(rename = "cms_marketing_changes_cy2027")]
    CmsMarketingChanges,
}

impl Citation {
    /// Where the user can read it.
    pub fn url(self) -> &'static str {
        match self {
            Citation::Aep | Citation::MaOep | Citation::NewEnrolleeOep => ECFR_422_62,
            Citation::MarketingStart => ECFR_422_2263,
            Citation::Iep => ECFR_407_14,
            Citation::ScopeOfAppointment | Citation::UnsolicitedContact => ECFR_422_2264,
            Citation::CmsMarketingChanges => CMS_MARKETING_CHANGES,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowKey {
    /// Marketing for the next plan year, from October 1.
    NextYearMarketing,
    Aep,
    MaOep,
    NewEnrolleeOep,
    Iep,
}

/// What the agent may do in a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum May {
    MarketNextYearPlans,
    /// Personal marketing appointments, each with a Scope of Appointment on file first.
    AppointmentsWithScopeOfAppointment,
    TakeEnrollmentsForNextYear,
    /// Help an MA enrollee make one change: another MA plan, or Original Medicare with a drug plan.
    HelpWithOneChange,
    /// Answer questions the client asks. Outreach aimed at the OEP isn't allowed.
    AnswerClientQuestions,
    EnrollWhenFirstEligible,
}

/// A rule that holds in every window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleKey {
    ScopeOfAppointmentBeforePersonalMarketingAppointment,
    ScopeOfAppointmentInWritingWhenInPerson,
    #[serde(rename = "scope_of_appointment_valid_12_months")]
    ScopeOfAppointmentValid12Months,
    NewScopeOfAppointmentForProductsNotListed,
    /// The 48-hour wait no longer applies to CY2027 marketing from October 1, 2026.
    #[serde(rename = "no_48_hour_wait_from_october_1_2026")]
    NoFortyEightHourWait,
    #[serde(rename = "no_next_year_marketing_before_october_1")]
    NoNextYearMarketingBeforeOctober1,
    NoUnsolicitedContact,
    NoOutreachAimedAtTheOep,
    TpmoDisclaimerBeforeDiscussingBenefits,
}

/// How a window tied to one person is placed. It has no dates of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Span {
    /// Three months before the eligibility month, that month and three after.
    SevenMonthsAroundEligibilityMonth,
    /// From the month Part A and Part B both start through the end of the third month.
    EntitlementMonthThroughThirdMonth,
}

/// The eligibility month: the month of the 65th birthday, or the month before when the birthday is on the
/// 1st.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Eligibility {
    #[serde(rename = "birthday_month_or_month_before_when_born_on_the_1st")]
    BirthdayMonthOrMonthBeforeWhenBornOnThe1st,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Window {
    pub key: WindowKey,
    /// The plan year the window enrolls or markets for.
    pub plan_year: Year,
    pub starts: Day,
    pub ends: Day,
    pub citation: Citation,
    pub may: Vec<May>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PersonWindow {
    pub key: WindowKey,
    pub span: Span,
    pub citation: Citation,
    pub may: Vec<May>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Rule {
    pub rule: RuleKey,
    pub citation: Citation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Calendar {
    pub today: Day,
    /// Windows open today.
    pub current: Vec<Window>,
    /// The windows that open next.
    pub next: Vec<Window>,
    pub person_windows: Vec<PersonWindow>,
    pub eligibility: Eligibility,
    pub rules: Vec<Rule>,
}

wire_types!(Day, Citation, WindowKey, May, RuleKey, Span, Eligibility, Window, PersonWindow, Rule, Calendar);

fn date(year: i32, (month, day): (u32, u32)) -> Option<Day> {
    NaiveDate::from_ymd_opt(year, month, day).map(Day)
}

/// The dated windows that start in a calendar year.
fn windows_of(year: i32) -> Vec<Window> {
    let plan_year = |y: i32| u16::try_from(y).ok().and_then(Year::new);
    let mut out = vec![];
    let mut add = |key, plan, starts, ends, citation, may: &[May]| {
        if let (Some(plan_year), Some(starts), Some(ends)) = (plan, starts, ends) {
            out.push(Window { key, plan_year, starts, ends, citation, may: may.to_vec() });
        }
    };
    add(
        WindowKey::MaOep,
        plan_year(year),
        date(year, MA_OEP.0),
        date(year, MA_OEP.1),
        Citation::MaOep,
        &[May::HelpWithOneChange, May::AnswerClientQuestions],
    );
    add(
        WindowKey::NextYearMarketing,
        plan_year(year + 1),
        date(year, MARKETING_START),
        date(year, (12, 31)),
        Citation::MarketingStart,
        &[May::MarketNextYearPlans, May::AppointmentsWithScopeOfAppointment],
    );
    add(
        WindowKey::Aep,
        plan_year(year + 1),
        date(year, AEP.0),
        date(year, AEP.1),
        Citation::Aep,
        &[May::MarketNextYearPlans, May::AppointmentsWithScopeOfAppointment, May::TakeEnrollmentsForNextYear],
    );
    out
}

const RULES: &[Rule] = &[
    Rule {
        rule: RuleKey::ScopeOfAppointmentBeforePersonalMarketingAppointment,
        citation: Citation::ScopeOfAppointment,
    },
    Rule { rule: RuleKey::ScopeOfAppointmentInWritingWhenInPerson, citation: Citation::ScopeOfAppointment },
    Rule { rule: RuleKey::ScopeOfAppointmentValid12Months, citation: Citation::CmsMarketingChanges },
    Rule {
        rule: RuleKey::NewScopeOfAppointmentForProductsNotListed,
        citation: Citation::CmsMarketingChanges,
    },
    Rule { rule: RuleKey::NoFortyEightHourWait, citation: Citation::CmsMarketingChanges },
    Rule { rule: RuleKey::NoNextYearMarketingBeforeOctober1, citation: Citation::MarketingStart },
    Rule { rule: RuleKey::NoUnsolicitedContact, citation: Citation::UnsolicitedContact },
    Rule { rule: RuleKey::NoOutreachAimedAtTheOep, citation: Citation::MaOep },
    Rule { rule: RuleKey::TpmoDisclaimerBeforeDiscussingBenefits, citation: Citation::CmsMarketingChanges },
];

/// The calendar as it stands on a day.
pub fn calendar(today: NaiveDate) -> Calendar {
    let all: Vec<Window> = (today.year() - 1..=today.year() + 1).flat_map(windows_of).collect();
    let on = Day(today);
    let current = all.iter().filter(|w| w.starts <= on && on <= w.ends).cloned().collect();
    let soonest = all.iter().filter(|w| w.starts > on).map(|w| w.starts).min();
    let next = all.iter().filter(|w| Some(w.starts) == soonest).cloned().collect();
    Calendar {
        today: on,
        current,
        next,
        person_windows: vec![
            PersonWindow {
                key: WindowKey::Iep,
                span: Span::SevenMonthsAroundEligibilityMonth,
                citation: Citation::Iep,
                may: vec![May::EnrollWhenFirstEligible, May::AppointmentsWithScopeOfAppointment],
            },
            PersonWindow {
                key: WindowKey::NewEnrolleeOep,
                span: Span::EntitlementMonthThroughThirdMonth,
                citation: Citation::NewEnrolleeOep,
                may: vec![May::HelpWithOneChange, May::AnswerClientQuestions],
            },
        ],
        eligibility: Eligibility::BirthdayMonthOrMonthBeforeWhenBornOnThe1st,
        rules: RULES.to_vec(),
    }
}

fn month_of(day: NaiveDate) -> Option<YearMonth> {
    YearMonth::new(u16::try_from(day.year()).ok()?, u8::try_from(day.month()).ok()?)
}

/// The month Medicare eligibility starts for a birth date: the 65th birthday's month, or the month before
/// when the birthday is on the 1st. A 29 February birthday falls in February.
pub fn eligibility_month(birth: NaiveDate) -> Option<YearMonth> {
    let first = NaiveDate::from_ymd_opt(birth.year() + 65, birth.month(), 1)?;
    let month = if birth.day() == 1 { first.checked_sub_months(Months::new(1))? } else { first };
    month_of(month)
}

/// The first and last month of the Initial Enrollment Period for a birth date.
pub fn iep(birth: NaiveDate) -> Option<(YearMonth, YearMonth)> {
    let eligible = eligibility_month(birth)?;
    let first = NaiveDate::from_ymd_opt(eligible.year().into(), eligible.month().into(), 1)?;
    Some((
        month_of(first.checked_sub_months(Months::new(IEP_AROUND))?)?,
        month_of(first.checked_add_months(Months::new(IEP_AROUND))?)?,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

fn enrollment_calendar(ctx: &Ctx, input: Value) -> Result<Sent> {
    let (Some(NoArgs {}), Some(month)) = (args::<NoArgs>(input), month_of(ctx.today)) else {
        return refuse(Code::InvalidInput);
    };
    Ok(ctx.envelope(Outcome::Ok, Period::Month(month), Some(calendar(ctx.today))))
}

fn calendar_output() -> Value {
    let citations = [
        "42 CFR 422.62(a)(2)(iii)",
        "42 CFR 422.62(a)(3)(i)",
        "42 CFR 422.62(a)(3)(ii)",
        "42 CFR 422.2263(a)",
        "42 CFR 407.14(a)(1)",
        "42 CFR 422.2264(c)(3)(i)",
        "42 CFR 422.2264(a)",
        "cms_marketing_changes_cy2027",
    ];
    let may = s::one_of(&[
        "market_next_year_plans",
        "appointments_with_scope_of_appointment",
        "take_enrollments_for_next_year",
        "help_with_one_change",
        "answer_client_questions",
        "enroll_when_first_eligible",
    ]);
    let keys = s::one_of(&["next_year_marketing", "aep", "ma_oep", "new_enrollee_oep", "iep"]);
    let day = s::pattern("^[0-9]{4}-[0-9]{2}-[0-9]{2}$");
    let window = s::record(&[
        ("key", keys.clone()),
        ("plan_year", s::year()),
        ("starts", day.clone()),
        ("ends", day.clone()),
        ("citation", s::one_of(&citations)),
        ("may", s::array(may.clone(), 8)),
    ]);
    let person = s::record(&[
        ("key", keys),
        (
            "span",
            s::one_of(&["seven_months_around_eligibility_month", "entitlement_month_through_third_month"]),
        ),
        ("citation", s::one_of(&citations)),
        ("may", s::array(may, 8)),
    ]);
    let rule = s::record(&[
        (
            "rule",
            s::one_of(&[
                "scope_of_appointment_before_personal_marketing_appointment",
                "scope_of_appointment_in_writing_when_in_person",
                "scope_of_appointment_valid_12_months",
                "new_scope_of_appointment_for_products_not_listed",
                "no_48_hour_wait_from_october_1_2026",
                "no_next_year_marketing_before_october_1",
                "no_unsolicited_contact",
                "no_outreach_aimed_at_the_oep",
                "tpmo_disclaimer_before_discussing_benefits",
            ]),
        ),
        ("citation", s::one_of(&citations)),
    ]);
    s::envelope(s::record(&[
        ("today", day),
        ("current", s::array(window.clone(), 8)),
        ("next", s::array(window, 8)),
        ("person_windows", s::array(person, 8)),
        ("eligibility", s::one_of(&["birthday_month_or_month_before_when_born_on_the_1st"])),
        ("rules", s::array(rule, 16)),
    ]))
}

pub const ENROLLMENT_CALENDAR: Tool = Tool {
    name: "enrollment_calendar",
    phase: 0,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &[],
    input: || s::object(&[], &[]),
    output: calendar_output,
    run: enrollment_calendar,
};

// MARK: contact_gate

/// Why Nura helps contact someone (spec §11.1). A closed set: each caller maps its own purpose to one, and
/// `contact_gate` and `oep_guard` take nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Intent {
    Service,
    FollowUp,
    Outreach,
    PermissionCard,
    EventAttendeeFollowUp,
    DisenrollmentSurvey,
}

/// An exception the user records, kept with the task. It never overrides do-not-contact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    BeneficiaryRequested,
}

/// Why `contact_gate` refuses or holds a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Hold {
    DoNotContact,
    Denied,
    /// A refusal that isn't verified yet. It counts as one.
    Refused,
    /// Permission is recorded, for other channels.
    Channel,
    Unknown,
    Unverified,
    /// A former member is never contacted as service.
    FormerMember,
    /// A sales-event attendee with no call permission recorded.
    NoCallPermission,
}

/// What `contact_gate` decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Allowed,
    Blocked(Hold),
    /// The user checks first. Nothing is done for the person until then.
    Review(Hold),
}

/// What a recorded permission rests on, read from where the agent says it came from. A raffle slip or a
/// sign-in sheet alone isn't permission to call (42 CFR 422.2264(a)), and a permission with no source can't
/// show it is more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    Recorded,
    SignInSheet,
    Unknown,
}

impl Evidence {
    /// The kind of source the agent typed, such as "Phone call" or "Seminar sign-in sheet". The source is free
    /// text, so any sheet, sign-up, raffle, drawing or fishbowl counts as a sign-in sheet: a wrong guess sends
    /// the attendee to "Check before contacting", never to a call.
    pub fn of(source: Option<&str>) -> Evidence {
        const SHEETS: &[&str] = &["signin", "signup", "sheet", "raffle", "drawing", "fishbowl", "attendance"];
        let text = source.unwrap_or_default().trim().to_lowercase();
        let squeezed: String = text.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        if squeezed.is_empty() {
            Evidence::Unknown
        } else if SHEETS.iter().any(|s| squeezed.contains(s)) {
            Evidence::SignInSheet
        } else {
            Evidence::Recorded
        }
    }
}

/// One person's contact rules, as the vault holds them now.
#[derive(Debug, Clone, PartialEq)]
pub struct Contact {
    /// The columns `consent::decide` reads.
    consent: Row,
    client: bool,
    /// No longer a client, but was one.
    former: bool,
    evidence: Evidence,
    /// The day permission was recorded.
    pub permission_date: Option<NaiveDate>,
}

impl Contact {
    pub fn new(
        status: &str,
        was_client: bool,
        do_not_contact: bool,
        permission: &str,
        refused: bool,
        channels: &[Channel],
    ) -> Self {
        let mut consent = Row::new();
        consent.insert("do_not_contact".into(), i64::from(do_not_contact).into());
        consent.insert("permission_refused".into(), i64::from(refused).into());
        consent.insert("permission".into(), permission.into());
        let names = serde_json::to_string(channels).unwrap_or_else(|_| "[]".into());
        consent.insert("permission_channels".into(), names.into());
        let evidence = if permission == "granted" { Evidence::Recorded } else { Evidence::Unknown };
        Contact {
            consent,
            client: status == "client",
            former: status == "inactive" && was_client,
            evidence,
            permission_date: None,
        }
    }

    /// The same person, with where their permission came from and when.
    pub fn sourced(self, source: Option<&str>, date: Option<NaiveDate>) -> Self {
        Contact { evidence: Evidence::of(source), permission_date: date, ..self }
    }

    /// Their permission: `unknown`, `granted`, `denied` or `unverified`.
    pub fn permission(&self) -> &str {
        self.consent.get("permission").and_then(Value::as_str).unwrap_or("unknown")
    }

    /// A person's rules read live. `None` when they are in Trash or gone.
    pub fn read(db: &rusqlite::Connection, id: &str) -> Result<Option<Self>> {
        use rusqlite::types::Value as V;
        let p = project::CONTACTS;
        let found = p.read_where(db, &[("id", V::Text(id.to_owned()))])?;
        Ok(found.first().map(|row| Contact::of_row(row)))
    }

    /// One person's rules from a row of `project::CONTACTS`.
    pub fn of_row(row: &[rusqlite::types::Value]) -> Self {
        use rusqlite::types::Value as V;
        let p = project::CONTACTS;
        let text = |c: &str| match p.at(c).and_then(|i| row.get(i)) {
            Some(V::Text(t)) => t.clone(),
            _ => String::new(),
        };
        let flag = |c: &str| matches!(p.at(c).and_then(|i| row.get(i)), Some(V::Integer(n)) if *n != 0);
        let channels: Vec<Channel> = serde_json::from_str(&text("permission_channels")).unwrap_or_default();
        let source = text("permission_source");
        Contact::new(
            &text("status"),
            flag("was_client"),
            flag("do_not_contact"),
            &text("permission"),
            flag("permission_refused"),
            &channels,
        )
        .sourced(Some(&source), parse_date(&text("permission_date")))
    }
}

/// The one contact check (spec §11.1). It reads `consent::decide` and adds the rules for each intent.
pub fn contact_gate(
    person: &Contact,
    intent: Intent,
    channel: Option<Channel>,
    basis: Option<Basis>,
) -> Gate {
    let on = channel.unwrap_or(Channel::Call);
    let decided = consent::decide(&person.consent, on);
    // Never contact a person who is do-not-contact, denied or has an unverified refusal. A recorded basis
    // doesn't change that.
    match decided.why {
        Why::DoNotContact => return Gate::Blocked(Hold::DoNotContact),
        Why::RefusalUnverified => return Gate::Blocked(Hold::Refused),
        Why::Denied => return Gate::Blocked(Hold::Denied),
        _ => {}
    }
    if person.former && intent == Intent::Service {
        return Gate::Blocked(Hold::FormerMember);
    }
    if basis == Some(Basis::BeneficiaryRequested) {
        return Gate::Allowed;
    }
    let needs_allowed = || match decided.why {
        Why::Granted => Gate::Allowed,
        Why::ChannelNotAllowed => Gate::Blocked(Hold::Channel),
        Why::Unknown => Gate::Blocked(Hold::Unknown),
        Why::Unverified => Gate::Blocked(Hold::Unverified),
        _ => Gate::Blocked(Hold::Denied),
    };
    match intent {
        // Service contact by call or text to a client is plan business.
        Intent::Service
            if person.client && matches!(channel, None | Some(Channel::Call) | Some(Channel::Text)) =>
        {
            Gate::Allowed
        }
        // Its own rule, not `consent::mailing`: unknown and unverified permission don't stop the card.
        Intent::PermissionCard if channel == Some(Channel::Mail) => Gate::Allowed,
        // A call needs call permission recorded for the attendee. A sign-in sheet or a raffle slip alone, or
        // a permission whose source is unknown, goes to the user to check.
        Intent::EventAttendeeFollowUp
            if on == Channel::Call
                && (decided.why != Why::Granted || person.evidence != Evidence::Recorded) =>
        {
            Gate::Review(Hold::NoCallPermission)
        }
        Intent::FollowUp | Intent::Outreach if channel.is_none() => Gate::Blocked(Hold::Channel),
        _ => needs_allowed(),
    }
}

// MARK: oep_guard

/// The kind of coverage a policy is, for the OEP rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    /// Medicare Advantage, with or without drugs.
    Ma,
    Pdp,
    Other,
}

/// One of a person's policies, as `oep_guard` reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Coverage {
    pub line: Line,
    pub sale: Option<NaiveDate>,
    pub effective: Option<NaiveDate>,
    pub end: Option<NaiveDate>,
    /// Its status is ended or cancelled.
    pub ended: bool,
}

impl Coverage {
    /// A person's live policies.
    pub fn read(db: &rusqlite::Connection, customer: &str) -> Result<Vec<Self>> {
        use rusqlite::types::Value as V;
        let p = project::POLICIES;
        let found = p.read_where(db, &[("customer_id", V::Text(customer.to_owned()))])?;
        Ok(found
            .iter()
            .map(|row| {
                let text = |c: &str| match p.at(c).and_then(|i| row.get(i)) {
                    Some(V::Text(t)) => Some(t.clone()),
                    _ => None,
                };
                let day = |c: &str| text(c).as_deref().and_then(parse_date);
                let line = match category(&text("plan_type").unwrap_or_default(), None) {
                    super::wire::Cat::Ma | super::wire::Cat::Mapd => Line::Ma,
                    super::wire::Cat::Pdp => Line::Pdp,
                    _ => Line::Other,
                };
                Coverage {
                    line,
                    sale: day("sale_date"),
                    effective: day("effective_date"),
                    end: day("end_date"),
                    ended: matches!(text("status").as_deref(), Some("ended" | "cancelled")),
                }
            })
            .collect())
    }
}

/// Why `oep_guard` removes a person or asks the user to check first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OepWhy {
    /// An MA or PDP policy effective January 1 that was sold in the AEP, or has no sale date.
    AepSale,
    /// An MA policy that ended December 31: they may have switched in the AEP.
    AepSwitch,
    /// Inside the new-enrollee OEP, from the first MA policy's month as a stand-in.
    NewEnrollee,
    /// A policy that ended with no end date.
    EndUnknown,
    ConflictingDates,
}

/// What `oep_guard` decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Oep {
    Pass,
    Removed(OepWhy),
    /// Uncertain: the "Check before contacting" list. Nothing is done for the person.
    CheckFirst(OepWhy),
}

/// The OEP guard (spec §11.1(4)), run after `contact_gate` for the intended contact date. Service work and
/// a recorded `beneficiary_requested` basis pass. The sales plan passes `follow_up` for its retention
/// check-ins, so they are checked.
pub fn oep_guard(contact: NaiveDate, intent: Intent, basis: Option<Basis>, person: &[Coverage]) -> Oep {
    if intent == Intent::Service || basis == Some(Basis::BeneficiaryRequested) {
        return Oep::Pass;
    }
    let year = contact.year();
    let ma_or_pdp = |c: &&Coverage| matches!(c.line, Line::Ma | Line::Pdp);
    let mut uncertain = None;
    if contact.month() <= MA_OEP.1.0 {
        let new_year = NaiveDate::from_ymd_opt(year, 1, 1);
        let aep = (date(year - 1, AEP.0), date(year - 1, AEP.1));
        let december = NaiveDate::from_ymd_opt(year - 1, 12, 31);
        for c in person.iter().filter(ma_or_pdp) {
            if c.effective.is_some() && c.effective == new_year {
                match (c.sale, aep) {
                    (None, _) => return Oep::Removed(OepWhy::AepSale),
                    (Some(sold), (Some(from), Some(to))) if from.0 <= sold && sold <= to.0 => {
                        return Oep::Removed(OepWhy::AepSale);
                    }
                    (Some(sold), _) if c.effective.is_some_and(|e| sold > e) => {
                        uncertain = uncertain.or(Some(OepWhy::ConflictingDates));
                    }
                    _ => {}
                }
            }
            if c.line == Line::Ma && c.end.is_some() && c.end == december {
                return Oep::Removed(OepWhy::AepSwitch);
            }
            if c.ended && c.end.is_none() {
                uncertain = uncertain.or(Some(OepWhy::EndUnknown));
            }
            if let (Some(from), Some(to)) = (c.effective, c.end)
                && to < from
            {
                uncertain = uncertain.or(Some(OepWhy::ConflictingDates));
            }
        }
    }
    // The new-enrollee OEP: the first MA month through the end of the third month.
    let first = person.iter().filter(|c| c.line == Line::Ma).filter_map(|c| c.effective).min();
    if let Some(first) = first.and_then(|f| f.with_day(1)) {
        let last = first.checked_add_months(Months::new(3)).and_then(|d| d.pred_opt());
        if first <= contact && last.is_some_and(|last| contact <= last) {
            uncertain = uncertain.or(Some(OepWhy::NewEnrollee));
        }
    }
    uncertain.map_or(Oep::Pass, Oep::CheckFirst)
}

/// Whether text is about the OEP, such as "switch plans before March 31" (42 CFR 422.2263(b)(7)). Such text
/// is blocked in either window.
pub fn oep_themed(text: &str) -> bool {
    const PHRASES: &[&str] = &[
        "open enrollment period",
        "open enrollment",
        "switch plans",
        "switch your plan",
        "switch to another plan",
        "change plans",
        "change your plan",
        "march 31",
        "one-time change",
        "one time change",
    ];
    let lower = text.to_lowercase();
    let word = |w: &str| lower.split(|c: char| !c.is_ascii_alphanumeric()).any(|part| part == w);
    PHRASES.iter().any(|p| lower.contains(p)) || word("oep") || word("maoep")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn the_eligibility_month_for_a_1_march_birthday_is_february() {
        assert_eq!(eligibility_month(day(1962, 3, 1)), YearMonth::new(2027, 2));
        assert_eq!(eligibility_month(day(1962, 3, 2)), YearMonth::new(2027, 3));
        assert_eq!(eligibility_month(day(1962, 1, 1)), YearMonth::new(2026, 12));
        assert_eq!(eligibility_month(day(1960, 2, 29)), YearMonth::new(2025, 2));
        assert_eq!(
            iep(day(1962, 3, 1)),
            Some((YearMonth::new(2026, 11).unwrap(), YearMonth::new(2027, 5).unwrap()))
        );
    }

    #[test]
    fn the_calendar_on_5_december_2026_is_in_the_aep_with_the_ma_oep_next() {
        let cal = calendar(day(2026, 12, 5));
        let keys =
            |w: &[Window]| w.iter().map(|w| (w.key, w.plan_year.get(), w.citation)).collect::<Vec<_>>();
        assert_eq!(
            keys(&cal.current),
            [
                (WindowKey::NextYearMarketing, 2027, Citation::MarketingStart),
                (WindowKey::Aep, 2027, Citation::Aep)
            ]
        );
        assert_eq!(keys(&cal.next), [(WindowKey::MaOep, 2027, Citation::MaOep)]);
        assert_eq!((cal.next[0].starts, cal.next[0].ends), (Day(day(2027, 1, 1)), Day(day(2027, 3, 31))));
        let after = calendar(day(2026, 12, 8));
        assert_eq!(keys(&after.current), [(WindowKey::NextYearMarketing, 2027, Citation::MarketingStart)]);
        let summer = calendar(day(2027, 7, 1));
        assert!(summer.current.is_empty());
        assert_eq!(keys(&summer.next), [(WindowKey::NextYearMarketing, 2028, Citation::MarketingStart)]);
    }

    #[test]
    fn every_citation_has_a_link() {
        for rule in RULES {
            assert!(rule.citation.url().starts_with("https://"));
        }
    }

    fn who(
        status: &str,
        was_client: bool,
        dnc: bool,
        permission: &str,
        refused: bool,
        on: &[Channel],
    ) -> Contact {
        Contact::new(status, was_client, dnc, permission, refused, on)
    }

    #[test]
    fn contact_gate_follows_the_table_of_spec_11_1() {
        use Channel::*;
        let gate = |p: &Contact, intent, channel| contact_gate(p, intent, Some(channel), None);
        // A client with unknown permission passes a service call or text, and nothing else.
        let unknown = who("client", true, false, "unknown", false, &[]);
        assert_eq!(gate(&unknown, Intent::Service, Call), Gate::Allowed);
        assert_eq!(gate(&unknown, Intent::Service, Text), Gate::Allowed);
        assert_eq!(contact_gate(&unknown, Intent::Service, None, None), Gate::Allowed);
        assert_eq!(gate(&unknown, Intent::Service, Email), Gate::Blocked(Hold::Unknown));
        assert_eq!(gate(&unknown, Intent::FollowUp, Call), Gate::Blocked(Hold::Unknown));
        assert_eq!(gate(&unknown, Intent::Outreach, Call), Gate::Blocked(Hold::Unknown));
        assert_eq!(contact_gate(&unknown, Intent::Outreach, None, None), Gate::Blocked(Hold::Channel));
        // A client who refused, or denied, gets nothing, service included.
        let refused = who("client", true, false, "unknown", true, &[]);
        assert_eq!(gate(&refused, Intent::Service, Call), Gate::Blocked(Hold::Refused));
        let denied = who("client", true, false, "denied", false, &[]);
        assert_eq!(gate(&denied, Intent::Service, Call), Gate::Blocked(Hold::Denied));
        // Follow-up and outreach need Allowed on the channel.
        let calls = who("lead", false, false, "granted", false, &[Call]);
        assert_eq!(gate(&calls, Intent::Outreach, Call), Gate::Allowed);
        assert_eq!(gate(&calls, Intent::FollowUp, Email), Gate::Blocked(Hold::Channel));
        let unverified = who("lead", false, false, "unverified", false, &[]);
        assert_eq!(gate(&unverified, Intent::FollowUp, Call), Gate::Blocked(Hold::Unverified));
        // Service to someone who isn't a client is not plan business.
        assert_eq!(
            gate(&who("lead", false, false, "unknown", false, &[]), Intent::Service, Call),
            Gate::Blocked(Hold::Unknown)
        );
        // A former member is never routed as service, and needs Allowed on the channel.
        let former = who("inactive", true, false, "granted", false, &[Call]);
        assert_eq!(gate(&former, Intent::Service, Call), Gate::Blocked(Hold::FormerMember));
        assert_eq!(gate(&former, Intent::DisenrollmentSurvey, Call), Gate::Allowed);
        assert_eq!(gate(&former, Intent::DisenrollmentSurvey, Mail), Gate::Blocked(Hold::Channel));
        // A sales-event attendee with no call permission goes to Review.
        let attendee = who("prospect", false, false, "unknown", false, &[]);
        assert_eq!(
            gate(&attendee, Intent::EventAttendeeFollowUp, Call),
            Gate::Review(Hold::NoCallPermission)
        );
        assert_eq!(gate(&calls, Intent::EventAttendeeFollowUp, Call), Gate::Allowed);
        assert_eq!(gate(&attendee, Intent::EventAttendeeFollowUp, Email), Gate::Blocked(Hold::Unknown));
        // The permission card goes unless the person is do-not-contact or refused.
        assert_eq!(gate(&attendee, Intent::PermissionCard, Mail), Gate::Allowed);
        assert_eq!(gate(&unverified, Intent::PermissionCard, Mail), Gate::Allowed);
        assert_eq!(gate(&refused, Intent::PermissionCard, Mail), Gate::Blocked(Hold::Refused));
        // Do-not-contact always wins, and a recorded basis never overrides it.
        let dnc = who("client", true, true, "granted", false, &[Call, Mail]);
        for intent in [
            Intent::Service,
            Intent::FollowUp,
            Intent::Outreach,
            Intent::PermissionCard,
            Intent::EventAttendeeFollowUp,
            Intent::DisenrollmentSurvey,
        ] {
            for channel in [Call, Text, Email, Mail] {
                assert_eq!(gate(&dnc, intent, channel), Gate::Blocked(Hold::DoNotContact), "{intent:?}");
                let asked = contact_gate(&dnc, intent, Some(channel), Some(Basis::BeneficiaryRequested));
                assert_eq!(asked, Gate::Blocked(Hold::DoNotContact), "{intent:?}");
            }
        }
        // The basis lets contact the beneficiary asked for go ahead otherwise.
        let asked = contact_gate(&unknown, Intent::Outreach, Some(Call), Some(Basis::BeneficiaryRequested));
        assert_eq!(asked, Gate::Allowed);
        assert_eq!(
            contact_gate(&refused, Intent::Outreach, Some(Call), Some(Basis::BeneficiaryRequested)),
            Gate::Blocked(Hold::Refused)
        );
    }

    fn cover(
        line: Line,
        sale: Option<&str>,
        effective: Option<&str>,
        end: Option<&str>,
        ended: bool,
    ) -> Coverage {
        let d = |t: Option<&str>| t.and_then(parse_date);
        Coverage { line, sale: d(sale), effective: d(effective), end: d(end), ended }
    }

    #[test]
    fn oep_guard_removes_possible_aep_changes_from_january_to_march() {
        let feb = day(2027, 2, 10);
        let out = |p: &[Coverage]| oep_guard(feb, Intent::Outreach, None, p);
        let sold_in_aep = [cover(Line::Ma, Some("2026-11-20"), Some("2027-01-01"), None, false)];
        assert_eq!(out(&sold_in_aep), Oep::Removed(OepWhy::AepSale));
        let pdp = [cover(Line::Pdp, Some("2026-10-15"), Some("2027-01-01"), None, false)];
        assert_eq!(out(&pdp), Oep::Removed(OepWhy::AepSale));
        let no_sale = [cover(Line::Ma, None, Some("2027-01-01"), None, false)];
        assert_eq!(out(&no_sale), Oep::Removed(OepWhy::AepSale));
        let switched = [cover(Line::Ma, Some("2025-11-01"), Some("2026-01-01"), Some("2026-12-31"), true)];
        assert_eq!(out(&switched), Oep::Removed(OepWhy::AepSwitch));
        // A sale outside the AEP, a supplement and last year's plan don't count.
        let december = [
            cover(Line::Ma, Some("2026-12-20"), Some("2027-01-01"), None, false),
            cover(Line::Ma, Some("2019-05-01"), Some("2019-06-01"), Some("2019-12-31"), true),
        ];
        assert_eq!(out(&december), Oep::Pass);
        // With no earlier MA policy, January is the first MA month: a possible new enrollee.
        assert_eq!(out(&december[..1]), Oep::CheckFirst(OepWhy::NewEnrollee));
        let supplement = [cover(Line::Other, None, Some("2027-01-01"), Some("2026-12-31"), true)];
        assert_eq!(out(&supplement), Oep::Pass);
        let older = [cover(Line::Ma, Some("2025-11-20"), Some("2026-01-01"), None, false)];
        assert_eq!(out(&older), Oep::Pass);
        // Uncertain cases go to "Check before contacting".
        let no_end = [cover(Line::Ma, Some("2025-11-01"), Some("2026-01-01"), None, true)];
        assert_eq!(out(&no_end), Oep::CheckFirst(OepWhy::EndUnknown));
        let backwards = [cover(Line::Ma, Some("2027-02-01"), Some("2027-01-01"), None, false)];
        assert_eq!(out(&backwards), Oep::CheckFirst(OepWhy::ConflictingDates));
        // Outside January to March the same people pass; service and a recorded basis always pass.
        assert_eq!(oep_guard(day(2027, 4, 1), Intent::Outreach, None, &sold_in_aep), Oep::Pass);
        assert_eq!(oep_guard(feb, Intent::Service, None, &sold_in_aep), Oep::Pass);
        assert_eq!(
            oep_guard(feb, Intent::FollowUp, Some(Basis::BeneficiaryRequested), &sold_in_aep),
            Oep::Pass
        );
        assert_eq!(oep_guard(feb, Intent::FollowUp, None, &sold_in_aep), Oep::Removed(OepWhy::AepSale));
    }

    #[test]
    fn a_new_enrollee_is_checked_first_through_the_third_month() {
        let april = [cover(Line::Ma, Some("2027-03-02"), Some("2027-04-01"), None, false)];
        let on = |d| oep_guard(d, Intent::FollowUp, None, &april);
        assert_eq!(on(day(2027, 3, 31)), Oep::Pass);
        for d in [day(2027, 4, 1), day(2027, 5, 15), day(2027, 6, 30)] {
            assert_eq!(on(d), Oep::CheckFirst(OepWhy::NewEnrollee), "{d}");
        }
        assert_eq!(on(day(2027, 7, 1)), Oep::Pass);
        // The first MA policy sets the month, not a later one.
        let earlier = [april[0].clone(), cover(Line::Ma, None, Some("2020-06-01"), Some("2021-01-31"), true)];
        assert_eq!(oep_guard(day(2027, 5, 15), Intent::FollowUp, None, &earlier), Oep::Pass);
    }

    /// What a playbook did for one person, read from the sales plan's review sheet.
    #[derive(Debug, PartialEq)]
    enum Got {
        Task(Option<Channel>),
        LeftOut(&'static str),
        CheckFirst(&'static str),
        Nothing,
    }

    fn got(sheet: &crate::ai::plan::Sheet, p: crate::ai::wire::Playbook, id: &str) -> Got {
        use crate::ai::plan::tests::row_of;
        if let Some(row) = row_of(sheet, p, id) {
            return Got::Task(row.channel);
        }
        let of = |list: &[crate::ai::plan::SheetHeld]| {
            list.iter().find(|h| h.playbook == p && h.customer.as_deref() == Some(id)).map(|h| h.reason)
        };
        match (of(&sheet.check_first), of(&sheet.left_out)) {
            (Some(why), _) => Got::CheckFirst(why),
            (_, Some(why)) => Got::LeftOut(why),
            _ => Got::Nothing,
        }
    }

    /// The playbook rules of spec §11.1, each on a vault of its own, on Saturday 2026-12-05.
    #[test]
    fn the_sales_plans_playbooks_follow_the_contact_gate() {
        use crate::{
            ai::{
                plan::{
                    Why,
                    tests::{added, day, person, policy, sat, set, sheet_on, vault},
                },
                wire::Playbook::*,
            },
            records::{Batch, Row},
            row,
        };
        use Channel::*;
        type Setup = fn(&Batch);
        let new_lead_dnc: Setup = |b| {
            person(b, "x", "prospect", "granted", r#"["call"]"#);
            added(b, "x", day(2026, 12, 3));
            set(b, "x", row! { "do_not_contact" => 1 });
        };
        let turning_dnc: Setup = |b| {
            person(b, "x", "lead", "granted", r#"["call"]"#);
            set(b, "x", row! { "do_not_contact" => 1, "birth_date" => "1962-04-15" });
        };
        let attendee = |b: &Batch, source: Option<&str>, dnc: i64| {
            person(b, "x", "prospect", "granted", r#"["call"]"#);
            set(b, "x", row! { "do_not_contact" => dnc, "permission_source" => source });
            let e = b
                .create(
                    "event",
                    row! { "name" => "Synthetic Seminar", "kind" => "seminar", "date" => "2026-12-03" },
                )
                .unwrap();
            b.create(
                "event_attendee",
                row! { "event_id" => e, "customer_id" => "x", "name" => "Invented x" },
            )
            .unwrap();
        };
        let welcome = |b: &Batch, permission: &str, dnc: i64, refused: i64| {
            person(b, "x", "client", permission, "[]");
            set(b, "x", row! { "do_not_contact" => dnc, "permission_refused" => refused });
            b.create(
                "activity",
                row! { "type_id" => "at-call", "date" => "2026-11-20", "customer_id" => "x" },
            )
            .unwrap();
            policy(b, "x", "Medicare Advantage", "2026-12-01", Row::new());
        };
        let card = |b: &Batch, permission: &str, dnc: i64, refused: i64| {
            person(b, "x", "lead", permission, "[]");
            added(b, "x", day(2026, 12, 1));
            set(b, "x", row! { "do_not_contact" => dnc, "permission_refused" => refused });
        };
        let lapsed = |b: &Batch, given: &str| {
            person(b, "x", "inactive", "granted", r#"["call"]"#);
            set(b, "x", row! { "permission_date" => given });
            policy(
                b,
                "x",
                "Medicare Advantage",
                "2026-01-01",
                row! { "status" => "ended", "end_date" => "2026-11-30" },
            );
        };
        type Case = (&'static str, Box<dyn Fn(&Batch)>, crate::ai::wire::Playbook, Got);
        let cases: Vec<Case> = vec![
            (
                "a do-not-contact new lead",
                Box::new(new_lead_dnc),
                NewLeadFollowUp,
                Got::LeftOut(Why::DoNotContact.text()),
            ),
            (
                "a do-not-contact lead turning 65",
                Box::new(turning_dnc),
                Turning65,
                Got::LeftOut(Why::DoNotContact.text()),
            ),
            (
                "a do-not-contact attendee",
                Box::new(move |b| attendee(b, Some("Phone call"), 1)),
                EventFollowUp,
                Got::LeftOut(Why::DoNotContact.text()),
            ),
            (
                "a do-not-contact client's welcome",
                Box::new(move |b| welcome(b, "granted", 1, 0)),
                Welcome,
                Got::LeftOut(Why::DoNotContact.text()),
            ),
            (
                "plan business with unknown permission",
                Box::new(move |b| welcome(b, "unknown", 0, 0)),
                Welcome,
                Got::Task(Some(Call)),
            ),
            (
                "a client who refused",
                Box::new(move |b| welcome(b, "unknown", 0, 1)),
                Welcome,
                Got::LeftOut(Why::Denied.text()),
            ),
            (
                "a card with unknown permission",
                Box::new(move |b| card(b, "unknown", 0, 0)),
                NewLeadPermission,
                Got::Task(Some(Mail)),
            ),
            (
                "a card with unverified permission",
                Box::new(move |b| card(b, "unverified", 0, 0)),
                NewLeadPermission,
                Got::Task(Some(Mail)),
            ),
            (
                "no card after a refusal",
                Box::new(move |b| card(b, "unknown", 0, 1)),
                NewLeadPermission,
                Got::LeftOut(Why::Denied.text()),
            ),
            (
                "no card to do-not-contact",
                Box::new(move |b| card(b, "unknown", 1, 0)),
                NewLeadPermission,
                Got::LeftOut(Why::DoNotContact.text()),
            ),
            (
                "an attendee with call permission recorded",
                Box::new(move |b| attendee(b, Some("Phone call"), 0)),
                EventFollowUp,
                Got::Task(Some(Call)),
            ),
            (
                "an attendee from a sign-in sheet",
                Box::new(move |b| attendee(b, Some("Seminar sign-in sheet"), 0)),
                EventFollowUp,
                Got::CheckFirst(Why::NoCallPermission.text()),
            ),
            (
                "an attendee whose source is unknown",
                Box::new(move |b| attendee(b, None, 0)),
                EventFollowUp,
                Got::CheckFirst(Why::NoCallPermission.text()),
            ),
            (
                "a former member with permission before the end",
                Box::new(move |b| lapsed(b, "2026-11-01")),
                LapseFollowUp,
                Got::LeftOut(Why::Channel.text()),
            ),
            (
                "a former member with permission after the end",
                Box::new(move |b| lapsed(b, "2026-12-01")),
                LapseFollowUp,
                Got::Task(Some(Call)),
            ),
        ];
        for (name, setup, playbook, want) in cases {
            let db = vault(|b| setup(b));
            let sheet = sheet_on(&db, sat());
            assert_eq!(got(&sheet, playbook, "x"), want, "{name}");
            // The permission card is never a call or a text, and nothing reaches a do-not-contact person.
            for row in sheet.rows.iter().filter(|r| r.customer.as_deref() == Some("x")) {
                if row.playbook == NewLeadPermission {
                    assert_eq!(row.channel, Some(Mail), "{name}");
                }
                if name.contains("do-not-contact") {
                    panic!("{name}: {row:?}");
                }
            }
        }
        // A former member is never routed as service.
        let former = Contact::new("inactive", true, false, "granted", false, &[Call]);
        assert_eq!(
            contact_gate(&former, Intent::Service, Some(Call), None),
            Gate::Blocked(Hold::FormerMember)
        );
    }

    #[test]
    fn a_beneficiary_requested_basis_is_kept_with_the_task_and_never_beats_do_not_contact() {
        use std::collections::BTreeSet;

        use crate::{
            ai::{
                plan::{
                    ASKED_NOTE, Spec, Why, apply, sheet,
                    tests::{added, day, person, sat, set, vault},
                },
                wire::Playbook,
            },
            row,
        };
        let mut db = vault(|b| {
            for id in ["u", "d"] {
                person(b, id, "prospect", "unknown", "[]");
                added(b, id, day(2026, 12, 3));
            }
            set(b, "d", row! { "do_not_contact" => 1 });
        });
        let none = BTreeSet::new();
        let first = sheet(&db, sat(), &Spec::default(), &none).unwrap();
        let held = |s: &crate::ai::plan::Sheet, id: &str| {
            s.left_out
                .iter()
                .find(|h| h.playbook == Playbook::NewLeadFollowUp && h.customer.as_deref() == Some(id))
                .cloned()
        };
        let u = held(&first, "u").unwrap();
        assert_eq!((u.reason, u.can_ask), (Why::Unknown.text(), true));
        let d = held(&first, "d").unwrap();
        assert_eq!((d.reason, d.can_ask), (Why::DoNotContact.text(), false));
        let asked: BTreeSet<String> = [u.key.clone(), d.key.clone()].into();
        let second = sheet(&db, sat(), &Spec::default(), &asked).unwrap();
        assert!(second.rows.iter().any(|r| r.key == u.key));
        assert_eq!(held(&second, "d").unwrap().reason, Why::DoNotContact.text());
        let applied =
            apply(&mut db, sat(), &Spec::default(), &[u.key.clone(), d.key.clone()], &asked).unwrap();
        assert_eq!(applied.created, 1);
        assert_eq!(applied.left_out, [(d.key.clone(), Why::DoNotContact)]);
        let task = crate::records::image(&db, "task", &u.key).unwrap();
        assert!(task["notes"].as_str().unwrap().ends_with(ASKED_NOTE), "{task:?}");
    }

    #[test]
    fn a_sheet_raffle_or_drawing_is_never_call_permission() {
        for source in [
            "Seminar sign-in sheet",
            "Sign up sheet at the library",
            "SIGNUP",
            "Attendance sheet",
            "Raffle slip",
            "Prize drawing",
            "Fishbowl card",
        ] {
            assert_eq!(Evidence::of(Some(source)), Evidence::SignInSheet, "{source}");
        }
        for source in [None, Some(""), Some("  "), Some("--")] {
            assert_eq!(Evidence::of(source), Evidence::Unknown, "{source:?}");
        }
        for source in ["Phone call", "Web form", "Signed card", "Business reply card"] {
            assert_eq!(Evidence::of(Some(source)), Evidence::Recorded, "{source}");
        }
    }

    #[test]
    fn oep_themed_text_is_found() {
        for text in [
            "Switch plans before March 31",
            "Your OEP choice",
            "Use the Open Enrollment Period",
            "change your plan",
        ] {
            assert!(oep_themed(text), "{text}");
        }
        for text in ["Check in about the new card", "Annual review", "People", "Shoe sale"] {
            assert!(!oep_themed(text), "{text}");
        }
    }
}
