import { asError, call, explain as explainRecord, type AppError, type Receipt } from "$lib/app/call";
import { bytes } from "$lib/app/format";
import { explain as explainVault } from "$lib/vault/api";

export type Prefs = {
  show_nura: boolean; celebrations: boolean; motion: boolean; cards: boolean;
  theme: "system" | "dusk" | "daylight"; idle_minutes: number;
  passphrase_confirmed: number | null; passphrase_due: boolean;
};

export type Schedule = "off" | "daily" | "weekly";
export type Backup = {
  id: string; at: number; kind: "manual" | "daily" | "weekly"; name: string; size: number; available: boolean;
  customers: number; policies: number; documents: number; records: number; missing_documents: number; damaged_documents: number; checked_at: number; damaged: boolean;
};
export type BackupStatus = {
  schedule: Schedule; folder: string | null; folder_available: boolean; last_verified: number | null;
  failure: { at: number; error: string; needed: number | null } | null;
  warning: "none" | "never" | "old" | "failed" | "damaged_documents"; running: boolean; backups: Backup[];
};
export type Progress = { running: boolean; done: number; total: number; pass: number };
export type Chosen = { name: string; created_at: number; size: number; same_vault: boolean };
export type Replaced = { id: string; at: number; delete_after: number; size: number };
export type Snapshot = { at: number; delete_after: number; size: number; replaced: boolean };
export type Usage = { records: number; documents: number; document_files: number; replaced: number; other: number; free: number };
export type TrashItem = { id: string; title: string; kind: string; main: number; others: number; at: number; days_left: number };
export type Restored = Receipt & { missing: { kind: string; removed: boolean; duplicate: boolean }[] };
export type Change = { at: number; label: string; action: "create" | "update" | "trash" | "restore"; fields: string; undone: number };

export const settings = {
  get: () => call<Prefs>("settings_get"),
  save: (patch: Partial<Prefs>) => call<Prefs>("settings_save", { patch }),
  confirmPassphrase: (passphrase: string) => call<void>("passphrase_confirm", { passphrase }),
  storage: () => call<Usage>("storage_usage"),
};

export const backups = {
  status: () => call<BackupStatus>("backup_status"),
  progress: () => call<Progress>("backup_progress"),
  schedule: (schedule: Schedule) => call<void>("backup_set_schedule", { schedule }),
  chooseFolder: () => call<boolean>("backup_choose_folder"),
  run: () => call<void>("backup_run"),
  check: (id: string) => call<boolean>("backup_check", { id }),
  choose: () => call<Chosen | null>("restore_choose"),
  chooseKnown: (id: string) => call<Chosen>("restore_choose_known", { id }),
  restore: (passphrase: string) => call<void>("restore_run", { passphrase }),
  replaced: () => call<Replaced[]>("replaced_list"),
  deleteReplaced: (id: string, passphrase: string) => call<void>("replaced_delete", { id, passphrase }),
  snapshots: () => call<Snapshot[]>("snapshot_list"),
  restoreSnapshot: (at: number, passphrase: string) => call<void>("snapshot_restore", { at, passphrase }),
  returnReplaced: (id: string, passphrase: string) => call<void>("replaced_return", { id, passphrase }),
};

export const trash = {
  list: () => call<TrashItem[]>("trash_list"),
  restore: (batch: string) => call<Restored>("trash_restore", { batch }),
  purge: (batches: string[], passphrase: string) => call<number>("trash_purge", { batches, passphrase }),
};

export type Transport = {
  available: boolean; on: boolean; last_sync: number | null; problem: string | null;
  waiting: number; too_large: number; damaged: number;
};
export type SyncStatus = {
  enabled: boolean; pending: number; transport: Transport;
  parked: { table: string; row_id: string; reason: "ahead" | "waiting"; ahead_ms: number; at: number }[];
  skew: { ahead_ms: number; at: number } | null;
};

export const sync = {
  status: () => call<SyncStatus>("sync_status"),
  turnOn: () => call<SyncStatus>("sync_turn_on"),
};

export const history = (table: string, id: string) => call<Change[]>("record_history", { table, id });

const kinds: Record<string, [string, string]> = {
  customer: ["customer", "customers"], policy: ["policy", "policies"], plan: ["plan", "plans"], event: ["event", "events"],
  document: ["document", "documents"], folder: ["folder", "folders"], task: ["task", "tasks"], activity: ["activity", "activities"],
  plan_type: ["plan type", "plan types"], activity_type: ["activity type", "activity types"],
  event_attendee: ["event attendee", "event attendees"], appointment_proof: ["proof of appointment", "proofs of appointment"],
};
export const kindName = (kind: string, n = 1) => (kinds[kind] ?? [kind.replaceAll("_", " "), kind.replaceAll("_", " ")])[n === 1 ? 0 : 1];

export { bytes };

export function ago(at: number): string {
  const days = Math.floor((Date.now() / 1000 - at) / 86_400);
  return days <= 0 ? "less than a day ago" : days === 1 ? "1 day ago" : `${days.toLocaleString()} days ago`;
}

/** Plain words for problems on settings pages. `about` is what was being read. */
export function say(raw: unknown, about: "vault" | "backup" = "vault"): string {
  const error = asError(raw) as AppError & { needed?: number };
  switch (error.code) {
    case "no_space":
      return error.needed ? `There isn't enough room. This needs ${bytes(error.needed)} free. Earlier backups are unchanged.` : "The disk is full. Earlier backups are unchanged.";
    case "folder_missing":
      return "That folder or drive isn't connected.";
    case "busy":
      return "Another backup or restore is running. Wait for it to finish.";
    case "damaged":
      if (about === "backup") return "This backup is damaged or isn't a Nura backup. Nothing was changed.";
      break;
    case "newer_version":
      if (about === "backup") return "A newer version of Nura made this backup. Update the app to use it. Nothing was changed.";
      break;
    case "wrong_passphrase":
    case "wait":
      if (error.wait_seconds) return `${explainVault(error)} You can try again in ${error.wait_seconds} ${error.wait_seconds === 1 ? "second" : "seconds"}.`;
      break;
  }
  const vault = ["wrong_passphrase", "wait", "damaged", "newer_version", "locked", "weak_passphrase"];
  return vault.includes(error.code) ? explainVault(error) : explainRecord(error);
}
