//! The enrollment calendar and the rules Nura reminds the agent of (spec §11.3), each with its citation.
//! `oep_guard` (ticket 15) reads the calendar here.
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
    tools::{Code, Ctx, Mcp, Tool, args, refuse, schema as s},
    wire::{Outcome, Period, Year, YearMonth, wire_types},
};
use crate::error::Result;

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
}
