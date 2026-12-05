// The message after a restore with sync on (ticket 12).
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { restoredText } from "../src/lib/settings/restored";

const base = { batch: "b", label: "Restore a backup", kept: 0, restamped: 0, undoable: true };

test("a restore says what it kept and offers undo only when there is something to undo", () => {
  expect(restoredText(base)).toEqual({ text: "The backup is restored.", undo: false });
  expect(restoredText({ ...base, kept: 1, restamped: 2 })).toEqual({
    text: "The backup is restored. Kept 1 record added on your other devices since then. 2 records changed on your other devices went back to the restored version. Undo brings back the newer version.",
    undo: true,
  });
  expect(restoredText({ ...base, restamped: 1, undoable: false }).undo).toBe(false);
  expect(restoredText({ ...base, restamped: 1, undoable: false }).text).not.toContain("Undo");
});

test("every label Rust uses has its own words", () => {
  const rust = readFileSync(join(import.meta.dir, "../src-tauri/src/sync/restore.rs"), "utf8");
  const labels = [...rust.matchAll(/pub const (?:BACKUP|REPLACED|SNAPSHOT): &str = "([^"\n]+)";/g)].map((m) => m[1]);
  expect(labels.length).toBe(3);
  for (const label of labels) expect(restoredText({ ...base, label }).text).not.toBe("The restore is done.");
});
