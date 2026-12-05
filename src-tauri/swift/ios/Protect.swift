import Foundation

// iOS data protection for the vault folder (ticket 13). Rust (src-tauri/src/vault/protect.rs) says which
// class each folder gets:
// - 0 `complete`: the vault. Its files can't be read while the device is locked.
// - 1 `completeUntilFirstUserAuthentication`: `sync/`, so CloudKit can fill the inbox and send the outbox
//   while the device and the vault are locked. It holds only sealed records.
// New files take their folder's class, so each folder gets the class first and then every file in it.

private func protection(_ kind: Int32) -> FileProtectionType? {
    switch kind {
    case 0: return .complete
    case 1: return .completeUntilFirstUserAuthentication
    default: return nil
    }
}

/// Gives `path` and everything in it the class `kind`, except the folders named in `skip` (paths, one per
/// line), which keep their own. With `exclude`, `path` is also left out of device backups. Returns false
/// when something couldn't be changed.
@_cdecl("ns_protect")
public func nsProtect(_ path: UnsafePointer<CChar>, _ kind: Int32, _ skip: UnsafePointer<CChar>, _ exclude: Bool) -> Bool {
    guard let type = protection(kind) else { return false }
    let root = URL(fileURLWithPath: String(cString: path), isDirectory: true)
    let skipped = Set(String(cString: skip).split(separator: "\n").map {
        URL(fileURLWithPath: String($0), isDirectory: true).standardizedFileURL.path
    })
    let files = FileManager.default
    var done = true
    func set(_ url: URL) {
        do {
            try files.setAttributes([.protectionKey: type], ofItemAtPath: url.path)
        } catch {
            done = false
        }
    }
    set(root)
    if exclude {
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        var url = root
        do { try url.setResourceValues(values) } catch { done = false }
    }
    guard let walk = files.enumerator(at: root, includingPropertiesForKeys: [.isDirectoryKey], options: []) else {
        return false
    }
    for case let url as URL in walk {
        if skipped.contains(url.standardizedFileURL.path) {
            walk.skipDescendants()
            continue
        }
        set(url)
    }
    return done
}
