//! The actions (spec §7.4, `tools.md` §10). An action never runs when the model calls it. Its `run` checks
//! the arguments and works out the effect, the preview, which the turn stores before it ends with "waiting
//! for your confirmation". The page shows the effect in a dialog, with real names read on the device. Only
//! after Confirm does `apply` write anything, after reading every person's rules again.
//!
//! - `create_tasks` and `export_mailing` run `contact_gate` for each person, and `create_tasks` then runs
//!   `oep_guard` for the due date. Each group (who is included, and who is left out for each reason) gets a
//!   frozen `s_` set and a count under the release rules: a group of 1 to 10 is `{"lt": 11}`, and then the
//!   other groups are withheld, so the target's count can't give it away. A withheld target, or one record,
//!   gives withheld groups.
//! - Confirm binds to the frozen set: only people the dialog showed as included can get a task, and only
//!   if their rules still allow it. A task per person goes in one `Batch` labelled "Nura", so it shows in
//!   undo and history.
//! - The model gets back `{"status": "confirmed" | "declined"}`, with the groups' counts for the two
//!   actions that have them.
//! - `log_activity` opens Quick Log, and the exports end in the save panel. The page does those with the
//!   commands it already has; nothing here reads a name.
//! - `email_report` and `export_retirement_pdf` end in the email dialog or the save panel. The model never
//!   sees the recipient, the agent's address, the subject, the body or the PDF, and never picks a customer
//!   field for the retirement report: `email_report` may only preselect a few, with the client list off.
//! - `restore_from_trash` and `undo` come after the rest of phase 2.

use std::collections::BTreeMap;

use chrono::{Datelike, Days, NaiveDate};
use rusqlite::{Connection, types::Value as V};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Code, Ctx, Mcp, Tool, args,
    book::span,
    find::{Found, Tally, row_ref, tally_schema},
    kinds::period_of,
    refuse, schema as s,
};
use crate::{
    ai::{
        agg::{self, Ask, Count, Exact, K, Ledger, Link, Unit, When},
        compliance::{
            Contact, Coverage, Gate, Hold, Intent, MA_OEP, Oep, contact_gate, oep_guard, oep_themed,
        },
        handles::{HandleError, HandleMap, Set, Target},
        lint,
        outbound::Sent,
        project,
        wire::{Period, Prefix, wire_types},
    },
    error::{AppError, Result},
    records::{Batch, assistant, assistant::Ledger as Which, consent::Channel, parse_date, tasks},
    row,
};

/// How a preview or an answer stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// The preview, stored while the user decides. The model never sees it.
    Ready,
    Confirmed,
    Declined,
}

/// Why a person is left out (`tools.md` §10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    DoNotContact,
    /// Permission is recorded, for other channels.
    Channel,
    Unknown,
    Unverified,
    /// Denied, or a refusal not yet verified.
    Denied,
    /// They already have an open task with this title and purpose.
    Duplicate,
    /// Uncertain: "Check before contacting". Nothing is done for them.
    CheckFirst,
    /// They may have changed plans in the AEP, and it is the OEP (42 CFR 422.62(a)(3)).
    Oep,
    /// A former member is never contacted as service.
    FormerMember,
}

impl Reason {
    pub fn name(self) -> &'static str {
        match self {
            Reason::DoNotContact => "do_not_contact",
            Reason::Channel => "channel",
            Reason::Unknown => "unknown",
            Reason::Unverified => "unverified",
            Reason::Denied => "denied",
            Reason::Duplicate => "duplicate",
            Reason::CheckFirst => "check_first",
            Reason::Oep => "oep",
            Reason::FormerMember => "former_member",
        }
    }
}

/// The groups of a task preview, always all of them, so the shape never says who was there.
pub const TASK_REASONS: &[Reason] = &[
    Reason::DoNotContact,
    Reason::Channel,
    Reason::Unknown,
    Reason::Unverified,
    Reason::Denied,
    Reason::Duplicate,
    Reason::CheckFirst,
    Reason::Oep,
    Reason::FormerMember,
];

/// The groups of a mailing preview.
pub const MAIL_REASONS: &[Reason] =
    &[Reason::DoNotContact, Reason::Channel, Reason::Unknown, Reason::Unverified, Reason::Denied];

/// The groups of a draft preview. A draft is never a duplicate: nothing is written.
pub const DRAFT_REASONS: &[Reason] = &[
    Reason::DoNotContact,
    Reason::Channel,
    Reason::Unknown,
    Reason::Unverified,
    Reason::Denied,
    Reason::CheckFirst,
    Reason::Oep,
    Reason::FormerMember,
];

/// Who is included and who is left out, each as a set and a count.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Split {
    pub included: Found,
    pub left_out_by_reason: BTreeMap<Reason, Found>,
}

/// A preview, or what the model gets back.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Answer {
    pub status: Status,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub split: Option<Split>,
}

wire_types!(Status, Reason, Split, Answer);

/// The groups before they get handles. Ids stay on the device.
#[derive(Debug, Clone, PartialEq)]
pub struct Groups {
    pub action: &'static str,
    pub member: Prefix,
    pub included: Vec<String>,
    pub left_out: BTreeMap<Reason, Vec<String>>,
    pub reasons: &'static [Reason],
    /// The target's count was withheld, or it is one record.
    pub withheld: bool,
    pub person_scoped: bool,
    pub lineage: Vec<String>,
}

impl Groups {
    fn new(action: &'static str, member: Prefix, reasons: &'static [Reason], target: &Candidates) -> Self {
        Groups {
            action,
            member,
            included: vec![],
            left_out: BTreeMap::new(),
            reasons,
            withheld: target.withheld,
            person_scoped: target.person_scoped,
            lineage: target.lineage.clone(),
        }
    }

    fn put(&mut self, id: &str, placed: Placed) {
        match placed {
            Placed::In => self.included.push(id.to_owned()),
            Placed::Out(reason) => self.left_out.entry(reason).or_default().push(id.to_owned()),
            Placed::Gone => {}
        }
    }

    /// Every left-out person, by reason, including reasons with nobody.
    pub fn out(&self, reason: Reason) -> &[String] {
        self.left_out.get(&reason).map_or(&[], Vec::as_slice)
    }
}

fn small(n: usize) -> bool {
    (1..K as usize).contains(&n)
}

/// Mints each group's set and count. A group of 1 to 10 shows as `{"lt": 11}`, and then the other groups
/// that aren't empty are withheld: with the target's count they would give it away. With `ledger`, as for
/// the counts the model gets back, each count also goes through the complement rule and the conversation's
/// release ledger (`tools.md` §5.3), keyed as the target's `find` count with the group as one more
/// predicate, so two actions on sets that differ by a few people can't be subtracted.
pub fn split(ctx: &Ctx, g: &Groups, ledger: bool) -> Result<Split> {
    let mut sizes = vec![g.included.len()];
    sizes.extend(g.reasons.iter().map(|r| g.out(*r).len()));
    let any_small = sizes.iter().any(|n| small(*n));
    let base = sizes.iter().sum::<usize>() as u64;
    let mut kept = match ledger {
        true => Some((
            Ledger::load(ctx.db(), Which::Conversation(&ctx.conversation))?,
            agg::pin(ctx.batch, &ctx.conversation, ctx.today)?.id,
        )),
        false => None,
    };
    let mut count = |name: &str, n: usize| -> Count {
        if g.withheld || (any_small && n >= K as usize) {
            return Count::Withheld;
        }
        let Some((ledger, snapshot)) = kept.as_mut() else { return Count::Released(agg::under_k(n as u64)) };
        let term = format!("{}={name}", g.action);
        let ask = Ask {
            tool: g.action.into(),
            measure: "customers".into(),
            path: String::new(),
            scope: "book".into(),
            part: "value".into(),
            unit: Unit::People,
            snapshot: snapshot.clone(),
            by: vec![],
            filters: vec![],
            terms: g.lineage.iter().cloned().chain([term.clone()]).collect(),
            when: When::Period(Period::Ytd),
            link: Link::Person,
            base,
            withheld: false,
            person_scoped: false,
            has_person: ctx.flags.has_person,
        };
        // The parent with the group's predicate dropped is the target; other parents aren't known here.
        let parent = |rest: &[String]| if rest.contains(&term) { u64::MAX } else { base };
        match agg::count(ledger, &ask, Exact::new(vec![], n as u64, n as u64), parent) {
            Ok((count, _)) => count,
            Err(_) => Count::Withheld,
        }
    };
    let mut mint = |name: &str, members: &[String]| -> Result<Found> {
        let count = count(name, members.len());
        let released = matches!(count, Count::Released(cell) if cell.value().is_some());
        let mut lineage = g.lineage.clone();
        lineage.push(format!("{}={name}", g.action));
        let set = Set {
            member_kind: g.member,
            members: members.to_vec(),
            lineage,
            sort: None,
            withheld: !released,
            person_scoped: g.person_scoped,
            scope: None,
        };
        Ok(Found { set: ctx.mint(Prefix::Set, Target::Set(set))?, count: Tally::Count(count) })
    };
    let included = mint("included", &g.included)?;
    let mut left_out_by_reason = BTreeMap::new();
    for reason in g.reasons {
        left_out_by_reason.insert(*reason, mint(reason.name(), g.out(*reason))?);
    }
    drop(mint);
    if let Some((mut ledger, _)) = kept {
        ledger.save(ctx.batch, Which::Conversation(&ctx.conversation))?;
    }
    Ok(Split { included, left_out_by_reason })
}

// MARK: targets

/// The records an action is about, and what the release rules know of them.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidates {
    pub ids: Vec<String>,
    pub withheld: bool,
    pub person_scoped: bool,
    pub lineage: Vec<String>,
}

fn code_of(error: HandleError) -> Code {
    match error {
        HandleError::Vault(_) => Code::ToolFailed,
        _ => Code::UnknownHandle,
    }
}

/// Resolves `s_`, a record handle of `kind` or a row ref, to the live records of `kind`. A set is read as
/// it was frozen, less members now in Trash. One record is always withheld.
fn target_of(
    db: &Connection,
    map: &HandleMap,
    text: &str,
    kind: Prefix,
) -> std::result::Result<Candidates, Code> {
    if text.contains('#') {
        let (of, id, view) = row_ref(db, map, text)?;
        if of.prefix() != kind {
            return Err(Code::InvalidInput);
        }
        return Ok(Candidates { ids: vec![id], withheld: true, person_scoped: true, lineage: view.lineage });
    }
    let prefix = text.split_once('_').and_then(|(p, _)| Prefix::from_text(p)).ok_or(Code::InvalidInput)?;
    let entry = map.resolve(db, text, prefix).map_err(code_of)?;
    let live = map.recheck(db, &entry).map_err(code_of)?;
    match &entry.target {
        Target::Set(set) if set.member_kind == kind => Ok(Candidates {
            ids: live,
            withheld: set.withheld,
            person_scoped: set.person_scoped,
            lineage: set.lineage.clone(),
        }),
        Target::Record(_) if prefix == kind => {
            Ok(Candidates { ids: live, withheld: true, person_scoped: true, lineage: vec![] })
        }
        _ => Err(Code::InvalidInput),
    }
}

/// The members of a set this conversation minted, as frozen.
fn members(db: &Connection, map: &HandleMap, handle: Option<&str>) -> Result<Vec<String>> {
    let Some(handle) = handle else { return Ok(vec![]) };
    match map.resolve(db, handle, Prefix::Set) {
        Ok(entry) => match entry.target {
            Target::Set(set) => Ok(set.members),
            _ => Ok(vec![]),
        },
        Err(HandleError::Vault(e)) => Err(e),
        Err(_) => Ok(vec![]),
    }
}

// MARK: people

/// Where one person goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placed {
    In,
    Out(Reason),
    /// In Trash or gone since the set was made. They are in no group.
    Gone,
}

fn reason_of(hold: Hold) -> Reason {
    match hold {
        Hold::DoNotContact => Reason::DoNotContact,
        Hold::Denied | Hold::Refused => Reason::Denied,
        Hold::Channel => Reason::Channel,
        Hold::Unknown => Reason::Unknown,
        Hold::Unverified => Reason::Unverified,
        Hold::FormerMember => Reason::FormerMember,
        Hold::NoCallPermission => Reason::CheckFirst,
    }
}

fn gate_of(gate: Gate) -> Placed {
    match gate {
        Gate::Allowed => Placed::In,
        Gate::Blocked(hold) => Placed::Out(reason_of(hold)),
        Gate::Review(hold) => {
            Placed::Out(if hold == Hold::NoCallPermission { Reason::CheckFirst } else { reason_of(hold) })
        }
    }
}

// MARK: create_tasks

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Purpose {
    Service,
    Outreach,
    FollowUp,
}

impl Purpose {
    /// The task's purpose, and its intent in the table of spec §11.1.
    fn of(self) -> (&'static str, Intent) {
        match self {
            Purpose::Service => ("service", Intent::Service),
            Purpose::Outreach => ("outreach", Intent::Outreach),
            Purpose::FollowUp => ("follow_up", Intent::FollowUp),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateTasks {
    target: String,
    title: String,
    due: String,
    purpose: Purpose,
    channel: Option<Channel>,
}

/// The token characters, which no action string may hold (`tools.md` §3.4 rule 4).
fn has_token(text: &str) -> bool {
    text.contains(['⟦', '⟧'])
}

/// The key that finds a person's open task of the same batch, as group tasks use.
fn task_key(title: &str) -> String {
    title.trim().to_lowercase()
}

/// Whether a day is in the MA open enrollment period of its year.
fn in_ma_oep(day: NaiveDate) -> bool {
    day.month() <= MA_OEP.1.0
}

impl CreateTasks {
    fn checked(input: Value) -> std::result::Result<(Self, NaiveDate), Code> {
        let a = args::<CreateTasks>(input).ok_or(Code::InvalidInput)?;
        let due = parse_date(&a.due).ok_or(Code::InvalidInput)?;
        if a.title.trim().is_empty() || has_token(&a.title) {
            return Err(Code::InvalidInput);
        }
        let (_, intent) = a.purpose.of();
        if intent != Intent::Service && a.channel.is_none() {
            return Err(Code::ChannelRequired);
        }
        if intent != Intent::Service && in_ma_oep(due) && oep_themed(&a.title) {
            return Err(Code::OepThemed);
        }
        Ok((a, due))
    }

    /// Where one person goes: `contact_gate`, then `oep_guard` for the due date, then an open task of the
    /// same batch.
    fn place(&self, db: &Connection, id: &str, due: NaiveDate) -> Result<Placed> {
        let Some(person) = Contact::read(db, id)? else { return Ok(Placed::Gone) };
        let (purpose, intent) = self.purpose.of();
        let gate = gate_of(contact_gate(&person, intent, self.channel, None));
        if gate != Placed::In {
            return Ok(gate);
        }
        match oep_guard(due, intent, None, &Coverage::read(db, id)?) {
            Oep::Removed(_) => return Ok(Placed::Out(Reason::Oep)),
            Oep::CheckFirst(_) => return Ok(Placed::Out(Reason::CheckFirst)),
            Oep::Pass => {}
        }
        if tasks::has_open(db, id, "batch", &task_key(&self.title), purpose)? {
            return Ok(Placed::Out(Reason::Duplicate));
        }
        Ok(Placed::In)
    }
}

fn create_tasks(ctx: &Ctx, input: Value) -> Result<Sent> {
    let (a, due) = match CreateTasks::checked(input) {
        Ok(checked) => checked,
        Err(code) => return refuse(code),
    };
    let target = match target_of(ctx.db(), &ctx.map, &a.target, Prefix::Person) {
        Ok(target) => target,
        Err(code) => return refuse(code),
    };
    let mut groups = Groups::new("create_tasks", Prefix::Person, TASK_REASONS, &target);
    for id in dedup(&target.ids) {
        groups.put(&id, a.place(ctx.db(), &id, due)?);
    }
    Ok(Sent::of(&Answer { status: Status::Ready, split: Some(split(ctx, &groups, false)?) }))
}

fn dedup(ids: &[String]) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    ids.iter().filter(|id| seen.insert(id.as_str())).cloned().collect()
}

/// After Confirm: only the people the dialog showed as included, and only those whose rules still allow
/// it, get a task. Everyone else keeps the group the dialog showed, or goes to the one they fall in now.
fn apply_tasks(
    db: &mut Connection,
    conversation: &str,
    w: &Waiting,
    alive: &dyn Fn() -> bool,
) -> Result<Applied> {
    let (a, due) = CreateTasks::checked(w.args.clone()).map_err(|_| AppError::Storage)?;
    let map = HandleMap::new(conversation);
    let target = target_of(db, &map, &a.target, Prefix::Person).map_err(|_| AppError::NotFound)?;
    let shown = members(db, &map, w.preview["included"]["set"].as_str())?;
    let mut groups = Groups::new("create_tasks", Prefix::Person, TASK_REASONS, &target);
    for reason in TASK_REASONS {
        for id in members(db, &map, w.preview["left_out_by_reason"][reason.name()]["set"].as_str())? {
            groups.put(&id, Placed::Out(*reason));
        }
    }
    let (purpose, _) = a.purpose.of();
    let batch = Batch::begin(db, "Nura")?;
    for id in dedup(&shown) {
        let placed = a.place(&batch.tx, &id, due)?;
        if placed == Placed::In {
            let task = row! {
                "title" => a.title.trim(), "due_date" => a.due.as_str(), "purpose" => purpose,
                "customer_id" => id.as_str(), "is_follow_up" => i64::from(purpose == "follow_up"),
            };
            tasks::create(&batch, task, Some(("batch", &task_key(&a.title))))?;
        }
        groups.put(&id, placed);
    }
    // A lock while the dialog was open, or while this ran, keeps nothing.
    if !alive() {
        return Err(AppError::Locked);
    }
    let receipt = batch.commit(None)?;
    Ok(Applied { groups: Some(groups), batch: Some(receipt.batch) })
}

// MARK: export_mailing

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mailing {
    target: String,
}

fn mail_place(db: &Connection, id: &str) -> Result<Placed> {
    let Some(person) = Contact::read(db, id)? else { return Ok(Placed::Gone) };
    Ok(gate_of(contact_gate(&person, Intent::Outreach, Some(Channel::Mail), None)))
}

fn mailing_groups(db: &Connection, map: &HandleMap, input: Value) -> std::result::Result<Groups, Code> {
    let a = args::<Mailing>(input).ok_or(Code::InvalidInput)?;
    let target = target_of(db, map, &a.target, Prefix::Person)?;
    let mut groups = Groups::new("export_mailing", Prefix::Person, MAIL_REASONS, &target);
    for id in dedup(&target.ids) {
        groups.put(&id, mail_place(db, &id).map_err(|_| Code::ToolFailed)?);
    }
    Ok(groups)
}

fn export_mailing(ctx: &Ctx, input: Value) -> Result<Sent> {
    match mailing_groups(ctx.db(), &ctx.map, input) {
        Ok(groups) => {
            Ok(Sent::of(&Answer { status: Status::Ready, split: Some(split(ctx, &groups, false)?) }))
        }
        Err(code) => refuse(code),
    }
}

/// The mailing as it stands on Confirm: the people the dialog showed as included that the gate still
/// allows. The page saves the file with `mailing_export`, which also leaves out anyone with no address.
fn mailing_now(db: &Connection, conversation: &str, w: &Waiting) -> Result<Groups> {
    let map = HandleMap::new(conversation);
    let a = args::<Mailing>(w.args.clone()).ok_or(AppError::Storage)?;
    let target = target_of(db, &map, &a.target, Prefix::Person).map_err(|_| AppError::NotFound)?;
    let mut groups = Groups::new("export_mailing", Prefix::Person, MAIL_REASONS, &target);
    for reason in MAIL_REASONS {
        for id in members(db, &map, w.preview["left_out_by_reason"][reason.name()]["set"].as_str())? {
            groups.put(&id, Placed::Out(*reason));
        }
    }
    for id in members(db, &map, w.preview["included"]["set"].as_str())? {
        groups.put(&id, mail_place(db, &id)?);
    }
    Ok(groups)
}

// MARK: draft_message

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct DraftArgs {
    target: String,
    channel: lint::Channel,
    purpose: lint::Purpose,
    template: String,
}

/// Where one person goes for a draft: `contact_gate` on the draft's channel (a letter as mail) with the
/// intent its purpose maps to, then `oep_guard` for today. The renderer checks both again.
fn draft_place(db: &Connection, id: &str, a: &DraftArgs, today: NaiveDate) -> Result<Placed> {
    let Some(person) = Contact::read(db, id)? else { return Ok(Placed::Gone) };
    let intent = a.purpose.intent();
    let gate = gate_of(contact_gate(&person, intent, Some(a.channel.contact()), None));
    if gate != Placed::In {
        return Ok(gate);
    }
    Ok(match oep_guard(today, intent, None, &Coverage::read(db, id)?) {
        Oep::Removed(_) => Placed::Out(Reason::Oep),
        Oep::CheckFirst(_) => Placed::Out(Reason::CheckFirst),
        Oep::Pass => Placed::In,
    })
}

fn draft_args(input: Value) -> std::result::Result<DraftArgs, Code> {
    let a = args::<DraftArgs>(input).ok_or(Code::InvalidInput)?;
    if !lint::template_ok(&a.template) {
        return Err(Code::InvalidInput);
    }
    Ok(a)
}

/// The stored comparison a `{compared_plans}` draft fills its table from: only for `plan_information`, and
/// only when the target is the one person of a comparison in this conversation (spec §7.4).
fn compared(db: &Connection, conversation: &str, a: &DraftArgs) -> Result<Option<String>> {
    if a.purpose != lint::Purpose::PlanInformation || !a.target.starts_with("p_") {
        return Ok(None);
    }
    let entry = match HandleMap::new(conversation).resolve(db, &a.target, Prefix::Person) {
        Ok(entry) => entry,
        Err(HandleError::Vault(error)) => return Err(error),
        Err(_) => return Ok(None),
    };
    let Target::Record(customer) = entry.target else { return Ok(None) };
    crate::ai::compare::of_person(db, conversation, &customer)
}

fn draft_message(ctx: &Ctx, input: Value) -> Result<Sent> {
    let a = match draft_args(input) {
        Ok(a) => a,
        Err(code) => return refuse(code),
    };
    let target = match target_of(ctx.db(), &ctx.map, &a.target, Prefix::Person) {
        Ok(target) => target,
        Err(code) => return refuse(code),
    };
    if lint::uses_compared_plans(&a.template) && compared(ctx.db(), &ctx.conversation, &a)?.is_none() {
        return refuse(Code::ComparedPlansRefused);
    }
    let mut groups = Groups::new("draft_message", Prefix::Person, DRAFT_REASONS, &target);
    for id in dedup(&target.ids) {
        groups.put(&id, draft_place(ctx.db(), &id, &a, ctx.today)?);
    }
    Ok(Sent::of(&Answer { status: Status::Ready, split: Some(split(ctx, &groups, false)?) }))
}

/// The drafts as they stand on Done: the people the dialog showed as included that both checks still
/// allow. Nothing is written; Nura never sends.
fn drafts_now(db: &Connection, conversation: &str, w: &Waiting, today: NaiveDate) -> Result<Groups> {
    let map = HandleMap::new(conversation);
    let a = draft_args(w.args.clone()).map_err(|_| AppError::Storage)?;
    let target = target_of(db, &map, &a.target, Prefix::Person).map_err(|_| AppError::NotFound)?;
    let mut groups = Groups::new("draft_message", Prefix::Person, DRAFT_REASONS, &target);
    for reason in DRAFT_REASONS {
        for id in members(db, &map, w.preview["left_out_by_reason"][reason.name()]["set"].as_str())? {
            groups.put(&id, Placed::Out(*reason));
        }
    }
    for id in members(db, &map, w.preview["included"]["set"].as_str())? {
        groups.put(&id, draft_place(db, &id, &a, today)?);
    }
    Ok(groups)
}

// MARK: tasks

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct TaskTarget {
    target: String,
    day: Option<String>,
}

/// The open tasks of a target, live.
fn open_tasks(db: &Connection, ids: &[String]) -> Result<Vec<String>> {
    let p = project::TASKS;
    let mut out = vec![];
    for id in dedup(ids) {
        let found = p.read_where(db, &[("id", V::Text(id.clone())), ("state", V::Text("open".into()))])?;
        if !found.is_empty() {
            out.push(id);
        }
    }
    Ok(out)
}

fn task_target(
    db: &Connection,
    map: &HandleMap,
    input: Value,
    day: bool,
) -> std::result::Result<(Vec<String>, Option<String>), Code> {
    let a = args::<TaskTarget>(input).ok_or(Code::InvalidInput)?;
    if a.day.is_some() != day || a.day.as_deref().is_some_and(|d| parse_date(d).is_none()) {
        return Err(Code::InvalidInput);
    }
    let target = target_of(db, map, &a.target, Prefix::Task)?;
    Ok((open_tasks(db, &target.ids).map_err(|_| Code::ToolFailed)?, a.day))
}

fn complete_tasks(ctx: &Ctx, input: Value) -> Result<Sent> {
    match task_target(ctx.db(), &ctx.map, input, false) {
        Ok(_) => Ok(Sent::of(&Answer { status: Status::Ready, split: None })),
        Err(code) => refuse(code),
    }
}

fn reschedule_tasks(ctx: &Ctx, input: Value) -> Result<Sent> {
    match task_target(ctx.db(), &ctx.map, input, true) {
        Ok(_) => Ok(Sent::of(&Answer { status: Status::Ready, split: None })),
        Err(code) => refuse(code),
    }
}

/// Completes or moves the target's open tasks in one batch labelled "Nura".
fn apply_task_change(
    db: &mut Connection,
    conversation: &str,
    w: &Waiting,
    alive: &dyn Fn() -> bool,
) -> Result<Applied> {
    let map = HandleMap::new(conversation);
    let day = w.tool == "reschedule_tasks";
    let (ids, due) = task_target(db, &map, w.args.clone(), day).map_err(|_| AppError::NotFound)?;
    let batch = Batch::begin(db, "Nura")?;
    for id in ids {
        let patch = match &due {
            Some(due) => row! { "due_date" => due.as_str() },
            None => row! { "state" => "completed", "completed_at" => batch.now() },
        };
        batch.update("task", &id, &patch, None)?;
    }
    if !alive() {
        return Err(AppError::Locked);
    }
    let receipt = batch.commit(None)?;
    Ok(Applied { groups: None, batch: Some(receipt.batch) })
}

// MARK: save_insight

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Insight {
    title: String,
    body: String,
    refs: Vec<String>,
}

/// Handles an insight may point at: its charts and sets, and stable handles that name no person.
const INSIGHT_REFS: &[Prefix] = &[
    Prefix::Chart,
    Prefix::Set,
    Prefix::Plan,
    Prefix::PlanType,
    Prefix::ActivityType,
    Prefix::CarrierLabel,
    Prefix::Event,
    Prefix::Venue,
    Prefix::Source,
];

fn insight_of(
    db: &Connection,
    map: &HandleMap,
    input: Value,
) -> std::result::Result<(Insight, Value, Value), Code> {
    let a = args::<Insight>(input).ok_or(Code::InvalidInput)?;
    if has_token(&a.title) || has_token(&a.body) || a.title.trim().is_empty() || a.body.trim().is_empty() {
        return Err(Code::InvalidInput);
    }
    let mut refs = vec![];
    let mut charts = vec![];
    for text in dedup(&a.refs) {
        let prefix =
            text.split_once('_').and_then(|(p, _)| Prefix::from_text(p)).ok_or(Code::InvalidInput)?;
        if !INSIGHT_REFS.contains(&prefix) {
            return Err(Code::InvalidInput);
        }
        let entry = map.resolve(db, &text, prefix).map_err(code_of)?;
        if let Target::Chart { figures, as_of } = &entry.target {
            charts.push(json!({ "figures": figures, "as_of": as_of }));
        }
        refs.push(json!({ "handle": text, "kind": prefix.text() }));
    }
    Ok((a, Value::Array(refs), Value::Array(charts)))
}

fn save_insight(ctx: &Ctx, input: Value) -> Result<Sent> {
    match insight_of(ctx.db(), &ctx.map, input) {
        Ok(_) => Ok(Sent::of(&Answer { status: Status::Ready, split: None })),
        Err(code) => refuse(code),
    }
}

// MARK: log_activity

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct FollowUp {
    due: String,
    #[allow(dead_code)]
    purpose: Purpose,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct LogActivity {
    target: String,
    #[serde(rename = "type")]
    kind: String,
    day: String,
    follow_up: Option<FollowUp>,
}

/// What Quick Log opens with. The user types the notes and presses Save.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Prefill {
    pub customer: String,
    pub event: String,
    pub type_id: String,
    pub date: String,
    pub follow_date: String,
}

fn day_of(text: &str, today: NaiveDate) -> Option<NaiveDate> {
    match text {
        "today" => Some(today),
        "yesterday" => today.checked_sub_days(Days::new(1)),
        other => parse_date(other),
    }
}

fn prefill_of(
    db: &Connection,
    map: &HandleMap,
    input: Value,
    today: NaiveDate,
) -> std::result::Result<Prefill, Code> {
    let a = args::<LogActivity>(input).ok_or(Code::InvalidInput)?;
    let prefix =
        a.target.split_once('_').and_then(|(p, _)| Prefix::from_text(p)).ok_or(Code::InvalidInput)?;
    if !matches!(prefix, Prefix::Person | Prefix::Event) {
        return Err(Code::InvalidInput);
    }
    let entry = map.resolve(db, &a.target, prefix).map_err(code_of)?;
    let [id] = map.recheck(db, &entry).map_err(code_of)?[..]
        .to_owned()
        .try_into()
        .map_err(|_| Code::UnknownHandle)?;
    // The type: an `at_` handle, or a row of a view of activity types.
    let type_id = if a.kind.contains('#') {
        let (of, id, _) = row_ref(db, map, &a.kind)?;
        if of.prefix() != Prefix::ActivityType {
            return Err(Code::InvalidInput);
        }
        id
    } else {
        let kind = map.resolve(db, &a.kind, Prefix::ActivityType).map_err(code_of)?;
        let [id] = map.recheck(db, &kind).map_err(code_of)?[..]
            .to_owned()
            .try_into()
            .map_err(|_| Code::UnknownHandle)?;
        id
    };
    let date = day_of(&a.day, today).ok_or(Code::InvalidInput)?;
    let follow = match &a.follow_up {
        Some(f) => Some(parse_date(&f.due).ok_or(Code::InvalidInput)?),
        None => None,
    };
    let text = |d: NaiveDate| d.format("%Y-%m-%d").to_string();
    let (customer, event) = if prefix == Prefix::Person { (id, String::new()) } else { (String::new(), id) };
    Ok(Prefill {
        customer,
        event,
        type_id,
        date: text(date),
        follow_date: follow.map(text).unwrap_or_default(),
    })
}

fn log_activity(ctx: &Ctx, input: Value) -> Result<Sent> {
    match prefill_of(ctx.db(), &ctx.map, input, ctx.today) {
        Ok(_) => Ok(Sent::of(&Answer { status: Status::Ready, split: None })),
        Err(code) => refuse(code),
    }
}

// MARK: export_list and export_report_pdf

/// The lists `export_list` writes, the kind of record each holds, and the columns the model may pick:
/// `reports::export`'s columns, less the allowance. A test checks them against that file.
pub const LISTS: &[(&str, Prefix, &[&str])] = &[
    (
        "customers",
        Prefix::Person,
        &[
            "name",
            "first_name",
            "last_name",
            "status",
            "email",
            "phone",
            "address",
            "zip",
            "county",
            "birth_date",
            "member_id",
            "join_date",
            "current_coverage",
            "permission",
            "do_not_contact",
            "notes",
        ],
    ),
    (
        "policies",
        Prefix::Policy,
        &[
            "customer",
            "plan",
            "plan_type",
            "carrier",
            "plan_year",
            "status",
            "in_force",
            "sale_date",
            "effective_date",
            "end_date",
            "commission",
            "residual",
            "policy_number",
            "notes",
        ],
    ),
    (
        "plans",
        Prefix::Plan,
        &[
            "name",
            "type",
            "carrier",
            "plan_year",
            "cms",
            "premium",
            "commission",
            "residual",
            "retired_on",
            "coverage",
            "description",
        ],
    ),
    ("activities", Prefix::Activity, &["date", "time", "type", "customer", "event", "notes"]),
    (
        "tasks",
        Prefix::Task,
        &["title", "due_date", "due_time", "state", "priority", "purpose", "customer", "event", "notes"],
    ),
    (
        "events",
        Prefix::Event,
        &[
            "name",
            "date",
            "start_time",
            "end_time",
            "status",
            "kind",
            "location",
            "capacity",
            "registered",
            "attended",
            "cost",
            "notes",
        ],
    ),
    ("documents", Prefix::Document, &["name", "category", "folder", "type", "size", "added", "description"]),
];

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportList {
    target: String,
    list: String,
    columns: Vec<String>,
}

fn list_of(db: &Connection, map: &HandleMap, input: Value) -> std::result::Result<Value, Code> {
    let a = args::<ExportList>(input).ok_or(Code::InvalidInput)?;
    let (_, kind, columns) = LISTS.iter().find(|(name, ..)| *name == a.list).ok_or(Code::InvalidInput)?;
    if a.columns.is_empty() || a.columns.iter().any(|c| !columns.contains(&c.as_str())) {
        return Err(Code::InvalidInput);
    }
    if !a.target.starts_with("s_") {
        return Err(Code::InvalidInput);
    }
    let target = target_of(db, map, &a.target, *kind)?;
    Ok(json!({ "list": a.list, "ids": dedup(&target.ids), "columns": dedup(&a.columns) }))
}

fn export_list(ctx: &Ctx, input: Value) -> Result<Sent> {
    match list_of(ctx.db(), &ctx.map, input) {
        Ok(_) => Ok(Sent::of(&Answer { status: Status::Ready, split: None })),
        Err(code) => refuse(code),
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReportPdf {
    report: String,
    period: String,
    group: Option<String>,
    standing: Option<String>,
}

const REPORTS: &[&str] = &["overview", "trends", "mix", "funnel", "retention", "events"];
/// A period as `find` writes one: a month, a quarter, a plan year or the year to date.
const PERIOD: &str = "^(ytd|py[0-9]{4}|[0-9]{4}-(0[1-9]|1[0-2]|q[1-4]))$";
const GROUPS: &[&str] = &["plan_type", "carrier", "plan"];
/// The plan mix's standings, as `reports::Standing` names them.
const STANDINGS: &[&str] = &["in_force", "pending", "scheduled", "cancelled", "ended"];

/// The request `report_pdf` takes: the report, its first and last day, its grouping and standing.
fn report_of(input: Value, today: NaiveDate) -> std::result::Result<Value, Code> {
    let a = args::<ReportPdf>(input).ok_or(Code::InvalidInput)?;
    let fits = |v: &Option<String>, all: &[&str]| v.as_deref().is_none_or(|v| all.contains(&v));
    if !REPORTS.contains(&a.report.as_str()) || !fits(&a.group, GROUPS) || !fits(&a.standing, STANDINGS) {
        return Err(Code::InvalidInput);
    }
    let period = period_of(&a.period).ok_or(Code::InvalidInput)?;
    let (from, to) = span(period, today);
    if from > today {
        return Err(Code::PeriodOutOfRange);
    }
    let text = |d: NaiveDate| d.format("%Y-%m-%d").to_string();
    Ok(json!({
        "report": a.report, "from": text(from), "to": text(to),
        "group": a.group.unwrap_or_else(|| "plan_type".into()), "status": a.standing,
    }))
}

fn export_report_pdf(ctx: &Ctx, input: Value) -> Result<Sent> {
    match report_of(input, ctx.today) {
        Ok(_) => Ok(Sent::of(&Answer { status: Status::Ready, split: None })),
        Err(code) => refuse(code),
    }
}

// MARK: export_retirement_pdf and email_report

/// The one live plan a `pl_` handle stands for.
fn plan_of(db: &Connection, map: &HandleMap, text: &str) -> std::result::Result<String, Code> {
    let entry = map.resolve(db, text, Prefix::Plan).map_err(code_of)?;
    let [id] = map.recheck(db, &entry).map_err(code_of)?[..]
        .to_owned()
        .try_into()
        .map_err(|_| Code::UnknownHandle)?;
    Ok(id)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RetirementPdf {
    plan: String,
}

/// The plan whose retirement report the page saves. The customer fields are the user's choice in the
/// dialog; the model can't pass any.
fn retirement_of(db: &Connection, map: &HandleMap, input: Value) -> std::result::Result<Value, Code> {
    let a = args::<RetirementPdf>(input).ok_or(Code::InvalidInput)?;
    Ok(json!({ "plan": plan_of(db, map, &a.plan)? }))
}

fn export_retirement_pdf(ctx: &Ctx, input: Value) -> Result<Sent> {
    match retirement_of(ctx.db(), &ctx.map, input) {
        Ok(_) => Ok(Sent::of(&Answer { status: Status::Ready, split: None })),
        Err(code) => refuse(code),
    }
}

/// The customer fields `email_report` may preselect. Notes and activities may hold health details, so they
/// always start unchecked and the model can't name them.
const CLIENT_FIELDS: &[&str] = &["phone", "email", "address", "birth_date"];
const EMAIL_REPORTS: &[&str] =
    &["overview", "trends", "mix", "funnel", "retention", "events", "plan_retirement", "digest"];

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct EmailArgs {
    report: String,
    period: Option<String>,
    plan: Option<String>,
    fields: Option<Vec<String>>,
    to_self: Option<bool>,
}

/// What the email dialog starts with: the report, its days or its plan, the fields the picker preselects
/// and whether it goes to the agent. "Include client list" always starts off. The address, subject, body
/// and PDF are made on the device after Confirm and never come back.
fn email_of(
    db: &Connection,
    map: &HandleMap,
    input: Value,
    today: NaiveDate,
) -> std::result::Result<Value, Code> {
    let a = args::<EmailArgs>(input).ok_or(Code::InvalidInput)?;
    if !EMAIL_REPORTS.contains(&a.report.as_str()) {
        return Err(Code::InvalidInput);
    }
    let fields = a.fields.clone().unwrap_or_default();
    if fields.iter().any(|f| !CLIENT_FIELDS.contains(&f.as_str())) {
        return Err(Code::InvalidInput);
    }
    let retirement = a.report == "plan_retirement";
    let dated = REPORTS.contains(&a.report.as_str());
    if (retirement != a.plan.is_some())
        || (!retirement && a.fields.is_some())
        || (!dated && a.period.is_some())
    {
        return Err(Code::InvalidInput);
    }
    let mut out = json!({
        "report": a.report, "from": null, "to": null, "group": null, "status": null, "plan": null,
        "clients": false, "fields": dedup(&fields), "to_self": a.to_self.unwrap_or(false),
    });
    if dated {
        // Last month unless the model names a period.
        let period = a.period.clone().unwrap_or_else(|| {
            let last = today.with_day(1).and_then(|d| d.pred_opt()).unwrap_or(today);
            last.format("%Y-%m").to_string()
        });
        // The plan mix goes by plan type, of policies in force, as the Reports page first shows it. Every
        // request carries this schema, so it leaves out `group` and `standing`; the page offers them.
        let mix = a.report == "mix";
        let report = json!({
            "report": a.report, "period": period,
            "group": mix.then_some("plan_type"), "standing": mix.then_some("in_force"),
        });
        let days = report_of(report, today)?;
        for key in ["from", "to", "group", "status"] {
            out[key] = days[key].clone();
        }
    }
    if let Some(plan) = &a.plan {
        out["plan"] = json!(plan_of(db, map, plan)?);
    }
    Ok(out)
}

fn email_report(ctx: &Ctx, input: Value) -> Result<Sent> {
    match email_of(ctx.db(), &ctx.map, input, ctx.today) {
        Ok(_) => Ok(Sent::of(&Answer { status: Status::Ready, split: None })),
        Err(code) => refuse(code),
    }
}

// MARK: Confirm

/// An action that waits for the user: its call, the turn it ends, the checked arguments and the preview.
#[derive(Debug, Clone, PartialEq)]
pub struct Waiting {
    pub id: String,
    pub tool: &'static str,
    pub turn: String,
    pub args: Value,
    pub preview: Value,
}

/// One group in the dialog: who, by id, read on the device. The page names them with `ai_labels`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DialogGroup {
    /// `included`, or a reason.
    pub group: &'static str,
    pub kind: &'static str,
    pub ids: Vec<String>,
}

/// What the confirmation dialog shows. It stays on the device.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Dialog {
    pub call: String,
    pub tool: &'static str,
    /// The model's arguments as checked: a title, dates and handles. Nothing from the vault.
    pub args: Value,
    pub groups: Vec<DialogGroup>,
    pub prefill: Option<Prefill>,
    /// What the page hands to the export command after Confirm.
    pub file: Option<Value>,
    /// The lock epoch the dialog binds to. Confirm after a lock writes nothing.
    pub epoch: u64,
}

fn label_kind(prefix: Prefix) -> &'static str {
    match prefix {
        Prefix::Person => "customer",
        Prefix::Policy => "policy",
        Prefix::Task => "task",
        Prefix::Event => "event",
        Prefix::Plan => "plan",
        Prefix::Activity => "activity",
        Prefix::Document => "document",
        _ => "record",
    }
}

/// The dialog's content for the action that waits.
pub fn pending(db: &Connection, conversation: &str, w: &Waiting, today: NaiveDate) -> Result<Dialog> {
    let map = HandleMap::new(conversation);
    let fail = |_| AppError::NotFound;
    let mut groups = vec![];
    let mut prefill = None;
    let mut file = None;
    let from_preview = |reasons: &[Reason], groups: &mut Vec<DialogGroup>| -> Result<()> {
        let ids = members(db, &map, w.preview["included"]["set"].as_str())?;
        groups.push(DialogGroup { group: "included", kind: "customer", ids });
        for reason in reasons {
            let ids = members(db, &map, w.preview["left_out_by_reason"][reason.name()]["set"].as_str())?;
            groups.push(DialogGroup { group: reason.name(), kind: "customer", ids });
        }
        Ok(())
    };
    match w.tool {
        "create_tasks" => from_preview(TASK_REASONS, &mut groups)?,
        "export_mailing" => {
            from_preview(MAIL_REASONS, &mut groups)?;
            file = Some(json!({ "ids": groups[0].ids }));
        }
        "complete_tasks" | "reschedule_tasks" => {
            let (ids, _) =
                task_target(db, &map, w.args.clone(), w.tool == "reschedule_tasks").map_err(fail)?;
            groups.push(DialogGroup { group: "included", kind: "task", ids });
        }
        "log_activity" => prefill = Some(prefill_of(db, &map, w.args.clone(), today).map_err(fail)?),
        "export_list" => {
            let wanted = list_of(db, &map, w.args.clone()).map_err(fail)?;
            let kind = LISTS
                .iter()
                .find(|(name, ..)| wanted["list"] == *name)
                .map_or("record", |(_, prefix, _)| label_kind(*prefix));
            let ids = serde_json::from_value(wanted["ids"].clone()).unwrap_or_default();
            groups.push(DialogGroup { group: "included", kind, ids });
            file = Some(wanted);
        }
        "export_report_pdf" => file = Some(report_of(w.args.clone(), today).map_err(fail)?),
        "export_retirement_pdf" => file = Some(retirement_of(db, &map, w.args.clone()).map_err(fail)?),
        "email_report" => file = Some(email_of(db, &map, w.args.clone(), today).map_err(fail)?),
        "draft_message" => {
            from_preview(DRAFT_REASONS, &mut groups)?;
            // The page asks the renderer, outside `src/ai/`, to fill in and lint a draft for each of them.
            let a = draft_args(w.args.clone()).map_err(fail)?;
            let mut wanted = json!({
                "ids": groups[0].ids, "channel": a.channel, "purpose": a.purpose, "template": a.template,
            });
            if lint::uses_compared_plans(&a.template) {
                wanted["comparison"] = json!(compared(db, conversation, &a)?);
            }
            file = Some(wanted);
        }
        "save_insight" => {
            insight_of(db, &map, w.args.clone()).map_err(fail)?;
        }
        _ => {}
    }
    Ok(Dialog { call: w.id.clone(), tool: w.tool, args: w.args.clone(), groups, prefill, file, epoch: 0 })
}

/// What Confirm did: the groups whose counts go back to the model, and the batch to undo.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Applied {
    pub groups: Option<Groups>,
    pub batch: Option<String>,
}

/// Does what the user confirmed, after reading every record and rule again. `log_activity` and the exports
/// write nothing here: Quick Log and the save panel did, on the page.
pub fn apply(
    db: &mut Connection,
    conversation: &str,
    w: &Waiting,
    today: NaiveDate,
    alive: &dyn Fn() -> bool,
) -> Result<Applied> {
    if !alive() {
        return Err(AppError::Locked);
    }
    match w.tool {
        "create_tasks" => apply_tasks(db, conversation, w, alive),
        "complete_tasks" | "reschedule_tasks" => apply_task_change(db, conversation, w, alive),
        "save_insight" => {
            let map = HandleMap::new(conversation);
            let (a, refs, charts) = insight_of(db, &map, w.args.clone()).map_err(|_| AppError::NotFound)?;
            if !alive() {
                return Err(AppError::Locked);
            }
            let receipt = assistant::save_insight(db, a.title.trim(), a.body.trim(), &refs, &charts)?;
            Ok(Applied { groups: None, batch: Some(receipt.batch) })
        }
        "export_mailing" => Ok(Applied { groups: Some(mailing_now(db, conversation, w)?), batch: None }),
        "draft_message" => Ok(Applied { groups: Some(drafts_now(db, conversation, w, today)?), batch: None }),
        _ => Ok(Applied::default()),
    }
}

/// The arguments the conversation keeps for replay. A task title goes in as its task group's `tg_` handle:
/// once the tasks exist, the title is a record name the tripwire looks for, and the model's own words
/// would block every later request. The title itself stays with the preview, on the device.
pub fn replayed(ctx: &Ctx, tool: &str, args: &Value) -> Result<Value> {
    let mut out = args.clone();
    if tool == "create_tasks"
        && let Some(title) = args["title"].as_str()
    {
        out["title"] = json!(ctx.mint(Prefix::TaskGroup, Target::Value(task_key(title)))?.to_string());
    }
    Ok(out)
}

/// What the model gets back after Confirm, with the groups' counts where the action has them.
pub fn confirmed(ctx: &Ctx, groups: Option<&Groups>) -> Result<Sent> {
    let split = groups.map(|g| split(ctx, g, true)).transpose()?;
    Ok(Sent::of(&Answer { status: Status::Confirmed, split }))
}

pub fn declined() -> Sent {
    Sent::of(&Answer { status: Status::Declined, split: None })
}

// MARK: the registry

/// A date as the model writes it.
fn day() -> Value {
    s::pattern("^[0-9]{4}-[0-9]{2}-[0-9]{2}$")
}

/// Plain text with no token characters.
fn plain(most: usize) -> Value {
    json!({ "type": "string", "minLength": 1, "maxLength": most, "pattern": "^[^⟦⟧]*$" })
}

const HANDLE: &str = "[a-z2-7]{6}";

fn target(prefixes: &[&str], row: bool) -> Value {
    let one = format!("^({})_{HANDLE}$", prefixes.join("|"));
    let pattern = if row { format!("{one}|^s_{HANDLE}#[0-9]{{1,3}}$") } else { one };
    s::pattern(&pattern)
}

/// What the model gets back: confirmed or declined, with the groups where the action has them.
fn answer_output(reasons: &[Reason]) -> Value {
    let refused = s::record(&[("status", json!({ "const": "error" })), ("error", s::one_of(super::CODES))]);
    let mut properties = vec![("status", s::one_of(&["confirmed", "declined"]))];
    if !reasons.is_empty() {
        let found = s::record(&[("set", s::handle("s")), ("count", tally_schema())]);
        let by: Vec<(&str, Value)> = reasons.iter().map(|r| (r.name(), found.clone())).collect();
        properties.push(("included", found));
        properties.push(("left_out_by_reason", s::record(&by)));
    }
    json!({ "oneOf": [s::object(&properties, &["status"]), refused] })
}

fn purposes() -> Value {
    s::one_of(&["service", "outreach", "follow_up"])
}

pub const CREATE_TASKS: Tool = Tool {
    name: "create_tasks",
    phase: 2,
    read_only: false,
    open_world: false,
    mcp: Mcp::No,
    needs: &["find"],
    input: || {
        s::object(
            &[
                ("target", target(&["s", "p"], true)),
                ("title", plain(120)),
                ("due", day()),
                ("purpose", purposes()),
                ("channel", s::one_of(&["call", "text", "email", "mail"])),
            ],
            &["target", "title", "due", "purpose"],
        )
    },
    output: || answer_output(TASK_REASONS),
    run: create_tasks,
};

pub const DRAFT_MESSAGE: Tool = Tool {
    name: "draft_message",
    phase: 2,
    read_only: false,
    open_world: false,
    mcp: Mcp::No,
    needs: &["find"],
    input: || {
        s::record(&[
            ("target", target(&["s", "p"], true)),
            ("channel", s::one_of(&["email", "letter", "call_prep"])),
            (
                "purpose",
                s::one_of(&[
                    "educational",
                    "event_invite_educational",
                    "event_invite_marketing",
                    "plan_information",
                    "service",
                    "follow_up",
                ]),
            ),
            ("template", plain(2000)),
        ])
    },
    output: || answer_output(DRAFT_REASONS),
    run: draft_message,
};

pub const SAVE_INSIGHT: Tool = Tool {
    name: "save_insight",
    phase: 2,
    read_only: false,
    open_world: false,
    mcp: Mcp::No,
    needs: &[],
    input: || {
        s::record(&[
            ("title", plain(120)),
            ("body", plain(2000)),
            ("refs", s::array(s::pattern(&format!("^(ch|s|pl|pt|at|ca|e|vn|src)_{HANDLE}$")), 8)),
        ])
    },
    output: || answer_output(&[]),
    run: save_insight,
};

pub const LOG_ACTIVITY: Tool = Tool {
    name: "log_activity",
    phase: 2,
    read_only: false,
    open_world: false,
    mcp: Mcp::No,
    needs: &[],
    input: || {
        let follow = s::record(&[("due", day()), ("purpose", purposes())]);
        s::object(
            &[
                ("target", target(&["p", "e"], false)),
                ("type", target(&["at"], true)),
                ("day", json!({ "anyOf": [s::one_of(&["today", "yesterday"]), day()] })),
                ("follow_up", follow),
            ],
            &["target", "type", "day"],
        )
    },
    output: || answer_output(&[]),
    run: log_activity,
};

pub const COMPLETE_TASKS: Tool = Tool {
    name: "complete_tasks",
    phase: 2,
    read_only: false,
    open_world: false,
    mcp: Mcp::No,
    needs: &["find"],
    input: || s::record(&[("target", target(&["s", "t"], true))]),
    output: || answer_output(&[]),
    run: complete_tasks,
};

pub const RESCHEDULE_TASKS: Tool = Tool {
    name: "reschedule_tasks",
    phase: 2,
    read_only: false,
    open_world: false,
    mcp: Mcp::No,
    needs: &["find"],
    input: || s::record(&[("target", target(&["s", "t"], true)), ("day", day())]),
    output: || answer_output(&[]),
    run: reschedule_tasks,
};

pub const EXPORT_LIST: Tool = Tool {
    name: "export_list",
    phase: 2,
    read_only: false,
    open_world: false,
    mcp: Mcp::No,
    needs: &["find"],
    input: || {
        // Column names are checked against the list's own, so the schema stays small in every request.
        let lists: Vec<&str> = LISTS.iter().map(|(name, ..)| *name).collect();
        let column = s::pattern("^[a-z_]{1,24}$");
        s::record(&[
            ("target", s::handle("s")),
            ("list", s::one_of(&lists)),
            ("columns", json!({ "type": "array", "items": column, "minItems": 1, "maxItems": 20 })),
        ])
    },
    output: || answer_output(&[]),
    run: export_list,
};

pub const EXPORT_MAILING: Tool = Tool {
    name: "export_mailing",
    phase: 2,
    read_only: false,
    open_world: false,
    mcp: Mcp::No,
    needs: &["find"],
    input: || s::record(&[("target", s::handle("s"))]),
    output: || answer_output(MAIL_REASONS),
    run: export_mailing,
};

pub const EXPORT_REPORT_PDF: Tool = Tool {
    name: "export_report_pdf",
    phase: 2,
    read_only: false,
    open_world: false,
    mcp: Mcp::No,
    needs: &[],
    input: || {
        s::object(
            &[
                ("report", s::one_of(REPORTS)),
                ("period", s::pattern(PERIOD)),
                ("group", s::one_of(GROUPS)),
                ("standing", s::one_of(STANDINGS)),
            ],
            &["report", "period"],
        )
    },
    output: || answer_output(&[]),
    run: export_report_pdf,
};

pub const EXPORT_RETIREMENT_PDF: Tool = Tool {
    name: "export_retirement_pdf",
    phase: 2,
    read_only: false,
    open_world: false,
    mcp: Mcp::No,
    needs: &[],
    input: || s::record(&[("plan", s::handle("pl"))]),
    output: || answer_output(&[]),
    run: export_retirement_pdf,
};

pub const EMAIL_REPORT: Tool = Tool {
    name: "email_report",
    phase: 2,
    read_only: false,
    open_world: false,
    mcp: Mcp::No,
    needs: &[],
    input: || {
        s::object(
            &[
                ("report", s::one_of(EMAIL_REPORTS)),
                ("period", s::pattern(PERIOD)),
                ("plan", s::handle("pl")),
                ("fields", json!({ "type": "array", "items": s::one_of(CLIENT_FIELDS) })),
                ("to_self", json!({ "type": "boolean" })),
            ],
            &["report"],
        )
    },
    output: || answer_output(&[]),
    run: email_report,
};

#[cfg(test)]
mod tests;
