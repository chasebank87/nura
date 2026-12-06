import AVFoundation
import Foundation
import UIKit

// Scans a pairing code (src-tauri/src/sync/pairing.rs) with the camera, for joining a vault. The code is a
// QR code in alphanumeric mode that starts with "NURA1". Nothing is recorded or kept: frames go to the
// metadata reader only, and the first code that looks like a pairing code ends the scan.

// Answers for Rust. These match `Scanned` in src-tauri/src/sync/commands.rs.
private let found: Int32 = 0
private let cancelled: Int32 = 1
private let noCamera: Int32 = 2
private let denied: Int32 = 3

public typealias ScanDone = @convention(c) (Int32, UnsafePointer<CChar>?) -> Void

private final class ScanController: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
    private let session = AVCaptureSession()
    /// Starting and stopping the session wait, and must not overlap, so both run on this queue.
    private let sessionQueue = DispatchQueue(label: "nura.pairing-scan")
    private var done: ((Int32, String?) -> Void)?

    init(done: @escaping (Int32, String?) -> Void) {
        self.done = done
        super.init(nibName: nil, bundle: nil)
        modalPresentationStyle = .fullScreen
    }

    required init?(coder: NSCoder) { nil }

    /// False when the device has no camera Nura can use.
    func prepare() -> Bool {
        guard let camera = AVCaptureDevice.default(for: .video),
              let input = try? AVCaptureDeviceInput(device: camera), session.canAddInput(input)
        else { return false }
        session.addInput(input)
        let output = AVCaptureMetadataOutput()
        guard session.canAddOutput(output) else { return false }
        session.addOutput(output)
        output.setMetadataObjectsDelegate(self, queue: .main)
        output.metadataObjectTypes = [.qr]
        return true
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        let preview = AVCaptureVideoPreviewLayer(session: session)
        preview.videoGravity = .resizeAspectFill
        preview.frame = view.bounds
        view.layer.addSublayer(preview)

        let label = UILabel()
        label.text = "Point the camera at the pairing code on your other device."
        label.textColor = .white
        label.numberOfLines = 0
        label.textAlignment = .center
        label.font = .preferredFont(forTextStyle: .headline)
        label.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(label)

        var config = UIButton.Configuration.filled()
        config.title = "Cancel"
        config.cornerStyle = .capsule
        let cancel = UIButton(configuration: config, primaryAction: UIAction { [weak self] _ in
            self?.finish(cancelled, nil)
        })
        cancel.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(cancel)

        let guide = view.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            label.leadingAnchor.constraint(equalTo: guide.leadingAnchor, constant: 24),
            label.trailingAnchor.constraint(equalTo: guide.trailingAnchor, constant: -24),
            label.topAnchor.constraint(equalTo: guide.topAnchor, constant: 24),
            cancel.centerXAnchor.constraint(equalTo: guide.centerXAnchor),
            cancel.bottomAnchor.constraint(equalTo: guide.bottomAnchor, constant: -24),
            cancel.heightAnchor.constraint(greaterThanOrEqualToConstant: 44),
        ])
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        view.layer.sublayers?.compactMap { $0 as? AVCaptureVideoPreviewLayer }.forEach { $0.frame = view.bounds }
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        let session = self.session
        sessionQueue.async { session.startRunning() }
    }

    func metadataOutput(_ output: AVCaptureMetadataOutput, didOutput objects: [AVMetadataObject], from connection: AVCaptureConnection) {
        for case let code as AVMetadataMachineReadableCodeObject in objects {
            guard let text = code.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines),
                  text.hasPrefix("NURA1"), text.count <= 4096 else { continue }
            finish(found, text)
            return
        }
    }

    func finish(_ status: Int32, _ text: String?) {
        guard let done else { return }
        self.done = nil
        let session = self.session
        sessionQueue.async { session.stopRunning() }
        dismiss(animated: true) { done(status, text) }
    }
}

/// Shows the camera full screen until it reads a pairing code or the user cancels, then calls `done` once.
/// The text is only valid during the call.
@_cdecl("ns_pairing_scan")
public func nsPairingScan(_ done: ScanDone) {
    let answer = { (status: Int32, text: String?) in
        if let text { text.withCString { done(status, $0) } } else { done(status, nil) }
    }
    DispatchQueue.main.async {
        let present = {
            let controller = ScanController(done: answer)
            guard controller.prepare(), let top = topController() else { return answer(noCamera, nil) }
            top.present(controller, animated: true)
        }
        // Ask for the camera only on a device that has one.
        guard AVCaptureDevice.default(for: .video) != nil else { return answer(noCamera, nil) }
        switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .authorized: present()
        case .notDetermined:
            AVCaptureDevice.requestAccess(for: .video) { granted in
                DispatchQueue.main.async { granted ? present() : answer(denied, nil) }
            }
        default: answer(denied, nil)
        }
    }
}

/// Reads the pairing code from the clipboard with UIPasteboard, so the page needs no WebKit paste bubble.
/// iOS asks once whether Nura may paste from other apps. Calls `done` once: 0 with the text, 1 when the
/// clipboard holds no text, 3 when the user didn't allow the paste. The text is only valid during the call.
@_cdecl("ns_pairing_paste")
public func nsPairingPaste(_ done: ScanDone) {
    DispatchQueue.main.async {
        let board = UIPasteboard.general
        guard board.hasStrings else { return done(1, nil) }
        // `string` is nil when the user taps Don't Allow.
        guard let text = board.string else { return done(3, nil) }
        text.withCString { done(0, $0) }
    }
}
