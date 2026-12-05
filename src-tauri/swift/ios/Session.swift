import Foundation
import UIKit

private var observers: [NSObjectProtocol] = []

/// Calls back when the app goes to the background or the device locks.
/// TODO(ticket 13): the cover on `willResignActive` and any grace period (open question 6).
@_cdecl("ns_watch_session")
public func nsWatchSession(_ callback: @escaping @convention(c) () -> Void) {
    DispatchQueue.main.async {
        for name in [UIApplication.didEnterBackgroundNotification,
                     UIApplication.protectedDataWillBecomeUnavailableNotification] {
            observers.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: nil) { _ in
                callback()
            })
        }
    }
}
