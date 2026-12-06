//! The Swift side: opening files, drawing pages, reading text, and devices. Everything stays in memory.

use std::ffi::{CString, c_char, c_void};

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{ink::Gray, pieces::Reading};
use crate::error::{AppError, Reason, Result, invalid};

// SAFETY: these match swift/shared/ScanRead.swift and the two ScanDevices.swift files (macos, ios). Swift
// copies the bytes it is given before returning.
unsafe extern "C" {
    fn ns_scan_free(bytes: *mut u8);
    fn ns_scan_open(bytes: *const u8, len: isize, count: *mut isize) -> *mut c_void;
    fn ns_scan_close(handle: *mut c_void);
    fn ns_scan_page(handle: *mut c_void, index: isize, len: *mut isize) -> *mut u8;
    fn ns_scan_read(bytes: *const u8, len: isize, turn: i32, auto: bool, out_len: *mut isize) -> *mut u8;
    fn ns_scan_halt(on: bool);
    fn ns_scan_again(
        bytes: *const u8,
        len: isize,
        boxes: *const f64,
        count: isize,
        out_len: *mut isize,
    ) -> *mut u8;
    fn ns_scan_cover(
        bytes: *const u8,
        len: isize,
        boxes: *const f64,
        count: isize,
        out_len: *mut isize,
    ) -> *mut u8;
    fn ns_scan_devices_run(on: bool);
    fn ns_scan_devices_state(len: *mut isize) -> *mut u8;
    fn ns_scan_devices_scan(id: *const c_char);
    fn ns_scan_devices_stop();
    fn ns_scan_devices_take(len: *mut isize) -> *mut u8;
    fn ns_scan_camera_menu();
}

/// Copies what Swift made and gives its memory back.
fn take(bytes: *mut u8, len: isize) -> Option<Zeroizing<Vec<u8>>> {
    if bytes.is_null() {
        return None;
    }
    let out = unsafe { std::slice::from_raw_parts(bytes, len as usize) }.to_vec();
    unsafe { ns_scan_free(bytes) };
    Some(Zeroizing::new(out))
}

/// An opened PDF or image.
pub struct File {
    handle: *mut c_void,
    pub pages: usize,
}

impl File {
    /// Fails for a file that is damaged, protected or of another kind.
    pub fn open(bytes: &[u8]) -> Result<Self> {
        let mut count = 0isize;
        let handle = unsafe { ns_scan_open(bytes.as_ptr(), bytes.len() as isize, &mut count) };
        if handle.is_null() {
            return invalid("file", Reason::Format);
        }
        Ok(Self { handle, pages: count as usize })
    }

    /// One page as a JPEG.
    pub fn page(&self, index: usize) -> Result<Zeroizing<Vec<u8>>> {
        let mut len = 0isize;
        let bytes = unsafe { ns_scan_page(self.handle, index as isize, &mut len) };
        take(bytes, len).ok_or(AppError::Invalid { field: "file", reason: Reason::Format })
    }
}

impl Drop for File {
    fn drop(&mut self) {
        unsafe { ns_scan_close(self.handle) };
    }
}

#[derive(Deserialize)]
struct Found {
    width: u32,
    height: u32,
    readings: Vec<Reading>,
}

/// A page that was straightened and looked at.
pub struct Text {
    pub width: u32,
    pub height: u32,
    pub readings: Vec<Reading>,
    /// The straightened picture, when the page had to be turned.
    pub picture: Option<Zeroizing<Vec<u8>>>,
    pub gray: Gray,
}

/// Takes the next part of an answer, which has its size before it.
fn part<'a>(rest: &mut &'a [u8], size: impl Fn(u32) -> usize) -> Result<&'a [u8]> {
    let n = number(rest)?;
    let (head, tail) = rest.split_at_checked(size(n)).ok_or(AppError::Damaged)?;
    *rest = tail;
    Ok(head)
}

fn number(rest: &mut &[u8]) -> Result<u32> {
    let (head, tail) = rest.split_at_checked(4).ok_or(AppError::Damaged)?;
    *rest = tail;
    Ok(u32::from_le_bytes(head.try_into().map_err(|_| AppError::Damaged)?))
}

fn parse(out: &[u8]) -> Result<Text> {
    let mut rest = out;
    let json = part(&mut rest, |n| n as usize)?;
    let found: Found = serde_json::from_slice(json).map_err(|_| AppError::Damaged)?;
    let picture = part(&mut rest, |n| n as usize)?;
    let (width, height) = (number(&mut rest)? as usize, number(&mut rest)? as usize);
    if rest.len() != width * height {
        return Err(AppError::Damaged);
    }
    Ok(Text {
        width: found.width,
        height: found.height,
        readings: found.readings,
        picture: (!picture.is_empty()).then(|| Zeroizing::new(picture.to_vec())),
        gray: Gray { width, height, bytes: rest.to_vec() },
    })
}

/// Stops reading between two parts of a page. The page is read again later.
pub fn halt(on: bool) {
    #[cfg(test)]
    test::seen::halt(on);
    unsafe { ns_scan_halt(on) };
}

/// Straightens a page picture and reads it in overlapping parts.
pub fn read(image: &[u8], turn: i32, auto: bool) -> Result<Text> {
    let mut len = 0isize;
    #[cfg(test)]
    if let Some(out) = test::tape::replay_read() {
        return parse(&out);
    }
    #[cfg(test)]
    let seen = test::seen::key("read", &[image, &turn.to_le_bytes(), &[u8::from(auto)]]);
    #[cfg(test)]
    if let Some(out) = test::seen::get(&seen) {
        test::tape::record_read(&out);
        return parse(&out);
    }
    let bytes = unsafe { ns_scan_read(image.as_ptr(), image.len() as isize, turn, auto, &mut len) };
    let out = take(bytes, len).ok_or(AppError::Damaged)?;
    #[cfg(test)]
    test::seen::keep(seen, &out);
    #[cfg(test)]
    test::tape::record_read(&out);
    parse(&out)
}

/// Looks at some places once more. The boxes are measured in page widths.
pub fn again(image: &[u8], boxes: &[[f64; 4]]) -> Result<Vec<Reading>> {
    #[cfg(test)]
    if let Some(found) = test::tape::replay_again(boxes, |rest| again_here(image, rest)) {
        return Ok(found);
    }
    let found = again_here(image, boxes)?;
    #[cfg(test)]
    test::tape::record_again(boxes, &found);
    Ok(found)
}

fn again_here(image: &[u8], boxes: &[[f64; 4]]) -> Result<Vec<Reading>> {
    #[cfg(test)]
    let seen = {
        let edges: Vec<u8> = boxes.iter().flatten().flat_map(|e| e.to_le_bytes()).collect();
        test::seen::key("again", &[image, &edges])
    };
    #[cfg(test)]
    if let Some(out) = test::seen::get(&seen) {
        return Ok(parse(&out)?.readings);
    }
    let mut len = 0isize;
    let bytes = unsafe {
        ns_scan_again(
            image.as_ptr(),
            image.len() as isize,
            boxes.as_ptr().cast(),
            boxes.len() as isize,
            &mut len,
        )
    };
    let out = take(bytes, len).ok_or(AppError::Damaged)?;
    #[cfg(test)]
    test::seen::keep(seen, &out);
    Ok(parse(&out)?.readings)
}

/// The picture with these boxes painted over, as a new JPEG. The boxes are measured in page widths.
pub fn cover(image: &[u8], boxes: &[[f64; 4]]) -> Result<Zeroizing<Vec<u8>>> {
    let mut len = 0isize;
    let bytes = unsafe {
        ns_scan_cover(
            image.as_ptr(),
            image.len() as isize,
            boxes.as_ptr().cast(),
            boxes.len() as isize,
            &mut len,
        )
    };
    take(bytes, len).ok_or(AppError::Damaged)
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Scanner {
    pub id: String,
    pub name: String,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Devices {
    /// "idle", "opening" or "scanning".
    pub state: String,
    pub problem: Option<String>,
    pub scanners: Vec<Scanner>,
    /// Pages that arrived and were not taken yet.
    pub waiting: usize,
    /// The iOS document camera is open. It covers the page, so the user's taps never reach it, and an
    /// idle lock would close the camera and drop every page taken. The Mac never sets it.
    #[serde(default)]
    pub camera: bool,
}

pub fn devices_run(on: bool) {
    unsafe { ns_scan_devices_run(on) };
}

pub fn devices() -> Result<Devices> {
    let mut len = 0isize;
    let bytes = unsafe { ns_scan_devices_state(&mut len) };
    let json = take(bytes, len).ok_or(AppError::Storage)?;
    serde_json::from_slice(&json).map_err(|_| AppError::Storage)
}

pub fn scan(id: &str) -> Result<()> {
    let id = CString::new(id).map_err(|_| AppError::NotFound)?;
    unsafe { ns_scan_devices_scan(id.as_ptr()) };
    Ok(())
}

pub fn stop_scan() {
    unsafe { ns_scan_devices_stop() };
}

pub fn taken() -> Option<Zeroizing<Vec<u8>>> {
    let mut len = 0isize;
    let bytes = unsafe { ns_scan_devices_take(&mut len) };
    take(bytes, len)
}

pub fn camera_menu() {
    unsafe { ns_scan_camera_menu() };
}

#[cfg(test)]
pub mod test {
    use serde_json::json;

    /// What Vision gave for the same picture and the same question, earlier in this run. Many tests read the same
    /// invented page, and Vision on a CI Mac takes seconds for each look, so a page is read once for all of them.
    /// Vision gives the same answer for the same input, so this changes no test's outcome. While reading is halted,
    /// Swift is asked, so a halt still stops a read.
    pub mod seen {
        use std::{
            collections::HashMap,
            sync::{
                Arc, Mutex,
                atomic::{AtomicBool, Ordering},
            },
        };

        use sha2::{Digest, Sha256};

        type Key = [u8; 32];
        /// Each answer, and how many bytes they hold together.
        type Kept = (HashMap<Key, Arc<Vec<u8>>>, usize);

        static KEPT: Mutex<Option<Kept>> = Mutex::new(None);
        static HALTED: AtomicBool = AtomicBool::new(false);
        /// Enough for every invented page the tests read, so the cache never grows without end.
        const MOST_BYTES: usize = 1 << 30;

        pub fn halt(on: bool) {
            HALTED.store(on, Ordering::SeqCst);
        }

        pub fn key(kind: &str, parts: &[&[u8]]) -> Key {
            let mut hash = Sha256::new();
            hash.update(kind.as_bytes());
            for part in parts {
                hash.update((part.len() as u64).to_le_bytes());
                hash.update(part);
            }
            hash.finalize().into()
        }

        pub fn get(key: &Key) -> Option<Arc<Vec<u8>>> {
            if HALTED.load(Ordering::SeqCst) {
                return None;
            }
            KEPT.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.0.get(key).cloned()
        }

        pub fn keep(key: Key, out: &[u8]) {
            let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
            let (all, bytes) = kept.get_or_insert_with(|| (HashMap::new(), 0));
            if *bytes + out.len() <= MOST_BYTES && all.insert(key, Arc::new(out.to_vec())).is_none() {
                *bytes += out.len();
            }
        }
    }

    /// Keeps what Vision read in a test, or gives it back, so a reading from another macOS can be looked at
    /// here. SCAN_RECORD and SCAN_REPLAY name a folder. Each test, or each part a test names, has its own.
    pub mod tape {
        use std::{cell::RefCell, path::PathBuf};

        use super::super::Reading;
        use crate::error::Result;

        thread_local! {
            /// The part, the calls in it, and the pages read in it.
            static AT: RefCell<(Option<String>, usize, usize)> = const { RefCell::new((None, 0, 0)) };
        }

        /// Starts a new part, such as one seed of many in a test.
        pub fn part(name: &str) {
            AT.with(|at| *at.borrow_mut() = (Some(name.to_owned()), 0, 0));
        }

        fn folder(var: &str) -> Option<PathBuf> {
            let root = std::env::var_os(var)?;
            let name = AT
                .with(|at| at.borrow().0.clone())
                .unwrap_or_else(|| std::thread::current().name().unwrap_or("main").to_owned());
            let name: String = name.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
            Some(PathBuf::from(root).join(name))
        }

        fn next() -> usize {
            AT.with(|at| {
                let mut at = at.borrow_mut();
                at.1 += 1;
                at.1
            })
        }

        pub fn record_read(out: &[u8]) {
            if let Some(dir) = folder("SCAN_RECORD") {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(dir.join(format!("{:03}-read.bin", next())), out).unwrap();
            }
        }

        /// The next page that was read. A page can need a second look here and not there, so only pages count.
        pub fn replay_read() -> Option<Vec<u8>> {
            let dir = folder("SCAN_REPLAY")?;
            let at = next();
            let mut all: Vec<PathBuf> = std::fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.to_string_lossy().ends_with("-read.bin"))
                .collect();
            all.sort();
            let reads = AT.with(|a| {
                let mut a = a.borrow_mut();
                a.2 += 1;
                a.2
            });
            let file = all
                .get(reads - 1)
                .unwrap_or_else(|| panic!("no recorded reading {reads} in {dir:?} at {at}"));
            Some(std::fs::read(file).unwrap())
        }

        #[derive(serde::Serialize, serde::Deserialize)]
        struct Again {
            boxes: Vec<[f64; 4]>,
            readings: Vec<Kept>,
        }

        #[derive(serde::Serialize, serde::Deserialize, Clone)]
        struct Kept {
            size: u32,
            left: f64,
            top: f64,
            right: f64,
            bottom: f64,
            words: Vec<serde_json::Value>,
        }

        pub fn record_again(boxes: &[[f64; 4]], found: &[Reading]) {
            let Some(dir) = folder("SCAN_RECORD") else { return };
            std::fs::create_dir_all(&dir).unwrap();
            let readings = found
                .iter()
                .map(|r| Kept {
                    size: r.size,
                    left: r.left,
                    top: r.top,
                    right: r.right,
                    bottom: r.bottom,
                    words: r.words.iter().map(|w| serde_json::to_value(w).unwrap()).collect(),
                })
                .collect();
            let kept = Again { boxes: boxes.to_vec(), readings };
            std::fs::write(dir.join(format!("{:03}-again.json", next())), serde_json::to_vec(&kept).unwrap())
                .unwrap();
        }

        /// The recorded readings of each box. A box that was never recorded is read here, and said so.
        pub fn replay_again(
            boxes: &[[f64; 4]],
            here: impl Fn(&[[f64; 4]]) -> Result<Vec<Reading>>,
        ) -> Option<Vec<Reading>> {
            let dir = folder("SCAN_REPLAY")?;
            next();
            let mut kept: Vec<Kept> = vec![];
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                if entry.file_name().to_string_lossy().ends_with("-again.json") {
                    let again: Again = serde_json::from_slice(&std::fs::read(entry.path()).unwrap()).unwrap();
                    kept.extend(again.readings);
                }
            }
            let (mut out, mut missing) = (vec![], vec![]);
            for b in boxes {
                let same: Vec<&Kept> = kept
                    .iter()
                    .filter(|k| {
                        (k.left - b[0].max(0.0)).abs() < 0.001 && (k.top - b[1].max(0.0)).abs() < 0.001
                    })
                    .filter(|k| (k.right - (b[0] + b[2])).abs() < 0.001 || k.right > 0.99)
                    .collect();
                if same.is_empty() {
                    missing.push(*b);
                }
                // One recorded look of each size, when a box was asked for more than once.
                for size in [2, 3] {
                    if let Some(k) = same.iter().find(|k| k.size == size) {
                        let value = serde_json::json!({ "size": k.size, "left": k.left, "top": k.top, "right": k.right,
                            "bottom": k.bottom, "words": k.words });
                        out.push(serde_json::from_value(value).unwrap());
                    }
                }
            }
            if !missing.is_empty() {
                use std::io::Write;
                let _ = writeln!(
                    std::io::stderr(),
                    "tape: {} boxes were not recorded and are read here",
                    missing.len()
                );
                out.extend(here(&missing).unwrap());
            }
            Some(out)
        }
    }

    unsafe extern "C" {
        fn ns_scan_draw_for_test(bytes: *const u8, len: isize, out_len: *mut isize) -> *mut u8;
        fn ns_scan_sheet_for_test(bytes: *const u8, len: isize, out_len: *mut isize) -> *mut u8;
        fn ns_scan_screen_for_test(bytes: *const u8, len: isize, out_len: *mut isize) -> *mut u8;
    }

    /// One piece of text at x, y and size.
    pub type Piece = (f64, f64, f64, &'static str);

    /// Draws invented pages of 1700 by 1100 dots. A PDF holds them all and a picture only the first.
    pub fn draw(pages: &[Vec<Piece>], turn: f64, pdf: bool) -> Vec<u8> {
        let pages: Vec<Vec<_>> = pages
            .iter()
            .map(|p| {
                p.iter()
                    .map(|(x, y, size, text)| json!({ "x": x, "y": y, "size": size, "text": text }))
                    .collect()
            })
            .collect();
        let (width, height) = if pdf { (850, 550) } else { (1700, 1100) };
        let spec = json!({ "width": width, "height": height, "turn": turn, "pdf": pdf, "font": "Helvetica", "pages": pages });
        let spec = serde_json::to_vec(&spec).unwrap();
        let mut len = 0isize;
        let bytes = unsafe { ns_scan_draw_for_test(spec.as_ptr(), spec.len() as isize, &mut len) };
        super::take(bytes, len).unwrap().to_vec()
    }

    /// A scanned spreadsheet print, as a PDF that holds only pictures.
    pub fn sheet(spec: &serde_json::Value) -> Vec<u8> {
        let spec = serde_json::to_vec(spec).unwrap();
        let mut len = 0isize;
        let bytes = unsafe { ns_scan_sheet_for_test(spec.as_ptr(), spec.len() as isize, &mut len) };
        super::take(bytes, len).unwrap().to_vec()
    }

    /// An invented screen, photographed: a JPEG. See print_screen.rs.
    pub fn screen(spec: &serde_json::Value) -> Vec<u8> {
        let spec = serde_json::to_vec(spec).unwrap();
        let mut len = 0isize;
        let bytes = unsafe { ns_scan_screen_for_test(spec.as_ptr(), spec.len() as isize, &mut len) };
        super::take(bytes, len).expect("the screen spec was refused").to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" {
        fn ns_scan_queue_for_test(out_len: *mut isize) -> *mut u8;
    }

    #[test]
    fn a_second_camera_capture_waits_behind_the_first_ones_pages_and_a_lock_drops_them_all() {
        let mut len = 0isize;
        let got = take(unsafe { ns_scan_queue_for_test(&mut len) }, len)
            .expect("the queue refused a page while off");
        // Page 0, then 6 waiting (2 of the first capture, the device page and 3 of the second, 1 of which
        // can't be drawn and is skipped when taken). Then the device page, the rest of the first capture
        // and the second capture, and nothing waits after a lock.
        assert_eq!(&got[..], [0, 6, 99, 1, 2, 10, 12, 0]);
    }

    #[test]
    fn only_an_open_ios_camera_counts_as_the_user_at_work() {
        let mac: Devices =
            serde_json::from_str(r#"{"state":"scanning","problem":null,"scanners":[],"waiting":0}"#).unwrap();
        assert!(!mac.camera, "a Mac scanner never holds off the idle lock");
        let ios: Devices = serde_json::from_str(
            r#"{"state":"scanning","problem":null,"scanners":[],"waiting":0,"camera":true}"#,
        )
        .unwrap();
        assert!(ios.camera);
    }
}
