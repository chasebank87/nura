import AppKit
import Foundation
import ImageCaptureCore
import ImageIO
import PDFKit
import UniformTypeIdentifiers
import Vision

// Reads printouts on this Mac. Pages and text stay in memory here. Rust keeps them encrypted.

/// The longest side of a page picture. Letter paper is about 300 dots for each inch at this size.
private let longest: CGFloat = 3300

/// An opened file. Pages are drawn one at a time, so a long PDF never sits in memory as pictures.
final class ScanFile {
    let pdf: PDFDocument?
    let images: CGImageSource?
    let count: Int

    init?(_ data: Data) {
        if data.starts(with: Data("%PDF-".utf8)) || data.prefix(1024).range(of: Data("%PDF-".utf8)) != nil {
            guard let document = PDFDocument(data: data), !document.isLocked, document.pageCount > 0 else { return nil }
            (pdf, images, count) = (document, nil, document.pageCount)
        } else {
            guard let source = CGImageSourceCreateWithData(data as CFData, [kCGImageSourceShouldCache: false] as CFDictionary),
                  CGImageSourceGetType(source) != nil, CGImageSourceGetCount(source) > 0,
                  CGImageSourceGetStatus(source) == .statusComplete, ScanFile.whole(data), ScanFile.fits(source)
            else { return nil }
            // Only a TIFF holds pages. Other kinds hold thumbnails or frames.
            let tiff = CGImageSourceGetType(source) as String? == UTType.tiff.identifier
            (pdf, images, count) = (nil, source, tiff ? CGImageSourceGetCount(source) : 1)
        }
    }

    /// False for a picture that would fill the memory once it is drawn. Letter paper at 1200 dots is 135 million.
    static func fits(_ source: CGImageSource) -> Bool {
        (0..<min(CGImageSourceGetCount(source), 201)).allSatisfy { index in
            let all = CGImageSourceCopyPropertiesAtIndex(source, index, nil) as? [CFString: Any]
            guard let width = all?[kCGImagePropertyPixelWidth] as? Double, let height = all?[kCGImagePropertyPixelHeight] as? Double
            else { return index > 0 }
            return width * height <= 200_000_000
        }
    }

    /// False for a picture that was cut off. ImageIO draws what is there, and people could be missing from it.
    static func whole(_ data: Data) -> Bool {
        let end = data.suffix(max(data.count / 2, min(data.count, 64)))
        if data.starts(with: [0x89, 0x50, 0x4E, 0x47]) { return end.range(of: Data("IEND".utf8)) != nil }
        if data.starts(with: [0xFF, 0xD8, 0xFF]) { return end.range(of: Data([0xFF, 0xD9])) != nil }
        return true
    }

    func page(_ index: Int) -> CGImage? {
        if let page = pdf?.page(at: index) {
            let box = page.bounds(for: .cropBox)
            let turned = page.rotation % 180 != 0
            let size = turned ? CGSize(width: box.height, height: box.width) : box.size
            guard size.width > 1, size.height > 1, size.width < 1_000_000, size.height < 1_000_000 else { return nil }
            let scale = min(longest / max(size.width, size.height), 300 / 72 * 2)
            guard let canvas = blank(Int(size.width * scale), Int(size.height * scale)) else { return nil }
            canvas.scaleBy(x: scale, y: scale)
            page.draw(with: .cropBox, to: canvas)
            return canvas.makeImage()
        }
        guard let images else { return nil }
        // Follows the turn that a camera wrote into the file.
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: longest, kCGImageSourceShouldCache: false,
        ]
        guard let image = CGImageSourceCreateThumbnailAtIndex(images, index, options as CFDictionary),
              let canvas = blank(image.width, image.height)
        else { return nil }
        // On white, so a clear background never turns black.
        canvas.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
        return canvas.makeImage()
    }
}

private func blank(_ width: Int, _ height: Int) -> CGContext? {
    guard width > 0, height > 0, width <= 20_000, height <= 20_000,
          let canvas = CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
    else { return nil }
    canvas.setFillColor(CGColor(gray: 1, alpha: 1))
    canvas.fill(CGRect(x: 0, y: 0, width: width, height: height))
    canvas.interpolationQuality = .high
    return canvas
}

func scanJpeg(_ image: CGImage) -> Data? {
    let out = NSMutableData()
    guard let target = CGImageDestinationCreateWithData(out, UTType.jpeg.identifier as CFString, 1, nil) else { return nil }
    CGImageDestinationAddImage(target, image, [kCGImageDestinationLossyCompressionQuality: 0.88] as CFDictionary)
    return CGImageDestinationFinalize(target) ? out as Data : nil
}

/// Turns an image clockwise by degrees, on a white page big enough to hold it.
func turned(_ image: CGImage, _ degrees: Double) -> CGImage? {
    let angle = degrees * .pi / 180
    let (w, h) = (Double(image.width), Double(image.height))
    let straight = degrees.truncatingRemainder(dividingBy: 90) == 0
    let width = abs(w * cos(angle)) + abs(h * sin(angle)), height = abs(w * sin(angle)) + abs(h * cos(angle))
    guard let canvas = straight ? blank(Int(width.rounded()), Int(height.rounded())) : blank(Int(width.rounded(.up)), Int(height.rounded(.up)))
    else { return nil }
    canvas.translateBy(x: CGFloat(canvas.width) / 2, y: CGFloat(canvas.height) / 2)
    canvas.rotate(by: -angle)
    canvas.draw(image, in: CGRect(x: -w / 2, y: -h / 2, width: w, height: h))
    return canvas.makeImage()
}

private func recognize(_ image: CGImage) -> [VNRecognizedTextObservation] {
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    // Correction changes names and numbers into words it knows.
    request.usesLanguageCorrection = false
    // So names with accents keep them.
    request.recognitionLanguages = ["en-US", "es-ES"]
    try? VNImageRequestHandler(cgImage: image).perform([request])
    return request.results ?? []
}

/// The way one line of text runs, in degrees counterclockwise, in pixels.
private func slope(_ line: VNRecognizedTextObservation, _ image: CGImage) -> Double {
    let dx = (line.bottomRight.x - line.bottomLeft.x) * CGFloat(image.width)
    let dy = (line.bottomRight.y - line.bottomLeft.y) * CGFloat(image.height)
    return Double(atan2(dy, dx)) * 180 / .pi
}

/// How far the lines of a page lean, in degrees counterclockwise. The boxes that Vision draws around text are
/// too rough for this, so it looks for the turn where dark dots stack into the sharpest rows.
private func lean(_ image: CGImage) -> Double {
    guard let small = shrunk(image, 1000), let data = small.dataProvider?.data, let bytes = CFDataGetBytePtr(data) else { return 0 }
    let (width, height, row, step) = (small.width, small.height, small.bytesPerRow, small.bitsPerPixel / 8)
    guard step >= 3 else { return 0 }
    var dots: [(x: Double, y: Double)] = []
    for y in 0..<height {
        for x in 0..<width where bytes[y * row + x * step + 1] < 130 { dots.append((Double(x), Double(y))) }
    }
    // Nothing to measure, or a photo that is mostly dark.
    guard dots.count > 200, dots.count < width * height / 3 else { return 0 }
    func sharpness(_ degrees: Double) -> Double {
        let angle = degrees * .pi / 180
        let (c, s) = (cos(angle), sin(angle))
        var bins = [Double](repeating: 0, count: width + height * 2 + 2)
        for dot in dots {
            let at = Int(dot.y * c + dot.x * s) + width / 2
            if at >= 0, at < bins.count { bins[at] += 1 }
        }
        return bins.reduce(0) { $0 + $1 * $1 }
    }
    func best(_ all: [Double]) -> Double { all.map { ($0, sharpness($0)) }.max { $0.1 < $1.1 }?.0 ?? 0 }
    let rough = best(stride(from: -12.0, through: 12, by: 0.5).map { $0 })
    let fine = best(stride(from: rough - 0.4, through: rough + 0.4, by: 0.1).map { $0 })
    // A best turn at the edge is no peak.
    return abs(fine) > 11.5 ? 0 : fine
}

/// How well text reads at this turn. Upside-down text reads as few, unsure and short pieces.
private func score(_ image: CGImage) -> Double {
    recognize(image).reduce(0) { sum, line in
        guard let best = line.topCandidates(1).first, abs(slope(line, image)) < 30 else { return sum }
        return sum + Double(best.confidence * best.confidence) * Double(best.string.filter { $0.isLetter || $0.isNumber }.count)
    }
}

/// The quarter turn, clockwise, that makes the page upright.
private func quarter(_ image: CGImage) -> Double {
    guard let small = shrunk(image, 1500) else { return 0 }
    var best = (turn: 0.0, score: score(small) * 1.15)
    // A page that reads well stays as it is.
    for turn in [90.0, 180.0, 270.0] {
        guard let candidate = turned(small, turn) else { continue }
        let value = score(candidate)
        if value > best.score { best = (turn, value) }
    }
    return best.turn
}

private func shrunk(_ image: CGImage, _ side: CGFloat) -> CGImage? {
    let scale = min(1, side / CGFloat(max(image.width, image.height)))
    guard scale < 1, let canvas = blank(Int(CGFloat(image.width) * scale), Int(CGFloat(image.height) * scale)) else { return image }
    canvas.draw(image, in: CGRect(x: 0, y: 0, width: canvas.width, height: canvas.height))
    return canvas.makeImage()
}

private struct ScanWord: Encodable {
    let t: String
    let c: Float
    let x: Double
    let y: Double
    let w: Double
    let h: Double
}

/// Words with their boxes. Both directions are measured in page widths, from the top left.
private func words(_ lines: [VNRecognizedTextObservation], _ image: CGImage) -> [ScanWord] {
    let ratio = Double(image.height) / Double(image.width)
    var out: [ScanWord] = []
    for line in lines {
        // In a small part of a page the reader can take a few words upside down. They read as noise.
        guard abs(slope(line, image)) < 45, let best = line.topCandidates(1).first else { continue }
        let text = best.string
        var at = text.startIndex
        while at < text.endIndex {
            guard let start = text[at...].firstIndex(where: { !$0.isWhitespace }) else { break }
            let end = text[start...].firstIndex(where: { $0.isWhitespace }) ?? text.endIndex
            let box = (try? best.boundingBox(for: start..<end))?.boundingBox ?? line.boundingBox
            out.append(ScanWord(
                t: String(text[start..<end]), c: best.confidence, x: box.minX, y: (1 - box.maxY) * ratio,
                w: box.width, h: box.height * ratio))
            at = end
        }
    }
    return out
}

private func give(_ data: Data, _ len: UnsafeMutablePointer<Int>) -> UnsafeMutablePointer<UInt8>? {
    guard let out = malloc(max(1, data.count))?.assumingMemoryBound(to: UInt8.self) else { return nil }
    data.copyBytes(to: out, count: data.count)
    len.pointee = data.count
    return out
}

@_cdecl("ns_scan_free")
public func nsScanFree(_ bytes: UnsafeMutablePointer<UInt8>?) { free(bytes) }

/// Opens a PDF or image. Returns nil for a file that is damaged, protected or of another kind.
@_cdecl("ns_scan_open")
public func nsScanOpen(_ bytes: UnsafePointer<UInt8>, _ len: Int, _ count: UnsafeMutablePointer<Int>) -> UnsafeMutableRawPointer? {
    autoreleasepool {
        guard len > 0, let file = ScanFile(Data(bytes: bytes, count: len)) else { return nil }
        count.pointee = file.count
        return Unmanaged.passRetained(file).toOpaque()
    }
}

@_cdecl("ns_scan_close")
public func nsScanClose(_ handle: UnsafeMutableRawPointer) { Unmanaged<ScanFile>.fromOpaque(handle).release() }

/// Draws one page as a JPEG.
@_cdecl("ns_scan_page")
public func nsScanPage(_ handle: UnsafeMutableRawPointer, _ index: Int, _ len: UnsafeMutablePointer<Int>) -> UnsafeMutablePointer<UInt8>? {
    autoreleasepool {
        guard let image = Unmanaged<ScanFile>.fromOpaque(handle).takeUnretainedValue().page(index), let data = scanJpeg(image)
        else { return nil }
        return give(data, len)
    }
}

private let haltLock = NSLock()
private var halted = false

/// Stops reading between two parts of a page, or lets it go on.
@_cdecl("ns_scan_halt")
public func nsScanHalt(_ on: Bool) {
    haltLock.lock()
    halted = on
    haltLock.unlock()
}

private func stopped() -> Bool {
    haltLock.lock()
    defer { haltLock.unlock() }
    return halted
}

/// One look at a part of a page. Its edges are in page widths, so a word that it cuts through can be told apart.
private struct ScanReading: Encodable {
    /// Readings of the same size are one look, so two of them agree by chance more often.
    let size: Int
    let left: Double
    let top: Double
    let right: Double
    let bottom: Double
    let words: [ScanWord]
}

private struct ScanPage: Encodable {
    let width: Int
    let height: Int
    let readings: [ScanReading]
}

private func dark(_ image: CGImage, _ box: CGRect) -> Bool {
    guard let part = image.cropping(to: box), let small = shrunk(part, 300), let data = small.dataProvider?.data, let bytes = CFDataGetBytePtr(data)
    else { return true }
    let (row, step) = (small.bytesPerRow, small.bitsPerPixel / 8)
    for y in 0..<small.height {
        for x in 0..<small.width where bytes[y * row + x * step] < 205 { return true }
    }
    return false
}

/// Reads a part of the page, drawn at `scale`. Boxes come back in page widths.
private func look(_ image: CGImage, _ box: CGRect, _ scale: CGFloat, _ size: Int) -> ScanReading? {
    autoreleasepool {
        guard let part = image.cropping(to: box.integral) else { return nil }
        var target = part
        if scale != 1 {
            guard let canvas = blank(Int(CGFloat(part.width) * scale), Int(CGFloat(part.height) * scale)) else { return nil }
            canvas.draw(part, in: CGRect(x: 0, y: 0, width: canvas.width, height: canvas.height))
            guard let drawn = canvas.makeImage() else { return nil }
            target = drawn
        }
        let wide = Double(image.width), share = Double(box.integral.width) / wide
        let (x, y) = (Double(box.integral.minX) / wide, Double(box.integral.minY) / wide)
        let found = words(recognize(target), target).map { w in
            ScanWord(t: w.t, c: w.c, x: x + w.x * share, y: y + w.y * share, w: w.w * share, h: w.h * share)
        }
        return ScanReading(
            size: size, left: x, top: y, right: x + share, bottom: y + Double(box.integral.height) / wide, words: found)
    }
}

/// Overlapping parts of a page. Whole pages of small print lose most of their cells.
private func parts(_ image: CGImage, _ columns: Int, _ rows: Int) -> [CGRect] {
    let (w, h) = (CGFloat(image.width), CGFloat(image.height))
    // A part overlaps the next one by a fifth of a page, which is more than the longest value.
    func spans(_ count: Int, _ side: CGFloat, _ over: CGFloat) -> [(CGFloat, CGFloat)] {
        let size = (side + over * CGFloat(count - 1)) / CGFloat(count)
        return (0..<count).map { (CGFloat($0) * (size - over), size) }
    }
    let across = spans(columns, w, w * 0.18), down = spans(rows, h, w * 0.04)
    return down.flatMap { v in across.map { CGRect(x: $0.0, y: v.0, width: $0.1, height: v.1) } }
}

private func answer(_ json: Data, _ picture: Data?, _ gray: (width: Int, height: Int, bytes: Data)?) -> Data {
    func size(_ n: Int) -> Data { withUnsafeBytes(of: UInt32(n).littleEndian) { Data($0) } }
    var out = size(json.count)
    out.append(json)
    out.append(size(picture?.count ?? 0))
    if let picture { out.append(picture) }
    out.append(size(gray?.width ?? 0))
    out.append(size(gray?.height ?? 0))
    if let gray { out.append(gray.bytes) }
    return out
}

/// The page in gray, small enough to look for ink in. Letter paper is about 150 dots for each inch.
private func gray(_ image: CGImage) -> (width: Int, height: Int, bytes: Data)? {
    let scale = min(1, 1650 / CGFloat(max(image.width, image.height)))
    let (width, height) = (max(1, Int(CGFloat(image.width) * scale)), max(1, Int(CGFloat(image.height) * scale)))
    var bytes = Data(count: width * height)
    let ok = bytes.withUnsafeMutableBytes { raw -> Bool in
        guard let canvas = CGContext(
            data: raw.baseAddress, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width,
            space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue)
        else { return false }
        canvas.interpolationQuality = .high
        canvas.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        return true
    }
    return ok ? (width, height, bytes) : nil
}

/// Straightens and reads a page picture in overlapping parts, at two sizes. The answer is JSON, a new JPEG when
/// the page was turned, and the page in gray. Each has its size before it. `turn` is clockwise. Without `auto`
/// the page is turned by that and nothing else.
@_cdecl("ns_scan_read")
public func nsScanRead(
    _ bytes: UnsafePointer<UInt8>, _ len: Int, _ turn: Int32, _ auto: Bool, _ outLen: UnsafeMutablePointer<Int>
) -> UnsafeMutablePointer<UInt8>? {
    autoreleasepool {
        guard let file = ScanFile(Data(bytes: bytes, count: len)), var image = file.page(0) else { return nil }
        var moved = false
        func move(_ degrees: Double) {
            guard degrees != 0, let next = turned(image, degrees) else { return }
            (image, moved) = (next, true)
        }
        move(Double(turn))
        if auto { move(quarter(image)) }
        let tilt = auto ? lean(image) : 0
        if abs(tilt) > 0.2 { move(tilt) }
        var readings: [ScanReading] = []
        // 300 and 200 dots for each inch of letter paper. A small picture is drawn bigger instead.
        let second: CGFloat = max(image.width, image.height) >= 2400 ? 0.67 : 1.3
        for (size, scale, columns, rows) in [(0, CGFloat(1), 3, 3), (1, second, 2, 2)] {
            for part in parts(image, columns, rows) where dark(image, part) {
                if stopped() { return nil }
                if let reading = look(image, part, scale, size) { readings.append(reading) }
            }
        }
        let page = ScanPage(width: image.width, height: image.height, readings: readings)
        guard let json = try? JSONEncoder().encode(page) else { return nil }
        var picture: Data?
        if moved {
            guard let data = scanJpeg(image) else { return nil }
            picture = data
        }
        return give(answer(json, picture, gray(image)), outLen)
    }
}

/// Reads parts of a page once more, drawn bigger. Each box is x, y, width and height in page widths.
@_cdecl("ns_scan_again")
public func nsScanAgain(
    _ bytes: UnsafePointer<UInt8>, _ len: Int, _ boxes: UnsafePointer<Double>, _ count: Int, _ outLen: UnsafeMutablePointer<Int>
) -> UnsafeMutablePointer<UInt8>? {
    autoreleasepool {
        guard let image = ScanFile(Data(bytes: bytes, count: len))?.page(0) else { return nil }
        let side = CGFloat(image.width), whole = CGRect(x: 0, y: 0, width: image.width, height: image.height)
        var readings: [ScanReading] = []
        for i in 0..<count {
            if stopped() { return nil }
            let box = CGRect(x: boxes[i * 4] * side, y: boxes[i * 4 + 1] * side, width: boxes[i * 4 + 2] * side, height: boxes[i * 4 + 3] * side)
            let part = box.intersection(whole)
            guard part.width > 4, part.height > 4 else { continue }
            for (size, scale) in [(2, CGFloat(1.3)), (3, CGFloat(0.8))] {
                if let reading = look(image, part, scale, size) { readings.append(reading) }
            }
        }
        guard let json = try? JSONEncoder().encode(ScanPage(width: image.width, height: image.height, readings: readings)) else { return nil }
        return give(answer(json, nil, nil), outLen)
    }
}

/// Paints over parts of a picture. Each box is x, y, width and height in page widths, from the top left.
@_cdecl("ns_scan_cover")
public func nsScanCover(
    _ bytes: UnsafePointer<UInt8>, _ len: Int, _ boxes: UnsafePointer<Double>, _ count: Int, _ outLen: UnsafeMutablePointer<Int>
) -> UnsafeMutablePointer<UInt8>? {
    autoreleasepool {
        guard let image = ScanFile(Data(bytes: bytes, count: len))?.page(0), let canvas = blank(image.width, image.height) else { return nil }
        canvas.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
        canvas.setFillColor(CGColor(gray: 0, alpha: 1))
        let side = Double(image.width)
        for i in 0..<count {
            let (x, y, w, h) = (boxes[i * 4], boxes[i * 4 + 1], boxes[i * 4 + 2], boxes[i * 4 + 3])
            // The boxes that Vision draws can cut off the edges of letters.
            let edge = h * 0.2
            canvas.fill(CGRect(x: (x - edge) * side, y: Double(image.height) - (y + h + edge) * side, width: (w + edge * 2) * side, height: (h + edge * 2) * side))
        }
        guard let covered = canvas.makeImage(), let data = scanJpeg(covered) else { return nil }
        return give(data, outLen)
    }
}

// Devices. A scanner sends bands of a picture and Continuity Camera sends image data, so no file is made.

private let deviceLock = NSLock()
private var arrived: [Data] = []
/// Pages that the app may still take. A lock ends it, so a late page is dropped.
private var taking = false
private let deviceLimit = 200

private func arrive(_ data: Data) {
    deviceLock.lock()
    defer { deviceLock.unlock() }
    if taking, arrived.count < deviceLimit { arrived.append(data) }
}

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
/// Devices are touched only after the user asked for them.
private var devicesUsed = false

/// Starts or stops looking for scanners. Stopping drops every page that was not taken.
@_cdecl("ns_scan_devices_run")
public func nsScanDevicesRun(_ on: Bool) {
    deviceLock.lock()
    taking = on
    if !on { arrived = [] }
    let used = devicesUsed
    devicesUsed = on
    deviceLock.unlock()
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
    deviceLock.lock()
    state.waiting = arrived.count
    deviceLock.unlock()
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
    deviceLock.lock()
    let used = devicesUsed
    deviceLock.unlock()
    guard used else { return }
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

/// Takes one page that arrived, or nil.
@_cdecl("ns_scan_devices_take")
public func nsScanDevicesTake(_ len: UnsafeMutablePointer<Int>) -> UnsafeMutablePointer<UInt8>? {
    deviceLock.lock()
    let data = arrived.isEmpty ? nil : arrived.removeFirst()
    deviceLock.unlock()
    return data.flatMap { give($0, len) }
}
