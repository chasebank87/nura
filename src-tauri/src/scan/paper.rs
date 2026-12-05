//! The pages of a scan as one PDF document, so an iPhone can hand a scan to an iPad or Mac (owner
//! decision 10). Scan sessions stay on one device, but documents sync. Each page goes into the PDF as
//! the JPEG it already is, and pages are read one at a time, so a long scan is never in memory at once
//! and no plain copy is written to disk.

use std::io::{self, Read};

use zeroize::Zeroizing;

/// One page picture, as a JPEG, and its clockwise turn.
pub struct Page {
    pub jpeg: Zeroizing<Vec<u8>>,
    pub turn: i64,
}

/// Width, height and colour channels of a baseline or progressive JPEG.
pub fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32, u8)> {
    if bytes.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    let mut at = 2;
    while at + 4 <= bytes.len() {
        if bytes[at] != 0xFF {
            return None;
        }
        let marker = bytes[at + 1];
        // Fill bytes and markers without a length.
        if marker == 0xFF {
            at += 1;
            continue;
        }
        if matches!(marker, 0x01 | 0xD0..=0xD7) {
            at += 2;
            continue;
        }
        let length = usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
        // Start of frame, except the markers that share the range: DHT, JPG and DAC.
        if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            let frame = bytes.get(at + 4..at + 2 + length)?;
            let height = u32::from(u16::from_be_bytes([*frame.get(1)?, *frame.get(2)?]));
            let width = u32::from(u16::from_be_bytes([*frame.get(3)?, *frame.get(4)?]));
            let channels = *frame.get(5)?;
            return (width > 0 && height > 0).then_some((width, height, channels));
        }
        if length < 2 {
            return None;
        }
        at += 2 + length;
    }
    None
}

/// Letter width in points. Each page keeps its own shape.
const WIDTH: f64 = 612.0;

/// Writes a PDF as it is read. `next` gives page `i`, or `None` after the last one.
pub struct Pdf<F> {
    next: F,
    count: usize,
    page: usize,
    /// Where each object starts, by number. 1 is the catalog and 2 the page tree.
    offsets: Vec<u64>,
    written: u64,
    out: Zeroizing<Vec<u8>>,
    at: usize,
    done: bool,
}

impl<F: FnMut(usize) -> io::Result<Page>> Pdf<F> {
    pub fn new(count: usize, next: F) -> Self {
        let mut pdf = Self {
            next,
            count,
            page: 0,
            offsets: vec![0; 3 + count * 3],
            written: 0,
            out: Zeroizing::new(vec![]),
            at: 0,
            done: false,
        };
        pdf.push(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
        pdf.object(1, b"<< /Type /Catalog /Pages 2 0 R >>");
        pdf
    }

    fn push(&mut self, bytes: &[u8]) {
        self.out.extend_from_slice(bytes);
        self.written += bytes.len() as u64;
    }

    fn object(&mut self, number: usize, body: &[u8]) {
        self.offsets[number] = self.written;
        self.push(format!("{number} 0 obj\n").as_bytes());
        self.push(body);
        self.push(b"\nendobj\n");
    }

    /// Adds the next page, or the end of the file after the last one.
    fn more(&mut self) -> io::Result<()> {
        if self.page < self.count {
            let index = self.page;
            self.page += 1;
            let page = (self.next)(index)?;
            let bad = || io::Error::new(io::ErrorKind::InvalidData, "not a JPEG page");
            let (width, height, channels) = jpeg_size(&page.jpeg).ok_or_else(bad)?;
            let space = match channels {
                1 => "/DeviceGray",
                3 => "/DeviceRGB",
                _ => return Err(bad()),
            };
            let (page_id, content_id, image_id) = (3 + index * 3, 4 + index * 3, 5 + index * 3);
            let tall = WIDTH * f64::from(height) / f64::from(width);
            let rotate = page.turn.rem_euclid(360) / 90 * 90;
            self.object(
                page_id,
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {WIDTH} {tall:.2}] /Rotate {rotate} \
                     /Resources << /XObject << /P {image_id} 0 R >> >> /Contents {content_id} 0 R >>"
                )
                .as_bytes(),
            );
            let draw = format!("q {WIDTH} 0 0 {tall:.2} 0 0 cm /P Do Q");
            self.object(
                content_id,
                format!("<< /Length {} >>\nstream\n{draw}\nendstream", draw.len()).as_bytes(),
            );
            self.offsets[image_id] = self.written;
            self.push(
                format!(
                    "{image_id} 0 obj\n<< /Type /XObject /Subtype /Image /Width {width} /Height {height} \
                     /ColorSpace {space} /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
                    page.jpeg.len()
                )
                .as_bytes(),
            );
            self.push(&page.jpeg);
            self.push(b"\nendstream\nendobj\n");
            return Ok(());
        }
        let kids: Vec<String> = (0..self.count).map(|i| format!("{} 0 R", 3 + i * 3)).collect();
        self.object(
            2,
            format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), self.count).as_bytes(),
        );
        let start = self.written;
        let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", self.offsets.len());
        for offset in &self.offsets[1..] {
            table.push_str(&format!("{offset:010} 00000 n \n"));
        }
        table.push_str(&format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n",
            self.offsets.len()
        ));
        self.push(table.as_bytes());
        self.done = true;
        Ok(())
    }
}

impl<F: FnMut(usize) -> io::Result<Page>> Read for Pdf<F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.at == self.out.len() {
            if self.done {
                return Ok(0);
            }
            // The bytes already handed out are no longer needed.
            self.out.clear();
            self.at = 0;
            self.more()?;
        }
        let n = buf.len().min(self.out.len() - self.at);
        buf[..n].copy_from_slice(&self.out[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A JPEG header with a start-of-frame marker, which is all `jpeg_size` and a PDF reader need.
    fn jpeg(width: u16, height: u16, channels: u8) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x4A, 0x46];
        out.extend([0xFF, 0xC4, 0x00, 0x03, 0x00]);
        out.extend([0xFF, 0xC0, 0x00, 0x0B, 0x08]);
        out.extend(height.to_be_bytes());
        out.extend(width.to_be_bytes());
        out.extend([channels, 0x01, 0x11, 0x00]);
        out.extend([0xFF, 0xD9]);
        out
    }

    #[test]
    fn a_jpeg_tells_its_size_and_a_broken_one_does_not() {
        assert_eq!(jpeg_size(&jpeg(2550, 3300, 3)), Some((2550, 3300, 3)));
        assert_eq!(jpeg_size(&jpeg(10, 20, 1)), Some((10, 20, 1)));
        assert_eq!(jpeg_size(b"%PDF-1.4"), None);
        assert_eq!(jpeg_size(&jpeg(2550, 3300, 3)[..12]), None);
        assert_eq!(jpeg_size(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x00]), None);
    }

    #[test]
    fn the_pdf_holds_every_page_in_order_with_offsets_that_point_at_their_objects() {
        let pages = [jpeg(2550, 3300, 3), jpeg(3300, 2550, 1), jpeg(1000, 1000, 3)];
        let turns = [0, 90, -90];
        let mut asked = vec![];
        let mut pdf = Pdf::new(3, |i| {
            asked.push(i);
            Ok(Page { jpeg: Zeroizing::new(pages[i].clone()), turn: turns[i] })
        });
        let mut out = vec![];
        // Small reads, as a file copy might make.
        let mut buf = [0u8; 7];
        loop {
            let n = pdf.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
        }
        drop(pdf);
        assert_eq!(asked, [0, 1, 2], "each page is read once, in order");
        let text = String::from_utf8_lossy(&out).into_owned();
        assert!(text.starts_with("%PDF-1.4"));
        assert!(text.ends_with("%%EOF\n"));
        assert!(text.contains("/Kids [3 0 R 6 0 R 9 0 R] /Count 3"));
        assert!(text.contains("/Rotate 90") && text.contains("/Rotate 270") && text.contains("/Rotate 0"));
        assert!(text.contains("/ColorSpace /DeviceGray") && text.contains("/Width 3300 /Height 2550"));
        // Every xref entry points at "<n> 0 obj". Offsets count bytes, and the header has bytes that aren't text.
        let start: usize =
            text.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
        let at =
            |offset: usize| String::from_utf8_lossy(&out[offset..(offset + 12).min(out.len())]).into_owned();
        assert!(at(start).starts_with("xref\n0 12\n"));
        let table = String::from_utf8_lossy(&out[start..]).into_owned();
        let entries: Vec<usize> =
            table.lines().skip(3).take(11).map(|l| l.split(' ').next().unwrap().parse().unwrap()).collect();
        for (number, offset) in entries.iter().enumerate() {
            assert!(at(*offset).starts_with(&format!("{} 0 obj\n", number + 1)), "object {}", number + 1);
        }
        // The pictures are in the file byte for byte.
        for page in &pages {
            assert!(out.windows(page.len()).any(|w| w == &page[..]));
        }
    }

    #[test]
    fn a_page_that_is_not_a_jpeg_stops_the_pdf() {
        let mut pdf = Pdf::new(2, |i| {
            let jpeg = if i == 0 { jpeg(10, 10, 3) } else { b"not a picture".to_vec() };
            Ok(Page { jpeg: Zeroizing::new(jpeg), turn: 0 })
        });
        let mut out = vec![];
        assert_eq!(pdf.read_to_end(&mut out).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
}
