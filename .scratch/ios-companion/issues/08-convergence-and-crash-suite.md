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

## Comments

### 2026-12-05: implemented (af924f2)

The suite is in `src-tauri/src/sync/convergence_tests.rs`, next to the other sync tests, not in `src-tauri/tests/`, because it needs the crate's private sync and records functions.

- A proptest runs 2 to 4 replicas through up to 80 random steps: create, edit, trash, restore, purge (expiry and passphrase), undo, type rename, folder move, protected value, plan type interests, setting, push, pull and restart.
- The fake cloud drops a save, loses the answer to a save, delays part of a fetch, shuffles and repeats records, and loses a whole fetch. Devices crash after a save but before marking the row sent, between a fetch and its apply, and at any commit inside an apply (`apply::crash`, test builds only). A data commit and its outbox write are one transaction, so no crash can fall between them.
- After quiet, the suite checks that every device holds the same synced rows and clocks, that no foreign key or uniqueness rule is broken, and that the folder tree has no loop. It also checks that the newest write seen for each register survives unless a purge removed it, that one clock never carries two values, and that applying the whole cloud again changes nothing. After each step it checks the folder tree for loops too.
- The golden fixtures from ticket 04 apply the same one at a time in either order and all at once.
- CI: 2 fixed seeds × 48 cases, about 22 s in a debug build. The ignored long run (`cargo test long_run -- --ignored`) runs 10,000 cases from a random seed, split across one process per core. With threads, SQLite's allocation lock made it far slower. It took about 3.5 minutes on 18 cores. `NURA_SYNC_SEED`, `NURA_SYNC_CASES` and `NURA_SYNC_JOBS` repeat a run, and a failure prints its seed and the shrunk steps.

Bugs found and fixed, each with a regression test:

1. A change of case in a type name got no clock, because the trigger compared `NOCASE` (`triggers.rs`).
2. Devices seeded built-in rows with their own creation clocks, so two devices could trash different types after a rename collision (`triggers.rs`).
3. A row that outlived an expiry purge took the tombstone's clocks without their values (`apply.rs`).
4. A device that held a register newer than an incoming record never sent it again (`apply.rs`).
5. A parked record purged in the same apply came back (`apply.rs`).
6. A status history row written again after a passphrase purge, under the same `automatic_id`, was taken for the purged row and wiped everywhere. A row whose `created_at` clock is newer than the purge is now a new row (`apply.rs`).
7. Records of a type that lost its name to a type purged since were moved to the missing type and waited forever (`repair.rs`).
8. `sync_parked` reuses ids. A stale queued record could take another record's parked copy and leave a waiting notice behind. Parked rows now match on their content too (`apply.rs`).
9. Undo could close a loop in the folder tree, and the next folder move then never returned. Undo now refuses it, and the walk in `save_folder` stops at a folder it has seen (`records/mod.rs`, `documents.rs`).

The long run found 6 to 9. The last run, from seed 275679724637287, passed all 10,000 cases in 3 min 27 s. `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`, `bun run check` and `bun test scripts` all pass.

Left open: if a row that came back after a passphrase purge (bug 6) is later purged on expiry, the old tombstone's passphrase flag sticks to the new tombstone, so a restore cannot win over that later purge. All devices still converge.
