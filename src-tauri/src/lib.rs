// The Nura assistant. Nothing outside it reads it yet.
#[cfg_attr(not(test), allow(dead_code))]
mod ai;
mod app;
mod error;
// The golden and red-team evals (ticket 20): tests, and the live driver in an `evals` build.
#[cfg(any(test, feature = "evals"))]
#[cfg_attr(not(test), allow(dead_code))]
mod eval;
mod lifecycle;
#[cfg(test)]
mod privacy;
mod records;
mod reminders;
mod scan;
// The Mac and iOS run the iCloud transport once the user turns sync on. Parts of it only tests and the
// two-Mac check (`live`) call.
#[cfg_attr(not(test), allow(dead_code))]
mod sync;
mod vault;
#[cfg(desktop)]
mod window_frame;

use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use app::{LongWork, Shared};
#[cfg(desktop)]
use tauri::menu::{Menu, MenuItem, MenuItemKind, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::DialogExt;
use vault::Vault;

static HANDLE: OnceLock<AppHandle> = OnceLock::new();

#[cfg(target_os = "ios")]
unsafe extern "C" {
    fn ns_key_commands();
    // SAFETY: matches swift/ios/Session.swift. Takes a number and keeps nothing.
    fn ns_cover(state: i32);
}

/// The time away from the foreground, for the lock's grace period.
static AWAY: Mutex<lifecycle::Away> = Mutex::new(lifecycle::Away::new());

#[cfg(desktop)]
fn lock(app: &AppHandle) {
    let shared = Arc::clone(&app.state::<Arc<Shared>>());
    shared.epoch.fetch_add(1, Ordering::SeqCst);
    // Running assistant turns stop at once: the Swift task is cancelled and nothing more is stored.
    ai::transport::cancel_all();
    records::protected::on_lock();
    scan::on_lock();
    records::documents::dropped(None);
    drop_mail(app);
    // Cover before anything slow. This does not depend on page code.
    for window in app.webview_windows().values() {
        let _ = window.hide();
    }
    // The next window opens where this one is. A hidden window still reports its frame, and
    // off the main thread this is queued behind the hide without waiting for it.
    if let Ok(dir) = data_dir(app) {
        for window in app.webview_windows().values() {
            window_frame::save_now(window, &dir);
        }
    }
    let app = app.clone();
    thread::spawn(move || {
        shared.vault().lock();
        // Again, because a copy that had already started can finish before the vault closes.
        records::protected::on_lock();
        scan::on_lock();
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            let old: Vec<_> = handle.webview_windows().into_values().collect();
            if open_window(&handle).is_err() {
                return handle.exit(1);
            }
            for window in old {
                let _ = window.destroy();
            }
        });
    });
}

/// Deletes the reports waiting for the mail app and closes a compose sheet (spec §7.7).
fn drop_mail(app: &AppHandle) {
    if let Ok(dir) = data_dir(app) {
        records::reports::email::on_lock(&dir);
    }
}

/// iOS has one webview that must stay, so locking covers it with a native view, locks the vault and reloads
/// the page in place. The cover comes off once the reload finished (`open_window`).
#[cfg(mobile)]
fn lock(app: &AppHandle) {
    begin_lock(app);
    let app = app.clone();
    thread::spawn(move || {
        let shared = Arc::clone(&app.state::<Arc<Shared>>());
        finish_lock(&app, shared.vault());
    });
}

/// The steps of a lock that must not wait for the vault.
#[cfg(mobile)]
fn begin_lock(app: &AppHandle) {
    let shared = app.state::<Arc<Shared>>();
    shared.epoch.fetch_add(1, Ordering::SeqCst);
    ai::transport::cancel_all();
    records::protected::on_lock();
    scan::on_lock();
    records::documents::dropped(None);
    drop_mail(app);
    // Cover before anything slow. Neither depends on page code.
    #[cfg(target_os = "ios")]
    // SAFETY: see the declaration.
    unsafe {
        ns_cover(1)
    };
    for window in app.webview_windows().values() {
        let _ = window.eval("document.documentElement.style.visibility = 'hidden'");
    }
}

#[cfg(mobile)]
fn finish_lock(app: &AppHandle, mut vault: std::sync::MutexGuard<'_, Vault>) {
    vault.lock();
    drop(vault);
    // Again, because a copy that had already started can finish before the vault closes.
    records::protected::on_lock();
    scan::on_lock();
    records::handoff::clear();
    for window in app.webview_windows().values() {
        let _ = window.eval("location.replace('/')");
    }
}

/// iOS is about to suspend the app, so the vault locks before this returns. A call that holds the vault
/// gets a moment to finish; after that the lock happens as soon as it lets go.
#[cfg(mobile)]
fn lock_before_suspend(app: &AppHandle) {
    let shared = Arc::clone(&app.state::<Arc<Shared>>());
    if shared.vault.try_lock().is_ok_and(|vault| vault.require_open().is_err()) {
        return;
    }
    begin_lock(app);
    let until = Instant::now() + Duration::from_secs(3);
    loop {
        match shared.vault.try_lock() {
            Ok(vault) => return finish_lock(app, vault),
            Err(std::sync::TryLockError::Poisoned(vault)) => return finish_lock(app, vault.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) if Instant::now() < until => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(std::sync::TryLockError::WouldBlock) => break,
        }
    }
    let app = app.clone();
    thread::spawn(move || finish_lock(&app, shared.vault()));
}

/// Locks unless the vault is already locked.
fn lock_if_open(app: &AppHandle) {
    let shared = Arc::clone(&app.state::<Arc<Shared>>());
    // Raise this first, so an unlock that is about to take the vault undoes itself.
    shared.epoch.fetch_add(1, Ordering::SeqCst);
    // Never wait here: the main thread delivers this, and an unlock may hold the vault.
    if shared.vault.try_lock().is_ok_and(|vault| vault.require_open().is_err()) {
        return;
    }
    lock(app);
}

/// The platform's lifecycle events (`lifecycle::Event`). The Mac sends only "lock now".
extern "C" fn on_session_end(code: i32) {
    let Some(app) = HANDLE.get() else { return };
    let Some(event) = lifecycle::Event::from_code(code) else { return };
    if event == lifecycle::Event::Leaving {
        // Forms save their drafts now (`form.svelte.ts`), while the page still runs. Fixed script.
        for window in app.webview_windows().values() {
            let _ = window.eval("document.dispatchEvent(new CustomEvent('app-leaving'))");
        }
    }
    let grace = records::settings::lock_grace();
    let action = AWAY.lock().unwrap_or_else(|e| e.into_inner()).on(event, grace, Instant::now());
    match action {
        lifecycle::Action::Nothing => {}
        #[cfg(mobile)]
        lifecycle::Action::Lock if event == lifecycle::Event::Expiring => lock_before_suspend(app),
        lifecycle::Action::Lock => lock_if_open(app),
        lifecycle::Action::LockAfter { away, after } => {
            let app = app.clone();
            thread::spawn(move || {
                thread::sleep(after);
                if AWAY.lock().unwrap_or_else(|e| e.into_inner()).due(away) {
                    lock_if_open(&app);
                }
            });
        }
    }
}

// SAFETY: this matches swift/ios/Drop.swift. Swift keeps the callback for the life of the app.
#[cfg(target_os = "ios")]
unsafe extern "C" {
    fn ns_drop_watch(callback: extern "C" fn(i32, *const std::os::raw::c_char));
}

/// Files dragged onto the iPad window. Swift copied them to a temporary folder and sends their
/// paths as a JSON array. The page hears the same `files-drag` events as on the Mac.
#[cfg(target_os = "ios")]
extern "C" fn on_files_drag(state: i32, paths: *const std::os::raw::c_char) {
    let Some(app) = HANDLE.get() else { return };
    let state = match state {
        0 => "over",
        2 => {
            let text = unsafe { std::ffi::CStr::from_ptr(paths) }.to_string_lossy();
            let paths: Vec<PathBuf> = serde_json::from_str(&text).unwrap_or_default();
            records::documents::take_drop(&app.state::<Arc<Shared>>(), paths)
        }
        _ => "leave",
    };
    for window in app.webview_windows().values() {
        records::documents::tell_drag(window, state);
    }
}

/// The page may move only within the app itself.
fn allowed(url: &tauri::Url) -> bool {
    matches!((url.scheme(), url.host_str()), ("tauri", Some("localhost")))
        || (cfg!(debug_assertions)
            && url.scheme() == "http"
            && url.host_str() == Some("localhost")
            && url.port() == Some(1420))
}

fn open_window(app: &AppHandle) -> tauri::Result<()> {
    let number = app.state::<Arc<Shared>>().window.fetch_add(1, Ordering::SeqCst);
    let dir = data_dir(app)?;
    let builder = WebviewWindowBuilder::new(app, format!("main-{number}"), WebviewUrl::default())
        .title("Nura")
        .incognito(true)
        .on_navigation(allowed)
        .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny);
    #[cfg(desktop)]
    {
        let window = window_frame::restore(app, &dir, builder).build()?;
        window_frame::follow(&window, dir);
    }
    #[cfg(mobile)]
    {
        let _ = dir;
        // A lock reloads the page under a native cover, which comes off once the lock screen loaded.
        builder
            .on_page_load(|_, payload| {
                if payload.event() == tauri::webview::PageLoadEvent::Finished {
                    #[cfg(target_os = "ios")]
                    // SAFETY: see the declaration.
                    unsafe {
                        ns_cover(0)
                    };
                }
            })
            .build()?;
    }
    Ok(())
}

/// Menu commands that the page carries out: id, label, shortcut and the menu they are in.
/// The page decides what each one means there, such as which form to save.
#[cfg(desktop)]
const COMMANDS: &[(&str, &str, Option<&str>, &str)] = &[
    ("new", "New", Some("Cmd+N"), "File"),
    // A sheet over the page. Lock keeps Ctrl+Cmd+L.
    ("log", "Log Activity…", Some("Cmd+L"), "File"),
    ("save", "Save", Some("Cmd+S"), "File"),
    // Command-Z stays with text. The page uses it for records when no field is being edited.
    ("undo", "Undo Last Change", None, "Edit"),
    ("find", "Find", Some("Cmd+F"), "Edit"),
    ("settings", "Settings…", Some("Cmd+,"), "Nura"),
];

#[cfg(desktop)]
fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let menu = Menu::default(app)?;
    let name = &app.package_info().name;
    for item in menu.items()? {
        let MenuItemKind::Submenu(submenu) = item else { continue };
        let title = submenu.text()?;
        let title = if title == *name { "Nura" } else { title.as_str() };
        for (at, (id, label, shortcut, _)) in COMMANDS.iter().filter(|c| c.3 == title).enumerate() {
            let item = MenuItem::with_id(app, *id, *label, true, *shortcut)?;
            match title {
                "Edit" => submenu.append(&item)?,
                // Below About, and above Close.
                _ => submenu.insert(&item, at + usize::from(title == "Nura"))?,
            }
        }
        if title == "Edit" {
            submenu.insert(&PredefinedMenuItem::separator(app)?, submenu.items()?.len() - 2)?;
        }
    }
    let lock = MenuItem::with_id(app, "lock", "Lock Nura", true, Some("Ctrl+Cmd+L"))?;
    menu.append(&Submenu::with_items(app, "Vault", true, &[&lock])?)?;
    Ok(menu)
}

/// Tells the page about a menu command. `name` is one of our own fixed words.
#[cfg(desktop)]
fn tell_page(window: &tauri::WebviewWindow, name: &'static str) {
    let _ = window
        .eval(format!("document.dispatchEvent(new CustomEvent('app-command', {{ detail: '{name}' }}))"));
}

/// Closing asks the page first, so a changed form can ask about its changes. The page says it
/// heard each request with `window_close_heard` before it asks anything. A second try within this
/// time of a request the page never heard always closes, so a page that does not answer can't keep
/// the window open. A page that heard it is asking the user, so a second try just asks again.
const CLOSE_AGAIN: Duration = Duration::from_secs(5);
/// How many close requests the page was told about, and the newest one it heard.
static CLOSE_ASKED: AtomicU64 = AtomicU64::new(0);
static CLOSE_HEARD: AtomicU64 = AtomicU64::new(0);
/// When the newest request was sent. Its lock also keeps close requests one at a time.
#[cfg_attr(mobile, allow(dead_code))]
static CLOSE_AT: Mutex<Option<Instant>> = Mutex::new(None);

/// True when the page should be asked, false when the window should close now.
#[cfg_attr(mobile, allow(dead_code))]
fn ask_before_close(open: bool, asked: u64, heard: u64, at: Option<Instant>, now: Instant) -> bool {
    let unanswered = heard < asked && at.is_some_and(|at| now.duration_since(at) <= CLOSE_AGAIN);
    open && !unanswered
}

/// The page got the newest close request and is handling it.
#[tauri::command]
fn window_close_heard() {
    CLOSE_HEARD.store(CLOSE_ASKED.load(Ordering::SeqCst), Ordering::SeqCst);
}

/// The page has no unsaved changes left, or the user decided about them.
#[tauri::command]
fn window_close(window: tauri::WebviewWindow) -> error::Result<()> {
    window.destroy().map_err(|_| error::AppError::Storage)
}

fn data_dir(app: &AppHandle) -> tauri::Result<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(dir) = std::env::var_os("NURA_DATA_DIR") {
        return Ok(dir.into());
    }
    app.path().app_data_dir()
}

/// The `nura-mcp` helper (src/bin/nura-mcp.rs): MCP on stdio, relayed to the running app.
#[cfg(target_os = "macos")]
pub fn mcp_helper() {
    ai::mcp::helper::main()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        // For Rust only. The capability file grants pages none of its commands.
        .plugin(tauri_plugin_dialog::init())
        .on_window_event(|window, event| {
            match event {
                tauri::WindowEvent::DragDrop(event) => records::documents::on_drag(window, event),
                // Closing is a desktop event. iOS never sends it.
                #[cfg(desktop)]
                tauri::WindowEvent::CloseRequested { api, .. } => {
                    let shared = window.state::<Arc<Shared>>();
                    // A busy vault counts as open.
                    let open = shared.vault.try_lock().map_or(true, |v| v.require_open().is_ok());
                    let mut at = CLOSE_AT.lock().unwrap_or_else(|e| e.into_inner());
                    let (asked, heard) =
                        (CLOSE_ASKED.load(Ordering::SeqCst), CLOSE_HEARD.load(Ordering::SeqCst));
                    let now = Instant::now();
                    if ask_before_close(open, asked, heard, *at, now)
                        && let Some(page) = window.get_webview_window(window.label())
                    {
                        CLOSE_ASKED.store(asked + 1, Ordering::SeqCst);
                        *at = Some(now);
                        api.prevent_close();
                        tell_page(&page, "close");
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(include!(concat!(env!("OUT_DIR"), "/handler.rs")))
        .setup(|app| {
            let handle = app.handle().clone();
            let vault = match Vault::new(data_dir(&handle)?) {
                Ok(vault) => vault,
                Err(error::AppError::Busy) => {
                    // Without a window or a vault there is nothing to do but say so and quit.
                    handle
                        .dialog()
                        .message("Nura is already open. Quit the other copy first.")
                        .title("Nura")
                        .show(move |_| handle.exit(1));
                    return Ok(());
                }
                Err(error) => return Err(format!("{error:?}").into()),
            };
            let shared = Arc::new(Shared {
                vault: Mutex::new(vault),
                activity: Mutex::new(Instant::now()),
                epoch: AtomicU64::new(0),
                window: AtomicU64::new(0),
            });
            // The vault can't be read while the device is locked; `sync/` can (iOS only). It visits every
            // file once, so it runs beside the launch.
            let root = data_dir(&handle)?;
            // Reports a crash or a quit left waiting for the mail app.
            records::reports::email::clear(&root);
            thread::spawn(move || vault::protect::app_folder(&root));
            app.manage(Arc::clone(&shared));
            let _ = HANDLE.set(handle.clone());
            // Other AI apps reach the MCP-offered tools through `nura-mcp` and this socket (spec §9.2).
            #[cfg(target_os = "macos")]
            ai::mcp::start(&data_dir(&handle)?, Arc::clone(&shared), handle.clone());
            #[cfg(desktop)]
            app.set_menu(build_menu(&handle)?)?;
            #[cfg(desktop)]
            app.on_menu_event(|app, event| {
                if let Some((id, ..)) = COMMANDS.iter().find(|c| event.id() == c.0) {
                    for window in app.webview_windows().values() {
                        tell_page(window, id);
                    }
                }
                let closed =
                    || app.state::<Arc<Shared>>().vault.try_lock().is_ok_and(|v| v.require_open().is_err());
                if event.id() == "lock" && !closed() {
                    lock(app);
                }
            });
            reminders::start();
            // Nothing runs here until the user turns sync on in Settings.
            #[cfg(target_vendor = "apple")]
            {
                let pages = handle.clone();
                sync::bridge::launch(&data_dir(&handle)?, Arc::clone(&shared), move || {
                    for window in pages.webview_windows().values() {
                        // Fixed script. The page refreshes what it shows, as after a local change.
                        let _ = window.eval("document.dispatchEvent(new CustomEvent('nura-sync'))");
                    }
                });
                #[cfg(all(feature = "live", target_os = "macos"))]
                sync::live::start(Arc::clone(&shared), data_dir(&handle)?);
                #[cfg(all(feature = "evals", target_os = "macos", debug_assertions))]
                eval::live::start(Arc::clone(&shared), data_dir(&handle)?);
            }
            vault::touch::watch_session(on_session_end);
            #[cfg(target_os = "ios")]
            {
                // Files a crash or a quit left behind.
                records::handoff::clear();
                unsafe { ns_drop_watch(on_files_drag) };
            }
            open_window(&handle)?;
            // The iPad keyboard gets the Mac menu's commands.
            #[cfg(target_os = "ios")]
            // SAFETY: a `@_cdecl` function in swift/ios/KeyCommands.swift that takes nothing and keeps nothing.
            unsafe {
                ns_key_commands()
            };
            thread::spawn(move || {
                let mut checked = Instant::now();
                let mut day = records::today();
                loop {
                    thread::sleep(Duration::from_secs(1));
                    if checked.elapsed().as_secs() >= 30 {
                        checked = Instant::now();
                        vault::backup::schedule::tick(&shared);
                        shared.follow_day(&mut day, records::today());
                    }
                    // Both checks share one guard, so a slow unlock can't be judged by an old time.
                    let due = {
                        let vault = shared.vault();
                        vault.require_open().is_ok()
                            && shared.idle() >= records::settings::idle_limit()
                            && !LongWork::holds_idle_lock()
                    };
                    if due {
                        lock(&handle);
                    }
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Nura");
    app.run(|app, event| {
        if let RunEvent::Exit = event
            && let Some(shared) = app.try_state::<Arc<Shared>>()
        {
            shared.vault().lock();
            records::protected::on_lock();
            scan::on_lock();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_asks_and_only_forces_past_a_page_that_never_heard() {
        let start = Instant::now();
        let later = |s| start + Duration::from_secs(s);
        assert!(!ask_before_close(false, 0, 0, None, start), "a locked window closes");
        assert!(ask_before_close(true, 0, 0, None, start), "the first try asks");
        // Request 1 went out at `start` and the page never said it heard it.
        assert!(!ask_before_close(true, 1, 0, Some(start), later(2)), "a page that does not answer");
        assert!(ask_before_close(true, 1, 0, Some(start), later(6)), "asks again after a while");
        // The page heard it and is asking the user, such as after Keep editing.
        assert!(ask_before_close(true, 1, 1, Some(start), later(1)), "never forced past the page");
        assert!(ask_before_close(true, 3, 3, Some(start), later(60)));
        assert!(!ask_before_close(false, 1, 1, Some(start), later(1)));
    }

    #[test]
    #[cfg(desktop)]
    fn menu_shortcuts_are_the_standard_ones() {
        let keys: Vec<_> = COMMANDS.iter().filter_map(|c| c.2).collect();
        assert_eq!(keys, ["Cmd+N", "Cmd+L", "Cmd+S", "Cmd+F", "Cmd+,"]);
        let file: Vec<_> = COMMANDS.iter().filter(|c| c.3 == "File").map(|c| c.1).collect();
        assert_eq!(file, ["New", "Log Activity…", "Save"]);
        // The page gets the id inside a script, so it must be a plain word.
        assert!(COMMANDS.iter().all(|c| c.0.bytes().all(|b| b.is_ascii_lowercase())));
    }

    /// The body of a function in this file, up to the next one.
    fn body_of(name: &str) -> &'static str {
        let text = include_str!("lib.rs");
        let start = text.find(&format!("fn {name}(")).unwrap();
        let rest = &text[start..];
        &rest[..rest[3..].find("\nfn ").map_or(rest.len(), |end| end + 3)]
    }

    #[test]
    fn every_lock_and_the_launch_delete_reports_waiting_for_mail() {
        // Desktop `lock` and mobile `begin_lock` are the steps that drop a file drop, so they drop mail too.
        for name in ["lock", "begin_lock"] {
            let body = body_of(name);
            assert!(body.contains("documents::dropped(None);\n    drop_mail(app);"), "{name}");
        }
        assert!(body_of("drop_mail").contains("email::on_lock(&dir)"));
        assert!(body_of("run").contains("email::clear(&root);"));
    }

    #[test]
    fn navigation_stays_inside_the_app() {
        let ok = |u: &str| allowed(&u.parse().unwrap());
        assert!(ok("tauri://localhost/"));
        for url in [
            "https://example.com/",
            "http://localhost:9999/",
            "https://localhost:1420/",
            "tauri://evil/",
            "file:///etc/passwd",
            "data:text/html,x",
        ] {
            assert!(!ok(url), "{url}");
        }
    }
}
