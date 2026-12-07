// No imports, so pages and tests can read it without the Tauri bridge.
/** The sales plan's playbooks (spec §7.5), in the order of the spec's table. */
export const PLAYBOOKS = [
  "new_lead_follow_up",
  "new_lead_permission",
  "soa_before_appointment",
  "turning_65",
  "stalled_prospect",
  "event_follow_up",
  "pending_application",
  "welcome",
  "new_client_30_days",
  "renewal_review",
  "retention_check_in",
  "lapse_follow_up",
  "birthday_card",
  "data_cleanup",
] as const;
