//! The draft lint (spec §11.2). It runs on every draft Rust fills in on the device, before the agent sees
//! the review sheet. A block stops the draft until it is fixed and quotes the words that caused it. A flag
//! is a note the agent can dismiss. The lint is plain text in and findings out: it reads nothing, so the
//! renderer outside `src/ai/` hands it each draft and what it knows about the person.
//!
//! The rules, the TPMO disclaimer and the other fixed lines are kept per contract year in `VERSIONS`, each
//! rule with its citation. Citations, checked against the regulation text on 2026-12-06:
//! - "free" for a $0 premium, endorsement claims, plan names without the plan type, Star Ratings and the
//!   low-performing notice, benefits without the carrier's name, next year's plans before October 1 and
//!   OEP-themed text: 42 CFR 422.2263.
//! - 1-800-MEDICARE with its hours and TTY: 42 CFR 422.2262(c)(1)(iii).
//! - The opt-out in every email and no unsolicited requests for personal details: 42 CFR 422.2264.
//! - The TPMO disclaimer: 42 CFR 422.2267(e)(41).
//! - The marketing label: 42 CFR 422.2274(c)(7).

use std::sync::LazyLock;

use chrono::{Datelike, NaiveDate};
use regex::Regex;
use serde::{Deserialize, Serialize};

use super::compliance::{Intent, MARKETING_START, oep_themed};
use crate::records::consent;

pub const ECFR_422_2267: &str =
    "https://www.ecfr.gov/current/title-42/chapter-IV/subchapter-B/part-422/subpart-V/section-422.2267";

/// How the draft reaches the person. Nura never sends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    Email,
    Letter,
    /// A checklist for a call the agent makes, never a script.
    CallPrep,
}

impl Channel {
    /// The channel `contact_gate` checks: a letter goes by mail.
    pub fn contact(self) -> consent::Channel {
        match self {
            Channel::Email => consent::Channel::Email,
            Channel::Letter => consent::Channel::Mail,
            Channel::CallPrep => consent::Channel::Call,
        }
    }
}

/// What the draft is for (spec §7.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    Educational,
    EventInviteEducational,
    EventInviteMarketing,
    PlanInformation,
    Service,
    FollowUp,
}

impl Purpose {
    /// The intent `contact_gate` and `oep_guard` get, from the table in spec §11.1.
    pub fn intent(self) -> Intent {
        match self {
            Purpose::Educational | Purpose::EventInviteEducational | Purpose::EventInviteMarketing => {
                Intent::Outreach
            }
            Purpose::PlanInformation | Purpose::FollowUp => Intent::FollowUp,
            Purpose::Service => Intent::Service,
        }
    }

    pub fn educational(self) -> bool {
        matches!(self, Purpose::Educational | Purpose::EventInviteEducational)
    }

    /// Purposes that are marketing whatever the draft says.
    pub fn marketing(self) -> bool {
        matches!(self, Purpose::PlanInformation | Purpose::EventInviteMarketing)
    }
}

/// The placeholders a template may hold. `{compared_plans}` is the fixed table of a stored plan comparison,
/// valid only for `plan_information` to that comparison's client (spec §7.4).
pub const PLACEHOLDERS: &[&str] = &[
    "first_name",
    "last_name",
    "plan_name",
    "carrier",
    "county",
    "agent_name",
    "agent_phone",
    "agent_email",
    "agent_website",
    "compared_plans",
];

/// Whether a template asks for a comparison's table.
pub fn uses_compared_plans(template: &str) -> bool {
    template.contains("{compared_plans}")
}

static BRACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([^{}]*)\}").unwrap());

/// Whether a template's braces are all known placeholders, with no stray brace or token character.
pub fn template_ok(template: &str) -> bool {
    if template.trim().is_empty() || template.contains(['⟦', '⟧']) {
        return false;
    }
    let rest = BRACES.replace_all(template, "");
    !rest.contains(['{', '}'])
        && BRACES.captures_iter(template).all(|c| PLACEHOLDERS.contains(&c.get(1).map_or("", |m| m.as_str())))
}

/// A lint rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    FreeCost,
    Endorsement,
    PlanWithoutType,
    StarRating,
    LowPerforming,
    NoCarrier,
    MedicareLine,
    Link,
    Phone,
    SensitiveRequest,
    NextYear,
    EducationalPlanContent,
    EducationalNotSaid,
    NoOptOut,
    OepThemed,
    /// A placeholder with no value for this person.
    Unfilled,
    Superlative,
    Inducement,
    CrossSell,
    Comparison,
}

impl Rule {
    pub fn block(self) -> bool {
        !matches!(self, Rule::Superlative | Rule::Inducement | Rule::CrossSell | Rule::Comparison)
    }

    /// What the review sheet says about it.
    pub fn note(self) -> &'static str {
        match self {
            Rule::FreeCost => "Don't call a plan or its premium free.",
            Rule::Endorsement => "Don't say CMS, Medicare or the government recommends or approves anything.",
            Rule::PlanWithoutType => "Give the plan type with the plan name, such as HMO or PPO.",
            Rule::StarRating => {
                "A Star Rating needs the overall rating, \"out of 5 stars\" and the contract year in the same sentence."
            }
            Rule::LowPerforming => "This plan is low-performing. Add CMS's low-performing notice.",
            Rule::NoCarrier => "Benefits, premiums and costs need the carrier's name.",
            Rule::MedicareLine => {
                "1-800-MEDICARE needs \"available 24 hours a day, 7 days a week\" and TTY 1-877-486-2048."
            }
            Rule::Link => "Only medicare.gov and your own website and email can be in a draft.",
            Rule::Phone => "Only your phone, 1-800-MEDICARE and its TTY number can be in a draft.",
            Rule::SensitiveRequest => {
                "Never ask for a Medicare number, Social Security number, bank or card details, or a password."
            }
            Rule::NextYear => {
                "Next year's premiums, benefits and ratings can't be marketed before October 1."
            }
            Rule::EducationalPlanContent => {
                "An educational draft can't name plans, premiums, benefits or ratings, compare plans or ask people to enroll."
            }
            Rule::EducationalNotSaid => "Say that the event is educational.",
            Rule::NoOptOut => "An email needs a line that lets people opt out.",
            Rule::OepThemed => "Don't market the Medicare Advantage open enrollment period.",
            Rule::Unfilled => "Nura has no value for this placeholder for this person.",
            Rule::Superlative => "Words like best, lowest or #1 need a source.",
            Rule::Inducement => {
                "Testimonials, gifts, cash and meals have limits. Check the rules before using this."
            }
            Rule::CrossSell => "Don't mention annuities or life insurance in Medicare Advantage marketing.",
            Rule::Comparison => "Plan comparisons have their own rules. Check them before using this.",
        }
    }

    pub fn citation(self) -> &'static str {
        match self {
            Rule::FreeCost => "42 CFR 422.2263(b)(4)",
            Rule::Endorsement => "42 CFR 422.2263(b)(3)",
            Rule::PlanWithoutType => "42 CFR 422.2267(e)(1)",
            Rule::StarRating | Rule::LowPerforming => "42 CFR 422.2263(c)",
            Rule::NoCarrier => "42 CFR 422.2263(b)(9)",
            Rule::MedicareLine => "42 CFR 422.2262(c)(1)(iii)",
            Rule::Link | Rule::Phone | Rule::SensitiveRequest => "42 CFR 422.2264(a)",
            Rule::NextYear => "42 CFR 422.2263(a)",
            Rule::EducationalPlanContent | Rule::EducationalNotSaid => "42 CFR 422.2264(c)(1)",
            Rule::NoOptOut => "42 CFR 422.2264(a)(1)",
            Rule::OepThemed => "42 CFR 422.2263(b)(7)",
            Rule::Unfilled => "spec §7.4",
            Rule::Superlative => "42 CFR 422.2263(b)(5)",
            Rule::Inducement => "42 CFR 422.2263(b)(8)",
            Rule::CrossSell => "42 CFR 422.2274(g)(1)",
            Rule::Comparison => "42 CFR 422.2263(b)(5)",
        }
    }
}

/// One finding: the rule and the words that caused it, when it is about some words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub rule: Rule,
    pub quote: Option<String>,
    pub note: &'static str,
    pub citation: &'static str,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Lint {
    pub blocks: Vec<Finding>,
    pub flags: Vec<Finding>,
}

impl Lint {
    pub fn blocked(&self) -> bool {
        !self.blocks.is_empty()
    }

    pub fn has(&self, rule: Rule) -> bool {
        self.blocks.iter().chain(&self.flags).any(|f| f.rule == rule)
    }
}

/// What the lint knows about the draft and the person. Names and numbers stay on the device.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub agent_phone: Option<String>,
    pub agent_email: Option<String>,
    pub agent_website: Option<String>,
    /// Plan names the draft may hold: the person's plans.
    pub plans: Vec<String>,
    /// Those of them CMS flags low-performing.
    pub low_performing: Vec<String>,
    /// The carriers' names the person's plans are with.
    pub carriers: Vec<String>,
}

// MARK: versions

/// The rules and fixed lines for one contract year.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
    pub contract_year: u16,
    pub rules: &'static [Rule],
    /// 42 CFR 422.2267(e)(41), with `{organizations}` and `{plans}`.
    pub tpmo: &'static str,
    /// The same paragraph's wording when the agent represents every organization in the area.
    pub tpmo_all: &'static str,
    pub tpmo_source: &'static str,
    pub opt_out: &'static str,
    pub marketing_label: &'static str,
    pub call_prep: &'static [&'static str],
}

const ALL_RULES: &[Rule] = &[
    Rule::FreeCost,
    Rule::Endorsement,
    Rule::PlanWithoutType,
    Rule::StarRating,
    Rule::LowPerforming,
    Rule::NoCarrier,
    Rule::MedicareLine,
    Rule::Link,
    Rule::Phone,
    Rule::SensitiveRequest,
    Rule::NextYear,
    Rule::EducationalPlanContent,
    Rule::EducationalNotSaid,
    Rule::NoOptOut,
    Rule::OepThemed,
    Rule::Unfilled,
    Rule::Superlative,
    Rule::Inducement,
    Rule::CrossSell,
    Rule::Comparison,
];

pub const VERSIONS: &[Version] = &[Version {
    contract_year: 2027,
    rules: ALL_RULES,
    tpmo: "We do not offer every plan available in your area. Currently we represent {organizations} \
           organizations which offer {plans} products in your area. Please contact Medicare.gov or \
           1-800-MEDICARE to get information on all of your options.",
    tpmo_all: "Currently we represent {organizations} organizations which offer {plans} products in your \
               area. You can always contact Medicare.gov or 1-800-MEDICARE for help with plan choices.",
    tpmo_source: ECFR_422_2267,
    opt_out: "Reply to let me know if you'd rather not get these emails.",
    marketing_label: "This is marketing material. It needs carrier review and filing before you use it.",
    call_prep: &[
        "Read the TPMO disclaimer before discussing any benefits.",
        "Sales and marketing calls must be recorded and kept 6 years, the first 3 as audio.",
    ],
}];

/// The contract year marketing is for on a day: next year's from October 1.
pub fn contract_year(today: NaiveDate) -> i32 {
    if (today.month(), today.day()) >= MARKETING_START { today.year() + 1 } else { today.year() }
}

/// The version for a day: the newest one not after its contract year, or the oldest there is.
pub fn version(today: NaiveDate) -> &'static Version {
    let year = contract_year(today);
    VERSIONS.iter().rev().find(|v| i32::from(v.contract_year) <= year).unwrap_or(&VERSIONS[0])
}

/// The agent's representation in one county (`ai_tpmo_count`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tpmo {
    pub organizations: i64,
    pub plans: i64,
    pub represents_all: bool,
}

/// The TPMO disclaimer for a county's counts. None when the agent represents one organization.
pub fn disclaimer(v: &Version, count: Tpmo) -> Option<String> {
    if count.organizations <= 1 {
        return None;
    }
    let text = if count.represents_all { v.tpmo_all } else { v.tpmo };
    Some(
        text.replace("{organizations}", &count.organizations.to_string())
            .replace("{plans}", &count.plans.to_string()),
    )
}

// MARK: the rules

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap()
}

static WORD: LazyLock<Regex> = LazyLock::new(|| re(r"[A-Za-z0-9$#']+"));
static FREE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\bfree\b"));
static COST_WORD: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)^(premiums?|costs?|prices?|pay|paying|copays?|copayments?|deductibles?|charges?|fees?|plans?|coverage|\$0)$",
    )
});
static ENDORSE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(cms|medicare|the government|government|social security)\s+(recommends?|recommended|endorses?|endorsed|approves?|approved|backs|supports)\b|\b(recommended|endorsed|approved|backed)\s+by\s+(cms|medicare|the (federal )?government|social security)\b",
    )
});
static PLAN_TYPE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(hmo|ppo|pffs|msa|snp|d-snp|c-snp|i-snp|pdp|mapd|ma-pd|medicare advantage|prescription drug plan|medicare supplement|medigap|cost plan)\b",
    )
});
static STAR: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\bstar ratings?\b|\bstars?\b"));
static OUT_OF_5: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b\d(\.\d)?\s+out of 5 stars\b"));
static OVERALL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\boverall\b"));
static YEAR: LazyLock<Regex> = LazyLock::new(|| re(r"\b20\d\d\b"));
static LOW_NOTICE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\blow[- ]performing\b"));
static BENEFIT: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(premiums?|copays?|copayments?|coinsurance|deductibles?|out-of-pocket|moop|benefits?|cost[- ]sharing|dental|vision|hearing aids?|drug coverage)\b|\$\s?\d",
    )
});
static MEDICARE_LINE: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\b1[-. ]?800[-. ]?medicare\b|\b1[-. ]?800[-. ]?633[-. ]?4227\b"));
static HOURS: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)24 hours a day,? 7 days a week"));
static TTY: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\btty\b[^0-9]{0,12}1[-. ]?877[-. ]?486[-. ]?2048\b"));
static EMAIL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b[a-z0-9._%+-]+@[a-z0-9-]+(\.[a-z0-9-]+)+\b"));
static URL: LazyLock<Regex> = LazyLock::new(|| re(r#"(?i)\bhttps?://[^\s<>"]+|\bwww\.[^\s<>"]+"#));
/// A bare domain with any top-level domain of letters, such as `plans.xyz`. Single letters after a dot,
/// as in "e.g." or "a.m.", are not one.
static DOMAIN: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b[a-z0-9-]+(\.[a-z0-9-]+)*\.[a-z]{2,24}\b"));
/// A phone number: ten digits with or without a leading 1, seven digits with a separator, or a toll-free
/// number spelled in letters such as 1-800-MEDICARE.
static PHONE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?:\+?\b1[-. ]?)?(?:\(\d{3}\)\s?|\b\d{3}[-. ]?)\d{3}[-. ]?\d{4}\b|\b\d{3}[-. ]\d{4}\b|(?i)\b1[-. ]?8\d\d[-. ]?[a-z]{4,10}\b",
    )
});
static SENSITIVE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(medicare (card )?(number|id|#)|mbi|medicare beneficiary identifier|ssn|social security (card )?(number|#)|bank (account|routing|details|information|info)|routing number|account number|(credit|debit) card|card (number|details)|passwords?|passcode|pin)\b",
    )
});
static NEXT_WORDS: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\bnext year'?s?\b|\bupcoming (plan )?year\b|\bnew plan year\b"));
static CONTENT: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\b(premiums?|benefits?|ratings?|stars?|copays?|costs?|deductibles?|moop|coverage)\b|\$\s?\d")
});
static ENROLL: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\benroll (now|today|in)\b|\bcall (me )?to enroll\b|\bsign up for (a|the|this|our|your) plan\b|\bapply (now|today)\b|\bjoin (a|the|this|our) plan\b",
    )
});
static EDUCATIONAL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\beducational\b"));
static OPT_OUT: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)rather not get these emails|\bunsubscribe\b|\bopt[- ]out\b|\bstop (getting|receiving) (these )?emails\b",
    )
});
static SUPERLATIVE: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\b(best|lowest|cheapest|greatest|number one|top-rated)\b|#1\b"));
static INDUCEMENT: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(testimonials?|gifts?|gift cards?|cash|prizes?|raffles?|meals?|lunch|dinner|breakfast|refreshments|snacks)\b",
    )
});
static CROSS_SELL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(annuit(y|ies)|life insurance)\b"));
static COMPARE: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\b(compare|compared|comparing|comparison|versus|vs|better than|cheaper than)\b")
});

/// The sentences of a text, as byte ranges: they end at `!`, `?`, a new line, or a `.` before a space.
fn sentences(text: &str) -> Vec<(usize, usize)> {
    let mut out = vec![];
    let mut start = 0;
    let bytes = text.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        let end = match b {
            b'!' | b'?' | b'\n' => true,
            b'.' => bytes.get(i + 1).is_none_or(|n| n.is_ascii_whitespace()),
            _ => false,
        };
        if end {
            out.push((start, i + 1));
            start = i + 1;
        }
    }
    if start < text.len() {
        out.push((start, text.len()));
    }
    out
}

fn sentence_at(text: &str, at: usize) -> &str {
    sentences(text).into_iter().find(|(s, e)| *s <= at && at < *e).map_or(text, |(s, e)| &text[s..e])
}

/// Digits of a phone number, without a leading 1.
fn digits(text: &str) -> String {
    let all: String = text.chars().filter(char::is_ascii_digit).collect();
    match all.strip_prefix('1') {
        Some(rest) if all.len() == 11 => rest.to_owned(),
        _ => all,
    }
}

/// A link's host, lowercased, without `www.`.
pub fn host(text: &str) -> String {
    let lower = text.trim().to_ascii_lowercase();
    let rest = lower.split_once("://").map_or(lower.as_str(), |(_, r)| r);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let host = rest.split(['/', ':', '?', '#']).next().unwrap_or_default();
    host.trim_end_matches(['.', ',', ')', ';']).to_owned()
}

fn find_name(text: &str, name: &str) -> Vec<(usize, usize)> {
    if name.trim().len() < 3 {
        return vec![];
    }
    let pattern = format!(r"(?i)\b{}\b", regex::escape(name.trim()));
    Regex::new(&pattern)
        .map(|r| r.find_iter(text).map(|m| (m.start(), m.end())).collect())
        .unwrap_or_default()
}

struct Out<'v> {
    rules: &'v [Rule],
    lint: Lint,
}

impl Out<'_> {
    fn add(&mut self, rule: Rule, quote: Option<&str>) {
        if !self.rules.contains(&rule) {
            return;
        }
        let found = Finding {
            rule,
            quote: quote.map(|q| q.trim().to_owned()),
            note: rule.note(),
            citation: rule.citation(),
        };
        let list = if rule.block() { &mut self.lint.blocks } else { &mut self.lint.flags };
        if !list.contains(&found) {
            list.push(found);
        }
    }
}

/// Whether a plan's name already says its type, such as "Sunrise Gold HMO".
pub fn has_plan_type(name: &str) -> bool {
    PLAN_TYPE.is_match(name)
}

/// Whether a draft names plan benefits, premiums, cost sharing or Star Ratings, which makes it marketing.
pub fn names_plan_content(text: &str) -> bool {
    BENEFIT.is_match(text) || STAR.is_match(text)
}

/// The marketing label, when the draft needs it.
pub fn marketing(v: &Version, purpose: Purpose, text: &str) -> Option<&'static str> {
    (purpose.marketing() || names_plan_content(text)).then_some(v.marketing_label)
}

/// Lints one filled-in draft: the text the person would get, less the fixed disclaimer.
pub fn lint(text: &str, channel: Channel, purpose: Purpose, today: NaiveDate, facts: &Facts) -> Lint {
    let v = version(today);
    let mut out = Out { rules: v.rules, lint: Lint::default() };
    let words: Vec<(usize, usize)> = WORD.find_iter(text).map(|m| (m.start(), m.end())).collect();

    // "free" within four words of a premium or cost word.
    for (i, (s, e)) in words.iter().enumerate() {
        if !FREE.is_match(&text[*s..*e]) {
            continue;
        }
        let near = words[i.saturating_sub(4)..(i + 5).min(words.len())].iter();
        if near.into_iter().any(|(a, b)| COST_WORD.is_match(&text[*a..*b])) {
            out.add(Rule::FreeCost, Some(&text[*s..*e]));
        }
    }
    for m in ENDORSE.find_iter(text) {
        out.add(Rule::Endorsement, Some(m.as_str()));
    }
    // Each known plan name with its type in the name or within the next few words.
    for name in &facts.plans {
        for (s, e) in find_name(text, name) {
            let after = text[e..].char_indices().nth(30).map_or(text.len(), |(i, _)| e + i);
            if !PLAN_TYPE.is_match(&text[s..after]) {
                out.add(Rule::PlanWithoutType, Some(&text[s..e]));
            }
        }
    }
    for m in STAR.find_iter(text) {
        let sentence = sentence_at(text, m.start());
        if !(OUT_OF_5.is_match(sentence) && OVERALL.is_match(sentence) && YEAR.is_match(sentence)) {
            out.add(Rule::StarRating, Some(m.as_str()));
        }
    }
    if !LOW_NOTICE.is_match(text) {
        for name in &facts.low_performing {
            if let Some((s, e)) = find_name(text, name).first() {
                out.add(Rule::LowPerforming, Some(&text[*s..*e]));
            }
        }
    }
    if let Some(m) = BENEFIT.find(text) {
        let named = facts.carriers.iter().any(|c| !find_name(text, c).is_empty());
        if !named {
            out.add(Rule::NoCarrier, Some(m.as_str()));
        }
    }
    if let Some(m) = MEDICARE_LINE.find(text)
        && !(HOURS.is_match(text) && TTY.is_match(text))
    {
        out.add(Rule::MedicareLine, Some(m.as_str()));
    }
    // Links and emails: medicare.gov and the agent's own.
    let own_site = facts.agent_website.as_deref().map(host).filter(|h| !h.is_empty());
    let own_email = facts.agent_email.as_deref().map(|e| e.trim().to_ascii_lowercase());
    let mut taken: Vec<(usize, usize)> = vec![];
    let allowed_host =
        |h: &str| h == "medicare.gov" || h.ends_with(".medicare.gov") || own_site.as_deref() == Some(h);
    for m in EMAIL.find_iter(text) {
        taken.push((m.start(), m.end()));
        if own_email.as_deref() != Some(m.as_str().to_ascii_lowercase().as_str()) {
            out.add(Rule::Link, Some(m.as_str()));
        }
    }
    for m in URL.find_iter(text).chain(DOMAIN.find_iter(text)) {
        if taken.iter().any(|(s, e)| m.start() < *e && *s < m.end()) {
            continue;
        }
        taken.push((m.start(), m.end()));
        if !allowed_host(&host(m.as_str())) {
            out.add(Rule::Link, Some(m.as_str()));
        }
    }
    // Phone numbers: the agent's, 1-800-MEDICARE and its TTY.
    let own_phone = facts.agent_phone.as_deref().map(digits).filter(|d| d.len() >= 7);
    for m in PHONE.find_iter(text) {
        let found = m.as_str();
        let lower = found.to_ascii_lowercase();
        let letters: String = lower.chars().rev().take_while(char::is_ascii_alphabetic).collect();
        let d = digits(found);
        // A seven-digit number is the agent's when it is the end of theirs.
        let own = own_phone.as_deref().is_some_and(|own| own == d || (d.len() == 7 && own.ends_with(&d)));
        let ok = letters == "eracidem" || d == "8006334227" || d == "8774862048" || own;
        if !ok {
            out.add(Rule::Phone, Some(found));
        }
    }
    for m in SENSITIVE.find_iter(text) {
        out.add(Rule::SensitiveRequest, Some(m.as_str()));
    }
    // Next year's plans before October 1.
    if (today.month(), today.day()) < MARKETING_START {
        let next = (today.year() + 1).to_string();
        let year = Regex::new(&format!(r"\b{next}\b")).ok();
        let hits = NEXT_WORDS.find_iter(text).chain(year.iter().flat_map(|r| r.find_iter(text)));
        for m in hits {
            if CONTENT.is_match(sentence_at(text, m.start())) {
                out.add(Rule::NextYear, Some(m.as_str()));
            }
        }
    }
    if purpose.educational() {
        for name in &facts.plans {
            if let Some((s, e)) = find_name(text, name).first() {
                out.add(Rule::EducationalPlanContent, Some(&text[*s..*e]));
            }
        }
        for m in BENEFIT.find_iter(text).chain(STAR.find_iter(text)).chain(COMPARE.find_iter(text)) {
            out.add(Rule::EducationalPlanContent, Some(m.as_str()));
        }
        for m in ENROLL.find_iter(text) {
            out.add(Rule::EducationalPlanContent, Some(m.as_str()));
        }
        if purpose == Purpose::EventInviteEducational && !EDUCATIONAL.is_match(text) {
            out.add(Rule::EducationalNotSaid, None);
        }
    } else {
        for m in COMPARE.find_iter(text) {
            out.add(Rule::Comparison, Some(m.as_str()));
        }
    }
    if channel == Channel::Email && !OPT_OUT.is_match(text) {
        out.add(Rule::NoOptOut, None);
    }
    if purpose != Purpose::Service && oep_themed(text) {
        out.add(Rule::OepThemed, None);
    }
    for c in BRACES.captures_iter(text) {
        if PLACEHOLDERS.contains(&c.get(1).map_or("", |m| m.as_str())) {
            out.add(Rule::Unfilled, c.get(0).map(|m| m.as_str()));
        }
    }
    for m in SUPERLATIVE.find_iter(text) {
        out.add(Rule::Superlative, Some(m.as_str()));
    }
    for m in INDUCEMENT.find_iter(text) {
        out.add(Rule::Inducement, Some(m.as_str()));
    }
    for m in CROSS_SELL.find_iter(text) {
        out.add(Rule::CrossSell, Some(m.as_str()));
    }
    out.lint
}

#[cfg(test)]
mod tests;
