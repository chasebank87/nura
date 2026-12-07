//! `app_status({topic})` and the app-state kinds of `find` (`tools.md` §6.16, §9). They describe the vault
//! and this device, not a customer, under the `Operational` egress class: closed words, flags, bounded
//! config values, rounded sizes and Age buckets.
//!
//! - **Nothing moves when one customer's record changes.** A live total that does, such as the sync
//!   queue, the reminders scheduled this week, a backup's customer count or how many customers there are,
//!   is display-only or a flag. Day-to-day differencing of two results shows nothing about a person.
//! - **Counts of customer-linked records are Cells.** `storage.document_files` reads the Monday copy and
//!   enters the ledger under the key of `find(document)`, so a document count found later can't be
//!   subtracted from it. Other counts of customer-linked records hide 1 to 10.
//! - **App-state sets are classed by their lineage.** A Trash, sync issue or `recent` set is
//!   person-bearing unless its filter pins a kind that can never link to a customer, policy or attendee.
//!   A person-bearing set's count is withheld and its rows are refused with one fixed code, whatever its
//!   members. A Trash batch's kind is decided by everything in the batch, not its main record.
//! - **Device values stay on the device.** Exact times, the folder path, queue sizes and file counts
//!   render through `⟦app.topic.field⟧` on the device that asked (`records/render_token.rs`).

use std::{path::PathBuf, sync::OnceLock};

use chrono::{DateTime, Local, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Code, Ctx, Mcp, Tool, args,
    coarse::{Coarse, Field, Line, Word},
    find::{Found, Tally},
    kinds::{self, Kind, Records},
    refuse,
    rows::View,
    schema as s,
};
use crate::{
    ai::{
        agg::{self, Ask, Count, Exact, Ledger, Link, When},
        handles::{Set, Target},
        outbound::Sent,
        project::APP_SETTINGS,
        sent::Stage,
        wire::{Cell, Handle, Outcome, Period, Prefix, RowRef, wire_types},
    },
    error::Result,
    records::{assistant::Ledger as Which, trash, visits},
    sync,
    vault::backup::{self, schedule},
};

// ---- The device ----

/// Sizes of the vault's folder, in bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Usage {
    pub records: u64,
    pub documents: u64,
    pub replaced: u64,
    pub other: u64,
    pub free: u64,
}

/// A snapshot or a replaced vault: its id, when it was made, when it goes and its size in bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Kept {
    pub id: String,
    pub at: i64,
    pub until: i64,
    pub size: u64,
}

/// What is on disk next to the vault.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Files {
    pub usage: Option<Usage>,
    pub snapshots: Vec<Kept>,
    pub replaced: Vec<Kept>,
}

/// Touch ID or Face ID on this device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Biometrics {
    pub available: bool,
    pub enabled: bool,
    pub stale: bool,
    pub face: bool,
}

/// What a call reads from the device, so a turn can read it before it takes the vault. Folder sizes walk
/// the disk, and the system can take seconds to say whether reminders are allowed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Needs {
    /// The folder's sizes and the free space.
    pub usage: bool,
    /// The snapshots and the replaced vaults.
    pub kept: bool,
    /// Whether the system lets Nura post reminders.
    pub reminders: bool,
}

impl Needs {
    const USAGE: Needs = Needs { usage: true, kept: false, reminders: false };
    const KEPT: Needs = Needs { usage: false, kept: true, reminders: false };
    const REMINDERS: Needs = Needs { usage: false, kept: false, reminders: true };

    /// What a tool call with this input reads. `rows` can't tell its set's kind before it reads the
    /// vault, so it reads the snapshot and replaced lists, which are short.
    pub fn of(tool: &str, input: &Value) -> Needs {
        match (tool, input["topic"].as_str(), input["kind"].as_str()) {
            ("app_status", Some("storage"), _) => Needs { usage: true, kept: true, reminders: false },
            ("app_status", Some("snapshots"), _) => Needs::KEPT,
            ("app_status", Some("reminders" | "setup"), _) => Needs::REMINDERS,
            ("find", _, Some("snapshot" | "replaced")) | ("rows", _, _) => Needs::KEPT,
            _ => Needs::default(),
        }
    }

    /// What an `⟦app.topic.field⟧` token reads.
    pub fn of_token(topic: &str) -> Needs {
        if topic == "storage" { Needs::USAGE } else { Needs::default() }
    }
}

/// What only the running app knows: files on disk and the system's answers. The vault says the rest.
/// Tests pass a fake; a turn passes `Live`.
pub trait Device: Sync {
    fn usage(&self) -> Option<Usage> {
        None
    }

    /// The snapshots and the replaced vaults.
    fn kept(&self) -> (Vec<Kept>, Vec<Kept>) {
        (vec![], vec![])
    }

    fn biometrics(&self) -> Biometrics {
        Biometrics::default()
    }

    /// Whether the system lets Nura post reminders: `unavailable`, `ask`, `denied` or `allowed`.
    fn reminders(&self) -> &'static str {
        "unavailable"
    }

    /// iPhone and iPad leave backups to the Mac.
    fn ios(&self) -> bool {
        cfg!(target_os = "ios")
    }

    /// Reads now what a call will need, before the caller takes the vault. Later reads in the turn see the
    /// same answers.
    fn warm(&self, _needs: Needs) {}

    /// The app folder, which holds the public market cache beside the vault (spec §5.4). `None` where no
    /// cache can be.
    fn app_folder(&self) -> Option<PathBuf> {
        None
    }
}

/// A device that knows nothing beyond the vault.
pub struct NoDevice;

impl Device for NoDevice {}

pub static NO_DEVICE: NoDevice = NoDevice;

/// A device for tests, with the files and answers a test gives it.
#[cfg(test)]
#[derive(Debug, Clone, Default)]
pub struct Fake {
    pub files: Files,
    pub biometrics: Biometrics,
    /// `None` reads as `unavailable`.
    pub reminders: Option<&'static str>,
    pub ios: bool,
    /// The folder whose public market cache the news tools read.
    pub folder: Option<PathBuf>,
    /// Each `warm` and each read of the disk or the system, in order.
    pub log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

#[cfg(test)]
impl Fake {
    fn note(&self, what: &str) {
        self.log.lock().unwrap_or_else(|e| e.into_inner()).push(what.to_owned());
    }
}

#[cfg(test)]
impl Device for Fake {
    fn usage(&self) -> Option<Usage> {
        self.note("usage");
        self.files.usage.clone()
    }

    fn kept(&self) -> (Vec<Kept>, Vec<Kept>) {
        self.note("kept");
        (self.files.snapshots.clone(), self.files.replaced.clone())
    }

    fn biometrics(&self) -> Biometrics {
        self.biometrics
    }

    fn reminders(&self) -> &'static str {
        self.note("reminders");
        self.reminders.unwrap_or("unavailable")
    }

    fn warm(&self, needs: Needs) {
        self.note(&format!("warm {needs:?}"));
    }

    fn ios(&self) -> bool {
        self.ios
    }

    fn app_folder(&self) -> Option<PathBuf> {
        self.folder.clone()
    }
}

/// The device a turn or a render runs on. Made before the caller takes the vault, and `warm` reads the
/// disk and asks the system before it too, so the vault never waits on either. Each answer is read once.
pub struct Live {
    root: PathBuf,
    biometrics: Biometrics,
    usage: OnceLock<Option<Usage>>,
    kept: OnceLock<(Vec<Kept>, Vec<Kept>)>,
    reminders: OnceLock<&'static str>,
}

impl Live {
    /// Takes the vault's lock for a moment, so callers on an async thread make it in blocking work.
    pub fn of(shared: &crate::app::Shared) -> Self {
        let vault = shared.vault();
        let status = vault.status();
        Live {
            root: vault.root().to_path_buf(),
            biometrics: Biometrics {
                available: status.touch_available,
                enabled: status.touch_enabled,
                stale: status.touch_stale,
                face: status.biometry == "Face ID",
            },
            usage: OnceLock::new(),
            kept: OnceLock::new(),
            reminders: OnceLock::new(),
        }
    }

    fn read_usage(&self) -> Option<Usage> {
        backup::commands::usage(&self.root).ok().map(|u| Usage {
            records: u.records,
            documents: u.documents,
            replaced: u.replaced,
            other: u.other,
            free: u.free,
        })
    }

    fn read_kept(&self) -> (Vec<Kept>, Vec<Kept>) {
        let as_i64 = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
        let snapshots = crate::vault::db::snapshots(&self.root.join("vault"))
            .into_iter()
            .map(|s| Kept {
                id: s.at.to_string(),
                at: as_i64(s.at),
                until: as_i64(s.expires()),
                size: s.size,
            })
            .collect();
        let replaced = backup::restore::replaced_in(&self.root)
            .unwrap_or_default()
            .into_iter()
            .map(|r| Kept { id: r.id, at: as_i64(r.at), until: as_i64(r.delete_after), size: r.size })
            .collect();
        (snapshots, replaced)
    }
}

impl Device for Live {
    fn usage(&self) -> Option<Usage> {
        self.usage.get_or_init(|| self.read_usage()).clone()
    }

    fn kept(&self) -> (Vec<Kept>, Vec<Kept>) {
        self.kept.get_or_init(|| self.read_kept()).clone()
    }

    fn biometrics(&self) -> Biometrics {
        self.biometrics
    }

    fn reminders(&self) -> &'static str {
        self.reminders.get_or_init(crate::reminders::permission)
    }

    fn app_folder(&self) -> Option<PathBuf> {
        Some(self.root.clone())
    }

    fn warm(&self, needs: Needs) {
        if needs.usage {
            self.usage();
        }
        if needs.kept {
            self.kept();
        }
        if needs.reminders {
            self.reminders();
        }
    }
}

/// Noon of a day on this device's clock, in Unix seconds.
pub fn noon(day: NaiveDate) -> i64 {
    let at = day.and_hms_opt(12, 0, 0).unwrap_or_default();
    Local.from_local_datetime(&at).earliest().map_or(at.and_utc().timestamp(), |t| t.timestamp())
}

fn local_day(at: i64) -> Option<NaiveDate> {
    DateTime::from_timestamp(at, 0).map(|t| t.with_timezone(&Local).date_naive())
}

// ---- Words ----

/// How long ago something happened (`tools.md` §9.1). The time itself stays on the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Age {
    #[serde(rename = "within_hour")]
    WithinHour,
    #[serde(rename = "today")]
    Today,
    #[serde(rename = "1_7d")]
    Days1To7,
    #[serde(rename = "8_30d")]
    Days8To30,
    #[serde(rename = "over_30d")]
    Over30Days,
    #[serde(rename = "never")]
    Never,
    /// The time is ahead of this device's clock.
    #[serde(rename = "clock_ahead")]
    ClockAhead,
}

impl Age {
    /// Unix seconds against now. A minute ahead is still now.
    pub fn of(at: Option<i64>, now: i64) -> Age {
        let Some(at) = at else { return Age::Never };
        if at > now + 60 {
            return Age::ClockAhead;
        }
        if now - at < 3600 {
            return Age::WithinHour;
        }
        let (Some(then), Some(today)) = (local_day(at), local_day(now)) else { return Age::Never };
        match (today - then).num_days() {
            0 => Age::Today,
            1..=7 => Age::Days1To7,
            8..=30 => Age::Days8To30,
            _ => Age::Over30Days,
        }
    }

    fn word(self) -> Word {
        match self {
            Age::WithinHour => Word::WithinHour,
            Age::Today => Word::Today,
            Age::Days1To7 => Word::Days1To7,
            Age::Days8To30 => Word::Days8To30,
            Age::Over30Days => Word::Over30Days,
            Age::Never => Word::Never,
            Age::ClockAhead => Word::ClockAhead,
        }
    }
}

/// How long until something happens, such as a snapshot's deletion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Until {
    #[serde(rename = "passed")]
    Passed,
    #[serde(rename = "today")]
    Today,
    #[serde(rename = "1_7d")]
    Days1To7,
    #[serde(rename = "8_30d")]
    Days8To30,
    #[serde(rename = "over_30d")]
    Over30Days,
    #[serde(rename = "none")]
    None,
}

impl Until {
    pub fn of(at: Option<i64>, now: i64) -> Until {
        let Some(at) = at else { return Until::None };
        if at <= now {
            return Until::Passed;
        }
        let (Some(then), Some(today)) = (local_day(at), local_day(now)) else { return Until::None };
        match (then - today).num_days() {
            0 => Until::Today,
            1..=7 => Until::Days1To7,
            8..=30 => Until::Days8To30,
            _ => Until::Over30Days,
        }
    }

    fn word(self) -> Word {
        match self {
            Until::Passed => Word::Passed,
            Until::Today => Word::Today,
            Until::Days1To7 => Word::Days1To7,
            Until::Days8To30 => Word::Days8To30,
            Until::Over30Days => Word::Over30Days,
            Until::None => Word::None,
        }
    }
}

/// What `app_status` can describe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    Backup,
    Snapshots,
    Storage,
    Sync,
    Devices,
    Security,
    Reminders,
    Appearance,
    Setup,
    Nura,
    Scan,
}

impl Topic {
    pub const ALL: [Topic; 11] = [
        Topic::Backup,
        Topic::Snapshots,
        Topic::Storage,
        Topic::Sync,
        Topic::Devices,
        Topic::Security,
        Topic::Reminders,
        Topic::Appearance,
        Topic::Setup,
        Topic::Nura,
        Topic::Scan,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Topic::Backup => "backup",
            Topic::Snapshots => "snapshots",
            Topic::Storage => "storage",
            Topic::Sync => "sync",
            Topic::Devices => "devices",
            Topic::Security => "security",
            Topic::Reminders => "reminders",
            Topic::Appearance => "appearance",
            Topic::Setup => "setup",
            Topic::Nura => "nura",
            Topic::Scan => "scan",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupWarning {
    None,
    Never,
    Old,
    Failed,
    DamagedDocuments,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Schedule {
    Off,
    Daily,
    Weekly,
}

/// Why the last backup failed, as a closed code. The error's text stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCode {
    FolderMissing,
    NoSpace,
    Damaged,
    Busy,
    Locked,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    Offline,
    Busy,
    NoAccount,
    Full,
    Setup,
    Restricted,
    Deleted,
    AccountUnavailable,
    PairAgain,
    OtherVault,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Mac,
    Ios,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    Unavailable,
    Ask,
    Denied,
    Allowed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    System,
    Dusk,
    Daylight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BiometryKind {
    TouchId,
    FaceId,
}

/// A step of the setup list on Today (`src/lib/today/setup.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupStep {
    Done,
    NotDone,
    /// The step isn't asked on this device, as backups on an iPhone.
    NotHere,
    /// The backup folder can't be reached.
    FolderMissing,
    /// Backups were made, and scheduled ones are off.
    ScheduleOff,
}

/// A record kind, as a sync issue or a Trash batch names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordKind {
    Customer,
    Policy,
    Plan,
    PlanType,
    ActivityType,
    Event,
    Attendee,
    Task,
    Activity,
    Document,
    Folder,
    Soa,
    Other,
}

impl RecordKind {
    /// The kind of a row of `table`.
    pub fn of_table(table: &str) -> RecordKind {
        match table {
            "customer" | "customer_interest" | "status_history" | "consent_history" => RecordKind::Customer,
            "policy" | "policy_residual" | "policy_history" | "event_policy" => RecordKind::Policy,
            "plan" => RecordKind::Plan,
            "plan_type" => RecordKind::PlanType,
            "activity_type" => RecordKind::ActivityType,
            "event" | "event_outcome" => RecordKind::Event,
            "event_attendee" => RecordKind::Attendee,
            "task" => RecordKind::Task,
            "activity" => RecordKind::Activity,
            "document" | "document_link" | "document_version" => RecordKind::Document,
            "folder" => RecordKind::Folder,
            "appointment_proof" => RecordKind::Soa,
            _ => RecordKind::Other,
        }
    }

    fn text(self) -> &'static str {
        match self {
            RecordKind::Customer => "customer",
            RecordKind::Policy => "policy",
            RecordKind::Plan => "plan",
            RecordKind::PlanType => "plan_type",
            RecordKind::ActivityType => "activity_type",
            RecordKind::Event => "event",
            RecordKind::Attendee => "attendee",
            RecordKind::Task => "task",
            RecordKind::Activity => "activity",
            RecordKind::Document => "document",
            RecordKind::Folder => "folder",
            RecordKind::Soa => "soa",
            RecordKind::Other => "other",
        }
    }

    fn word(self) -> Word {
        match self {
            RecordKind::Customer => Word::Customer,
            RecordKind::Policy => Word::Policy,
            RecordKind::Plan => Word::Plan,
            RecordKind::PlanType => Word::PlanType,
            RecordKind::ActivityType => Word::ActivityType,
            RecordKind::Event => Word::Event,
            RecordKind::Attendee => Word::Attendee,
            RecordKind::Task => Word::Task,
            RecordKind::Activity => Word::Activity,
            RecordKind::Document => Word::Document,
            RecordKind::Folder => Word::Folder,
            RecordKind::Soa => Word::SoaRecord,
            RecordKind::Other => Word::Other,
        }
    }
}

/// What sync did on its own, or why a record waits: a notice kind or a parked reason
/// (`sync/repair.rs` kinds, `sync_parked.reason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueKind {
    TrashedWithOwner,
    TypeMerged,
    Duplicate,
    ResidualDuplicate,
    FolderToRoot,
    Waiting,
    Dropped,
    KeptInUse,
    Ahead,
    Other,
}

impl IssueKind {
    const WORDS: &[(&'static str, IssueKind, Word)] = &[
        ("trashed_with_owner", IssueKind::TrashedWithOwner, Word::TrashedWithOwner),
        ("type_merged", IssueKind::TypeMerged, Word::TypeMerged),
        ("duplicate", IssueKind::Duplicate, Word::Duplicate),
        ("residual_duplicate", IssueKind::ResidualDuplicate, Word::ResidualDuplicate),
        ("folder_to_root", IssueKind::FolderToRoot, Word::FolderToRoot),
        ("waiting", IssueKind::Waiting, Word::Waiting),
        ("dropped", IssueKind::Dropped, Word::Dropped),
        ("kept_in_use", IssueKind::KeptInUse, Word::KeptInUse),
        ("ahead", IssueKind::Ahead, Word::Ahead),
    ];

    fn of(text: &str) -> IssueKind {
        Self::WORDS.iter().find(|(t, _, _)| *t == text).map_or(IssueKind::Other, |(_, k, _)| *k)
    }

    fn text(self) -> &'static str {
        Self::WORDS.iter().find(|(_, k, _)| *k == self).map_or("other", |(t, _, _)| t)
    }

    fn word(self) -> Word {
        Self::WORDS.iter().find(|(_, k, _)| *k == self).map_or(Word::Other, |(_, _, w)| *w)
    }
}

// ---- What each topic sends ----

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Failure {
    pub code: FailureCode,
    pub at: Age,
    pub needed_mb: Option<Cell<u64>>,
}

/// No customer or policy totals: the backup log's counts are display-only.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Backup {
    pub topic: Topic,
    pub warning: BackupWarning,
    pub last_verified: Age,
    pub schedule: Schedule,
    pub running: bool,
    pub folder_available: bool,
    pub failure: Option<Failure>,
    /// In the newest backup that opened. 1 to 10 are hidden.
    pub damaged_documents: Cell<u64>,
    pub missing_documents: Cell<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Snapshots {
    pub topic: Topic,
    pub count: Cell<u64>,
    pub newest: Age,
    pub oldest: Age,
    pub next_expiry: Until,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReplacedVaults {
    pub count: Cell<u64>,
    pub total_mb: Cell<u64>,
    pub next_delete: Until,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Storage {
    pub topic: Topic,
    pub records_mb: Option<Cell<u64>>,
    pub documents_mb: Option<Cell<u64>>,
    pub replaced_mb: Option<Cell<u64>>,
    pub other_mb: Option<Cell<u64>>,
    pub free_gb: Option<Cell<u64>>,
    /// Documents on the Monday copy, under the ledger key of `find(document)`.
    pub document_files: Count,
    pub replaced: ReplacedVaults,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Skew {
    pub present: bool,
    /// Over a day ahead, rather than over an hour.
    pub over_day: bool,
    pub at: Age,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Issue {
    pub kind: IssueKind,
    pub record_kind: RecordKind,
    pub count: Cell<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Restore {
    pub last: Age,
    pub kept: Cell<u64>,
}

/// Queue sizes, the unknown count and the parked records are display-only; the flags say whether any
/// exist.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SyncStatus {
    pub topic: Topic,
    pub enabled: bool,
    pub available: bool,
    pub on: bool,
    pub last_sync: Age,
    pub problem: Option<Problem>,
    pub restoring: bool,
    pub rekeying: bool,
    pub recovery_stale: bool,
    pub has_stuck: bool,
    pub skew: Skew,
    pub issues: Vec<Issue>,
    pub restore: Option<Restore>,
    pub has_unknown: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeviceRow {
    pub id: Handle,
    pub platform: Platform,
    pub this: bool,
    pub added: Age,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Devices {
    pub topic: Topic,
    pub devices: Vec<DeviceRow>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Passphrase {
    pub due: bool,
    pub confirmed: Age,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Biometry {
    pub available: bool,
    pub enabled: bool,
    pub stale: bool,
    pub kind: BiometryKind,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Recovery {
    pub on: bool,
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Security {
    pub topic: Topic,
    pub idle_minutes: Cell<u64>,
    pub lock_grace_seconds: Cell<u64>,
    pub passphrase: Passphrase,
    pub biometrics: Biometry,
    pub recovery: Recovery,
}

/// The daily time, each reminder's time and how many are scheduled this week are display-only.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Reminders {
    pub topic: Topic,
    pub permission: Permission,
    pub tasks: bool,
    pub events: bool,
    pub daily: bool,
    pub task_lead: Cell<u64>,
    pub event_lead: Cell<u64>,
    pub capped: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Appearance {
    pub topic: Topic,
    pub show_nura: bool,
    pub celebrations: bool,
    pub motion: bool,
    pub cards: bool,
    pub theme: Theme,
}

/// Whether customers were added, never how many.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Setup {
    pub topic: Topic,
    pub backup: SetupStep,
    pub customers_added: bool,
    pub reminders: SetupStep,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ByStatus {
    pub status: Stage,
    pub count: Cell<u64>,
}

/// The agent's own spending this month on this device. Request bytes stay in "What Nura sent".
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Nura {
    pub topic: Topic,
    pub requests: Cell<u64>,
    pub cost: Cell<f64>,
    pub budget: Cell<f64>,
    pub blocked_count: Cell<u64>,
    pub by_status: Vec<ByStatus>,
}

/// Page counts as they are; counts of records about people hide 1 to 10. Headings, cells and images stay.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Scan {
    pub topic: Topic,
    pub started: bool,
    pub running: bool,
    pub pages: Cell<u64>,
    pub read: Cell<u64>,
    pub unread: Cell<u64>,
    pub waiting: Cell<u64>,
    pub unclear: Cell<u64>,
    pub found: Cell<u64>,
    pub open: Cell<u64>,
    pub approved: Cell<u64>,
    pub skipped: Cell<u64>,
    pub people: Count,
    pub policies_added: Cell<u64>,
    pub policies_updated: Cell<u64>,
}

wire_types!(
    Age,
    Until,
    Topic,
    BackupWarning,
    Schedule,
    FailureCode,
    Problem,
    Platform,
    Permission,
    Theme,
    BiometryKind,
    SetupStep,
    RecordKind,
    IssueKind,
    Failure,
    Backup,
    Snapshots,
    ReplacedVaults,
    Storage,
    Skew,
    Issue,
    Restore,
    SyncStatus,
    DeviceRow,
    Devices,
    Passphrase,
    Biometry,
    Recovery,
    Security,
    Reminders,
    Appearance,
    Setup,
    ByStatus,
    Nura,
    Scan,
);

// ---- Values ----

fn exact(n: u64) -> Cell<u64> {
    agg::public(n)
}

/// Megabytes, rounded to two significant figures, so one record's bytes don't show.
fn rounded_mb(bytes: u64) -> Cell<u64> {
    exact(two_figures(bytes / 1_000_000))
}

fn two_figures(n: u64) -> u64 {
    let mut unit = 1;
    while n / unit >= 100 {
        unit *= 10;
    }
    (n + unit / 2) / unit * unit
}

fn as_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// The ledger key of `find(kind)` with no filter, on the conversation's Monday copy: the count a
/// status field shares with `find` (`tools.md` §5.3 item 10).
fn find_count(ctx: &Ctx, kind: Kind, terms: Vec<String>, members: u64, people: u64) -> Result<Count> {
    let pin = agg::pin(ctx.batch, &ctx.conversation, ctx.today)?;
    let mut ledger = Ledger::load(ctx.db(), Which::Conversation(&ctx.conversation))?;
    let ask = Ask {
        tool: "find".into(),
        measure: kind.measure().into(),
        path: String::new(),
        scope: "book".into(),
        part: "value".into(),
        unit: kind.unit(),
        snapshot: pin.id.clone(),
        by: vec![],
        filters: vec![],
        terms,
        when: When::Period(Period::Ytd),
        link: Link::Person,
        base: people,
        withheld: false,
        person_scoped: false,
        has_person: ctx.flags.has_person,
    };
    let count = match agg::count(&mut ledger, &ask, Exact::new(vec![], members, people), |_| u64::MAX) {
        Ok((count, _)) => count,
        Err(_) => Count::Withheld,
    };
    ledger.save(ctx.batch, Which::Conversation(&ctx.conversation))?;
    Ok(count)
}

// ---- Topics ----

fn backup(ctx: &Ctx) -> Result<Backup> {
    let status = schedule::status(ctx.db(), u64::try_from(ctx.now).unwrap_or(0))?;
    let newest = status.backups.iter().find(|b| !b.entry.damaged);
    let failure = status.failure.as_ref().map(|f| Failure {
        code: match f.error.as_str() {
            "folder_missing" => FailureCode::FolderMissing,
            "no_space" => FailureCode::NoSpace,
            "damaged" => FailureCode::Damaged,
            "busy" => FailureCode::Busy,
            "locked" => FailureCode::Locked,
            _ => FailureCode::Other,
        },
        at: Age::of(Some(as_i64(f.at)), ctx.now),
        needed_mb: f.needed.map(rounded_mb),
    });
    Ok(Backup {
        topic: Topic::Backup,
        warning: match status.warning {
            schedule::Warning::None => BackupWarning::None,
            schedule::Warning::Never => BackupWarning::Never,
            schedule::Warning::Old => BackupWarning::Old,
            schedule::Warning::Failed => BackupWarning::Failed,
            schedule::Warning::DamagedDocuments => BackupWarning::DamagedDocuments,
        },
        last_verified: Age::of(status.last_verified.map(as_i64), ctx.now),
        schedule: match status.schedule {
            schedule::Schedule::Off => Schedule::Off,
            schedule::Schedule::Daily => Schedule::Daily,
            schedule::Schedule::Weekly => Schedule::Weekly,
        },
        running: status.running,
        folder_available: status.folder_available,
        failure,
        damaged_documents: agg::under_k(newest.map_or(0, |b| b.entry.damaged_documents)),
        missing_documents: agg::under_k(newest.map_or(0, |b| b.entry.missing_documents)),
    })
}

fn snapshots(ctx: &Ctx) -> Snapshots {
    let (kept, _) = ctx.device.kept();
    Snapshots {
        topic: Topic::Snapshots,
        count: exact(kept.len() as u64),
        newest: Age::of(kept.iter().map(|k| k.at).max(), ctx.now),
        oldest: Age::of(kept.iter().map(|k| k.at).min(), ctx.now),
        next_expiry: Until::of(kept.iter().map(|k| k.until).min(), ctx.now),
    }
}

fn storage(ctx: &Ctx) -> Result<Storage> {
    let usage = ctx.device.usage();
    let usage = usage.as_ref();
    let (_, replaced) = ctx.device.kept();
    let pin = agg::pin(ctx.batch, &ctx.conversation, ctx.today)?;
    let document_files = match agg::read(ctx.db(), &pin, Link::Person)? {
        Some(copy) => {
            let records = Records::read(ctx.db(), &copy, pin.week)?;
            let ids = records.ids(Kind::Document);
            let people: std::collections::BTreeSet<String> =
                ids.iter().flat_map(|id| records.people_of(Kind::Document, id)).collect();
            find_count(ctx, Kind::Document, vec![], ids.len() as u64, people.len() as u64)?
        }
        None => Count::Withheld,
    };
    Ok(Storage {
        topic: Topic::Storage,
        records_mb: usage.map(|u| rounded_mb(u.records)),
        documents_mb: usage.map(|u| rounded_mb(u.documents)),
        replaced_mb: usage.map(|u| rounded_mb(u.replaced)),
        other_mb: usage.map(|u| rounded_mb(u.other)),
        free_gb: usage.map(|u| exact(two_figures(u.free / 1_000_000_000))),
        document_files,
        replaced: ReplacedVaults {
            count: exact(replaced.len() as u64),
            total_mb: rounded_mb(replaced.iter().map(|r| r.size).sum()),
            next_delete: Until::of(replaced.iter().map(|r| r.until).min(), ctx.now),
        },
    })
}

fn problem(text: &str) -> Problem {
    match text {
        "offline" => Problem::Offline,
        "busy" => Problem::Busy,
        "no_account" => Problem::NoAccount,
        "full" => Problem::Full,
        "setup" => Problem::Setup,
        "restricted" => Problem::Restricted,
        "deleted" => Problem::Deleted,
        "account_unavailable" => Problem::AccountUnavailable,
        "pair_again" => Problem::PairAgain,
        "other_vault" => Problem::OtherVault,
        _ => Problem::Failed,
    }
}

/// Sync's state on this device, with the display-only numbers beside it for the renderer.
pub struct SyncFacts {
    pub status: sync::commands::Status,
    pub unknown: u64,
    pub recovery_stale: bool,
}

pub fn sync_facts(db: &rusqlite::Connection) -> Result<SyncFacts> {
    let status = sync::commands::status(db)?;
    let recovery_stale = status.transport.recovery_stale;
    Ok(SyncFacts { unknown: sync::unknown::count(db)?, status, recovery_stale })
}

/// Any pending, waiting, too-large or damaged row. A record parked for a clock ahead is the skew.
fn stuck(status: &sync::commands::Status) -> bool {
    let t = &status.transport;
    status.pending > 0
        || status.parked.iter().any(|p| p.reason == "waiting")
        || t.waiting > 0
        || t.too_large > 0
        || t.damaged > 0
}

fn sync_status(ctx: &Ctx) -> Result<SyncStatus> {
    let facts = sync_facts(ctx.db())?;
    let status = &facts.status;
    let t = &status.transport;
    let mut counts: std::collections::BTreeMap<(IssueKind, RecordKind), u64> = Default::default();
    for n in &status.notices {
        *counts.entry((IssueKind::of(&n.kind), RecordKind::of_table(&n.table))).or_default() += 1;
    }
    for p in &status.parked {
        *counts.entry((IssueKind::of(&p.reason), RecordKind::of_table(&p.table))).or_default() += 1;
    }
    let restore = sync::restore::last(ctx.db())?.map(|(_, at, kept)| Restore {
        last: Age::of(Some(at), ctx.now),
        kept: agg::under_k(u64::try_from(kept).unwrap_or(0)),
    });
    Ok(SyncStatus {
        topic: Topic::Sync,
        enabled: status.enabled,
        available: t.available,
        on: t.on,
        last_sync: Age::of(t.last_sync, ctx.now),
        problem: t.problem.as_deref().map(problem),
        restoring: t.restoring,
        rekeying: t.rekeying.is_some(),
        recovery_stale: facts.recovery_stale,
        has_stuck: stuck(status),
        skew: Skew {
            present: status.skew.is_some(),
            over_day: status.skew.as_ref().is_some_and(|s| s.ahead_ms > 86_400_000),
            at: Age::of(status.skew.as_ref().map(|s| s.at), ctx.now),
        },
        issues: counts
            .into_iter()
            .map(|((kind, record_kind), n)| Issue { kind, record_kind, count: agg::under_k(n) })
            .collect(),
        restore,
        has_unknown: facts.unknown > 0,
    })
}

fn devices(ctx: &Ctx) -> Result<Devices> {
    let mut out = vec![];
    for d in sync::keyring::list(ctx.db())?.into_iter().take(10) {
        out.push(DeviceRow {
            id: ctx.mint(Prefix::Device, Target::Record(d.id))?,
            platform: match d.platform.as_str() {
                "mac" => Platform::Mac,
                "ios" => Platform::Ios,
                _ => Platform::Other,
            },
            this: d.this,
            added: Age::of(Some(d.added), ctx.now),
        });
    }
    Ok(Devices { topic: Topic::Devices, devices: out })
}

fn security(ctx: &Ctx) -> Result<Security> {
    let prefs = crate::records::settings::prefs(ctx.db(), u64::try_from(ctx.now).unwrap_or(0))?;
    let read = APP_SETTINGS.read(ctx.db())?;
    let confirmed = read.get("passphrase_confirmed").and_then(|v| v.parse::<i64>().ok());
    let b = ctx.device.biometrics();
    let stale = sync::worker::link().is_some_and(|l| l.transport(true).recovery_stale);
    Ok(Security {
        topic: Topic::Security,
        idle_minutes: exact(prefs.idle_minutes),
        lock_grace_seconds: exact(prefs.lock_grace),
        passphrase: Passphrase { due: prefs.passphrase_due, confirmed: Age::of(confirmed, ctx.now) },
        biometrics: Biometry {
            available: b.available,
            enabled: b.enabled,
            stale: b.stale,
            kind: if b.face { BiometryKind::FaceId } else { BiometryKind::TouchId },
        },
        recovery: Recovery { on: sync::keyring::recovery(ctx.db())?, stale },
    })
}

fn permission(text: &str) -> Permission {
    match text {
        "ask" => Permission::Ask,
        "denied" => Permission::Denied,
        "allowed" => Permission::Allowed,
        _ => Permission::Unavailable,
    }
}

fn reminders(ctx: &Ctx) -> Result<Reminders> {
    let prefs = crate::reminders::prefs(ctx.db())?;
    let now = DateTime::from_timestamp(ctx.now, 0).map(|t| t.with_timezone(&Local).naive_local());
    let capped = match now {
        Some(now) => crate::reminders::capped(ctx.db(), now)?,
        None => false,
    };
    Ok(Reminders {
        topic: Topic::Reminders,
        permission: permission(ctx.device.reminders()),
        tasks: prefs.tasks,
        events: prefs.events,
        daily: prefs.daily,
        task_lead: exact(u64::try_from(prefs.task_lead).unwrap_or(0)),
        event_lead: exact(u64::try_from(prefs.event_lead).unwrap_or(0)),
        capped,
    })
}

fn appearance(ctx: &Ctx) -> Result<Appearance> {
    let read = APP_SETTINGS.read(ctx.db())?;
    let on = |name: &str| read.get(name).map(String::as_str) != Some("0");
    Ok(Appearance {
        topic: Topic::Appearance,
        show_nura: on("show_nura"),
        celebrations: on("celebrations"),
        motion: on("motion"),
        cards: on("cards"),
        theme: match read.get("theme").map(String::as_str) {
            Some("dusk") => Theme::Dusk,
            Some("daylight") => Theme::Daylight,
            _ => Theme::System,
        },
    })
}

/// Whether the vault holds any customer. One more customer once there are some changes nothing.
fn customers_added(db: &rusqlite::Connection) -> Result<bool> {
    Ok(!crate::ai::project::CUSTOMERS.read(db)?.is_empty())
}

fn setup(ctx: &Ctx) -> Result<Setup> {
    // The same rules as the setup list on Today (`src/lib/today/setup.ts`).
    let status = schedule::status(ctx.db(), u64::try_from(ctx.now).unwrap_or(0))?;
    let backup = if ctx.device.ios() {
        SetupStep::NotHere
    } else if status.folder.is_some() && !status.folder_available {
        SetupStep::FolderMissing
    } else if status.folder.is_some()
        && status.last_verified.is_some()
        && status.schedule == schedule::Schedule::Off
    {
        SetupStep::ScheduleOff
    } else if status.folder.is_some() && status.last_verified.is_some() {
        SetupStep::Done
    } else {
        SetupStep::NotDone
    };
    let prefs = crate::reminders::prefs(ctx.db())?;
    let reminders = match ctx.device.reminders() {
        "unavailable" => SetupStep::NotHere,
        "allowed" if prefs.tasks || prefs.events || prefs.daily => SetupStep::Done,
        _ => SetupStep::NotDone,
    };
    Ok(Setup { topic: Topic::Setup, backup, customers_added: customers_added(ctx.db())?, reminders })
}

fn nura(ctx: &Ctx) -> Result<Nura> {
    let spending = crate::ai::budget::status(ctx.db(), ctx.today)?;
    let month = crate::ai::budget::month_of(ctx.today);
    let rows = crate::records::ai_sent::list(ctx.db(), false, u32::MAX, 0)?;
    let mine: Vec<_> = rows
        .iter()
        .filter(|r| {
            !r.other_device && local_day(r.at).is_some_and(|d| crate::ai::budget::month_of(d) == month)
        })
        .collect();
    let by_status = Stage::ALL
        .iter()
        .map(|stage| {
            let n = mine.iter().filter(|r| Stage::parse(&r.status) == Some(*stage)).count() as u64;
            ByStatus { status: *stage, count: exact(n) }
        })
        .filter(|b| b.count.value().is_some_and(|n| *n > 0))
        .collect();
    let blocked = mine.iter().filter(|r| r.status == "blocked").count() as u64;
    Ok(Nura {
        topic: Topic::Nura,
        requests: exact(spending.requests),
        cost: agg::public(spending.spent),
        budget: agg::public(spending.cap),
        blocked_count: exact(blocked),
        by_status,
    })
}

fn scan(ctx: &Ctx) -> Result<Scan> {
    let t = crate::scan::totals(ctx.db())?;
    let n = |v: usize| v as u64;
    let people = if t.people == 0 {
        Count::Released(exact(0))
    } else {
        let pin = agg::pin(ctx.batch, &ctx.conversation, ctx.today)?;
        let mut ledger = Ledger::load(ctx.db(), Which::Conversation(&ctx.conversation))?;
        let ask = Ask {
            tool: "app_status".into(),
            measure: Kind::Person.measure().into(),
            path: "scan".into(),
            scope: "book".into(),
            part: "value".into(),
            unit: Kind::Person.unit(),
            snapshot: pin.id.clone(),
            by: vec![],
            filters: vec![],
            terms: vec!["scan=people".into()],
            when: When::Period(Period::Ytd),
            link: Link::Person,
            base: n(t.people),
            withheld: false,
            person_scoped: false,
            has_person: ctx.flags.has_person,
        };
        let exact_people = Exact::new(vec![], n(t.people), n(t.people));
        let count =
            agg::count(&mut ledger, &ask, exact_people, |_| u64::MAX).map_or(Count::Withheld, |c| c.0);
        ledger.save(ctx.batch, Which::Conversation(&ctx.conversation))?;
        count
    };
    Ok(Scan {
        topic: Topic::Scan,
        started: t.started,
        running: t.running,
        pages: exact(n(t.pages)),
        read: exact(n(t.read)),
        unread: exact(n(t.unread)),
        waiting: exact(n(t.waiting)),
        unclear: exact(n(t.unclear)),
        found: agg::under_k(n(t.found)),
        open: agg::under_k(n(t.open)),
        approved: agg::under_k(n(t.approved)),
        skipped: agg::under_k(n(t.skipped)),
        people,
        policies_added: agg::under_k(n(t.policies_added)),
        policies_updated: agg::under_k(n(t.policies_updated)),
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StatusArgs {
    topic: Topic,
}

fn app_status(ctx: &Ctx, input: Value) -> Result<Sent> {
    let Some(a) = args::<StatusArgs>(input) else { return refuse(Code::InvalidInput) };
    let as_of = agg::month_of(ctx.today).map_or(Period::Ytd, Period::Month);
    Ok(match a.topic {
        Topic::Backup => ctx.envelope(Outcome::Ok, as_of, backup(ctx)?),
        Topic::Snapshots => ctx.envelope(Outcome::Ok, as_of, snapshots(ctx)),
        Topic::Storage => ctx.envelope(Outcome::Ok, as_of, storage(ctx)?),
        Topic::Sync => ctx.envelope(Outcome::Ok, as_of, sync_status(ctx)?),
        Topic::Devices => ctx.envelope(Outcome::Ok, as_of, devices(ctx)?),
        Topic::Security => ctx.envelope(Outcome::Ok, as_of, security(ctx)?),
        Topic::Reminders => ctx.envelope(Outcome::Ok, as_of, reminders(ctx)?),
        Topic::Appearance => ctx.envelope(Outcome::Ok, as_of, appearance(ctx)?),
        Topic::Setup => ctx.envelope(Outcome::Ok, as_of, setup(ctx)?),
        Topic::Nura => ctx.envelope(Outcome::Ok, as_of, nura(ctx)?),
        Topic::Scan => ctx.envelope(Outcome::Ok, as_of, scan(ctx)?),
    })
}

fn status_input() -> Value {
    let topics: Vec<&str> = Topic::ALL.iter().map(|t| t.name()).collect();
    s::record(&[("topic", s::one_of(&topics))])
}

fn status_output() -> Value {
    let age = || s::one_of(&["within_hour", "today", "1_7d", "8_30d", "over_30d", "never", "clock_ahead"]);
    let until = || s::one_of(&["passed", "today", "1_7d", "8_30d", "over_30d", "none"]);
    let cell = s::cell;
    let flag = s::boolean;
    let count = super::find::tally_schema;
    let step = || s::one_of(&["done", "not_done", "not_here", "folder_missing", "schedule_off"]);
    let topic = |t: Topic| ("topic", json!({ "const": t.name() }));
    let records: Vec<&str> = RECORD_KINDS.to_vec();
    let issues: Vec<&str> = ISSUE_KINDS.iter().copied().chain(["other"]).collect();
    let topics = [
        s::record(&[
            topic(Topic::Backup),
            ("warning", s::one_of(&["none", "never", "old", "failed", "damaged_documents"])),
            ("last_verified", age()),
            ("schedule", s::one_of(&["off", "daily", "weekly"])),
            ("running", flag()),
            ("folder_available", flag()),
            (
                "failure",
                s::nullable(s::record(&[
                    (
                        "code",
                        s::one_of(&["folder_missing", "no_space", "damaged", "busy", "locked", "other"]),
                    ),
                    ("at", age()),
                    ("needed_mb", s::nullable(cell())),
                ])),
            ),
            ("damaged_documents", cell()),
            ("missing_documents", cell()),
        ]),
        s::record(&[
            topic(Topic::Snapshots),
            ("count", cell()),
            ("newest", age()),
            ("oldest", age()),
            ("next_expiry", until()),
        ]),
        s::record(&[
            topic(Topic::Storage),
            ("records_mb", s::nullable(cell())),
            ("documents_mb", s::nullable(cell())),
            ("replaced_mb", s::nullable(cell())),
            ("other_mb", s::nullable(cell())),
            ("free_gb", s::nullable(cell())),
            ("document_files", count()),
            ("replaced", s::record(&[("count", cell()), ("total_mb", cell()), ("next_delete", until())])),
        ]),
        s::record(&[
            topic(Topic::Sync),
            ("enabled", flag()),
            ("available", flag()),
            ("on", flag()),
            ("last_sync", age()),
            (
                "problem",
                s::nullable(s::one_of(&[
                    "offline",
                    "busy",
                    "no_account",
                    "full",
                    "setup",
                    "restricted",
                    "deleted",
                    "account_unavailable",
                    "pair_again",
                    "other_vault",
                    "failed",
                ])),
            ),
            ("restoring", flag()),
            ("rekeying", flag()),
            ("recovery_stale", flag()),
            ("has_stuck", flag()),
            ("skew", s::record(&[("present", flag()), ("over_day", flag()), ("at", age())])),
            (
                "issues",
                s::array(
                    s::record(&[
                        ("kind", s::one_of(&issues)),
                        ("record_kind", s::one_of(&records)),
                        ("count", cell()),
                    ]),
                    200,
                ),
            ),
            ("restore", s::nullable(s::record(&[("last", age()), ("kept", cell())]))),
            ("has_unknown", flag()),
        ]),
        s::record(&[
            topic(Topic::Devices),
            (
                "devices",
                s::array(
                    s::record(&[
                        ("id", s::handle("dev")),
                        ("platform", s::one_of(&["mac", "ios", "other"])),
                        ("this", flag()),
                        ("added", age()),
                    ]),
                    10,
                ),
            ),
        ]),
        s::record(&[
            topic(Topic::Security),
            ("idle_minutes", cell()),
            ("lock_grace_seconds", cell()),
            ("passphrase", s::record(&[("due", flag()), ("confirmed", age())])),
            (
                "biometrics",
                s::record(&[
                    ("available", flag()),
                    ("enabled", flag()),
                    ("stale", flag()),
                    ("kind", s::one_of(&["touch_id", "face_id"])),
                ]),
            ),
            ("recovery", s::record(&[("on", flag()), ("stale", flag())])),
        ]),
        s::record(&[
            topic(Topic::Reminders),
            ("permission", s::one_of(&["unavailable", "ask", "denied", "allowed"])),
            ("tasks", flag()),
            ("events", flag()),
            ("daily", flag()),
            ("task_lead", cell()),
            ("event_lead", cell()),
            ("capped", flag()),
        ]),
        s::record(&[
            topic(Topic::Appearance),
            ("show_nura", flag()),
            ("celebrations", flag()),
            ("motion", flag()),
            ("cards", flag()),
            ("theme", s::one_of(&["system", "dusk", "daylight"])),
        ]),
        s::record(&[
            topic(Topic::Setup),
            ("backup", step()),
            ("customers_added", flag()),
            ("reminders", step()),
        ]),
        s::record(&[
            topic(Topic::Nura),
            ("requests", cell()),
            ("cost", cell()),
            ("budget", cell()),
            ("blocked_count", cell()),
            ("by_status", s::array(s::record(&[("status", s::one_of(STAGES)), ("count", cell())]), 7)),
        ]),
        s::record(&[
            topic(Topic::Scan),
            ("started", flag()),
            ("running", flag()),
            ("pages", cell()),
            ("read", cell()),
            ("unread", cell()),
            ("waiting", cell()),
            ("unclear", cell()),
            ("found", cell()),
            ("open", cell()),
            ("approved", cell()),
            ("skipped", cell()),
            ("people", count()),
            ("policies_added", cell()),
            ("policies_updated", cell()),
        ]),
    ];
    s::envelope(json!({ "oneOf": topics }))
}

pub const APP_STATUS: Tool = Tool {
    name: "app_status",
    phase: 1,
    read_only: true,
    open_world: false,
    mcp: Mcp::No,
    needs: &[],
    input: status_input,
    output: status_output,
    run: app_status,
};

// ---- App-state kinds of `find` ----

/// The app-state kinds of `find` (`tools.md` §6.16).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppKind {
    Trash,
    Backup,
    Snapshot,
    Replaced,
    SyncIssue,
    Egress,
    SavedView,
    Recent,
}

/// Trash kinds that can never link to a customer, policy or attendee. A batch is one of them only when
/// everything in it is.
const NEVER_LINKS: &[&str] = &["plan", "event", "plan_type", "activity_type"];
/// Trash kinds in the order Trash shows them, then the parts it doesn't list on their own.
const TRASH_KINDS: &[&str] = &[
    "customer",
    "policy",
    "plan",
    "event",
    "meeting",
    "document",
    "folder",
    "task",
    "activity",
    "plan_type",
    "activity_type",
    "attendee",
    "soa",
    "conversation",
];
/// Sync record kinds that can never link. An event may be a meeting, and a parked one can't be read, so
/// events aren't among them.
const NEVER_LINK_RECORDS: &[&str] = &["plan", "plan_type", "activity_type"];
const RECORD_KINDS: &[&str] = &[
    "customer",
    "policy",
    "plan",
    "plan_type",
    "activity_type",
    "event",
    "attendee",
    "task",
    "activity",
    "document",
    "folder",
    "soa",
    "other",
];
const ISSUE_KINDS: &[&str] = &[
    "trashed_with_owner",
    "type_merged",
    "duplicate",
    "residual_duplicate",
    "folder_to_root",
    "waiting",
    "dropped",
    "kept_in_use",
    "ahead",
];
const STAGES: &[&str] = &[
    "prepared",
    "blocked",
    "sent",
    "response_received",
    "response_discarded",
    "delivery_unknown",
    "failed_before_send",
];
const LISTS: &[&str] =
    &["customers", "policies", "plans", "events", "tasks", "activities", "documents", "other"];
const WITHIN: &[&str] = &["within_hour", "today", "1_7d", "8_30d"];

/// What a filter of an app-state kind takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Takes {
    Words(&'static [&'static str]),
    Flag,
    /// A day window or a period.
    When,
    Days(&'static [u64]),
}

const FILTERS: &[(AppKind, &str, Takes)] = &[
    (AppKind::Trash, "kind", Takes::Words(TRASH_KINDS)),
    (AppKind::Trash, "deleted", Takes::When),
    (AppKind::Trash, "purges_within", Takes::Days(&[7, 30])),
    (AppKind::Backup, "damaged", Takes::Flag),
    (AppKind::Backup, "damaged_documents", Takes::Flag),
    (AppKind::Backup, "kind", Takes::Words(&["manual", "daily", "weekly"])),
    (AppKind::Backup, "within", Takes::Words(WITHIN)),
    (AppKind::SyncIssue, "kind", Takes::Words(ISSUE_KINDS)),
    (AppKind::SyncIssue, "record_kind", Takes::Words(RECORD_KINDS)),
    (AppKind::Egress, "when", Takes::When),
    (AppKind::Egress, "status", Takes::Words(STAGES)),
    (AppKind::SavedView, "list", Takes::Words(LISTS)),
    (AppKind::Recent, "which", Takes::Words(&["pins", "recent"])),
];

/// Each filter of the app-state kinds with every value it takes, as `(kind, name, value)`, for the canary
/// sweep.
#[cfg(test)]
pub(in crate::ai) fn filter_samples() -> Vec<(&'static str, &'static str, Value)> {
    let mut out = vec![];
    for (kind, name, takes) in FILTERS {
        let values: Vec<Value> = match takes {
            Takes::Words(all) => all.iter().map(|w| json!(w)).collect(),
            Takes::Flag => vec![json!(true), json!(false)],
            Takes::When => ["today", "last_7_days", "2026-11", "ytd"].map(|w| json!(w)).to_vec(),
            Takes::Days(all) => all.iter().map(|n| json!(n)).collect(),
        };
        out.extend(values.into_iter().map(|v| (kind.name(), *name, v)));
    }
    out
}

/// Every filter name of the app-state kinds, for the `where` schema.
pub fn filter_names() -> impl Iterator<Item = &'static str> {
    FILTERS.iter().map(|(_, name, _)| *name)
}

impl AppKind {
    pub const ALL: [AppKind; 8] = [
        AppKind::Trash,
        AppKind::Backup,
        AppKind::Snapshot,
        AppKind::Replaced,
        AppKind::SyncIssue,
        AppKind::Egress,
        AppKind::SavedView,
        AppKind::Recent,
    ];

    pub fn name(self) -> &'static str {
        match self {
            AppKind::Trash => "trash",
            AppKind::Backup => "backup",
            AppKind::Snapshot => "snapshot",
            AppKind::Replaced => "replaced",
            AppKind::SyncIssue => "sync_issue",
            AppKind::Egress => "egress",
            AppKind::SavedView => "saved_view",
            AppKind::Recent => "recent",
        }
    }

    pub fn from_name(name: &str) -> Option<AppKind> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }

    /// The member kind of its sets. A `recent` set holds customers, so `show()` lists them.
    pub fn prefix(self) -> Prefix {
        match self {
            AppKind::Trash => Prefix::TrashBatch,
            AppKind::Backup => Prefix::Backup,
            AppKind::Snapshot => Prefix::Snapshot,
            AppKind::Replaced => Prefix::ReplacedVault,
            AppKind::SyncIssue => Prefix::SyncIssue,
            AppKind::Egress => Prefix::Egress,
            AppKind::SavedView => Prefix::SavedView,
            AppKind::Recent => Prefix::Person,
        }
    }

    /// The app-state kind of a set, from its member kind and the `app` mark `find` leaves in its scope.
    pub fn of_set(set: &Set) -> Option<AppKind> {
        let scope: Value = serde_json::from_str(set.scope.as_deref()?).ok()?;
        let kind = Self::from_name(scope["app"].as_str()?)?;
        (kind.prefix() == set.member_kind).then_some(kind)
    }

    /// Whether a set of this kind with this lineage is agent-own (`tools.md` §5.2). Trash and sync issue
    /// sets are agent-own only when their lineage pins a kind that never links; `recent` never is.
    pub fn agent_own(self, lineage: &[String]) -> bool {
        let pins = |name: &str, kinds: &[&str]| {
            lineage.iter().any(|l| l.split_once('=').is_some_and(|(n, v)| n == name && kinds.contains(&v)))
        };
        match self {
            AppKind::Trash => pins("kind", NEVER_LINKS),
            AppKind::SyncIssue => pins("record_kind", NEVER_LINK_RECORDS),
            AppKind::Recent => false,
            _ => true,
        }
    }

    fn fields(self) -> &'static [Field] {
        use Field as F;
        match self {
            AppKind::Trash => &[F::Kind, F::MainCount, F::DaysLeft],
            AppKind::Backup => &[F::Kind, F::At, F::Damaged, F::Available, F::Checked, F::SizeMb],
            AppKind::Snapshot | AppKind::Replaced => &[F::At, F::DeleteAfter, F::SizeMb],
            AppKind::SyncIssue => &[F::Kind, F::RecordKind, F::At],
            AppKind::Egress => &[F::Status, F::BytesKb, F::CostCents, F::At],
            AppKind::SavedView => &[F::List],
            AppKind::Recent => &[],
        }
    }
}

/// One checked filter of an app-state kind.
struct AFilter {
    name: &'static str,
    value: AValue,
    text: String,
}

enum AValue {
    /// A word or a flag, tested against the item's tags.
    Tag,
    Window(agg::Window),
    Period(Period),
    Days(u64),
}

impl AFilter {
    fn predicate(&self) -> String {
        format!("{}={}", self.name, self.text)
    }
}

fn parse(kind: AppKind, raw: &Value) -> std::result::Result<AFilter, Code> {
    let bad = Code::InvalidInput;
    let (name, value) = raw.as_object().filter(|o| o.len() == 1).and_then(|o| o.iter().next()).ok_or(bad)?;
    let (_, name, takes) = FILTERS.iter().find(|(k, n, _)| *k == kind && n == name).ok_or(bad)?;
    let parsed = match takes {
        Takes::Words(words) => {
            let w = value.as_str().ok_or(bad)?;
            words.iter().find(|x| **x == w).ok_or(bad)?;
            AValue::Tag
        }
        Takes::Flag => {
            value.as_bool().ok_or(bad)?;
            AValue::Tag
        }
        Takes::When => {
            let t = value.as_str().ok_or(bad)?;
            match kinds::window_of(t) {
                Some(w) => AValue::Window(w),
                None => AValue::Period(kinds::period_of(t).ok_or(bad)?),
            }
        }
        Takes::Days(days) => {
            let n = value.as_u64().filter(|n| days.contains(n)).ok_or(bad)?;
            AValue::Days(n)
        }
    };
    let text = match value {
        Value::String(t) => t.clone(),
        other => other.to_string(),
    };
    Ok(AFilter { name, value: parsed, text })
}

/// One app-state record: its id, when it happened, the words its filters test and its row.
struct Item {
    id: String,
    at: i64,
    /// Days left in Trash.
    left: Option<i64>,
    tags: Vec<String>,
    line: Vec<(Field, Coarse)>,
}

fn word(w: Word) -> Coarse {
    Coarse::Word(w)
}

fn cell(n: u64) -> Coarse {
    Coarse::Count(Count::Released(exact(n)))
}

/// The class word of a Trash batch: the first kind in it that can link to a customer, policy or attendee,
/// so a batch with a client's task in it is a task batch whatever its main record. A batch with only kinds
/// that never link keeps its main kind.
pub fn batch_kind(held: &trash::Held) -> &'static str {
    let first = |never: bool| {
        TRASH_KINDS.iter().find(|k| held.kinds.contains(k) && NEVER_LINKS.contains(k) == never).copied()
    };
    first(false).or_else(|| first(true)).unwrap_or(held.main_kind)
}

fn trash_word(kind: &str) -> Word {
    match kind {
        "customer" => Word::Customer,
        "policy" => Word::Policy,
        "plan" => Word::Plan,
        "event" => Word::Event,
        "meeting" => Word::Meeting,
        "document" => Word::Document,
        "folder" => Word::Folder,
        "task" => Word::Task,
        "activity" => Word::Activity,
        "plan_type" => Word::PlanType,
        "activity_type" => Word::ActivityType,
        "attendee" => Word::Attendee,
        "soa" => Word::SoaRecord,
        _ => Word::Conversation,
    }
}

fn list_word(list: &str) -> (&'static str, Word) {
    match list {
        "customers" => ("customers", Word::Customers),
        "policies" => ("policies", Word::Policies),
        "plans" => ("plans", Word::Plans),
        "events" => ("events", Word::Events),
        "tasks" => ("tasks", Word::Tasks),
        "activities" => ("activities", Word::Activities),
        "documents" => ("documents", Word::Documents),
        _ => ("other", Word::Other),
    }
}

/// Every record of an app-state kind on this device now, newest first.
fn items(ctx: &Ctx, kind: AppKind) -> Result<Vec<Item>> {
    let now = ctx.now;
    let mut out: Vec<Item> = match kind {
        AppKind::Trash => trash::held(ctx.db(), now)?
            .into_iter()
            .map(|h| {
                let class = batch_kind(&h);
                Item {
                    line: vec![
                        (Field::Kind, word(trash_word(class))),
                        (
                            Field::MainCount,
                            word(Word::of(kinds::bucket_text(h.main as usize)).unwrap_or(Word::None)),
                        ),
                        (
                            Field::DaysLeft,
                            word(if h.days_left <= 7 { Word::Within7 } else { Word::From8To30 }),
                        ),
                    ],
                    tags: vec![format!("kind={class}")],
                    left: Some(h.days_left),
                    at: h.at,
                    id: h.batch,
                }
            })
            .collect(),
        AppKind::Backup => schedule::status(ctx.db(), u64::try_from(now).unwrap_or(0))?
            .backups
            .into_iter()
            .map(|b| {
                let e = b.entry;
                let (kind, w) = match e.kind {
                    backup::Kind::Manual => ("manual", Word::Manual),
                    backup::Kind::Daily => ("daily", Word::Daily),
                    backup::Kind::Weekly => ("weekly", Word::Weekly),
                };
                Item {
                    line: vec![
                        (Field::Kind, word(w)),
                        (Field::At, word(Age::of(Some(as_i64(e.at)), now).word())),
                        (Field::Damaged, Coarse::Flag(e.damaged)),
                        (Field::Available, Coarse::Flag(b.available)),
                        (Field::Checked, word(Age::of(Some(as_i64(e.checked_at)), now).word())),
                        (Field::SizeMb, Coarse::Count(Count::Released(rounded_mb(e.size)))),
                    ],
                    tags: vec![
                        format!("kind={kind}"),
                        format!("damaged={}", e.damaged),
                        format!("damaged_documents={}", e.damaged_documents > 0),
                    ],
                    left: None,
                    at: as_i64(e.at),
                    id: e.id,
                }
            })
            .collect(),
        AppKind::Snapshot | AppKind::Replaced => {
            let (snapshots, replaced) = ctx.device.kept();
            let kept = if kind == AppKind::Snapshot { snapshots } else { replaced };
            kept.into_iter()
                .map(|k| Item {
                    line: vec![
                        (Field::At, word(Age::of(Some(k.at), now).word())),
                        (Field::DeleteAfter, word(Until::of(Some(k.until), now).word())),
                        (Field::SizeMb, Coarse::Count(Count::Released(rounded_mb(k.size)))),
                    ],
                    tags: vec![],
                    left: None,
                    at: k.at,
                    id: k.id,
                })
                .collect()
        }
        AppKind::SyncIssue => {
            let status = sync::commands::status(ctx.db())?;
            let notices = status.notices.into_iter().map(|n| ("notice", n.kind, n.table, n.row_id, n.at));
            let parked = status.parked.into_iter().map(|p| ("parked", p.reason, p.table, p.row_id, p.at));
            notices
                .chain(parked)
                .map(|(source, why, table, row, at)| {
                    let issue = IssueKind::of(&why);
                    let record = RecordKind::of_table(&table);
                    Item {
                        line: vec![
                            (Field::Kind, word(issue.word())),
                            (Field::RecordKind, word(record.word())),
                            (Field::At, word(Age::of(Some(at), now).word())),
                        ],
                        tags: vec![
                            format!("kind={}", issue.text()),
                            format!("record_kind={}", record.text()),
                        ],
                        left: None,
                        at,
                        id: format!("{source}:{why}:{table}:{row}"),
                    }
                })
                .collect()
        }
        AppKind::Egress => crate::records::ai_sent::list(ctx.db(), false, u32::MAX, 0)?
            .into_iter()
            .filter(|r| !r.other_device)
            .map(|r| {
                let stage = Stage::parse(&r.status);
                let status = stage.map_or("prepared", Stage::as_str);
                Item {
                    line: vec![
                        (Field::Status, word(Word::of(status).unwrap_or(Word::Other))),
                        (Field::BytesKb, cell(two_figures(r.bytes / 1000))),
                        (Field::CostCents, cell(r.cost.map_or(0, |c| (c * 100.0).round().max(0.0) as u64))),
                        (Field::At, word(Age::of(Some(r.at), now).word())),
                    ],
                    tags: vec![format!("status={status}")],
                    left: None,
                    at: r.at,
                    id: r.id.to_string(),
                }
            })
            .collect(),
        AppKind::SavedView => visits::saved_views(ctx.db())?
            .into_iter()
            .map(|(list, at)| {
                let (name, w) = list_word(&list);
                Item {
                    line: vec![(Field::List, word(w))],
                    tags: vec![format!("list={name}")],
                    left: None,
                    at: 0,
                    id: format!("{list}#{at}"),
                }
            })
            .collect(),
        AppKind::Recent => {
            let mut all = vec![];
            for which in ["pins", "recent"] {
                for (kind, id) in visits::shown(ctx.db(), which)? {
                    if kind == "customer" {
                        all.push(Item {
                            id,
                            at: 0,
                            left: None,
                            tags: vec![format!("which={which}")],
                            line: vec![],
                        });
                    }
                }
            }
            all
        }
    };
    if !matches!(kind, AppKind::SavedView | AppKind::Recent) {
        out.sort_by_key(|i| std::cmp::Reverse(i.at));
    }
    Ok(out)
}

fn meets(ctx: &Ctx, item: &Item, f: &AFilter) -> bool {
    match &f.value {
        AValue::Tag if f.name == "within" => {
            let age = Age::of(Some(item.at), ctx.now);
            let order = [Age::WithinHour, Age::Today, Age::Days1To7, Age::Days8To30];
            let limit = WITHIN.iter().position(|w| *w == f.text).unwrap_or(0);
            order.iter().position(|a| *a == age).is_some_and(|at| at <= limit)
        }
        AValue::Tag => item.tags.contains(&f.predicate()),
        AValue::Days(n) => item.left.is_some_and(|left| left <= as_i64(*n)),
        AValue::Window(_) | AValue::Period(_) => {
            let Some(day) = local_day(item.at) else { return false };
            let (from, to) = match &f.value {
                AValue::Window(w) => kinds::window_days(*w, ctx.today),
                AValue::Period(p) => super::book::span(*p, ctx.today),
                _ => return false,
            };
            from <= day && day <= to
        }
    }
}

/// `find` on an app-state kind. Agent-own sets give their exact count; person-bearing ones are withheld,
/// with one shape whatever they hold.
pub fn find(ctx: &Ctx, kind: AppKind, raw: &[Value], of: Option<&str>, sort: Option<&str>) -> Result<Sent> {
    if of.is_some() || sort.is_some_and(|s| s != "newest") {
        return refuse(Code::InvalidInput);
    }
    let mut filters = vec![];
    for r in raw {
        match parse(kind, r) {
            Ok(f) => filters.push(f),
            Err(code) => return refuse(code),
        }
    }
    let mut lineage: Vec<String> = filters.iter().map(AFilter::predicate).collect();
    lineage.sort();
    lineage.dedup();
    let mut members: Vec<String> = vec![];
    for item in items(ctx, kind)?.into_iter().filter(|item| filters.iter().all(|f| meets(ctx, item, f))) {
        // A client both pinned and recent is one member.
        if !members.contains(&item.id) {
            members.push(item.id);
        }
    }
    let agent_own = kind.agent_own(&lineage);
    let count = if agent_own { Count::Released(exact(members.len() as u64)) } else { Count::Withheld };
    let set = Set {
        member_kind: kind.prefix(),
        members,
        lineage,
        sort: Some("newest".into()),
        withheld: !agent_own,
        person_scoped: false,
        scope: Some(json!({ "app": kind.name() }).to_string()),
    };
    let handle = ctx.mint(Prefix::Set, Target::Set(set))?;
    let as_of = agg::month_of(ctx.today).map_or(Period::Ytd, Period::Month);
    Ok(ctx.envelope(Outcome::Ok, as_of, Some(Found { set: handle, count: Tally::Count(count) })))
}

/// `rows` on a set of an app-state kind. A person-bearing set is refused with the fixed code, before
/// anything is read, so an empty set, one of unlinked records and one with a client's look the same.
pub fn rows(ctx: &Ctx, kind: AppKind, set: &Set, handle: &str, names: &[String], limit: u8) -> Result<Sent> {
    if !kind.agent_own(&set.lineage) {
        return refuse(Code::RowsNeedPersonScope);
    }
    let mut fields = vec![];
    for name in names {
        match Field::of(name).filter(|f| kind.fields().contains(f)) {
            Some(f) if !fields.contains(&f) => fields.push(f),
            _ => return refuse(Code::InvalidInput),
        }
    }
    let mut now: Vec<Item> = items(ctx, kind)?;
    let mut chosen = vec![];
    let mut lines = vec![];
    for id in set.members.iter() {
        if chosen.len() == usize::from(limit) {
            break;
        }
        let Some(at) = now.iter().position(|i| &i.id == id) else { continue };
        let item = now.swap_remove(at);
        let picked = item.line.into_iter().filter(|(f, _)| fields.contains(f)).collect();
        lines.push(Line { at: None, fields: picked });
        chosen.push(item.id);
    }
    let view = Set {
        member_kind: set.member_kind,
        members: chosen,
        lineage: set.lineage.clone(),
        sort: set.sort.clone(),
        withheld: false,
        person_scoped: false,
        scope: Some(json!({ "view": handle, "call": ctx.call, "app": kind.name() }).to_string()),
    };
    let view_handle = ctx.mint(Prefix::Set, Target::Set(view))?;
    for (i, line) in lines.iter_mut().enumerate() {
        line.at = RowRef::new(view_handle, i + 1);
    }
    let as_of = agg::month_of(ctx.today).map_or(Period::Ytd, Period::Month);
    Ok(ctx.envelope(Outcome::Ok, as_of, Some(View { view: view_handle, rows: lines })))
}

// ---- Display-only values for the renderer ----

/// A device value behind an `⟦app.topic.field⟧` token, as the page shows it, or `None` for a field the
/// namespace doesn't have (`tools.md` §3.5). Exact times are in this device's local time.
pub fn display(
    db: &rusqlite::Connection,
    device: &dyn Device,
    topic: &str,
    field: &str,
) -> Result<Option<String>> {
    let time = |at: i64| {
        DateTime::from_timestamp(at, 0)
            .map(|t| t.with_timezone(&Local).format("%B %-d, %Y at %-I:%M %p").to_string())
    };
    let never = || "Never".to_owned();
    let mb = |bytes: u64| format!("{:.1} MB", bytes as f64 / 1_000_000.0);
    let gb = |bytes: u64| format!("{:.1} GB", bytes as f64 / 1_000_000_000.0);
    let usage = || device.usage();
    Ok(match (topic, field) {
        ("backup", "last_verified") => {
            let status = schedule::status(db, crate::vault::attempts::now())?;
            Some(status.last_verified.and_then(|at| time(as_i64(at))).unwrap_or_else(never))
        }
        ("backup", "folder") => {
            let status = schedule::status(db, crate::vault::attempts::now())?;
            Some(status.folder.unwrap_or_else(|| "No folder chosen".to_owned()))
        }
        ("sync", "last_sync") => {
            Some(sync_facts(db)?.status.transport.last_sync.and_then(time).unwrap_or_else(never))
        }
        ("sync", "pending") => Some(sync_facts(db)?.status.pending.to_string()),
        ("sync", "unknown") => Some(sync_facts(db)?.unknown.to_string()),
        ("storage", "records") => usage().map(|u| mb(u.records)),
        ("storage", "documents") => usage().map(|u| mb(u.documents)),
        ("storage", "free") => usage().map(|u| gb(u.free)),
        ("passphrase", "due_on") => {
            let read = APP_SETTINGS.read(db)?;
            let confirmed = read.get("passphrase_confirmed").and_then(|v| v.parse::<i64>().ok());
            let every = as_i64(crate::records::settings::CONFIRM_DAYS * 86_400);
            Some(match confirmed.and_then(|at| local_day(at + every)) {
                Some(day) => day.format("%B %-d, %Y").to_string(),
                None => "At the next unlock".to_owned(),
            })
        }
        ("cms", "states") => {
            // The Mac keeps every state; an iPhone or iPad the ones it downloads for.
            Some(match crate::records::cms::download::status(db)?.states {
                None => "Every state".to_owned(),
                Some(states) if states.is_empty() => "None".to_owned(),
                Some(states) => states.join(", "),
            })
        }
        ("scan", "pages") => Some(crate::scan::totals(db)?.pages.to_string()),
        ("scan", "added") => Some(crate::scan::totals(db)?.added.to_string()),
        _ => None,
    })
}

/// The tool whose call asks for a namespace's values, and the topic it names.
pub fn asked_by(topic: &str) -> Option<(&'static str, Option<Topic>)> {
    Some(match topic {
        "backup" => ("app_status", Some(Topic::Backup)),
        "sync" => ("app_status", Some(Topic::Sync)),
        "storage" => ("app_status", Some(Topic::Storage)),
        "passphrase" => ("app_status", Some(Topic::Security)),
        "scan" => ("app_status", Some(Topic::Scan)),
        "cms" => ("data_freshness", None),
        _ => return None,
    })
}

/// Tools whose results hold this device's state, so the stored result names the device that asked.
pub const DEVICE_TOOLS: &[&str] = &["app_status", "data_freshness"];

#[cfg(test)]
mod tests;
