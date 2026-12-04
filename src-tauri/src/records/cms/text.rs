//! Text in CMS files. Each value is read as UTF-8, and a value that is not valid UTF-8 is read as
//! Windows-1252. Some PBP files are saved that way, with typographic quotes and dashes.

use std::borrow::Cow;

/// Bytes 0x80 to 0x9F in Windows-1252. The five bytes it leaves undefined become U+FFFD.
const HIGH: [char; 32] = [
    '\u{20ac}', '\u{fffd}', '\u{201a}', '\u{0192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02c6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{fffd}', '\u{017d}', '\u{fffd}',
    '\u{fffd}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02dc}', '\u{2122}', '\u{0161}', '\u{203a}', '\u{0153}', '\u{fffd}', '\u{017e}', '\u{0178}',
];

fn windows_1252(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| match b {
            0x80..=0x9f => HIGH[usize::from(b - 0x80)],
            _ => char::from(b),
        })
        .collect()
}

/// The text of one value, and whether it needed Windows-1252.
pub fn decode(bytes: &[u8]) -> (Cow<'_, str>, bool) {
    match std::str::from_utf8(bytes) {
        Ok(text) => (Cow::Borrowed(text), false),
        Err(_) => (Cow::Owned(windows_1252(bytes)), true),
    }
}

/// Remembers which files needed Windows-1252, for the import report.
#[derive(Default, Debug)]
pub struct Decoder {
    pub windows_1252: std::collections::BTreeSet<String>,
}

impl Decoder {
    /// Notes a file with a whole row that is not UTF-8, even in a column that is not kept.
    pub fn check(&mut self, file: &str, row: &[u8]) {
        if std::str::from_utf8(row).is_err() && !self.windows_1252.contains(file) {
            self.windows_1252.insert(file.to_owned());
        }
    }

    pub fn text(&mut self, file: &str, bytes: &[u8]) -> String {
        let (text, fallback) = decode(bytes);
        if fallback && !self.windows_1252.contains(file) {
            self.windows_1252.insert(file.to_owned());
        }
        text.trim().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_1252_quotes_and_dashes_are_read_and_the_file_is_reported() {
        let mut decoder = Decoder::default();
        assert_eq!(decoder.text("pbp_Section_A.txt", b"Example Health Plan"), "Example Health Plan");
        assert!(decoder.windows_1252.is_empty());
        assert_eq!(
            decoder.text("pbp_Section_A.txt", b"Example\x92s Plan \x96 Gold"),
            "Example\u{2019}s Plan \u{2013} Gold"
        );
        assert_eq!(decoder.text("pbp_b16_dental.txt", b"caf\xe9 \x81"), "caf\u{e9} \u{fffd}");
        decoder.check("pbp_b17_eye_exams_wear.txt", b"plain");
        decoder.check("pbp_b14_preventive.txt", b"unused \x95 column");
        let files: Vec<_> = decoder.windows_1252.iter().map(String::as_str).collect();
        assert_eq!(files, ["pbp_Section_A.txt", "pbp_b14_preventive.txt", "pbp_b16_dental.txt"]);
        assert_eq!(decode("Doña Ana".as_bytes()), (Cow::Borrowed("Doña Ana"), false));
    }
}
