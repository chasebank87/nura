//! Checks on the source itself, for promises that no single function can prove.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::Command,
};

fn sources(dir: &Path, out: &mut Vec<(String, String)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path
            .extension()
            .is_some_and(|e| ["rs", "ts", "js", "svelte", "css", "html", "swift"].iter().any(|x| e == *x))
            // This file holds the words themselves, and only tests contain it.
            && !path.ends_with("privacy.rs")
        {
            out.push((path.display().to_string(), fs::read_to_string(&path).unwrap()));
        }
    }
}

fn all() -> Vec<(String, String)> {
    let mut out = vec![];
    sources(Path::new("src"), &mut out);
    sources(Path::new("swift"), &mut out);
    sources(Path::new("../src"), &mut out);
    out
}

#[test]
fn nothing_is_logged() {
    for (path, text) in all() {
        for word in ["println!(", "eprintln!(", "dbg!(", " log::", "tracing::", "console."] {
            assert!(!text.contains(word), "{path} uses {word}");
        }
    }
}

/// The one file that may make network requests: the opt-in download of public CMS plan files.
const NETWORK_FILE: &str = "swift/shared/CmsDownload.swift";
/// The one file that may talk to iCloud: the opt-in sync, which only moves sealed bytes.
const CLOUD_FILE: &str = "swift/shared/Sync.swift";
/// The one host it may name.
const CMS_HOST: &str = "www.cms.gov";

const NETWORK_WORDS: &[&str] = &[
    "std::net",
    "net::Tcp",
    "TcpStream",
    "TcpListener",
    "UdpSocket",
    "reqwest",
    "ureq",
    "hyper::",
    "rustls",
    "native_tls",
    "curl",
    "libc::socket",
    "libc::connect",
    "fetch(",
    "XMLHttpRequest",
    "WebSocket",
    "WebTransport",
    "EventSource",
    "RTCPeerConnection",
    "sendBeacon",
    "importScripts",
    "URLSession",
    "NSURLConnection",
    "CFNetwork",
    "CFStream",
    "NWConnection",
    "import Network",
    "contentsOf: URL(string",
];

/// Words for reaching iCloud. Only `CLOUD_FILE` may use them.
const CLOUD_WORDS: &[&str] = &[
    "import CloudKit",
    "CKContainer",
    "CKSyncEngine",
    "CKDatabase",
    "CKRecord",
    "CKAsset",
    "CKModify",
    "CKFetch",
    "CKQuery",
    "CKSubscription",
    "CKShare",
    "CloudDatabase",
    "NSUbiquitous",
    "ubiquityIdentityToken",
    "registerForRemoteNotifications",
];

/// Each network word in a file other than the allowed one, and each iCloud word outside the sync file.
/// The sync file may use no other network word.
fn connections(files: &[(String, String)]) -> Vec<(String, &'static str)> {
    let mut out = vec![];
    for (path, text) in files.iter().filter(|(path, _)| path != NETWORK_FILE) {
        out.extend(NETWORK_WORDS.iter().filter(|w| text.contains(**w)).map(|w| (path.clone(), *w)));
    }
    for (path, text) in files.iter().filter(|(path, _)| path != CLOUD_FILE) {
        out.extend(CLOUD_WORDS.iter().filter(|w| text.contains(**w)).map(|w| (path.clone(), *w)));
    }
    out
}

/// The host names a text contains: words with a dot that end in a common top-level domain.
fn hosts(text: &str) -> BTreeSet<String> {
    const ENDINGS: &[&str] =
        &["gov", "com", "org", "net", "io", "dev", "app", "edu", "info", "ai", "co", "us", "me", "cloud"];
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-'))
        .map(|w| w.trim_matches('.').to_ascii_lowercase())
        .filter(|w| w.contains('.') && w.rsplit('.').next().is_some_and(|end| ENDINGS.contains(&end)))
        .collect()
}

#[test]
fn nothing_connects_but_the_cms_download_and_sync() {
    let all = all();
    assert_eq!(connections(&all), []);
    let (_, download) =
        all.iter().find(|(path, _)| path == NETWORK_FILE).expect("the download file is checked");
    assert!(download.contains("URLSession"), "the check reads the right file");
    assert_eq!(hosts(download), BTreeSet::from([CMS_HOST.to_owned()]));
    let (_, sync) = all.iter().find(|(path, _)| path == CLOUD_FILE).expect("the sync file is checked");
    assert!(sync.contains("CKSyncEngine"), "the check reads the right file");
    assert_eq!(hosts(sync), BTreeSet::new(), "sync names no host; CloudKit picks its own");
}

/// The Rust file that decides what the download asks for. Only it may reach the Swift request.
const DOWNLOAD_RUST: &str = "src/records/cms/download.rs";

#[test]
fn only_the_download_reaches_the_swift_request() {
    for (path, text) in all() {
        if path == NETWORK_FILE || path == DOWNLOAD_RUST {
            continue;
        }
        for word in ["ns_cms_request", "download::Cms", "&Cms", "Cms)", "Cms,", "impl Web"] {
            assert!(!text.contains(word), "{path} uses {word}");
        }
    }
}

#[test]
fn a_network_word_anywhere_else_fails_the_check() {
    let file = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let files = [
        file("src/records/cms/download.rs", "let session = URLSession::shared;"),
        file("../src/lib/plans/api.ts", "await fetch(address)"),
        file("swift/Scan.swift", "import Network"),
        file("../src/swift/CmsDownload.swift", "WebSocket"),
        file(NETWORK_FILE, "URLSession.shared"),
        file("src/records/plans.rs", "fn quiet() {}"),
        file(CLOUD_FILE, "let container = CKContainer(identifier: id)"),
        file("swift/shared/Backup.swift", "let container = CKContainer.default()"),
        file(CLOUD_FILE, "URLSession.shared"),
        file(NETWORK_FILE, "import CloudKit"),
    ];
    assert_eq!(
        connections(&files),
        [
            ("src/records/cms/download.rs".to_owned(), "URLSession"),
            ("../src/lib/plans/api.ts".to_owned(), "fetch("),
            ("swift/Scan.swift".to_owned(), "import Network"),
            ("../src/swift/CmsDownload.swift".to_owned(), "WebSocket"),
            (CLOUD_FILE.to_owned(), "URLSession"),
            ("swift/shared/Backup.swift".to_owned(), "CKContainer"),
            (NETWORK_FILE.to_owned(), "import CloudKit"),
        ]
    );
    let named = hosts("parts.host = \"www.cms.gov\" // or https://api.example.com/x, config.urlCache = nil");
    assert_eq!(named, BTreeSet::from(["www.cms.gov".to_owned(), "api.example.com".to_owned()]));
}

/// Network crates in the tree, with why each one can't be left out. Everything else is refused.
const UNAVOIDABLE: &[(&str, &str)] = &[
    (
        "http",
        "tauri and wry use its request and response types for pages served from memory. It opens nothing",
    ),
    ("openssl-sys", "SQLCipher's encryption. Only libsqlite3-sys uses it"),
    ("openssl-src", "the source that openssl-sys builds"),
    ("reqwest", "tauri lists it for iOS and Android only, and a macOS build leaves it out"),
    ("hyper", "through reqwest"),
    ("hyper-util", "through reqwest"),
    ("http-body", "through reqwest"),
    ("http-body-util", "through reqwest"),
    ("httparse", "through reqwest"),
    ("tower-http", "through reqwest"),
];

/// Those that a macOS build contains.
const BUILT: &[&str] = &["http", "openssl-sys", "openssl-src"];

fn is_network(name: &str) -> bool {
    const PARTS: &[&str] =
        &["http", "tls", "ssl", "hyper", "reqwest", "curl", "websocket", "tungstenite", "webpki", "quinn"];
    const NAMES: &[&str] =
        &["ureq", "ureq-proto", "ring", "aws-lc-rs", "aws-lc-sys", "quiche", "isahc", "surf", "minreq", "h3"];
    PARTS.iter().any(|p| name.contains(p)) || NAMES.contains(&name)
}

/// Every crate that the app's entry in Cargo.lock leads to, each with what uses it.
fn locked() -> BTreeMap<String, BTreeSet<String>> {
    let text = fs::read_to_string("Cargo.lock").unwrap();
    let mut needs: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for entry in text.split("[[package]]").skip(1) {
        let name = entry.split("name = \"").nth(1).unwrap().split('"').next().unwrap();
        let list = entry.split("dependencies = [").nth(1).and_then(|l| l.split(']').next()).unwrap_or("");
        // Two versions of one crate count as one. The name comes first, then the version if it is needed.
        let found = list.lines().filter_map(|l| l.trim().strip_prefix('"')?.split([' ', '"']).next());
        needs.entry(name).or_default().extend(found);
    }
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let (mut next, mut seen) = (vec!["nura"], BTreeSet::new());
    while let Some(user) = next.pop() {
        if !seen.insert(user) {
            continue;
        }
        for name in &needs[user] {
            out.entry((*name).into()).or_default().insert(user.into());
            next.push(name);
        }
    }
    out
}

#[test]
fn no_http_or_tls_crate_is_in_the_tree() {
    let locked = locked();
    assert!(locked.len() > 200, "the lock file was read");
    for name in locked.keys().filter(|n| is_network(n)) {
        assert!(UNAVOIDABLE.iter().any(|(allowed, _)| allowed == name), "{name} is in Cargo.lock");
    }
    for (name, _) in UNAVOIDABLE {
        assert!(locked.contains_key(*name), "{name} is gone, so take it off the list");
    }
    let only = |name: &str, users: &[&str]| {
        for user in &locked[name] {
            assert!(users.contains(&user.as_str()), "{user} uses {name}");
        }
    };
    only("reqwest", &["tauri"]);
    only("hyper", &["reqwest", "hyper-util"]);
    only("hyper-util", &["reqwest"]);
    only("tower-http", &["reqwest"]);
    only("http-body", &["reqwest", "hyper", "hyper-util", "http-body-util", "tower-http"]);
    only("http-body-util", &["reqwest", "tower-http"]);
    only("httparse", &["hyper", "hyper-util"]);
    only("openssl-sys", &["libsqlite3-sys"]);
    only("openssl-src", &["openssl-sys"]);
    assert!(!locked["http"].contains("nura"));
}

#[test]
fn a_macos_build_has_no_http_or_tls_client() {
    let tree = Command::new(env!("CARGO"))
        .args(["tree", "--offline", "--locked", "--edges", "normal,build,dev", "--prefix", "none"])
        .output()
        .unwrap();
    assert!(tree.status.success());
    let text = String::from_utf8(tree.stdout).unwrap();
    let names: BTreeSet<&str> = text.lines().filter_map(|l| l.split(' ').next()).collect();
    assert!(names.contains("tauri") && names.contains("rusqlite"));
    for name in names.into_iter().filter(|n| is_network(n)) {
        assert!(BUILT.contains(&name), "a macOS build contains {name}");
    }
}

#[test]
fn page_loads_nothing_remote() {
    for (path, text) in all() {
        for word in ["src=\"http", "@import url", "url(http", "url(\"http"] {
            assert!(!text.contains(word), "{path} uses {word}");
        }
        // The document preview sanitizes Markdown before it renders.
        let allowed = path.ends_with("documents/Preview.svelte");
        assert!(!text.contains("{@html") || allowed, "{path} renders raw HTML");
    }
    let config: serde_json::Value =
        serde_json::from_str(&fs::read_to_string("tauri.conf.json").unwrap()).unwrap();
    let csp = config["app"]["security"]["csp"].as_str().unwrap();
    // Schemes that stay inside the app. Any host, other scheme or wildcard could reach out.
    for word in csp.split([' ', ';']).filter(|w| w.contains([':', '*', '.'])) {
        assert!(["data:", "blob:", "ipc:"].contains(&word), "{word}");
    }
    for rule in [
        "connect-src 'self' ipc:;",
        "default-src 'self'",
        "object-src 'none'",
        "frame-src 'none'",
        "form-action 'none'",
    ] {
        assert!(csp.contains(rule), "{rule}");
    }
}

#[test]
fn windows_get_only_listed_commands() {
    let text = fs::read_to_string("capabilities/default.json").unwrap();
    let capability: serde_json::Value = serde_json::from_str(&text).unwrap();
    for permission in capability["permissions"].as_array().unwrap() {
        let name = permission.as_str().unwrap();
        // Plugin and core permissions contain a colon.
        assert!(name.starts_with("allow-") && !name.contains(':'), "{name}");
    }
}
