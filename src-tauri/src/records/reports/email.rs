//! Emailing a report (Nura assistant spec §7.7). Rust renders the PDF into `email/` in the app folder, and the
//! system's compose window (swift/shared/MailCompose.swift) opens with it attached. The user picks the
//! recipient and presses Send; Nura sends nothing. Handing a file to the mail app is a disclosure the user
//! controls, not AI egress, so nothing here writes `ai_egress` or reaches the assistant. Only this file may
//! call the compose bridge (a source test in `privacy.rs`).
//!
//! - The To field is empty, or the agent's own address when they asked for it to come to them.
//! - The plan retirement report starts as a summary with no client list. "Include client list" adds the
//!   policy table, which always has policy numbers, and the customer fields the user picks.
//! - The file is deleted when the compose or share flow ends, on lock and at launch. On iOS Swift deletes it
//!   right after `addAttachmentData`, before the sheet even shows.
//! - Where neither compose path works, `mailto:` can't attach a file (RFC 6068), so the fallback saves the
//!   PDF and then opens a new email without it.

use std::{
    ffi::{CString, c_char},
    fs::{self, DirBuilder, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
    sync::atomic::Ordering,
};

use chrono::NaiveDate;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    GroupBy, Name, Request, Standing, export,
    pdf::{
        Doc, RETIREMENT_COLUMNS, RETIREMENT_FIELDS, digest_doc, render, report_doc, retirement_doc,
        retirement_summary_doc,
    },
};
use crate::{
    app::{App, blocking, read},
    error::{AppError, Reason, Result, invalid},
    records::{parse_date, render_draft::AGENT_EMAIL, settings, today},
    vault::{crypto::random, protect},
};

// SAFETY: these match swift/shared/MailCompose.swift and the `ns_open_contact` of swift/macos/Customers.swift
// and swift/ios/Customers.swift. Swift copies what it is given before returning and keeps no pointer.
unsafe extern "C" {
    fn ns_mail_compose(json: *const u8, len: isize) -> i32;
    fn ns_mail_close();
    fn ns_open_contact(url: *const c_char) -> bool;
}

/// The folder in the app folder where a report waits for the mail app.
pub const FOLDER: &str = "email";

/// The dialog's words (spec §7.7).
pub const COPIES: &str = "Mail keeps its own copy in Drafts and Sent.";
pub const POLICY_NOTE: &str = "The PDF includes policy numbers. Sharing a client's details with another agent, an \
                               FMO or another TPMO needs that client's prior express written consent for that \
                               recipient (42 CFR 422.2274(g)(4)).";
pub const FALLBACK: &str = "Save the PDF and open a new email. Attach the file yourself.";

/// What can be emailed: the eight reports, the plan retirement report and the weekly digest.
#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Overview,
    Trends,
    Mix,
    Funnel,
    Retention,
    Events,
    Aep,
    Oep,
    PlanRetirement,
    Digest,
}

impl Kind {
    #[cfg(test)]
    pub const ALL: [Kind; 10] = [
        Kind::Overview,
        Kind::Trends,
        Kind::Mix,
        Kind::Funnel,
        Kind::Retention,
        Kind::Events,
        Kind::Aep,
        Kind::Oep,
        Kind::PlanRetirement,
        Kind::Digest,
    ];

    fn report(self) -> Option<Name> {
        Some(match self {
            Kind::Overview => Name::Overview,
            Kind::Trends => Name::Trends,
            Kind::Mix => Name::Mix,
            Kind::Funnel => Name::Funnel,
            Kind::Retention => Name::Retention,
            Kind::Events => Name::Events,
            Kind::Aep => Name::Aep,
            Kind::Oep => Name::Oep,
            Kind::PlanRetirement | Kind::Digest => return None,
        })
    }

    pub fn title(self) -> &'static str {
        match self {
            Kind::Overview => "Overview",
            Kind::Trends => "Monthly trends",
            Kind::Mix => "Plan mix",
            Kind::Funnel => "Status funnel",
            Kind::Retention => "Retention",
            Kind::Events => "Event results",
            Kind::Aep => "AEP",
            Kind::Oep => "OEP",
            Kind::PlanRetirement => "Plan retirement",
            Kind::Digest => "Weekly digest",
        }
    }

    /// The attachment's name, as the PDF export names the same report.
    pub fn file(self) -> &'static str {
        match self {
            Kind::Overview => "overview.pdf",
            Kind::Trends => "monthly-trends.pdf",
            Kind::Mix => "plan-mix.pdf",
            Kind::Funnel => "status-funnel.pdf",
            Kind::Retention => "retention.pdf",
            Kind::Events => "event-results.pdf",
            Kind::Aep => "aep.pdf",
            Kind::Oep => "oep.pdf",
            Kind::PlanRetirement => "plan-retirement.pdf",
            Kind::Digest => "weekly-digest.pdf",
        }
    }
}

/// A report to email, from the Reports page or from a confirmed `email_report`.
#[derive(Deserialize, Clone, Debug)]
pub struct Email {
    pub report: Kind,
    /// The first and last day, for the reports on the Reports page.
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub group: Option<GroupBy>,
    #[serde(default)]
    pub status: Option<Standing>,
    /// The plan, for the plan retirement report.
    #[serde(default)]
    pub plan: Option<String>,
    /// "Include client list". Off unless the user turns it on in the dialog.
    #[serde(default)]
    pub clients: bool,
    /// The customer fields the client list adds.
    #[serde(default)]
    pub fields: Vec<String>,
    /// Address it to the agent's own email, when one is set.
    #[serde(default)]
    pub to_self: bool,
}

impl Email {
    fn plan(&self) -> Result<&str> {
        match self.plan.as_deref() {
            Some(plan) if self.report == Kind::PlanRetirement => Ok(plan),
            _ => invalid("plan", Reason::NotAllowed),
        }
    }

    fn days(&self) -> Result<(String, String)> {
        match (&self.from, &self.to) {
            (Some(from), Some(to)) => Ok((from.clone(), to.clone())),
            _ => invalid("from", Reason::Format),
        }
    }
}

/// The PDF. The plan retirement report has its client list only with "Include client list".
pub fn doc(db: &Connection, e: &Email) -> Result<Doc> {
    if let Some(report) = e.report.report() {
        let (from, to) = e.days()?;
        return report_doc(db, &Request { report, from, to, group: e.group, status: e.status });
    }
    match e.report {
        Kind::PlanRetirement if e.clients => retirement_doc(db, e.plan()?, &e.fields),
        Kind::PlanRetirement => retirement_summary_doc(db, e.plan()?),
        _ => digest_doc(db),
    }
}

/// "Overview report, November 2026": the month of the report's last day, or of today.
pub fn subject(e: &Email, today: NaiveDate) -> String {
    let day = e.to.as_deref().and_then(parse_date).filter(|_| e.report.report().is_some()).unwrap_or(today);
    let month = day.format("%B %Y");
    match e.report {
        Kind::Digest => format!("Weekly digest, {month}"),
        kind => format!("{} report, {month}", kind.title()),
    }
}

fn long(text: &str) -> String {
    parse_date(text).map_or_else(|| text.to_owned(), |d| d.format("%B %-d, %Y").to_string())
}

pub fn body(e: &Email) -> String {
    match (e.report, &e.from, &e.to) {
        (Kind::Digest, ..) => "Attached is the weekly digest.".into(),
        (Kind::PlanRetirement, ..) => "Attached is the plan retirement report.".into(),
        (kind, Some(from), Some(to)) => {
            format!("Attached is the {} report for {} to {}.", kind.title(), long(from), long(to))
        }
        (kind, ..) => format!("Attached is the {} report.", kind.title()),
    }
}

/// The To field: the agent's own address when they asked for that and one is set, otherwise empty.
pub fn recipient(db: &Connection, e: &Email) -> Result<Option<String>> {
    if !e.to_self {
        return Ok(None);
    }
    Ok(settings::get(db, AGENT_EMAIL)?.map(|a| a.trim().to_owned()).filter(|a| !a.is_empty()))
}

fn label(field: &str) -> &'static str {
    match field {
        "phone" => "Phone",
        "email" => "Email",
        "address" => "Address",
        "birth_date" => "Birth date",
        "notes" => "Notes",
        _ => "Activities",
    }
}

/// What the dialog says before Mail opens. It stays on the device.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Dialog {
    pub file: &'static str,
    pub line: String,
    pub copies: &'static str,
    pub fallback: &'static str,
    /// Whether the dialog offers "Include client list".
    pub retirement: bool,
    /// With the client list: the policy table's columns and the picked fields, in the PDF's order.
    pub columns: Vec<String>,
    pub policy_note: Option<&'static str>,
}

pub fn dialog(db: &Connection, e: &Email) -> Result<Dialog> {
    let file = e.report.file();
    let line = match recipient(db, e)? {
        Some(_) => format!("Opens Mail with {file} addressed to you."),
        None => format!("Opens Mail with {file} attached. You choose who it goes to."),
    };
    let clients = e.report == Kind::PlanRetirement && e.clients;
    if clients && e.fields.iter().any(|f| !RETIREMENT_FIELDS.contains(&f.as_str())) {
        return invalid("fields", Reason::NotAllowed);
    }
    let mut columns: Vec<String> = vec![];
    if clients {
        columns.extend(RETIREMENT_COLUMNS.iter().map(|c| (*c).to_owned()));
        let picked = RETIREMENT_FIELDS.iter().filter(|f| e.fields.iter().any(|p| p == *f));
        columns.extend(picked.map(|f| label(f).to_owned()));
    }
    Ok(Dialog {
        file,
        line,
        copies: COPIES,
        fallback: FALLBACK,
        retirement: e.report == Kind::PlanRetirement,
        columns,
        policy_note: clients.then_some(POLICY_NOTE),
    })
}

// MARK: the handoff

/// What the compose window gets. `path` is the PDF in `email/`.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Mail {
    pub to: Option<String>,
    pub subject: String,
    pub body: String,
    pub path: String,
    pub name: String,
}

/// How the compose or share flow ended.
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The mail app has the message, or the share sheet sent the file on.
    Done,
    Cancelled,
    /// Neither compose path works here. The page offers the fallback.
    Unavailable,
}

/// The system's compose window. Tests use a fake.
pub trait Compose {
    fn open(&self, mail: &Mail) -> Outcome;
}

/// Renders the PDF and writes it to a new folder of its own in `email/`, which only this app can open. On
/// iOS `email/` gets file protection Complete and is left out of backups first.
pub fn prepare(db: &Connection, root: &Path, e: &Email, today: NaiveDate) -> Result<Mail> {
    // The client list can hold policy numbers and contact details, so the bytes are wiped once written.
    let bytes = Zeroizing::new(render(&doc(db, e)?)?);
    let folder = root.join(FOLDER);
    DirBuilder::new().recursive(true).mode(0o700).create(&folder)?;
    if !protect::email_folder(&folder) {
        return Err(AppError::Storage);
    }
    let own = folder.join(hex::encode(random::<16>()));
    DirBuilder::new().mode(0o700).create(&own)?;
    let path = own.join(e.report.file());
    let written = (|| -> Result<()> {
        let mut out = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
        out.write_all(&bytes)?;
        Ok(out.sync_all()?)
    })();
    let mail = Mail {
        to: recipient(db, e)?,
        subject: subject(e, today),
        body: body(e),
        path: path.to_str().ok_or(AppError::Storage)?.to_owned(),
        name: e.report.file().to_owned(),
    };
    if let Err(error) = written {
        finish(&mail);
        return Err(error);
    }
    Ok(mail)
}

/// Removes the PDF and its folder.
fn finish(mail: &Mail) {
    if let Some(own) = Path::new(&mail.path).parent() {
        let _ = fs::remove_dir_all(own);
    }
}

/// Opens the compose window and waits for it. The file is gone when this returns, however it ended.
pub fn hand_off(mail: &Mail, compose: &dyn Compose) -> Outcome {
    let outcome = compose.open(mail);
    finish(mail);
    outcome
}

/// Removes every report waiting for the mail app: at launch, for what a crash left, and on lock.
pub fn clear(root: &Path) {
    let _ = fs::remove_dir_all(root.join(FOLDER));
}

/// Locking deletes the files and closes a compose sheet that is still open.
pub fn on_lock(root: &Path) {
    clear(root);
    // SAFETY: see the declaration. Takes nothing.
    unsafe { ns_mail_close() };
}

/// A new email with no attachment: the To field, if any, and the subject.
pub fn mailto(to: Option<&str>, subject: &str) -> String {
    let encode = super::super::consent::encode;
    format!("mailto:{}?subject={}", to.map(encode).unwrap_or_default(), encode(subject))
}

/// The compose window of this device. On iOS without Mail set up, the share sheet instead.
struct Native;

impl Compose for Native {
    fn open(&self, mail: &Mail) -> Outcome {
        let Ok(json) = serde_json::to_vec(mail) else { return Outcome::Unavailable };
        // SAFETY: see the declaration. The bytes outlive the call.
        match unsafe { ns_mail_compose(json.as_ptr(), json.len() as isize) } {
            0 => Outcome::Cancelled,
            1 => Outcome::Done,
            #[cfg(target_os = "ios")]
            3 => match super::super::handoff::share(&[std::path::PathBuf::from(&mail.path)]) {
                Ok(true) => Outcome::Done,
                Ok(false) => Outcome::Cancelled,
                Err(_) => Outcome::Unavailable,
            },
            _ => Outcome::Unavailable,
        }
    }
}

#[tauri::command]
pub async fn report_email_dialog(shared: App<'_>, request: Email) -> Result<Dialog> {
    read(&shared, move |db| dialog(db, &request)).await
}

/// Opens the compose window with the report attached. The vault isn't held while it is open, so a lock
/// can close it.
#[tauri::command]
pub async fn report_email(shared: App<'_>, request: Email) -> Result<Outcome> {
    blocking(&shared, move |s, epoch| {
        let mail = {
            let vault = s.vault();
            prepare(vault.require_open()?, vault.root(), &request, today())?
        };
        if s.epoch.load(Ordering::SeqCst) != epoch {
            finish(&mail);
            return Err(AppError::Locked);
        }
        Ok(hand_off(&mail, &Native))
    })
    .await
}

/// Saves the PDF where the user chooses, then opens a new email without it. False when the user cancels the
/// save panel.
#[tauri::command]
pub async fn report_email_fallback(shared: App<'_>, request: Email) -> Result<bool> {
    blocking(&shared, move |s, epoch| {
        let link = {
            let vault = s.vault();
            let db = vault.require_open()?;
            mailto(recipient(db, &request)?.as_deref(), &subject(&request, today()))
        };
        let name = CString::new(request.report.file()).map_err(|_| AppError::Storage)?;
        let saved = export::save_as(s, epoch, &name, || {
            render(&doc(s.vault().require_open()?, &request)?).map(Into::into)
        })?;
        if saved {
            let link = CString::new(link).map_err(|_| AppError::Storage)?;
            // SAFETY: see the declaration. The text outlives the call.
            if !unsafe { ns_open_contact(link.as_ptr()) } {
                return Err(AppError::Storage);
            }
        }
        Ok(saved)
    })
    .await
}

#[cfg(test)]
mod tests;
