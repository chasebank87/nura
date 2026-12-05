import Foundation
import ImageIO
import UIKit
import UniformTypeIdentifiers
import VisionKit

// The page sources on iPhone and iPad. There are no hardware scanners (ICScannerDevice is macOS only) and
// no Continuity Camera menu. The document camera (VisionKit) takes their place. It finds the page edges,
// flattens each page and hands the pages to the same queue as the Mac's devices (shared/ScanRead.swift).
// Pages are drawn one at a time when Rust takes them, so a long scan never sits in memory as pictures.
//
// The Simulator has no document camera, so there the same flow picks picture files instead. That keeps
// the path from a picture to OCR testable without a device. Device builds never include it.

/// The longest side of a page picture, as for files (shared/ScanRead.swift).
private let longestSide: CGFloat = 3300

/// Pages a capture produced. `draw` may run on any thread and returns nil for a page it can't draw.
private struct Captured {
    let count: Int
    let draw: (Int) -> CGImage?
}

/// Draws a picture upright, on white, no larger than `side` on its longest edge.
private func upright(_ image: UIImage, _ side: CGFloat) -> CGImage? {
    let size = image.size
    guard size.width >= 1, size.height >= 1 else { return nil }
    let scale = min(1, side / max(size.width * image.scale, size.height * image.scale)) * image.scale
    let target = CGSize(width: (size.width * scale).rounded(), height: (size.height * scale).rounded())
    let format = UIGraphicsImageRendererFormat()
    format.scale = 1
    format.opaque = true
    let drawn = UIGraphicsImageRenderer(size: target, format: format).image { context in
        UIColor.white.setFill()
        context.fill(CGRect(origin: .zero, size: target))
        image.draw(in: CGRect(origin: .zero, size: target))
    }
    return drawn.cgImage
}

/// A picture file, read upright through ImageIO without drawing it at full size first.
private func upright(_ data: Data, _ side: CGFloat) -> CGImage? {
    guard let source = CGImageSourceCreateWithData(data as CFData, [kCGImageSourceShouldCache: false] as CFDictionary)
    else { return nil }
    let options: [CFString: Any] = [
        kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
        kCGImageSourceThumbnailMaxPixelSize: side, kCGImageSourceShouldCache: false,
    ]
    return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
}

/// Shows the document camera, or the photo library on the Simulator, and reports once. Main thread only.
private final class Capture: NSObject, VNDocumentCameraViewControllerDelegate, UIDocumentPickerDelegate {
    private var done: ((Captured?) -> Void)?
    private(set) weak var shown: UIViewController?

    init(done: @escaping (Captured?) -> Void) { self.done = done }

    static var available: Bool {
        #if targetEnvironment(simulator)
        return true
        #else
        return VNDocumentCameraViewController.isSupported
        #endif
    }

    /// False when there is nothing to show it on.
    func present() -> Bool {
        guard let top = topController() else { return false }
        let controller: UIViewController
        #if targetEnvironment(simulator)
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.image], asCopy: true)
        picker.allowsMultipleSelection = true
        picker.delegate = self
        controller = picker
        #else
        let camera = VNDocumentCameraViewController()
        camera.delegate = self
        controller = camera
        #endif
        shown = controller
        top.present(controller, animated: true)
        return true
    }

    /// Closes it without pages. A lock calls this.
    func cancel() { close(nil) }

    private func close(_ pages: Captured?) {
        guard let done else { return }
        self.done = nil
        guard let shown, shown.presentingViewController != nil else { return done(pages) }
        shown.dismiss(animated: true) { done(pages) }
    }

    func documentCameraViewController(_ controller: VNDocumentCameraViewController, didFinishWith scan: VNDocumentCameraScan) {
        // VisionKit keeps the pages. Each one is drawn when it is taken.
        close(Captured(count: scan.pageCount) { index in
            autoreleasepool { upright(scan.imageOfPage(at: index), longestSide) }
        })
    }

    func documentCameraViewControllerDidCancel(_ controller: VNDocumentCameraViewController) { close(nil) }

    func documentCameraViewController(_ controller: VNDocumentCameraViewController, didFailWithError error: Error) {
        close(nil)
    }

    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt picked: [URL]) {
        // In name order, as pages of a printout usually are. The picker gives them in its own order.
        let urls = picked.sorted { $0.lastPathComponent.localizedStandardCompare($1.lastPathComponent) == .orderedAscending }
        guard !urls.isEmpty else { return close(nil) }
        close(Captured(count: urls.count) { index in
            // The picker made copies for this app. Each is read once and removed.
            defer { try? FileManager.default.removeItem(at: urls[index]) }
            guard let data = try? Data(contentsOf: urls[index]) else { return nil }
            return autoreleasepool { upright(data, longestSide) }
        })
    }

    func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) { close(nil) }
}

/// The capture on screen, if any. Main thread only.
private var capture: Capture?
/// Whether the camera is open, for the state the page polls.
private let openLock = NSLock()
private var cameraOpen = false
private var cameraProblem: String?

private func setOpen(_ open: Bool, _ problem: String? = nil) {
    openLock.lock()
    (cameraOpen, cameraProblem) = (open, problem)
    openLock.unlock()
}

/// Closes the camera without pages. Locking calls this through `ns_scan_devices_run(false)`.
private func closeCapture() {
    DispatchQueue.main.async {
        capture?.cancel()
        capture = nil
    }
}

@_cdecl("ns_scan_devices_run")
public func nsScanDevicesRun(_ on: Bool) {
    let used = takePages(on)
    if !on, used {
        setOpen(false)
        closeCapture()
    }
}

/// The same JSON as the Mac, with no scanners. `scanning` while the camera is open.
@_cdecl("ns_scan_devices_state")
public func nsScanDevicesState(_ len: UnsafeMutablePointer<Int>) -> UnsafeMutablePointer<UInt8>? {
    openLock.lock()
    let (open, problem) = (cameraOpen, cameraProblem)
    openLock.unlock()
    let state: [String: Any] = [
        "state": open ? "scanning" : "idle", "problem": problem.map { $0 as Any } ?? NSNull(), "scanners": [], "waiting": waitingPages(),
        "camera": open,
    ]
    guard let json = try? JSONSerialization.data(withJSONObject: state) else { return nil }
    return give(json, len)
}

@_cdecl("ns_scan_devices_scan")
public func nsScanDevicesScan(_ id: UnsafePointer<CChar>) {}

@_cdecl("ns_scan_devices_stop")
public func nsScanDevicesStop() {
    setOpen(false)
    closeCapture()
}

/// Opens the document camera for the scan. Its pages go to the queue that `ns_scan_devices_take` reads.
/// The page polls `ns_scan_devices_state` meanwhile, which turned taking on.
@_cdecl("ns_scan_camera_menu")
public func nsScanCameraMenu() {
    DispatchQueue.main.async {
        guard capture == nil else { return }
        guard Capture.available else { return setOpen(false, "no_camera") }
        let next = Capture { pages in
            capture = nil
            // The pages wait in the queue before the camera reads as closed, so a poll in between never
            // sees a closed camera with nothing left and stops taking.
            guard let pages, pages.count > 0 else { return setOpen(false) }
            let kept = arriveLater(pages.count) { index in pages.draw(index).flatMap(scanJpeg) }
            setOpen(false, kept ? nil : "stopped")
        }
        guard next.present() else { return setOpen(false, "no_camera") }
        capture = next
        setOpen(true)
    }
}

// The document camera for a new document. The pages become one PDF, written to a file Rust chose.

// Answers for Rust. These match `camera_document` in src-tauri/src/records/documents.rs.
private let pdfCancelled: Int32 = 0
private let pdfNoCamera: Int32 = -1
private let pdfFailed: Int32 = -2

/// The longest side of a page in a document. About 250 dots per inch on letter paper.
private let documentSide: CGFloat = 2750

/// Writes the pages to a PDF one at a time. Each page is a JPEG inside the PDF, so the file stays small.
private func writePdf(_ pages: Captured, to url: URL) -> Int32 {
    guard let file = CGDataConsumer(url: url as CFURL) else { return pdfFailed }
    var box = CGRect(x: 0, y: 0, width: 612, height: 792)
    guard let pdf = CGContext(consumer: file, mediaBox: &box, [kCGPDFContextCreator: "Nura"] as CFDictionary)
    else { return pdfFailed }
    var written: Int32 = 0
    for index in 0..<pages.count {
        let drawn: Bool = autoreleasepool {
            // A page drawn from JPEG data stays JPEG in the PDF.
            guard let image = pages.draw(index), let small = shrink(image, documentSide),
                  let jpeg = jpegData(small, 0.75), let provider = CGDataProvider(data: jpeg as CFData),
                  let page = CGImage(
                    jpegDataProviderSource: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
            else { return false }
            // Letter width, and the height that keeps the page's shape.
            let width: CGFloat = 612
            var media = CGRect(x: 0, y: 0, width: width, height: width * CGFloat(page.height) / CGFloat(page.width))
            pdf.beginPage(mediaBox: &media)
            pdf.draw(page, in: media)
            pdf.endPage()
            return true
        }
        if drawn { written += 1 }
    }
    pdf.closePDF()
    return written > 0 ? written : pdfFailed
}

private func shrink(_ image: CGImage, _ side: CGFloat) -> CGImage? {
    let scale = min(1, side / CGFloat(max(image.width, image.height)))
    guard scale < 1 else { return image }
    guard let canvas = blank(Int(CGFloat(image.width) * scale), Int(CGFloat(image.height) * scale)) else { return nil }
    canvas.draw(image, in: CGRect(x: 0, y: 0, width: canvas.width, height: canvas.height))
    return canvas.makeImage()
}

private func jpegData(_ image: CGImage, _ quality: CGFloat) -> Data? {
    let out = NSMutableData()
    guard let target = CGImageDestinationCreateWithData(out, UTType.jpeg.identifier as CFString, 1, nil) else { return nil }
    CGImageDestinationAddImage(target, image, [kCGImageDestinationLossyCompressionQuality: quality] as CFDictionary)
    return CGImageDestinationFinalize(target) ? out as Data : nil
}

/// Shows the document camera and writes what it took to `path` as one PDF. Returns the number of pages,
/// 0 when the user cancelled, -1 without a camera, or -2 when nothing could be written. Waits for the
/// user, so never call it from the main thread. A lock closes the camera and returns 0.
@_cdecl("ns_camera_document")
public func nsCameraDocument(_ path: UnsafePointer<CChar>) -> Int32 {
    guard !Thread.isMainThread else { return pdfFailed }
    let url = URL(fileURLWithPath: String(cString: path))
    let done = DispatchSemaphore(value: 0)
    var pages: Captured?
    var result = pdfCancelled
    DispatchQueue.main.async {
        guard capture == nil, Capture.available else {
            result = Capture.available ? pdfCancelled : pdfNoCamera
            done.signal()
            return
        }
        let next = Capture { found in
            capture = nil
            pages = found
            done.signal()
        }
        guard next.present() else {
            result = pdfNoCamera
            done.signal()
            return
        }
        capture = next
        // Taking is on while the camera is open, so a lock (which turns it off) closes it.
        _ = takePages(true)
    }
    done.wait()
    _ = takePages(false)
    guard let pages, pages.count > 0 else { return result }
    return writePdf(pages, to: url)
}
