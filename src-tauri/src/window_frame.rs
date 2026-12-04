//! Remembers where the window was and how big, across launches and locks.
//!
//! The frame holds no client data, so it lives in a small JSON file next to the vault, not in it.
//! All numbers are logical points, which is how macOS places windows across displays.
//!
//! `x` and `y` are the outer frame's top left, title bar included, and `width` and `height` the
//! content size. `inset` is how far the content starts below the outer top. On macOS the runtime
//! moves a new window's outer frame to the builder's position, so restoring passes `x` and `y` as
//! they are. The inset only matters for fitting the whole outer frame inside a work area.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        mpsc::{self, RecvTimeoutError, Sender},
    },
    thread,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Monitor, WebviewWindow, WebviewWindowBuilder, WindowEvent, Wry};

pub const DEFAULT_SIZE: (f64, f64) = (1280.0, 820.0);
pub const MIN_SIZE: (f64, f64) = (960.0, 640.0);
const FILE: &str = "window.json";
/// Moving and resizing send many events. Write once they settle.
const SETTLE: Duration = Duration::from_millis(500);
/// How much of a saved frame must still be on a display for it to be used as it is.
const MIN_VISIBLE: (f64, f64) = (120.0, 60.0);
/// The macOS title bar height, for frames that don't know their own.
const TITLE_BAR: f64 = 28.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub maximized: bool,
    #[serde(default)]
    pub fullscreen: bool,
    /// Title bar height. Older files have none, which costs one title bar of drift once.
    #[serde(default)]
    pub inset: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    fn overlap(&self, other: &Rect) -> (f64, f64) {
        let w = (self.x + self.width).min(other.x + other.width) - self.x.max(other.x);
        let h = (self.y + self.height).min(other.y + other.height) - self.y.max(other.y);
        (w.max(0.0), h.max(0.0))
    }
}

impl Frame {
    fn rect(&self) -> Rect {
        Rect { x: self.x, y: self.y, width: self.width, height: self.height }
    }

    fn usable(&self) -> bool {
        [self.x, self.y, self.width, self.height, self.inset].iter().all(|n| n.is_finite())
            && self.width > 0.0
            && self.height > 0.0
            && self.inset >= 0.0
            && self.inset < self.height
    }

    /// The height to reserve above the content. A frame saved before insets were noted has none.
    fn title_bar(&self) -> f64 {
        if self.inset > 0.0 { self.inset } else { TITLE_BAR }
    }
}

/// Reads a saved frame. A missing, corrupt or nonsensical file means no frame.
pub fn parse(text: Option<&str>) -> Option<Frame> {
    let frame: Frame = serde_json::from_str(text?).ok()?;
    frame.usable().then_some(frame)
}

/// Clamps a size to at least the minimum and at most the work area. The work area wins on a
/// display smaller than the minimum.
fn clamp_size(width: f64, height: f64, area: &Rect) -> (f64, f64) {
    (width.max(MIN_SIZE.0).min(area.width), height.max(MIN_SIZE.1).min(area.height))
}

/// The work area left for the content once the title bar has its room.
fn below_title_bar(area: &Rect, title_bar: f64) -> Rect {
    Rect { height: (area.height - title_bar).max(0.0), ..*area }
}

/// The default size with its outer frame centred in the work area.
fn centered(area: &Rect, inset: f64) -> Frame {
    let (width, height) = clamp_size(DEFAULT_SIZE.0, DEFAULT_SIZE.1, &below_title_bar(area, inset));
    Frame {
        x: (area.x + (area.width - width) / 2.0).round(),
        y: (area.y + (area.height - height - inset) / 2.0).round(),
        width,
        height,
        maximized: false,
        fullscreen: false,
        inset,
    }
}

/// Where the window opens. `areas` are the work areas of the connected displays, main display
/// first. Returns None when no display is known, so the caller centres the default size itself.
pub fn place(saved: Option<Frame>, areas: &[Rect]) -> Option<Frame> {
    let main = areas.first()?;
    let Some(saved) = saved else { return Some(centered(main, TITLE_BAR)) };
    let best = areas
        .iter()
        .map(|area| (area, saved.rect().overlap(area)))
        .filter(|(_, (w, h))| *w >= MIN_VISIBLE.0.min(saved.width) && *h >= MIN_VISIBLE.1.min(saved.height))
        .max_by(|a, b| (a.1.0 * a.1.1).total_cmp(&(b.1.0 * b.1.1)));
    let Some((area, _)) = best else {
        // Its display is gone. Start fresh on the main one, and drop the old zoom too.
        return Some(centered(main, saved.title_bar()));
    };
    // The title bar takes part of the work area's height too, so the whole outer frame fits.
    let title_bar = saved.title_bar();
    let (width, height) = clamp_size(saved.width, saved.height, &below_title_bar(area, title_bar));
    // Pull it fully inside the work area it is mostly on.
    let x = saved.x.min(area.x + area.width - width).max(area.x);
    let y = saved.y.min(area.y + area.height - height - title_bar).max(area.y);
    Some(Frame { x, y, width, height, ..saved })
}

fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

pub fn load(dir: &Path) -> Option<Frame> {
    parse(fs::read_to_string(path(dir)).ok().as_deref())
}

/// Only call this through `persist`, which keeps writes one at a time.
fn write(dir: &Path, frame: &Frame) {
    let Ok(text) = serde_json::to_string(frame) else { return };
    let tmp = dir.join(format!("{FILE}.tmp"));
    // A frame that fails to save only means the next window opens at the old place.
    if fs::write(&tmp, text).is_ok() {
        let _ = fs::rename(&tmp, path(dir));
    }
}

/// The last frame seen. Kept here so a maximized window still remembers its normal size.
static LAST: Mutex<Option<Frame>> = Mutex::new(None);
/// Held for each write, so two writers never share the temporary file.
static WRITING: Mutex<()> = Mutex::new(());
static WRITER: OnceLock<Mutex<Sender<(WebviewWindow, PathBuf)>>> = OnceLock::new();

fn last() -> std::sync::MutexGuard<'static, Option<Frame>> {
    LAST.lock().unwrap_or_else(|e| e.into_inner())
}

/// Writes the newest frame seen. Each write reads `LAST` while it holds the write lock, so a
/// write that waited its turn writes what is newest then, never an older copy.
fn persist(dir: &Path) {
    let _writing = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let frame = *last();
    if let Some(frame) = frame {
        write(dir, &frame);
    }
}

/// Notes the frame once the events stop for a moment. Zooming and full screen animate through
/// many sizes before the window reports the new state, so reading on each event could save a
/// size from the middle of the animation as the normal frame. Reading after the events settle
/// sees the end state.
fn writer() -> Sender<(WebviewWindow, PathBuf)> {
    let sender = WRITER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<(WebviewWindow, PathBuf)>();
        thread::spawn(move || {
            while let Ok(mut job) = rx.recv() {
                loop {
                    match rx.recv_timeout(SETTLE) {
                        Ok(next) => job = next,
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                let (window, dir) = job;
                // Read the window on the main thread and write here, holding no lock while
                // waiting for it.
                let (done, seen) = mpsc::channel();
                let watched = window.clone();
                let sent = window.run_on_main_thread(move || {
                    let _ = done.send(capture(&watched).is_some());
                });
                if sent.is_ok() && seen.recv() == Ok(true) {
                    persist(&dir);
                }
            }
        });
        Mutex::new(tx)
    });
    sender.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Reads the window's frame now. A minimized window keeps what was seen before.
/// Call it on the main thread, where the window answers without waiting.
fn capture(window: &WebviewWindow) -> Option<Frame> {
    if window.is_minimized().unwrap_or(false) {
        return None;
    }
    let maximized = window.is_maximized().ok()?;
    let fullscreen = window.is_fullscreen().ok()?;
    let scale = window.scale_factor().ok()?;
    let at = window.outer_position().ok()?.to_logical::<f64>(scale);
    let content = window.inner_position().ok()?.to_logical::<f64>(scale);
    let size = window.inner_size().ok()?.to_logical::<f64>(scale);
    let mut guard = last();
    let frame = if maximized || fullscreen {
        // Keep the size it returns to, and only note the zoom.
        let before = (*guard)?;
        Frame { maximized, fullscreen, ..before }
    } else {
        Frame {
            x: at.x,
            y: at.y,
            width: size.width,
            height: size.height,
            maximized,
            fullscreen,
            inset: (content.y - at.y).max(0.0),
        }
    };
    frame.usable().then(|| {
        *guard = Some(frame);
        frame
    })
}

/// Saves the frame now, such as before the window is destroyed. On the main thread this runs
/// at once. Elsewhere it is queued behind anything already sent to the window, such as a hide,
/// and the caller does not wait for it.
pub fn save_now(window: &WebviewWindow, dir: &Path) {
    let watched = window.clone();
    let dir = dir.to_path_buf();
    let _ = window.run_on_main_thread(move || {
        if capture(&watched).is_some() {
            persist(&dir);
        }
    });
}

/// Saves the frame whenever the window moves or resizes.
pub fn follow(window: &WebviewWindow, dir: PathBuf) {
    let watched = window.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::Moved(_) | WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
            let _ = writer().send((watched.clone(), dir.clone()));
        }
        // Quitting may not leave time for the delayed write.
        WindowEvent::CloseRequested { .. } => save_now(&watched, &dir),
        _ => {}
    });
}

fn logical_area(monitor: &Monitor) -> Rect {
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    Rect {
        x: f64::from(area.position.x) / scale,
        y: f64::from(area.position.y) / scale,
        width: f64::from(area.size.width) / scale,
        height: f64::from(area.size.height) / scale,
    }
}

/// The smallest the window may be made. A display smaller than `MIN_SIZE` lowers it to what was
/// placed, which already fits the work area, so the window never needs more room than there is.
fn min_size(placed: Option<&Frame>) -> (f64, f64) {
    placed.map_or(MIN_SIZE, |f| (MIN_SIZE.0.min(f.width), MIN_SIZE.1.min(f.height)))
}

/// Sets where the new window opens, from the saved frame and the displays connected now.
pub fn restore<'a>(
    app: &AppHandle,
    dir: &Path,
    builder: WebviewWindowBuilder<'a, Wry, AppHandle>,
) -> WebviewWindowBuilder<'a, Wry, AppHandle> {
    let saved = load(dir);
    let primary = app.primary_monitor().ok().flatten();
    let mut monitors = app.available_monitors().unwrap_or_default();
    if let Some(main) = &primary {
        // Main display first, so a fresh frame lands there.
        if let Some(at) =
            monitors.iter().position(|m| m.position() == main.position() && m.size() == main.size())
        {
            monitors.swap(0, at);
        } else {
            monitors.insert(0, main.clone());
        }
    }
    let areas: Vec<Rect> = monitors.iter().map(logical_area).collect();
    let placed = place(saved, &areas);
    let (min_width, min_height) = min_size(placed.as_ref());
    let builder = builder.min_inner_size(min_width, min_height);
    let Some(frame) = placed else {
        return builder.inner_size(DEFAULT_SIZE.0, DEFAULT_SIZE.1).center();
    };
    *last() = Some(Frame { maximized: false, fullscreen: false, ..frame });
    // The runtime moves the outer frame to this point once the window is built.
    builder
        .inner_size(frame.width, frame.height)
        .position(frame.x, frame.y)
        .maximized(frame.maximized)
        .fullscreen(frame.fullscreen)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAPTOP: Rect = Rect { x: 0.0, y: 25.0, width: 1512.0, height: 920.0 };
    const SIDE: Rect = Rect { x: 1512.0, y: -200.0, width: 2560.0, height: 1415.0 };

    fn frame(x: f64, y: f64, width: f64, height: f64) -> Frame {
        Frame { x, y, width, height, maximized: false, fullscreen: false, inset: 0.0 }
    }

    #[test]
    fn missing_or_corrupt_files_mean_no_frame() {
        assert_eq!(parse(None), None);
        assert_eq!(parse(Some("")), None);
        assert_eq!(parse(Some("{not json")), None);
        assert_eq!(parse(Some(r#"{"x":1,"y":2}"#)), None);
        assert_eq!(parse(Some(r#"{"x":1,"y":2,"width":0,"height":700}"#)), None);
        assert_eq!(parse(Some(r#"{"x":1,"y":2,"width":-5,"height":700}"#)), None);
        assert_eq!(parse(Some(r#"[1,2,3]"#)), None);
        assert_eq!(parse(Some(r#"{"x":1,"y":2,"width":900,"height":700,"inset":-3}"#)), None);
        assert_eq!(parse(Some(r#"{"x":1,"y":2,"width":900,"height":700,"inset":700}"#)), None);
        assert_eq!(
            parse(Some(r#"{"x":10,"y":40,"width":1000,"height":700}"#)),
            Some(frame(10.0, 40.0, 1000.0, 700.0)),
            "older files without the zoom flags still load"
        );
    }

    #[test]
    fn a_saved_file_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()), None);
        let saved = Frame { maximized: true, ..frame(1600.0, 0.0, 1400.0, 900.0) };
        write(dir.path(), &saved);
        assert_eq!(load(dir.path()), Some(saved));
        fs::write(path(dir.path()), "garbage").unwrap();
        assert_eq!(load(dir.path()), None);
    }

    #[test]
    fn no_saved_frame_centres_the_default_on_the_main_display() {
        let placed = place(None, &[LAPTOP, SIDE]).unwrap();
        // The outer frame, title bar included, is what is centred.
        assert_eq!(placed, Frame { inset: 28.0, ..frame(116.0, 61.0, 1280.0, 820.0) });
        assert_eq!(place(None, &[]), None);
    }

    #[test]
    fn a_frame_that_fits_is_kept() {
        let saved = Frame { fullscreen: true, ..frame(1700.0, 100.0, 1400.0, 900.0) };
        assert_eq!(place(Some(saved), &[LAPTOP, SIDE]), Some(saved));
    }

    #[test]
    fn an_unplugged_display_falls_back_to_the_default() {
        let saved = Frame { maximized: true, ..frame(1700.0, 100.0, 1400.0, 900.0) };
        assert_eq!(place(Some(saved), &[LAPTOP]), place(None, &[LAPTOP]));
        // Barely a sliver left on screen counts as gone too.
        let edge = frame(1480.0, 100.0, 1200.0, 800.0);
        assert_eq!(place(Some(edge), &[LAPTOP]), place(None, &[LAPTOP]));
    }

    #[test]
    fn sizes_are_clamped_and_pulled_inside() {
        // Too small grows to the minimum.
        assert_eq!(
            place(Some(frame(50.0, 60.0, 400.0, 300.0)), &[LAPTOP]),
            Some(frame(50.0, 60.0, 960.0, 640.0))
        );
        // Too big shrinks to the work area, less a title bar, and moves into it.
        assert_eq!(
            place(Some(frame(-100.0, 0.0, 3000.0, 2000.0)), &[LAPTOP]),
            Some(frame(0.0, 25.0, 1512.0, 892.0))
        );
        // Hanging off the right edge moves back.
        assert_eq!(
            place(Some(frame(1000.0, 100.0, 1000.0, 700.0)), &[LAPTOP]),
            Some(frame(512.0, 100.0, 1000.0, 700.0))
        );
    }

    #[test]
    fn a_frame_across_two_displays_goes_to_the_one_it_is_mostly_on() {
        let saved = frame(1300.0, 100.0, 1200.0, 800.0);
        assert_eq!(place(Some(saved), &[LAPTOP, SIDE]), Some(frame(1512.0, 100.0, 1200.0, 800.0)));
    }

    #[test]
    fn a_display_smaller_than_the_minimum_wins() {
        let small = Rect { x: 0.0, y: 0.0, width: 800.0, height: 600.0 };
        assert_eq!(
            place(Some(frame(0.0, 0.0, 1280.0, 820.0)), &[small]),
            Some(frame(0.0, 0.0, 800.0, 572.0)),
            "a frame without an inset still leaves room for a title bar"
        );
        let saved = Frame { inset: 32.0, ..frame(0.0, 0.0, 1280.0, 820.0) };
        assert_eq!(
            place(Some(saved), &[small]),
            Some(Frame { inset: 32.0, ..frame(0.0, 0.0, 800.0, 568.0) })
        );
        assert_eq!(place(None, &[small]), Some(Frame { inset: 28.0, ..frame(0.0, 0.0, 800.0, 572.0) }));
    }

    #[test]
    fn the_minimum_size_never_exceeds_a_small_display() {
        assert_eq!(min_size(None), MIN_SIZE, "no display known keeps the usual minimum");
        assert_eq!(min_size(place(None, &[LAPTOP]).as_ref()), MIN_SIZE);
        let small = Rect { x: 0.0, y: 0.0, width: 800.0, height: 600.0 };
        assert_eq!(min_size(place(None, &[small]).as_ref()), (800.0, 572.0));
        // A title bar leaves less height for the content.
        let saved = Frame { inset: 28.0, ..frame(0.0, 0.0, 1280.0, 820.0) };
        assert_eq!(min_size(place(Some(saved), &[small]).as_ref()), (800.0, 572.0));
        let wide = Rect { x: 0.0, y: 0.0, width: 1280.0, height: 600.0 };
        assert_eq!(min_size(place(None, &[wide]).as_ref()), (960.0, 572.0));
    }

    #[test]
    fn restoring_puts_the_outer_frame_back_where_it_was() {
        // Saved from a titled window: outer top at 100, content 28 points lower.
        let saved = Frame { inset: 28.0, ..frame(200.0, 100.0, 1000.0, 700.0) };
        let placed = place(Some(saved), &[LAPTOP]).unwrap();
        assert_eq!(placed, saved);
        // The builder gets the outer origin as it is, and the runtime puts the outer top there.
        assert_eq!((placed.x, placed.y), (200.0, 100.0), "no drift by the title bar height");
        // Saving the restored window again gives the same frame, so repeated restores don't creep.
        assert_eq!(place(Some(placed), &[LAPTOP]), Some(placed));
    }

    #[test]
    fn the_title_bar_counts_when_pulling_inside() {
        // Content reaching the bottom edge moves up by the title bar too.
        let saved = Frame { inset: 28.0, ..frame(100.0, 300.0, 1000.0, 700.0) };
        assert_eq!(
            place(Some(saved), &[LAPTOP]),
            Some(Frame { inset: 28.0, ..frame(100.0, 217.0, 1000.0, 700.0) })
        );
        // A frame taller than the work area leaves room for the title bar.
        let tall = Frame { inset: 28.0, ..frame(0.0, 25.0, 1000.0, 2000.0) };
        assert_eq!(
            place(Some(tall), &[LAPTOP]),
            Some(Frame { inset: 28.0, ..frame(0.0, 25.0, 1000.0, 892.0) })
        );
    }
}
