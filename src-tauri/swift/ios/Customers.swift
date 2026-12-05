import Foundation
import UIKit

// TODO: UIPasteboard with .localOnly and a 30-second expiry, and the share sheet in place of the
// save panel (spec, Mac-only feature replacements). Until then both report that nothing happened.

@_cdecl("ns_clipboard_put")
public func nsClipboardPut(_ bytes: UnsafePointer<UInt8>, _ len: Int) -> Bool { false }

@_cdecl("ns_customers_lock")
public func nsCustomersLock() {}

/// Opens a phone, email or map address in its app. Any other kind is refused.
@_cdecl("ns_open_contact")
public func nsOpenContact(_ text: UnsafePointer<CChar>) -> Bool {
    guard let url = URL(string: String(cString: text)), let scheme = url.scheme,
          ["tel", "mailto", "maps"].contains(scheme)
    else { return false }
    DispatchQueue.main.async { UIApplication.shared.open(url) }
    return true
}

/// Returns 0, which the caller reads as cancelled.
@_cdecl("ns_choose_save")
public func nsChooseSave(_ name: UnsafePointer<CChar>, _ out: UnsafeMutablePointer<UInt8>, _ cap: Int) -> Int { 0 }
