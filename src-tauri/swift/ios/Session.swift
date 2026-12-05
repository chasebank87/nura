import Foundation
import UIKit

// The iOS app lifecycle for the vault (ticket 13). Rust (src-tauri/src/lifecycle.rs) decides when to lock;
// this file reports what iOS does and covers the screen.
//
// - Leaving the app (`willResignActive`) puts a native cover over the window at once, so the app switcher
//   snapshot shows the cover and no records.
// - Going to the background asks iOS for background time. Rust locks when the grace period ends, and at
//   the latest when that time runs out, so the vault is never open in a suspended app. CloudKit can send
//   the sealed outbox while the vault is locked.
// - The device locking (`protectedDataWillBecomeUnavailable`) locks at once: the vault folder's files
//   can't be read after that anyway.
// - A lock reloads the page in place. The cover stays until the reload finished, so nothing blank or old
//   shows in between.

// Events for Rust. These match `lifecycle::Event` in src-tauri/src/lifecycle.rs.
private let eventLockNow: Int32 = 0
private let eventBackground: Int32 = 1
private let eventForeground: Int32 = 2
private let eventExpiring: Int32 = 3
private let eventLeaving: Int32 = 4

private var observers: [NSObjectProtocol] = []
private var task: UIBackgroundTaskIdentifier = .invalid
private var cover: UIView?
/// A lock's page reload is running. The cover stays until Rust says the page loaded.
private var reloading = false
/// Counts reloads, so a late safety timer never hides a newer reload's cover.
private var reloadCount = 0
/// The device name, read on the main thread at launch. Sync.swift reads it from other threads.
private let nameLock = NSLock()
private var deviceName: String?

/// The name the user gave this device, without waiting for the main thread.
func cachedDeviceName() -> String? {
    if Thread.isMainThread { return UIDevice.current.name }
    nameLock.lock()
    defer { nameLock.unlock() }
    return deviceName
}

private func appWindow() -> UIWindow? {
    let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
    let windows = scenes.flatMap(\.windows)
    return windows.first(where: \.isKeyWindow) ?? windows.first
}

/// A plain view in the app's colours with a lock, over everything in the window.
private func makeCover(_ frame: CGRect) -> UIView {
    let view = UIView(frame: frame)
    view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
    // The lock screen's colours (src/app.css, `--background` light and dark).
    view.backgroundColor = UIColor { traits in
        traits.userInterfaceStyle == .dark
            ? UIColor(red: 0x30 / 255.0, green: 0x34 / 255.0, blue: 0x46 / 255.0, alpha: 1)
            : UIColor(red: 0xf6 / 255.0, green: 0xf1 / 255.0, blue: 0xfb / 255.0, alpha: 1)
    }
    let symbol = UIImage(systemName: "lock.fill", withConfiguration: UIImage.SymbolConfiguration(pointSize: 44, weight: .regular))
    let image = UIImageView(image: symbol)
    image.tintColor = .secondaryLabel
    image.translatesAutoresizingMaskIntoConstraints = false
    view.addSubview(image)
    NSLayoutConstraint.activate([
        image.centerXAnchor.constraint(equalTo: view.centerXAnchor),
        image.centerYAnchor.constraint(equalTo: view.centerYAnchor),
    ])
    view.accessibilityLabel = "Nura is covered"
    view.isAccessibilityElement = true
    return view
}

/// The cover lives in its own window above the app's, so menus, sheets and the keyboard are under it too.
private var coverWindow: UIWindow?

private func showCover() {
    guard let scene = appWindow()?.windowScene else { return }
    if let window = coverWindow, window.windowScene === scene {
        window.isHidden = false
        return
    }
    let window = UIWindow(windowScene: scene)
    window.windowLevel = .alert + 1
    let holder = UIViewController()
    holder.view = makeCover(window.bounds)
    window.rootViewController = holder
    window.isHidden = false
    coverWindow = window
    cover = holder.view
}

private func hideCover() {
    guard !reloading, UIApplication.shared.applicationState == .active else { return }
    coverWindow?.isHidden = true
    coverWindow = nil
    cover = nil
}

private func endTask() {
    guard task != .invalid else { return }
    UIApplication.shared.endBackgroundTask(task)
    task = .invalid
}

/// Reports the lifecycle to Rust. `callback` takes one of the events above.
@_cdecl("ns_watch_session")
public func nsWatchSession(_ callback: @escaping @convention(c) (Int32) -> Void) {
    DispatchQueue.main.async {
        nameLock.lock()
        deviceName = UIDevice.current.name
        nameLock.unlock()
        let center = NotificationCenter.default
        let watch = { (name: Notification.Name, work: @escaping () -> Void) in
            observers.append(center.addObserver(forName: name, object: nil, queue: .main) { _ in work() })
        }
        watch(UIApplication.willResignActiveNotification) {
            showCover()
            // The page saves form drafts while it still runs.
            callback(eventLeaving)
        }
        watch(UIApplication.didBecomeActiveNotification) { hideCover() }
        watch(UIApplication.didEnterBackgroundNotification) {
            showCover()
            if task == .invalid {
                task = UIApplication.shared.beginBackgroundTask(withName: "Nura lock") {
                    // iOS is about to suspend the app. Rust locks before this returns.
                    callback(eventExpiring)
                    endTask()
                }
            }
            callback(eventBackground)
        }
        watch(UIApplication.willEnterForegroundNotification) {
            endTask()
            callback(eventForeground)
        }
        watch(UIApplication.protectedDataWillBecomeUnavailableNotification) {
            showCover()
            callback(eventLockNow)
        }
    }
}

/// 1: a lock is reloading the page, so cover it until 0 arrives. 0: the page finished loading.
@_cdecl("ns_cover")
public func nsCover(_ state: Int32) {
    DispatchQueue.main.async {
        if state == 1 {
            reloading = true
            reloadCount += 1
            showCover()
            // A reload that never reports back must not leave the cover up for good. The page itself
            // stays hidden until it has loaded again.
            let mine = reloadCount
            DispatchQueue.main.asyncAfter(deadline: .now() + 8) {
                guard reloading, reloadCount == mine else { return }
                reloading = false
                hideCover()
            }
        } else {
            guard reloading else { return }
            reloading = false
            // A short pause lets the page draw the lock screen under the cover.
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) { hideCover() }
        }
    }
}
