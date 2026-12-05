import UIKit
import WebKit

/// Nura's menu commands for an iPad hardware keyboard. Holding Command lists them, the way the Mac
/// menu bar shows its shortcuts. Each one sends the page the same `app-command` event as the Mac menu
/// (`lib.rs`, `tell_page`).
private let commands: [(title: String, input: String, flags: UIKeyModifierFlags, name: String)] = [
    ("Search", "k", .command, "palette"),
    ("New", "n", .command, "new"),
    ("Log Activity", "l", .command, "log"),
    ("Save", "s", .command, "save"),
    ("Find", "f", .command, "find"),
    ("Undo Last Change", "z", .command, "undo"),
    ("Close", "w", .command, "close"),
    ("Settings", ",", .command, "settings"),
    ("Lock Nura", "l", [.command, .control], "lock"),
]

/// Fixed script for each command. Command-Z belongs to the text while a field is being edited,
/// as it does on the Mac, so only outside a field does it undo the last change to a record.
private func script(_ name: String) -> String {
    let send = "document.dispatchEvent(new CustomEvent('app-command', { detail: '\(name)' }))"
    let keyboard = "document.documentElement.dataset.keyboard = ''"
    if name == "undo" {
        return """
        (() => { \(keyboard); const e = document.activeElement;
          if (e && (e.isContentEditable || e.matches('textarea, input:not([type=checkbox], [type=radio], [type=button], [type=submit])'))) document.execCommand('undo');
          else \(send); })()
        """
    }
    return "\(keyboard); \(send)"
}

private func webView(in view: UIView) -> WKWebView? {
    if let web = view as? WKWebView { return web }
    for child in view.subviews {
        if let web = webView(in: child) { return web }
    }
    return nil
}

private var installed = false

extension UIViewController {
    @objc func nuraKeyCommand(_ sender: UIKeyCommand) {
        guard let name = sender.propertyList as? String, commands.contains(where: { $0.name == name }),
              let web = webView(in: view) else { return }
        web.evaluateJavaScript(script(name), completionHandler: nil)
    }
}

/// Adds the commands to the view controller that holds the webview. Tauri makes it during launch,
/// so this waits for it.
private func install(tries: Int) {
    let windows = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap(\.windows)
    guard let root = windows.first(where: { $0.rootViewController.map { webView(in: $0.view) != nil } ?? false })?.rootViewController else {
        if tries > 0 { DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) { install(tries: tries - 1) } }
        return
    }
    guard !installed else { return }
    installed = true
    for command in commands {
        let key = UIKeyCommand(title: command.title, action: #selector(UIViewController.nuraKeyCommand(_:)),
                               input: command.input, modifierFlags: command.flags, propertyList: command.name)
        // Ahead of the webview's own handling, so Command-W and Command-F reach Nura.
        key.wantsPriorityOverSystemBehavior = true
        root.addKeyCommand(key)
    }
}

@_cdecl("ns_key_commands")
public func nsKeyCommands() {
    DispatchQueue.main.async { install(tries: 40) }
}
