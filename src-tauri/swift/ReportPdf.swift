import CoreGraphics
import CoreText
import Foundation

// Draws reports in memory. CoreText wraps every line and picks a font for every script.

private struct Doc: Decodable {
    let title: String
    let lines: [String]
    let blocks: [Block]
}

private struct Block: Decodable {
    let kind: String
    let text: String?
    let columns: [String]?
    /// Share of the width for each column.
    let widths: [CGFloat]?
    /// Columns that line up on the right.
    let numeric: [Int]?
    let rows: [[String]]?
}

private let page = CGRect(x: 0, y: 0, width: 612, height: 792)
private let margin: CGFloat = 48
private let foot: CGFloat = 44
private let gap: CGFloat = 8

private func font(_ size: CGFloat, bold: Bool) -> CTFont {
    let base = CTFontCreateUIFontForLanguage(bold ? .emphasizedSystem : .system, size, nil)
    return base ?? CTFontCreateWithName("Helvetica" as CFString, size, nil)
}

private func styled(_ text: String, _ size: CGFloat, bold: Bool = false, gray: CGFloat = 0.12, right: Bool = false) -> CFAttributedString {
    var alignment: CTTextAlignment = right ? .right : .natural
    var mode: CTLineBreakMode = .byWordWrapping
    let style = withUnsafeBytes(of: &alignment) { a in
        withUnsafeBytes(of: &mode) { m in
            CTParagraphStyleCreate(
                [
                    CTParagraphStyleSetting(spec: .alignment, valueSize: MemoryLayout<CTTextAlignment>.size, value: a.baseAddress!),
                    CTParagraphStyleSetting(spec: .lineBreakMode, valueSize: MemoryLayout<CTLineBreakMode>.size, value: m.baseAddress!),
                ], 2)
        }
    }
    let attributes: [CFString: Any] = [
        kCTFontAttributeName: font(size, bold: bold),
        kCTForegroundColorAttributeName: CGColor(gray: gray, alpha: 1),
        kCTParagraphStyleAttributeName: style,
    ]
    return CFAttributedStringCreate(nil, text as CFString, attributes as CFDictionary)
}

/// Text that can be drawn a part at a time.
private final class Flow {
    let setter: CTFramesetter
    let length: Int
    var at = 0
    var done: Bool { at >= length }

    init(_ text: CFAttributedString) {
        setter = CTFramesetterCreateWithAttributedString(text)
        length = CFAttributedStringGetLength(text)
    }

    func height(_ width: CGFloat) -> CGFloat {
        if done { return 0 }
        let size = CTFramesetterSuggestFrameSizeWithConstraints(
            setter, CFRange(location: at, length: 0), nil, CGSize(width: width, height: .greatestFiniteMagnitude), nil)
        // A frame that is a hair too short drops its last line.
        return size.height.rounded(.up) + 1
    }

    func draw(_ context: CGContext, _ box: CGRect) {
        if done { return }
        let frame = CTFramesetterCreateFrame(setter, CFRange(location: at, length: 0), CGPath(rect: box, transform: nil), nil)
        CTFrameDraw(frame, context)
        at += CTFrameGetVisibleStringRange(frame).length
    }
}

private final class Writer {
    let context: CGContext
    let width = page.width - 2 * margin
    var y = page.height - margin
    var number = 0

    init(_ context: CGContext) {
        self.context = context
        open()
    }

    var room: CGFloat { y - foot - margin / 2 }
    var full: CGFloat { page.height - margin - foot - margin / 2 }

    func open() {
        context.beginPDFPage(nil)
        number += 1
        y = page.height - margin
        let line = Flow(styled("Page \(number)", 9, gray: 0.4, right: true))
        line.draw(context, CGRect(x: margin, y: foot - 14, width: width, height: 14))
    }

    func close() { context.endPDFPage() }

    func turn() {
        close()
        open()
    }

    func text(_ text: CFAttributedString, before: CGFloat, keep: CGFloat = 0) {
        if y < page.height - margin { y -= before }
        let flow = Flow(text)
        if keep > 0, flow.height(width) + keep > room, room < full { turn() }
        while !flow.done {
            let need = flow.height(width)
            let height = min(need, room)
            if height < 16 && need > height {
                turn()
                continue
            }
            let was = flow.at
            flow.draw(context, CGRect(x: margin, y: y - height, width: width, height: height))
            y -= height
            if !flow.done || flow.at == was { turn() }
            if flow.at == was { break }
        }
    }

    private func line(_ y: CGFloat, _ gray: CGFloat) {
        context.setStrokeColor(CGColor(gray: gray, alpha: 1))
        context.setLineWidth(0.5)
        context.move(to: CGPoint(x: margin, y: y))
        context.addLine(to: CGPoint(x: margin + width, y: y))
        context.strokePath()
    }

    func table(_ block: Block) {
        let columns = block.columns ?? []
        guard !columns.isEmpty else { return }
        let shares = block.widths?.count == columns.count ? block.widths! : columns.map { _ in 1 }
        let whole = shares.reduce(0, +)
        let widths = shares.map { ($0 / whole) * (width - gap * CGFloat(columns.count - 1)) }
        let right = Set(block.numeric ?? [])
        func cells(_ texts: [String], bold: Bool) -> [Flow] {
            columns.indices.map {
                Flow(styled($0 < texts.count ? texts[$0] : "", 9.5, bold: bold, gray: bold ? 0.3 : 0.12, right: right.contains($0)))
            }
        }
        func height(_ row: [Flow]) -> CGFloat { zip(row, widths).map { $0.height($1) }.max() ?? 0 }
        func draw(_ row: [Flow], _ tall: CGFloat) {
            var x = margin
            for (cell, wide) in zip(row, widths) {
                cell.draw(context, CGRect(x: x, y: y - tall, width: wide, height: tall))
                x += wide + gap
            }
            y -= tall
        }
        func head() {
            let row = cells(columns, bold: true)
            draw(row, min(height(row), full / 2))
            y -= 3
            line(y, 0.55)
            y -= 4
        }
        y -= 4
        if height(cells(columns, bold: true)) + 40 > room { turn() }
        head()
        for texts in block.rows ?? [] {
            let row = cells(texts, bold: false)
            // A row moves to the next page whole. One that is taller than a page goes on in parts.
            while row.contains(where: { !$0.done }) {
                let need = height(row)
                if need > room {
                    if need <= full - 60 || room < 60 {
                        turn()
                        head()
                    }
                }
                let before = row.map(\.at)
                draw(row, min(height(row), room))
                if row.map(\.at) == before { break }
                if row.contains(where: { !$0.done }) {
                    turn()
                    head()
                }
            }
            y -= 4
            line(y, 0.85)
            y -= 4
        }
    }
}

/// Draws a report given as JSON. The caller frees the bytes with ns_pdf_free. Returns null on failure.
@_cdecl("ns_pdf_render")
public func nsPdfRender(_ json: UnsafePointer<UInt8>, _ len: Int, _ outLen: UnsafeMutablePointer<Int>) -> UnsafeMutablePointer<UInt8>? {
    guard let doc = try? JSONDecoder().decode(Doc.self, from: Data(bytes: json, count: len)),
          let bytes = CFDataCreateMutable(nil, 0), let consumer = CGDataConsumer(data: bytes)
    else { return nil }
    var box = page
    guard let context = CGContext(consumer: consumer, mediaBox: &box, nil) else { return nil }
    let writer = Writer(context)
    writer.text(styled(doc.title, 22, bold: true), before: 0)
    for line in doc.lines { writer.text(styled(line, 10.5, gray: 0.35), before: 3) }
    for block in doc.blocks {
        switch block.kind {
        case "heading": writer.text(styled(block.text ?? "", 13, bold: true), before: 18, keep: 60)
        case "table": writer.table(block)
        default: writer.text(styled(block.text ?? "", 10.5), before: 6)
        }
    }
    writer.close()
    context.closePDF()
    let count = CFDataGetLength(bytes)
    let out = UnsafeMutablePointer<UInt8>.allocate(capacity: count)
    CFDataGetBytes(bytes, CFRange(location: 0, length: count), out)
    outLen.pointee = count
    return out
}

@_cdecl("ns_pdf_free")
public func nsPdfFree(_ bytes: UnsafeMutablePointer<UInt8>?) {
    bytes?.deallocate()
}
