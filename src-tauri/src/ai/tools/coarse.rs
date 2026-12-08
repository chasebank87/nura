//! Coarse fields: what `describe` and a person's own `rows()` say about one record (`tools.md` §6). Every
//! value is a closed word, a flag, a handle or a typed month. No name, note, exact date, money, geography,
//! age band, SNP type or plan name is here: LTC goes as `other`, a carrier on a SNP plan as
//! `other_carrier`, and a sensitive document category as `other`.

use chrono::{Datelike, Days, NaiveDate};
use serde::{Serialize, Serializer, ser::SerializeMap};
use serde_json::{Value, json};

use super::{
    Ctx,
    kinds::{self, Kind, Records},
    schema as s,
};
use crate::{
    ai::{
        agg::{self, Count},
        handles::Target,
        wire::{CarrierId, Cat, EventKind, Handle, Prefix, RowRef, YearMonth, wire_types},
    },
    error::Result,
};

/// Declares a closed set of words with their text.
macro_rules! words {
    ($name:ident { $($v:ident = $t:literal),* $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
        pub enum $name { $(#[serde(rename = $t)] $v),* }

        #[allow(dead_code)]
        impl $name {
            pub const ALL: &[$name] = &[$($name::$v),*];

            pub fn of(text: &str) -> Option<$name> {
                match text { $($t => Some($name::$v),)* _ => None }
            }

            pub fn text(self) -> &'static str {
                match self { $($name::$v => $t),* }
            }
        }
    };
}

words!(Word {
    Lead = "lead", Prospect = "prospect", Client = "client", Inactive = "inactive",
    Under1y = "under_1y", From1To3y = "1_3y", Over3y = "over_3y", Unknown = "unknown",
    Ma = "ma", Mapd = "mapd", Pdp = "pdp", Supplement = "supplement", Other = "other",
    OtherCarrier = "other_carrier",
    Yes = "yes", Pending = "pending", No = "no",
    Zero = "0", One = "1", TwoPlus = "2_plus",
    Within30 = "within_30", From30To180 = "30_180", Over180 = "over_180", Never = "never",
    Overdue = "overdue", Within7 = "within_7", Later = "later", None = "none",
    From2To5 = "2_5", Over5 = "over_5", OneTime = "one", TwoTimes = "two_plus",
    Granted = "granted", Denied = "denied", Unverified = "unverified",
    Call = "call", Text = "text", Email = "email", Mail = "mail",
    Valid = "valid", Expiring30Days = "expiring_30_days", Expired = "expired", DateUnknown = "date_unknown",
    InForce = "in_force", Active = "active", Cancelled = "cancelled", Ended = "ended",
    Started = "started", Undated = "undated", From31To90 = "31_90", Passed = "passed",
    Retiring = "retiring", Retired = "retired",
    Seminar = "seminar", Workshop = "workshop", Exhibition = "exhibition", Meeting = "meeting",
    Planned = "planned", InProgress = "in_progress", Completed = "completed",
    Mon = "mon", Tue = "tue", Wed = "wed", Thu = "thu", Fri = "fri", Sat = "sat", Sun = "sun",
    Today = "today", From1To7 = "1_7", From8To14 = "8_14", Past = "past",
    Full = "full", OpenOrFull = "open_or_full",
    Under11 = "under_11", From11To25 = "11_25", From26To50 = "26_50", Over50 = "over_50",
    Open = "open", Service = "service", Outreach = "outreach", FollowUp = "follow_up",
    Low = "low", Medium = "medium", High = "high",
    Tomorrow = "tomorrow", Next7Days = "next_7_days",
    Activity = "activity", Plan = "plan", Policy = "policy", Event = "event", Batch = "batch", Nura = "nura",
    Customer = "customer", Task = "task",
    From8To30 = "8_30", From31To180 = "31_180", Older = "older",
    WithinHour = "within_hour", Days1To7 = "1_7d", Days8To30 = "8_30d", Over30Days = "over_30d",
    ClockAhead = "clock_ahead",
    Document = "document", Folder = "folder", PlanType = "plan_type", ActivityType = "activity_type",
    Attendee = "attendee", SoaRecord = "soa", Conversation = "conversation",
    Manual = "manual", Daily = "daily", Weekly = "weekly",
    TrashedWithOwner = "trashed_with_owner", TypeMerged = "type_merged", Duplicate = "duplicate",
    ResidualDuplicate = "residual_duplicate", FolderToRoot = "folder_to_root", Waiting = "waiting",
    Dropped = "dropped", KeptInUse = "kept_in_use", Ahead = "ahead",
    Prepared = "prepared", Blocked = "blocked", Sent = "sent", ResponseReceived = "response_received",
    ResponseDiscarded = "response_discarded", DeliveryUnknown = "delivery_unknown",
    FailedBeforeSend = "failed_before_send",
    Customers = "customers", Policies = "policies", Plans = "plans", Events = "events", Tasks = "tasks",
    Activities = "activities", Documents = "documents",
});

words!(Field {
    Status = "status", CustomerSince = "customer_since", Categories = "categories", Carriers = "carriers",
    InForce = "in_force", EverClient = "ever_client", PolicyCount = "policy_count",
    LastContact = "last_contact", FollowUp = "follow_up", OpenTasks = "open_tasks",
    EventsAttended = "events_attended", Ptc = "ptc", DoNotContact = "do_not_contact",
    ChannelsAllowed = "channels_allowed", Soa = "soa", NeedsReview = "needs_review",
    PossibleDuplicate = "possible_duplicate", Documents = "documents",
    Category = "category", Carrier = "carrier", Standing = "standing", PlanYear = "plan_year",
    Starts = "starts", Ends = "ends", LinkedToPlan = "linked_to_plan", CmsMatched = "cms_matched",
    FromEvent = "from_event", PlanType = "plan_type", Retired = "retired", Review = "review",
    BuiltIn = "built_in", Active = "active", Used = "used",
    Kind = "kind", Month = "month", Weekday = "weekday", Registration = "registration",
    Capacity = "capacity", PastDue = "past_due", OutcomeRecorded = "outcome_recorded", Venue = "venue",
    State = "state", Purpose = "purpose", Priority = "priority", Due = "due", IsFollowUp = "is_follow_up",
    Source = "source", Linked = "linked", Completed = "completed",
    Type = "type", Age = "age", LinkKind = "link_kind", LinkKinds = "link_kinds",
    Subfolders = "subfolders", Policies = "policies", Registered = "registered", Attended = "attended",
    NoShow = "no_show", Interested = "interested", Plans = "plans", Total = "total",
    At = "at", Damaged = "damaged", Available = "available", Checked = "checked", SizeMb = "size_mb",
    DeleteAfter = "delete_after", RecordKind = "record_kind", BytesKb = "bytes_kb", CostCents = "cost_cents",
    MainCount = "main_count", DaysLeft = "days_left", List = "list",
});

/// A carrier on one record's description: a CMS organization, or `other_carrier` when it could hint at
/// Medicaid or a condition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Carrier {
    Id(CarrierId),
    Hidden(Word),
}

/// One Coarse value.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Coarse {
    Word(Word),
    Words(Vec<Word>),
    Flag(bool),
    Handle(Handle),
    Month(YearMonth),
    Carriers(Vec<Carrier>),
    Count(Count),
}

/// A record's Coarse fields, as an object. A row of a view has its ref first.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub at: Option<RowRef>,
    pub fields: Vec<(Field, Coarse)>,
}

impl Serialize for Line {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(self.fields.len() + usize::from(self.at.is_some())))?;
        if let Some(at) = &self.at {
            map.serialize_entry("ref", at)?;
        }
        for (field, value) in &self.fields {
            map.serialize_entry(field, value)?;
        }
        map.end()
    }
}

wire_types!(Line);

/// The schema of one Coarse value.
pub fn value_schema() -> Value {
    let word = s::pattern("^[a-z0-9_]{1,24}$");
    let handle = s::pattern("^(pt|at|vn|pl|ca|e|s|tg)_[a-z2-7]{6}$");
    let carrier = json!({ "anyOf": [
        s::record(&[("cms", s::ref_text())]),
        s::record(&[("label", s::handle("ca"))]),
        { "const": "other" },
        word.clone(),
    ] });
    json!({ "anyOf": [
        word.clone(),
        s::array(word, 16),
        s::boolean(),
        handle,
        s::month(),
        s::array(carrier, 16),
        s::cell(),
        { "const": "withheld" },
    ] })
}

/// The schema of a line: each field at most once, closed.
pub fn line_schema(with_ref: bool) -> Value {
    let mut props: Vec<(&str, Value)> = Field::ALL.iter().map(|f| (f.text(), value_schema())).collect();
    if with_ref {
        props.push(("ref", s::pattern("^s_[a-z2-7]{6}#[0-9]{1,3}$")));
    }
    let required: &[&str] = if with_ref { &["ref"] } else { &[] };
    s::object(&props, required)
}

/// The fields `rows()` may ask for and `describe` sends, by kind.
pub fn fields(kind: Kind) -> &'static [Field] {
    use Field as F;
    match kind {
        Kind::Person => &[
            F::Status,
            F::CustomerSince,
            F::Categories,
            F::Carriers,
            F::InForce,
            F::EverClient,
            F::PolicyCount,
            F::LastContact,
            F::FollowUp,
            F::OpenTasks,
            F::EventsAttended,
            F::Ptc,
            F::DoNotContact,
            F::ChannelsAllowed,
            F::Soa,
            F::NeedsReview,
            F::PossibleDuplicate,
            F::Documents,
        ],
        Kind::Policy => &[
            F::Category,
            F::Carrier,
            F::Standing,
            F::Starts,
            F::Ends,
            F::LinkedToPlan,
            F::CmsMatched,
            F::FromEvent,
            F::Documents,
        ],
        Kind::Plan => &[F::Category, F::PlanType, F::Retired, F::Review],
        Kind::PlanType => &[F::Category, F::BuiltIn, F::Active],
        Kind::ActivityType => &[F::Active, F::Used],
        Kind::Event => &[
            F::Kind,
            F::Status,
            F::Month,
            F::Weekday,
            F::Starts,
            F::Registration,
            F::Capacity,
            F::PastDue,
            F::NeedsReview,
            F::OutcomeRecorded,
            F::Venue,
        ],
        Kind::Task => &[
            F::State,
            F::Purpose,
            F::Priority,
            F::Due,
            F::IsFollowUp,
            F::Source,
            F::Linked,
            F::Completed,
            F::Documents,
        ],
        Kind::TaskGroup => &[F::Source, F::Purpose],
        Kind::Activity => &[F::Type, F::Age, F::LinkKind, F::Documents],
        Kind::Document => &[F::Category, F::LinkKinds],
        Kind::Folder => &[F::Documents, F::Subfolders],
        Kind::Attendee | Kind::Duplicate => &[],
    }
}

fn word(text: &str) -> Coarse {
    Coarse::Word(Word::of(text).unwrap_or(Word::Other))
}

fn bucket_word(n: usize) -> Coarse {
    word(kinds::bucket_text(n))
}

/// A category on one record's description: LTC goes as `other`.
fn cat(c: Cat) -> Word {
    match c {
        Cat::Ma => Word::Ma,
        Cat::Mapd => Word::Mapd,
        Cat::Pdp => Word::Pdp,
        Cat::Supplement => Word::Supplement,
        Cat::Ltc | Cat::Other => Word::Other,
    }
}

/// A carrier on one record's description. A carrier that sells only special needs plans goes as
/// `other_carrier`, whatever the record's own plan, so the record's SNP type never shows through it.
fn carrier(r: &Records, id: &CarrierId) -> Carrier {
    match id {
        CarrierId::Cms(name) if r.snp_only.contains(&name.as_str().trim().to_lowercase()) => {
            Carrier::Hidden(Word::OtherCarrier)
        }
        other => Carrier::Id(other.clone()),
    }
}

/// How long ago, in the buckets of `customer_since`.
fn since(joined: Option<NaiveDate>, day: NaiveDate) -> &'static str {
    match joined.map(|j| (day - j).num_days()) {
        None => "unknown",
        Some(..365) => "under_1y",
        Some(365..=1095) => "1_3y",
        Some(_) => "over_3y",
    }
}

/// When a dated thing starts, relative to the copy's day.
fn starts(at: Option<NaiveDate>, day: NaiveDate) -> &'static str {
    match at.map(|d| (d - day).num_days()) {
        None => "undated",
        Some(..=0) => "started",
        Some(1..=30) => "within_30",
        Some(_) => "later",
    }
}

fn ends(at: Option<NaiveDate>, day: NaiveDate) -> &'static str {
    match at.map(|d| (d - day).num_days()) {
        None => "none",
        Some(..0) => "passed",
        Some(0..=30) => "within_30",
        Some(31..=90) => "31_90",
        Some(_) => "later",
    }
}

fn event_starts(at: Option<NaiveDate>, day: NaiveDate) -> &'static str {
    match at.map(|d| (d - day).num_days()) {
        None => "undated",
        Some(..0) => "past",
        Some(0) => "today",
        Some(1..=7) => "1_7",
        Some(8..=14) => "8_14",
        Some(_) => "later",
    }
}

/// The fields of one record. Handles they hold, such as a venue's, are minted in this call. `None` when
/// the record isn't in the copy.
pub(in crate::ai) fn line(
    ctx: &Ctx,
    r: &Records,
    kind: Kind,
    id: &str,
    want: &[Field],
) -> Result<Option<Line>> {
    if !r.has(kind, id) {
        return Ok(None);
    }
    let mut out = vec![];
    for field in want {
        if let Some(value) = value(ctx, r, kind, id, *field)? {
            out.push((*field, value));
        }
    }
    Ok(Some(Line { at: None, fields: out }))
}

fn value(ctx: &Ctx, r: &Records, kind: Kind, id: &str, field: Field) -> Result<Option<Coarse>> {
    use Field as F;
    let day = r.day;
    Ok(Some(match kind {
        Kind::Person => {
            let p = r.person(id);
            let who = r.who.get(id).cloned().unwrap_or_default();
            let mine: Vec<&super::book::Held> =
                r.book.policies.iter().filter(|h| h.customer.as_deref() == Some(id)).collect();
            match field {
                F::Status => word(p.and_then(|p| p.status).map_or("unknown", kinds::status_word)),
                F::CustomerSince => word(since(who.joined, day)),
                F::Categories => {
                    let mut all: Vec<Word> = mine.iter().map(|h| cat(h.cat)).collect();
                    all.sort();
                    all.dedup();
                    Coarse::Words(all)
                }
                F::Carriers => {
                    let mut all: Vec<Carrier> = vec![];
                    for h in &mine {
                        let c = carrier(r, &h.carrier);
                        if !all.contains(&c) {
                            all.push(c);
                        }
                    }
                    Coarse::Carriers(all)
                }
                F::InForce => word(r.in_force(id)),
                F::EverClient => Coarse::Flag(who.was_client),
                F::PolicyCount => word(r.policy_count(id)),
                F::LastContact => word(r.last_contact_bucket(id)),
                F::FollowUp => word(r.follow_up_bucket(id)),
                F::OpenTasks => bucket_word(
                    r.tasks.iter().filter(|t| t.state == "open" && t.customer.as_deref() == Some(id)).count(),
                ),
                F::EventsAttended => {
                    let n = r
                        .book
                        .events
                        .iter()
                        .filter(|e| {
                            e.attendees.iter().any(|a| a.attended && a.customer.as_deref() == Some(id))
                        })
                        .count();
                    word(match n {
                        0 => "none",
                        1 => "one",
                        _ => "two_plus",
                    })
                }
                F::Ptc => word(&who.permission),
                F::DoNotContact => Coarse::Flag(who.do_not_contact),
                F::ChannelsAllowed => {
                    let mut all: Vec<Word> = who.channels.iter().filter_map(|c| Word::of(c)).collect();
                    all.sort();
                    all.dedup();
                    Coarse::Words(all)
                }
                F::Soa => word(kinds::soa_state(r.proofs.get(id), day)),
                F::NeedsReview => Coarse::Flag(p.is_some_and(|p| p.review)),
                F::PossibleDuplicate => Coarse::Flag(r.duplicates.iter().any(|(a, b, _)| a == id || b == id)),
                F::Documents => bucket_word(r.documents_of("customer", id)),
                _ => return Ok(None),
            }
        }
        Kind::Policy => {
            let Some(h) = r.policy(id) else { return Ok(None) };
            match field {
                F::Category => Coarse::Word(cat(h.cat)),
                F::Carrier => Coarse::Carriers(vec![carrier(r, &h.carrier)]),
                F::Standing => word(r.standing(h)),
                F::Starts => word(starts(h.money.effective, day)),
                F::Ends => word(ends(h.money.end, day)),
                F::LinkedToPlan => Coarse::Flag(h.plan_id.is_some()),
                F::CmsMatched => Coarse::Flag(h.cms.is_some()),
                F::FromEvent => Coarse::Flag(r.book.events.iter().any(|e| {
                    e.links
                        .iter()
                        .any(|(at, _, _)| r.book.policies.get(*at).is_some_and(|x| x.money.id == id))
                })),
                F::Documents => bucket_word(r.documents_of("policy", id)),
                _ => return Ok(None),
            }
        }
        Kind::Plan => {
            let Some(p) = r.plan(id) else { return Ok(None) };
            match field {
                F::Category => Coarse::Word(cat(p.cat)),
                F::PlanType => {
                    Coarse::Handle(ctx.mint(Prefix::PlanType, Target::Record(p.plan_type.clone()))?)
                }
                F::Retired => word(match p.retired {
                    None => "no",
                    Some(d) if d > day => "retiring",
                    Some(_) => "retired",
                }),
                F::Review => Coarse::Flag(p.review),
                _ => return Ok(None),
            }
        }
        Kind::PlanType => {
            let Some(t) = r.plan_types.iter().find(|t| t.id == id) else { return Ok(None) };
            match field {
                F::Category => Coarse::Word(cat(t.cat)),
                F::BuiltIn => Coarse::Flag(t.built_in),
                F::Active => Coarse::Flag(t.active),
                _ => return Ok(None),
            }
        }
        Kind::ActivityType => {
            let Some(t) = r.activity_types.iter().find(|t| t.id == id) else { return Ok(None) };
            match field {
                F::Active => Coarse::Flag(t.active),
                F::Used => Coarse::Flag(r.activities.iter().any(|a| a.kind == id)),
                _ => return Ok(None),
            }
        }
        Kind::Event => {
            let Some(e) = r.event(id) else { return Ok(None) };
            match field {
                F::Kind => word(e.kind.map_or("other", kinds::event_kind_word)),
                F::Status => word(&e.status),
                F::Month => match e.date.and_then(agg::month_of) {
                    Some(m) => Coarse::Month(m),
                    None => return Ok(None),
                },
                F::Weekday => match e.date {
                    Some(d) => word(kinds::weekday_word(d)),
                    None => return Ok(None),
                },
                F::Starts => word(event_starts(e.date, day)),
                F::Registration => word(r.registration(e)),
                F::Capacity => word(kinds::capacity_band(e.capacity)),
                F::PastDue => Coarse::Flag(
                    matches!(e.status.as_str(), "planned" | "in_progress") && e.date.is_some_and(|d| d < day),
                ),
                F::NeedsReview => Coarse::Flag(e.review),
                F::OutcomeRecorded => Coarse::Flag(e.outcome.is_some()),
                F::Venue => match &e.venue {
                    // A venue used only by meetings is person-linked, so it is left out.
                    Some(v) if e.kind != Some(EventKind::Meeting) => {
                        Coarse::Handle(ctx.mint(Prefix::Venue, Target::Value(v.clone()))?)
                    }
                    _ => return Ok(None),
                },
                _ => return Ok(None),
            }
        }
        Kind::Task => {
            let Some(t) = r.task(id) else { return Ok(None) };
            match field {
                F::State => word(&t.state),
                F::Purpose => word(&t.purpose),
                F::Priority => word(&t.priority),
                F::Due => word(r.due(t)),
                F::IsFollowUp => Coarse::Flag(t.follow_up),
                F::Source => word(&t.source),
                F::Linked => word(r.task_link(t)),
                F::Completed => word(t.completed.map_or("none", |d| kinds::age_bucket(d, day))),
                F::Documents => bucket_word(r.documents_of("task", id)),
                _ => return Ok(None),
            }
        }
        Kind::TaskGroup => {
            let Some(t) = r.tasks.iter().find(|t| t.group.as_deref() == Some(id)) else { return Ok(None) };
            match field {
                F::Source => word(&t.source),
                F::Purpose => word(&t.purpose),
                _ => return Ok(None),
            }
        }
        Kind::Activity => {
            let Some(a) = r.activity(id) else { return Ok(None) };
            match field {
                F::Type => Coarse::Handle(ctx.mint(Prefix::ActivityType, Target::Record(a.kind.clone()))?),
                F::Age => match a.date {
                    Some(d) => word(kinds::age_bucket(d, day)),
                    None => return Ok(None),
                },
                F::LinkKind => word(r.activity_link(a)),
                F::Documents => bucket_word(r.documents_of("activity", id)),
                _ => return Ok(None),
            }
        }
        Kind::Document => {
            let Some(d) = r.document(id) else { return Ok(None) };
            match field {
                // A sensitive category goes as `other` on one record (`tools.md` §5.6).
                F::Category => {
                    word(if d.category.sensitive() { "other" } else { kinds::doc_word(d.category) })
                }
                F::LinkKinds => {
                    let mut all: Vec<Word> = d.links.iter().filter_map(|(k, _)| Word::of(k)).collect();
                    all.sort();
                    all.dedup();
                    Coarse::Words(all)
                }
                _ => return Ok(None),
            }
        }
        Kind::Folder => match field {
            F::Documents => {
                bucket_word(r.documents.iter().filter(|d| d.folder.as_deref() == Some(id)).count())
            }
            F::Subfolders => {
                bucket_word(r.folders.iter().filter(|f| f.parent.as_deref() == Some(id)).count())
            }
            _ => return Ok(None),
        },
        Kind::Attendee | Kind::Duplicate => return Ok(None),
    }))
}

/// The key a person-bearing row is ordered by before the random shuffle: its sort key's bucket.
pub(in crate::ai) fn sort_bucket(r: &Records, kind: Kind, id: &str, sort: Option<&str>) -> String {
    let day = r.day;
    match (kind, sort) {
        (Kind::Policy, Some("effective_date")) => {
            starts(r.policy(id).and_then(|h| h.money.effective), day).into()
        }
        (Kind::Policy, Some("end_date")) => ends(r.policy(id).and_then(|h| h.money.end), day).into(),
        (Kind::Activity, Some("newest")) => {
            r.activity(id).and_then(|a| a.date).map_or("undated", |d| kinds::age_bucket(d, day)).into()
        }
        (Kind::Task, Some("due")) => r.task(id).map_or("none", |t| r.due(t)).into(),
        (Kind::Person, Some("last_contact")) => r.last_contact_bucket(id).into(),
        (Kind::Person, Some("follow_up")) => r.follow_up_bucket(id).into(),
        _ => String::new(),
    }
}

/// The exact key a record sorts by, as days from the copy's day, for agent-own rows and the stored member
/// order. Records with no value go last.
pub(in crate::ai) fn sort_key(r: &Records, kind: Kind, id: &str, sort: Option<&str>) -> Option<i64> {
    let day = r.day;
    let from = |d: NaiveDate| (d - day).num_days();
    match (kind, sort) {
        (Kind::Event, Some("date")) => r.event(id).and_then(|e| e.date).map(from),
        (Kind::Policy, Some("effective_date")) => r.policy(id).and_then(|h| h.money.effective).map(from),
        (Kind::Policy, Some("sale_date")) => r.policy(id).and_then(|h| h.sale).map(from),
        (Kind::Policy, Some("end_date")) => r.policy(id).and_then(|h| h.money.end).map(from),
        (Kind::Task, Some("due")) => r.task(id).and_then(|t| t.due).map(from),
        // Newest first.
        (Kind::Activity, Some("newest")) => r.activity(id).and_then(|a| a.date).map(|d| -from(d)),
        (Kind::Person, Some("last_contact")) => r.last_contact(id).map(from),
        // Ordered by the birth date itself: the 65th birthday falls in the same order, and a February 29
        // birth, which has no 65th birthday of its own, still sorts in its place.
        (Kind::Person, Some("turns_65_on")) => {
            r.person(id)?.birth.as_deref().and_then(crate::records::parse_date).map(from)
        }
        (Kind::Person, Some("next_birthday")) => {
            let birth = r.person(id)?.birth.as_deref().and_then(crate::records::parse_date)?;
            (0..=366)
                .find(|n| {
                    let at = day + Days::new(*n);
                    at.month() == birth.month() && at.day() == birth.day()
                })
                .map(|n| n as i64)
        }
        _ => None,
    }
}

/// The sort keys `find` takes for each kind (`tools.md` §6).
pub fn sort_keys(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Person => &["last_name", "last_contact", "follow_up", "next_birthday", "turns_65_on"],
        Kind::Policy => &["effective_date", "sale_date", "end_date"],
        Kind::Event => &["date"],
        Kind::Task => &["due"],
        Kind::Activity => &["newest"],
        _ => &[],
    }
}

/// Every sort key of any kind, for the schema.
pub const SORT_KEYS: &[&str] = &[
    "last_name",
    "last_contact",
    "follow_up",
    "next_birthday",
    "turns_65_on",
    "effective_date",
    "sale_date",
    "end_date",
    "date",
    "due",
    "newest",
];
