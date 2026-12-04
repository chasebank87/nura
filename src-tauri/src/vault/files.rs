use std::{
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::Path,
};

use crate::error::{AppError, Result};

/// Replaces a file so that a crash leaves either the old or the new content.
/// On macOS `sync_all` issues `F_FULLFSYNC`.
pub fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    let temporary = path.with_extension("tmp");
    let mut file = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&temporary, path)?;
    sync_parent(path)
}

pub fn sync_parent(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        File::open(parent)?.sync_all()?;
    }
    Ok(())
}

/// Exchanges two files or folders in one step that a crash can't split.
pub fn exchange(a: &Path, b: &Path) -> Result<()> {
    let c = |path: &Path| CString::new(path.as_os_str().as_bytes()).map_err(|_| AppError::Storage);
    let (from, to) = (c(a)?, c(b)?);
    // SAFETY: both arguments are C strings that outlive the call.
    let status = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_SWAP) };
    if status != 0 {
        return Err(AppError::Storage);
    }
    // The swap happened, so a failed flush must not be reported as if nothing changed.
    let _ = sync_parent(a);
    let _ = sync_parent(b);
    Ok(())
}
