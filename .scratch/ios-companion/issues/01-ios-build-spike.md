# iOS build spike: boot Nura on the Simulator and a device

Status: ready-for-human
Milestone: M0

## Goal

Prove that the existing Rust core, SQLCipher and the Swift bridges build and run as a Tauri iOS app, and collect the numbers the rest of the plan depends on.

## Scope

- Install rustup and the `aarch64-apple-ios` and `aarch64-apple-ios-sim` targets. Rust comes from Homebrew today and has no iOS targets.
- Make `build.rs` branch on `CARGO_CFG_TARGET_OS` instead of asserting macOS (`src-tauri/build.rs:108`). Keep the Mac path as it is.
- Add `#[cfg_attr(mobile, tauri::mobile_entry_point)]` to `run()` (`src-tauri/src/lib.rs:181`) and run `tauri ios init`.
- Gate desktop-only code with `cfg(desktop)`: the menu (`lib.rs:24, 103-135, 232-243`), `window_frame.rs`, `set_parent` and `pick_folder` calls.
- Split `src-tauri/swift/` into shared, macos and ios sources. Build the iOS Swift as a local Swift package referenced from `gen/apple`, keeping the `@_cdecl("ns_*")` names. Stub the Mac-only functions on iOS.
- Keep `bundled-sqlcipher-vendored-openssl` for now. Open a vault created on the Mac in the Simulator, and the reverse.
- Measurements, written into this ticket's Comments:
  - Argon2id at 256 MiB and the vault's current settings on the oldest iPhone available, with peak memory and time.
  - Row counts per table and file count and size for a real (or realistic) vault.
  - Whether CommonCrypto SQLCipher (`bundled-sqlcipher` without vendored OpenSSL) opens a vault written with OpenSSL.
  - How Tauri iOS insets the WKWebView, and which Command-key combinations reach `keydown` on an iPad with a keyboard.

## Acceptance criteria

- `tauri ios dev` launches Nura on an iOS 27.2 Simulator and shows vault Setup. Creating a vault and unlocking it works.
- A vault folder copied from the Mac opens on the Simulator with the right passphrase and shows its customers.
- A device build (development signing) launches and unlocks.
- `cargo test` and the Mac app build still pass unchanged.
- The four measurements are recorded with numbers.

## Notes

Files: `src-tauri/build.rs`, `src-tauri/src/lib.rs`, `src-tauri/src/window_frame.rs`, `src-tauri/src/records/documents.rs:649-651`, `src-tauri/src/records/cms/files.rs:714`, `src-tauri/src/vault/backup/commands.rs:67`, `src-tauri/swift/*`, `src-tauri/tauri.conf.json` (`bundle.iOS`), new `src-tauri/gen/apple/`, `src-tauri/Cargo.toml`.

Uncertain: whether `rustc-link-lib=framework=` lines reach Xcode's final link. If not, list frameworks in `gen/apple/project.yml`.
