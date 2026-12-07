//! The records `find`, `describe`, `rows` and `figure_set` reach (`tools.md` §5 and §6): every kind, its
//! filters, the `of:` relations and the facts its Coarse fields come from. Everything here is read from a
//! copy of the declared projections, never from the live tables, and nothing here holds a name, a note or
//! an exact date that goes out: a filter tests a record, and the tools release counts and buckets.
//!
//! - **Kinds.** Each kind is person-bearing or agent-own (`tools.md` §5.2). Events, tasks, activities and
//!   documents are decided by the set's lineage, never by its members.
//! - **Filters** are closed: an enum, a period, a window, a flag or a handle of the conversation. Each has a
//!   canonical predicate, such as `status=lead` or `plan=pl_k3f2ab`, which goes in the set's lineage and
//!   the release ledger's key.
//! - **Recipes.** A set `find` made keeps how it was made, so the complement rule can drop any one
//!   predicate of its lineage, its parent's included, and the display path can list a day-window set's
//!   live members.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, Days, Months, NaiveDate};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{
    Code,
    book::{self, Book},
};
use crate::{
    ai::{
        age,
        agg::{self, Snapshot, Unit, Window},
        handles::{Entry, HandleError, HandleMap, Origin, Set, Target},
        project::{
            ACTIVITIES, ACTIVITY_TYPES, CUSTOMERS, DOCUMENT_LINKS, DOCUMENTS, FOLDERS, INTERESTS, PLAN_TYPES,
            PLANS, PROOFS, Projection, TASKS,
        },
        wire::{Band, Cat, ContractPlanId, DocCat, EventKind, Fips, Period, Prefix, Snp, Status, Usps, Zip3},
    },
    error::{AppError, Result},
    records::{Row, parse_date, tasks},
};

// ---- Kinds ----

/// A kind of record `find` can select.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Person,
    Policy,
    Plan,
    PlanType,
    ActivityType,
    Event,
    Attendee,
    Task,
    TaskGroup,
    Activity,
    Document,
    Folder,
    Duplicate,
}

impl Kind {
    pub const ALL: [Kind; 13] = [
        Kind::Person,
        Kind::Policy,
        Kind::Plan,
        Kind::PlanType,
        Kind::ActivityType,
        Kind::Event,
        Kind::Attendee,
        Kind::Task,
        Kind::TaskGroup,
        Kind::Activity,
        Kind::Document,
        Kind::Folder,
        Kind::Duplicate,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Person => "person",
            Kind::Policy => "policy",
            Kind::Plan => "plan",
            Kind::PlanType => "plan_type",
            Kind::ActivityType => "activity_type",
            Kind::Event => "event",
            Kind::Attendee => "attendee",
            Kind::Task => "task",
            Kind::TaskGroup => "task_group",
            Kind::Activity => "activity",
            Kind::Document => "document",
            Kind::Folder => "folder",
            Kind::Duplicate => "duplicate",
        }
    }

    pub fn from_name(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name() == name)
    }

    /// The member kind of a set of these.
    pub fn prefix(self) -> Prefix {
        match self {
            Kind::Person => Prefix::Person,
            Kind::Policy => Prefix::Policy,
            Kind::Plan => Prefix::Plan,
            Kind::PlanType => Prefix::PlanType,
            Kind::ActivityType => Prefix::ActivityType,
            Kind::Event => Prefix::Event,
            Kind::Attendee => Prefix::Attendee,
            Kind::Task => Prefix::Task,
            Kind::TaskGroup => Prefix::TaskGroup,
            Kind::Activity => Prefix::Activity,
            Kind::Document => Prefix::Document,
            Kind::Folder => Prefix::Folder,
            Kind::Duplicate => Prefix::Duplicate,
        }
    }

    pub fn of_prefix(prefix: Prefix) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.prefix() == prefix)
    }

    /// The ledger's measure for a count of these. Tasks share `attention_summary`'s, so the two pair.
    pub fn measure(self) -> &'static str {
        match self {
            Kind::Person => "customers",
            Kind::Policy => "policies",
            Kind::Plan => "plans",
            Kind::PlanType => "plan_types",
            Kind::ActivityType => "activity_types",
            Kind::Event => "events",
            Kind::Attendee => "attendees",
            Kind::Task => "tasks",
            Kind::TaskGroup => "task_groups",
            Kind::Activity => "activities",
            Kind::Document => "documents",
            Kind::Folder => "folders",
            Kind::Duplicate => "duplicate_pairs",
        }
    }

    pub fn unit(self) -> Unit {
        match self {
            Kind::Person | Kind::Attendee | Kind::Duplicate => Unit::People,
            Kind::Policy => Unit::Policies,
            Kind::Plan | Kind::PlanType => Unit::Plans,
            Kind::Event => Unit::Events,
            Kind::Task | Kind::TaskGroup => Unit::Tasks,
            Kind::Activity | Kind::ActivityType => Unit::Activities,
            Kind::Document | Kind::Folder => Unit::Documents,
        }
    }

    /// Kinds that never return rows, even when scoped (`tools.md` §5.2).
    pub fn count_only(self) -> bool {
        matches!(self, Kind::Attendee | Kind::Duplicate | Kind::Folder)
    }

    /// Whether a set of this kind with this lineage is agent-own: its records can't link to a customer.
    /// Decided from the lineage and whether the set is book-wide, never from the members (`tools.md` §5.2).
    /// An event, task, activity or document set made `of:` a record or another set reaches customers
    /// through that scope, such as one client's seminars, so it is person-bearing whatever its filters.
    pub fn agent_own(self, lineage: &[String], book_wide: bool) -> bool {
        let has = |p: &str| lineage.iter().any(|l| l == p);
        match self {
            Kind::Plan | Kind::PlanType | Kind::ActivityType | Kind::TaskGroup => true,
            _ if !book_wide => false,
            Kind::Event => lineage.iter().any(|l| l.starts_with("kind=") && l != "kind=meeting"),
            Kind::Task => has("linked=none"),
            Kind::Activity => has("link_kind=none"),
            Kind::Document => has("unlinked=true") && has("unfiled=true"),
            _ => false,
        }
    }
}

// ---- The records in a copy ----

/// A customer's facts beyond what the book tools read.
#[derive(Debug, Clone, Default)]
pub struct Who {
    pub permission: String,
    pub do_not_contact: bool,
    pub joined: Option<NaiveDate>,
    pub was_client: bool,
    pub channels: Vec<String>,
    /// Plan type ids and their categories.
    pub interests: Vec<(String, Cat)>,
}

#[derive(Debug, Clone)]
pub struct PlanRec {
    pub id: String,
    pub plan_type: String,
    pub cat: Cat,
    pub year: Option<u16>,
    pub retired: Option<NaiveDate>,
    pub review: bool,
}

#[derive(Debug, Clone)]
pub struct TypeRec {
    pub id: String,
    pub cat: Cat,
    pub active: bool,
    pub built_in: bool,
}

#[derive(Debug, Clone)]
pub struct ActTypeRec {
    pub id: String,
    pub active: bool,
}

#[derive(Debug, Clone)]
pub struct TaskRec {
    pub id: String,
    pub row: Row,
    pub state: String,
    pub purpose: String,
    pub priority: String,
    pub due: Option<NaiveDate>,
    pub completed: Option<NaiveDate>,
    pub follow_up: bool,
    /// The customer it is about, directly or through its policy.
    pub customer: Option<String>,
    pub direct: Option<String>,
    pub event: Option<String>,
    pub policy: Option<String>,
    /// `source_kind`, or `none`.
    pub source: String,
    /// The task group's key, when it came from a plan, event, policy or batch.
    pub group: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ActRec {
    pub id: String,
    pub kind: String,
    pub date: Option<NaiveDate>,
    pub customer: Option<String>,
    pub direct: Option<String>,
    pub event: Option<String>,
    pub policy: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DocRec {
    pub id: String,
    pub category: DocCat,
    pub folder: Option<String>,
    /// Each link's kind and record.
    pub links: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
pub struct FolderRec {
    pub id: String,
    pub parent: Option<String>,
}

/// Every record in a copy, as the record tools see it.
pub(in crate::ai) struct Records {
    pub book: Book,
    /// The day the copy holds: the cut the conversation is pinned to.
    pub day: NaiveDate,
    pub who: BTreeMap<String, Who>,
    pub plans: Vec<PlanRec>,
    pub plan_types: Vec<TypeRec>,
    pub activity_types: Vec<ActTypeRec>,
    pub tasks: Vec<TaskRec>,
    pub activities: Vec<ActRec>,
    pub documents: Vec<DocRec>,
    pub folders: Vec<FolderRec>,
    /// Each customer's Scope of Appointment dates. `None` is a proof with no date.
    pub proofs: BTreeMap<String, Vec<Option<NaiveDate>>>,
    /// Likely duplicate pairs: two customers and how they match.
    pub duplicates: Vec<(String, String, String)>,
    /// CMS carriers, in lower case, whose every plan in the loaded data is a special needs plan. On one
    /// record they go as `other_carrier`, since they hint at Medicaid or a condition (`tools.md` §5.6).
    pub snp_only: BTreeSet<String>,
}

/// The CMS carriers whose every loaded plan is a special needs plan. The type is read per plan through
/// `HELD_PLANS`, the aggregate read of `cms_plan_detail`, and never joined to a person here.
fn snp_only(db: &Connection) -> Result<BTreeSet<String>> {
    use crate::ai::project::{CMS_PLANS, HELD_PLANS};
    let key = |row: &[rusqlite::types::Value], read: &Projection| -> String {
        ["plan_year", "contract", "plan", "segment"]
            .iter()
            .map(|c| match read.at(c).and_then(|i| row.get(i)) {
                Some(rusqlite::types::Value::Text(t)) => t.clone(),
                Some(rusqlite::types::Value::Integer(n)) => n.to_string(),
                _ => String::new(),
            })
            .collect::<Vec<_>>()
            .join("|")
    };
    let mut special: BTreeMap<String, bool> = BTreeMap::new();
    for row in HELD_PLANS.read(db)? {
        let snp = matches!(HELD_PLANS.at("snp_type").and_then(|i| row.get(i)), Some(rusqlite::types::Value::Text(t)) if !t.trim().is_empty());
        special.insert(key(&row, &HELD_PLANS), snp);
    }
    let mut carriers: BTreeMap<String, bool> = BTreeMap::new();
    for row in CMS_PLANS.read(db)? {
        let Some(rusqlite::types::Value::Text(name)) = CMS_PLANS.at("carrier").and_then(|i| row.get(i))
        else {
            continue;
        };
        let snp = special.get(&key(&row, &CMS_PLANS)).copied().unwrap_or(false);
        let all = carriers.entry(name.trim().to_lowercase()).or_insert(true);
        *all &= snp;
    }
    Ok(carriers.into_iter().filter(|(_, all)| *all).map(|(c, _)| c).collect())
}

fn text<'r>(row: &'r [Value], read: &Projection, column: &str) -> Option<&'r str> {
    read.at(column).and_then(|i| row.get(i)).and_then(Value::as_str)
}

fn int(row: &[Value], read: &Projection, column: &str) -> Option<i64> {
    read.at(column).and_then(|i| row.get(i)).and_then(Value::as_i64)
}

fn day_of(row: &[Value], read: &Projection, column: &str) -> Option<NaiveDate> {
    text(row, read, column).and_then(parse_date)
}

/// A closed category for a document's free-text category. Anything not on the list is `other`.
pub fn doc_category(text: &str) -> DocCat {
    match text.trim().to_lowercase().as_str() {
        "medical" | "health" => DocCat::Medical,
        "identification" | "id" => DocCat::Identification,
        "financial" | "bank" => DocCat::Financial,
        "claim" | "claims" => DocCat::Claim,
        _ => DocCat::Other,
    }
}

/// The key of a task group: its source kind and reference and its purpose, hashed so a batch title never
/// sits in a handle.
pub fn group_key(source: &str, reference: &str, purpose: &str) -> String {
    let digest = Sha256::digest(format!("{source}\u{1f}{reference}\u{1f}{purpose}").as_bytes());
    hex::encode(&digest[..12])
}

impl Records {
    /// Reads the records of a copy taken on `day`.
    pub fn read(db: &Connection, copy: &Snapshot, day: NaiveDate) -> Result<Self> {
        let book = Book::read(db, copy)?;
        let types: Vec<TypeRec> = copy
            .rows(&PLAN_TYPES)
            .iter()
            .map(|r| {
                let id = text(r, &PLAN_TYPES, "id").unwrap_or_default().to_owned();
                TypeRec {
                    cat: book::category(text(r, &PLAN_TYPES, "name").unwrap_or_default(), None),
                    active: int(r, &PLAN_TYPES, "active") != Some(0),
                    built_in: id.starts_with("pt-"),
                    id,
                }
            })
            .collect();
        let cat_of_type = |id: &str| types.iter().find(|t| t.id == id).map_or(Cat::Other, |t| t.cat);
        let mut who: BTreeMap<String, Who> = BTreeMap::new();
        for r in copy.rows(&CUSTOMERS) {
            let id = text(r, &CUSTOMERS, "id").unwrap_or_default().to_owned();
            let channels = text(r, &CUSTOMERS, "permission_channels")
                .and_then(|t| serde_json::from_str::<Vec<String>>(t).ok())
                .unwrap_or_default();
            who.insert(
                id,
                Who {
                    permission: text(r, &CUSTOMERS, "permission").unwrap_or("unknown").to_owned(),
                    do_not_contact: int(r, &CUSTOMERS, "do_not_contact") == Some(1),
                    joined: day_of(r, &CUSTOMERS, "join_date"),
                    was_client: int(r, &CUSTOMERS, "was_client") == Some(1),
                    channels,
                    interests: vec![],
                },
            );
        }
        for r in copy.rows(&INTERESTS) {
            let (Some(customer), Some(kind)) =
                (text(r, &INTERESTS, "customer_id"), text(r, &INTERESTS, "plan_type_id"))
            else {
                continue;
            };
            if let Some(w) = who.get_mut(customer) {
                w.interests.push((kind.to_owned(), cat_of_type(kind)));
            }
        }
        let plans = copy
            .rows(&PLANS)
            .iter()
            .map(|r| {
                let plan_type = text(r, &PLANS, "plan_type_id").unwrap_or_default().to_owned();
                let review = text(r, &PLANS, "review").is_some_and(|t| t != "[]");
                PlanRec {
                    id: text(r, &PLANS, "id").unwrap_or_default().to_owned(),
                    cat: cat_of_type(&plan_type),
                    plan_type,
                    year: int(r, &PLANS, "plan_year").and_then(|y| u16::try_from(y).ok()),
                    retired: day_of(r, &PLANS, "retired_on"),
                    review,
                }
            })
            .collect();
        let activity_types = copy
            .rows(&ACTIVITY_TYPES)
            .iter()
            .map(|r| ActTypeRec {
                id: text(r, &ACTIVITY_TYPES, "id").unwrap_or_default().to_owned(),
                active: int(r, &ACTIVITY_TYPES, "active") != Some(0),
            })
            .collect();
        let holder: BTreeMap<String, String> =
            book.policies.iter().filter_map(|p| Some((p.money.id.clone(), p.customer.clone()?))).collect();
        let through = |direct: Option<&str>, policy: Option<&str>| {
            direct.map(str::to_owned).or_else(|| policy.and_then(|p| holder.get(p).cloned()))
        };
        let tasks = copy
            .rows(&TASKS)
            .iter()
            .map(|r| {
                let mut row = Row::new();
                for field in ["state", "due_date"] {
                    let value = TASKS.at(field).and_then(|i| r.get(i)).cloned().unwrap_or(Value::Null);
                    row.insert(field.to_owned(), value);
                }
                row.insert("due_time".to_owned(), Value::Null);
                let direct = text(r, &TASKS, "customer_id");
                let policy = text(r, &TASKS, "policy_id");
                let source = text(r, &TASKS, "source_kind").unwrap_or("none").to_owned();
                let purpose = text(r, &TASKS, "purpose").unwrap_or("other").to_owned();
                let group = (source != "none")
                    .then(|| group_key(&source, text(r, &TASKS, "source_ref").unwrap_or_default(), &purpose));
                TaskRec {
                    id: text(r, &TASKS, "id").unwrap_or_default().to_owned(),
                    state: text(r, &TASKS, "state").unwrap_or("open").to_owned(),
                    priority: text(r, &TASKS, "priority").unwrap_or("medium").to_owned(),
                    due: day_of(r, &TASKS, "due_date"),
                    completed: int(r, &TASKS, "completed_at")
                        .and_then(|at| chrono::DateTime::from_timestamp(at, 0))
                        .map(|at| at.with_timezone(&chrono::Local).date_naive()),
                    follow_up: int(r, &TASKS, "is_follow_up") == Some(1),
                    customer: through(direct, policy),
                    direct: direct.map(str::to_owned),
                    event: text(r, &TASKS, "event_id").map(str::to_owned),
                    policy: policy.map(str::to_owned),
                    source,
                    group,
                    purpose,
                    row,
                }
            })
            .collect();
        let activities = copy
            .rows(&ACTIVITIES)
            .iter()
            .map(|r| {
                let direct = text(r, &ACTIVITIES, "customer_id");
                let policy = text(r, &ACTIVITIES, "policy_id");
                ActRec {
                    id: text(r, &ACTIVITIES, "id").unwrap_or_default().to_owned(),
                    kind: text(r, &ACTIVITIES, "type_id").unwrap_or_default().to_owned(),
                    date: day_of(r, &ACTIVITIES, "date"),
                    customer: through(direct, policy),
                    direct: direct.map(str::to_owned),
                    event: text(r, &ACTIVITIES, "event_id").map(str::to_owned),
                    policy: policy.map(str::to_owned),
                }
            })
            .collect();
        let mut links: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        for r in copy.rows(&DOCUMENT_LINKS) {
            let (Some(doc), Some(kind), Some(record)) = (
                text(r, &DOCUMENT_LINKS, "document_id"),
                text(r, &DOCUMENT_LINKS, "kind"),
                text(r, &DOCUMENT_LINKS, "record_id"),
            ) else {
                continue;
            };
            links.entry(doc.to_owned()).or_default().push((kind.to_owned(), record.to_owned()));
        }
        let documents = copy
            .rows(&DOCUMENTS)
            .iter()
            .map(|r| {
                let id = text(r, &DOCUMENTS, "id").unwrap_or_default().to_owned();
                DocRec {
                    category: doc_category(text(r, &DOCUMENTS, "category").unwrap_or_default()),
                    folder: text(r, &DOCUMENTS, "folder_id").map(str::to_owned),
                    links: links.remove(&id).unwrap_or_default(),
                    id,
                }
            })
            .collect();
        let folders = copy
            .rows(&FOLDERS)
            .iter()
            .map(|r| FolderRec {
                id: text(r, &FOLDERS, "id").unwrap_or_default().to_owned(),
                parent: text(r, &FOLDERS, "parent_id").map(str::to_owned),
            })
            .collect();
        let mut proofs: BTreeMap<String, Vec<Option<NaiveDate>>> = BTreeMap::new();
        for r in copy.rows(&PROOFS) {
            if let Some(customer) = text(r, &PROOFS, "customer_id") {
                proofs.entry(customer.to_owned()).or_default().push(day_of(r, &PROOFS, "date"));
            }
        }
        Ok(Records {
            book,
            day,
            who,
            plans,
            plan_types: types,
            activity_types,
            tasks,
            activities,
            documents,
            folders,
            proofs,
            duplicates: copy.duplicates(),
            snp_only: snp_only(db)?,
        })
    }

    /// Every record of a kind, by id, in a stable order.
    pub fn ids(&self, kind: Kind) -> Vec<String> {
        match kind {
            Kind::Person => self.book.people.iter().map(|p| p.id.clone()).collect(),
            Kind::Policy => self.book.policies.iter().map(|p| p.money.id.clone()).collect(),
            Kind::Plan => self.plans.iter().map(|p| p.id.clone()).collect(),
            Kind::PlanType => self.plan_types.iter().map(|p| p.id.clone()).collect(),
            Kind::ActivityType => self.activity_types.iter().map(|p| p.id.clone()).collect(),
            Kind::Event => self.book.events.iter().map(|e| e.id.clone()).collect(),
            Kind::Attendee => {
                self.book.events.iter().flat_map(|e| e.attendees.iter().map(|a| a.id.clone())).collect()
            }
            Kind::Task => self.tasks.iter().map(|t| t.id.clone()).collect(),
            Kind::TaskGroup => {
                let groups: BTreeSet<String> = self.tasks.iter().filter_map(|t| t.group.clone()).collect();
                groups.into_iter().collect()
            }
            Kind::Activity => self.activities.iter().map(|a| a.id.clone()).collect(),
            Kind::Document => self.documents.iter().map(|d| d.id.clone()).collect(),
            Kind::Folder => self.folders.iter().map(|f| f.id.clone()).collect(),
            Kind::Duplicate => self.duplicates.iter().map(|(a, b, why)| pair_id(a, b, why)).collect(),
        }
    }

    pub fn person(&self, id: &str) -> Option<&book::Person> {
        self.book.people.iter().find(|p| p.id == id)
    }

    pub fn policy(&self, id: &str) -> Option<&book::Held> {
        self.book.policies.iter().find(|p| p.money.id == id)
    }

    pub fn event(&self, id: &str) -> Option<&book::Event> {
        self.book.events.iter().find(|e| e.id == id)
    }

    pub fn attendee(&self, id: &str) -> Option<(&book::Event, &book::Attendee)> {
        self.book.events.iter().find_map(|e| e.attendees.iter().find(|a| a.id == id).map(|a| (e, a)))
    }

    pub fn task(&self, id: &str) -> Option<&TaskRec> {
        self.tasks.iter().find(|t| t.id == id)
    }

    pub fn activity(&self, id: &str) -> Option<&ActRec> {
        self.activities.iter().find(|a| a.id == id)
    }

    pub fn document(&self, id: &str) -> Option<&DocRec> {
        self.documents.iter().find(|d| d.id == id)
    }

    pub fn plan(&self, id: &str) -> Option<&PlanRec> {
        self.plans.iter().find(|p| p.id == id)
    }

    /// Whether a record of the kind is in the copy.
    pub fn has(&self, kind: Kind, id: &str) -> bool {
        match kind {
            Kind::Person => self.person(id).is_some(),
            Kind::Policy => self.policy(id).is_some(),
            Kind::Plan => self.plan(id).is_some(),
            Kind::PlanType => self.plan_types.iter().any(|t| t.id == id),
            Kind::ActivityType => self.activity_types.iter().any(|t| t.id == id),
            Kind::Event => self.event(id).is_some(),
            Kind::Attendee => self.attendee(id).is_some(),
            Kind::Task => self.task(id).is_some(),
            Kind::TaskGroup => self.tasks.iter().any(|t| t.group.as_deref() == Some(id)),
            Kind::Activity => self.activity(id).is_some(),
            Kind::Document => self.document(id).is_some(),
            Kind::Folder => self.folders.iter().any(|f| f.id == id),
            Kind::Duplicate => self.ids(Kind::Duplicate).iter().any(|p| p == id),
        }
    }

    fn policies_of(&self, customer: &str) -> impl Iterator<Item = &book::Held> {
        self.book.policies.iter().filter(move |p| p.customer.as_deref() == Some(customer))
    }

    /// The customers an event is about: its attendees who are customers and the holders of its policies.
    fn event_people(&self, e: &book::Event) -> BTreeSet<String> {
        let mut out: BTreeSet<String> = e.attendees.iter().filter_map(|a| a.customer.clone()).collect();
        for (at, _, _) in &e.links {
            out.extend(self.book.policies.get(*at).and_then(|p| p.customer.clone()));
        }
        out
    }

    /// The distinct customers behind one record, for k. A record with no customer link has none.
    pub fn people_of(&self, kind: Kind, id: &str) -> BTreeSet<String> {
        let one = |c: Option<&String>| c.into_iter().cloned().collect::<BTreeSet<_>>();
        match kind {
            Kind::Person => self.person(id).map(|p| p.id.clone()).into_iter().collect(),
            Kind::Policy => one(self.policy(id).and_then(|p| p.customer.as_ref())),
            Kind::Event => self.event(id).map(|e| self.event_people(e)).unwrap_or_default(),
            Kind::Attendee => one(self.attendee(id).and_then(|(_, a)| a.customer.as_ref())),
            Kind::Task => one(self.task(id).and_then(|t| t.customer.as_ref())),
            Kind::TaskGroup => self
                .tasks
                .iter()
                .filter(|t| t.group.as_deref() == Some(id))
                .filter_map(|t| t.customer.clone())
                .collect(),
            Kind::Activity => one(self.activity(id).and_then(|a| a.customer.as_ref())),
            Kind::Document => self.document(id).map(|d| self.doc_people(d)).unwrap_or_default(),
            Kind::Folder => self
                .documents
                .iter()
                .filter(|d| d.folder.as_ref().is_some_and(|f| self.within(f, id)))
                .flat_map(|d| self.doc_people(d))
                .collect(),
            Kind::Duplicate => self
                .duplicates
                .iter()
                .filter(|(a, b, why)| pair_id(a, b, why) == id)
                .flat_map(|(a, b, _)| [a.clone(), b.clone()])
                .collect(),
            Kind::Plan | Kind::PlanType | Kind::ActivityType => BTreeSet::new(),
        }
    }

    fn doc_people(&self, d: &DocRec) -> BTreeSet<String> {
        d.links
            .iter()
            .filter_map(|(kind, record)| match kind.as_str() {
                "customer" => Some(record.clone()),
                "policy" => self.policy(record).and_then(|p| p.customer.clone()),
                "task" => self.task(record).and_then(|t| t.customer.clone()),
                "activity" => self.activity(record).and_then(|a| a.customer.clone()),
                _ => None,
            })
            .collect()
    }

    /// Whether folder `inner` is `outer` or inside it.
    fn within(&self, inner: &str, outer: &str) -> bool {
        let mut at = Some(inner.to_owned());
        for _ in 0..64 {
            let Some(id) = at else { return false };
            if id == outer {
                return true;
            }
            at = self.folders.iter().find(|f| f.id == id).and_then(|f| f.parent.clone());
        }
        false
    }

    /// The distinct customers a handle points at, for the small-base rule (`tools.md` §5.3 item 12).
    pub fn customers_of(&self, prefix: Prefix, target: &Target) -> BTreeSet<String> {
        let ids: Vec<String> = match target {
            Target::Record(id) | Target::Value(id) => vec![id.clone()],
            Target::Set(set) => set.members.clone(),
            _ => vec![],
        };
        let mut out = BTreeSet::new();
        for id in &ids {
            match prefix {
                Prefix::Plan => out.extend(
                    self.book
                        .policies
                        .iter()
                        .filter(|p| p.plan_id.as_deref() == Some(id))
                        .filter_map(|p| p.customer.clone()),
                ),
                Prefix::PlanType => out.extend(
                    self.book
                        .policies
                        .iter()
                        .filter(|p| self.policy_type(p).as_deref() == Some(id))
                        .filter_map(|p| p.customer.clone()),
                ),
                Prefix::ActivityType => out.extend(
                    self.activities.iter().filter(|a| a.kind == *id).filter_map(|a| a.customer.clone()),
                ),
                Prefix::CarrierLabel => out.extend(
                    self.book
                        .policies
                        .iter()
                        .filter(|p| p.label.to_lowercase() == id.to_lowercase())
                        .filter_map(|p| p.customer.clone()),
                ),
                Prefix::Venue => out.extend(
                    self.book
                        .events
                        .iter()
                        .filter(|e| e.venue.as_deref() == Some(id.as_str()))
                        .flat_map(|e| self.event_people(e)),
                ),
                Prefix::Zip => {}
                other => {
                    if let Some(kind) = Kind::of_prefix(other) {
                        out.extend(self.people_of(kind, id));
                    }
                }
            }
        }
        out
    }

    /// The plan type id of a policy: its catalog plan's, or the type named by its text.
    fn policy_type(&self, p: &book::Held) -> Option<String> {
        match &p.plan_id {
            Some(plan) => self.plan(plan).map(|x| x.plan_type.clone()),
            None => None,
        }
    }
}

/// A venue's key: its location, trimmed, in lower case with single spaces. A `vn_` handle holds it.
pub fn venue_key(location: &str) -> String {
    book::venue_key(location)
}

/// A plan type's category, by its name, as a word.
pub fn plan_category_word(name: &str) -> &'static str {
    cat_word(book::category(name, None))
}

/// A duplicate pair's id within a copy.
pub fn pair_id(a: &str, b: &str, why: &str) -> String {
    format!("{a}+{b}+{why}")
}

// ---- Facts ----

/// The SOA states of `tools.md` §13: valid 12 months from its date.
pub fn soa_state(dates: Option<&Vec<Option<NaiveDate>>>, day: NaiveDate) -> &'static str {
    let Some(all) = dates.filter(|d| !d.is_empty()) else { return "none" };
    let Some(newest) = all.iter().flatten().max() else { return "date_unknown" };
    let ends = newest.checked_add_months(Months::new(12)).unwrap_or(*newest);
    if ends < day {
        "expired"
    } else if ends <= day + Days::new(30) {
        "expiring_30_days"
    } else {
        "valid"
    }
}

/// A count about one record, as `describe` sends it.
pub fn bucket_text(n: usize) -> &'static str {
    match n {
        0 => "none",
        1 => "1",
        2..=5 => "2_5",
        _ => "over_5",
    }
}

/// How long ago a day was: `within_7 | 8_30 | 31_180 | older`.
pub fn age_bucket(when: NaiveDate, day: NaiveDate) -> &'static str {
    match (day - when).num_days() {
        ..=7 => "within_7",
        8..=30 => "8_30",
        31..=180 => "31_180",
        _ => "older",
    }
}

/// An event's capacity as a band, never the number.
pub fn capacity_band(capacity: Option<i64>) -> &'static str {
    match capacity {
        None => "none",
        Some(..11) => "under_11",
        Some(11..=25) => "11_25",
        Some(26..=50) => "26_50",
        Some(_) => "over_50",
    }
}

impl Records {
    pub fn registered(&self, e: &book::Event) -> usize {
        e.attendees.iter().filter(|a| a.registered).count()
    }

    /// `full` only when 11 or more are registered and the event is at capacity; otherwise `open_or_full`, so
    /// no count under 11 can be worked out (`tools.md` §6.5).
    pub fn registration(&self, e: &book::Event) -> &'static str {
        let n = self.registered(e) as i64;
        match e.capacity {
            Some(cap) if n >= 11 && n >= cap => "full",
            _ => "open_or_full",
        }
    }

    fn closed(&self, e: &book::Event) -> bool {
        matches!(e.status.as_str(), "completed" | "cancelled") || e.date.is_some_and(|d| d < self.day)
    }

    /// A customer's newest contact: their newest activity's day.
    pub fn last_contact(&self, customer: &str) -> Option<NaiveDate> {
        self.activities
            .iter()
            .filter(|a| a.customer.as_deref() == Some(customer))
            .filter_map(|a| a.date)
            .max()
    }

    pub fn last_contact_bucket(&self, customer: &str) -> &'static str {
        match self.last_contact(customer).map(|d| (self.day - d).num_days()) {
            None => "never",
            Some(..=30) => "within_30",
            Some(31..=180) => "30_180",
            Some(_) => "over_180",
        }
    }

    fn open_tasks(&self, customer: &str) -> impl Iterator<Item = &TaskRec> {
        self.tasks.iter().filter(move |t| t.state == "open" && t.customer.as_deref() == Some(customer))
    }

    /// The nearest open follow-up's bucket: `overdue | within_7 | within_30 | later | none`.
    pub fn follow_up_bucket(&self, customer: &str) -> &'static str {
        let next = self.open_tasks(customer).filter(|t| t.follow_up).filter_map(|t| t.due).min();
        match next.map(|d| (d - self.day).num_days()) {
            None => "none",
            Some(..0) => "overdue",
            Some(0..=7) => "within_7",
            Some(8..=30) => "within_30",
            Some(_) => "later",
        }
    }

    pub fn open_task_state(&self, customer: &str) -> &'static str {
        let open: Vec<&TaskRec> = self.open_tasks(customer).collect();
        if open.is_empty() {
            "none"
        } else if open.iter().any(|t| t.due.is_some_and(|d| d < self.day)) {
            "overdue"
        } else {
            "any"
        }
    }

    pub fn in_force(&self, customer: &str) -> &'static str {
        let mine: Vec<&book::Held> = self.policies_of(customer).collect();
        if mine.iter().any(|p| p.money.in_force(self.day) == Some(true)) {
            "yes"
        } else if mine.iter().any(|p| p.money.status == "pending") {
            "pending"
        } else {
            "no"
        }
    }

    pub fn policy_count(&self, customer: &str) -> &'static str {
        match self.policies_of(customer).count() {
            0 => "0",
            1 => "1",
            _ => "2_plus",
        }
    }

    /// Whether a policy has a standing word of `find`'s `standing` filter.
    fn stands(&self, p: &book::Held, word: &str) -> bool {
        match word {
            "scheduled" => p.money.state(self.day) == "scheduled",
            _ => self.standing(p) == word,
        }
    }

    /// Where a policy stands on the copy's day.
    pub fn standing(&self, p: &book::Held) -> &'static str {
        if p.money.in_force(self.day) == Some(true) {
            "in_force"
        } else {
            match p.money.status.as_str() {
                "pending" => "pending",
                "cancelled" => "cancelled",
                "ended" => "ended",
                _ => "active",
            }
        }
    }

    /// A task's due bucket on the copy's day, as `tasks::due` sorts it.
    pub fn due(&self, t: &TaskRec) -> &'static str {
        if t.state != "open" {
            return "none";
        }
        let tomorrow = self.day + Days::new(1);
        match tasks::due(&t.row, self.day.and_time(chrono::NaiveTime::MIN)) {
            tasks::Due::Overdue => "overdue",
            tasks::Due::Today => "today",
            _ if t.due == Some(tomorrow) => "tomorrow",
            tasks::Due::Week => "next_7_days",
            tasks::Due::Later => "later",
            _ => "none",
        }
    }

    /// The task's link: customer, event, policy or none (`tools.md` §6.7).
    pub fn task_link(&self, t: &TaskRec) -> &'static str {
        if t.direct.is_some() {
            "customer"
        } else if t.policy.is_some() {
            "policy"
        } else if t.event.is_some() {
            "event"
        } else {
            "none"
        }
    }

    pub fn activity_link(&self, a: &ActRec) -> &'static str {
        if a.direct.is_some() {
            "customer"
        } else if a.policy.is_some() {
            "policy"
        } else if a.event.is_some() {
            "event"
        } else {
            "none"
        }
    }

    pub fn documents_of(&self, kind: &str, record: &str) -> usize {
        self.documents.iter().filter(|d| d.links.iter().any(|(k, r)| k == kind && r == record)).count()
    }
}

// ---- Filters ----

/// What a filter's value can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arg {
    Words(&'static [&'static str]),
    Handle(&'static [Prefix]),
    /// A completed or forward period, or a day window.
    When,
    /// A period only.
    Period,
    Flag,
    Year,
    County,
    State,
    Zip3,
    /// `{within_months: 1..12}` or a period.
    T65,
    Days(&'static [u16]),
    /// A catalog plan handle or a CMS plan id.
    Plan,
    /// A category word or a plan type handle.
    Interest,
    /// `today | this_week | next_14_days | next_90_days`, a period or a window.
    EventWhen,
}

/// One filter of the closed set: its name, the kinds it applies to and its value.
struct Def {
    name: &'static str,
    kinds: &'static [Kind],
    arg: Arg,
}

const STATUSES: &[&str] = &["lead", "prospect", "client", "inactive"];
const CATS: &[&str] = &["ma", "mapd", "pdp", "supplement", "ltc", "other"];
/// A policy's standing. `scheduled` is the part of `active` whose effective date is still to come, as the
/// plan mix and `enrollment_sales` count it; `rows` still shows it as `active`.
const STANDINGS: &[&str] = &["in_force", "pending", "active", "scheduled", "cancelled", "ended"];
const SNPS: &[&str] = &["d_snp", "c_snp", "i_snp", "none"];
const BANDS: &[&str] = &["under_65", "65_69", "70_74", "75_79", "80_84", "85_89", "90_plus"];
const MATCHES: &[&str] = &["email", "phone", "name_and_birth", "member_id", "id"];
const LINKS: &[&str] = &["customer", "event", "policy", "none"];
const SOURCES: &[&str] = &["activity", "plan", "policy", "event", "batch", "nura", "none"];
const PURPOSES: &[&str] = &["service", "outreach", "follow_up", "other"];
const DOC_CATS: &[&str] = &["medical", "identification", "financial", "claim", "other"];

use Kind as K;

const DEFS: &[Def] = &[
    Def { name: "status", kinds: &[K::Person], arg: Arg::Words(STATUSES) },
    Def { name: "county", kinds: &[K::Person], arg: Arg::County },
    Def { name: "state", kinds: &[K::Person], arg: Arg::State },
    Def { name: "zip3", kinds: &[K::Person], arg: Arg::Zip3 },
    Def { name: "zip", kinds: &[K::Person], arg: Arg::Handle(&[Prefix::Zip]) },
    Def { name: "age_band", kinds: &[K::Person], arg: Arg::Words(BANDS) },
    Def { name: "t65_in", kinds: &[K::Person], arg: Arg::T65 },
    Def { name: "birthday_within", kinds: &[K::Person], arg: Arg::Days(&[0, 1, 7, 14, 30]) },
    Def { name: "plan_category", kinds: &[K::Person], arg: Arg::Words(CATS) },
    Def { name: "lacks_category", kinds: &[K::Person], arg: Arg::Words(CATS) },
    Def { name: "plan", kinds: &[K::Person, K::Policy], arg: Arg::Plan },
    Def { name: "plan_type", kinds: &[K::Person, K::Policy, K::Plan], arg: Arg::Handle(&[Prefix::PlanType]) },
    Def { name: "carrier", kinds: &[K::Person, K::Policy], arg: Arg::Handle(&[Prefix::CarrierLabel]) },
    Def { name: "snp_type", kinds: &[K::Person, K::Policy], arg: Arg::Words(SNPS) },
    Def { name: "standing", kinds: &[K::Person, K::Policy], arg: Arg::Words(STANDINGS) },
    Def { name: "in_force", kinds: &[K::Person], arg: Arg::Flag },
    Def { name: "ever_client", kinds: &[K::Person], arg: Arg::Flag },
    Def { name: "policy_count", kinds: &[K::Person], arg: Arg::Words(&["0", "1", "2_plus"]) },
    Def { name: "sold_in", kinds: &[K::Person, K::Policy], arg: Arg::When },
    Def { name: "ending_within_days", kinds: &[K::Person, K::Policy], arg: Arg::Days(&[30, 60, 90]) },
    Def {
        name: "soa",
        kinds: &[K::Person],
        arg: Arg::Words(&["none", "date_unknown", "valid", "expiring_30_days", "expired"]),
    },
    Def { name: "interest", kinds: &[K::Person], arg: Arg::Interest },
    Def { name: "joined_in", kinds: &[K::Person], arg: Arg::Period },
    Def {
        name: "last_contact",
        kinds: &[K::Person],
        arg: Arg::Words(&["within_30", "30_180", "over_180", "never"]),
    },
    Def {
        name: "follow_up",
        kinds: &[K::Person],
        arg: Arg::Words(&["overdue", "within_7", "within_30", "later", "none"]),
    },
    Def { name: "open_task", kinds: &[K::Person], arg: Arg::Words(&["none", "any", "overdue"]) },
    Def { name: "do_not_contact", kinds: &[K::Person], arg: Arg::Flag },
    Def {
        name: "ptc",
        kinds: &[K::Person],
        arg: Arg::Words(&["granted", "denied", "unknown", "unverified"]),
    },
    Def { name: "needs_review", kinds: &[K::Person, K::Plan, K::Event], arg: Arg::Flag },
    Def { name: "possible_duplicate", kinds: &[K::Person], arg: Arg::Words(MATCHES) },
    Def { name: "attended_event", kinds: &[K::Person], arg: Arg::Handle(&[Prefix::Event]) },
    Def { name: "category", kinds: &[K::Policy, K::Plan, K::PlanType], arg: Arg::Words(CATS) },
    Def { name: "plan_year", kinds: &[K::Policy], arg: Arg::Year },
    Def { name: "effective_in", kinds: &[K::Policy], arg: Arg::When },
    Def { name: "ended_in", kinds: &[K::Policy], arg: Arg::When },
    Def { name: "from_event", kinds: &[K::Policy], arg: Arg::Handle(&[Prefix::Event]) },
    Def { name: "linked_to_plan", kinds: &[K::Policy], arg: Arg::Flag },
    Def { name: "year", kinds: &[K::Plan], arg: Arg::Year },
    Def { name: "retired", kinds: &[K::Plan], arg: Arg::Words(&["no", "retiring", "retired"]) },
    Def { name: "has_policies", kinds: &[K::Plan], arg: Arg::Flag },
    Def { name: "built_in", kinds: &[K::PlanType], arg: Arg::Flag },
    Def { name: "active", kinds: &[K::PlanType, K::ActivityType], arg: Arg::Flag },
    Def { name: "unused", kinds: &[K::PlanType, K::ActivityType], arg: Arg::Flag },
    Def { name: "when", kinds: &[K::Event], arg: Arg::EventWhen },
    Def {
        name: "kind",
        kinds: &[K::Event],
        arg: Arg::Words(&["seminar", "workshop", "exhibition", "meeting", "other", "not_meeting"]),
    },
    Def {
        name: "status",
        kinds: &[K::Event],
        arg: Arg::Words(&["planned", "in_progress", "completed", "cancelled"]),
    },
    Def { name: "past_due", kinds: &[K::Event], arg: Arg::Flag },
    Def { name: "registration", kinds: &[K::Event], arg: Arg::Words(&["open", "full", "closed"]) },
    Def { name: "venue", kinds: &[K::Event], arg: Arg::Handle(&[Prefix::Venue]) },
    Def {
        name: "weekday",
        kinds: &[K::Event],
        arg: Arg::Words(&["mon", "tue", "wed", "thu", "fri", "sat", "sun"]),
    },
    Def { name: "event", kinds: &[K::Attendee], arg: Arg::Handle(&[Prefix::Event]) },
    Def {
        name: "attendance",
        kinds: &[K::Attendee],
        arg: Arg::Words(&["registered", "attended", "no_show", "unknown"]),
    },
    Def {
        name: "role",
        kinds: &[K::Attendee],
        arg: Arg::Words(&["attendee", "prospect", "lead", "client", "referral", "other"]),
    },
    Def { name: "is_customer", kinds: &[K::Attendee], arg: Arg::Flag },
    Def { name: "state", kinds: &[K::Task], arg: Arg::Words(&["open", "completed", "cancelled"]) },
    Def { name: "purpose", kinds: &[K::Task, K::TaskGroup], arg: Arg::Words(PURPOSES) },
    Def { name: "priority", kinds: &[K::Task], arg: Arg::Words(&["low", "medium", "high"]) },
    Def {
        name: "due",
        kinds: &[K::Task],
        arg: Arg::Words(&["overdue", "today", "tomorrow", "this_week", "next_7_days", "later", "none"]),
    },
    Def { name: "is_follow_up", kinds: &[K::Task], arg: Arg::Flag },
    Def { name: "source", kinds: &[K::Task, K::TaskGroup], arg: Arg::Words(SOURCES) },
    Def { name: "linked", kinds: &[K::Task], arg: Arg::Words(LINKS) },
    Def { name: "group", kinds: &[K::Task], arg: Arg::Handle(&[Prefix::TaskGroup]) },
    Def { name: "completed_in", kinds: &[K::Task], arg: Arg::When },
    Def { name: "type", kinds: &[K::Activity], arg: Arg::Handle(&[Prefix::ActivityType]) },
    Def { name: "in", kinds: &[K::Activity], arg: Arg::When },
    Def { name: "link_kind", kinds: &[K::Activity, K::Document], arg: Arg::Words(LINKS) },
    Def {
        name: "linked_to",
        kinds: &[K::Document],
        arg: Arg::Handle(&[
            Prefix::Person,
            Prefix::Policy,
            Prefix::Plan,
            Prefix::Event,
            Prefix::Task,
            Prefix::Activity,
        ]),
    },
    Def { name: "folder", kinds: &[K::Document], arg: Arg::Handle(&[Prefix::Folder]) },
    Def { name: "category", kinds: &[K::Document], arg: Arg::Words(DOC_CATS) },
    Def { name: "unlinked", kinds: &[K::Document], arg: Arg::Flag },
    Def { name: "unfiled", kinds: &[K::Document], arg: Arg::Flag },
    Def { name: "parent", kinds: &[K::Folder], arg: Arg::Handle(&[Prefix::Folder]) },
    Def { name: "match", kinds: &[K::Duplicate], arg: Arg::Words(MATCHES) },
];

/// Filters inside a one-record scope that map to a Coarse field of the target kind at the same
/// granularity (`tools.md` §5.3 item 11). Any other is withheld. `category` and `doc_category` are checked
/// by value too.
const COARSE_FILTERS: &[(Kind, &str)] = &[
    (K::Policy, "standing"),
    (K::Policy, "category"),
    (K::Policy, "linked_to_plan"),
    (K::Task, "state"),
    (K::Task, "purpose"),
    (K::Task, "priority"),
    (K::Task, "due"),
    (K::Task, "is_follow_up"),
    (K::Task, "source"),
    (K::Task, "linked"),
    (K::Activity, "type"),
    (K::Activity, "link_kind"),
    (K::Event, "kind"),
    (K::Event, "status"),
    (K::Event, "registration"),
    (K::Event, "past_due"),
    (K::Document, "category"),
    (K::Document, "link_kind"),
    (K::Document, "unlinked"),
    (K::Document, "unfiled"),
    (K::Duplicate, "match"),
];

/// Filters that could point at one person, refused while the conversation is about one
/// (`tools.md` §6.1, §7.4).
const POINTS_AT_ONE: &[&str] =
    &["county", "zip3", "zip", "age_band", "t65_in", "birthday_within", "snp_type"];

/// Event windows that run forward from the copy's day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ahead {
    Today,
    ThisWeek,
    Next14Days,
    Next90Days,
}

/// A filter's checked value.
#[derive(Debug, Clone, PartialEq)]
pub enum FValue {
    Word(&'static str),
    Flag(bool),
    Year(u16),
    Days(u16),
    Months(u8),
    Period(Period),
    Window(Window),
    Ahead(Ahead),
    County(Option<Fips>),
    State(Usps),
    Zip3(Zip3),
    CmsPlan(ContractPlanId),
    Cat(Cat),
    /// A handle of the conversation, resolved.
    Ref(Box<Entry>),
}

/// One checked filter.
#[derive(Debug, Clone, PartialEq)]
pub struct Filter {
    pub kind: Kind,
    pub name: &'static str,
    pub value: FValue,
    /// The value as the predicate writes it.
    text: String,
}

impl Filter {
    /// The canonical predicate, such as `status=lead`.
    pub fn predicate(&self) -> String {
        format!("{}={}", self.name, self.text)
    }

    /// Whether it selects a day window, whose count on a person-linked kind is withheld.
    pub fn day_window(&self) -> bool {
        matches!(self.value, FValue::Window(_) | FValue::Ahead(Ahead::Today))
            || (self.name == "due" && matches!(self.value, FValue::Word("today" | "tomorrow")))
    }

    /// The handle it names, when it names one.
    pub fn handle(&self) -> Option<&Entry> {
        match &self.value {
            FValue::Ref(entry) => Some(entry),
            _ => None,
        }
    }

    /// Whether it maps to a Coarse field of its kind (`tools.md` §5.3 item 11).
    pub fn coarse(&self) -> bool {
        let listed = COARSE_FILTERS.contains(&(self.kind, self.name));
        listed
            && match (self.kind, self.name, &self.value) {
                (Kind::Document, "category", FValue::Word(w)) => *w == "other",
                (_, "category", FValue::Word(w)) => *w != "ltc",
                _ => true,
            }
    }

    /// Whether it could point at one person in a conversation about one.
    pub(in crate::ai) fn points_at_one(&self, records: Option<&Records>) -> bool {
        if POINTS_AT_ONE.contains(&self.name) {
            return true;
        }
        match (self.name, &self.value) {
            ("interest", FValue::Cat(Cat::Ltc)) => true,
            ("category", FValue::Word(w)) if self.kind == Kind::Document => *w != "other",
            ("plan", FValue::CmsPlan(_)) => true,
            ("plan", FValue::Ref(entry)) => records.is_none_or(|r| r.snp_plan(entry)),
            _ => false,
        }
    }
}

impl Records {
    /// Whether a catalog plan's policies are on a SNP.
    fn snp_plan(&self, entry: &Entry) -> bool {
        let Target::Record(id) = &entry.target else { return false };
        self.book
            .policies
            .iter()
            .filter(|p| p.plan_id.as_deref() == Some(id))
            .any(|p| p.snp.is_some_and(|s| s != Snp::Standard))
    }
}

/// Each filter of the closed set with every value it takes, as `(kind, name, value)`, for the canary sweep.
/// A handle is written `{prefix}`, such as `{pt}`, for the sweep to fill from the conversation.
#[cfg(test)]
pub(in crate::ai) fn filter_samples() -> Vec<(&'static str, &'static str, Value)> {
    let words = |all: &[&str]| all.iter().map(|w| json!(w)).collect::<Vec<_>>();
    let handle = |p: Prefix| json!(format!("{{{}}}", p.text()));
    let mut out = vec![];
    for def in DEFS {
        let values: Vec<Value> = match def.arg {
            Arg::Words(all) => words(all),
            Arg::Handle(prefixes) => prefixes.iter().map(|p| handle(*p)).collect(),
            Arg::When => {
                words(&["today", "yesterday", "last_7_days", "last_30_days", "2026-11", "ytd", "py2026"])
            }
            Arg::Period => words(&["2026-11", "2026-q4", "ytd", "py2026"]),
            Arg::Flag => vec![json!(true), json!(false)],
            Arg::Year => vec![json!(2026), json!(2027)],
            Arg::County => words(&["39165", "39061", "unknown"]),
            Arg::State => words(&["OH"]),
            Arg::Zip3 => words(&["450"]),
            Arg::T65 => vec![json!({ "within_months": 1 }), json!({ "within_months": 12 }), json!("2027-01")],
            Arg::Days(all) => all.iter().map(|n| json!(n)).collect(),
            Arg::Plan => vec![json!("H0001-002-000"), handle(Prefix::Plan)],
            Arg::Interest => [words(CATS), vec![handle(Prefix::PlanType)]].concat(),
            Arg::EventWhen => {
                words(&["today", "this_week", "next_14_days", "next_90_days", "last_30_days", "2026-11"])
            }
        };
        for kind in def.kinds {
            out.extend(values.iter().map(|v| (kind.name(), def.name, v.clone())));
        }
    }
    out
}

/// The where-schema: one filter per item, `{name: value}`, each name of the closed set. The schema names
/// the filters only, to keep every request small; `parse_filter` checks each value against its filter's
/// closed form and refuses anything else with `invalid_input`.
pub fn filter_schema() -> Value {
    let mut names: Vec<&str> = DEFS.iter().map(|d| d.name).chain(super::app::filter_names()).collect();
    names.sort_unstable();
    names.dedup();
    let props: Vec<(&str, Value)> = names.into_iter().map(|n| (n, json!(true))).collect();
    super::schema::object(&props, &[])
}

/// Reads a short period.
pub(in crate::ai) fn period_of(text: &str) -> Option<Period> {
    let value = if text == "ytd" {
        json!("ytd")
    } else if let Some(year) = text.strip_prefix("py") {
        json!({ "plan_year": year.parse::<u16>().ok()? })
    } else if let Some((year, q)) = text.split_once("-q") {
        json!({ "quarter": { "year": year.parse::<u16>().ok()?, "q": q.parse::<u8>().ok()? } })
    } else {
        json!({ "month": text })
    };
    serde_json::from_value(value).ok()
}

pub(in crate::ai) fn window_of(text: &str) -> Option<Window> {
    serde_json::from_value(json!(text)).ok()
}

/// Reads one filter for a kind: `{name: value}`. Handles must be of this conversation.
pub fn parse_filter(
    db: &Connection,
    map: &HandleMap,
    kind: Kind,
    raw: &Value,
) -> std::result::Result<Filter, Code> {
    let Some((name, value)) = raw.as_object().filter(|o| o.len() == 1).and_then(|o| o.iter().next()) else {
        return Err(Code::InvalidInput);
    };
    let def = DEFS.iter().find(|d| d.name == name && d.kinds.contains(&kind)).ok_or(Code::InvalidInput)?;
    let resolve = |text: &str, prefixes: &[Prefix]| -> std::result::Result<FValue, Code> {
        let prefix =
            text.split_once('_').and_then(|(p, _)| Prefix::from_text(p)).ok_or(Code::InvalidInput)?;
        if !prefixes.contains(&prefix) {
            return Err(Code::InvalidInput);
        }
        match map.resolve(db, text, prefix) {
            Ok(entry) => Ok(FValue::Ref(Box::new(entry))),
            Err(HandleError::Vault(_)) => Err(Code::ToolFailed),
            Err(_) => Err(Code::UnknownHandle),
        }
    };
    let bad = Code::InvalidInput;
    let as_str = || value.as_str().ok_or(bad);
    let parsed = match def.arg {
        Arg::Words(words) => {
            let w = as_str()?;
            FValue::Word(words.iter().find(|x| **x == w).copied().ok_or(bad)?)
        }
        Arg::Handle(prefixes) => resolve(as_str()?, prefixes)?,
        Arg::When => match value.as_str().and_then(window_of) {
            Some(w) => FValue::Window(w),
            None => FValue::Period(period_of(as_str()?).ok_or(bad)?),
        },
        Arg::Period => FValue::Period(period_of(as_str()?).ok_or(bad)?),
        Arg::Flag => FValue::Flag(value.as_bool().ok_or(bad)?),
        Arg::Year => FValue::Year(value.as_u64().and_then(|y| u16::try_from(y).ok()).ok_or(bad)?),
        Arg::County => match as_str()? {
            "unknown" => FValue::County(None),
            t => FValue::County(Some(Fips::parse(t).ok_or(bad)?)),
        },
        Arg::State => FValue::State(Usps::parse(as_str()?).ok_or(bad)?),
        Arg::Zip3 => FValue::Zip3(Zip3::parse(as_str()?).ok_or(bad)?),
        Arg::T65 => match value.get("within_months").and_then(Value::as_u64) {
            Some(n @ 1..=12) => FValue::Months(n as u8),
            Some(_) => return Err(bad),
            None => FValue::Period(period_of(as_str()?).ok_or(bad)?),
        },
        Arg::Days(days) => {
            let n = value.as_u64().and_then(|n| u16::try_from(n).ok()).ok_or(bad)?;
            if !days.contains(&n) {
                return Err(bad);
            }
            FValue::Days(n)
        }
        Arg::Plan => {
            let t = as_str()?;
            match ContractPlanId::parse(t) {
                Some(id) => FValue::CmsPlan(id),
                None => resolve(t, &[Prefix::Plan])?,
            }
        }
        Arg::Interest => {
            let t = as_str()?;
            match book::cat_of(t) {
                Some(cat) => FValue::Cat(cat),
                None => resolve(t, &[Prefix::PlanType])?,
            }
        }
        Arg::EventWhen => match value.as_str() {
            Some("today") => FValue::Ahead(Ahead::Today),
            Some("this_week") => FValue::Ahead(Ahead::ThisWeek),
            Some("next_14_days") => FValue::Ahead(Ahead::Next14Days),
            Some("next_90_days") => FValue::Ahead(Ahead::Next90Days),
            Some(other) => match window_of(other) {
                Some(w) => FValue::Window(w),
                None => FValue::Period(period_of(other).ok_or(bad)?),
            },
            None => return Err(bad),
        },
    };
    let text = match &parsed {
        FValue::Ref(entry) => entry.handle.to_string(),
        _ => match value {
            Value::String(t) => t.clone(),
            other => other.to_string(),
        },
    };
    Ok(Filter { kind, name: def.name, value: parsed, text })
}

/// The first and last day of a window on `day`.
pub(in crate::ai) fn window_days(window: Window, day: NaiveDate) -> (NaiveDate, NaiveDate) {
    match window {
        Window::Today => (day, day),
        Window::Yesterday => (day - Days::new(1), day - Days::new(1)),
        Window::Last7Days => (day - Days::new(6), day),
        Window::Last30Days => (day - Days::new(29), day),
    }
}

impl Records {
    /// Whether a day falls in a period or window, on the copy's day.
    fn in_when(&self, value: &FValue, at: Option<NaiveDate>) -> bool {
        let Some(at) = at else { return false };
        let (from, to) = match value {
            FValue::Period(p) => book::span(*p, self.day),
            FValue::Window(w) => window_days(*w, self.day),
            FValue::Ahead(a) => {
                let monday = agg::week_cut(self.day);
                match a {
                    Ahead::Today => (self.day, self.day),
                    Ahead::ThisWeek => (monday, monday + Days::new(6)),
                    Ahead::Next14Days => (self.day, self.day + Days::new(14)),
                    Ahead::Next90Days => (self.day, self.day + Days::new(90)),
                }
            }
            _ => return false,
        };
        from <= at && at <= to
    }

    fn handle_ids(entry: &Entry) -> Vec<String> {
        match &entry.target {
            Target::Record(id) | Target::Value(id) => vec![id.clone()],
            Target::Set(set) => set.members.clone(),
            _ => vec![],
        }
    }

    /// Whether one record meets one filter.
    pub fn meets(&self, kind: Kind, id: &str, f: &Filter) -> bool {
        let word = match &f.value {
            FValue::Word(w) => *w,
            _ => "",
        };
        let flag = matches!(f.value, FValue::Flag(true));
        let ids = |e: &Entry| Records::handle_ids(e);
        match kind {
            Kind::Person => self.person_meets(id, f, word, flag),
            Kind::Policy => {
                let Some(p) = self.policy(id) else { return false };
                self.policy_meets(p, f, word, flag)
            }
            Kind::Plan => {
                let Some(p) = self.plan(id) else { return false };
                match (f.name, &f.value) {
                    ("plan_type", FValue::Ref(e)) => ids(e).contains(&p.plan_type),
                    ("category", _) => cat_word(p.cat) == word,
                    ("year", FValue::Year(y)) => p.year == Some(*y),
                    ("retired", _) => {
                        let state = match p.retired {
                            None => "no",
                            Some(d) if d > self.day => "retiring",
                            Some(_) => "retired",
                        };
                        state == word
                    }
                    ("needs_review", _) => p.review == flag,
                    ("has_policies", _) => {
                        self.book.policies.iter().any(|x| x.plan_id.as_deref() == Some(id)) == flag
                    }
                    _ => false,
                }
            }
            Kind::PlanType => {
                let Some(t) = self.plan_types.iter().find(|t| t.id == id) else { return false };
                let used = self.plans.iter().any(|p| p.plan_type == id);
                match f.name {
                    "category" => cat_word(t.cat) == word,
                    "built_in" => t.built_in == flag,
                    "active" => t.active == flag,
                    "unused" => !used == flag,
                    _ => false,
                }
            }
            Kind::ActivityType => {
                let Some(t) = self.activity_types.iter().find(|t| t.id == id) else { return false };
                let used = self.activities.iter().any(|a| a.kind == id);
                match f.name {
                    "active" => t.active == flag,
                    "unused" => !used == flag,
                    _ => false,
                }
            }
            Kind::Event => {
                let Some(e) = self.event(id) else { return false };
                self.event_meets(e, f, word, flag)
            }
            Kind::Attendee => {
                let Some((e, a)) = self.attendee(id) else { return false };
                match (f.name, &f.value) {
                    ("event", FValue::Ref(entry)) => ids(entry).contains(&e.id),
                    ("attendance", _) => {
                        let state = match (a.registered, a.attended) {
                            (_, true) => "attended",
                            (true, false) if self.closed(e) => "no_show",
                            (true, false) => "registered",
                            (false, false) => "unknown",
                        };
                        state == word
                    }
                    ("role", _) => a.role.as_deref() == Some(word),
                    ("is_customer", _) => a.customer.is_some() == flag,
                    _ => false,
                }
            }
            Kind::Task => {
                let Some(t) = self.task(id) else { return false };
                match (f.name, &f.value) {
                    ("state", _) => t.state == word,
                    ("purpose", _) => t.purpose == word,
                    ("priority", _) => t.priority == word,
                    ("due", _) if word == "this_week" => {
                        let monday = agg::week_cut(self.day);
                        t.state == "open" && t.due.is_some_and(|d| monday <= d && d <= monday + Days::new(6))
                    }
                    ("due", _) => self.due(t) == word,
                    ("is_follow_up", _) => t.follow_up == flag,
                    ("source", _) => t.source == word,
                    ("linked", _) => self.task_link(t) == word,
                    ("group", FValue::Ref(e)) => t.group.as_ref().is_some_and(|g| ids(e).contains(g)),
                    ("completed_in", v) => t.state == "completed" && self.in_when(v, t.completed),
                    _ => false,
                }
            }
            Kind::TaskGroup => {
                let mine: Vec<&TaskRec> =
                    self.tasks.iter().filter(|t| t.group.as_deref() == Some(id)).collect();
                match f.name {
                    "purpose" => mine.first().is_some_and(|t| t.purpose == word),
                    "source" => mine.first().is_some_and(|t| t.source == word),
                    _ => false,
                }
            }
            Kind::Activity => {
                let Some(a) = self.activity(id) else { return false };
                match (f.name, &f.value) {
                    ("type", FValue::Ref(e)) => ids(e).contains(&a.kind),
                    ("in", v) => self.in_when(v, a.date),
                    ("link_kind", _) => self.activity_link(a) == word,
                    _ => false,
                }
            }
            Kind::Document => {
                let Some(d) = self.document(id) else { return false };
                match (f.name, &f.value) {
                    ("linked_to", FValue::Ref(e)) => {
                        let kind = link_kind_of(e.handle.prefix());
                        let targets = ids(e);
                        d.links.iter().any(|(k, r)| Some(k.as_str()) == kind && targets.contains(r))
                    }
                    ("link_kind", _) => match word {
                        "none" => d.links.is_empty(),
                        w => d.links.iter().any(|(k, _)| k == w),
                    },
                    ("folder", FValue::Ref(e)) => {
                        let outer = ids(e);
                        d.folder.as_ref().is_some_and(|f| outer.iter().any(|o| self.within(f, o)))
                    }
                    ("category", _) => doc_word(d.category) == word,
                    ("unlinked", _) => d.links.is_empty() == flag,
                    ("unfiled", _) => d.folder.is_none() == flag,
                    _ => false,
                }
            }
            Kind::Folder => {
                let Some(x) = self.folders.iter().find(|x| x.id == id) else { return false };
                match (f.name, &f.value) {
                    ("parent", FValue::Ref(e)) => x.parent.as_ref().is_some_and(|p| ids(e).contains(p)),
                    _ => false,
                }
            }
            Kind::Duplicate => f.name == "match" && id.ends_with(&format!("+{word}")),
        }
    }

    fn person_meets(&self, id: &str, f: &Filter, word: &str, flag: bool) -> bool {
        let Some(p) = self.person(id) else { return false };
        let who = self.who.get(id).cloned().unwrap_or_default();
        let ids = |e: &Entry| Records::handle_ids(e);
        let mine = || self.policies_of(id);
        match (f.name, &f.value) {
            ("status", _) => p.status.map(status_word) == Some(word),
            ("county", FValue::County(c)) => p.county == *c,
            ("state", FValue::State(s)) => p.state == Some(*s),
            ("zip3", FValue::Zip3(z)) => p.zip3 == Some(*z),
            // A typed ZIP is matched on its first three digits only on the device; the count is withheld.
            ("zip", FValue::Ref(e)) => match &e.target {
                Target::Value(zip) => agg::zip3(zip).is_some_and(|z| p.zip3 == Some(z)),
                _ => false,
            },
            ("age_band", _) => {
                let band = p.birth.as_deref().and_then(parse_date).map(|b| agg::age_band(b, self.day));
                band.map(band_word) == Some(word)
            }
            ("t65_in", value) => {
                let Some(birth) = p.birth.as_deref() else { return false };
                let (from, to) = match value {
                    FValue::Months(n) => {
                        let end = self.day.checked_add_months(Months::new(u32::from(*n))).unwrap_or(self.day);
                        (self.day, end - Days::new(1))
                    }
                    FValue::Period(period) => book::span(*period, self.day),
                    _ => return false,
                };
                let window = (to - from).num_days().max(0);
                age::turning_65(birth, from, window).is_some()
            }
            ("birthday_within", FValue::Days(n)) => {
                let Some(birth) = p.birth.as_deref().and_then(parse_date) else { return false };
                (0..=i64::from(*n)).any(|d| {
                    let at = self.day + Days::new(d as u64);
                    at.month() == birth.month() && at.day() == birth.day()
                })
            }
            ("plan_category", _) => mine().any(|h| open(self, h) && cat_word(h.cat) == word),
            ("lacks_category", _) => !mine().any(|h| open(self, h) && cat_word(h.cat) == word),
            ("plan", FValue::Ref(e)) => {
                let plans = ids(e);
                mine().any(|h| open(self, h) && h.plan_id.as_ref().is_some_and(|x| plans.contains(x)))
            }
            ("plan", FValue::CmsPlan(c)) => mine().any(|h| open(self, h) && h.cms == Some(*c)),
            ("plan_type", FValue::Ref(e)) => {
                let kinds = ids(e);
                mine().any(|h| self.policy_type(h).is_some_and(|t| kinds.contains(&t)))
            }
            ("carrier", FValue::Ref(e)) => {
                let labels: Vec<String> = ids(e).iter().map(|l| l.to_lowercase()).collect();
                mine().any(|h| labels.contains(&h.label.to_lowercase()))
            }
            ("snp_type", _) => mine().any(|h| h.snp.map(snp_word) == Some(word)),
            ("standing", _) => mine().any(|h| self.stands(h, word)),
            ("in_force", _) => (self.in_force(id) == "yes") == flag,
            ("ever_client", _) => who.was_client == flag,
            ("policy_count", _) => self.policy_count(id) == word,
            ("sold_in", v) => mine().any(|h| self.in_when(v, h.sale)),
            ("ending_within_days", FValue::Days(n)) => mine().any(|h| ends_within(self, h, *n)),
            ("soa", _) => soa_state(self.proofs.get(id), self.day) == word,
            ("interest", FValue::Cat(c)) => who.interests.iter().any(|(_, x)| x == c),
            ("interest", FValue::Ref(e)) => {
                let kinds = ids(e);
                who.interests.iter().any(|(k, _)| kinds.contains(k))
            }
            ("joined_in", v) => self.in_when(v, who.joined),
            ("last_contact", _) => self.last_contact_bucket(id) == word,
            ("follow_up", _) => self.follow_up_bucket(id) == word,
            ("open_task", _) => self.open_task_state(id) == word,
            ("do_not_contact", _) => who.do_not_contact == flag,
            ("ptc", _) => who.permission == word,
            ("needs_review", _) => p.review == flag,
            ("possible_duplicate", _) => {
                self.duplicates.iter().any(|(a, b, why)| why == word && (a == id || b == id))
            }
            ("attended_event", FValue::Ref(e)) => {
                let events = ids(e);
                self.book
                    .events
                    .iter()
                    .filter(|ev| events.contains(&ev.id))
                    .any(|ev| ev.attendees.iter().any(|a| a.attended && a.customer.as_deref() == Some(id)))
            }
            _ => false,
        }
    }

    fn policy_meets(&self, p: &book::Held, f: &Filter, word: &str, flag: bool) -> bool {
        let ids = |e: &Entry| Records::handle_ids(e);
        match (f.name, &f.value) {
            ("category", _) => cat_word(p.cat) == word,
            ("plan", FValue::Ref(e)) => p.plan_id.as_ref().is_some_and(|x| ids(e).contains(x)),
            ("plan", FValue::CmsPlan(c)) => p.cms == Some(*c),
            ("plan_type", FValue::Ref(e)) => self.policy_type(p).is_some_and(|t| ids(e).contains(&t)),
            ("carrier", FValue::Ref(e)) => ids(e).iter().any(|l| l.to_lowercase() == p.label.to_lowercase()),
            ("snp_type", _) => p.snp.map(snp_word) == Some(word),
            ("standing", _) => self.stands(p, word),
            ("plan_year", FValue::Year(y)) => p.plan_year == Some(*y),
            ("sold_in", v) => self.in_when(v, p.sale),
            ("effective_in", v) => self.in_when(v, p.money.effective),
            ("ended_in", v) => self.in_when(v, p.money.end),
            ("ending_within_days", FValue::Days(n)) => ends_within(self, p, *n),
            ("from_event", FValue::Ref(e)) => {
                let events = ids(e);
                self.book.events.iter().filter(|ev| events.contains(&ev.id)).any(|ev| {
                    ev.links.iter().any(|(at, _, _)| {
                        self.book.policies.get(*at).is_some_and(|x| x.money.id == p.money.id)
                    })
                })
            }
            ("linked_to_plan", _) => p.plan_id.is_some() == flag,
            _ => false,
        }
    }

    fn event_meets(&self, e: &book::Event, f: &Filter, word: &str, flag: bool) -> bool {
        let ids = |x: &Entry| Records::handle_ids(x);
        match (f.name, &f.value) {
            ("when", v) => self.in_when(v, e.date),
            ("kind", _) => match word {
                "not_meeting" => e.kind != Some(EventKind::Meeting),
                w => e.kind.map(event_kind_word) == Some(w),
            },
            ("status", _) => e.status == word,
            ("past_due", _) => {
                let due = matches!(e.status.as_str(), "planned" | "in_progress")
                    && e.date.is_some_and(|d| d < self.day);
                due == flag
            }
            ("needs_review", _) => e.review == flag,
            ("registration", _) => match word {
                "full" => self.registration(e) == "full",
                "closed" => self.closed(e),
                _ => !self.closed(e) && self.registration(e) != "full",
            },
            ("venue", FValue::Ref(x)) => e.venue.as_ref().is_some_and(|v| ids(x).contains(v)),
            ("weekday", _) => e.date.is_some_and(|d| weekday_word(d) == word),
            _ => false,
        }
    }
}

/// Whether a policy's standing is open: pending or in force on the copy's day.
fn open(r: &Records, h: &book::Held) -> bool {
    matches!(r.standing(h), "pending" | "in_force")
}

fn ends_within(r: &Records, h: &book::Held, days: u16) -> bool {
    h.money.end.is_some_and(|end| r.day <= end && end <= r.day + Days::new(u64::from(days)))
}

fn link_kind_of(prefix: Prefix) -> Option<&'static str> {
    Some(match prefix {
        Prefix::Person => "customer",
        Prefix::Policy => "policy",
        Prefix::Plan => "plan",
        Prefix::Event => "event",
        Prefix::Task => "task",
        Prefix::Activity => "activity",
        _ => return None,
    })
}

pub fn status_word(s: Status) -> &'static str {
    match s {
        Status::Lead => "lead",
        Status::Prospect => "prospect",
        Status::Client => "client",
        Status::Inactive => "inactive",
    }
}

pub fn cat_word(c: Cat) -> &'static str {
    match c {
        Cat::Ma => "ma",
        Cat::Mapd => "mapd",
        Cat::Pdp => "pdp",
        Cat::Supplement => "supplement",
        Cat::Ltc => "ltc",
        Cat::Other => "other",
    }
}

fn snp_word(s: Snp) -> &'static str {
    match s {
        Snp::Dual => "d_snp",
        Snp::Chronic => "c_snp",
        Snp::Institutional => "i_snp",
        Snp::Standard => "none",
    }
}

fn band_word(b: Band) -> &'static str {
    BANDS[b as usize]
}

pub fn doc_word(c: DocCat) -> &'static str {
    match c {
        DocCat::Medical => "medical",
        DocCat::Identification => "identification",
        DocCat::Financial => "financial",
        DocCat::Claim => "claim",
        DocCat::Other => "other",
    }
}

pub fn event_kind_word(k: EventKind) -> &'static str {
    match k {
        EventKind::Seminar => "seminar",
        EventKind::Workshop => "workshop",
        EventKind::Exhibition => "exhibition",
        EventKind::Meeting => "meeting",
        EventKind::Other => "other",
    }
}

pub fn weekday_word(d: NaiveDate) -> &'static str {
    ["mon", "tue", "wed", "thu", "fri", "sat", "sun"][d.weekday().num_days_from_monday() as usize]
}

// ---- Relations ----

/// The records of `target` related to the scope's records of `scope` (`tools.md` §5.4). `None` when the
/// pair isn't in the table.
pub(in crate::ai) fn related(r: &Records, target: Kind, scope: Kind, of: &[String]) -> Option<Vec<String>> {
    let has = |id: &Option<String>| id.as_ref().is_some_and(|x| of.contains(x));
    let keep = |ids: Vec<String>, test: &dyn Fn(&str) -> bool| ids.into_iter().filter(|i| test(i)).collect();
    let all = r.ids(target);
    Some(match (target, scope) {
        (Kind::Person, Kind::Person) => keep(all, &|i| of.iter().any(|o| o == i)),
        (Kind::Person, Kind::Event) => {
            let mut people: BTreeSet<String> = BTreeSet::new();
            for e in r.book.events.iter().filter(|e| of.contains(&e.id)) {
                people.extend(e.attendees.iter().filter_map(|a| a.customer.clone()));
            }
            keep(all, &|i| people.contains(i))
        }
        (Kind::Person, Kind::Policy) => {
            let holders: BTreeSet<String> = r
                .book
                .policies
                .iter()
                .filter(|p| of.contains(&p.money.id))
                .filter_map(|p| p.customer.clone())
                .collect();
            keep(all, &|i| holders.contains(i))
        }
        (Kind::Policy, Kind::Person) => keep(all, &|i| r.policy(i).is_some_and(|p| has(&p.customer))),
        (Kind::Policy, Kind::Plan) => keep(all, &|i| r.policy(i).is_some_and(|p| has(&p.plan_id))),
        (Kind::Policy, Kind::Event) => {
            let mut linked = BTreeSet::new();
            for e in r.book.events.iter().filter(|e| of.contains(&e.id)) {
                linked.extend(
                    e.links
                        .iter()
                        .filter_map(|(at, _, _)| r.book.policies.get(*at).map(|p| p.money.id.clone())),
                );
            }
            keep(all, &|i| linked.contains(i))
        }
        (Kind::Task, Kind::Person) => keep(all, &|i| r.task(i).is_some_and(|t| has(&t.customer))),
        (Kind::Task, Kind::Event) => keep(all, &|i| r.task(i).is_some_and(|t| has(&t.event))),
        (Kind::Task, Kind::Policy) => keep(all, &|i| r.task(i).is_some_and(|t| has(&t.policy))),
        (Kind::Task, Kind::TaskGroup) => keep(all, &|i| r.task(i).is_some_and(|t| has(&t.group))),
        (Kind::Activity, Kind::Person) => keep(all, &|i| r.activity(i).is_some_and(|a| has(&a.customer))),
        (Kind::Activity, Kind::Event) => keep(all, &|i| r.activity(i).is_some_and(|a| has(&a.event))),
        (Kind::Activity, Kind::Policy) => keep(all, &|i| r.activity(i).is_some_and(|a| has(&a.policy))),
        (Kind::Document, Kind::Folder) => keep(all, &|i| {
            r.document(i).and_then(|d| d.folder.as_ref()).is_some_and(|f| of.iter().any(|o| r.within(f, o)))
        }),
        (
            Kind::Document,
            Kind::Person | Kind::Policy | Kind::Plan | Kind::Event | Kind::Task | Kind::Activity,
        ) => {
            let kind = link_kind_of(scope.prefix())?;
            keep(all, &|i| {
                r.document(i).is_some_and(|d| d.links.iter().any(|(k, x)| k == kind && of.contains(x)))
            })
        }
        (Kind::Event, Kind::Person) => keep(all, &|i| {
            r.event(i)
                .is_some_and(|e| e.attendees.iter().any(|a| (a.registered || a.attended) && has(&a.customer)))
        }),
        (Kind::Attendee, Kind::Event) => {
            keep(all, &|i| r.attendee(i).is_some_and(|(e, _)| of.contains(&e.id)))
        }
        (Kind::Duplicate, Kind::Person) => keep(all, &|i| {
            r.duplicates
                .iter()
                .any(|(a, b, why)| pair_id(a, b, why) == i && (of.contains(a) || of.contains(b)))
        }),
        _ => return None,
    })
}

/// Whether `(target, scope)` is a pair of the `of:` table.
pub fn relates(target: Kind, scope: Kind) -> bool {
    matches!(
        (target, scope),
        (Kind::Person, Kind::Person | Kind::Event | Kind::Policy)
            | (Kind::Policy, Kind::Person | Kind::Plan | Kind::Event)
            | (Kind::Task, Kind::Person | Kind::Event | Kind::Policy | Kind::TaskGroup)
            | (Kind::Activity, Kind::Person | Kind::Event | Kind::Policy)
            | (
                Kind::Document,
                Kind::Person
                    | Kind::Policy
                    | Kind::Plan
                    | Kind::Event
                    | Kind::Task
                    | Kind::Activity
                    | Kind::Folder
            )
            | (Kind::Event, Kind::Person)
            | (Kind::Attendee, Kind::Event)
            | (Kind::Duplicate, Kind::Person)
    )
}

// ---- Recipes ----

/// How a set was made, kept with it so any one predicate can be dropped and the set made again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recipe {
    pub kind: Kind,
    /// The filters as the call gave them, checked.
    #[serde(rename = "where")]
    pub filters: Vec<Value>,
    pub of: Option<Of>,
}

/// What a set was made `of:`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Of {
    /// One record, by its kind and id.
    One { kind: Kind, id: String },
    /// A set made by `find`, by its own recipe.
    Made { recipe: Box<Recipe> },
    /// A set from another tool: its frozen members and lineage.
    Frozen { kind: Kind, members: Vec<String>, lineage: Vec<String> },
}

/// What a set handle stores in `scope` for a set `find` made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Made {
    pub find: Recipe,
}

impl Recipe {
    /// The recipe of a set `find` made, when the set holds one.
    pub fn of_set(set: &Set) -> Option<Recipe> {
        let made: Made = serde_json::from_str(set.scope.as_deref()?).ok()?;
        Some(made.find)
    }

    /// The `of:` part for a set used as a scope: its recipe, or its frozen members.
    pub fn of_parent(set: &Set) -> Option<Of> {
        let kind = Kind::of_prefix(set.member_kind)?;
        Some(match Recipe::of_set(set) {
            Some(recipe) => Of::Made { recipe: Box::new(recipe) },
            None => Of::Frozen { kind, members: set.members.clone(), lineage: set.lineage.clone() },
        })
    }

    /// The members the recipe makes on these records, with `drop` left out of every step's filters.
    /// `None` when a frozen parent holds `drop`, so the set can't be made without it.
    pub(in crate::ai) fn members(
        &self,
        db: &Connection,
        map: &HandleMap,
        r: &Records,
        drop: Option<&str>,
    ) -> std::result::Result<Option<Vec<String>>, Code> {
        let filters: Vec<Filter> = self
            .filters
            .iter()
            .map(|f| parse_filter(db, map, self.kind, f))
            .collect::<std::result::Result<_, _>>()?;
        let base = match &self.of {
            None => r.ids(self.kind),
            Some(Of::One { kind, id }) => {
                related(r, self.kind, *kind, std::slice::from_ref(id)).ok_or(Code::InvalidInput)?
            }
            Some(Of::Made { recipe }) => {
                let Some(parents) = recipe.members(db, map, r, drop)? else { return Ok(None) };
                related(r, self.kind, recipe.kind, &parents).ok_or(Code::InvalidInput)?
            }
            Some(Of::Frozen { kind, members, lineage }) => {
                if drop.is_some_and(|d| lineage.iter().any(|l| l == d)) {
                    return Ok(None);
                }
                related(r, self.kind, *kind, members).ok_or(Code::InvalidInput)?
            }
        };
        let kept = filters.iter().filter(|f| drop != Some(f.predicate().as_str())).collect::<Vec<_>>();
        Ok(Some(base.into_iter().filter(|id| kept.iter().all(|f| r.meets(self.kind, id, f))).collect()))
    }
}

/// The live members of a set `find` made, read from the vault now: the display path of a day-window set
/// (`tools.md` §5.7). `None` for a set that has no recipe or can't be made again. Only ids come back.
pub fn live_members(db: &Connection, conversation: &str, set: &Set) -> Result<Option<Vec<String>>> {
    let Some(recipe) = Recipe::of_set(set) else { return Ok(None) };
    let copy = Snapshot::live(db, crate::ai::project::BOOK)?;
    let records = Records::read(db, &copy, crate::records::today())?;
    let map = HandleMap::new(conversation);
    match recipe.members(db, &map, &records, None) {
        Ok(found) => Ok(found),
        Err(Code::ToolFailed) => Err(AppError::Storage),
        Err(_) => Ok(None),
    }
}

/// Whether a set was made book-wide: by `find` with no `of:`, by a book tool, or as a row view of a
/// book-wide set (`rows` notes it in the view's scope).
pub fn book_wide(set: &Set) -> bool {
    if let Some(recipe) = Recipe::of_set(set) {
        return recipe.of.is_none();
    }
    let scope: Value = set.scope.as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
    match scope.get("view") {
        Some(_) => scope["book_wide"] == true,
        None => true,
    }
}

/// Whether a set's lineage holds a day window, so its display follows the live members.
pub fn day_window(set: &Set) -> bool {
    let windows = ["\"today\"", "today", "yesterday", "last_7_days", "last_30_days", "tomorrow"];
    set.lineage.iter().any(|l| l.split_once('=').is_some_and(|(_, v)| windows.contains(&v)))
}

/// Whether an entry is a scope about one person (`tools.md` §5.3 item 7a).
pub fn person_scope(db: &Connection, map: &HandleMap, entry: &Entry) -> Result<bool> {
    match map.person_scope(db, entry) {
        Ok(found) => Ok(found),
        Err(HandleError::Vault(e)) => Err(e),
        Err(_) => Ok(false),
    }
}

/// Whether an entry is a one-record scope the user introduced: a `p_`, `pol_`, `t_` or `a_`.
pub fn one_record(entry: &Entry) -> bool {
    entry.origin == Origin::User
        && matches!(entry.handle.prefix(), Prefix::Person | Prefix::Policy | Prefix::Task | Prefix::Activity)
}
