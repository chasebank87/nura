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

## Comments

### 2026-12-04, build spike (agent)

Nura now builds for the iOS Simulator. `bunx tauri ios build --target aarch64-sim --debug` finishes with BUILD SUCCEEDED. The final binary defines all 31 `ns_*` functions, so the `@_cdecl` symbols do link through Xcode's final link. The Mac checks pass: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (517 pass, 3 ignored), `bun run check` and `bun test scripts` (89 pass). Clippy for `aarch64-apple-ios-sim` is clean too. Nothing has run on a simulator or a device yet. See "Pending" below.

What changed:

- `build.rs` branches on `CARGO_CFG_TARGET_OS`. macOS runs the same swiftc step, now on `swift/shared` and `swift/macos`. It compiles the same files into the same module as before. iOS skips swiftc. Any other target panics.
- `lib.rs`: `run()` has `#[cfg_attr(mobile, tauri::mobile_entry_point)]`. `cfg(desktop)` gates `window_frame`, the menu (`COMMANDS`, `build_menu`, `tell_page`, `set_menu`, `on_menu_event`), the `CloseRequested` arm and the menu test. `window_close` and `window_close_heard` stay on both platforms, because build.rs registers every `#[tauri::command]` regardless of cfg.
- iOS lock (`cfg(mobile)` `lock`) keeps the one webview. It hides the page with a fixed `eval`, locks the vault on a thread, then calls `location.replace('/')`. `TODO(ticket 13)` marks the native cover and the `willResignActive` cover.
- `pick_folder` and `set_parent` are desktop only. On iOS, the folder choice in `documents.rs` and in `cms/files.rs`, and `backup_choose_folder`, all return "cancelled". `restore_choose` drops `set_parent` on iOS and keeps the file picker.
- `Cargo.toml` has an iOS-only `flate2` with `rust_backend`. On macOS a desktop dependency (png through tauri-codegen) turns on flate2's backend. Nothing does on iOS, and `zip` failed to compile without it. The Mac dependency graph did not change. The lock file gains one line, the edge from nura to flate2.
- `tauri.conf.json`: `bundle.iOS` has `minimumSystemVersion` 17.0 and `bundleVersion` "4". Without `bundleVersion`, Tauri writes CFBundleVersion "0.1.0.4".
- `scripts/app.test.ts`, `privacy.rs` (`NETWORK_FILE`), the SAFETY comments that name Swift files, and `docs/cms-data.md` point at the new Swift paths.

Swift build decision: a local Swift package, `src-tauri/swift/Package.swift` (tools 5.10, so Swift 5 language mode as on the Mac, iOS 17 only, static library from `shared` and `ios`). `gen/apple/project.yml` adds it under `packages:` and as a target dependency. I chose this over compiling iOS Swift in build.rs for four reasons:

- Xcode compiles it with the right SDK and simulator or device triple.
- Xcode links the Swift runtime and autolinks the frameworks (UserNotifications, CoreText and the rest show up in the binary without being listed).
- The Mac path stays untouched.
- No second copy of the symbols ends up bundled inside `libapp.a`.

One snag: `tauri ios build` runs `cargo build --lib`, which also links the `cdylib` crate type. iOS never uses that dylib, and it can't see the package. On iOS, build.rs therefore reads every `@_cdecl("...")` name in `swift/shared` and `swift/ios` and passes `-Wl,-U,_<name>` to the cdylib link only. I first tried `-undefined dynamic_lookup`, which ld reports as deprecated on iOS. The Rust `staticlib` and the app link are unaffected. No framework had to go into `project.yml`.

Swift split:

- `shared/` holds CmsDownload, Reminders and ReportPdf. They compile for iOS unchanged, with the same symbol names. This differs from the plan to stub PDF, CMS download and reminders: the code is platform neutral and M5 wants it on iOS anyway. If iOS should not offer them yet, gate them in the page or in Rust.
- `macos/` holds Bridge (Touch ID and NSWorkspace session watch), Customers (NSPasteboard, NSSavePanel, NSWorkspace open), Scan and the two `*Test.swift` files.
- `ios/` has these files:
  - `Session.swift` makes `ns_watch_session` call back on `didEnterBackground` and `protectedDataWillBecomeUnavailable`.
  - `SecureEnclave.swift` makes `ns_se_available` return false and create and agree return "unavailable". Face ID needs `NSFaceIDUsageDescription` and its own enrollment.
  - `Customers.swift` makes the clipboard return false, makes lock a no-op and makes save return 0, which means cancelled. `ns_open_contact` uses `UIApplication.shared.open`.
  - `Scan.swift` stubs every call with null or empty results. `ns_scan_devices_state` returns the JSON for "idle, no scanners".

`tauri ios init` notes:

- It needs `pod` on PATH. Without it, it tries `gem install cocoapods`, which needs sudo, and fails. I put a no-op `pod` stand-in on PATH for the run, and the build never calls it. The generated `Podfile` is unused.
- The first run also reinstalled Homebrew's `libimobiledevice` and four dependencies on this Mac.
- Running init again keeps the edited `project.yml`. It does regenerate `project.pbxproj`, adding empty `Externals/arm64` and `x86_64` groups with random `TEMP_` ids once `Externals/` exists. The committed pbxproj comes from before the first build.
- `gen/apple/.gitignore` already ignores `build/`, `Externals/` and `xcuserdata/`.
- `tauri ios build` gives xcodebuild no `-derivedDataPath`, so DerivedData lands in `~/Library/Developer/Xcode/DerivedData/nura-*`.

### Measurements (Mac host, Apple M5 Max, 128 GB)

CommonCrypto SQLCipher opens an OpenSSL vault. I used two throwaway crates with rusqlite 0.43.0 and SQLCipher 4.20.0 community. One used `bundled-sqlcipher-vendored-openssl` (provider openssl), the other `bundled-sqlcipher` (provider commoncrypto, linking Security.framework, no OpenSSL symbols). The OpenSSL build wrote a WAL database the way `vault/db.rs` does: raw 32-byte `x'...'` key, `secure_delete`, `cipher_memory_security`, checkpoint, 2,000 rows. The CommonCrypto build opened it with the same key: rows 2000, `cipher_integrity_check` 0 problems, `quick_check` ok. A wrong key was refused. It then wrote a row, and the OpenSSL build read it back (2001 rows, `quick_check` ok). Both directions work, so dropping vendored OpenSSL looks safe for the file format. Still to do: repeat with a real vault on the device build.

Argon2id, argon2 0.5.3 as in `vault/crypto.rs` (`hash_password_into_with_memory`, release build, 3 runs each, peak RSS from `getrusage`). Current vault settings are 256 MiB, t=3, p=4.

| Memory | t | p | Time (ms) | Peak RSS |
|---|---|---|---|---|
| 256 MiB | 3 | 4 | 325, 304, 365 | 257 MiB |
| 256 MiB | 3 | 1 | 327, 307, 289 | 257 MiB |
| 256 MiB | 6 | 4 | 606, 613, 616 | 257 MiB |
| 1 GiB (max allowed) | 3 | 4 | 1660, 2466, 2702 | 1026 MiB |

The crate runs lanes on one thread, so p does not change the time. The iPhone 12 figure is pending a device.

Synthetic vault, created through `Vault::create` in a temporary ignored test that I have since removed:

- Empty vault: 39 tables, nonempty only `activity_type` 6, `plan_type` 4 and `setting` 2. 5 files, 479,970 bytes.
- After 500 customers, each with one policy: `customer` 500, `policy` 500, `status_history` 500, `change` 1500. 5 files, 2,388,626 bytes. That is about 3.8 KB per customer with one policy.

No real vault was measured (privacy rule). A realistic mix of activities, documents and events is still unmeasured.

### Pending

- Simulator launch, creating and unlocking a vault, and opening a Mac vault on the Simulator (and the reverse). The owner's device panel needs a tool that isn't installed, so I didn't launch or drive a simulator.
- Device build with development signing. No Apple Developer team is configured (`bundle.iOS.developmentTeam` or `APPLE_DEVELOPMENT_TEAM`).
- How Tauri insets the WKWebView. This needs a running app on a simulator or device.
- Which Command-key combinations reach `keydown` on an iPad with a hardware keyboard. This needs a running app and a keyboard.
- Argon2 time and peak memory on the oldest supported iPhone. This needs a device.
- `ns_watch_session` on iOS has never run. iOS lock is minimal until ticket 13.
