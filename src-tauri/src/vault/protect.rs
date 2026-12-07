//! iOS data protection for the app folder (spec, "Transport": file protection on iOS).
//!
//! - The app folder and everything in it are `NSFileProtectionComplete`: the vault, backups, snapshots and
//!   replaced vaults can't be read while the device is locked. The folder is also left out of device
//!   backups, so a backup of the iPhone or iPad never carries the vault.
//! - `sync/` is `CompleteUntilFirstUserAuthentication`, so CloudKit can send the outbox and fill the inbox
//!   while the device is locked. It holds only sealed records.
//! - `.lock` and `attempts.json` keep the same class as `sync/`. A CloudKit push can start the app in the
//!   background while the device is locked, and the launch takes `.lock` before anything else. Neither file
//!   holds a key or a record.
//!
//! The Mac has no file protection classes; these do nothing there.

use std::path::Path;

/// The class each part of the folder gets. These match `ns_protect` in swift/ios/Protect.swift.
#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Complete = 0,
    UntilFirstUnlock = 1,
}

/// The class of the app folder `root`, then the paths in it that keep `UntilFirstUnlock`.
pub fn plan(root: &Path) -> Vec<(std::path::PathBuf, Class)> {
    vec![
        (root.to_path_buf(), Class::Complete),
        (root.join("sync"), Class::UntilFirstUnlock),
        (root.join(".lock"), Class::UntilFirstUnlock),
        (root.join("attempts.json"), Class::UntilFirstUnlock),
    ]
}

#[cfg(target_os = "ios")]
mod native {
    use std::{
        ffi::{CString, c_char},
        path::Path,
    };

    // SAFETY: this matches the `@_cdecl` function in swift/ios/Protect.swift. Swift copies both strings
    // before it returns and keeps nothing.
    unsafe extern "C" {
        fn ns_protect(path: *const c_char, kind: i32, skip: *const c_char, exclude: bool) -> bool;
    }

    pub fn protect(path: &Path, kind: super::Class, skip: &[&Path], exclude: bool) -> bool {
        let skip: Vec<String> = skip.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        let (Ok(path), Ok(skip)) =
            (CString::new(path.to_string_lossy().as_bytes()), CString::new(skip.join("\n")))
        else {
            return false;
        };
        // SAFETY: both strings outlive the call.
        unsafe { ns_protect(path.as_ptr(), kind as i32, skip.as_ptr(), exclude) }
    }
}

/// Sets the classes for the whole app folder at launch. Returns false if something couldn't be changed.
pub fn app_folder(root: &Path) -> bool {
    #[cfg(target_os = "ios")]
    {
        let plan = plan(root);
        let kept: Vec<&Path> = plan[1..].iter().map(|(p, _)| p.as_path()).collect();
        let _ = std::fs::DirBuilder::new().recursive(true).create(root.join("sync"));
        let mut done = native::protect(root, Class::Complete, &kept, true);
        for (path, class) in &plan[1..] {
            if path.exists() {
                done &= native::protect(path, *class, &[], false);
            }
        }
        done
    }
    #[cfg(not(target_os = "ios"))]
    {
        let _ = plan(root);
        true
    }
}

/// Gives a sync folder that was just made the class that lets CloudKit use it while the device is locked.
pub fn sync_folder(dir: &Path) -> bool {
    #[cfg(target_os = "ios")]
    return native::protect(dir, Class::UntilFirstUnlock, &[], false);
    #[cfg(not(target_os = "ios"))]
    {
        let _ = dir;
        true
    }
}

/// `email/`, where a report waits for the mail app: Complete, and left out of device backups.
#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
pub const EMAIL: (Class, bool) = (Class::Complete, true);

/// Gives the folder a report waits in for the mail app its class, before any file goes in.
pub fn email_folder(dir: &Path) -> bool {
    #[cfg(target_os = "ios")]
    return native::protect(dir, EMAIL.0, &[], EMAIL.1);
    #[cfg(not(target_os = "ios"))]
    {
        let _ = dir;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_sync_folder_and_the_launch_files_stay_readable_while_locked() {
        let root = Path::new("/data");
        let plan = plan(root);
        assert_eq!(plan[0], (root.to_path_buf(), Class::Complete));
        let open: Vec<_> =
            plan[1..].iter().map(|(p, c)| (p.strip_prefix(root).unwrap().to_owned(), *c)).collect();
        assert!(open.iter().all(|(_, c)| *c == Class::UntilFirstUnlock));
        let names: Vec<_> = open.iter().map(|(p, _)| p.to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["sync", ".lock", "attempts.json"]);
        assert!(!names.iter().any(|n| n.starts_with("vault")), "the vault itself is always complete");
    }

    #[test]
    fn a_report_waiting_for_mail_is_complete_and_never_backed_up() {
        assert_eq!(EMAIL, (Class::Complete, true));
        assert!(
            !plan(Path::new("/data")).iter().any(|(p, _)| p.ends_with("email")),
            "it keeps the root's class"
        );
    }
}
