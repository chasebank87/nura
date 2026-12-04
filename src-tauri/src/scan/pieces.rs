//! Puts the readings of overlapping parts of a page together. What they agree on counts once, and where they
//! differ both readings are kept.

use serde::Deserialize;

use super::{
    ink,
    layout::{self, Word},
};

/// What one look at a part of a page found.
#[derive(Deserialize, Clone, Debug)]
pub struct Reading {
    /// Looks of one size are the same look as far as agreeing goes.
    pub size: u32,
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub words: Vec<Word>,
}

/// A word of one reading.
#[derive(Clone, Debug)]
struct Seen {
    look: usize,
    size: u32,
    word: Word,
}

#[derive(Debug, Default)]
pub struct Merged {
    pub words: Vec<Word>,
    /// Every printed line: those found by their ink, and those that only the reader saw.
    pub lines: Vec<ink::Line>,
}

/// True when the edge of the part went through the word.
fn cut(word: &Word, part: &Reading, height: f64) -> bool {
    let near = 0.35 * word.h;
    part.left > 0.002 && word.x < part.left + near
        || part.right < 0.998 && word.x + word.w > part.right - near
        || part.top > 0.002 && word.y < part.top + 0.1 * word.h
        || part.bottom < height - 0.002 && word.y + word.h > part.bottom - 0.1 * word.h
}

/// The reader guesses the place of a word in a longer run. Where ink begins or ends close by is the true place.
fn snap(word: &mut Word, line: &ink::Line) {
    let (from, to) = (word.x, word.x + word.w);
    let reach = (0.4 * word.w).min(1.1 * line.h);
    let near = |at: f64, all: &mut dyn Iterator<Item = f64>| {
        all.map(|x| (x, (x - at).abs())).filter(|n| n.1 < reach).min_by(|a, b| a.1.total_cmp(&b.1))
    };
    let mut left = near(from, &mut line.runs.iter().map(|r| r.0)).map_or(from, |n| n.0);
    let mut right = near(to, &mut line.runs.iter().map(|r| r.1)).map_or(to, |n| n.0);
    // No word starts or ends on blank paper.
    let blank = |x: f64| !line.runs.iter().any(|r| r.0 - 0.001 <= x && x <= r.1 + 0.001);
    if blank(left)
        && let Some(run) = line.runs.iter().find(|r| r.0 > left && r.0 < left + 0.6 * word.w)
    {
        left = run.0;
    }
    if blank(right)
        && let Some(run) = line.runs.iter().rev().find(|r| r.1 < right && r.1 > right - 0.6 * word.w)
    {
        right = run.1;
    }
    if right - left > 0.4 * word.w {
        (word.x, word.w) = (left, right - left);
    }
}

fn squeeze(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

pub fn merge(readings: &[Reading], inked: Vec<ink::Line>, height: f64) -> Merged {
    let mut lines = inked;
    let mut on: Vec<Vec<(Seen, bool)>> = vec![vec![]; lines.len()];
    let mut loose: Vec<(Seen, bool)> = vec![];
    for (look, part) in readings.iter().enumerate() {
        for word in part.words.iter().filter(|w| w.h > 0.0 && w.w > 0.0 && !w.t.trim().is_empty()) {
            // A smudge can look like a sign or two.
            if !word.t.chars().any(|c| c.is_ascii_alphanumeric() || c.is_alphabetic() || c == '#') {
                continue;
            }
            let mut seen = Seen { look, size: part.size, word: word.clone() };
            let (x, y) = (word.x + word.w / 2.0, word.y + word.h / 2.0);
            let cut = cut(word, part, height);
            let nearest = lines
                .iter()
                .enumerate()
                .map(|(i, l)| (i, (l.at(x) - y).abs()))
                .filter(|(i, d)| *d < 0.8 * lines[*i].h.max(0.5 * word.h))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            match nearest {
                Some((at, _)) => {
                    snap(&mut seen.word, &lines[at]);
                    on[at].push((seen, cut));
                }
                None => loose.push((seen, cut)),
            }
        }
    }
    // Text where no line was found, such as a page number.
    let spare: Vec<Word> = loose.iter().map(|(s, _)| s.word.clone()).collect();
    for group in layout::lines(&spare) {
        let left = group.words.iter().map(|w| w.x).fold(f64::INFINITY, f64::min);
        let right = group.words.iter().map(|w| w.x + w.w).fold(0.0, f64::max);
        let size = group.words.iter().map(|w| w.h).fold(0.0, f64::max);
        let h = 0.7 * size;
        lines.push(ink::Line { a: group.y, h, left, right, runs: vec![(left, right)], ..Default::default() });
        on.push(group.words.iter().map(|w| loose[w.i].clone()).collect());
    }
    let mut out = Merged::default();
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by(|a, b| lines[*a].at(0.5).total_cmp(&lines[*b].at(0.5)));
    for (number, at) in order.into_iter().enumerate() {
        for mut word in line(std::mem::take(&mut on[at])) {
            word.line = Some(number);
            out.words.push(word);
        }
        out.lines.push(lines[at].clone());
    }
    out
}

/// The words of one line.
fn line(seen: Vec<(Seen, bool)>) -> Vec<Word> {
    let (cut, mut whole): (Vec<_>, Vec<_>) = seen.into_iter().partition(|(_, cut)| *cut);
    // A cut word counts only where no whole one is.
    for (mut s, _) in cut {
        let (from, to) = (s.word.x, s.word.x + s.word.w);
        let covered = whole.iter().any(|(o, _)| {
            o.word.x.max(from) < to.min(o.word.x + o.word.w)
                && to.min(o.word.x + o.word.w) - o.word.x.max(from) > 0.3 * (to - from)
        });
        if !covered {
            s.word.c = s.word.c.min(0.3);
            whole.push((s, true));
        }
    }
    let mut all: Vec<Seen> = whole.into_iter().map(|(s, _)| s).collect();
    all.sort_by(|a, b| a.word.x.total_cmp(&b.word.x));
    // Words that lie over each other, in any reading, are one place.
    let mut places: Vec<(f64, f64, Vec<Seen>)> = vec![];
    for seen in all {
        let (from, to) = (seen.word.x, seen.word.x + seen.word.w);
        let slack = 0.25 * (to - from).min(seen.word.h * 1.6);
        match places.last_mut().filter(|p| from + slack < p.1) {
            Some(place) => {
                place.1 = place.1.max(to);
                place.2.push(seen);
            }
            None => places.push((from, to, vec![seen])),
        }
    }
    places.into_iter().flat_map(|(from, to, seen)| place(from, to, seen)).collect()
}

struct Vote {
    key: String,
    words: Vec<Word>,
    sizes: Vec<u32>,
    count: usize,
    sure: f64,
    /// How much of the place it covers.
    share: f64,
    spaces: usize,
}

/// Decides what one place says. The reading that most looks agree on wins, and the others are kept beside it.
fn place(from: f64, to: f64, seen: Vec<Seen>) -> Vec<Word> {
    let mut looks: Vec<(usize, u32, Vec<Word>)> = vec![];
    // A look can hold the same print twice, in two of its lines of text that overlap. Its places differ a
    // little. Words beside each other overlap only by a small part of the longer one.
    let over = |a: &Word, b: &Word| {
        let inside = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
        inside > 0.5 * a.w.max(b.w)
    };
    let mut twice = usize::MAX;
    for s in seen {
        let Some(at) = looks.iter().position(|l| l.0 == s.look) else {
            looks.push((s.look, s.size, vec![s.word]));
            continue;
        };
        let Some(i) = looks[at].2.iter().position(|w| over(w, &s.word)) else {
            looks[at].2.push(s.word);
            continue;
        };
        if squeeze(&looks[at].2[i].t) == squeeze(&s.word.t) {
            // The narrower box is the closer one.
            if s.word.w < looks[at].2[i].w {
                looks[at].2[i] = s.word;
            }
        } else {
            // Two readings of one look. Each is a reading of its own, so the place is marked.
            looks.push((twice, s.size, vec![s.word]));
            twice -= 1;
        }
    }
    let mut votes: Vec<Vote> = vec![];
    for (_, size, words) in looks {
        let key = squeeze(&words.iter().map(|w| w.t.as_str()).collect::<String>());
        let sure = words.iter().map(|w| w.c).fold(1.0, f64::min);
        let share = words.iter().map(|w| w.w).sum::<f64>() / (to - from).max(1e-6);
        let spaces = words.len();
        match votes.iter_mut().find(|v| v.key == key) {
            Some(vote) => {
                vote.count += 1;
                vote.sure = vote.sure.max(sure);
                vote.share = vote.share.max(share);
                if !vote.sizes.contains(&size) {
                    vote.sizes.push(size);
                }
                // More words are told apart better, and the next step puts cells together again.
                if spaces > vote.spaces {
                    (vote.words, vote.spaces) = (words, spaces);
                }
            }
            None => votes.push(Vote { key, words, sizes: vec![size], count: 1, sure, share, spaces }),
        }
    }
    let least = votes.iter().map(|v| v.spaces).min().unwrap_or(0);
    let best_share = votes.iter().map(|v| v.share).fold(0.0, f64::max);
    votes.sort_by(|a, b| {
        let full = |v: &Vote| v.share > 0.75 * best_share;
        full(b)
            .cmp(&full(a))
            .then(b.sizes.len().cmp(&a.sizes.len()))
            .then(b.count.cmp(&a.count))
            .then(b.sure.total_cmp(&a.sure))
            .then(b.spaces.cmp(&a.spaces))
    });
    if votes.is_empty() {
        return vec![];
    }
    let best = votes.remove(0);
    let others: Vec<Vec<String>> =
        votes.iter().map(|v| v.words.iter().map(|w| w.t.clone()).collect()).collect();
    let count = best.words.len();
    let mut out = best.words;
    for (i, word) in out.iter_mut().enumerate() {
        word.c = best.sure;
        word.once = best.sizes.len() < 2;
        word.loose = i > 0 && least < count;
        for other in &others {
            if other.len() == count {
                if other[i] != word.t && !word.alts.contains(&other[i]) {
                    word.alts.push(other[i].clone());
                }
            } else if i == 0 {
                word.alts.push(other.join(" "));
            }
            // A different number of words says nothing about which one differs.
            word.unsure |= other.len() != count;
        }
    }
    out
}

/// Places to look at once more: ink that no word covers, over the whole height of its line.
pub fn missed(merged: &Merged) -> Vec<[f64; 4]> {
    let mut out = vec![];
    for (at, line) in merged.lines.iter().enumerate() {
        let words: Vec<&Word> = merged.words.iter().filter(|w| w.line == Some(at)).collect();
        let bare = uncovered(line, &words);
        if bare.is_empty() && !words.is_empty() && words.iter().all(|w| !w.once) {
            continue;
        }
        let [x, y, w, h] = line.spot();
        // Enough that no word touches the edge of the part, which would look like a cut.
        let (room, beside) = (line.h * 0.5, line.h * 1.6);
        // A few pieces, so each letter stays big enough for the reader.
        const PIECES: usize = 2;
        for piece in 0..PIECES {
            let size = (w + 0.18 * (PIECES - 1) as f64) / PIECES as f64;
            let from = x + piece as f64 * (size - 0.18);
            out.push([(from - beside).max(0.0), (y - room).max(0.0), size + 2.0 * beside, h + 2.0 * room]);
        }
    }
    out
}

/// Runs of ink on a line that no word lies over.
pub fn uncovered(line: &ink::Line, words: &[&Word]) -> Vec<(f64, f64)> {
    let mut out = vec![];
    let room = 0.5 * line.h;
    for (from, to) in &line.runs {
        let mut at = *from;
        let mut over: Vec<(f64, f64)> = words
            .iter()
            .map(|w| (w.x - room, w.x + w.w + room))
            .filter(|(l, r)| *l < *to && *r > *from)
            .collect();
        over.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (l, r) in over {
            if l - at > 0.7 * line.h {
                out.push((at, l));
            }
            at = at.max(r);
        }
        if to - at > 0.7 * line.h {
            out.push((at, *to));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(t: &str, x: f64, w: f64) -> Word {
        Word { t: t.into(), c: 1.0, x, y: 0.1, w, h: 0.01, ..Word::default() }
    }

    fn look(size: u32, left: f64, right: f64, words: &[Word]) -> Reading {
        Reading { size, left, top: 0.0, right, bottom: 1.0, words: words.to_vec() }
    }

    fn merged(readings: &[Reading]) -> Vec<Word> {
        let line = ink::Line { a: 0.105, h: 0.008, left: 0.1, right: 0.9, ..Default::default() };
        merge(readings, vec![line], 1.0).words
    }

    #[test]
    fn what_two_looks_agree_on_counts_once() {
        let both = [word("Alder", 0.1, 0.05), word("555-555-0100", 0.3, 0.1)];
        let found = merged(&[
            look(0, 0.0, 0.6, &both),
            look(0, 0.2, 1.0, &[word("555-555-0100", 0.301, 0.1)]),
            look(1, 0.0, 1.0, &both),
        ]);
        let texts: Vec<&str> = found.iter().map(|w| w.t.as_str()).collect();
        assert_eq!(texts, ["Alder", "555-555-0100"]);
        assert!(found.iter().all(|w| w.alts.is_empty() && !w.once && w.line == Some(0)));
    }

    #[test]
    fn looks_that_differ_keep_both_readings_and_one_look_is_not_enough() {
        let found = merged(&[
            look(0, 0.0, 1.0, &[word("H10000001", 0.3, 0.1), word("Ada", 0.6, 0.03)]),
            look(1, 0.0, 1.0, &[word("H10000007", 0.3, 0.1)]),
            look(0, 0.0, 1.0, &[word("H10000001", 0.3, 0.1)]),
        ]);
        assert_eq!((found[0].t.as_str(), &found[0].alts), ("H10000001", &vec!["H10000007".to_owned()]));
        assert!(found[0].once && found[1].once);
    }

    #[test]
    fn a_word_that_the_edge_of_a_part_cuts_gives_way_to_the_whole_one() {
        let found = merged(&[
            look(0, 0.0, 0.35, &[word("555-55", 0.3, 0.05)]),
            look(0, 0.2, 1.0, &[word("555-555-0100", 0.3, 0.1)]),
            look(1, 0.0, 1.0, &[word("555-555-0100", 0.3, 0.1)]),
        ]);
        assert_eq!((found.len(), found[0].t.as_str(), found[0].alts.len()), (1, "555-555-0100", 0));
    }

    #[test]
    fn ink_without_a_word_is_found_beside_words() {
        let line = ink::Line { h: 0.008, runs: vec![(0.1, 0.2), (0.3, 0.42)], ..Default::default() };
        let words = [word("Alder", 0.1, 0.1), word("0100", 0.38, 0.04)];
        let bare = uncovered(&line, &words.iter().collect::<Vec<_>>());
        assert_eq!(bare.len(), 1);
        assert!((bare[0].0 - 0.3).abs() < 1e-9 && bare[0].1 < 0.38);
    }
}
