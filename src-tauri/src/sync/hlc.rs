//! Hybrid logical clocks (Kulkarni et al., "Logical Physical Clocks").
//!
//! A stamp is wall-clock milliseconds, a counter for stamps within one millisecond, and the device id.
//! Its text form is 32 lowercase hex digits in that order, so comparing the text compares the stamps,
//! and the device id breaks ties between devices.

use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hlc {
    pub ms: u64,
    pub counter: u16,
    pub device: u64,
}

/// 48 bits of milliseconds last until the year 10889.
const MS_LIMIT: u64 = (1 << 48) - 1;

impl Hlc {
    pub fn encode(&self) -> String {
        format!("{:012x}{:04x}{:016x}", self.ms.min(MS_LIMIT), self.counter, self.device)
    }

    /// Reads the text form. Anything else, including upper case, is refused.
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() != 32 || !text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return None;
        }
        Some(Self {
            ms: u64::from_str_radix(text.get(..12)?, 16).ok()?,
            counter: u16::from_str_radix(text.get(12..16)?, 16).ok()?,
            device: u64::from_str_radix(text.get(16..)?, 16).ok()?,
        })
    }
}

/// The clock of one device. It never goes back, even when the wall clock does.
#[derive(Debug, Clone)]
pub struct Clock {
    last: Hlc,
}

impl Clock {
    /// `last` is the newest stamp this device is known to have issued or seen.
    pub fn new(device: u64, last: Option<Hlc>) -> Self {
        let last = last.map_or(Hlc { ms: 0, counter: 0, device }, |l| Hlc { device, ..l });
        Self { last }
    }

    pub fn last(&self) -> Hlc {
        self.last
    }

    /// A new stamp, later than every earlier one.
    pub fn tick(&mut self, wall_ms: u64) -> Hlc {
        let wall = wall_ms.min(MS_LIMIT);
        self.last = if wall > self.last.ms {
            Hlc { ms: wall, counter: 0, ..self.last }
        } else {
            self.advance(self.last.ms, self.last.counter)
        };
        self.last
    }

    /// Takes in a stamp from another device, so that later local stamps come after it.
    pub fn observe(&mut self, remote: Hlc, wall_ms: u64) -> Hlc {
        let wall = wall_ms.min(MS_LIMIT);
        let top = wall.max(self.last.ms).max(remote.ms.min(MS_LIMIT));
        self.last = if top == self.last.ms && top == remote.ms {
            self.advance(top, self.last.counter.max(remote.counter))
        } else if top == self.last.ms {
            self.advance(top, self.last.counter)
        } else if top == remote.ms {
            self.advance(top, remote.counter)
        } else {
            Hlc { ms: top, counter: 0, ..self.last }
        };
        self.last
    }

    /// The stamp after `(ms, counter)`. A full counter moves on to the next millisecond.
    fn advance(&self, ms: u64, counter: u16) -> Hlc {
        match counter.checked_add(1) {
            Some(counter) => Hlc { ms, counter, ..self.last },
            None => Hlc { ms: (ms + 1).min(MS_LIMIT), counter: 0, ..self.last },
        }
    }
}

pub fn wall_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_sorts_like_the_stamp_and_reads_back() {
        let stamps = [
            Hlc { ms: 1, counter: 0, device: u64::MAX },
            Hlc { ms: 1, counter: 1, device: 0 },
            Hlc { ms: 1, counter: 1, device: 5 },
            Hlc { ms: 0x1_0000, counter: 0, device: 0 },
            Hlc { ms: MS_LIMIT, counter: u16::MAX, device: 7 },
        ];
        for pair in stamps.windows(2) {
            assert!(pair[0] < pair[1]);
            assert!(pair[0].encode() < pair[1].encode());
        }
        for stamp in stamps {
            assert_eq!(stamp.encode().len(), 32);
            assert_eq!(Hlc::parse(&stamp.encode()), Some(stamp));
        }
        for bad in
            ["", "zz", &"A".repeat(32), &"0".repeat(31), &"0".repeat(33), "+0000000000000000000000000000000"]
        {
            assert_eq!(Hlc::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_clock_never_goes_back_when_the_wall_clock_does() {
        let mut clock = Clock::new(9, None);
        let mut last = clock.tick(1_000);
        for wall in [1_000, 999, 5, 1_001, 1_001, 0, 2_000, 1_500, 1_500, 3] {
            let next = clock.tick(wall);
            assert!(next > last, "{next:?} after {last:?}");
            assert!(next.encode() > last.encode());
            last = next;
        }
        assert_eq!(last.device, 9);
        assert!(last.ms >= 2_000);
    }

    #[test]
    fn a_full_counter_moves_to_the_next_millisecond() {
        let mut clock = Clock::new(1, Some(Hlc { ms: 50, counter: u16::MAX - 1, device: 4 }));
        assert_eq!(clock.tick(10), Hlc { ms: 50, counter: u16::MAX, device: 1 });
        assert_eq!(clock.tick(10), Hlc { ms: 51, counter: 0, device: 1 });
    }

    #[test]
    fn a_seen_stamp_is_passed() {
        let mut clock = Clock::new(1, None);
        let remote = Hlc { ms: 9_000, counter: 3, device: 2 };
        let seen = clock.observe(remote, 100);
        assert!(seen > remote);
        assert!(clock.tick(100) > seen);
        assert!(clock.observe(Hlc { ms: 1, counter: 0, device: 2 }, 50) > seen);
        assert_eq!(clock.observe(Hlc { ms: 1, counter: 0, device: 2 }, 20_000).ms, 20_000);
    }
}
