import Foundation
#if os(macOS)
import AppKit
#else
import MessageUI
import UIKit
#endif

// The system's compose window with a report attached (Nura assistant spec §7.7). Only
// src/records/reports/email.rs calls this. Nura sends nothing: the user checks the recipient and presses
// Send in their mail app. This is not network code.
// - macOS: `NSSharingService(named: .composeEmail)`, which hands the message to Apple Mail.
// - iOS: `MFMailComposeViewController` when Mail is set up. The PDF goes in with `addAttachmentData` and the
//   file is deleted right after, before the sheet shows. Without Mail, Rust offers the share sheet instead.

// Status codes shared with src/records/reports/email.rs.
private let mailCancelled: Int32 = 0
private let mailDone: Int32 = 1
private let mailFailed: Int32 = 2
private let mailUnavailable: Int32 = 3

private struct Mail: Decodable {
    let to: String?
    let subject: String
    let body: String
    let path: String
    let name: String
}

/// Main thread only: how the open compose flow ends.
private var finishMail: ((Int32) -> Void)?

#if os(macOS)
private final class Sharing: NSObject, NSSharingServiceDelegate {
    let end: (Int32) -> Void
    init(end: @escaping (Int32) -> Void) { self.end = end }

    func sharingService(_ service: NSSharingService, didShareItems items: [Any]) { end(mailDone) }

    func sharingService(_ service: NSSharingService, didFailToShareItems items: [Any], error: Error) {
        let cancelled = (error as NSError).code == NSUserCancelledError
        end(cancelled ? mailCancelled : mailFailed)
    }
}

/// Main thread only. The service keeps its delegate weakly.
private var sharing: (NSSharingService, Sharing)?

private func present(_ mail: Mail, _ end: @escaping (Int32) -> Void) {
    let file = URL(fileURLWithPath: mail.path)
    guard let service = NSSharingService(named: .composeEmail), service.canPerform(withItems: [file]) else {
        return end(mailUnavailable)
    }
    let delegate = Sharing(end: end)
    service.delegate = delegate
    service.recipients = mail.to.map { [$0] } ?? []
    service.subject = mail.subject
    sharing = (service, delegate)
    service.perform(withItems: [mail.body, file])
    // Mail may never report back. By then it has long copied the file.
    DispatchQueue.main.asyncAfter(deadline: .now() + 60) { end(mailDone) }
}

private func dismiss() { sharing = nil }
#else
private final class Composing: NSObject, MFMailComposeViewControllerDelegate {
    let end: (Int32) -> Void
    init(end: @escaping (Int32) -> Void) { self.end = end }

    func mailComposeController(
        _ controller: MFMailComposeViewController, didFinishWith result: MFMailComposeResult, error: Error?
    ) {
        switch result {
        case .cancelled: end(mailCancelled)
        case .failed: end(mailFailed)
        default: end(mailDone)
        }
    }
}

/// Main thread only. The sheet keeps its delegate weakly.
private var composing: (MFMailComposeViewController, Composing)?

private func present(_ mail: Mail, _ end: @escaping (Int32) -> Void) {
    let file = URL(fileURLWithPath: mail.path)
    guard MFMailComposeViewController.canSendMail(), let top = topController() else { return end(mailUnavailable) }
    guard let data = try? Data(contentsOf: file) else { return end(mailFailed) }
    let sheet = MFMailComposeViewController()
    sheet.setToRecipients(mail.to.map { [$0] } ?? [])
    sheet.setSubject(mail.subject)
    sheet.setMessageBody(mail.body, isHTML: false)
    sheet.addAttachmentData(data, mimeType: "application/pdf", fileName: mail.name)
    // The sheet holds its own copy, so the file goes now.
    try? FileManager.default.removeItem(at: file)
    let delegate = Composing(end: end)
    sheet.mailComposeDelegate = delegate
    composing = (sheet, delegate)
    top.present(sheet, animated: true)
}

private func dismiss() {
    guard let (sheet, _) = composing else { return }
    composing = nil
    sheet.dismiss(animated: true)
}
#endif

/// Opens the compose window and waits until its flow ends. The text is the JSON of `Mail` in email.rs.
@_cdecl("ns_mail_compose")
public func nsMailCompose(_ json: UnsafePointer<UInt8>, _ len: Int) -> Int32 {
    guard !Thread.isMainThread,
          let mail = try? JSONDecoder().decode(Mail.self, from: Data(bytes: json, count: len))
    else { return mailFailed }
    let done = DispatchSemaphore(value: 0)
    var result = mailFailed
    DispatchQueue.main.async {
        guard finishMail == nil else {
            done.signal()
            return
        }
        var ended = false
        let end = { (status: Int32) in
            guard !ended else { return }
            ended = true
            finishMail = nil
            dismiss()
            result = status
            done.signal()
        }
        finishMail = end
        present(mail, end)
    }
    done.wait()
    return result
}

/// Closes an open compose sheet without sending. Locking calls this.
@_cdecl("ns_mail_close")
public func nsMailClose() {
    DispatchQueue.main.async {
        finishMail?(mailCancelled)
    }
}
