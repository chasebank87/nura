//! Plain files on their way out of the vault or into it on iOS. The share sheet and a file drop
//! both need real files, so they wait in the app's temporary folder for as long as that takes.
//! Each export removes its own folder. A crash or a lock can leave one, so launch and lock clear
//! them all.

use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

use crate::{error::Result, vault::crypto::random};

/// Files on their way to the share sheet.
const OUT: &str = "nura-share";
/// Files dropped onto the window. The name matches swift/ios/Drop.swift.
const IN: &str = "nura-drop";

/// A new empty folder for files going to the share sheet. Only this app can open it.
#[cfg(target_os = "ios")]
pub fn share_folder() -> Result<PathBuf> {
    new_folder(&std::env::temp_dir())
}

fn new_folder(root: &Path) -> Result<PathBuf> {
    let folder = root.join(OUT).join(hex::encode(random::<16>()));
    fs::DirBuilder::new().recursive(true).mode(0o700).create(&folder)?;
    Ok(folder)
}

/// A new empty folder for a file coming in, such as a document camera scan. It sits with dropped files,
/// so a lock or the next launch removes it too.
#[cfg(target_os = "ios")]
pub fn incoming_folder() -> Result<PathBuf> {
    let folder = std::env::temp_dir().join(IN).join(hex::encode(random::<16>()));
    fs::DirBuilder::new().recursive(true).mode(0o700).create(&folder)?;
    Ok(folder)
}

/// Removes every file waiting to be shared or added.
#[cfg(target_os = "ios")]
pub fn clear() {
    clear_in(&std::env::temp_dir());
}

fn clear_in(root: &Path) {
    for kind in [OUT, IN] {
        let _ = fs::remove_dir_all(root.join(kind));
    }
}

/// The finished files in a folder, by name. Unfinished copies start with ".nura-".
pub fn files(folder: &Path) -> Result<Vec<PathBuf>> {
    let mut found = vec![];
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_type()?.is_file() && !entry.file_name().to_string_lossy().starts_with(".nura-") {
            found.push(entry.path());
        }
    }
    found.sort();
    Ok(found)
}

#[cfg(target_os = "ios")]
mod sheet {
    use std::{ffi::CString, os::raw::c_char, path::PathBuf};

    use crate::error::{AppError, Result};

    // SAFETY: this matches swift/ios/Export.swift. Swift copies the text before returning.
    unsafe extern "C" {
        fn ns_share_files(paths: *const c_char) -> i32;
    }

    /// Offers files in the share sheet and waits until it closes. True when the user shared or saved
    /// them. Never call it while holding the vault, because a lock closes the sheet.
    pub fn share(paths: &[PathBuf]) -> Result<bool> {
        let list: Vec<&str> =
            paths.iter().map(|p| p.to_str().ok_or(AppError::Storage)).collect::<Result<_>>()?;
        let json = serde_json::to_string(&list).map_err(|_| AppError::Storage)?;
        let json = CString::new(json).map_err(|_| AppError::Storage)?;
        match unsafe { ns_share_files(json.as_ptr()) } {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(AppError::Storage),
        }
    }
}

#[cfg(target_os = "ios")]
pub use sheet::share;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_private_and_cleared_together() {
        let root = tempfile::tempdir().unwrap();
        let one = new_folder(root.path()).unwrap();
        let two = new_folder(root.path()).unwrap();
        assert_ne!(one, two);
        let mode = fs::metadata(&one).unwrap().permissions();
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&mode) & 0o777, 0o700);
        fs::create_dir_all(root.path().join(IN).join("x")).unwrap();
        fs::write(root.path().join("keep.txt"), b"mine").unwrap();
        clear_in(root.path());
        assert!(!root.path().join(OUT).exists());
        assert!(!root.path().join(IN).exists());
        assert!(root.path().join("keep.txt").exists(), "only Nura's folders go");
    }

    #[test]
    fn files_leaves_out_unfinished_copies_and_folders() {
        let root = tempfile::tempdir().unwrap();
        let folder = new_folder(root.path()).unwrap();
        for name in ["b.pdf", "a.pdf", ".nura-0123.partial"] {
            fs::write(folder.join(name), b"x").unwrap();
        }
        fs::create_dir(folder.join("inner")).unwrap();
        assert_eq!(files(&folder).unwrap(), [folder.join("a.pdf"), folder.join("b.pdf")]);
    }
}
