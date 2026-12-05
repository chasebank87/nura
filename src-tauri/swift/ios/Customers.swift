import Foundation
import UIKit
import UniformTypeIdentifiers

private let pasteLock = NSLock()
private var written: Int = -1

/// Puts a protected value on this device's pasteboard only, and clears it after 30 seconds if it is
/// still there. `.localOnly` keeps it off Universal Clipboard. The expiry date clears it even while
/// the app is suspended, when the timer below can't run.
@_cdecl("ns_clipboard_put")
public func nsClipboardPut(_ bytes: UnsafePointer<UInt8>, _ len: Int) -> Bool {
    guard let text = String(data: Data(bytes: bytes, count: len), encoding: .utf8) else { return false }
    pasteLock.lock()
    defer { pasteLock.unlock() }
    let board = UIPasteboard.general
    board.setItems(
        [[UTType.utf8PlainText.identifier: text]],
        options: [.localOnly: true, .expirationDate: Date().addingTimeInterval(30)])
    written = board.changeCount
    let mine = written
    DispatchQueue.global().asyncAfter(deadline: .now() + 30) { clear(mine) }
    return true
}

private func clear(_ count: Int) {
    pasteLock.lock()
    defer { pasteLock.unlock() }
    guard count >= 0, written == count else { return }
    if UIPasteboard.general.changeCount == count { UIPasteboard.general.items = [] }
    written = -1
}

/// Locking clears a protected value at once, and closes an open share sheet.
@_cdecl("ns_customers_lock")
public func nsCustomersLock() {
    pasteLock.lock()
    let count = written
    pasteLock.unlock()
    clear(count)
    closeShareSheet()
}

/// Opens a phone, email or map address in its app, and says whether it opened. Any other kind is
/// refused. Rust calls this from a worker thread, so it can wait for the answer.
@_cdecl("ns_open_contact")
public func nsOpenContact(_ text: UnsafePointer<CChar>) -> Bool {
    guard let url = URL(string: String(cString: text)), let scheme = url.scheme,
          ["tel", "mailto", "maps"].contains(scheme)
    else { return false }
    // Waiting on the main thread would never end, because the answer arrives there.
    guard !Thread.isMainThread else { return false }
    let done = DispatchSemaphore(value: 0)
    var opened = false
    DispatchQueue.main.async {
        UIApplication.shared.open(url, options: [:]) { ok in
            opened = ok
            done.signal()
        }
    }
    return done.wait(timeout: .now() + 10) == .success && opened
}
