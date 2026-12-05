import { invoke } from "@tauri-apps/api/core";
import { toast } from "svelte-sonner";
import { taken } from "./taken";
import { Undos } from "./undos";

export type Receipt = { batch: string; id: string | null };
export type AppError = { code: string; field?: string; reason?: string; count?: number; kind?: string; wait_seconds?: number };
export type Row = Record<string, string | number | null>;

/** Calls a Rust command. Rejects with an AppError. */
export const call = <T>(command: string, args: Record<string, unknown> = {}) => invoke<T>(command, args);

export function asError(error: unknown): AppError {
  return typeof error === "object" && error !== null && "code" in error ? (error as AppError) : { code: "unknown" };
}

const reasons: Record<string, string> = {
  required: "This is required.",
  too_long: "This is too long.",
  format: "This doesn't look right. Check it and try again.",
  future: "This can't be in the future.",
  negative: "This can't be less than zero.",
  order: "This comes before the date or time it should follow.",
  not_allowed: "That choice isn't available.",
};

export function explain(error: AppError): string {
  switch (error.code) {
    case "invalid":
      return reasons[error.reason ?? ""] ?? "Check this value.";
    case "not_found":
      return "This record no longer exists.";
    case "conflict":
      return "This changed somewhere else, or it would duplicate another record. Nothing was overwritten.";
    case "in_use":
      return `${error.count ?? "Other"} other ${error.count === 1 ? "record depends" : "records depend"} on this.`;
    case "parent_in_trash":
      return "Restore the record this belongs to first. It is in Trash too.";
    case "duplicate":
      return taken(error.kind);
    case "busy":
      return "A backup or restore is running. Wait for it to finish.";
    case "partial_left":
      return "The file wasn't saved, and an unfinished copy couldn't be removed. The copy is not encrypted. It is hidden in that folder and its name ends in .partial. Nura tries to remove it again at the next unlock.";
    case "locked":
      return "The vault is locked.";
    case "not_downloaded":
      return "This file is in iCloud and isn't downloaded to this device yet.";
    default:
      return "Something went wrong and nothing was changed.";
  }
}

/** Tells other views on screen that records changed. */
export const changed = new EventTarget();
const announce = () => changed.dispatchEvent(new Event("change"));
// Rust sends this after it applied changes from another device, so views refresh as after a local change.
if (typeof document !== "undefined") document.addEventListener("nura-sync", announce);

/** Everything that can be undone until the app locks. */
export const undos = new Undos((batch) => call("record_undo", { batch }));

export async function undo(batch: string): Promise<void> {
  const label = undos.list().find((c) => c.batch === batch)?.label;
  try {
    if (!(await undos.undo(batch))) return;
    announce();
    toast.success(label ? `Undone: ${label}` : "Undone");
  } catch (raw) {
    const error = asError(raw);
    toast.error(error.code === "conflict" ? `${label ? `"${label}" can't be undone yet. ` : ""}The record changed again after this. Undo the later change first.` : explain(error));
  }
}

/** Undoes the newest change that still can be. */
export async function undoLast(): Promise<void> {
  const last = undos.last();
  if (last) await undo(last.batch);
  else toast.info("There is nothing to undo since you unlocked.");
}

/** Says that a change was made, and offers to undo it here and later. */
/** `label` names the change in the list of changes, when the message alone would not. */
export function offerUndo(receipt: Receipt, done: string, label = done) {
  undos.add({ batch: receipt.batch, label });
  toast.success(done, { duration: 10_000, action: { label: "Undo", onClick: () => void undo(receipt.batch) } });
}

/** Runs a change, then offers undo. Returns null and shows the problem when it fails. */
export async function act(work: () => Promise<Receipt>, done: string, label = done): Promise<Receipt | null> {
  try {
    const receipt = await work();
    announce();
    offerUndo(receipt, done, label);
    return receipt;
  } catch (error) {
    toast.error(explain(asError(error)));
    return null;
  }
}
