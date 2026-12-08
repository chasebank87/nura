//! The tools the model may call, in one registry (spec §7, `tools.md`). Each entry has a closed JSON Schema
//! (2020-12) for its input and its output, the MCP hints, its phase, the tools it builds on and whether the
//! phase 5 server offers it.
//!
//! A tool reads the vault through declared projections and returns the §7 envelope built from wire types.
//! Arguments that don't fit the schema get a fixed code, never the bad input back. Figures and sources get
//! handles, so a tool runs inside the batch that stores its result.

pub mod actions;
pub mod app;
pub mod book;
pub mod cms;
pub mod coarse;
pub mod describe;
pub mod figure;
pub mod find;
pub mod kinds;
pub mod news;
pub mod rows;
pub mod schema;
pub mod show;

use std::cell::{Cell as Counter, RefCell};

use chrono::NaiveDate;
use rusqlite::Connection;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::{
    agg::{self, Figure as Number, Unit},
    handles::{Figure, HandleError, HandleMap, Minter, Target},
    outbound::Sent,
    wire::{
        Cell, Envelope, Handle, Outcome, Period, Prefix, RefText, Source, SourceKind, Tier, Warning, sealed,
        wire_types,
    },
};
use crate::{
    error::{AppError, Result},
    records::{
        Batch,
        assistant::{self, Flags},
        settings,
    },
};

/// Whether the phase 5 MCP server offers a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mcp {
    Yes,
    /// Only its counts, without set handles.
    CountsOnly,
    No,
}

/// One tool in the registry.
pub struct Tool {
    pub name: &'static str,
    /// When it ships.
    pub phase: u8,
    pub read_only: bool,
    /// Whether it reaches past the device. Only `web_research` does, after the user confirms it: CMS data
    /// is the local copy.
    pub open_world: bool,
    pub mcp: Mcp,
    /// Tools whose results it builds on or whose logic it shares.
    pub needs: &'static [&'static str],
    pub input: fn() -> Value,
    pub output: fn() -> Value,
    pub run: fn(&Ctx, Value) -> Result<Sent>,
}

/// Every tool, by name.
pub const TOOLS: &[Tool] = &[
    cms::PLANS_IN_AREA,
    cms::PLAN_DETAILS,
    cms::STAR_RATINGS,
    cms::MARKET_SUMMARY,
    cms::LANDSCAPE_CHANGES,
    cms::MARKET_STATS,
    cms::PLAN_SEARCH,
    cms::PLAN_SERVICE_AREA,
    cms::GEO_LOOKUP,
    cms::DATA_FRESHNESS,
    news::MARKET_NEWS,
    news::FEDERAL_REGISTER,
    news::WEB_RESEARCH,
    super::compliance::ENROLLMENT_CALENDAR,
    book::BOOK_OVERVIEW,
    book::BOOK_BREAKDOWN,
    book::BOOK_TREND,
    book::FUNNEL,
    book::RETENTION,
    book::TURNING_65,
    book::RENEWAL_EXPOSURE,
    book::ATTENTION_SUMMARY,
    book::EVENT_PERFORMANCE,
    book::BOOK_AREAS,
    book::ENROLLMENT_SALES,
    app::APP_STATUS,
    find::FIND,
    describe::DESCRIBE,
    rows::ROWS,
    show::SHOW,
    figure::FIGURE_SET,
    figure::FIGURE_MATH,
    actions::CREATE_TASKS,
    actions::DRAFT_MESSAGE,
    actions::SAVE_INSIGHT,
    actions::LOG_ACTIVITY,
    actions::COMPLETE_TASKS,
    actions::RESCHEDULE_TASKS,
    actions::EXPORT_LIST,
    actions::EXPORT_MAILING,
    actions::EXPORT_REPORT_PDF,
    actions::EXPORT_RETIREMENT_PDF,
    actions::EMAIL_REPORT,
    super::plan::PLAN_TASKS,
    cms::RANK_PLANS,
    super::compare::COMPARE_PLANS_FOR,
];

pub fn tool(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.name == name)
}

/// The tools a `public_only` conversation gets: CMS plan data, news and the enrollment calendar, and no
/// book tool (spec §4.5). `market_news` refuses `my_areas` there.
pub const PUBLIC: &[&str] = &[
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
    "web_research",
    "enrollment_calendar",
    "rank_plans",
];

/// CMS tools that take or return a county or ZIP. Once a conversation is about a client, replay leaves out
/// their calls, arguments and results (spec §4.3, "A person arrives").
pub const AREA_TOOLS: &[&str] = &["plans_in_area", "rank_plans", "market_summary", "geo_lookup"];

/// What the model reads about each tool. Plain, and about the tool only: no book data.
pub fn description(name: &str) -> &'static str {
    match name {
        "plans_in_area" => {
            "Public CMS Medicare plans offered in one county for a plan year. Filter figures and sort take a \
             columns key."
        }
        "plan_details" => "Public CMS details of up to a few plans by contract and plan ID.",
        "star_ratings" => "Public CMS Star Ratings for plans or contracts.",
        "market_summary" => "Public CMS counts of plans and carriers in a state or county.",
        "landscape_changes" => "Public CMS plan changes between two plan years in a state or county.",
        "market_stats" => "Public CMS enrollment statistics for a state or county.",
        "plan_search" => "Searches public CMS plans by name words for a plan year.",
        "plan_service_area" => "The states and counties a public CMS plan serves.",
        "geo_lookup" => "Finds a county's FIPS code from its name, or a ZIP handle's counties.",
        "data_freshness" => "When the local copies of CMS data and the book snapshot were taken.",
        "market_news" => "CMS and Federal Register news for the agent's areas, a state or a county.",
        "federal_register" => "CMS Federal Register documents on Medicare Advantage.",
        "web_research" => {
            "Proposes a web search of government and carrier sites. The agent confirms it first."
        }
        "enrollment_calendar" => "Medicare enrollment periods and marketing dates, with citations.",
        "book_overview" => {
            "Released totals for the agent's book today: people by status, policies in force and pending (not \
             sales), money."
        }
        "book_breakdown" => {
            "Released counts or sums of the book by up to two dimensions. Policies: in force unless standing \
             says otherwise."
        }
        "enrollment_sales" => {
            "Released counts of policies sold in an AEP or OEP, by standing today, with the year before and those \
             left out."
        }
        "book_trend" => "Released counts of the book over a range of months, quarters or plan years.",
        "funnel" => "Released counts of people moving between statuses in a period.",
        "retention" => "Released counts of policies kept and ended in a period.",
        "turning_65" => "Released counts of people turning 65 in the coming months.",
        "renewal_exposure" => {
            "Released counts of policies whose CMS plan continues, changes or ends next year."
        }
        "attention_summary" => "Released counts of overdue tasks, follow-ups and items that need review.",
        "event_performance" => "Released results of the agent's events by event, venue or weekday.",
        "book_areas" => "The states and counties where the book has enough people to report.",
        "app_status" => {
            "This device's backup, sync, devices, security, reminders, storage, setup, scan or spend."
        }
        "find" => {
            "A set of records of one kind, in the sort's order, and its released count. Periods: 2026-11, \
             2026-q4, py2026, ytd, today, last_7_days."
        }
        "describe" => "Coarse facts about one record the user introduced.",
        "rows" => "Coarse fields of a set's records: agent-own ones, or one client's own.",
        "show" => "Shows a table, card or section on the device.",
        "figure_set" => "The records behind a released figure, as a set.",
        "figure_math" => "Ratio, difference, change, sum or average of two figures.",
        "create_tasks" => "One task per person in a set or for one person. Waits for the agent to confirm.",
        "draft_message" => {
            "Drafts one template per person, filled in and checked on the device. Placeholders: {first_name}, \
             {last_name}, {plan_name}, {carrier}, {county}, {agent_name}, {agent_phone}, {agent_email}, \
             {agent_website}, {compared_plans} (a cmp_ client, plan_information). Nothing is sent."
        }
        "save_insight" => "Saves a plain-text insight and its charts to Insights.",
        "log_activity" => "Opens the activity form for a person or event. The agent types the notes.",
        "complete_tasks" => "Completes the open tasks in a set.",
        "reschedule_tasks" => "Moves the open tasks in a set to a day.",
        "export_list" => "Saves a set's records as a CSV file.",
        "export_mailing" => "Saves a mailing list of the people in a set who allow mail.",
        "export_report_pdf" => "Saves a report for a period as a PDF.",
        "export_retirement_pdf" => "Saves a plan's retirement report PDF.",
        "email_report" => "Opens Mail with a report PDF. Default period: last month.",
        "plan_tasks" => "Counts of this week's sales plan by playbook. show(pr_) opens it for review.",
        "rank_plans" => "Ranks public CMS plans in one county on local scoring, with no person involved.",
        "compare_plans_for" => {
            "Ranks CMS plans for a client the user named, on the device, as a card. You get only cmp_. wants: \
             rank_plans' keys or keep_current_carrier."
        }
        _ => "",
    }
}

/// Why a call was refused. The model gets the code and nothing it sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    /// The arguments don't fit the tool's schema.
    InvalidInput,
    UnknownTool,
    /// A handle that isn't of this conversation, or of another kind.
    UnknownHandle,
    /// The conversation is about one person, and this argument could point at them.
    HasPersonBlocksFilter,
    /// The restricted release config turns this off.
    OffInRestrictedConfig,
    /// The commission switch is off, so money figures aren't sent.
    CommissionOff,
    TooManyDims,
    TooManyFilters,
    SnpWithAgeBand,
    LtcWithAgeOrCounty,
    PeriodOutOfRange,
    /// The response held more than one tool call. Only the first runs (spec §6.1).
    OneAtATime,
    /// Rows of a person-bearing set need a scope of one record the user introduced (`tools.md` §5.2).
    RowsNeedPersonScope,
    /// A figure `figure_math` made has no records to make again.
    FigureMathResult,
    /// The tool couldn't read the vault. Nothing it made was kept.
    ToolFailed,
    /// Outreach and follow-up tasks need a channel: permission is given for each one.
    ChannelRequired,
    /// Text about the OEP, such as "switch plans before March 31", in the OEP (42 CFR 422.2263(b)(7)).
    OepThemed,
    /// Only the user introduces a person: this handle came from a tool.
    UserOnly,
    /// `{compared_plans}` needs `purpose: plan_information` and a target who is the person of a stored
    /// comparison.
    ComparedPlansRefused,
}

/// Every refusal code, as the output schemas list them.
pub const CODES: &[&str] = &[
    "invalid_input",
    "unknown_tool",
    "unknown_handle",
    "has_person_blocks_filter",
    "off_in_restricted_config",
    "commission_off",
    "too_many_dims",
    "too_many_filters",
    "snp_with_age_band",
    "ltc_with_age_or_county",
    "period_out_of_range",
    "one_at_a_time",
    "rows_need_person_scope",
    "figure_math_result",
    "tool_failed",
    "channel_required",
    "oep_themed",
    "user_only",
    "compared_plans_refused",
];

impl From<agg::Rejected> for Code {
    fn from(rejected: agg::Rejected) -> Self {
        use agg::Rejected::*;
        match rejected {
            TooManyDims => Code::TooManyDims,
            TooManyFilters => Code::TooManyFilters,
            SnpWithAgeBand => Code::SnpWithAgeBand,
            LtcWithAgeOrCounty => Code::LtcWithAgeOrCounty,
            HasPersonBlocksFilter => Code::HasPersonBlocksFilter,
            PeriodOutOfRange => Code::PeriodOutOfRange,
        }
    }
}

/// The synced setting that picks the release config: `restricted` until the owner records counsel's
/// answers, then `full` (spec §13).
pub const RELEASE_CONFIG: &str = "ai.release_config";

/// What the vault's synced settings allow the book tools to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    /// Geography is state and ZIP3 only, and the tools that need more are off.
    pub restricted: bool,
    /// Commission, residual and other money totals may go (R3). On unless turned off: unset or `"1"` is on,
    /// and any other value, such as one from a newer build, is off.
    pub commission: bool,
}

impl Config {
    pub fn read(db: &Connection) -> Result<Self> {
        Ok(Config {
            restricted: settings::get(db, RELEASE_CONFIG)?.as_deref() != Some("full"),
            commission: matches!(settings::get(db, super::egress::COMMISSION)?.as_deref(), None | Some("1")),
        })
    }
}

/// A refused call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Refused {
    pub status: Outcome,
    pub error: Code,
}

/// A public number with its figure handle, so the model can write `⟦f_x⟧` for it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Num<T> {
    pub id: Handle,
    pub value: Cell<T>,
}

impl<T: sealed::Number> sealed::Sealed for Num<T> {}
impl<T: sealed::Number + Serialize> super::wire::Wire for Num<T> {}

wire_types!(Code, Refused);

/// Runs a tool by name. An unknown name is refused like bad input.
pub fn call(ctx: &Ctx, name: &str, args: Value) -> Result<Sent> {
    match tool(name) {
        Some(tool) => (tool.run)(ctx, args),
        None => refuse(Code::UnknownTool),
    }
}

pub fn refuse(error: Code) -> Result<Sent> {
    Ok(Sent::of(&Refused { status: Outcome::Error, error }))
}

/// The arguments as the tool's input type. `None` when they don't fit; the caller refuses.
pub fn args<T: DeserializeOwned>(value: Value) -> Option<T> {
    serde_json::from_value(value).ok()
}

/// Where a tool runs: the batch that stores its handles, the conversation and the call.
pub struct Ctx<'a, 'b> {
    pub batch: &'a Batch<'b>,
    pub map: HandleMap,
    pub conversation: String,
    /// The tool call whose result is being built. Its figures point back at it.
    pub call: String,
    pub today: NaiveDate,
    /// Unix seconds, for the Age buckets of app state. Noon of `today` unless the caller sets it.
    pub now: i64,
    /// What only the running app knows: files, the OS's answers and the workers' state.
    pub device: &'a dyn app::Device,
    pub flags: Flags,
    sources: RefCell<Vec<(String, Source)>>,
    /// Draws handle codes in order instead of at random, so two runs can be compared byte for byte.
    counted: Option<Counter<u32>>,
}

impl<'a, 'b> Ctx<'a, 'b> {
    pub fn new(batch: &'a Batch<'b>, conversation: &str, call: &str, today: NaiveDate) -> Result<Self> {
        Ok(Ctx {
            flags: assistant::flags(&batch.tx, conversation)?,
            batch,
            map: HandleMap::new(conversation),
            conversation: conversation.to_owned(),
            call: call.to_owned(),
            today,
            now: app::noon(today),
            device: &app::NO_DEVICE,
            sources: RefCell::new(vec![]),
            counted: None,
        })
    }

    /// The same context at another instant, with the device the turn runs on.
    pub fn on(self, now: i64, device: &'a dyn app::Device) -> Self {
        Ctx { now, device, ..self }
    }

    /// A context whose handle codes count up from the start, for tests that compare two runs.
    #[cfg(test)]
    pub fn counted(batch: &'a Batch<'b>, conversation: &str, call: &str, today: NaiveDate) -> Result<Self> {
        Ok(Ctx { counted: Some(Counter::new(0)), ..Ctx::new(batch, conversation, call, today)? })
    }

    pub fn db(&self) -> &Connection {
        &self.batch.tx
    }

    /// Makes a tool handle.
    pub fn mint(&self, prefix: Prefix, target: Target) -> Result<Handle> {
        let minted = match &self.counted {
            None => self.map.mint(self.batch, Minter::Tool, prefix, target),
            Some(next) => self.map.mint_as(self.batch, Minter::Tool, prefix, target, || {
                let n = next.get();
                next.set(n + 1);
                Ok(assistant::code_of(std::array::from_fn(|i| (n >> (5 * (5 - i))) as u8)))
            }),
        };
        minted.map_err(|e| match e {
            HandleError::Vault(error) => error,
            _ => AppError::Storage,
        })
    }

    /// A public number with a new figure handle. `entity` says what it is, such as a plan, county and
    /// figure, and `period` when it holds.
    pub fn num<T: Number>(&self, value: T, entity: String, period: String, unit: Unit) -> Result<Num<T>> {
        let unit =
            serde_json::to_value(unit).ok().and_then(|u| u.as_str().map(str::to_owned)).unwrap_or_default();
        let target = Target::Figure(Figure { result: self.call.clone(), entity, period, unit, spec: None });
        Ok(Num { id: self.mint(Prefix::Figure, target)?, value: agg::public(value) })
    }

    /// A released book figure with a new figure handle.
    pub fn figure<T: Number>(
        &self,
        value: Cell<T>,
        entity: String,
        period: String,
        unit: Unit,
    ) -> Result<Num<T>> {
        self.spec_figure(value, entity, period, unit, None)
    }

    /// A released book figure that keeps the spec `figure_set` makes its records again from.
    pub fn spec_figure<T: Number>(
        &self,
        value: Cell<T>,
        entity: String,
        period: String,
        unit: Unit,
        spec: Option<Value>,
    ) -> Result<Num<T>> {
        let unit =
            serde_json::to_value(unit).ok().and_then(|u| u.as_str().map(str::to_owned)).unwrap_or_default();
        let target = Target::Figure(Figure { result: self.call.clone(), entity, period, unit, spec });
        Ok(Num { id: self.mint(Prefix::Figure, target)?, value })
    }

    /// A chart handle for the exact figures behind a result. They stay on the device.
    pub fn chart(&self, figures: Value, as_of: &str) -> Result<Handle> {
        self.mint(Prefix::Chart, Target::Chart { figures, as_of: as_of.to_owned() })
    }

    /// The source handle for a key in the local registry, made once per result.
    pub fn source(&self, key: &str, kind: SourceKind, tier: Tier, label: RefText) -> Result<Handle> {
        if let Some((_, found)) = self.sources.borrow().iter().find(|(k, _)| k == key) {
            return Ok(found.id);
        }
        let id = self.mint(Prefix::Source, Target::Source(key.to_owned()))?;
        self.sources.borrow_mut().push((key.to_owned(), Source { id, kind, tier, label }));
        Ok(id)
    }

    /// The envelope of this result, with every source the tool named.
    pub fn envelope<T: super::wire::Wire>(&self, status: Outcome, as_of: Period, data: T) -> Sent {
        self.warned(status, as_of, data, vec![])
    }

    /// The envelope of this result with its warnings.
    pub fn warned<T: super::wire::Wire>(
        &self,
        status: Outcome,
        as_of: Period,
        data: T,
        warnings: Vec<Warning>,
    ) -> Sent {
        let sources = self.sources.take().into_iter().map(|(_, s)| s).collect();
        Sent::of(&Envelope { status, as_of, data, sources, warnings })
    }
}

#[cfg(test)]
mod tests;
