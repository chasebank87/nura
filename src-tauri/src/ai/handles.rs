//! The handle map: mints, stores and resolves the handles of one conversation (spec §4.5, `tools.md` §2).
//!
//! A handle is a prefix and six random base32 characters, unique within its conversation. The model sees
//! only the handle; the map holds what it points at, as record ids or a figure spec, never a value. Rows
//! are kept in `ai_handle` through `records::assistant`, so they sync with the conversation.
//!
//! A handle that stands for a record about one person is made only by the user: a composer chip, "Ask
//! Nura about this", or a swap the redactor offers. A tool that tries to mint one gets an error.

use serde::Serialize;
use serde_json::{Value, json};

use super::wire::{Handle, Prefix};
use crate::{
    error::AppError,
    records::{
        Batch, Row,
        assistant::{self, Flags},
    },
    row,
};

/// Who made a handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    User,
    Tool,
}

impl Origin {
    fn text(self) -> &'static str {
        match self {
            Origin::User => "user",
            Origin::Tool => "tool",
        }
    }
}

/// The path a mint came by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Minter {
    /// The user picked a record with @ in the composer.
    Chip,
    /// The user tapped "Ask Nura about this" on a record.
    AskAbout,
    /// The user accepted a swap the redactor offered, or typed a ZIP.
    Redactor,
    /// A tool result.
    Tool,
}

impl Minter {
    pub fn origin(self) -> Origin {
        match self {
            Minter::Tool => Origin::Tool,
            _ => Origin::User,
        }
    }
}

/// A frozen set of one kind of record, or a row view of one (`tools.md` §2.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Set {
    /// The kind of record in the set.
    pub member_kind: Prefix,
    /// The members when the set was made, in its sort order. They don't change after.
    pub members: Vec<String>,
    /// The flattened, canonical predicates that built it, the parent's included.
    pub lineage: Vec<String>,
    /// The sort key the set was made with.
    pub sort: Option<String>,
    /// Its count was withheld.
    pub withheld: bool,
    /// Its ancestry has a scope about one person.
    pub person_scoped: bool,
    /// For a row view: the parent set and the call that made it.
    pub scope: Option<String>,
}

/// One figure in one tool result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Figure {
    /// The tool call whose result holds the figure.
    pub result: String,
    pub entity: String,
    pub period: String,
    pub unit: String,
    /// For a book figure: the tool, measure, part, scope, period and predicates that made it, so
    /// `figure_set` can make its records again (`tools.md` §7.1).
    pub spec: Option<Value>,
}

/// What a handle stands for.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// One record, by id: a person, policy, task, activity, plan, plan type, activity type, event,
    /// folder or document, or an app-state row such as a Trash batch or a backup.
    Record(String),
    /// A value of the agent's that has no record of its own: a carrier label, a venue, a typed ZIP or a
    /// task group's key.
    Value(String),
    Set(Set),
    /// A chart's exact figures, frozen when it was made.
    Chart {
        figures: Value,
        as_of: String,
    },
    Figure(Figure),
    /// A key in the local source registry.
    Source(String),
    /// A sales-plan proposal's horizon, focus and daily cap.
    Proposal(Value),
    /// The `ai_comparison` row of a plan comparison.
    Comparison(String),
}

/// A resolved handle.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub handle: Handle,
    pub origin: Origin,
    pub target: Target,
    /// The `ai_handle` row. It stays on the device.
    id: String,
}

/// Why a handle can't be made or used. The tool gets the code, never a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum HandleError {
    /// Not a handle of this conversation.
    UnknownHandle,
    /// A handle of another kind than the call needs.
    WrongKind,
    /// Only the user introduces a record about a person.
    UserOnly,
    /// The user doesn't make this kind of handle.
    ToolOnly,
    /// A conversation for public plan data takes no chips and no person handles.
    PublicOnly,
    /// The handle can't hold this kind of target.
    WrongTarget,
    /// The record it points at is in Trash or gone.
    Unavailable,
    #[serde(skip)]
    Vault(AppError),
}

impl From<AppError> for HandleError {
    fn from(error: AppError) -> Self {
        HandleError::Vault(error)
    }
}

pub type Result<T> = std::result::Result<T, HandleError>;

/// Kinds that only the user mints.
const USER_ONLY: &[Prefix] = &[
    Prefix::Person,
    Prefix::Policy,
    Prefix::Task,
    Prefix::Activity,
    Prefix::Folder,
    Prefix::Document,
    Prefix::Zip,
];

/// Kinds the user may mint as well as tools.
const EITHER: &[Prefix] = &[
    Prefix::Plan,
    Prefix::PlanType,
    Prefix::ActivityType,
    Prefix::CarrierLabel,
    Prefix::Event,
    Prefix::Venue,
];

/// Kinds that always name one customer, so a user's handle of one makes the conversation about a person.
const ONE_PERSON: &[Prefix] = &[Prefix::Person, Prefix::Policy, Prefix::Task, Prefix::Activity];

/// The record table a record handle points into, when it has one.
fn table_of(prefix: Prefix) -> Option<&'static str> {
    Some(match prefix {
        Prefix::Person => "customer",
        Prefix::Policy => "policy",
        Prefix::Task => "task",
        Prefix::Activity => "activity",
        Prefix::Plan => "plan",
        Prefix::PlanType => "plan_type",
        Prefix::ActivityType => "activity_type",
        Prefix::Event => "event",
        Prefix::Folder => "folder",
        Prefix::Document => "document",
        _ => return None,
    })
}

/// Whether a handle of this kind can hold the target.
fn fits(prefix: Prefix, target: &Target) -> bool {
    use Prefix::*;
    match target {
        Target::Record(_) => {
            table_of(prefix).is_some()
                || matches!(
                    prefix,
                    TrashBatch | Backup | Snapshot | ReplacedVault | Device | Egress | ReleaseReview
                )
        }
        Target::Value(_) => matches!(prefix, CarrierLabel | Venue | Zip | TaskGroup),
        Target::Set(_) => prefix == Set,
        Target::Chart { .. } => prefix == Chart,
        Target::Figure(_) => prefix == Figure,
        Target::Source(_) => prefix == Source,
        Target::Proposal(_) => prefix == Proposal,
        Target::Comparison(_) => prefix == Comparison,
    }
}

/// Six random base32 characters.
fn random_code() -> std::result::Result<[u8; 6], AppError> {
    let mut bytes = [0u8; 6];
    getrandom::getrandom(&mut bytes).map_err(|_| AppError::Storage)?;
    Ok(assistant::code_of(bytes))
}

/// How many draws a mint tries before it gives up. A conversation would need about a billion handles
/// before one draw in two is taken.
const DRAWS: usize = 64;

/// The handles of one conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandleMap {
    conversation: String,
}

impl HandleMap {
    pub fn new(conversation: &str) -> Self {
        HandleMap { conversation: conversation.to_owned() }
    }

    /// Makes a handle for `target` and stores it in the batch. The origin rule and the conversation's
    /// flags are checked first. A user's handle that names one customer sets `has_person`.
    pub fn mint(&self, batch: &Batch, by: Minter, prefix: Prefix, target: Target) -> Result<Handle> {
        self.mint_as(batch, by, prefix, target, random_code)
    }

    pub(in crate::ai) fn mint_as(
        &self,
        batch: &Batch,
        by: Minter,
        prefix: Prefix,
        target: Target,
        mut code: impl FnMut() -> std::result::Result<[u8; 6], AppError>,
    ) -> Result<Handle> {
        let flags = assistant::flags(&batch.tx, &self.conversation)?;
        self.allowed(by, prefix, &target, flags)?;
        if let (Target::Record(id), Some(table)) = (&target, table_of(prefix))
            && !assistant::is_live(&batch.tx, table, id)?
        {
            return Err(HandleError::Unavailable);
        }
        let mut free = None;
        for _ in 0..DRAWS {
            let handle = Handle::minted(prefix, code()?).ok_or(AppError::Storage)?;
            if !assistant::handle_taken(&batch.tx, &self.conversation, &handle.to_string())? {
                free = Some(handle);
                break;
            }
        }
        let handle = free.ok_or(AppError::Storage)?;
        let origin = by.origin();
        let mut row = row! {
            "conversation_id" => self.conversation,
            "handle" => handle.to_string(),
            "kind" => prefix.text(),
            "origin" => origin.text(),
        };
        let chart = store(&mut row, &target);
        let id = assistant::add_handle(batch, row)?;
        if let Some((figures, as_of)) = chart {
            assistant::add_chart(batch, &id, figures, as_of)?;
        }
        if origin == Origin::User && !flags.has_person && self.names_one_person(batch, prefix, &target)? {
            assistant::mark_has_person(batch, &self.conversation)?;
        }
        Ok(handle)
    }

    fn allowed(&self, by: Minter, prefix: Prefix, target: &Target, flags: Flags) -> Result<()> {
        if !fits(prefix, target) {
            return Err(HandleError::WrongTarget);
        }
        match by.origin() {
            Origin::Tool if USER_ONLY.contains(&prefix) => Err(HandleError::UserOnly),
            Origin::User if !USER_ONLY.contains(&prefix) && !EITHER.contains(&prefix) => {
                Err(HandleError::ToolOnly)
            }
            // A ZIP comes only from the user's own text.
            Origin::User if prefix == Prefix::Zip && by != Minter::Redactor => Err(HandleError::ToolOnly),
            Origin::User if flags.public_only && prefix != Prefix::Zip => Err(HandleError::PublicOnly),
            _ => Ok(()),
        }
    }

    /// Whether a user's handle names exactly one customer. A set never counts, whatever its size.
    fn names_one_person(&self, batch: &Batch, prefix: Prefix, target: &Target) -> Result<bool> {
        let Target::Record(id) = target else { return Ok(false) };
        Ok(match prefix {
            p if ONE_PERSON.contains(&p) => true,
            Prefix::Event => assistant::meeting_with_customer(&batch.tx, id)?,
            Prefix::Document => assistant::document_with_customer(&batch.tx, id)?,
            _ => false,
        })
    }

    /// Whether a handle used as a scope makes a set `person_scoped` (`tools.md` §5.3 item 7a): a user's
    /// `p_`, `pol_`, `t_` or `a_`, a user's `e_` of a meeting with a customer, or a `d_` linked to one.
    pub fn person_scope(&self, db: &rusqlite::Connection, entry: &Entry) -> Result<bool> {
        let Target::Record(id) = &entry.target else { return Ok(false) };
        if entry.origin != Origin::User {
            return Ok(false);
        }
        Ok(match entry.handle.prefix() {
            p if ONE_PERSON.contains(&p) => true,
            Prefix::Event => assistant::meeting_with_customer(db, id)?,
            Prefix::Document => assistant::document_with_customer(db, id)?,
            _ => false,
        })
    }

    /// Finds a handle of this conversation as the model wrote it. A handle of another conversation, or of
    /// another kind than `kind`, is a tool error.
    pub fn resolve(&self, db: &rusqlite::Connection, text: &str, kind: Prefix) -> Result<Entry> {
        let handle = Handle::parse(text).ok_or(HandleError::UnknownHandle)?;
        let row = assistant::handle(db, &self.conversation, &handle.to_string())?
            .ok_or(HandleError::UnknownHandle)?;
        if handle.prefix() != kind || row["kind"].as_str() != Some(kind.text()) {
            return Err(HandleError::WrongKind);
        }
        let id = row["id"].as_str().ok_or(AppError::Storage)?.to_owned();
        let origin = if row["origin"] == "user" { Origin::User } else { Origin::Tool };
        let target = load(db, kind, &row, &id)?;
        Ok(Entry { handle, origin, target, id })
    }

    /// The live records a handle points at, read again before anything renders or acts on it. A handle of
    /// one record whose record is in Trash or gone is `Unavailable`; a set drops members that are.
    pub fn recheck(&self, db: &rusqlite::Connection, entry: &Entry) -> Result<Vec<String>> {
        match &entry.target {
            Target::Record(id) => match table_of(entry.handle.prefix()) {
                Some(table) if !assistant::is_live(db, table, id)? => Err(HandleError::Unavailable),
                _ => Ok(vec![id.clone()]),
            },
            Target::Set(set) => {
                let Some(table) = table_of(set.member_kind) else { return Ok(set.members.clone()) };
                let mut live = vec![];
                for id in &set.members {
                    if assistant::is_live(db, table, id)? {
                        live.push(id.clone());
                    }
                }
                Ok(live)
            }
            _ => Ok(vec![]),
        }
    }
}

/// Fills the columns of `target` into a new `ai_handle` row. Returns a chart's figures, which go in
/// `ai_chart`.
fn store<'a>(row: &mut Row, target: &'a Target) -> Option<(&'a Value, &'a str)> {
    let mut put = |column: &str, value: Value| {
        row.insert(column.to_owned(), value);
    };
    match target {
        Target::Record(id) => put("records", json!([id]).to_string().into()),
        Target::Value(value) | Target::Source(value) | Target::Comparison(value) => {
            put("spec", value.clone().into())
        }
        Target::Proposal(spec) => put("spec", spec.to_string().into()),
        Target::Set(set) => {
            put("records", json!(set.members).to_string().into());
            put("member_kind", set.member_kind.text().into());
            put("lineage", json!(set.lineage).to_string().into());
            put("sort", set.sort.clone().map_or(Value::Null, Value::String));
            put("withheld", set.withheld.into());
            put("person_scoped", set.person_scoped.into());
            put("scope", set.scope.clone().map_or(Value::Null, Value::String));
        }
        Target::Figure(f) => {
            let mut figure =
                json!({"result": f.result, "entity": f.entity, "period": f.period, "unit": f.unit});
            if let Some(spec) = &f.spec {
                figure["spec"] = spec.clone();
            }
            put("figure", figure.to_string().into());
        }
        Target::Chart { figures, as_of } => return Some((figures, as_of)),
    }
    None
}

/// Reads the target of a stored handle back.
fn load(db: &rusqlite::Connection, kind: Prefix, row: &Row, id: &str) -> Result<Target> {
    let text = |column: &str| row.get(column).and_then(Value::as_str).map(str::to_owned);
    let json = |column: &str| -> Result<Value> {
        let raw = text(column).ok_or(AppError::Storage)?;
        Ok(serde_json::from_str(&raw).map_err(|_| AppError::Storage)?)
    };
    let strings = |value: Value| -> Result<Vec<String>> {
        Ok(serde_json::from_value(value).map_err(|_| AppError::Storage)?)
    };
    let spec = || text("spec").ok_or(HandleError::Vault(AppError::Storage));
    Ok(match kind {
        Prefix::Set => Target::Set(Set {
            member_kind: text("member_kind")
                .as_deref()
                .and_then(Prefix::from_text)
                .ok_or(AppError::Storage)?,
            members: strings(json("records")?)?,
            lineage: strings(json("lineage")?)?,
            sort: text("sort"),
            withheld: row["withheld"] == 1,
            person_scoped: row["person_scoped"] == 1,
            scope: text("scope"),
        }),
        Prefix::Chart => {
            let (figures, as_of) = assistant::chart(db, id)?.ok_or(HandleError::Unavailable)?;
            Target::Chart { figures, as_of }
        }
        Prefix::Figure => {
            let figure = json("figure")?;
            let part = |name: &str| figure[name].as_str().map(str::to_owned).ok_or(AppError::Storage);
            Target::Figure(Figure {
                result: part("result")?,
                entity: part("entity")?,
                period: part("period")?,
                unit: part("unit")?,
                spec: figure.get("spec").cloned(),
            })
        }
        Prefix::Source => Target::Source(spec()?),
        Prefix::Proposal => Target::Proposal(json("spec")?),
        Prefix::Comparison => Target::Comparison(spec()?),
        Prefix::CarrierLabel | Prefix::Venue | Prefix::Zip | Prefix::TaskGroup => Target::Value(spec()?),
        _ => {
            let ids = strings(json("records")?)?;
            Target::Record(ids.into_iter().next().ok_or(AppError::Storage)?)
        }
    })
}

#[cfg(test)]
mod tests;
