# Three-replica convergence and crash tests

Status: ready-for-human
Blocked by: 06, 07
Milestone: M1

## Goal

Show with generated tests that any set of devices reaches the same vault, and that crashes neither lose nor double-apply changes.

## Scope

- A proptest that drives three replicas with random commands (create, edit, trash, restore, purge, undo, type rename, folder move, protected value set) and a fake cloud that drops, duplicates, reorders and delays records.
- After each run, all replicas sync to quiet and are compared table by table, ignoring device-only tables and `version`.
- Crash tests: kill between data commit and outbox write; between outbox write and send acknowledgement; in the middle of an inbox apply.
- Golden fixture test from ticket 04 runs here too.

## Acceptance criteria

- 10,000 proptest cases pass in CI with a fixed seed set, and a nightly run with random seeds.
- Every crash point recovers with no lost change and no change applied twice.
- A failing case shrinks to a readable command list.

## Notes

Files: new `src-tauri/tests/sync_convergence.rs`, `src-tauri/src/sync/fake_cloud.rs`, `src-tauri/Cargo.toml` (`proptest` dev-dependency).

This completes M1. Nothing yet talks to iCloud.
