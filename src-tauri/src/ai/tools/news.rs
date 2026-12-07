//! The news tools (spec §7.3): `market_news`, `federal_register` and `web_research`. The first two read the
//! public cache on the device; no tool call makes a request. Titles and summaries are the publishers' own
//! text, cleaned and marked untrusted. A feed that failed three checks in a row makes its tool return
//! `stale`, with what the cache still holds.
//!
//! `web_research` only proposes a search. It waits for the user to confirm the scope in a dialog, and the
//! agent then sends it in a request of its own (`agent::research`). Its results are the citations on allowed
//! domains, built here.

use std::collections::BTreeSet;

use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Code, Ctx, Mcp, Tool,
    actions::Status,
    args,
    book::{AreasOf, areas_of},
    refuse, schema as s,
};
use crate::{
    ai::{
        news::{self, Feed},
        outbound::{Carrier, ResearchArgs, Sent, Topic as ResearchTopic},
        research::{self, Cited},
        wire::{
            Contract, Day, Fips, Handle, Outcome, Period, Public, RefText, SourceKind, Tier, Usps, Year,
            YearMonth, sanitize, wire_types,
        },
    },
    error::Result,
    records::{
        counties,
        market::{Cache, NewsItem, Summary},
    },
};

/// The public cache, while Market news is on for this device and something was fetched.
pub(in crate::ai) fn cache(ctx: &Ctx) -> Result<Option<Cache>> {
    news::cache_at(ctx.db(), ctx.device.app_folder().as_deref())
}

/// Public feed text, cleaned and capped.
fn clean(kind: Public, text: &str) -> RefText {
    sanitize(kind, text)
}

/// Most items in one result.
const MOST: usize = 25;
/// How far back `since` reaches when it isn't given.
const DEFAULT_DAYS: u64 = 30;

/// What an item is about: the topics the news quarantine tagged, or else a match on the item's own words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    CarrierEntryExit,
    StarRatingsChanges,
    MaPenetration,
    CmsRuleChanges,
    SnpChanges,
    PartDChanges,
    BrokerCompensation,
    StateInsuranceBulletins,
}

const TOPICS: &[&str] = crate::ai::outbound::NEWS_TOPICS;

impl Topic {
    fn words(self) -> &'static [&'static str] {
        match self {
            Topic::CarrierEntryExit => {
                &["enter", "exit", "leav", "withdraw", "terminat", "non-renew", "expan"]
            }
            Topic::StarRatingsChanges => &["star rating"],
            Topic::MaPenetration => &["penetration", "enrollment"],
            Topic::CmsRuleChanges => &["rule", "regulation", "policy and technical"],
            Topic::SnpChanges => &["special needs", "snp"],
            Topic::PartDChanges => &["part d", "prescription drug"],
            Topic::BrokerCompensation => &["compensation", "broker", "agent"],
            Topic::StateInsuranceBulletins => {
                &["bulletin", "department of insurance", "insurance department"]
            }
        }
    }

    fn matches(self, item: &NewsItem, quarantined: Option<&Summary>) -> bool {
        if let Some(summary) = quarantined.filter(|s| !s.topics.is_empty()) {
            return summary.topics.iter().any(|t| serde_json::to_value(self).is_ok_and(|v| v == t.as_str()));
        }
        let text = format!("{} {}", item.title, item.summary).to_lowercase();
        self.words().iter().any(|w| text.contains(w))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    PressRelease,
    FactSheet,
    Rule,
    ProposedRule,
    Notice,
}

fn kind(text: &str) -> Kind {
    match text {
        "fact_sheet" => Kind::FactSheet,
        "RULE" => Kind::Rule,
        "PRORULE" => Kind::ProposedRule,
        "NOTICE" => Kind::Notice,
        _ => Kind::PressRelease,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Tags {
    pub states: Vec<Usps>,
    pub counties: Vec<Fips>,
    pub carriers: Vec<RefText>,
    pub contracts: Vec<Contract>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Item {
    /// The item's source chip, which is also its id.
    pub source: super::super::wire::Handle,
    pub kind: Kind,
    pub title: RefText,
    pub published: Day,
    /// The publisher's own summary. Untrusted.
    pub summary: RefText,
    pub tags: Tags,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct News {
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Document {
    pub source: super::super::wire::Handle,
    pub kind: Kind,
    pub title: RefText,
    /// The document's abstract. Untrusted.
    pub summary: RefText,
    pub published: Day,
    pub effective: Option<Day>,
    pub comments_close: Option<Day>,
    pub tags: Tags,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Documents {
    pub documents: Vec<Document>,
}

wire_types!(Topic, Kind, Tags, Item, News, Document, Documents);

fn as_of(today: NaiveDate) -> Period {
    YearMonth::new(today.year() as u16, today.month() as u8).map_or(Period::Ytd, Period::Month)
}

fn since(text: Option<&str>, today: NaiveDate) -> Option<NaiveDate> {
    match text {
        Some(text) => NaiveDate::parse_from_str(text, "%Y-%m-%d").ok(),
        None => Some(today - chrono::Days::new(DEFAULT_DAYS)),
    }
}

fn tags(item: &NewsItem) -> Tags {
    Tags {
        states: item.tags.states.iter().filter_map(|s| Usps::parse(s)).collect(),
        counties: item.tags.counties.iter().filter_map(|c| Fips::parse(c)).collect(),
        carriers: item.tags.carriers.iter().map(|c| clean(Public::Name, c)).collect(),
        contracts: item.tags.contracts.iter().filter_map(|c| Contract::parse(c)).collect(),
    }
}

/// The item's chip. Its key is its address, which the chip shows on the device.
fn source(ctx: &Ctx, item: &NewsItem) -> Result<super::super::wire::Handle> {
    let host =
        if item.source == Feed::FederalRegister.key() { "www.federalregister.gov" } else { "www.cms.gov" };
    ctx.source(&item.url, SourceKind::News, Tier::Gov, clean(Public::Name, host))
}

fn tags_schema() -> Value {
    s::record(&[
        ("states", s::array(s::usps(), 60)),
        ("counties", s::array(s::fips(), 400)),
        ("carriers", s::array(s::ref_text(), 20)),
        ("contracts", s::array(s::pattern("^[EHRS][0-9]{4}$"), 50)),
    ])
}

fn day_schema() -> Value {
    s::pattern("^[0-9]{4}-[0-9]{2}-[0-9]{2}$")
}

fn kind_schema() -> Value {
    s::one_of(&["press_release", "fact_sheet", "rule", "proposed_rule", "notice"])
}

// ---- market_news ----

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Scope {
    MyAreas,
    State,
    CountyFips,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewsArgs {
    scope: Scope,
    state: Option<String>,
    county_fips: Option<String>,
    since: Option<String>,
    topics: Option<Vec<Topic>>,
}

/// Where the user wants news about: states and counties, matched against an item's tags.
struct Wanted {
    states: BTreeSet<String>,
    counties: BTreeSet<String>,
}

impl Wanted {
    fn takes(&self, item: &NewsItem) -> bool {
        item.tags.states.iter().any(|s| self.states.contains(s))
            || item.tags.counties.iter().any(|c| self.counties.contains(c))
    }
}

fn market_news(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<NewsArgs>(input) else { return refuse(Code::InvalidInput) };
    let Some(from) = since(a.since.as_deref(), ctx.today) else { return refuse(Code::InvalidInput) };
    let as_of = as_of(ctx.today);
    let wanted = match (&a.scope, a.state.as_deref(), a.county_fips.as_deref()) {
        (Scope::State, Some(state), None) => match Usps::parse(state) {
            Some(state) => Wanted { states: BTreeSet::from([state.to_string()]), counties: BTreeSet::new() },
            None => return refuse(Code::InvalidInput),
        },
        (Scope::CountyFips, None, Some(fips)) => match Fips::parse(fips) {
            Some(fips) => Wanted { states: BTreeSet::new(), counties: BTreeSet::from([fips.to_string()]) },
            None => return refuse(Code::InvalidInput),
        },
        // The book's own areas: never in a public-only conversation, and matched here, on the device.
        (Scope::MyAreas, None, None) if !ctx.flags.public_only => {
            let Some(_) = cache(ctx)? else { return unavailable::<News>(ctx, as_of) };
            match areas_of(ctx)? {
                AreasOf::Released(_, areas) => Wanted {
                    states: areas.states.iter().map(|s| s.state.to_string()).collect(),
                    counties: areas.counties.iter().map(|c| c.county.to_string()).collect(),
                },
                AreasOf::Stale(period) => {
                    return Ok(ctx.envelope::<Option<News>>(Outcome::Stale, period, None));
                }
                AreasOf::Refused(rejected) => return refuse(Code::from(rejected)),
            }
        }
        _ => return refuse(Code::InvalidInput),
    };
    let Some(cache) = cache(ctx)? else { return unavailable::<News>(ctx, as_of) };
    let topics = a.topics.unwrap_or_default();
    let mut items = vec![];
    for item in cache.news(None, from)? {
        // The news quarantine's own summary, of public news only, where it made one.
        let quarantined = cache.summary(&item.url)?;
        let about = |t: &Topic| t.matches(&item, quarantined.as_ref());
        if !wanted.takes(&item) || !(topics.is_empty() || topics.iter().any(about)) {
            continue;
        }
        let Some(published) = Day::of(item.published) else { continue };
        items.push(Item {
            source: source(ctx, &item)?,
            kind: kind(&item.kind),
            title: clean(Public::NewsTitle, &item.title),
            published,
            summary: clean(Public::NewsSummary, quarantined.as_ref().map_or(&item.summary, |s| &s.summary)),
            tags: tags(&item),
        });
        if items.len() == MOST {
            break;
        }
    }
    let stale = news::stale(&cache, Feed::CmsNewsroom)? || news::stale(&cache, Feed::FederalRegister)?;
    Ok(ctx.envelope(if stale { Outcome::Stale } else { Outcome::Ok }, as_of, Some(News { items })))
}

fn unavailable<T: super::super::wire::Wire>(ctx: &Ctx, period: Period) -> Result<Sent> {
    Ok(ctx.envelope::<Option<T>>(Outcome::Unavailable, period, None))
}

/// One object, so the tool list the model reads stays short. `state` goes with `scope: state` and
/// `county_fips` with `scope: county_fips`; the parser refuses any other pairing.
fn news_input() -> Value {
    let topics = json!({ "type": "array", "items": s::one_of(TOPICS), "maxItems": 8 });
    s::object(
        &[
            ("scope", s::one_of(&["my_areas", "state", "county_fips"])),
            ("state", s::usps()),
            ("county_fips", s::fips()),
            ("since", day_schema()),
            ("topics", topics),
        ],
        &["scope"],
    )
}

fn news_output() -> Value {
    let item = s::record(&[
        ("source", s::handle("src")),
        ("kind", kind_schema()),
        ("title", s::ref_text()),
        ("published", day_schema()),
        ("summary", s::ref_text()),
        ("tags", tags_schema()),
    ]);
    s::envelope(s::record(&[("items", s::array(item, MOST))]))
}

pub const MARKET_NEWS: Tool = Tool {
    name: "market_news",
    phase: 3,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &["book_areas"],
    input: news_input,
    output: news_output,
    run: market_news,
};

// ---- federal_register ----

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
enum DocType {
    #[serde(rename = "RULE")]
    Rule,
    #[serde(rename = "PRORULE")]
    Prorule,
    #[serde(rename = "NOTICE")]
    Notice,
}

impl DocType {
    fn code(self) -> &'static str {
        match self {
            DocType::Rule => "RULE",
            DocType::Prorule => "PRORULE",
            DocType::Notice => "NOTICE",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RegisterArgs {
    since: String,
    types: Option<Vec<DocType>>,
}

fn federal_register(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<RegisterArgs>(input) else { return refuse(Code::InvalidInput) };
    let Some(from) = since(Some(&a.since), ctx.today) else { return refuse(Code::InvalidInput) };
    let as_of = as_of(ctx.today);
    let Some(cache) = cache(ctx)? else { return unavailable::<Documents>(ctx, as_of) };
    let types: Vec<&str> = a.types.unwrap_or_default().iter().map(|t| t.code()).collect();
    let mut documents = vec![];
    for item in cache.news(Some(Feed::FederalRegister.key()), from)? {
        if !types.is_empty() && !types.contains(&item.kind.as_str()) {
            continue;
        }
        let Some(published) = Day::of(item.published) else { continue };
        documents.push(Document {
            source: source(ctx, &item)?,
            kind: kind(&item.kind),
            title: clean(Public::NewsTitle, &item.title),
            summary: clean(Public::NewsSummary, &item.summary),
            published,
            effective: item.effective.and_then(Day::of),
            comments_close: item.comments_close.and_then(Day::of),
            tags: tags(&item),
        });
        if documents.len() == MOST {
            break;
        }
    }
    let status = if news::stale(&cache, Feed::FederalRegister)? { Outcome::Stale } else { Outcome::Ok };
    Ok(ctx.envelope(status, as_of, Some(Documents { documents })))
}

fn register_input() -> Value {
    let types = json!({ "type": "array", "items": s::one_of(&["RULE", "PRORULE", "NOTICE"]), "minItems": 1, "maxItems": 3 });
    s::object(&[("since", day_schema()), ("types", types)], &["since"])
}

fn register_output() -> Value {
    let document = s::record(&[
        ("source", s::handle("src")),
        ("kind", kind_schema()),
        ("title", s::ref_text()),
        ("summary", s::ref_text()),
        ("published", day_schema()),
        ("effective", s::nullable(day_schema())),
        ("comments_close", s::nullable(day_schema())),
        ("tags", tags_schema()),
    ]);
    s::envelope(s::record(&[("documents", s::array(document, MOST))]))
}

pub const FEDERAL_REGISTER: Tool = Tool {
    name: "federal_register",
    phase: 3,
    read_only: true,
    open_world: false,
    mcp: Mcp::Yes,
    needs: &[],
    input: register_input,
    output: register_output,
    run: federal_register,
};

// ---- web_research ----

/// What the model writes, and what the dialog sends back once the user has confirmed or changed it. No free
/// text: a topic and a public scope from closed lists.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResearchInput {
    topic: ResearchTopic,
    state: Option<String>,
    county_fips: Option<String>,
    carrier: Option<Carrier>,
    year: Option<u16>,
}

/// A scope the closed schema and the bundled lists accept. A county must lie in the state when both are
/// given. `None` for anything else.
pub fn research_scope(input: Value) -> Option<ResearchArgs> {
    if !s::valid(&research_input(), &input) {
        return None;
    }
    let a: ResearchInput = args(input)?;
    let state = match a.state.as_deref() {
        Some(text) => Some(Usps::parse(text)?),
        None => None,
    };
    let county = match a.county_fips.as_deref() {
        Some(text) => Some(Fips::parse(text)?),
        None => None,
    };
    if let (Some(state), Some(county)) = (state, county) {
        let (_, of) = counties::find(&county.to_string())?;
        if of != state.to_string() {
            return None;
        }
    }
    let year = match a.year {
        Some(year) => Some(Year::new(year)?),
        None => None,
    };
    Some(ResearchArgs { topic: a.topic, state, county, carrier: a.carrier, year })
}

/// The proposal the turn stores while the dialog is open. The model never sees it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Proposal {
    pub status: Status,
    pub scope: ResearchArgs,
}

/// One cited page: its title and the snippet the search returned, both the page's own text and untrusted.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Found {
    pub title: RefText,
    pub source: Handle,
    pub snippet: RefText,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WebResults {
    pub results: Vec<Found>,
}

wire_types!(Proposal, Found, WebResults);

/// Checks the scope and proposes the search. With the switch off on this device it is `unavailable`, and
/// nothing waits.
fn web_research(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(scope) = research_scope(input) else { return refuse(Code::InvalidInput) };
    if !research::on(ctx.db())? {
        return unavailable::<WebResults>(ctx, as_of(ctx.today));
    }
    Ok(Sent::of(&Proposal { status: Status::Ready, scope }))
}

/// The result the model gets after Search: each allowed citation as a source chip with its host's tier, and
/// its title and snippet cleaned and marked untrusted.
pub fn research_results(ctx: &Ctx, found: &[Cited]) -> Result<Sent> {
    let mut results = vec![];
    for cited in found {
        let label = clean(Public::Name, &cited.host);
        let source = ctx.source(&cited.url, SourceKind::Web, cited.tier, label)?;
        let title = if cited.title.trim().is_empty() { &cited.host } else { &cited.title };
        results.push(Found {
            title: clean(Public::NewsTitle, title),
            source,
            snippet: clean(Public::NewsSummary, &cited.snippet),
        });
    }
    Ok(ctx.envelope(Outcome::Ok, as_of(ctx.today), Some(WebResults { results })))
}

fn research_input() -> Value {
    let carriers: Vec<&str> = Carrier::ALL.iter().map(|c| c.id()).collect();
    s::object(
        &[
            ("topic", s::one_of(TOPICS)),
            ("state", s::usps()),
            ("county_fips", s::fips()),
            ("carrier", s::one_of(&carriers)),
            ("year", s::year()),
        ],
        &["topic"],
    )
}

fn research_output() -> Value {
    let found =
        s::record(&[("title", s::ref_text()), ("source", s::handle("src")), ("snippet", s::ref_text())]);
    let results = s::envelope(s::record(&[("results", s::array(found, research::MAX_TOTAL_RESULTS))]));
    // Cancel answers `{"status": "declined"}`.
    json!({ "oneOf": [results, s::object(&[("status", json!({ "const": "declined" }))], &["status"])] })
}

pub const WEB_RESEARCH: Tool = Tool {
    name: "web_research",
    phase: 3,
    // It waits for the user like an action, and reaches past the device once they confirm.
    read_only: false,
    open_world: true,
    mcp: Mcp::No,
    needs: &["market_news"],
    input: research_input,
    output: research_output,
    run: web_research,
};

#[cfg(test)]
mod tests;
