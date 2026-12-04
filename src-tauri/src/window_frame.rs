//! Remembers where the window was and how big, across launches and locks.
//!
//! The frame holds no client data, so it lives in a small JSON file next to the vault, not in it.
//! All numbers are logical points, which is how macOS places windows across displays.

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
        [self.x, self.y, self.width, self.height].iter().all(|n| n.is_finite())
            && self.width > 0.0
            && self.height > 0.0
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

fn centered(area: &Rect) -> Frame {
    let (width, height) = clamp_size(DEFAULT_SIZE.0, DEFAULT_SIZE.1, area);
    Frame {
        x: (area.x + (area.width - width) / 2.0).round(),
        y: (area.y + (area.height - height) / 2.0).round(),
        width,
        height,
        maximized: false,
        fullscreen: false,
    }
}

/// Where the window opens. `areas` are the work areas of the connected displays, main display
/// first. Returns None when no display is known, so the caller centres the default size itself.
pub fn place(saved: Option<Frame>, areas: &[Rect]) -> Option<Frame> {
    let main = areas.first()?;
    let Some(saved) = saved else { return Some(centered(main)) };
    let best = areas
        .iter()
        .map(|area| (area, saved.rect().overlap(area)))
        .filter(|(_, (w, h))| *w >= MIN_VISIBLE.0.min(saved.width) && *h >= MIN_VISIBLE.1.min(saved.height))
        .max_by(|a, b| (a.1.0 * a.1.1).total_cmp(&(b.1.0 * b.1.1)));
    let Some((area, _)) = best else {
        // Its display is gone. Start fresh on the main one, and drop the old zoom too.
        return Some(centered(main));
    };
    let (width, height) = clamp_size(saved.width, saved.height, area);
    // Pull it fully inside the work area it is mostly on.
    let x = saved.x.min(area.x + area.width - width).max(area.x);
    let y = saved.y.min(area.y + area.height - height).max(area.y);
    Some(Frame { x, y, width, height, ..saved })
}

fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

pub fn load(dir: &Path) -> Option<Frame> {
    parse(fs::read_to_string(path(dir)).ok().as_deref())
}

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
static WRITER: OnceLock<Mutex<Sender<PathBuf>>> = OnceLock::new();

fn last() -> std::sync::MutexGuard<'static, Option<Frame>> {
    LAST.lock().unwrap_or_else(|e| e.into_inner())
}

/// One thread writes, after the events stop for a moment.
fn writer() -> Sender<PathBuf> {
    let sender = WRITER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<PathBuf>();
        thread::spawn(move || {
            while let Ok(mut dir) = rx.recv() {
                loop {
                    match rx.recv_timeout(SETTLE) {
                        Ok(next) => dir = next,
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                let frame = *last();
                if let Some(frame) = frame {
                    write(&dir, &frame);
                }
            }
        });
        Mutex::new(tx)
    });
    sender.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Reads the window's frame now. A minimized window keeps what was seen before.
fn capture(window: &WebviewWindow) -> Option<Frame> {
    if window.is_minimized().unwrap_or(false) {
        return None;
    }
    let maximized = window.is_maximized().ok()?;
    let fullscreen = window.is_fullscreen().ok()?;
    // Ask the window everything before taking the lock. Off the main thread these calls wait
    // for it, and the main thread may be waiting for this lock in a move event.
    let scale = window.scale_factor().ok()?;
    let at = window.outer_position().ok()?.to_logical::<f64>(scale);
    let size = window.inner_size().ok()?.to_logical::<f64>(scale);
    let mut guard = last();
    let frame = if maximized || fullscreen {
        // Keep the size it returns to, and only note the zoom.
        let before = (*guard)?;
        Frame { maximized, fullscreen, ..before }
    } else {
        Frame { x: at.x, y: at.y, width: size.width, height: size.height, maximized, fullscreen }
    };
    frame.usable().then(|| {
        *guard = Some(frame);
        frame
    })
}

/// Saves the frame right away, such as before the window is destroyed.
pub fn save_now(window: &WebviewWindow, dir: &Path) {
    if let Some(frame) = capture(window) {
        write(dir, &frame);
    }
}

/// Saves the frame whenever the window moves or resizes.
pub fn follow(window: &WebviewWindow, dir: PathBuf) {
    let watched = window.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::Moved(_) | WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
            if capture(&watched).is_some() {
                let _ = writer().send(dir.clone());
            }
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

/// Sets where the new window opens, from the saved frame and the displays connected now.
pub fn restore<'a>(
    app: &AppHandle,
    dir: &Path,
    builder: WebviewWindowBuilder<'a, Wry, AppHandle>,
) -> WebviewWindowBuilder<'a, Wry, AppHandle> {
    let builder = builder.min_inner_size(MIN_SIZE.0, MIN_SIZE.1);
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
    let Some(frame) = place(saved, &areas) else {
        return builder.inner_size(DEFAULT_SIZE.0, DEFAULT_SIZE.1).center();
    };
    *last() = Some(Frame { maximized: false, fullscreen: false, ..frame });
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
        Frame { x, y, width, height, maximized: false, fullscreen: false }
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
        assert_eq!(placed, frame(116.0, 75.0, 1280.0, 820.0));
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
        // Too big shrinks to the work area and moves into it.
        assert_eq!(
            place(Some(frame(-100.0, 0.0, 3000.0, 2000.0)), &[LAPTOP]),
            Some(frame(0.0, 25.0, 1512.0, 920.0))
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
            Some(frame(0.0, 0.0, 800.0, 600.0))
        );
        assert_eq!(place(None, &[small]), Some(frame(0.0, 0.0, 800.0, 600.0)));
    }
}
