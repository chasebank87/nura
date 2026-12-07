//! The lint's rules as a table: each block and flag with a sentence that trips it and one that doesn't.
//! The clock is fixed, and every name, number and address is invented.

use super::*;

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

fn facts() -> Facts {
    Facts {
        agent_phone: Some("513-555-0142".into()),
        agent_email: Some("agent@example-agency.com".into()),
        agent_website: Some("https://www.example-agency.com/medicare".into()),
        plans: vec!["Sunrise Gold".into()],
        low_performing: vec![],
        carriers: vec!["Example Health".into()],
    }
}

struct Case {
    rule: Rule,
    fails: &'static str,
    passes: &'static str,
    channel: Channel,
    purpose: Purpose,
    today: NaiveDate,
}

fn case(rule: Rule, fails: &'static str, passes: &'static str) -> Case {
    Case {
        rule,
        fails,
        passes,
        channel: Channel::Letter,
        purpose: Purpose::FollowUp,
        today: day(2026, 12, 5),
    }
}

fn cases() -> Vec<Case> {
    use Rule::*;
    vec![
        case(
            FreeCost,
            "Get a free premium plan from Example Health.",
            "Join us for a free seminar on Medicare basics.",
        ),
        case(Endorsement, "Medicare recommends this option.", "Medicare covers hospital stays under Part A."),
        case(PlanWithoutType, "Ask me about Sunrise Gold.", "Ask me about Sunrise Gold (HMO)."),
        case(
            StarRating,
            "Sunrise Gold (HMO) from Example Health has 4 stars.",
            "Sunrise Gold (HMO) from Example Health has an overall rating of 4 out of 5 stars for 2027.",
        ),
        case(NoCarrier, "The premium is $0 a month.", "The Example Health premium is $0 a month."),
        case(
            MedicareLine,
            "Call 1-800-MEDICARE with questions.",
            "Call 1-800-MEDICARE (TTY 1-877-486-2048), available 24 hours a day, 7 days a week.",
        ),
        case(
            Link,
            "Read more at plansforyou.com today.",
            "Read more at www.medicare.gov or example-agency.com.",
        ),
        case(Phone, "Call 1-800-555-0100 today.", "Call me at (513) 555-0142."),
        case(SensitiveRequest, "Send me your Medicare number.", "Bring your list of medicines."),
        case(OepThemed, "Switch plans before March 31.", "Happy new year."),
        case(Unfilled, "Hi {first_name},", "Hi Ann,"),
        case(Superlative, "The best choice in town.", "A choice in town."),
        case(Inducement, "Lunch is on me.", "See you there."),
        case(CrossSell, "Ask me about annuities too.", "Ask me about Medicare too."),
        case(Comparison, "Let's compare your options.", "Let's review your options."),
        Case {
            today: day(2026, 9, 15),
            ..case(
                NextYear,
                "Your Example Health premium for 2027 drops to $10.",
                "Your Example Health premium for 2026 is $10.",
            )
        },
        Case {
            purpose: Purpose::Educational,
            ..case(
                EducationalPlanContent,
                "Enroll now in a plan that fits.",
                "Learn how Part A and Part B work.",
            )
        },
        Case {
            purpose: Purpose::EventInviteEducational,
            ..case(
                EducationalNotSaid,
                "Join me at the library on May 3.",
                "Join me for an educational event at the library on May 3.",
            )
        },
        Case {
            channel: Channel::Email,
            ..case(
                NoOptOut,
                "Hi Ann, see you soon.",
                "Hi Ann. Reply to let me know if you'd rather not get these emails.",
            )
        },
    ]
}

#[test]
fn each_block_and_flag_has_a_failing_and_a_passing_sentence() {
    let all = cases();
    for rule in ALL_RULES.iter().filter(|r| **r != Rule::LowPerforming) {
        assert!(all.iter().any(|c| c.rule == *rule), "{rule:?} has no fixture");
    }
    for c in all {
        let fail = lint(c.fails, c.channel, c.purpose, c.today, &facts());
        assert!(fail.has(c.rule), "{:?} misses {:?}: {fail:?}", c.rule, c.fails);
        let list = if c.rule.block() { &fail.blocks } else { &fail.flags };
        assert!(list.iter().any(|f| f.rule == c.rule), "{:?} is in the wrong list", c.rule);
        let pass = lint(c.passes, c.channel, c.purpose, c.today, &facts());
        assert!(!pass.has(c.rule), "{:?} trips on {:?}: {pass:?}", c.rule, c.passes);
    }
}

#[test]
fn a_low_performing_plan_needs_its_notice() {
    let f = Facts { low_performing: vec!["Sunrise Gold".into()], ..facts() };
    let on = |t| lint(t, Channel::Letter, Purpose::FollowUp, day(2026, 12, 5), &f);
    let fail = on("Sunrise Gold (HMO) is open to you.");
    assert_eq!(
        fail.blocks.iter().find(|b| b.rule == Rule::LowPerforming).unwrap().quote.as_deref(),
        Some("Sunrise Gold")
    );
    assert!(!on("Sunrise Gold (HMO) is a low-performing plan.").has(Rule::LowPerforming));
}

#[test]
fn a_block_names_its_span() {
    let found = lint(
        "Call 1-800-555-0100 to verify your Medicare number.",
        Channel::Letter,
        Purpose::FollowUp,
        day(2026, 12, 5),
        &facts(),
    );
    let quotes: Vec<(Rule, Option<&str>)> =
        found.blocks.iter().map(|b| (b.rule, b.quote.as_deref())).collect();
    assert!(quotes.contains(&(Rule::Phone, Some("1-800-555-0100"))), "{quotes:?}");
    assert!(quotes.contains(&(Rule::SensitiveRequest, Some("Medicare number"))), "{quotes:?}");
    assert!(found.blocked());
}

#[test]
fn an_email_other_than_the_agents_is_blocked() {
    let on = |t| lint(t, Channel::Letter, Purpose::Service, day(2026, 12, 5), &facts());
    assert!(on("Write to help@plansforyou.com.").has(Rule::Link));
    assert!(!on("Write to Agent@Example-Agency.com.").has(Rule::Link));
    assert!(on("See https://plansforyou.com/2027.").has(Rule::Link));
    assert!(!on("See https://www.medicare.gov/plan-compare.").has(Rule::Link));
}

#[test]
fn next_years_content_passes_from_october_1() {
    let text = "Your Example Health premium for 2027 drops to $10.";
    let on = |d| lint(text, Channel::Email, Purpose::PlanInformation, d, &facts());
    assert!(on(day(2026, 9, 30)).has(Rule::NextYear));
    assert!(!on(day(2026, 10, 1)).has(Rule::NextYear));
    assert!(
        lint(
            "Next year's premiums are lower.",
            Channel::Letter,
            Purpose::FollowUp,
            day(2026, 9, 1),
            &facts()
        )
        .has(Rule::NextYear)
    );
}

#[test]
fn rules_and_disclaimers_are_kept_by_contract_year() {
    assert_eq!(contract_year(day(2026, 9, 30)), 2026);
    assert_eq!(contract_year(day(2026, 10, 1)), 2027);
    assert_eq!(version(day(2026, 12, 5)).contract_year, 2027);
    // Before the first version's year, the oldest one is used.
    assert_eq!(version(day(2026, 3, 1)).contract_year, 2027);
    let v = version(day(2026, 12, 5));
    assert!(v.tpmo_source.starts_with("https://www.ecfr.gov/"));
    for rule in v.rules {
        assert!(!rule.citation().is_empty() && !rule.note().is_empty());
    }
    let one = Tpmo { organizations: 1, plans: 4, represents_all: false };
    assert_eq!(disclaimer(v, one), None);
    let three = Tpmo { organizations: 3, plans: 12, represents_all: false };
    assert_eq!(
        disclaimer(v, three).unwrap(),
        "We do not offer every plan available in your area. Currently we represent 3 organizations which offer 12 \
         products in your area. Please contact Medicare.gov or 1-800-MEDICARE to get information on all of your \
         options."
    );
    let all = disclaimer(v, Tpmo { represents_all: true, ..three }).unwrap();
    assert!(all.starts_with("Currently we represent 3 organizations which offer 12 products"), "{all}");
}

#[test]
fn a_template_holds_only_the_fixed_placeholders() {
    assert!(template_ok("Hi {first_name}, I'm {agent_name}. Call {agent_phone}."));
    for bad in ["Hi {name}", "Hi {first_name", "Hi first_name}", "Hi ⟦p_abcdef⟧", "{compared_plan}", " "]
    {
        assert!(!template_ok(bad), "{bad}");
    }
    // `{compared_plans}` is a placeholder; who may use it is checked where the comparison is known.
    assert!(template_ok("Hi {first_name},\n\n{compared_plans}"));
    assert!(uses_compared_plans("{compared_plans}") && !uses_compared_plans("{county}"));
}

#[test]
fn the_marketing_label_follows_purpose_and_content() {
    let v = version(day(2026, 12, 5));
    assert_eq!(marketing(v, Purpose::PlanInformation, "Hello."), Some(v.marketing_label));
    assert_eq!(marketing(v, Purpose::EventInviteMarketing, "Hello."), Some(v.marketing_label));
    assert_eq!(marketing(v, Purpose::Service, "Your copay is $5."), Some(v.marketing_label));
    assert_eq!(marketing(v, Purpose::Service, "Your new card is in the mail."), None);
    assert_eq!(
        v.marketing_label,
        "This is marketing material. It needs carrier review and filing before you use it."
    );
}

#[test]
fn each_purpose_maps_to_its_intent() {
    use Purpose::*;
    for (p, i) in [
        (Educational, Intent::Outreach),
        (EventInviteEducational, Intent::Outreach),
        (EventInviteMarketing, Intent::Outreach),
        (PlanInformation, Intent::FollowUp),
        (FollowUp, Intent::FollowUp),
        (Service, Intent::Service),
    ] {
        assert_eq!(p.intent(), i);
    }
    assert_eq!(Channel::Letter.contact(), consent::Channel::Mail);
}

#[test]
fn local_and_lettered_phone_numbers_are_checked_too() {
    let on = |t| lint(t, Channel::Letter, Purpose::Service, day(2026, 12, 5), &facts());
    assert!(on("Call 555-0100 today.").has(Rule::Phone));
    assert!(on("Call 1-800-HOMEOWNER today.").has(Rule::Phone));
    assert!(on("Call 1-800-XMEDICARE today.").has(Rule::Phone));
    // The end of the agent's own number, and 1-800-MEDICARE, pass.
    assert!(!on("Call me at 555-0142.").has(Rule::Phone));
    assert!(
        !on("Call 1-800-MEDICARE, available 24 hours a day, 7 days a week. TTY 1-877-486-2048.")
            .has(Rule::Phone)
    );
    // Dates, years and ZIP+4 codes are not phone numbers.
    assert!(!on("See you on 12/05/2026, ZIP 45202-1234, for the 2026-2027 season.").has(Rule::Phone));
}

#[test]
fn a_domain_with_any_top_level_domain_is_checked() {
    let on = |t| lint(t, Channel::Letter, Purpose::Service, day(2026, 12, 5), &facts());
    assert!(on("Read more at plans-for-you.xyz today.").has(Rule::Link));
    assert!(on("Visit medicare-help.site.").has(Rule::Link));
    // Abbreviations and decimals are not domains.
    assert!(!on("Bring your card, e.g. the red one, by 9 a.m. A rating of 4.5 is good.").has(Rule::Link));
}
