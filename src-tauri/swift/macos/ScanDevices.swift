import AppKit
import Foundation
import ImageCaptureCore

// Devices on the Mac. A scanner sends bands of a picture and Continuity Camera sends image data, so no
// file is made. Both hand their pages to the queue in shared/ScanRead.swift.

private struct DeviceState: Encodable {
    struct Item: Encodable {
        let id: String
        let name: String
    }
    var state = "idle"
    var problem: String?
    var scanners: [Item] = []
    var waiting = 0
}

/// Main thread only.
private final class Scanners: NSObject, ICDeviceBrowserDelegate, ICScannerDeviceDelegate {
    static let shared = Scanners()
    let browser = ICDeviceBrowser()
    var found: [ICScannerDevice] = []
    var active: ICScannerDevice?
    var state = "idle"
    var problem: String?
    var page: (data: Data, row: Int, width: Int, height: Int, bits: Int, parts: Int)?

    func browse() {
        guard !browser.isBrowsing else { return }
        browser.delegate = self
        // Connected to this Mac only. Looking on the network is traffic that this app doesn't make.
        browser.browsedDeviceTypeMask = ICDeviceTypeMask(rawValue: ICDeviceTypeMask.scanner.rawValue | ICDeviceLocationTypeMask.local.rawValue)!
        browser.start()
    }

    func stop() {
        active?.cancelScan()
        active?.requestCloseSession()
        active = nil
        page = nil
        (state, problem) = ("idle", nil)
        if browser.isBrowsing { browser.stop() }
        found = []
    }

    func scan(_ id: String) {
        guard active == nil, let device = found.first(where: { $0.uuidString == id || $0.name == id }) else {
            problem = "gone"
            return
        }
        (active, state, problem) = (device, "opening", nil)
        device.delegate = self
        device.requestOpenSession()
    }

    private func end(_ why: String?) {
        active?.requestCloseSession()
        (active, page, state, problem) = (nil, nil, "idle", why)
    }

    func deviceBrowser(_ browser: ICDeviceBrowser, didAdd device: ICDevice, moreComing: Bool) {
        if let scanner = device as? ICScannerDevice, !found.contains(scanner) { found.append(scanner) }
    }

    func deviceBrowser(_ browser: ICDeviceBrowser, didRemove device: ICDevice, moreGoing: Bool) {
        found.removeAll { $0 == device }
        if active == device { end("gone") }
    }

    func didRemove(_ device: ICDevice) {
        found.removeAll { $0 == device }
        if active == device { end("gone") }
    }

    func device(_ device: ICDevice, didOpenSessionWithError error: Error?) {
        guard device == active else { return }
        if error != nil { end("refused") }
    }

    func device(_ device: ICDevice, didCloseSessionWithError error: Error?) {}

    func deviceDidBecomeReady(_ device: ICDevice) {
        guard let scanner = device as? ICScannerDevice, scanner == active else { return }
        let feeder = scanner.availableFunctionalUnitTypes.contains { $0.uintValue == ICScannerFunctionalUnitType.documentFeeder.rawValue }
        scanner.requestSelect(feeder ? .documentFeeder : .flatbed)
    }

    func scannerDevice(_ scanner: ICScannerDevice, didSelect unit: ICScannerFunctionalUnit, error: Error?) {
        guard scanner == active, state == "opening" else { return }
        guard error == nil else { return end("refused") }
        scanner.transferMode = .memoryBased
        scanner.maxMemoryBandSize = 1 << 20
        unit.pixelDataType = .gray
        unit.bitDepth = .depth8Bits
        let offered = unit.supportedResolutions
        unit.resolution = offered.contains(300) ? 300 : offered.first { $0 >= 200 } ?? unit.resolution
        unit.scanArea = NSRect(origin: .zero, size: unit.physicalSize)
        if let feeder = unit as? ICScannerFunctionalUnitDocumentFeeder {
            guard feeder.documentLoaded else { return end("empty") }
            feeder.duplexScanningEnabled = false
        }
        state = "scanning"
        scanner.requestScan()
    }

    func scannerDevice(_ scanner: ICScannerDevice, didScanTo data: ICScannerBandData) {
        guard scanner == active, let buffer = data.dataBuffer else { return }
        let parts = Int(data.numComponents), bits = Int(data.bitsPerComponent)
        let width = Int(data.fullImageWidth), row = Int(data.bytesPerRow)
        guard bits == 8, parts == 1 || parts == 3, width > 0, width <= 20_000, row >= width * parts else { return }
        if data.dataStartRow == 0 {
            finishPage()
            page = (Data(), row, width, Int(data.fullImageHeight), bits, parts)
        }
        guard page != nil, page!.row == row, page!.data.count + buffer.count <= 400_000_000 else { return }
        page!.data.append(buffer.prefix(row * Int(data.dataNumRows)))
    }

    private func finishPage() {
        guard let page else { return }
        self.page = nil
        let height = min(page.height > 0 ? page.height : .max, page.data.count / page.row)
        guard height > 0, height <= 40_000, let provider = CGDataProvider(data: page.data as CFData),
              let image = CGImage(
                width: page.width, height: height, bitsPerComponent: 8, bitsPerPixel: 8 * page.parts, bytesPerRow: page.row,
                space: page.parts == 1 ? CGColorSpaceCreateDeviceGray() : CGColorSpaceCreateDeviceRGB(), bitmapInfo: [],
                provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent),
              let jpeg = scanJpeg(image)
        else { return }
        arrive(jpeg)
    }

    func scannerDevice(_ scanner: ICScannerDevice, didCompleteScanWithError error: Error?) {
        guard scanner == active else { return }
        finishPage()
        end(error == nil ? nil : "failed")
    }
}

/// Takes the picture that an iPhone or iPad sends. macOS makes the menu of devices.
private final class CameraTaker: NSView {
    override var acceptsFirstResponder: Bool { true }

    override func validRequestor(forSendType send: NSPasteboard.PasteboardType?, returnType: NSPasteboard.PasteboardType?) -> Any? {
        guard let returnType, NSImage.imageTypes.contains(returnType.rawValue) || returnType == .pdf else {
            return super.validRequestor(forSendType: send, returnType: returnType)
        }
        return self
    }

    @objc(readSelectionFromPasteboard:)
    func readSelection(from board: NSPasteboard) -> Bool {
        var any = false
        for item in board.pasteboardItems ?? [] {
            // A scanned document can have several pages and comes as a PDF.
            for type in [NSPasteboard.PasteboardType.pdf.rawValue, "public.jpeg", "public.heic", "public.png", "public.tiff"] {
                if let data = item.data(forType: NSPasteboard.PasteboardType(type)) {
                    arrive(data)
                    any = true
                    break
                }
            }
        }
        return any
    }
}

private var taker: CameraTaker?

/// Starts or stops looking for scanners. Stopping drops every page that was not taken.
@_cdecl("ns_scan_devices_run")
public func nsScanDevicesRun(_ on: Bool) {
    let used = takePages(on)
    guard on || used else { return }
    DispatchQueue.main.async {
        if on {
            Scanners.shared.browse()
        } else {
            Scanners.shared.stop()
            taker?.removeFromSuperview()
            taker = nil
        }
    }
}

/// Writes the state of the devices as JSON. Never call it from the main thread.
@_cdecl("ns_scan_devices_state")
public func nsScanDevicesState(_ len: UnsafeMutablePointer<Int>) -> UnsafeMutablePointer<UInt8>? {
    var state = DeviceState()
    DispatchQueue.main.sync {
        let all = Scanners.shared
        state.state = all.state
        state.problem = all.problem
        state.scanners = all.found.map { .init(id: $0.uuidString ?? $0.name ?? "", name: $0.name ?? "Scanner") }
    }
    state.waiting = waitingPages()
    guard let json = try? JSONEncoder().encode(state) else { return nil }
    return give(json, len)
}

@_cdecl("ns_scan_devices_scan")
public func nsScanDevicesScan(_ id: UnsafePointer<CChar>) {
    let id = String(cString: id)
    DispatchQueue.main.async { Scanners.shared.scan(id) }
}

@_cdecl("ns_scan_devices_stop")
public func nsScanDevicesStop() {
    guard devicesInUse() else { return }
    DispatchQueue.main.async {
        Scanners.shared.active?.cancelScan()
    }
}

/// Opens the system menu of iPhones and iPads at the pointer.
@_cdecl("ns_scan_camera_menu")
public func nsScanCameraMenu() {
    DispatchQueue.main.async {
        guard let window = NSApp.keyWindow, let content = window.contentView else { return }
        let view = taker ?? CameraTaker(frame: .zero)
        taker = view
        if view.superview !== content { content.addSubview(view) }
        let before = window.firstResponder
        window.makeFirstResponder(view)
        let menu = NSMenu()
        let item = NSMenuItem(title: "Import from iPhone or iPad", action: nil, keyEquivalent: "")
        item.identifier = NSMenuItem.importFromDeviceIdentifier
        menu.addItem(item)
        menu.popUp(positioning: nil, at: NSEvent.mouseLocation, in: nil)
        // The picture arrives later, and macOS remembers who asked.
        if let before, window.firstResponder === view { window.makeFirstResponder(before) }
    }
}
