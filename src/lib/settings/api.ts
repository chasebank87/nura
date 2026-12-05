import { asError, call, explain as explainRecord, type AppError, type Receipt } from "$lib/app/call";
import { bytes } from "$lib/app/format";
import { explain as explainVault } from "$lib/vault/api";
import type { Restored as Restored_ } from "./restored";

export type Prefs = {
  show_nura: boolean; celebrations: boolean; motion: boolean; cards: boolean;
  theme: "system" | "dusk" | "daylight"; idle_minutes: number; lock_grace: number;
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
  waiting: number; too_large: number; damaged: number; files_up: number; files_down: number; damaged_files: number;
  /** A restore is taking in iCloud's copy, and nothing goes out until it has. */
  restoring: boolean;
};
export type SyncStatus = {
  enabled: boolean; pending: number; transport: Transport;
  parked: { table: string; row_id: string; reason: "ahead" | "waiting"; ahead_ms: number; at: number }[];
  skew: { ahead_ms: number; at: number } | null;
};

export type Device = { id: string; name: string; platform: "mac" | "ios" | string; added: number; this: boolean };
export type Hello = { name: string; platform: string };
export type Offer = { text: string; qr: { size: number; path: string }; expires_at: number };
export type OfferStage =
  | { stage: "waiting" }
  | { stage: "confirm"; device: Hello }
  | { stage: "sent"; device: Hello }
  | { stage: "done"; device: Hello };
export type Join = { code: string; expires_at: number };

export const sync = {
  status: () => call<SyncStatus>("sync_status"),
  turnOn: () => call<SyncStatus>("sync_turn_on"),
  restored: () => call<Restored_ | null>("sync_restored"),
  devices: () => call<Device[]>("sync_devices"),
  removeDevice: (id: string) => call<Device[]>("sync_device_remove", { id }),
  pairAvailable: () => call<boolean>("sync_pair_available"),
  offer: () => call<Offer>("sync_pair_offer"),
  offerPoll: () => call<OfferStage>("sync_pair_offer_poll"),
  offerConfirm: (code: string) => call<OfferStage>("sync_pair_offer_confirm", { code }),
  cancel: () => call<void>("sync_pair_cancel"),
  /** Opens the camera to read a pairing code (iOS). */
  scan: () => call<Scanned>("sync_pair_scan"),
  join: (text: string) => call<Join>("sync_pair_join", { text }),
  joinPoll: () => call<boolean>("sync_pair_join_poll"),
  joinFinish: (passphrase: string) => call<void>("sync_pair_join_finish", { passphrase }),
};

/** Plain words for pairing problems. */
/** What the camera read for joining. */
export type Scanned = { kind: "found"; text: string } | { kind: "cancelled" | "no_camera" | "denied" };

/** Words for a scan that read no code. Empty when the user cancelled. */
export function sayScan(scanned: Scanned): string {
  switch (scanned.kind) {
    case "no_camera":
      return "This device has no camera Nura can use. Paste the pairing code instead.";
    case "denied":
      return "Nura isn't allowed to use the camera. Allow it in the Settings app under Nura, or paste the pairing code instead.";
    default:
      return "";
  }
}

export function sayPairing(raw: unknown): string {
  const error = asError(raw) as AppError & { problem?: string };
  switch (error.code) {
    case "pair_expired":
      return "This pairing code expired. Codes work for 5 minutes. Make a new one on the other device.";
    case "pair_used":
      return "This pairing code was already used. Make a new one on the other device.";
    case "pair_wrong_code":
      return "That code doesn't match the one on the new device. Nothing was shared. Start again with a new pairing code.";
    case "pair_refused":
      return "The other device stopped the pairing. Nothing was shared. Start again with a new pairing code.";
    case "pair_invalid":
      return "That isn't a Nura pairing code. Copy the whole code from the other device.";
    case "already_exists":
      return "This device already has a vault.";
    case "cloud":
      if (error.problem === "offline") return "iCloud can't be reached. Check the connection and try again.";
      if (error.problem === "no_account") return "Sign in to iCloud with the same Apple Account on both devices.";
      if (error.problem === "off") return "Turn on sync first.";
      if (error.problem === "setup") return "This copy of Nura isn't set up for iCloud.";
      return "iCloud didn't answer. Try again in a moment.";
    case "not_found":
      return "This pairing ended. Start again with a new pairing code.";
  }
  return say(raw);
}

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
