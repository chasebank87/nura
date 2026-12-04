import Foundation
import PDFKit

// Only tests call this, and the linker leaves it out of the app.

/// Writes {"pages": [text], "overlaps": n} for a PDF. Returns its length, or 0 when it does not fit.
@_cdecl("ns_pdf_read_for_test")
public func nsPdfReadForTest(_ bytes: UnsafePointer<UInt8>, _ len: Int, _ out: UnsafeMutablePointer<UInt8>, _ cap: Int) -> Int {
    guard let pdf = PDFDocument(data: Data(bytes: bytes, count: len)) else { return 0 }
    var pages: [String] = []
    var overlaps = 0
    for index in 0..<pdf.pageCount {
        guard let page = pdf.page(at: index), let text = page.string else { continue }
        pages.append(text)
        var boxes: [CGRect] = []
        for (at, unit) in Array(text.utf16).enumerated() where unit > 32 {
            let box = page.characterBounds(at: at)
            if box.width > 0, box.height > 0 { boxes.append(box) }
        }
        for (i, box) in boxes.enumerated() {
            let middle = CGPoint(x: box.midX, y: box.midY)
            overlaps += boxes[(i + 1)...].filter { $0.insetBy(dx: 0.5, dy: 2).contains(middle) }.count
        }
    }
    guard let json = try? JSONSerialization.data(withJSONObject: ["pages": pages, "overlaps": overlaps]), json.count <= cap
    else { return 0 }
    json.copyBytes(to: out, count: json.count)
    return json.count
}
