//! Finds printed lines from the ink of a page, without reading any text. A line that the reader missed is
//! known because its ink is here.

use serde::{Deserialize, Serialize};

/// A page in gray, from white (255) to black.
pub struct Gray {
    pub width: usize,
    pub height: usize,
    pub bytes: Vec<u8>,
}

/// One printed line. All measures are in page widths. Its middle follows `a + b x + c x²`, because a page that
/// went through a scanner is never quite flat.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    /// The height of its letters.
    pub h: f64,
    pub left: f64,
    pub right: f64,
    /// Where its ink is, from left to right.
    pub runs: Vec<(f64, f64)>,
}

impl Line {
    pub fn at(&self, x: f64) -> f64 {
        self.a + self.b * x + self.c * x * x
    }

    /// The box around it, with a little room.
    pub fn spot(&self) -> [f64; 4] {
        let all: Vec<f64> =
            (0..=8).map(|i| self.at(self.left + (self.right - self.left) * f64::from(i) / 8.0)).collect();
        let top = all.iter().copied().fold(f64::INFINITY, f64::min) - self.h * 0.8;
        let bottom = all.iter().copied().fold(f64::NEG_INFINITY, f64::max) + self.h * 0.8;
        [self.left, top.max(0.0), self.right - self.left, bottom - top.max(0.0)]
    }
}

/// A patch of connected ink, in dots.
#[derive(Clone, Copy, Debug)]
struct Blob {
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
    dots: usize,
}

impl Blob {
    fn w(&self) -> f64 {
        (self.right - self.left + 1) as f64
    }

    fn h(&self) -> f64 {
        (self.bottom - self.top + 1) as f64
    }

    fn x(&self) -> f64 {
        (self.left + self.right) as f64 / 2.0
    }

    fn y(&self) -> f64 {
        (self.top + self.bottom) as f64 / 2.0
    }
}

/// How much darker than its surroundings ink is.
const CONTRAST: u64 = 22;
const AROUND: usize = 20;

/// Dots that are darker than the paper around them, so shade and faded print count alike.
fn ink(page: &Gray) -> Vec<bool> {
    let (w, h) = (page.width, page.height);
    let mut sums = vec![0u64; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row = 0u64;
        for x in 0..w {
            row += u64::from(page.bytes[y * w + x]);
            sums[(y + 1) * (w + 1) + x + 1] = sums[y * (w + 1) + x + 1] + row;
        }
    }
    let mut out = vec![false; w * h];
    for y in 0..h {
        let (top, bottom) = (y.saturating_sub(AROUND), (y + AROUND + 1).min(h));
        for x in 0..w {
            let (left, right) = (x.saturating_sub(AROUND), (x + AROUND + 1).min(w));
            let sum = sums[bottom * (w + 1) + right] + sums[top * (w + 1) + left]
                - sums[top * (w + 1) + right]
                - sums[bottom * (w + 1) + left];
            let count = ((bottom - top) * (right - left)) as u64;
            out[y * w + x] = (u64::from(page.bytes[y * w + x]) + CONTRAST) * count < sum;
        }
    }
    out
}

/// Takes out strokes that no letter has: borders of cells, and the edge of the glass.
fn without_rules(ink: &mut [bool], w: usize, h: usize, wide: usize, tall: usize) {
    for y in 0..h {
        let mut from = 0;
        for x in 0..=w {
            if x == w || !ink[y * w + x] {
                if x - from >= wide {
                    ink[y * w + from..y * w + x].fill(false);
                }
                from = x + 1;
            }
        }
    }
    for x in 0..w {
        let mut from = 0;
        for y in 0..=h {
            if y == h || !ink[y * w + x] {
                if y - from >= tall {
                    (from..y).for_each(|y| ink[y * w + x] = false);
                }
                from = y + 1;
            }
        }
    }
}

fn blobs(ink: &[bool], w: usize, h: usize) -> Vec<Blob> {
    struct Run {
        y: usize,
        from: usize,
        to: usize,
    }
    fn root(up: &mut [usize], mut i: usize) -> usize {
        while up[i] != i {
            up[i] = up[up[i]];
            i = up[i];
        }
        i
    }
    let (mut runs, mut up): (Vec<Run>, Vec<usize>) = (vec![], vec![]);
    let mut above = 0..0;
    for y in 0..h {
        let start = runs.len();
        let mut x = 0;
        while x < w {
            if !ink[y * w + x] {
                x += 1;
                continue;
            }
            let from = x;
            while x < w && ink[y * w + x] {
                x += 1;
            }
            let me = runs.len();
            runs.push(Run { y, from, to: x - 1 });
            up.push(me);
            for other in above.clone() {
                // Corners touch too.
                if runs[other].from <= x && runs[other].to + 1 >= from {
                    let (a, b) = (root(&mut up, me), root(&mut up, other));
                    up[a.max(b)] = a.min(b);
                }
            }
        }
        above = start..runs.len();
    }
    let mut found: std::collections::BTreeMap<usize, Blob> = std::collections::BTreeMap::new();
    for (i, run) in runs.iter().enumerate() {
        let blob = found.entry(root(&mut up, i)).or_insert(Blob {
            left: run.from,
            top: run.y,
            right: run.to,
            bottom: run.y,
            dots: 0,
        });
        blob.left = blob.left.min(run.from);
        blob.right = blob.right.max(run.to);
        blob.bottom = blob.bottom.max(run.y);
        blob.dots += run.to - run.from + 1;
    }
    found.into_values().collect()
}

/// The usual height of a letter on this page, in dots.
fn letter(blobs: &[Blob]) -> Option<f64> {
    let mut all: Vec<f64> =
        blobs.iter().filter(|b| (5.0..=48.0).contains(&b.h()) && b.w() <= 4.0 * b.h()).map(Blob::h).collect();
    if all.len() < 3 {
        return None;
    }
    all.sort_by(f64::total_cmp);
    Some(all[all.len() * 3 / 5])
}

/// The curve through the middles of some blobs: least squares, flat when they are too few.
fn curve(points: &[(f64, f64)], extent: f64, wide: f64) -> (f64, f64, f64) {
    let n = points.len() as f64;
    let mean = points.iter().map(|p| p.1).sum::<f64>() / n;
    if points.len() < 4 || extent < 0.03 * wide {
        return (mean, 0.0, 0.0);
    }
    let middle = points.iter().map(|p| p.0).sum::<f64>() / n;
    let sxx: f64 = points.iter().map(|p| (p.0 - middle).powi(2)).sum();
    let sxy: f64 = points.iter().map(|p| (p.0 - middle) * (p.1 - mean)).sum();
    let b = sxy / sxx;
    if points.len() < 24 || extent < 0.5 * wide {
        return (mean - b * middle, b, 0.0);
    }
    // Quadratic around the middle.
    let x = |p: &(f64, f64)| p.0 - middle;
    let s = |k: i32| points.iter().map(|p| x(p).powi(k)).sum::<f64>();
    let (s2, s3, s4) = (s(2), s(3), s(4));
    let (t0, t1, t2) = (
        points.iter().map(|p| p.1).sum::<f64>(),
        points.iter().map(|p| x(p) * p.1).sum::<f64>(),
        points.iter().map(|p| x(p).powi(2) * p.1).sum::<f64>(),
    );
    // n a + s2 c = t0, s2 b + s3 c = t1, s2 a + s3 b + s4 c = t2
    let c = (t2 - s2 * t0 / n - s3 * t1 / s2) / (s4 - s2 * s2 / n - s3 * s3 / s2);
    let b = (t1 - s3 * c) / s2;
    let a = (t0 - s2 * c) / n;
    if !(a.is_finite() && b.is_finite() && c.is_finite()) {
        return (mean, 0.0, 0.0);
    }
    (a - b * middle + c * middle * middle, b - 2.0 * c * middle, c)
}

struct Chain {
    blobs: Vec<Blob>,
    y: f64,
}

/// The printed lines of a page, from the top down.
pub fn lines(page: &Gray) -> Vec<Line> {
    let (w, h) = (page.width, page.height);
    if w < 8 || h < 8 || page.bytes.len() < w * h {
        return vec![];
    }
    let mut dark = ink(page);
    let Some(rough) = letter(&blobs(&dark, w, h)) else { return vec![] };
    without_rules(&mut dark, w, h, (8.0 * rough) as usize, (3.2 * rough) as usize);
    let all = blobs(&dark, w, h);
    let Some(size) = letter(&all) else { return vec![] };
    let mut kept: Vec<Blob> = all
        .into_iter()
        .filter(|b| {
            let (bw, bh) = (b.w(), b.h());
            let solid = b.dots as f64 / (bw * bh);
            bh >= 0.45 * size && bh <= 2.4 * size && bw <= 14.0 * size && (bw >= 2.0 || solid > 0.3)
        })
        .collect();
    kept.sort_by(|a, b| a.x().total_cmp(&b.x()));
    let mut chains: Vec<Chain> = vec![];
    for blob in kept {
        let y = blob.y();
        match chains
            .iter_mut()
            .filter(|c| (c.y - y).abs() < 0.75 * size)
            .min_by(|a, b| (a.y - y).abs().total_cmp(&(b.y - y).abs()))
        {
            Some(chain) => {
                // Small marks such as a dash move the line less than a letter does.
                let weight = if blob.h() > 0.75 * size { 0.16 } else { 0.05 };
                chain.y += (y - chain.y) * if chain.blobs.len() < 3 { 0.4 } else { weight };
                chain.blobs.push(blob);
            }
            None => chains.push(Chain { blobs: vec![blob], y }),
        }
    }
    let fit = |chain: &Chain| {
        let (from, to) = ends(&chain.blobs);
        let points: Vec<(f64, f64)> = chain.blobs.iter().map(|b| (b.x(), b.y())).collect();
        curve(&points, to - from, w as f64)
    };
    // Parts of one line that were far apart, or started apart.
    let mut joined: Vec<(Chain, (f64, f64, f64))> = vec![];
    chains.sort_by_key(|c| std::cmp::Reverse(c.blobs.len()));
    for chain in chains {
        let (from, to) = ends(&chain.blobs);
        let y = chain.blobs.iter().map(Blob::y).sum::<f64>() / chain.blobs.len() as f64;
        let x = (from + to) / 2.0;
        let near = joined.iter_mut().find(|(_, (a, b, c))| (a + b * x + c * x * x - y).abs() < 0.8 * size);
        match near {
            Some((big, shape)) => {
                big.blobs.extend(chain.blobs);
                *shape = fit(big);
            }
            None => {
                let shape = fit(&chain);
                joined.push((chain, shape));
            }
        }
    }
    let wide = w as f64;
    let mut out: Vec<Line> = joined
        .into_iter()
        .filter_map(|(mut chain, (a, b, c))| {
            let letters = chain.blobs.iter().filter(|b| b.h() >= 0.7 * size).count();
            let (from, to) = ends(&chain.blobs);
            // Dust and the rough edge of a smudge have no row of letters.
            if letters < 3 || to - from < 2.0 * size {
                return None;
            }
            chain.blobs.sort_by_key(|b| b.left);
            let mut runs: Vec<(f64, f64, usize)> = vec![];
            for blob in &chain.blobs {
                let (l, r) = (blob.left as f64, blob.right as f64 + 1.0);
                match runs.last_mut().filter(|last| l - last.1 < 0.42 * size) {
                    Some(last) => {
                        last.1 = last.1.max(r);
                        last.2 += 1;
                    }
                    None => runs.push((l, r, 1)),
                }
            }
            // A single mark at the end of a line is dust or the edge of the paper.
            while runs.len() > 1 && runs.last().is_some_and(|r| r.2 == 1 && r.1 > 0.985 * wide) {
                runs.pop();
            }
            while runs.len() > 1 && runs.first().is_some_and(|r| r.2 == 1 && r.0 < 0.015 * wide) {
                runs.remove(0);
            }
            Some(Line {
                a: a / wide,
                b,
                c: c * wide,
                h: size / wide,
                left: runs.first()?.0 / wide,
                right: runs.last()?.1 / wide,
                runs: runs.iter().map(|r| (r.0 / wide, r.1 / wide)).collect(),
            })
        })
        .collect();
    out.sort_by(|a, b| a.at(0.5).total_cmp(&b.at(0.5)));
    out
}

fn ends(blobs: &[Blob]) -> (f64, f64) {
    let left = blobs.iter().map(|b| b.left).min().unwrap_or(0);
    let right = blobs.iter().map(|b| b.right).max().unwrap_or(0);
    (left as f64, right as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows of dark boxes that lean, with dust, an edge line and a shade that fades the print.
    fn drawn() -> Gray {
        let (width, height) = (600, 300);
        let mut bytes = vec![245u8; width * height];
        let mut fill = |x: usize, y: usize, w: usize, h: usize, v: u8| {
            for dy in y..(y + h).min(height) {
                bytes[dy * width + x..dy * width + (x + w).min(width)].fill(v);
            }
        };
        for row in 0..6 {
            for letter in (0..40).filter(|l| !(22..28).contains(l)) {
                let x = 30 + letter * 13;
                fill(x, 30 + row * 40 + x / 60, 7, 10, 60 + 22 * row as u8);
            }
        }
        fill(590, 0, 5, 300, 90);
        for i in 0..30 {
            fill(17 * i + 3, (i * 97) % 280, 2, 2, 100);
        }
        Gray { width, height, bytes }
    }

    #[test]
    fn lines_are_counted_from_ink_alone() {
        let found = lines(&drawn());
        assert_eq!(found.len(), 6, "{found:?}");
        for (row, line) in found.iter().enumerate() {
            assert!((line.at(0.5) * 600.0 - (40.0 + 40.0 * row as f64)).abs() < 3.0);
            assert!(line.b > 0.005 && line.left < 0.06 && line.right < 0.97, "{line:?}");
            let gap = line.runs.windows(2).map(|w| w[1].0 - w[0].1).fold(0.0, f64::max);
            assert!(gap > 0.1, "the wide gap stays one line");
        }
        assert!(lines(&Gray { width: 600, height: 300, bytes: vec![255; 180_000] }).is_empty());
        assert!(lines(&Gray { width: 4, height: 4, bytes: vec![0; 16] }).is_empty());
        assert!(lines(&Gray { width: 60, height: 60, bytes: vec![0; 10] }).is_empty());
    }
}
