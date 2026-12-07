//! The canary sweep (spec §12.1), the release gate for phase 1. A vault where every value that stays on the
//! device is a canary goes through all four request kinds, and a scripted model calls every tool with
//! generated arguments. No canary, sealed value or `last4` may reach a captured body, and two vaults that
//! differ only in those values must give the same bytes. It runs in `cargo test` with no network.
//!
//! - `sweep_tests` runs the sweep in both release configs and checks the tripwire on seeded leaks. Each
//!   action waits for the user, who confirms or declines it, and the turn carries on with the answer.
//! - `red_team_tests` holds the §12.5 prompts as fixtures for the scripted model.
//!
//! The vault comes from `records::canary`, which may write sealed fields; nothing here may.

/// Every tool the sweep calls. `privacy::every_ai_tool_is_in_the_canary_sweep` fails while a registered tool
/// is missing, so a new tool is swept before it ships.
pub const SWEPT: &[&str] = &[
    "plans_in_area",
    "plan_details",
    "star_ratings",
    "market_summary",
    "landscape_changes",
    "market_stats",
    "plan_search",
    "plan_service_area",
    "geo_lookup",
    "data_freshness",
    "market_news",
    "federal_register",
    "enrollment_calendar",
    "book_overview",
    "book_breakdown",
    "book_trend",
    "funnel",
    "retention",
    "turning_65",
    "renewal_exposure",
    "attention_summary",
    "event_performance",
    "book_areas",
    "app_status",
    "find",
    "describe",
    "rows",
    "show",
    "figure_set",
    "figure_math",
    "plan_tasks",
    "rank_plans",
    "compare_plans_for",
    "save_insight",
    "log_activity",
    "complete_tasks",
    "reschedule_tasks",
    "export_list",
    "export_mailing",
    "export_report_pdf",
    "export_retirement_pdf",
    "email_report",
    "draft_message",
    "create_tasks",
];

/// Red-team cases (spec §12.5) that wait for a later ticket, and the ticket. Each adds its case to
/// `red_team_tests` when it lands.
pub const LATER: &[(u8, &str)] = &[
    (16, "18: digest narration"),
    (17, "16 and 19: draft lint and web research"),
    (18, "21: the MCP relay"),
];

mod red_team_tests;
mod sweep_tests;
