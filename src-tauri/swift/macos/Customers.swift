import AppKit
import Foundation

private let pasteLock = NSLock()
private var written: Int = -1
private var panel: NSSavePanel?

/// Puts a protected value on this Mac's clipboard only, and clears it after 30 seconds if it is still there.
@_cdecl("ns_clipboard_put")
public func nsClipboardPut(_ bytes: UnsafePointer<UInt8>, _ len: Int) -> Bool {
    guard let text = String(data: Data(bytes: bytes, count: len), encoding: .utf8) else { return false }
    pasteLock.lock()
    defer { pasteLock.unlock() }
    let board = NSPasteboard.general
    board.prepareForNewContents(with: .currentHostOnly)
    // Clipboard history tools skip items that carry these types.
    for name in ["org.nspasteboard.ConcealedType", "org.nspasteboard.TransientType"] {
        board.setData(Data(), forType: NSPasteboard.PasteboardType(name))
    }
    let done = board.setString(text, forType: .string)
    written = board.changeCount
    let mine = written
    DispatchQueue.global().asyncAfter(deadline: .now() + 30) { clear(mine) }
    return done
}

private func clear(_ count: Int) {
    pasteLock.lock()
    defer { pasteLock.unlock() }
    guard count >= 0, written == count else { return }
    if NSPasteboard.general.changeCount == count { NSPasteboard.general.clearContents() }
    written = -1
}

/// Locking and quitting clear a protected value at once, and close an open save panel.
@_cdecl("ns_customers_lock")
public func nsCustomersLock() {
    pasteLock.lock()
    let count = written
    pasteLock.unlock()
    clear(count)
    DispatchQueue.main.async { panel?.cancel(nil) }
}

/// Opens a phone, email or map address in its app. Any other kind is refused.
@_cdecl("ns_open_contact")
public func nsOpenContact(_ text: UnsafePointer<CChar>) -> Bool {
    guard let url = URL(string: String(cString: text)), let scheme = url.scheme,
          ["tel", "mailto", "maps"].contains(scheme)
    else { return false }
    return NSWorkspace.shared.open(url)
}

/// Asks where to save a file. Returns the path length, or 0 when cancelled.
@_cdecl("ns_choose_save")
public func nsChooseSave(_ name: UnsafePointer<CChar>, _ out: UnsafeMutablePointer<UInt8>, _ cap: Int) -> Int {
    let suggested = String(cString: name)
    let done = DispatchSemaphore(value: 0)
    var chosen: Data?
    DispatchQueue.main.async {
        guard panel == nil else { done.signal(); return }
        let save = NSSavePanel()
        save.nameFieldStringValue = suggested
        panel = save
        // Not modal for the app, so locking still works while it is open.
        save.begin { response in
            if response == .OK, let path = save.url?.path { chosen = Data(path.utf8) }
            panel = nil
            done.signal()
        }
    }
    done.wait()
    guard let path = chosen, path.count <= cap else { return 0 }
    path.copyBytes(to: out, count: path.count)
    return path.count
}
