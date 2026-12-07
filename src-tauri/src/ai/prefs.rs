//! The assistant's Settings page (spec §10.6): the model, the OpenRouter account checklist, the narrator
//! device, commission figures, conversation retention and the release config.
//!
//! The model and the checklist stay on this device, like the switch. The narrator, commission, retention
//! and release config are one value for the whole vault, so every device agrees on what reaches
//! OpenRouter. The release config switches to `full` only once the user has recorded how counsel's
//! questions Q1, Q2 and Q10 were answered (spec §13).

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::{
    egress::COMMISSION,
    insights,
    outbound::MODEL as DEFAULT_MODEL,
    tools::{Config, RELEASE_CONFIG},
    transport::{self, Catalog, Failure, Transport},
};
use crate::{
    app::{App, read, write},
    error::{Reason, Result, invalid},
    records::{ai_sent, assistant, settings},
};

/// The model the user picked. It stays on this device.
pub const MODEL: &str = "ai.model";
/// The OpenRouter account settings the user ticked (§6.2). They stay on this device, which has its own key.
pub const CHECKLIST: &str = "ai.checklist";
/// The device that sends the weekly narration. Synced.
pub const NARRATOR: &str = "ai.narrator_device";
/// How Q1, Q2 and Q10 were answered. Synced with the release config it unlocks.
pub const RELEASE_RECORD: &str = "ai.release_record";

/// The account settings of §6.2, in order.
pub const CHECKS: [&str; 4] = ["zdr_only", "logging_off", "inputs_off", "training_off"];

/// The longest answer text kept for one question.
const ANSWER_MAX: usize = 2000;

/// Who answered a counsel question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answered {
    /// Counsel confirmed the release is not individually identifiable.
    Counsel,
    /// The owner accepted the risk in writing.
    OwnerAccepts,
}

/// How one question was answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    pub by: Answered,
    /// The answer, or the owner's written acceptance, in the user's words.
    pub text: String,
    /// `YYYY-MM-DD`.
    pub on: String,
}

/// How Q1, Q2 and Q10 were answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub q1: Answer,
    pub q2: Answer,
    pub q10: Answer,
}

impl Record {
    fn checked(&self) -> Result<()> {
        for answer in [&self.q1, &self.q2, &self.q10] {
            let text = answer.text.trim();
            if text.is_empty() {
                return invalid("record", Reason::Required);
            }
            if text.chars().count() > ANSWER_MAX {
                return invalid("record", Reason::TooLong);
            }
            if chrono::NaiveDate::parse_from_str(&answer.on, "%Y-%m-%d").is_err() {
                return invalid("record", Reason::Format);
            }
        }
        Ok(())
    }
}

/// The two release configs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Release {
    Restricted,
    Full,
}

/// Everything the Settings page shows that Rust keeps.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Prefs {
    pub enabled: bool,
    pub model: String,
    pub default_model: &'static str,
    /// The checks the user ticked, from `CHECKS`.
    pub checklist: Vec<String>,
    pub narrator: Option<String>,
    pub this_device: String,
    pub insights: bool,
    pub commission: bool,
    pub release: Release,
    pub record: Option<Record>,
    /// `30`, `90`, `365` or `never`.
    pub retention: String,
}

/// The model the next chat asks for first.
pub fn model(db: &Connection) -> Result<String> {
    Ok(settings::get(db, MODEL)?.filter(|m| slug(m)).unwrap_or_else(|| DEFAULT_MODEL.to_owned()))
}

/// A model id as OpenRouter writes it: lower-case letters, digits and `-_./:`.
fn slug(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 120
        && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_./:".contains(&b))
}

pub fn record(db: &Connection) -> Result<Option<Record>> {
    Ok(settings::get(db, RELEASE_RECORD)?.and_then(|text| serde_json::from_str(&text).ok()))
}

pub fn read_prefs(db: &Connection) -> Result<Prefs> {
    let config = Config::read(db)?;
    let checklist = settings::get(db, CHECKLIST)?
        .map(|text| text.split(',').filter(|c| CHECKS.contains(c)).map(str::to_owned).collect())
        .unwrap_or_default();
    let retention = match assistant::retention_days(db)? {
        Some(days) => days.to_string(),
        None => "never".to_owned(),
    };
    Ok(Prefs {
        enabled: super::enabled(db)?,
        model: model(db)?,
        default_model: DEFAULT_MODEL,
        checklist,
        narrator: settings::get(db, NARRATOR)?.filter(|d| device_id(d)),
        this_device: ai_sent::device(db)?,
        insights: insights::on(db)?,
        commission: config.commission,
        release: if config.restricted { Release::Restricted } else { Release::Full },
        record: record(db)?,
        retention,
    })
}

pub fn set_model(db: &Connection, id: &str) -> Result<()> {
    if !slug(id) {
        return invalid("model", Reason::Format);
    }
    settings::set(db, MODEL, id)
}

pub fn set_checklist(db: &Connection, ticked: &[String]) -> Result<()> {
    if ticked.iter().any(|c| !CHECKS.contains(&c.as_str())) {
        return invalid("checklist", Reason::NotAllowed);
    }
    let kept: Vec<&str> = CHECKS.iter().copied().filter(|c| ticked.iter().any(|t| t == c)).collect();
    settings::set(db, CHECKLIST, &kept.join(","))
}

/// A device id as the keyring and `ai_egress` write it: 16 lower-case hex digits.
fn device_id(text: &str) -> bool {
    text.len() == 16 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Picks the device that narrates the weekly digest. Any device can.
pub fn set_narrator(db: &Connection, device: &str) -> Result<()> {
    if !device_id(device) {
        return invalid("device", Reason::Format);
    }
    settings::set(db, NARRATOR, device)
}

/// The first device to turn the assistant on narrates, until the user picks another.
pub fn claim_narrator(db: &Connection) -> Result<()> {
    if settings::get(db, NARRATOR)?.is_none_or(|d| !device_id(&d)) {
        settings::set(db, NARRATOR, &ai_sent::device(db)?)?;
    }
    Ok(())
}

/// "Include my commission figures" (R3). Synced, so every device sends the same.
pub fn set_commission(db: &Connection, on: bool) -> Result<()> {
    settings::set(db, COMMISSION, if on { "1" } else { "0" })
}

pub fn set_retention(db: &Connection, keep: &str) -> Result<()> {
    if !["30", "90", "365", "never"].contains(&keep) {
        return invalid("retention", Reason::NotAllowed);
    }
    settings::set(db, assistant::RETENTION, keep)
}

/// Switches the release config. `full` needs a whole record of how Q1, Q2 and Q10 were answered, given
/// now or kept from before; without one nothing changes. `restricted` is always allowed and keeps the
/// record.
pub fn set_release(db: &Connection, to: Release, given: Option<Record>) -> Result<()> {
    if to == Release::Restricted {
        return settings::set(db, RELEASE_CONFIG, "restricted");
    }
    let Some(found) = given.or(record(db)?) else { return invalid("record", Reason::Required) };
    found.checked()?;
    let text = serde_json::to_string(&found).map_err(|_| crate::error::AppError::Storage)?;
    settings::set(db, RELEASE_RECORD, &text)?;
    settings::set(db, RELEASE_CONFIG, "full")
}

/// A model Settings offers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Choice {
    pub id: String,
    pub name: String,
    /// US dollars per million tokens.
    pub input: f64,
    pub output: f64,
}

/// What the model list shows: the choices, and whether they are from an old copy.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Choices {
    pub models: Vec<Choice>,
    pub stale: bool,
}

/// The models from `GET /api/v1/models?supported_parameters=tools,structured_outputs&zdr=true` that have
/// at least one zero-retention endpoint that isn't Safety Retention and takes tools and structured
/// outputs. The ZDR list must be fresh: an old one can't say which endpoints qualify today.
pub fn models(catalog: &Catalog, t: &dyn Transport, now: u64) -> std::result::Result<Choices, Failure> {
    let listed = catalog.models(t, now)?;
    let endpoints = catalog.zdr(t, now).map_err(|e| match e {
        transport::NoZdr::Stale(f) | transport::NoZdr::Unfetched(f) => f,
    })?;
    let models = listed
        .list
        .into_iter()
        .filter(|m| m.tools && m.structured)
        .filter(|m| {
            endpoints.iter().any(|e| e.model == m.id && !e.safety_retention && e.tools && e.structured)
        })
        .map(|m| Choice {
            id: m.id,
            name: m.name,
            input: m.prompt * 1_000_000.0,
            output: m.completion * 1_000_000.0,
        })
        .collect();
    Ok(Choices { models, stale: listed.stale.is_some() })
}

// MARK: commands

#[tauri::command]
pub async fn ai_prefs_get(shared: App<'_>) -> Result<Prefs> {
    read(&shared, read_prefs).await
}

#[tauri::command]
pub async fn ai_model_set(shared: App<'_>, id: String) -> Result<Prefs> {
    write(&shared, move |db| {
        set_model(db, &id)?;
        read_prefs(db)
    })
    .await
}

#[tauri::command]
pub async fn ai_checklist_set(shared: App<'_>, ticked: Vec<String>) -> Result<Prefs> {
    write(&shared, move |db| {
        set_checklist(db, &ticked)?;
        read_prefs(db)
    })
    .await
}

#[tauri::command]
pub async fn ai_narrator_set(shared: App<'_>, device: String) -> Result<Prefs> {
    write(&shared, move |db| {
        set_narrator(db, &device)?;
        read_prefs(db)
    })
    .await
}

#[tauri::command]
pub async fn ai_commission_set(shared: App<'_>, on: bool) -> Result<Prefs> {
    write(&shared, move |db| {
        set_commission(db, on)?;
        read_prefs(db)
    })
    .await
}

#[tauri::command]
pub async fn ai_retention_set(shared: App<'_>, keep: String) -> Result<Prefs> {
    write(&shared, move |db| {
        set_retention(db, &keep)?;
        read_prefs(db)
    })
    .await
}

#[tauri::command]
pub async fn ai_release_set(shared: App<'_>, to: Release, record: Option<Record>) -> Result<Prefs> {
    write(&shared, move |db| {
        set_release(db, to, record)?;
        read_prefs(db)
    })
    .await
}

/// The model list Settings shows, or `None` when OpenRouter can't give it. While the assistant is off on
/// this device (`on` false) it asks OpenRouter nothing (R8).
pub fn offered(on: bool, catalog: &Catalog, t: &dyn Transport, now: u64) -> Option<Choices> {
    if !on {
        return None;
    }
    models(catalog, t, now).ok()
}

/// The model list, from OpenRouter or the copy in memory. It needs no key. The vault is read only for the
/// switch, and isn't held while OpenRouter answers.
#[tauri::command]
pub async fn ai_models(shared: App<'_>) -> Result<Option<Choices>> {
    let on = read(&shared, super::enabled).await?;
    let found = tauri::async_runtime::spawn_blocking(move || {
        offered(on, &transport::CATALOG, &transport::OpenRouter, crate::vault::attempts::now())
    })
    .await
    .map_err(|_| crate::error::AppError::Storage)?;
    Ok(found)
}

#[cfg(test)]
mod tests;
