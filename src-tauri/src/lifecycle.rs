//! When the vault locks as the app comes and goes (spec, "Lock on iOS"; owner decision 6).
//!
//! The Mac reports only "lock now": sleep, screen lock and user switch (`swift/macos/Bridge.swift`).
//! iOS (`swift/ios/Session.swift`) reports the app going to the background and back, the device locking,
//! and the end of the background time iOS gave the app. The vault locks:
//!
//! - at once when the device locks, and half a second after leaving when the grace period is zero, so the
//!   page can save a form's draft first;
//! - when the grace period ends while the app is still in the background (1 minute by default, set in
//!   Settings > Security);
//! - at the latest when iOS is about to suspend the app, even inside the grace period. A suspended app
//!   never holds the vault's keys. CloudKit sends the sealed outbox while the vault is locked.
//! - on return, if the app was away longer than the grace period and nothing locked it yet.
//!
//! This holds no keys and touches no file. `lib.rs` carries out what it decides.

use std::time::{Duration, Instant};

/// What the platform reports. The codes match `swift/ios/Session.swift` and `swift/macos/Bridge.swift`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Lock now: the device or the Mac's screen locked, the Mac sleeps, or the user switched.
    LockNow,
    /// The app went to the background.
    Background,
    /// The app is coming back to the foreground.
    Foreground,
    /// iOS is about to suspend the app. The vault must be locked before this returns.
    Expiring,
    /// The app is leaving the screen (iOS `willResignActive`): the page saves drafts. It may come right back.
    Leaving,
}

impl Event {
    pub fn from_code(code: i32) -> Option<Self> {
        Some(match code {
            0 => Self::LockNow,
            1 => Self::Background,
            2 => Self::Foreground,
            3 => Self::Expiring,
            4 => Self::Leaving,
            _ => return None,
        })
    }
}

/// How long the page gets to save a form's draft after the app leaves the screen (`Event::Leaving`).
pub const DRAFT_TIME: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Nothing,
    /// Lock now. For `Event::Expiring`, before returning to Swift.
    Lock,
    /// Lock after `after`, unless the app came back first: `Away::due(away)` says whether it still applies.
    LockAfter {
        away: u64,
        after: Duration,
    },
}

/// The app's time away from the foreground.
#[derive(Debug, Default)]
pub struct Away {
    /// Counts each departure and return, so a grace timer from an earlier departure never locks.
    count: u64,
    since: Option<Instant>,
}

impl Away {
    pub const fn new() -> Self {
        Self { count: 0, since: None }
    }

    pub fn on(&mut self, event: Event, grace: Duration, now: Instant) -> Action {
        match event {
            Event::LockNow | Event::Expiring => Action::Lock,
            Event::Leaving => Action::Nothing,
            Event::Background => {
                self.count += 1;
                self.since = Some(now);
                // Even "right away" leaves the page a moment to save what is being typed as a draft.
                Action::LockAfter { away: self.count, after: grace.max(DRAFT_TIME) }
            }
            Event::Foreground => {
                self.count += 1;
                // A timer that iOS paused with the app may not have fired yet.
                match self.since.take() {
                    Some(since) if now.saturating_duration_since(since) >= grace => Action::Lock,
                    _ => Action::Nothing,
                }
            }
        }
    }

    /// Whether the grace timer of departure `away` should still lock: the app hasn't come back since.
    pub fn due(&self, away: u64) -> bool {
        self.since.is_some() && self.count == away
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);

    #[test]
    fn a_quick_trip_away_keeps_the_vault_open() {
        let start = Instant::now();
        let mut away = Away::new();
        let Action::LockAfter { away: first, after } = away.on(Event::Background, MINUTE, start) else {
            panic!("waits for the grace period")
        };
        assert_eq!(after, MINUTE);
        assert_eq!(away.on(Event::Foreground, MINUTE, start + Duration::from_secs(20)), Action::Nothing);
        assert!(!away.due(first), "the timer from that trip must not lock later");
    }

    #[test]
    fn the_grace_timer_locks_while_the_app_is_still_away() {
        let start = Instant::now();
        let mut away = Away::new();
        let Action::LockAfter { away: first, .. } = away.on(Event::Background, MINUTE, start) else {
            panic!()
        };
        assert!(away.due(first));
    }

    #[test]
    fn a_timer_from_an_earlier_trip_never_locks_a_later_one() {
        let start = Instant::now();
        let mut away = Away::new();
        let Action::LockAfter { away: first, .. } = away.on(Event::Background, MINUTE, start) else {
            panic!()
        };
        away.on(Event::Foreground, MINUTE, start + Duration::from_secs(5));
        let Action::LockAfter { away: second, .. } =
            away.on(Event::Background, MINUTE, start + Duration::from_secs(50))
        else {
            panic!()
        };
        assert!(!away.due(first), "the first trip's timer fires 10 seconds into the second trip");
        assert!(away.due(second));
    }

    #[test]
    fn returning_after_the_grace_period_locks_when_no_timer_did() {
        let start = Instant::now();
        let mut away = Away::new();
        away.on(Event::Background, MINUTE, start);
        assert_eq!(away.on(Event::Foreground, MINUTE, start + MINUTE * 3), Action::Lock);
        // Coming back again without leaving has nothing to check.
        assert_eq!(away.on(Event::Foreground, MINUTE, start + MINUTE * 4), Action::Nothing);
    }

    #[test]
    fn no_grace_the_device_locking_and_the_end_of_background_time_lock_at_once_or_nearly() {
        let start = Instant::now();
        let mut away = Away::new();
        assert_eq!(
            away.on(Event::Background, Duration::ZERO, start),
            Action::LockAfter { away: 1, after: DRAFT_TIME },
            "only long enough to save a draft"
        );
        let mut away = Away::new();
        away.on(Event::Background, MINUTE, start);
        assert_eq!(away.on(Event::Expiring, MINUTE, start + Duration::from_secs(30)), Action::Lock);
        assert_eq!(away.on(Event::LockNow, MINUTE, start), Action::Lock);
    }

    #[test]
    fn codes_match_swift() {
        let events: Vec<_> = (0..5).map(|c| Event::from_code(c).unwrap()).collect();
        assert_eq!(
            events,
            [Event::LockNow, Event::Background, Event::Foreground, Event::Expiring, Event::Leaving]
        );
        assert_eq!(Event::from_code(5), None);
        assert_eq!(Event::from_code(-1), None);
    }
}
