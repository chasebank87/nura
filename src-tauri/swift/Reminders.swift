import Foundation
import UserNotifications

// Status codes shared with src/reminders.rs.
private let unavailable: Int32 = 0
private let ask: Int32 = 1
private let denied: Int32 = 2
private let allowed: Int32 = 3

private let category = "nura.reminder"
private let snoozes: [String: TimeInterval] = ["snooze-10": 600, "snooze-60": 3600]
private let queue = DispatchQueue(label: "com.chasebank87.nura.reminders")

private struct Notice: Decodable {
    let id: String
    let at: String
    let body: String
}

private struct Plan: Decodable {
    let title: String
    let notices: [Notice]
    let valid: Set<String>
}

/// The system center traps when the program isn't an app bundle, so a plain binary never asks for it.
/// A development binary can carry an identifier, so the bundle path matters too.
private func center() -> UNUserNotificationCenter? {
    guard Bundle.main.bundleIdentifier != nil, Bundle.main.bundleURL.pathExtension == "app" else { return nil }
    return .current()
}

/// A snoozed notice is "snooze/<first identifier>/<time>".
private func origin(_ id: String) -> String {
    let parts = id.split(separator: "/")
    return parts.count == 3 && parts[0] == "snooze" ? String(parts[1]) : id
}

private func settings(_ center: UNUserNotificationCenter) -> Int32 {
    let done = DispatchSemaphore(value: 0)
    var state = unavailable
    center.getNotificationSettings { found in
        switch found.authorizationStatus {
        case .notDetermined: state = ask
        case .denied: state = denied
        default: state = allowed
        }
        done.signal()
    }
    return done.wait(timeout: .now() + 5) == .success ? state : unavailable
}

private final class Delegate: NSObject, UNUserNotificationCenterDelegate {
    func userNotificationCenter(
        _ center: UNUserNotificationCenter, willPresent notification: UNNotification,
        withCompletionHandler done: @escaping (UNNotificationPresentationOptions) -> Void
    ) {
        done([.banner, .list, .sound])
    }

    /// Snooze copies the fixed text to a later time. It never needs the vault.
    func userNotificationCenter(
        _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
        withCompletionHandler done: @escaping () -> Void
    ) {
        guard let wait = snoozes[response.actionIdentifier] else { return done() }
        let old = response.notification.request
        let id = "snooze/\(origin(old.identifier))/\(Int(Date().timeIntervalSince1970 + wait))"
        let trigger = UNTimeIntervalNotificationTrigger(timeInterval: wait, repeats: false)
        center.add(UNNotificationRequest(identifier: id, content: old.content, trigger: trigger)) { _ in done() }
    }
}

private let delegate = Delegate()

@_cdecl("ns_notify_start")
public func nsNotifyStart() {
    guard let center = center() else { return }
    center.delegate = delegate
    let actions = [
        UNNotificationAction(identifier: "snooze-10", title: "Snooze 10 minutes", options: []),
        UNNotificationAction(identifier: "snooze-60", title: "Snooze 1 hour", options: []),
    ]
    center.setNotificationCategories([
        UNNotificationCategory(identifier: category, actions: actions, intentIdentifiers: [], options: [])
    ])
}

@_cdecl("ns_notify_state")
public func nsNotifyState() -> Int32 {
    guard let center = center() else { return unavailable }
    return settings(center)
}

/// Asks the user once. macOS answers by itself after that.
@_cdecl("ns_notify_allow")
public func nsNotifyAllow() -> Int32 {
    guard let center = center() else { return unavailable }
    let done = DispatchSemaphore(value: 0)
    var granted = false
    center.requestAuthorization(options: [.alert, .sound]) { yes, _ in
        granted = yes
        done.signal()
    }
    done.wait()
    return granted ? allowed : denied
}

private func add(_ notice: Notice, _ title: String, _ center: UNUserNotificationCenter) {
    // "2026-12-03T14:00"
    let parts = notice.at.split(whereSeparator: { "-T:".contains($0) }).compactMap { Int($0) }
    guard parts.count == 5 else { return }
    let content = UNMutableNotificationContent()
    content.title = title
    content.body = notice.body
    content.sound = .default
    content.categoryIdentifier = category
    // No time zone, so it follows the Mac's own clock.
    let when = DateComponents(year: parts[0], month: parts[1], day: parts[2], hour: parts[3], minute: parts[4])
    let trigger = UNCalendarNotificationTrigger(dateMatching: when, repeats: false)
    center.add(UNNotificationRequest(identifier: notice.id, content: content, trigger: trigger)) { _ in }
}

/// Removes notices that no longer apply, then adds the rest. Returns before the work is done.
@_cdecl("ns_notify_sync")
public func nsNotifySync(_ text: UnsafePointer<CChar>) {
    guard let center = center(), let plan = try? JSONDecoder().decode(Plan.self, from: Data(String(cString: text).utf8))
    else { return }
    queue.async {
        let done = DispatchSemaphore(value: 0)
        center.getPendingNotificationRequests { found in
            let stale = found.map(\.identifier).filter { !plan.valid.contains(origin($0)) }
            center.removePendingNotificationRequests(withIdentifiers: stale)
            done.signal()
        }
        center.getDeliveredNotifications { found in
            let stale = found.map(\.request.identifier).filter { !plan.valid.contains(origin($0)) }
            center.removeDeliveredNotifications(withIdentifiers: stale)
            done.signal()
        }
        for _ in 0..<2 { _ = done.wait(timeout: .now() + 5) }
        guard settings(center) == allowed else { return }
        for notice in plan.notices { add(notice, plan.title, center) }
    }
}
