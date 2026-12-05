import Foundation
import UIKit
import UniformTypeIdentifiers
import WebKit

// Drag states shared with src/lib.rs.
private let over: Int32 = 0
private let leave: Int32 = 1
private let dropped: Int32 = 2

public typealias DragCallback = @convention(c) (Int32, UnsafePointer<CChar>) -> Void

/// Files dragged onto the webview from another app. Each file is copied to a temporary folder
/// before the drop ends, because iOS removes its own copy then. Rust removes the folder on lock and
/// at the next launch.
private final class Dropper: NSObject, UIDropInteractionDelegate {
    let callback: DragCallback

    init(_ callback: @escaping DragCallback) { self.callback = callback }

    private func tell(_ state: Int32, _ paths: [String] = []) {
        let json = (try? JSONEncoder().encode(paths)).flatMap { String(data: $0, encoding: .utf8) } ?? "[]"
        json.withCString { callback(state, $0) }
    }

    /// Only files from another app. A drag inside the page stays with the page.
    func dropInteraction(_ interaction: UIDropInteraction, canHandle session: UIDropSession) -> Bool {
        session.localDragSession == nil && session.hasItemsConforming(toTypeIdentifiers: [UTType.data.identifier])
    }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidEnter session: UIDropSession) { tell(over) }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidUpdate session: UIDropSession) -> UIDropProposal {
        UIDropProposal(operation: .copy)
    }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidExit session: UIDropSession) { tell(leave) }

    func dropInteraction(_ interaction: UIDropInteraction, performDrop session: UIDropSession) {
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("nura-drop", isDirectory: true)
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        let items = session.items
        var paths = [String?](repeating: nil, count: items.count)
        let guardPaths = NSLock()
        let group = DispatchGroup()
        for (index, item) in items.enumerated() {
            let provider = item.itemProvider
            guard let type = provider.registeredContentTypes.first(where: { $0.conforms(to: .data) }) else { continue }
            group.enter()
            provider.loadFileRepresentation(forTypeIdentifier: type.identifier) { url, _ in
                defer { group.leave() }
                guard let url else { return }
                // One folder per file keeps the original names, even when two are the same.
                let place = folder.appendingPathComponent(String(index), isDirectory: true)
                let target = place.appendingPathComponent(url.lastPathComponent)
                do {
                    try FileManager.default.createDirectory(
                        at: place, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
                    try FileManager.default.copyItem(at: url, to: target)
                } catch { return }
                guardPaths.lock()
                paths[index] = target.path
                guardPaths.unlock()
            }
        }
        group.notify(queue: .main) {
            let found = paths.compactMap { $0 }
            if found.isEmpty { self.tell(leave) } else { self.tell(dropped, found) }
        }
    }
}

private var dropper: Dropper?

private func webView(in view: UIView) -> WKWebView? {
    if let web = view as? WKWebView { return web }
    for child in view.subviews { if let web = webView(in: child) { return web } }
    return nil
}

private func attach(_ tries: Int) {
    guard let dropper else { return }
    let windows = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap(\.windows)
    if let web = windows.lazy.compactMap({ webView(in: $0) }).first {
        web.addInteraction(UIDropInteraction(delegate: dropper))
    } else if tries > 0 {
        // The window opens after setup, so look again shortly.
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) { attach(tries - 1) }
    }
}

/// Watches the webview for dropped files. iOS keeps one webview, even across a lock, so this runs once.
@_cdecl("ns_drop_watch")
public func nsDropWatch(_ callback: @escaping DragCallback) {
    DispatchQueue.main.async {
        guard dropper == nil else { return }
        dropper = Dropper(callback)
        attach(80)
    }
}
