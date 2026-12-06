//! The Settings page's values, on a synthetic vault. Every answer text is invented.

use serde_json::json;

use super::*;
use crate::{
    ai::{
        agent::tests::{Play, Scripted},
        transport::Catalog,
    },
    vault::db::memory,
};

fn answer(text: &str) -> Answer {
    Answer { by: Answered::Counsel, text: text.into(), on: "2026-12-01".into() }
}

fn whole() -> Record {
    Record {
        q1: answer("Counsel confirmed."),
        q2: answer("Counsel confirmed."),
        q10: answer("Counsel confirmed."),
    }
}

#[test]
fn the_release_config_stays_restricted_without_a_recorded_answer_to_q1_q2_and_q10() {
    let db = memory();
    let prefs = read_prefs(&db).unwrap();
    assert_eq!((prefs.release, prefs.record), (Release::Restricted, None));

    // No record at all.
    assert!(set_release(&db, Release::Full, None).is_err());
    // A record with one empty answer, or a bad date.
    let mut partial = whole();
    partial.q10.text = "  ".into();
    assert!(set_release(&db, Release::Full, Some(partial)).is_err());
    let mut undated = whole();
    undated.q2.on = "soon".into();
    assert!(set_release(&db, Release::Full, Some(undated)).is_err());
    assert!(Config::read(&db).unwrap().restricted);
    assert_eq!(settings::get(&db, RELEASE_CONFIG).unwrap(), None, "nothing was written");
    // A record that leaves a question out doesn't parse at all.
    let missing = json!({ "q1": { "by": "counsel", "text": "Yes", "on": "2026-12-01" } });
    assert!(serde_json::from_value::<Record>(missing).is_err());

    // The owner's written acceptance counts as an answer.
    let mut accepted = whole();
    accepted.q2 =
        Answer { by: Answered::OwnerAccepts, text: "I accept the risk.".into(), on: "2026-12-02".into() };
    set_release(&db, Release::Full, Some(accepted.clone())).unwrap();
    assert!(!Config::read(&db).unwrap().restricted);
    assert_eq!(read_prefs(&db).unwrap().record, Some(accepted));

    // Back to restricted keeps the record, and full again needs no new one.
    set_release(&db, Release::Restricted, None).unwrap();
    assert!(Config::read(&db).unwrap().restricted);
    set_release(&db, Release::Full, None).unwrap();
    assert!(!Config::read(&db).unwrap().restricted);
}

#[test]
fn the_record_syncs_with_the_config_it_unlocks() {
    let setting = crate::sync::classes::table("setting").unwrap();
    assert!(setting.syncs_key(RELEASE_RECORD) && setting.syncs_key(RELEASE_CONFIG));
    assert!(!setting.syncs_key(MODEL) && !setting.syncs_key(CHECKLIST));
}

#[test]
fn commission_figures_write_the_synced_setting_the_tools_read() {
    let db = memory();
    assert!(read_prefs(&db).unwrap().commission, "on by default (R3)");
    set_commission(&db, false).unwrap();
    assert_eq!(settings::get(&db, COMMISSION).unwrap().as_deref(), Some("0"));
    assert!(!Config::read(&db).unwrap().commission);
    set_commission(&db, true).unwrap();
    assert!(Config::read(&db).unwrap().commission);
    assert!(crate::sync::classes::table("setting").unwrap().syncs_key(COMMISSION));
}

#[test]
fn the_first_device_to_turn_the_assistant_on_narrates_until_another_is_picked() {
    let db = memory();
    assert_eq!(read_prefs(&db).unwrap().narrator, None);
    // `ai::turn(db, true)` claims it. Turning off would cancel other tests' turns, so this calls the claim.
    claim_narrator(&db).unwrap();
    let me = ai_sent::device(&db).unwrap();
    assert_eq!(read_prefs(&db).unwrap().narrator.as_deref(), Some(me.as_str()));
    set_narrator(&db, "00000000000000ab").unwrap();
    claim_narrator(&db).unwrap();
    assert_eq!(read_prefs(&db).unwrap().narrator.as_deref(), Some("00000000000000ab"), "a pick stays");
    assert!(set_narrator(&db, "Chase's phone").is_err());
}

#[test]
fn the_checklist_keeps_only_the_four_account_checks() {
    let db = memory();
    set_checklist(&db, &["training_off".into(), "zdr_only".into()]).unwrap();
    assert_eq!(read_prefs(&db).unwrap().checklist, ["zdr_only", "training_off"]);
    assert!(set_checklist(&db, &["something_else".into()]).is_err());
    set_checklist(&db, &[]).unwrap();
    assert!(read_prefs(&db).unwrap().checklist.is_empty());
}

#[test]
fn the_model_defaults_and_takes_only_a_slug() {
    let db = memory();
    assert_eq!(model(&db).unwrap(), DEFAULT_MODEL);
    set_model(&db, "deepseek/deepseek-v4.1-flash").unwrap();
    assert_eq!(model(&db).unwrap(), "deepseek/deepseek-v4.1-flash");
    assert!(set_model(&db, "Claude Haiku").is_err());
    assert!(set_model(&db, "").is_err());
}

#[test]
fn retention_takes_the_four_choices() {
    let db = memory();
    assert_eq!(read_prefs(&db).unwrap().retention, "90");
    set_retention(&db, "never").unwrap();
    assert_eq!(read_prefs(&db).unwrap().retention, "never");
    assert!(set_retention(&db, "7").is_err());
}

#[test]
fn the_model_list_keeps_models_with_an_endpoint_that_is_not_safety_retention() {
    let models = json!({ "data": [
        { "id": "anthropic/claude-haiku-5.5", "name": "Claude Haiku 5.5", "pricing": { "prompt": "0.0000001", "completion": "0.0000005" }, "supported_parameters": ["tools", "structured_outputs"] },
        { "id": "google/gemini-flash", "name": "Gemini Flash", "pricing": { "prompt": "0.0000001", "completion": "0.0000004" }, "supported_parameters": ["tools", "structured_outputs"] },
        { "id": "synthetic/no-tools", "name": "No tools", "pricing": { "prompt": "0", "completion": "0" }, "supported_parameters": ["structured_outputs"] },
        { "id": "synthetic/no-zdr", "name": "No ZDR", "pricing": { "prompt": "0", "completion": "0" }, "supported_parameters": ["tools", "structured_outputs"] }
    ]});
    let zdr = json!({ "data": [
        { "model_id": "anthropic/claude-haiku-5.5", "tag": "amazon-bedrock", "safety_retention": false, "supported_parameters": ["tools", "structured_outputs"] },
        { "model_id": "google/gemini-flash", "tag": "google-vertex", "safety_retention": true, "supported_parameters": ["tools", "structured_outputs"] },
        { "model_id": "synthetic/no-tools", "tag": "x", "safety_retention": false, "supported_parameters": ["structured_outputs"] }
    ]});
    let t = Scripted::new([Play::Body(models), Play::Body(zdr)]);
    let found = super::models(&Catalog::new(), t.as_ref(), 1_796_500_000).unwrap();
    let ids: Vec<&str> = found.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["anthropic/claude-haiku-5.5"], "Gemini is Safety Retention only");
    assert!(!found.stale);
    assert!((found.models[0].input - 0.1).abs() < 1e-9 && (found.models[0].output - 0.5).abs() < 1e-9);
}

#[test]
fn the_model_list_asks_openrouter_nothing_while_the_assistant_is_off() {
    use crate::ai::transport::fake::Fake;
    let fake = Fake::new([]);
    assert_eq!(offered(false, &Catalog::new(), &fake, 1_796_500_000), None);
    assert!(fake.sent().is_empty(), "off means no request (R8)");
}
