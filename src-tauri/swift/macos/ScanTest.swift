import AppKit
import Foundation
import UniformTypeIdentifiers

// Only tests call this, and the linker leaves it out of the app.

private struct Piece: Decodable {
    let x: CGFloat
    let y: CGFloat
    let size: CGFloat
    let text: String
}

private struct Drawing: Decodable {
    let width: CGFloat
    let height: CGFloat
    /// Degrees clockwise.
    let turn: CGFloat
    let pdf: Bool
    let font: String
    let pages: [[Piece]]
}

/// Draws invented printouts in memory, as a PDF with every page or a PNG of the first one.
@_cdecl("ns_scan_draw_for_test")
public func nsScanDrawForTest(_ bytes: UnsafePointer<UInt8>, _ len: Int, _ outLen: UnsafeMutablePointer<Int>) -> UnsafeMutablePointer<UInt8>? {
    guard let d = try? JSONDecoder().decode(Drawing.self, from: Data(bytes: bytes, count: len)) else { return nil }
    let angle = d.turn * .pi / 180
    let size = CGSize(
        width: (abs(d.width * cos(angle)) + abs(d.height * sin(angle))).rounded(),
        height: (abs(d.width * sin(angle)) + abs(d.height * cos(angle))).rounded())
    func draw(_ pieces: [Piece], _ canvas: CGContext) {
        canvas.setFillColor(CGColor(gray: 1, alpha: 1))
        canvas.fill(CGRect(origin: .zero, size: size))
        canvas.translateBy(x: size.width / 2, y: size.height / 2)
        canvas.rotate(by: -angle)
        canvas.translateBy(x: -d.width / 2, y: -d.height / 2)
        for piece in pieces {
            let font = CTFontCreateWithName(d.font as CFString, piece.size, nil)
            let text = CFAttributedStringCreate(nil, piece.text as CFString, [kCTFontAttributeName: font] as CFDictionary)!
            canvas.textPosition = CGPoint(x: piece.x, y: d.height - piece.y)
            CTLineDraw(CTLineCreateWithAttributedString(text), canvas)
        }
    }
    let out = NSMutableData()
    if d.pdf {
        var box = CGRect(origin: .zero, size: size)
        guard let target = CGDataConsumer(data: out), let canvas = CGContext(consumer: target, mediaBox: &box, nil) else { return nil }
        for page in d.pages {
            canvas.beginPDFPage(nil)
            draw(page, canvas)
            canvas.endPDFPage()
        }
        canvas.closePDF()
    } else {
        guard let canvas = CGContext(
            data: nil, width: Int(size.width), height: Int(size.height), bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
        else { return nil }
        draw(d.pages.first ?? [], canvas)
        guard let image = canvas.makeImage(), let data = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])
        else { return nil }
        out.append(data)
    }
    guard let copy = malloc(max(1, out.length))?.assumingMemoryBound(to: UInt8.self) else { return nil }
    (out as Data).copyBytes(to: copy, count: out.length)
    outLen.pointee = out.length
    return copy
}

private struct SheetCell: Decodable {
    let x: CGFloat
    /// Where the text is cut.
    let left: CGFloat
    let right: CGFloat
    /// Ends at x instead of starting there.
    let end: Bool
    let text: String
    let gray: CGFloat
    let bold: Bool
}

private struct SheetRow: Decodable {
    let y: CGFloat
    let cells: [SheetCell]
}

private struct SheetPage: Decodable {
    /// Degrees clockwise, in quarters.
    let turn: CGFloat
    /// Degrees that a row leans at the top and at the bottom of the page.
    let top: CGFloat
    let bottom: CGFloat
    let scale: CGFloat
    let dx: CGFloat
    let dy: CGFloat
    let rows: [SheetRow]
    /// x, y, radius and gray.
    let smudges: [[CGFloat]]
    /// x and width of marks along the whole height.
    let edges: [[CGFloat]]
    /// Only random prints have these: how far the middle of a row hangs, how grainy and how soft the picture is, and
    /// places where the print is paler (below 1) or heavier, as x, y, radius and strength.
    let bow: CGFloat?
    let grain: CGFloat?
    let soft: Int?
    let fades: [[CGFloat]]?
}

private struct Sheet: Decodable {
    let size: CGFloat
    let font: String?
    let seed: UInt64?
    let pages: [SheetPage]
}

/// What a scanner does to the picture of a page.
private func worn(_ canvas: CGContext, _ page: SheetPage, _ random: () -> CGFloat) {
    guard let data = canvas.data else { return }
    let (w, h, row) = (canvas.width, canvas.height, canvas.bytesPerRow)
    let dots = data.bindMemory(to: UInt8.self, capacity: row * h)
    for _ in 0..<(page.soft ?? 0) {
        for y in 0..<h {
            var before = Int(dots[y * row])
            for x in 1..<(w - 1) {
                let here = Int(dots[y * row + x])
                dots[y * row + x] = UInt8((before + 2 * here + Int(dots[y * row + x + 1])) / 4)
                before = here
            }
        }
        for x in 0..<w {
            var before = Int(dots[x])
            for y in 1..<(h - 1) {
                let here = Int(dots[y * row + x])
                dots[y * row + x] = UInt8((before + 2 * here + Int(dots[(y + 1) * row + x])) / 4)
                before = here
            }
        }
    }
    let fades = page.fades ?? [], grain = page.grain ?? 0
    for y in 0..<h {
        for x in 0..<w {
            var ink: CGFloat = 1
            for f in fades {
                let d = (pow(CGFloat(x) - f[0], 2) + pow(CGFloat(y) - f[1], 2)) / (f[2] * f[2])
                if d < 4 { ink *= 1 + (f[3] - 1) * exp(-d) }
            }
            let v = 245 - (245 - CGFloat(dots[y * row + x])) * ink + (random() + random() - 1) * grain
            dots[y * row + x] = UInt8(max(0, min(255, v)))
        }
    }
}

/// Draws an invented spreadsheet print and scans it: 3300 by 2550 dots, as a PDF that holds only pictures.
@_cdecl("ns_scan_sheet_for_test")
public func nsScanSheetForTest(_ bytes: UnsafePointer<UInt8>, _ len: Int, _ outLen: UnsafeMutablePointer<Int>) -> UnsafeMutablePointer<UInt8>? {
    guard let sheet = try? JSONDecoder().decode(Sheet.self, from: Data(bytes: bytes, count: len)) else { return nil }
    let (width, height) = (3300, 2550)
    let out = NSMutableData()
    var nothing = CGRect(x: 0, y: 0, width: 792, height: 612)
    guard let target = CGDataConsumer(data: out), let pdf = CGContext(consumer: target, mediaBox: &nothing, nil) else { return nil }
    var seed: UInt64 = sheet.seed ?? 7
    func random() -> CGFloat {
        seed = seed &* 6364136223846793005 &+ 1442695040888963407
        return CGFloat((seed >> 33) % 100_000) / 100_000
    }
    for page in sheet.pages {
        guard let canvas = CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceGray(),
            bitmapInfo: CGImageAlphaInfo.none.rawValue)
        else { return nil }
        canvas.setFillColor(CGColor(gray: 0.97, alpha: 1))
        canvas.fill(CGRect(x: 0, y: 0, width: width, height: height))
        for edge in page.edges {
            canvas.setFillColor(CGColor(gray: 0.35, alpha: 1))
            canvas.fill(CGRect(x: edge[0], y: 0, width: edge[1], height: CGFloat(height)))
        }
        for smudge in page.smudges {
            for _ in 0..<60 {
                let side = smudge[2] * (0.2 + random() * 0.5)
                canvas.setFillColor(CGColor(gray: smudge[3], alpha: 0.12))
                canvas.fillEllipse(in: CGRect(
                    x: smudge[0] + (random() - 0.5) * smudge[2], y: CGFloat(height) - smudge[1] + (random() - 0.5) * smudge[2],
                    width: side, height: side))
            }
        }
        for _ in 0..<400 {
            canvas.setFillColor(CGColor(gray: 0.4, alpha: 0.7))
            canvas.fill(CGRect(x: random() * CGFloat(width), y: random() * CGFloat(height), width: 1 + random() * 2, height: 1 + random() * 2))
        }
        for row in page.rows {
            let y = row.y * page.scale + page.dy
            let angle = (page.top + (page.bottom - page.top) * y / CGFloat(height)) * .pi / 180
            canvas.saveGState()
            canvas.translateBy(x: CGFloat(width) / 2, y: CGFloat(height) - y)
            canvas.rotate(by: -angle)
            canvas.translateBy(x: -CGFloat(width) / 2 + page.dx, y: 0)
            canvas.scaleBy(x: page.scale, y: page.scale)
            let drawn = row.cells.map { cell -> (SheetCell, CTLine, CGFloat) in
                let font = CTFontCreateWithName(((sheet.font ?? "Helvetica") + (cell.bold ? "-Bold" : "")) as CFString, sheet.size, nil)
                let attributes = [kCTFontAttributeName: font, kCTForegroundColorAttributeName: CGColor(gray: cell.gray, alpha: 1)] as CFDictionary
                let line = CTLineCreateWithAttributedString(CFAttributedStringCreate(nil, cell.text as CFString, attributes)!)
                return (cell, line, CGFloat(CTLineGetTypographicBounds(line, nil, nil, nil)))
            }
            for (cell, line, wide) in drawn {
                canvas.saveGState()
                canvas.clip(to: CGRect(x: cell.left, y: -sheet.size, width: cell.right - cell.left, height: sheet.size * 3))
                let x = cell.end ? cell.x - wide : cell.x
                canvas.textPosition = CGPoint(x: x, y: (page.bow ?? 0) * pow((x - 1400) / 1400, 2))
                CTLineDraw(line, canvas)
                canvas.restoreGState()
            }
            canvas.restoreGState()
        }
        if page.grain != nil { worn(canvas, page, random) }
        guard let flat = canvas.makeImage(), let jpeg = turned(flat, page.turn).flatMap(scanJpeg),
              let source = CGImageSourceCreateWithData(jpeg as CFData, nil), let image = CGImageSourceCreateImageAtIndex(source, 0, nil)
        else { return nil }
        var box = CGRect(x: 0, y: 0, width: CGFloat(image.width) * 0.24, height: CGFloat(image.height) * 0.24)
        pdf.beginPage(mediaBox: &box)
        pdf.draw(image, in: box)
        pdf.endPage()
    }
    pdf.closePDF()
    guard let copy = malloc(max(1, out.length))?.assumingMemoryBound(to: UInt8.self) else { return nil }
    (out as Data).copyBytes(to: copy, count: out.length)
    outLen.pointee = out.length
    return copy
}

private struct ScreenOp: Decodable {
    /// "rect", "box", "line" or "text".
    let k: String
    let r: [CGFloat]?
    let p: [CGFloat]?
    let c: [CGFloat]?
    let w: CGFloat?
    let x: CGFloat?
    let y: CGFloat?
    let s: CGFloat?
    let t: String?
    let f: String?
    let clip: [CGFloat]?
    /// Text that ends at x, or is centered on it.
    let end: Bool?
    let mid: Bool?
}

private struct ScreenShot: Decodable {
    /// The screen in dots, from the top left.
    let screen: [Int]
    let background: [CGFloat]
    let ops: [ScreenOp]
    /// The photo in pixels, and the matrix that takes a photo pixel to a screen dot.
    let photo: [Int]
    let matrix: [Double]
    /// How dark the gaps between screen pixels are, which the camera turns into moiré.
    let grid: Double
    /// Strength, period in photo pixels and angle in degrees of bands the camera adds.
    let moire: [Double]
    let blur: Int
    let noise: Double
    /// x, y, radius and strength of a glare, in photo pixels.
    let light: [Double]
    let bezel: [Double]
    let desk: [Double]
    /// How wide the bezel is around the screen, in screen dots.
    let rim: Double
    let quality: Double
    let seed: UInt64
}

/// Draws an invented screen and photographs it: perspective, the pixel grid, moiré, blur, glare and noise. A JPEG.
@_cdecl("ns_scan_screen_for_test")
public func nsScanScreenForTest(_ bytes: UnsafePointer<UInt8>, _ len: Int, _ outLen: UnsafeMutablePointer<Int>) -> UnsafeMutablePointer<UInt8>? {
    guard let shot = try? JSONDecoder().decode(ScreenShot.self, from: Data(bytes: bytes, count: len)) else { return nil }
    let (sw, sh) = (shot.screen[0], shot.screen[1])
    guard let screen = CGContext(
        data: nil, width: sw, height: sh, bitsPerComponent: 8, bytesPerRow: sw * 4,
        space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
    else { return nil }
    func color(_ c: [CGFloat]?) -> CGColor {
        let c = c ?? [0, 0, 0]
        return CGColor(srgbRed: c[0] / 255, green: c[1] / 255, blue: c[2] / 255, alpha: 1)
    }
    func flip(_ r: [CGFloat]) -> CGRect { CGRect(x: r[0], y: CGFloat(sh) - r[1] - r[3], width: r[2], height: r[3]) }
    screen.setFillColor(color(shot.background))
    screen.fill(CGRect(x: 0, y: 0, width: sw, height: sh))
    for op in shot.ops {
        switch op.k {
        case "rect":
            screen.setFillColor(color(op.c))
            screen.fill(flip(op.r ?? [0, 0, 0, 0]))
        case "box":
            screen.setStrokeColor(color(op.c))
            screen.setLineWidth(op.w ?? 1)
            screen.stroke(flip(op.r ?? [0, 0, 0, 0]))
        case "line":
            let p = op.p ?? [0, 0, 0, 0]
            screen.setStrokeColor(color(op.c))
            screen.setLineWidth(op.w ?? 1)
            screen.move(to: CGPoint(x: p[0], y: CGFloat(sh) - p[1]))
            screen.addLine(to: CGPoint(x: p[2], y: CGFloat(sh) - p[3]))
            screen.strokePath()
        default:
            let font = CTFontCreateWithName((op.f ?? "Helvetica") as CFString, op.s ?? 20, nil)
            let attributes = [kCTFontAttributeName: font, kCTForegroundColorAttributeName: color(op.c)] as CFDictionary
            let line = CTLineCreateWithAttributedString(CFAttributedStringCreate(nil, (op.t ?? "") as CFString, attributes)!)
            let wide = CGFloat(CTLineGetTypographicBounds(line, nil, nil, nil))
            screen.saveGState()
            if let clip = op.clip { screen.clip(to: flip(clip)) }
            let x = (op.x ?? 0) - (op.end == true ? wide : op.mid == true ? wide / 2 : 0)
            screen.textPosition = CGPoint(x: x, y: CGFloat(sh) - (op.y ?? 0))
            CTLineDraw(line, screen)
            screen.restoreGState()
        }
    }
    guard let source = screen.data?.bindMemory(to: UInt8.self, capacity: sw * sh * 4) else { return nil }
    // The gaps between the pixels of the screen, every other dot.
    if shot.grid > 0 {
        for y in 0..<sh {
            for x in 0..<sw where x % 2 == 1 || y % 2 == 1 {
                for k in 0..<3 {
                    let at = (y * sw + x) * 4 + k
                    source[at] = UInt8(Double(source[at]) * (1 - shot.grid))
                }
            }
        }
    }
    let (pw, ph) = (shot.photo[0], shot.photo[1])
    var photo = [Double](repeating: 0, count: pw * ph * 3)
    var seed = shot.seed
    func random() -> Double {
        seed = seed &* 6364136223846793005 &+ 1442695040888963407
        return Double((seed >> 33) % 100_000) / 100_000
    }
    let m = shot.matrix
    let angle = (shot.moire.count > 2 ? shot.moire[2] : 0) * .pi / 180
    for v in 0..<ph {
        for u in 0..<pw {
            let (fu, fv) = (Double(u) + 0.5, Double(v) + 0.5)
            let z = m[6] * fu + m[7] * fv + m[8]
            let x = (m[0] * fu + m[1] * fv + m[2]) / z, y = (m[3] * fu + m[4] * fv + m[5]) / z
            var rgb: [Double]
            if x >= 0, y >= 0, x < Double(sw - 1), y < Double(sh - 1) {
                // Bilinear, without smoothing first, as a sensor samples the screen.
                let (x0, y0) = (Int(x), Int(y))
                let (ax, ay) = (x - Double(x0), y - Double(y0))
                rgb = (0..<3).map { k in
                    let p = { (xx: Int, yy: Int) in Double(source[(yy * sw + xx) * 4 + k]) }
                    return (p(x0, y0) * (1 - ax) + p(x0 + 1, y0) * ax) * (1 - ay) + (p(x0, y0 + 1) * (1 - ax) + p(x0 + 1, y0 + 1) * ax) * ay
                }
            } else {
                let out = max(-x, x - Double(sw), -y, y - Double(sh))
                rgb = out < shot.rim ? shot.bezel : shot.desk
            }
            var gain = 1.0
            if shot.moire.count > 1, shot.moire[0] > 0 {
                let along = fu * cos(angle) + fv * sin(angle), across = -fu * sin(angle) + fv * cos(angle)
                // Bands that bend slowly, as two grids that nearly line up beat against each other.
                gain *= 1 + shot.moire[0] * sin(2 * .pi * (along / shot.moire[1] + 0.6 * sin(2 * .pi * across / (shot.moire[1] * 9))))
            }
            if shot.light.count == 4, shot.light[3] != 0 {
                let d = (pow(fu - shot.light[0], 2) + pow(fv - shot.light[1], 2)) / (shot.light[2] * shot.light[2])
                gain += shot.light[3] * exp(-d)
            }
            let n = (random() + random() - 1) * shot.noise
            for k in 0..<3 { photo[(v * pw + u) * 3 + k] = rgb[k] * gain + n }
        }
    }
    // A lens that is a little soft.
    for _ in 0..<shot.blur {
        var next = photo
        for v in 1..<(ph - 1) {
            for u in 1..<(pw - 1) {
                for k in 0..<3 {
                    let at = (v * pw + u) * 3 + k
                    next[at] = (photo[at] * 4 + photo[at - 3] + photo[at + 3] + photo[at - pw * 3] + photo[at + pw * 3]) / 8
                }
            }
        }
        photo = next
    }
    guard let canvas = CGContext(
        data: nil, width: pw, height: ph, bitsPerComponent: 8, bytesPerRow: pw * 4,
        space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue),
        let dots = canvas.data?.bindMemory(to: UInt8.self, capacity: pw * ph * 4)
    else { return nil }
    for i in 0..<(pw * ph) {
        for k in 0..<3 { dots[i * 4 + k] = UInt8(max(0, min(255, photo[i * 3 + k]))) }
        dots[i * 4 + 3] = 255
    }
    guard let image = canvas.makeImage() else { return nil }
    let out = NSMutableData()
    guard let target = CGImageDestinationCreateWithData(out, UTType.jpeg.identifier as CFString, 1, nil) else { return nil }
    CGImageDestinationAddImage(target, image, [kCGImageDestinationLossyCompressionQuality: shot.quality] as CFDictionary)
    guard CGImageDestinationFinalize(target) else { return nil }
    return give(out as Data, outLen)
}

/// Runs the page queue through two document camera captures, the second made before the first one's
/// pages were all taken, on a queue of its own. Gives back the first byte of each page taken, in order.
@_cdecl("ns_scan_queue_for_test")
public func nsScanQueueForTest(_ outLen: UnsafeMutablePointer<Int>) -> UnsafeMutablePointer<UInt8>? {
    let queue = PageQueue()
    var out: [UInt8] = []
    func take() { while let page = queue.take() { out.append(page.first ?? 0) } }
    guard !queue.arriveLater(1, { _ in Data([255]) }) else { return nil }
    _ = queue.setTaking(true)
    _ = queue.arriveLater(3) { Data([UInt8($0)]) }
    if let first = queue.take() { out.append(first.first ?? 0) }
    // A second capture, and a page from a device, while two pages of the first wait.
    _ = queue.arriveLater(3) { $0 == 1 ? nil : Data([UInt8(10 + $0)]) }
    queue.arrive(Data([99]))
    out.append(UInt8(queue.waiting()))
    take()
    // A lock drops what waits.
    _ = queue.arriveLater(2) { Data([UInt8(20 + $0)]) }
    _ = queue.setTaking(false)
    out.append(UInt8(queue.waiting()))
    take()
    return give(Data(out), outLen)
}
