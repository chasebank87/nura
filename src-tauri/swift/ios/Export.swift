import Foundation
import UIKit

// Status codes shared with src/records/handoff.rs.
private let cancelled: Int32 = 0
private let shared: Int32 = 1
private let failed: Int32 = 2

/// Main thread only.
private var sheet: UIActivityViewController?
private var finish: ((Int32) -> Void)?

/// The view controller on top, which can present another.
func topController() -> UIViewController? {
    let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
    let windows = scenes.flatMap(\.windows)
    var top = (windows.first(where: \.isKeyWindow) ?? windows.first)?.rootViewController
    while let next = top?.presentedViewController { top = next }
    return top
}

/// Offers files in the share sheet, which includes Save to Files. Rust writes them to a temporary
/// folder first and removes them when this returns. Returns once the sheet closes.
/// The text is a JSON array of paths.
@_cdecl("ns_share_files")
public func nsShareFiles(_ text: UnsafePointer<CChar>) -> Int32 {
    guard !Thread.isMainThread,
          let paths = try? JSONDecoder().decode([String].self, from: Data(String(cString: text).utf8)),
          !paths.isEmpty
    else { return failed }
    let urls = paths.map { URL(fileURLWithPath: $0) }
    let done = DispatchSemaphore(value: 0)
    var result = failed
    DispatchQueue.main.async {
        guard sheet == nil, let top = topController() else {
            done.signal()
            return
        }
        let share = UIActivityViewController(activityItems: urls, applicationActivities: nil)
        // Copy would put the file on the pasteboard with no expiry. The others don't fit a file.
        share.excludedActivityTypes = [.copyToPasteboard, .assignToContact, .addToReadingList, .saveToCameraRoll]
        var ended = false
        let end = { (status: Int32) in
            guard !ended else { return }
            ended = true
            sheet = nil
            finish = nil
            result = status
            done.signal()
        }
        finish = end
        // Weak, because the sheet keeps this handler.
        share.completionWithItemsHandler = { [weak share] activity, completed, _, _ in
            if completed || activity == nil { return end(completed ? shared : cancelled) }
            // Cancelling inside an activity, such as Save to Files, can leave the sheet open.
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
                if share?.viewIfLoaded?.window == nil { end(cancelled) }
            }
        }
        if let popover = share.popoverPresentationController, let view = top.view {
            // iPad shows the sheet as a popover, which needs a place.
            popover.sourceView = view
            popover.sourceRect = CGRect(x: view.bounds.midX, y: view.bounds.midY, width: 0, height: 0)
            popover.permittedArrowDirections = []
        }
        sheet = share
        top.present(share, animated: true)
    }
    done.wait()
    return result
}

/// Closes the share sheet without sharing. Locking calls this.
func closeShareSheet() {
    DispatchQueue.main.async {
        guard let open = sheet else { return }
        let end = finish
        open.dismiss(animated: false) { end?(cancelled) }
    }
}
