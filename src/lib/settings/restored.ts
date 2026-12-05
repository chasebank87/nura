import { plural } from "$lib/app/format";

/** A restore that finished taking in iCloud's copy (`sync_restored`). */
export type Restored = { batch: string; label: string; kept: number; restamped: number; undoable: boolean };

const leads: Record<string, string> = {
  "Restore a backup": "The backup is restored.",
  "Go back to a replaced vault": "The replaced vault is back.",
  "Go back to a copy from an update": "The copy from an update is back.",
};

/** What the message after a restore says, and whether it offers undo. */
export function restoredText(r: Restored): { text: string; undo: boolean } {
  const parts = [leads[r.label] ?? "The restore is done."];
  if (r.kept > 0) parts.push(`Kept ${plural(r.kept, "record")} added on your other devices since then.`);
  const undo = r.restamped > 0 && r.undoable;
  if (r.restamped > 0) {
    const went = `${plural(r.restamped, "record")} changed on your other devices went back to the restored version.`;
    parts.push(undo ? `${went} Undo brings back the newer version.` : went);
  }
  return { text: parts.join(" "), undo };
}
