use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Finds every `#[tauri::command]` function and its module path.
fn commands(dir: &Path, module: &str, out: &mut Vec<(String, String)>) {
    let mut entries: Vec<_> = fs::read_dir(dir).expect("read source").map(|e| e.unwrap().path()).collect();
    entries.sort();
    for path in entries {
        let stem = path.file_stem().unwrap().to_str().unwrap().to_owned();
        if path.is_dir() {
            commands(&path, &format!("{module}::{stem}"), out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let name = match stem.as_str() {
                "lib" | "main" | "mod" => module.to_owned(),
                other => format!("{module}::{other}"),
            };
            let source = fs::read_to_string(&path).unwrap();
            let mut lines = source.lines();
            while let Some(line) = lines.next() {
                if line.trim() != "#[tauri::command]" {
                    continue;
                }
                let signature = lines.find(|l| l.contains("fn ")).expect("function after command");
                let function = signature.split("fn ").nth(1).unwrap();
                let function: String =
                    function.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                out.push((name.clone(), function));
            }
        }
    }
}

/// Writes the handler list, and the capability file that grants exactly these commands.
/// The capability file is committed, so a new command always shows up in review.
fn register() -> &'static [&'static str] {
    println!("cargo:rerun-if-changed=src");
    let mut found = vec![];
    commands(Path::new("src"), "crate", &mut found);
    let paths: Vec<String> = found.iter().map(|(m, f)| format!("{m}::{f}")).collect();
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("handler.rs");
    fs::write(out, format!("tauri::generate_handler![{}]", paths.join(", "))).unwrap();
    // The same list by name, for the test that runs every command.
    let names: Vec<String> = found.iter().map(|(_, f)| format!("{f:?}")).collect();
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("commands.rs");
    fs::write(out, format!("&[{}]", names.join(", "))).unwrap();
    let mut grants: Vec<String> =
        found.iter().map(|(_, f)| format!("    \"allow-{}\"", f.replace('_', "-"))).collect();
    grants.sort();
    // The Ask Nura panel hears each answer as Rust streams it (`nura-ai`). Listening is all a page may do with
    // events: it can't emit one. `privacy.rs` allows these two and no other core or plugin permission.
    grants.extend([
        "    \"core:event:allow-listen\"".to_owned(),
        "    \"core:event:allow-unlisten\"".to_owned(),
    ]);
    let capability = format!(
        "{{\n  \"identifier\": \"default\",\n  \"description\": \"Written by build.rs. What app windows may do\",\n  \"windows\": [\"main-*\"],\n  \"permissions\": [\n{}\n  ]\n}}\n",
        grants.join(",\n")
    );
    let path = Path::new("capabilities/default.json");
    if fs::read_to_string(path).ok().as_deref() != Some(&capability) {
        fs::write(path, capability).unwrap();
    }
    let names: Vec<&'static str> = found.into_iter().map(|(_, f)| &*f.leak()).collect();
    names.leak()
}

fn run(command: &mut Command) -> String {
    let output = command.output().expect("run build tool");
    assert!(output.status.success(), "{command:?} failed:\n{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).expect("UTF-8 output").trim().to_owned()
}

fn build_swift() {
    println!("cargo:rerun-if-changed=swift");
    // `swift/ios` and `swift/Package.swift` are the iOS build, which Xcode compiles.
    let mut sources: Vec<_> = ["swift/shared", "swift/macos"]
        .into_iter()
        .flat_map(|dir| fs::read_dir(dir).expect("swift folder").map(|e| e.unwrap().path()))
        .filter(|path| path.extension().is_some_and(|e| e == "swift"))
        .collect();
    sources.sort();
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64",
        other => other,
    }
    .to_owned();
    let sdk = run(Command::new("xcrun").args(["--sdk", "macosx", "--show-sdk-path"]));
    run(Command::new("xcrun")
        .args(["swiftc", "-emit-library", "-static", "-parse-as-library", "-O"])
        .args(["-module-name", "NuraBridge", "-sdk", &sdk])
        .args(["-target", &format!("{arch}-apple-macosx14.0")])
        .arg("-o")
        .arg(out.join("libnurabridge.a"))
        .args(&sources));
    let swiftc = PathBuf::from(run(Command::new("xcrun").args(["--find", "swiftc"])));
    let runtime = swiftc.parent().unwrap().join("../lib/swift/macosx");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-search=native={}", runtime.display());
    println!("cargo:rustc-link-search=native={sdk}/usr/lib/swift");
    println!("cargo:rustc-link-lib=static=nurabridge");
    for framework in [
        "AppKit",
        "CloudKit",
        "CryptoKit",
        "Foundation",
        "ImageCaptureCore",
        "ImageIO",
        "LocalAuthentication",
        "PDFKit",
        "Security",
        "UserNotifications",
        "Vision",
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}

/// `cargo build --lib` also links the cdylib, which iOS never uses and which can't see the Swift
/// package. Its link may leave exactly the package's `@_cdecl` functions undefined.
fn ios_swift_symbols() {
    println!("cargo:rerun-if-changed=swift");
    for dir in ["swift/shared", "swift/ios"] {
        for path in fs::read_dir(dir).expect("swift folder").map(|e| e.unwrap().path()) {
            let source = fs::read_to_string(&path).unwrap();
            for name in source.split("@_cdecl(\"").skip(1).filter_map(|rest| rest.split('"').next()) {
                println!("cargo:rustc-cdylib-link-arg=-Wl,-U,_{name}");
            }
        }
    }
}

fn main() {
    match env::var("CARGO_CFG_TARGET_OS").unwrap().as_str() {
        "macos" => build_swift(),
        // Xcode builds the Swift package in `swift/` (shared and ios sources) and links it with
        // this crate's static library, so the `ns_*` symbols resolve in the app's final link.
        "ios" => ios_swift_symbols(),
        other => panic!("Nura supports macOS and iOS, not {other}"),
    }
    let commands = register();
    tauri_build::try_build(
        tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(commands)),
    )
    .expect("tauri build");
}
