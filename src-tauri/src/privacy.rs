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

/// The files that may make network requests, each with the hosts it may name: the opt-in download of public
/// CMS plan files, the assistant's requests to OpenRouter, and the opt-in market news and CMS market files.
/// Adding a host is a reviewed edit to this table and to spec §8.2.
const NETWORK: &[(&str, &[&str])] = &[
    ("swift/shared/CmsDownload.swift", &["www.cms.gov"]),
    ("swift/shared/AiRequest.swift", &["openrouter.ai"]),
    ("swift/shared/PublicFetch.swift", &["www.cms.gov", "www.federalregister.gov"]),
];
/// The one file that may talk to iCloud: the opt-in sync, which only moves sealed bytes.
const CLOUD_FILE: &str = "swift/shared/Sync.swift";

fn is_network_file(path: &str) -> bool {
    NETWORK.iter().any(|(file, _)| *file == path)
}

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

/// Each network word in a file outside `NETWORK`, and each iCloud word outside the sync file. The sync file
/// may use no other network word.
fn connections(files: &[(String, String)]) -> Vec<(String, &'static str)> {
    let mut out = vec![];
    for (path, text) in files.iter().filter(|(path, _)| !is_network_file(path)) {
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

/// Each network file whose host names differ from its row in `NETWORK`, or that is missing.
fn wrong_hosts(files: &[(String, String)]) -> Vec<(&'static str, BTreeSet<String>)> {
    let mut out = vec![];
    for (file, allowed) in NETWORK {
        let Some((_, text)) = files.iter().find(|(path, _)| path == file) else {
            out.push((*file, BTreeSet::new()));
            continue;
        };
        let named = hosts(text);
        if !text.contains("URLSession") || named != allowed.iter().map(|h| (*h).to_owned()).collect() {
            out.push((*file, named));
        }
    }
    out
}

#[test]
fn nothing_connects_but_the_network_files_and_sync() {
    let all = all();
    assert_eq!(connections(&all), []);
    assert_eq!(wrong_hosts(&all), []);
    let (_, sync) = all.iter().find(|(path, _)| path == CLOUD_FILE).expect("the sync file is checked");
    assert!(sync.contains("CKSyncEngine"), "the check reads the right file");
    assert_eq!(hosts(sync), BTreeSet::new(), "sync names no host; CloudKit picks its own");
}

/// The one file that may name a Unix socket: the MCP relay's (spec §9.2). Nura listens there with mode 0600
/// in a 0700 folder, and `nura-mcp` connects; neither reaches a network. Socket words anywhere else fail.
const SOCKET_FILE: &str = "src/ai/mcp/socket.rs";

const SOCKET_WORDS: &[&str] = &[
    "UnixListener",
    "UnixStream",
    "UnixDatagram",
    "os::unix::net",
    "tokio::net",
    "SOL_LOCAL",
    "LOCAL_PEER",
    "AF_UNIX",
    "sockaddr_un",
];

/// Each socket word in a file other than the relay's socket file.
fn sockets(files: &[(String, String)]) -> Vec<(String, &'static str)> {
    let mut out = vec![];
    for (path, text) in files.iter().filter(|(path, _)| path != SOCKET_FILE) {
        out.extend(SOCKET_WORDS.iter().filter(|w| text.contains(**w)).map(|w| (path.clone(), *w)));
    }
    out
}

#[test]
fn only_the_mcp_relay_names_a_socket() {
    let all = all();
    assert_eq!(sockets(&all), []);
    let (_, relay) = all.iter().find(|(path, _)| path == SOCKET_FILE).expect("the socket file is checked");
    assert!(relay.contains("UnixListener::bind") && relay.contains("from_mode(0o600)"));
    assert!(relay.contains("mode(0o700)"));
    assert_eq!(hosts(relay), BTreeSet::new(), "the relay names no host");
    assert!(!is_network_file(SOCKET_FILE), "a local socket isn't network code");
    let file = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let files = [
        file(SOCKET_FILE, "UnixListener::bind(&path)"),
        file("src/ai/mcp/helper.rs", "tokio::net::UnixStream::connect(path)"),
        file("src/sync/bridge.rs", "use std::os::unix::net::UnixDatagram;"),
    ];
    assert_eq!(
        sockets(&files),
        [
            ("src/ai/mcp/helper.rs".to_owned(), "UnixStream"),
            ("src/ai/mcp/helper.rs".to_owned(), "tokio::net"),
            ("src/sync/bridge.rs".to_owned(), "UnixDatagram"),
            ("src/sync/bridge.rs".to_owned(), "os::unix::net"),
        ]
    );
}

/// The Rust file that reads code signatures for the relay, and its Swift file. Only they name the bridge.
const SIGNER_RUST: &str = "src/ai/mcp/signer.rs";
const SIGNER_SWIFT: &str = "swift/macos/McpSigner.swift";

#[test]
fn only_the_signer_module_reaches_the_code_signature_bridge() {
    let all = all();
    assert!(all.iter().any(|(path, text)| path == SIGNER_RUST && text.contains("fn ns_mcp_parent(")));
    for (path, text) in &all {
        if path != SIGNER_RUST && path != SIGNER_SWIFT {
            assert!(!text.contains("ns_mcp_"), "{path} names the signature bridge");
        }
    }
    let (_, swift) = all.iter().find(|(path, _)| path == SIGNER_SWIFT).unwrap();
    assert_eq!(hosts(swift), BTreeSet::new());
    assert!(!is_network_file(SIGNER_SWIFT));
}

/// The Rust file that hands a report to the mail app, and its Swift file (spec §7.7). Only they name the
/// compose bridge. Mail compose isn't network code, so neither is in `NETWORK`.
const MAIL_RUST: &str = "src/records/reports/email.rs";
const MAIL_SWIFT: &str = "swift/shared/MailCompose.swift";

/// Each file other than the email module and its Swift file that names the compose bridge.
fn reaches_mail_compose(files: &[(String, String)]) -> Vec<String> {
    files
        .iter()
        .filter(|(path, _)| path != MAIL_RUST && path != MAIL_SWIFT)
        .filter(|(_, text)| text.contains("ns_mail_"))
        .map(|(path, _)| path.clone())
        .collect()
}

#[test]
fn only_the_email_module_reaches_mail_compose() {
    let all = all();
    assert!(all.iter().any(|(path, text)| path == MAIL_RUST && text.contains("fn ns_mail_compose(")));
    assert!(
        all.iter().any(|(path, text)| path == MAIL_SWIFT && text.contains("@_cdecl(\"ns_mail_compose\")"))
    );
    assert_eq!(reaches_mail_compose(&all), Vec::<String>::new());
    let file = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let files = [
        file(MAIL_RUST, "fn ns_mail_compose(json: *const u8, len: isize) -> i32;"),
        file("src/ai/tools/actions.rs", "unsafe { ns_mail_compose(j, n) }"),
        file("src/lib.rs", "records::reports::email::on_lock(&dir);"),
    ];
    assert_eq!(reaches_mail_compose(&files), ["src/ai/tools/actions.rs"]);
    // Mail compose gains no host and no network word, and the network table stays as it was.
    let (_, swift) = all.iter().find(|(path, _)| path == MAIL_SWIFT).unwrap();
    assert_eq!(hosts(swift), BTreeSet::new());
    assert!(!is_network_file(MAIL_SWIFT) && !is_network_file(MAIL_RUST));
    let files: Vec<&str> = NETWORK.iter().map(|(file, _)| *file).collect();
    assert_eq!(
        files,
        ["swift/shared/CmsDownload.swift", "swift/shared/AiRequest.swift", "swift/shared/PublicFetch.swift"]
    );
}

#[test]
fn ios_deletes_the_pdf_right_after_attaching_it() {
    let swift = fs::read_to_string(MAIL_SWIFT).unwrap();
    let attach = swift.find("sheet.addAttachmentData(").unwrap();
    let rest = &swift[attach..];
    let remove = rest.find("removeItem(at: file)").unwrap();
    let present = rest.find("top.present(sheet").unwrap();
    assert!(remove < present, "the file is gone before the sheet shows");
    assert!(!rest[..remove].contains("present("), "nothing shows in between");
}

/// The Rust file that decides what the download asks for. Only it may reach the Swift request.
const DOWNLOAD_RUST: &str = "src/records/cms/download.rs";

#[test]
fn only_the_download_reaches_the_swift_request() {
    for (path, text) in all() {
        if path == "swift/shared/CmsDownload.swift" || path == DOWNLOAD_RUST {
            continue;
        }
        for word in ["ns_cms_request", "download::Cms", "&Cms", "Cms)", "Cms,", "impl Web"] {
            assert!(!text.contains(word), "{path} uses {word}");
        }
    }
}

/// The Rust file that sends the assistant's requests. Only it may reach the Swift request.
const AI_TRANSPORT: &str = "src/ai/transport.rs";
const AI_REQUEST: &str = "swift/shared/AiRequest.swift";

/// Each file other than the AI transport and its Swift file that names the Swift request or cancel.
fn reaches_the_ai_request(files: &[(String, String)]) -> Vec<String> {
    files
        .iter()
        .filter(|(path, _)| path != AI_TRANSPORT && path != AI_REQUEST)
        .filter(|(_, text)| ["ns_ai_request", "ns_ai_cancel"].iter().any(|w| text.contains(w)))
        .map(|(path, _)| path.clone())
        .collect()
}

#[test]
fn only_the_ai_transport_reaches_the_ai_request() {
    let all = all();
    assert!(all.iter().any(|(path, text)| path == AI_TRANSPORT && text.contains("fn ns_ai_request(")));
    assert!(all.iter().any(|(path, text)| path == AI_REQUEST && text.contains("@_cdecl(\"ns_ai_request\")")));
    assert_eq!(reaches_the_ai_request(&all), Vec::<String>::new());
    let file = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let files = [
        file(AI_TRANSPORT, "fn ns_ai_request(id: u64);"),
        file("src/ai/agent.rs", "unsafe { ns_ai_request(id, m, p) }"),
        file("src/ai/transport/tests.rs", "unsafe { ns_ai_cancel(id) }"),
        file("src/ai/tools.rs", "transport::stream(&OpenRouter, id, &body, &mut f)"),
    ];
    assert_eq!(reaches_the_ai_request(&files), ["src/ai/agent.rs", "src/ai/transport/tests.rs"]);
}

#[test]
fn a_network_word_anywhere_else_fails_the_check() {
    let file = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let files = [
        file("src/records/cms/download.rs", "let session = URLSession::shared;"),
        file("../src/lib/plans/api.ts", "await fetch(address)"),
        file("swift/Scan.swift", "import Network"),
        file("../src/swift/CmsDownload.swift", "WebSocket"),
        file("swift/shared/CmsDownload.swift", "URLSession.shared"),
        file("swift/shared/AiRequest.swift", "URLSession(configuration: config)"),
        file("swift/shared/PublicFetch.swift", "URLSession.shared"),
        file("swift/shared/NewsFeed.swift", "URLSession.shared"),
        file("src/records/plans.rs", "fn quiet() {}"),
        file(CLOUD_FILE, "let container = CKContainer(identifier: id)"),
        file("swift/shared/Backup.swift", "let container = CKContainer.default()"),
        file(CLOUD_FILE, "URLSession.shared"),
        file("swift/shared/CmsDownload.swift", "import CloudKit"),
    ];
    assert_eq!(
        connections(&files),
        [
            ("src/records/cms/download.rs".to_owned(), "URLSession"),
            ("../src/lib/plans/api.ts".to_owned(), "fetch("),
            ("swift/Scan.swift".to_owned(), "import Network"),
            ("../src/swift/CmsDownload.swift".to_owned(), "WebSocket"),
            ("swift/shared/NewsFeed.swift".to_owned(), "URLSession"),
            (CLOUD_FILE.to_owned(), "URLSession"),
            ("swift/shared/Backup.swift".to_owned(), "CKContainer"),
            ("swift/shared/CmsDownload.swift".to_owned(), "import CloudKit"),
        ]
    );
    let named = hosts("parts.host = \"www.cms.gov\" // or https://api.example.com/x, config.urlCache = nil");
    assert_eq!(named, BTreeSet::from(["www.cms.gov".to_owned(), "api.example.com".to_owned()]));
}

#[test]
fn a_host_outside_the_table_fails_the_check() {
    let file = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let cms = file("swift/shared/CmsDownload.swift", "URLSession; host = \"www.cms.gov\"");
    let ai = |text: &str| file("swift/shared/AiRequest.swift", &format!("URLSession; {text}"));
    let set = |hosts: &[&str]| hosts.iter().map(|h| (*h).to_owned()).collect::<BTreeSet<_>>();
    let public = file(PUBLIC_FETCH_SWIFT, "URLSession; \"www.cms.gov\", \"www.federalregister.gov\"");
    assert_eq!(wrong_hosts(&[cms.clone(), public.clone(), ai("host = \"openrouter.ai\"")]), []);
    assert_eq!(
        wrong_hosts(&[cms.clone(), public.clone(), ai("host = \"openrouter.ai\" // or example.com")]),
        [("swift/shared/AiRequest.swift", set(&["example.com", "openrouter.ai"]))]
    );
    assert_eq!(
        wrong_hosts(&[cms.clone(), public.clone(), ai("host = \"www.cms.gov\"")]),
        [("swift/shared/AiRequest.swift", set(&["www.cms.gov"]))]
    );
    assert_eq!(
        wrong_hosts(&[cms, public]),
        [("swift/shared/AiRequest.swift", set(&[]))],
        "a missing file fails"
    );
}

#[test]
fn public_fetch_names_only_its_two_hosts() {
    let file = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let set = |hosts: &[&str]| hosts.iter().map(|h| (*h).to_owned()).collect::<BTreeSet<_>>();
    let cms = file("swift/shared/CmsDownload.swift", "URLSession; host = \"www.cms.gov\"");
    let ai = file("swift/shared/AiRequest.swift", "URLSession; host = \"openrouter.ai\"");
    let public = |text: &str| file(PUBLIC_FETCH_SWIFT, &format!("URLSession; {text}"));
    let both = "hosts = [\"www.cms.gov\", \"www.federalregister.gov\"]";
    assert_eq!(wrong_hosts(&[cms.clone(), ai.clone(), public(both)]), []);
    assert_eq!(
        wrong_hosts(&[cms.clone(), ai.clone(), public(&format!("{both} // and news.example.com"))]),
        [(PUBLIC_FETCH_SWIFT, set(&["news.example.com", "www.cms.gov", "www.federalregister.gov"]))]
    );
    assert_eq!(
        wrong_hosts(&[cms.clone(), ai.clone(), public("hosts = [\"www.cms.gov\"]")]),
        [(PUBLIC_FETCH_SWIFT, set(&["www.cms.gov"]))],
        "a host left out fails too"
    );
    assert_eq!(wrong_hosts(&[cms, ai]), [(PUBLIC_FETCH_SWIFT, set(&[]))], "a missing file fails");
    // The real file: GET only, an ephemeral session, the Nura user agent and the two caps.
    let swift = fs::read_to_string(PUBLIC_FETCH_SWIFT).unwrap();
    assert_eq!(hosts(&swift), set(&["www.cms.gov", "www.federalregister.gov"]));
    for needed in [
        "request.httpMethod = \"GET\"",
        "URLSessionConfiguration.ephemeral",
        "\"User-Agent\": \"Nura\"",
        "20 * 1024 * 1024",
        "2 * 1024 * 1024",
        "If-None-Match",
        "If-Modified-Since",
    ] {
        assert!(swift.contains(needed), "PublicFetch.swift lacks {needed}");
    }
    assert!(!swift.contains("httpBody") && !swift.contains("\"POST\""));
}

/// The Rust file that decides what market news asks for, and its Swift file. Only they name the bridge.
const PUBLIC_FETCH_RUST: &str = "src/ai/news/fetch.rs";
const PUBLIC_FETCH_SWIFT: &str = "swift/shared/PublicFetch.swift";

fn reaches_public_fetch(files: &[(String, String)]) -> Vec<String> {
    files
        .iter()
        .filter(|(path, _)| path != PUBLIC_FETCH_RUST && path != PUBLIC_FETCH_SWIFT)
        .filter(|(_, text)| {
            ["ns_public_get", "ns_public_free", "fetch::Swift"].iter().any(|w| text.contains(w))
        })
        .map(|(path, _)| path.clone())
        .collect()
}

#[test]
fn only_the_news_fetch_module_reaches_public_fetch() {
    let all = all();
    assert!(all.iter().any(|(path, text)| path == PUBLIC_FETCH_RUST && text.contains("fn ns_public_get(")));
    assert!(
        all.iter()
            .any(|(path, text)| path == PUBLIC_FETCH_SWIFT && text.contains("@_cdecl(\"ns_public_get\")"))
    );
    // The scheduler hands the Swift bridge to the check; nothing else may.
    let others: Vec<String> =
        reaches_public_fetch(&all).into_iter().filter(|p| p != "src/ai/news/mod.rs").collect();
    assert_eq!(others, Vec::<String>::new());
    let file = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let files = [
        file(PUBLIC_FETCH_RUST, "fn ns_public_get(host: *const c_char);"),
        file("src/ai/tools/news.rs", "unsafe { ns_public_get(h, p) }"),
        file("src/ai/agent.rs", "fn quiet() {}"),
    ];
    assert_eq!(reaches_public_fetch(&files), ["src/ai/tools/news.rs"]);
}

/// The Rust file that connects the OpenRouter key, and the Swift files behind it.
const AI_KEY: &str = "src/ai/key.rs";
const AI_KEY_SWIFT: &str = "swift/shared/AiKey.swift";

/// Each file other than the key module and its Swift files that names the key bridge.
fn reaches_the_key_bridge(files: &[(String, String)]) -> Vec<String> {
    files
        .iter()
        .filter(|(path, _)| path != AI_KEY && path != AI_KEY_SWIFT && path != AI_REQUEST)
        .filter(|(_, text)| text.contains("ns_ai_key_"))
        .map(|(path, _)| path.clone())
        .collect()
}

#[test]
fn only_the_key_module_reaches_the_keychain_item() {
    let all = all();
    assert!(all.iter().any(|(path, text)| path == AI_KEY && text.contains("fn ns_ai_key_commit(")));
    assert_eq!(reaches_the_key_bridge(&all), Vec::<String>::new());
    let file = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let files =
        [file(AI_KEY, "ns_ai_key_check"), file("src/ai/agent.rs", "unsafe { ns_ai_key_check(c, f) }")];
    assert_eq!(reaches_the_key_bridge(&files), ["src/ai/agent.rs"]);
    // AiKey.swift opens the sign-in page in the browser and makes no request, so it isn't in `NETWORK`.
    let (_, swift) = all.iter().find(|(path, _)| path == AI_KEY_SWIFT).expect("the key file is checked");
    assert!(!is_network_file(AI_KEY_SWIFT));
    assert_eq!(hosts(swift), BTreeSet::from(["openrouter.ai".to_owned()]));
    assert!(swift.contains("kSecAttrAccessibleWhenUnlockedThisDeviceOnly"));
    assert!(swift.contains("kSecAttrSynchronizable as String: false"));
    assert!(swift.contains("kSecUseDataProtectionKeychain"));
}

/// The words of an HTTP credential header. Written in halves so this file doesn't hold them.
fn header_words() -> [String; 2] {
    [format!("{}{}", "Author", "ization"), format!("{}{}", "Bea", "rer")]
}

/// Each Rust file that names a credential header. Swift adds the key; Rust never sees it.
fn credential_headers(files: &[(String, String)]) -> Vec<(String, String)> {
    let words = header_words();
    let mut out = vec![];
    for (path, text) in files.iter().filter(|(path, _)| path.starts_with("src/")) {
        out.extend(words.iter().filter(|w| text.contains(w.as_str())).map(|w| (path.clone(), w.clone())));
    }
    out
}

#[test]
fn no_rust_file_names_a_credential_header() {
    assert_eq!(credential_headers(&all()), []);
    let [auth, bearer] = header_words();
    let file = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let files = [
        file("src/ai/transport.rs", &format!("headers.insert(\"{auth}\", key)")),
        file("src/ai/agent.rs", &format!("let h = \"{bearer} \";")),
        file(
            "swift/shared/AiRequest.swift",
            &format!("\"{bearer} \\(key)\", forHTTPHeaderField: \"{auth}\""),
        ),
    ];
    assert_eq!(
        credential_headers(&files),
        [("src/ai/transport.rs".to_owned(), auth), ("src/ai/agent.rs".to_owned(), bearer)]
    );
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
        // Plugin and core permissions contain a colon. A page may only hear the events Rust sends.
        let hears = ["core:event:allow-listen", "core:event:allow-unlisten"].contains(&name);
        assert!(hears || (name.starts_with("allow-") && !name.contains(':')), "{name}");
    }
    assert!(!text.contains("allow-emit") && !text.contains("core:event:default"), "a page never emits");
}

/// The assistant's code. Nothing in it may read the vault except through declared projections.
const AI_DIR: &str = "src/ai/";
/// The one file in it that may hold SQL.
const PROJECTIONS: &str = "src/ai/project.rs";

/// Words that run or hold SQL.
const SQL_WORDS: &[&str] = &[
    "SELECT ",
    "INSERT ",
    "UPDATE ",
    "DELETE ",
    "REPLACE ",
    "CREATE ",
    "ALTER ",
    "DROP ",
    "PRAGMA",
    "pragma_",
    " FROM ",
    " WHERE ",
    " JOIN ",
    ".prepare(",
    ".prepare_cached(",
    ".execute(",
    ".execute_batch(",
    ".query_row(",
    ".query_map(",
    ".query(",
];

/// Names that open sealed fields: the protected-field module, the sealer and the key functions.
const PROTECTED_WORDS: &[&str] = &["protected::", "Sealer", "release_field", "field_from_passphrase"];

/// Functions that mix the agent's own data with public data, and imports that would reach them by another
/// name. The assistant copies their logic into projections instead.
const MIXED_WORDS: &[&str] = &[
    "compare::list",
    "compare::grid",
    "compare::{",
    "compare::*",
    "reports::Figure",
    "reports::{",
    "reports::*",
];

/// Request kinds the canary sweep sends a canary vault through. A new kind needs a sweep first.
const CANARY_REQUESTS: &[&str] = &["Chat", "DigestNarration", "NewsQuarantine", "WebResearch"];

/// Each word in a file under `src/ai/`, apart from the allowed file.
fn ai_words(
    files: &[(String, String)],
    words: &[&'static str],
    allowed: &str,
) -> Vec<(String, &'static str)> {
    let mut out = vec![];
    for (path, text) in files.iter().filter(|(path, _)| path.starts_with(AI_DIR) && path != allowed) {
        out.extend(words.iter().filter(|w| text.contains(**w)).map(|w| (path.clone(), *w)));
    }
    out
}

fn ai_files() -> Vec<(String, String)> {
    let files: Vec<_> = all().into_iter().filter(|(path, _)| path.starts_with(AI_DIR)).collect();
    assert!(files.iter().any(|(path, _)| path == PROJECTIONS), "the checks read the assistant's files");
    files
}

#[test]
fn ai_reads_only_through_projections() {
    let files = ai_files();
    assert_eq!(ai_words(&files, SQL_WORDS, PROJECTIONS), []);
    let (_, projections) = files.iter().find(|(path, _)| path == PROJECTIONS).unwrap();
    assert!(projections.contains("SELECT "), "the check reads the right file");
}

#[test]
fn ai_never_opens_protected_fields() {
    assert_eq!(ai_words(&ai_files(), PROTECTED_WORDS, ""), []);
}

#[test]
fn ai_never_calls_functions_that_mix_private_and_public_data() {
    assert_eq!(ai_words(&ai_files(), MIXED_WORDS, ""), []);
}

/// The variants of `Request` in the outbound file.
fn request_kinds(text: &str) -> Vec<String> {
    let start = text.find("pub enum Request<'a> {").expect("the outbound file declares Request");
    text[start..]
        .lines()
        .skip(1)
        .take_while(|line| line.trim() != "}")
        .map(str::trim)
        .filter(|line| line.starts_with(|c: char| c.is_ascii_uppercase()))
        .filter_map(|line| line.split(['(', ' ', '{', ',']).next().map(str::to_owned))
        .collect()
}

#[test]
fn every_request_kind_is_in_the_canary_sweep() {
    let files = ai_files();
    let (_, outbound) = files.iter().find(|(path, _)| path == "src/ai/outbound.rs").unwrap();
    assert_eq!(request_kinds(outbound), CANARY_REQUESTS);
    let fifth = outbound.replace(
        "    WebResearch(&'a Research, &'a Routing),\n",
        "    WebResearch(&'a Research, &'a Routing),\n    PlanComparison(&'a Comparison),\n",
    );
    assert_ne!(request_kinds(&fifth), CANARY_REQUESTS);
}

/// Each registered tool the canary sweep leaves out, and each swept name that isn't a tool.
fn unswept(registered: &[&str], swept: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = registered
        .iter()
        .filter(|t| !swept.contains(t))
        .map(|t| format!("{t} is not in the canary sweep"))
        .collect();
    out.extend(swept.iter().filter(|t| !registered.contains(t)).map(|t| format!("{t} is not a tool")));
    out
}

#[test]
fn every_ai_tool_is_in_the_canary_sweep() {
    use crate::ai::{canary::SWEPT, tools::TOOLS};
    let registered: Vec<&str> = TOOLS.iter().map(|t| t.name).collect();
    assert_eq!(unswept(&registered, SWEPT), Vec::<String>::new());
    let fewer: Vec<&str> = SWEPT.iter().copied().filter(|t| *t != "show").collect();
    assert_eq!(unswept(&registered, &fewer), ["show is not in the canary sweep"]);
    let more = [SWEPT, &["rank_cars"]].concat();
    assert_eq!(unswept(&registered, &more), ["rank_cars is not a tool"]);
}

#[test]
fn only_the_outbound_file_makes_an_outbound_body() {
    let files = ai_files();
    let (_, outbound) = files.iter().find(|(path, _)| path == "src/ai/outbound.rs").unwrap();
    // The field stays private, so a struct literal anywhere else wouldn't compile either.
    assert!(
        outbound.contains(
            "pub struct Outbound {\n    bytes: Vec<u8>,\n    /// A chat streams its answer. A structured call gets its \
             reply as one body.\n    streams: bool,\n}"
        ),
        "Outbound's field is private"
    );
    for (path, text) in files.iter().filter(|(path, _)| path != "src/ai/outbound.rs") {
        assert!(!text.contains("Outbound {"), "{path} makes an Outbound");
    }
}

/// Names that reach the token renderer, which reads record values for the screen (`tools.md` §3.4).
const RENDERER_WORDS: &[&str] = &[
    "render_token",
    "ai_render_token",
    "render_show",
    "ai_show(",
    "render_draft",
    "ai_draft_render",
    "ai_draft_check",
];

/// Each file under `src/ai/` that names the renderer in its code. Comments may point to it.
fn calls_the_renderer(files: &[(String, String)]) -> Vec<String> {
    let code: Vec<(String, String)> = files
        .iter()
        .map(|(path, text)| {
            // Tests may render a token to check what the user sees; they never build a request body.
            let lines = code(path, text).lines().filter(|line| !line.trim_start().starts_with("//"));
            (path.clone(), lines.collect::<Vec<_>>().join("\n"))
        })
        .collect();
    ai_words(&code, RENDERER_WORDS, "")
        .into_iter()
        .map(|(path, _)| path)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

#[test]
fn ai_never_imports_the_renderer() {
    let files = ai_files();
    assert_eq!(calls_the_renderer(&files), Vec::<String>::new());
    let all = all();
    assert!(
        all.iter().any(|(path, text)| path == "src/records/render_token.rs" && text.contains("fn ai_render_token(")),
        "the check looks for the right names"
    );
    let file = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let fixture = [
        file("src/ai/agent.rs", "fn quiet() {}"),
        file(
            "src/ai/leak.rs",
            "let shown = crate::records::render_token::render(db, &talk, \"p_abcdef.phone\")?;",
        ),
        file("src/ai/other.rs", "use crate::records::render_token as r;"),
        file("src/records/commands.rs", "render_token::render(db, talk, token)"),
        file(
            "src/ai/tools/fixture.rs",
            "let table = crate::records::render_show::show(db, talk, call, true)?;",
        ),
    ];
    assert_eq!(
        calls_the_renderer(&fixture),
        ["src/ai/leak.rs", "src/ai/other.rs", "src/ai/tools/fixture.rs"]
    );
}

/// The release policy, and the file that defines `Cell` and tests its form.
const CELL_MAKERS: &[&str] = &["src/ai/agg.rs", "src/ai/wire.rs"];

#[test]
fn only_the_release_policy_makes_a_cell() {
    let files = ai_files();
    assert!(files.iter().any(|(path, text)| path == "src/ai/agg.rs" && text.contains("Cell::released(")));
    for (path, text) in files.iter().filter(|(path, _)| !CELL_MAKERS.contains(&path.as_str())) {
        assert!(!makes_a_cell(text), "{path} makes a Cell");
    }
    assert!(makes_a_cell("let c = Cell::<u64>::released(Some(3));"), "a turbofish call is caught");
}

/// Whether the text calls `Cell::released`, with or without a turbofish.
fn makes_a_cell(text: &str) -> bool {
    text.contains("Cell::released(") || (text.contains("Cell::<") && text.contains(">::released("))
}

#[test]
fn the_ai_checks_catch_each_word() {
    let file = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let files = [
        file("src/ai/tools.rs", "db.prepare(\"SELECT name FROM customer\")"),
        file(PROJECTIONS, "format!(\"SELECT {} FROM {}\")"),
        file("src/ai/describe.rs", "let ssn = protected::reveal(db, id);"),
        file("src/ai/keys.rs", "let key = field_from_passphrase(p);"),
        file("src/ai/cms.rs", "let plans = compare::list(db, year);"),
        file("src/ai/report.rs", "use crate::records::reports::{Figure, Standing};"),
        file("src/records/customers.rs", "db.prepare(\"SELECT name FROM customer\")"),
    ];
    assert_eq!(
        ai_words(&files, SQL_WORDS, PROJECTIONS),
        [
            ("src/ai/tools.rs".to_owned(), "SELECT "),
            ("src/ai/tools.rs".to_owned(), " FROM "),
            ("src/ai/tools.rs".to_owned(), ".prepare(")
        ]
    );
    assert_eq!(
        ai_words(&files, PROTECTED_WORDS, ""),
        [
            ("src/ai/describe.rs".to_owned(), "protected::"),
            ("src/ai/keys.rs".to_owned(), "field_from_passphrase")
        ]
    );
    assert_eq!(
        ai_words(&files, MIXED_WORDS, ""),
        [("src/ai/cms.rs".to_owned(), "compare::list"), ("src/ai/report.rs".to_owned(), "reports::{")]
    );
}

/// A file's code without its test module, or nothing for a file of tests.
fn code<'t>(path: &str, text: &'t str) -> &'t str {
    if path.ends_with("/tests.rs") || path.ends_with("_tests.rs") {
        return "";
    }
    text.find("#[cfg(test)]\nmod tests").map_or(text, |at| &text[..at])
}

/// Whether `text` names `word` as a whole identifier.
fn names(text: &str, word: &str) -> bool {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(word)
        .any(|(at, _)| !text[..at].ends_with(ident) && !text[at + word.len()..].starts_with(ident))
}

/// The calls to `sanitize` outside tests, each on text from a `Reference` read: a CMS name, a county name
/// or the fixed label of the CMS source, the public news cache's titles, summaries and tags, a CMS carrier
/// name the digest stored, and the news quarantine's summary of public news only. A new call is a review.
const SANITIZERS: &[(&str, &str)] = &[
    ("src/ai/agg.rs", "Some(Dim::Carrier(CarrierId::Cms(sanitize(Public::Name, name))))"),
    (
        "src/ai/news/quarantine.rs",
        "let summary = sanitize(Public::NewsSummary, entry[\"summary\"].as_str()?).as_str().to_owned();",
    ),
    ("src/ai/news/quarantine.rs", "summary: sanitize(Public::NewsSummary, &item.summary),"),
    ("src/ai/news/quarantine.rs", "title: sanitize(Public::NewsTitle, &item.title),"),
    ("src/ai/tools/book.rs", "Some(name) => CarrierId::Cms(sanitize(Public::Name, name)),"),
    (
        "src/ai/tools/book.rs",
        "let label = sanitize(Public::Name, &format!(\"CMS plan data {}\", next.get()));",
    ),
    ("src/ai/tools/cms.rs", "sanitize(Public::Name, text)"),
    ("src/ai/tools/news.rs", "sanitize(kind, text)"),
];

/// Each line outside tests that calls `sanitize`, apart from its definition.
fn sanitize_calls(files: &[(String, String)]) -> Vec<(String, String)> {
    let mut out = vec![];
    for (path, text) in files.iter().filter(|(path, _)| path.ends_with(".rs")) {
        for line in code(path, text).lines().map(str::trim) {
            if names(line, "sanitize") && line.contains("sanitize(") && !line.contains("fn sanitize(") {
                out.push((path.clone(), line.to_owned()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn only_reference_reads_are_sanitized() {
    let found = sanitize_calls(&all());
    let listed: Vec<(String, String)> =
        SANITIZERS.iter().map(|(path, line)| ((*path).to_owned(), (*line).to_owned())).collect();
    assert_eq!(found, listed);
    let vault = [(
        "src/ai/tools/book.rs".to_owned(),
        "fn f() { let n = sanitize(Public::Name, &customer_name); }\n#[cfg(test)]\nmod tests { sanitize(x) }"
            .to_owned(),
    )];
    assert_eq!(sanitize_calls(&vault).len(), 1, "a new call is caught, and test code isn't");
    // The name-wrapper in the CMS tools is the only one, and that file reads no book projection (below).
    let cms = all().into_iter().find(|(path, _)| path == "src/ai/tools/cms.rs").unwrap().1;
    assert_eq!(cms.matches("fn name(text: &str) -> RefText").count(), 1);
}

/// The projections that read the book, which tie a value to a person.
const BOOK_READS: &[&str] = &[
    "CUSTOMERS",
    "POLICIES",
    "RESIDUALS",
    "PLANS",
    "PLAN_TYPES",
    "EVENTS",
    "ATTENDEES",
    "OUTCOMES",
    "EVENT_POLICIES",
    "TASKS",
    "STATUS_STEPS",
    "ACTIVITIES",
    "PROOFS",
    "HELD_PLANS",
    "BOOK",
];

/// Files that read the book and also name the CMS tools' projection, whose `snp_type` goes as rows.
fn joins_snp_to_the_book(files: &[(String, String)]) -> Vec<String> {
    files
        .iter()
        .filter(|(path, _)| path.starts_with(AI_DIR) && path != PROJECTIONS)
        .filter(|(path, text)| {
            let text = code(path, text);
            names(text, "CMS_DETAILS") && BOOK_READS.iter().any(|read| names(text, read))
        })
        .map(|(path, _)| path.clone())
        .collect()
}

#[test]
fn no_file_joins_a_reference_snp_type_to_the_book() {
    let files = ai_files();
    assert!(files.iter().any(|(_, text)| names(text, "CMS_DETAILS")), "the check reads the right name");
    assert_eq!(joins_snp_to_the_book(&files), Vec::<String>::new());
    let joined = [("src/ai/tools/book.rs".to_owned(), "use project::{CMS_DETAILS, POLICIES};".to_owned())];
    assert_eq!(joins_snp_to_the_book(&joined), ["src/ai/tools/book.rs"]);
    let apart = [("src/ai/tools/cms.rs".to_owned(), "use project::{CMS_DETAILS, CMS_PLANS};".to_owned())];
    assert_eq!(joins_snp_to_the_book(&apart), Vec::<String>::new());
}

/// What `src/ai/` may name in `records`: the batch and row types, the assistant's own tables (`assistant`,
/// and `ai_sent` for what was sent and spent), settings, `ai_index` for the redactor's and tripwire's indexes,
/// public CMS and county data, and helpers that work on rows the projections already read. Modules that
/// read whole records with names, such as `customers` or `reports`, are not here.
const RECORD_ITEMS: &[&str] = &[
    "Batch",
    "Row",
    "ai_index",
    "ai_sent",
    "assistant",
    "cms",
    "consent",
    "counties",
    "market",
    "matching",
    "merge",
    "money",
    "parse_date",
    "settings",
    "tasks",
    "today",
    "trash",
    "visits",
];

/// Functions of listed modules that read whole records from the vault, or a customer's columns by id.
const RECORD_READS: &[(&str, &str)] = &[
    ("money", "load"),
    ("money", "load_only"),
    ("tasks", "list"),
    ("tasks", "get"),
    ("tasks", "links"),
    ("tasks", "preview"),
    // `consent::decide` and `Channel` work on rows the projections read. These read customers by id, with
    // their names and addresses.
    ("consent", "check"),
    ("consent", "review"),
    ("consent", "mailing"),
    ("consent", "mailing_csv"),
    ("consent", "mailing_bytes"),
    ("matching", "for_customer"),
    ("matching", "match_plan"),
    ("cms", "find"),
    ("assistant", "labels"),
    ("ai_index", "entries"),
    ("merge", "duplicates"),
    ("merge", "preview"),
    ("merge", "Index"),
    ("merge", "merge"),
    ("merge", "wanted_protected"),
    // Trash's list carries each batch's title, and the visit lists carry names. The assistant reads
    // `trash::held` and `visits::shown`, which carry neither.
    ("trash", "list"),
    ("visits", "load"),
    ("visits", "save"),
];

/// The one file that may call each read above: the Insights page lists a finding's records by name on the
/// device, the sales plan's review sheet names each row and fills in task titles there, and the plan
/// comparison card names its client. Nothing any of them returns goes out.
/// The redactor's and tripwire's indexes read the vault's names and notes, only to compare outgoing text
/// with them.
const RECORD_READERS: &[(&str, &str)] = &[
    ("src/ai/insights.rs", "labels"),
    ("src/ai/plan.rs", "labels"),
    ("src/ai/compare.rs", "labels"),
    ("src/ai/vault_index.rs", "entries"),
];

/// The items named right after `records::`, with each item of a `records::{…}` group.
fn record_items(text: &str) -> BTreeSet<String> {
    items_after(text, "records::")
}

/// The items named right after `prefix`, with each item of a `prefix{…}` group.
fn items_after(text: &str, prefix: &str) -> BTreeSet<String> {
    let ident =
        |s: &str| -> String { s.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect() };
    let mut out = BTreeSet::new();
    let ident_char = |c: char| c.is_ascii_alphanumeric() || c == '_';
    for (at, _) in text.match_indices(prefix).filter(|(at, _)| !text[..*at].ends_with(ident_char)) {
        let rest = &text[at + prefix.len()..];
        let Some(group) = rest.strip_prefix('{') else {
            out.insert(ident(rest));
            continue;
        };
        let (mut depth, mut start) = (0usize, 0usize);
        for (i, c) in group.char_indices() {
            match c {
                '{' => depth += 1,
                '}' if depth == 0 => {
                    out.insert(ident(group[start..i].trim_start()));
                    break;
                }
                '}' => depth -= 1,
                ',' if depth == 0 => {
                    out.insert(ident(group[start..i].trim_start()));
                    start = i + 1;
                }
                _ => {}
            }
        }
    }
    out.remove("");
    out
}

/// Each record item or whole-record read that a file under `src/ai/` names outside its tests and comments.
fn ai_record_reach(files: &[(String, String)]) -> Vec<(String, String)> {
    let mut out = vec![];
    for (path, text) in files.iter().filter(|(path, _)| path.starts_with(AI_DIR)) {
        let text: String = code(path, text)
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let text = text.as_str();
        for item in record_items(text).into_iter().filter(|i| !RECORD_ITEMS.contains(&i.as_str())) {
            out.push((path.clone(), item));
        }
        for (module, read) in RECORD_READS {
            let allowed = RECORD_READERS.contains(&(path.as_str(), *read));
            if !allowed && items_after(text, &format!("{module}::")).contains(*read) {
                out.push((path.clone(), format!("{module}::{read}")));
            }
        }
    }
    out
}

#[test]
fn ai_reaches_records_only_through_listed_modules() {
    let files = ai_files();
    assert!(files.iter().any(|(path, text)| path == "src/ai/tools/book.rs" && text.contains("records::{")));
    assert_eq!(ai_record_reach(&files), Vec::<(String, String)>::new());
    let file = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let caught = [
        file(
            "src/ai/a.rs",
            "use crate::records::{\n    Batch,\n    customers::{self, Customer},\n    money,\n};",
        ),
        file("src/ai/b.rs", "let all = crate::records::reports::book(db)?;"),
        file("src/ai/c.rs", "let policies = money::load(db)?;"),
        file("src/ai/d.rs", "fn f() {}\n#[cfg(test)]\nmod tests { use crate::records::customers; }"),
        file(
            "src/ai/e.rs",
            "use crate::records::{tasks::{self, due, list}, matching};\nlet t = list(db, None, true, now)?;",
        ),
        file("src/ai/f.rs", "let names = assistant::labels(db, \"customer\", &ids)?;"),
        file("src/ai/insights.rs", "let found = assistant::labels(db, kind, &ids)?;"),
        file("src/ai/g.rs", "let plans = matching::for_customer(db, Some(id), year, day)?;"),
        file("src/ai/h.rs", "/// The logic of `cms::find`, on the projection.\nfn find() {}"),
    ];
    assert_eq!(
        ai_record_reach(&caught),
        [
            ("src/ai/a.rs".to_owned(), "customers".to_owned()),
            ("src/ai/b.rs".to_owned(), "reports".to_owned()),
            ("src/ai/c.rs".to_owned(), "money::load".to_owned()),
            ("src/ai/e.rs".to_owned(), "tasks::list".to_owned()),
            ("src/ai/f.rs".to_owned(), "assistant::labels".to_owned()),
            ("src/ai/g.rs".to_owned(), "matching::for_customer".to_owned()),
        ]
    );
}
