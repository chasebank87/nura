//! Code-signing identities, read by `swift/macos/McpSigner.swift` with the Security framework.
//!
//! The helper reads the signer of the app that launched it: the parent's audit token comes from its task
//! name port, so the check names one process and not a pid that could be reused, and the parent is checked
//! again afterwards. The app reads the signer of the process on the other end of the socket, from the
//! socket's peer token, and trusts what the helper says only when that process carries Nura's own team ID.

use serde::Deserialize;

use super::{Hello, Signer};

// SAFETY: the functions in swift/macos/McpSigner.swift. Each writes at most `cap` bytes of JSON to `out`
// and returns how many, or -1 when the code can't be read. None keeps a pointer.
unsafe extern "C" {
    fn ns_mcp_parent(pid: i32, out: *mut u8, cap: isize) -> isize;
    fn ns_mcp_peer(token: *const u8, out: *mut u8, cap: isize) -> isize;
    fn ns_mcp_own(out: *mut u8, cap: isize) -> isize;
}

/// What the Security framework said about one process's code.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Code {
    pub team: Option<String>,
    pub id: Option<String>,
    pub name: String,
    pub org: Option<String>,
    pub path: String,
    /// The signature checked out against the code on disk and in memory, and a team, when there is one, is
    /// vouched for by a certificate Apple issued (`McpSigner.swift`), so an ad hoc signature can't claim one.
    pub valid: bool,
}

impl Code {
    /// The signer, when the signature is valid and names a team and an identifier. Ad hoc and unsigned code
    /// has no team.
    pub fn signer(&self) -> Option<Signer> {
        match (&self.team, &self.id) {
            (Some(team), Some(id)) if self.valid && !team.is_empty() && !id.is_empty() => Some(Signer {
                team: team.clone(),
                id: id.clone(),
                name: self.name.clone(),
                org: self.org.clone(),
            }),
            _ => None,
        }
    }
}

fn read(fill: impl FnOnce(*mut u8, isize) -> isize) -> Option<Code> {
    let mut buffer = vec![0u8; 16 * 1024];
    let n = fill(buffer.as_mut_ptr(), buffer.len() as isize);
    let n = usize::try_from(n).ok().filter(|n| *n <= buffer.len())?;
    serde_json::from_slice(&buffer[..n]).ok()
}

/// The code of the process `pid`, which must be this process's parent.
pub fn parent(pid: i32) -> Option<Code> {
    // SAFETY: see the declaration; the buffer outlives the call.
    read(|out, cap| unsafe { ns_mcp_parent(pid, out, cap) })
}

/// The code of the process an audit token names.
pub fn peer(token: &[u8; 32]) -> Option<Code> {
    // SAFETY: see the declaration; the token and the buffer outlive the call.
    read(|out, cap| unsafe { ns_mcp_peer(token.as_ptr(), out, cap) })
}

/// This process's own code.
pub fn own() -> Option<Code> {
    // SAFETY: see the declaration; the buffer outlives the call.
    read(|out, cap| unsafe { ns_mcp_own(out, cap) })
}

/// The executable path of a process, for an app that can't be verified.
fn path_of(pid: i32) -> String {
    let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer holds the size passed.
    let n = unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    usize::try_from(n).ok().map(|n| String::from_utf8_lossy(&buffer[..n]).into_owned()).unwrap_or_default()
}

/// What the helper tells the app about the app that launched it.
pub fn hello() -> Hello {
    // SAFETY: getppid has no preconditions.
    let parent_pid = unsafe { libc::getppid() };
    match parent(parent_pid) {
        Some(code) => Hello { signer: code.signer(), path: code.path },
        None => Hello { signer: None, path: path_of(parent_pid) },
    }
}

/// Whether a socket peer is Nura's own helper: valid code signed with this app's team. An unsigned build of
/// Nura has no team, so it trusts no helper and every client shows as unverified.
pub fn ours(token: &[u8; 32]) -> bool {
    let Some(mine) = own().and_then(|c| c.signer()) else { return false };
    peer(token).and_then(|c| c.signer()).is_some_and(|theirs| theirs.team == mine.team)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ad_hoc_or_unsigned_code_has_no_signer() {
        let code = |team: Option<&str>, valid| Code {
            team: team.map(str::to_owned),
            id: Some("com.example.chat".into()),
            name: "Example".into(),
            valid,
            ..Code::default()
        };
        assert!(code(Some("TEAM1"), true).signer().is_some());
        assert_eq!(code(None, true).signer(), None);
        assert_eq!(code(Some(""), true).signer(), None);
        assert_eq!(code(Some("TEAM1"), false).signer(), None, "a broken signature isn't a signer");
    }

    #[test]
    fn a_test_binary_has_no_signer_and_its_parent_has_a_path() {
        // The test binary is built locally: ad hoc signed at most, with no team.
        let mine = own().expect("the Security framework reads this process");
        assert!(!mine.path.is_empty());
        assert_eq!(mine.signer(), None);
        // Its parent is whatever ran the tests, signed or not; either way its path shows.
        assert!(!hello().path.is_empty());
        assert!(!ours(&[0; 32]), "an unsigned Nura trusts no helper");
    }
}
