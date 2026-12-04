//! Finds values that look like a Social Security number or a Medicare ID, so they are never stored.

use super::layout::{self, Line, Word};

/// What a hidden value shows instead of itself.
pub const HIDDEN: &str = "•••";

/// Letters that a reader often mistakes for digits, and the other way round.
fn digit(c: char) -> bool {
    c.is_ascii_digit()
        || matches!(
            c,
            'O' | 'o' | 'Q' | 'D' | 'I' | 'l' | 'i' | '|' | 'S' | 's' | 'B' | 'Z' | 'z' | 'G' | 'T'
        )
}

fn letter(c: char) -> bool {
    c.is_alphabetic() || matches!(c, '0' | '1' | '2' | '5' | '6' | '8')
}

fn masked(c: char) -> bool {
    matches!(c, 'X' | 'x' | '*' | '#' | '•')
}

fn real_digits(text: &str) -> usize {
    text.chars().filter(char::is_ascii_digit).count()
}

/// "123-45-6789", the same without dashes, with a letter after it, or with its first part masked.
fn ssn(text: &str) -> bool {
    let dashes = ['-', '–', '—', '.', ' ', '_', '/'];
    let parts: Vec<&str> = text.split(dashes).filter(|p| !p.is_empty()).collect();
    let part = |p: &str, n: usize| p.chars().count() == n && p.chars().all(|c| digit(c) || masked(c));
    match parts[..] {
        [a, b] if a.chars().count() == 3 && b.chars().count() == 6 => {
            part(a, 3) && part(b, 6) && real_digits(text) >= 6
        }
        [a, b, c] => {
            // Old Medicare numbers are a Social Security number with a letter or two.
            let end: String = c.chars().take(4).collect();
            let rest = c.chars().count().saturating_sub(4);
            part(a, 3) && part(b, 2) && part(&end, 4) && rest <= 2 && real_digits(text) >= 3
        }
        [all] => {
            let body: String = all.chars().take(9).collect();
            let rest: String = all.chars().skip(9).collect();
            part(&body, 9)
                && real_digits(&body) >= 4
                && rest.chars().count() <= 2
                && rest.chars().all(char::is_alphanumeric)
                && (!rest.chars().any(|c| c.is_ascii_digit()) || rest.chars().any(char::is_alphabetic))
        }
        _ => false,
    }
}

/// Eleven characters in the fixed pattern of letters and digits, such as 1EG4-TE5-MK73.
fn medicare(text: &str) -> bool {
    let plain: Vec<char> = text.chars().filter(|c| !matches!(c, '-' | '–' | '—' | '.' | ' ')).collect();
    // Letter or digit, and then whether it can be either.
    let shape = ['d', 'l', 'e', 'd', 'l', 'e', 'd', 'l', 'l', 'd', 'd'];
    plain.len() == shape.len()
        && plain.iter().zip(shape).all(|(c, kind)| match kind {
            'd' => digit(*c),
            'l' => letter(*c),
            _ => c.is_alphanumeric(),
        })
        && plain.iter().filter(|c| c.is_ascii_digit()).count() >= 4
        && plain.iter().filter(|c| c.is_alphabetic()).count() >= 3
}

pub fn looks_secret(text: &str) -> bool {
    let text = text.trim_matches(|c: char| !c.is_alphanumeric() && !masked(c));
    !text.is_empty() && (ssn(text) || medicare(text))
}

/// One big letter and eight digits, as some carriers number their members.
pub fn member_id(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && text.chars().count() == 9
        && chars.all(|c| c.is_ascii_digit())
}

/// The letter that the member IDs of a page begin with. One odd number with a letter is no reason to keep it.
fn id_letter(lines: &[Line]) -> Option<char> {
    let mut all: Vec<char> = lines
        .iter()
        .flat_map(|l| &l.words)
        .flat_map(|w| super::sheet::parts(&w.t))
        .filter(|t| member_id(t))
        .filter_map(|t| t.chars().next())
        .collect();
    all.sort_unstable();
    let most = all.iter().copied().max_by_key(|c| all.iter().filter(|o| *o == c).count())?;
    let same = all.iter().filter(|c| **c == most).count();
    (same >= 5 && same * 10 >= all.len() * 8).then_some(most)
}

/// True when a part of a longer text looks like one, such as "SSN-123-45-6789" or "ID#1EG4TE5MK73".
pub fn inside(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let edge = |at: usize| {
        at == 0 || at == chars.len() || !(chars[at - 1].is_alphanumeric() && chars[at].is_alphanumeric())
    };
    (0..chars.len()).filter(|from| edge(*from)).any(|from| {
        (from + 9..=chars.len().min(from + 20))
            .filter(|to| edge(*to))
            .any(|to| looks_secret(&chars[from..to].iter().collect::<String>()))
    })
}

/// A label that names a protected number and nothing else.
fn labels(text: &str) -> bool {
    match text.strip_suffix([':', '#']) {
        Some(label) => layout::is_secret(label.trim_end_matches([':', '#', ' '])),
        None => matches!(
            layout::plain(text).as_str(),
            "ssn" | "ssno" | "mbi" | "hicn" | "medicareid" | "socialsecuritynumber" | "medicarenumber"
        ),
    }
}

/// Words that hold such a value, alone or over up to four words, or after a label that names one.
pub fn find(lines: &[Line]) -> Vec<usize> {
    let mut out = vec![];
    let letter = id_letter(lines);
    // A member ID with what stands beside it is not a number of eleven characters.
    let id = |w: &Word| {
        letter.is_some()
            && super::sheet::parts(&w.t).iter().any(|t| member_id(t) && t.chars().next() == letter)
    };
    for line in lines {
        for start in 0..line.words.len() {
            for end in start + 1..=line.words.len().min(start + 4) {
                let part = &line.words[start..end];
                if part.iter().any(id) {
                    continue;
                }
                // The number after a label such as "SSN:123-45-6789" counts too.
                let text = part.iter().map(|w| w.t.as_str()).collect::<Vec<_>>().join(" ");
                let after = text.rsplit(':').next().unwrap_or_default();
                let near = part.windows(2).all(|w| w[1].x - (w[0].x + w[0].w) < 1.2 * w[0].h.max(w[1].h));
                if near && (looks_secret(&text) || looks_secret(after) || part.len() == 1 && inside(&text)) {
                    out.extend(part.iter().map(|w| w.i));
                }
                let other = |a: &String| looks_secret(a) || inside(a);
                if part.len() == 1 && part[0].alts.iter().any(other) {
                    out.push(part[0].i);
                }
                // What follows the label is one, however badly it was read.
                if labels(&text) {
                    out.extend(
                        line.words[end..]
                            .iter()
                            .take_while(|w| !w.t.contains(':') && w.t.chars().any(|c| c.is_ascii_digit()))
                            .map(|w| w.i),
                    );
                }
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

pub fn hide(words: &mut [Word], which: &[usize]) -> bool {
    let mut any = false;
    for (_, word) in words.iter_mut().enumerate().filter(|(i, w)| which.contains(i) && !w.hidden) {
        // A label in the same word stays, so the form can still be understood.
        let label = word
            .t
            .split_once(':')
            .filter(|(l, _)| real_digits(l) == 0)
            .map(|(l, _)| format!("{l}:"))
            .unwrap_or_default();
        word.t = format!("{label}{HIDDEN}");
        word.alts.clear();
        word.hidden = true;
        any = true;
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_to_hide_and_numbers_to_keep() {
        for text in [
            "123-45-6789",
            "123 45 6789",
            "123456789",
            "123-45-6789A",
            "XXX-XX-6789",
            "***-**-6789",
            "I23-4S-67B9",
            "1EG4-TE5-MK73",
            "1EG4TE5MK73",
            "(123-45-6789)",
            "123–45–6789",
        ] {
            assert!(looks_secret(text), "{text}");
        }
        for text in [
            "(555) 555-0142",
            "555-555-0142",
            "5555550142",
            "04/12/1958",
            "1958-04-12",
            "45040",
            "45040-1234",
            "Mason",
            "ALVAREZ, RUTH",
            "12 Elm St",
            "H1234-014-000",
            "",
            "***",
            "Example",
            "2026-01-01",
            "DISTRIBUTOR",
            "BILLINGSLEY",
        ] {
            assert!(!looks_secret(text), "{text}");
            assert!(!inside(text), "{text}");
        }
        for text in ["SSN-123-45-6789", "ID#1EG4TE5MK73", "note(123-45-6789)x", "123-456789"] {
            assert!(inside(text), "{text}");
        }
        let mut words = [Word { t: "123-45-6789:".into(), ..Word::default() }];
        hide(&mut words, &[0]);
        assert_eq!(words[0].t, HIDDEN, "only a label without digits stays");
    }
}
