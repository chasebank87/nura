use std::{
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use super::files;
use crate::error::{AppError, Result};

/// Delays repeated wrong passphrases across restarts. Argon2 remains the real protection,
/// because someone with the files can remove this one.
#[derive(Default, Serialize, Deserialize)]
pub struct Attempts {
    failures: u32,
    last: u64,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Attempts {
    pub fn load(path: &Path) -> Self {
        fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn delay(&self) -> u64 {
        match self.failures {
            0..=4 => 0,
            n => (1_u64 << (n - 4).min(6)).min(60),
        }
    }

    pub fn wait(&self, now: u64) -> u64 {
        let elapsed = now.saturating_sub(self.last);
        self.delay().saturating_sub(elapsed)
    }

    pub fn check(&mut self, path: &Path, now: u64) -> Result<()> {
        // After the clock moves back, start one full delay instead of waiting for it to catch up.
        if now < self.last {
            self.last = now;
            self.save(path)?;
        }
        match self.wait(now) {
            0 => Ok(()),
            wait_seconds => Err(AppError::Wait { wait_seconds }),
        }
    }

    pub fn fail(&mut self, path: &Path, now: u64) -> Result<()> {
        self.failures = self.failures.saturating_add(1);
        self.last = now;
        self.save(path)
    }

    /// Failing to save this only causes a delay later, so it must not block a correct passphrase.
    pub fn clear(&mut self, path: &Path) {
        if self.failures > 0 {
            *self = Self::default();
            let _ = self.save(path);
        }
    }

    fn save(&self, path: &Path) -> Result<()> {
        files::replace(path, &serde_json::to_vec(self).map_err(|_| AppError::Storage)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_grow_to_a_minute_and_survive_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("attempts.json");
        let mut attempts = Attempts::default();
        for _ in 0..4 {
            attempts.fail(&path, 100).unwrap();
        }
        assert_eq!(attempts.wait(100), 0);
        let mut waits = vec![];
        for _ in 0..8 {
            attempts.fail(&path, 100).unwrap();
            waits.push(Attempts::load(&path).wait(100));
        }
        assert_eq!(waits, [2, 4, 8, 16, 32, 60, 60, 60]);
        assert_eq!(attempts.wait(161), 0);
        attempts.clear(&path);
        assert_eq!(Attempts::load(&path).wait(100), 0);
    }

    #[test]
    fn moving_the_clock_back_costs_one_delay() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("attempts.json");
        let mut attempts = Attempts::default();
        for _ in 0..12 {
            attempts.fail(&path, 1_000_000).unwrap();
        }
        assert!(attempts.check(&path, 500).is_err());
        assert!(Attempts::load(&path).check(&path, 560).is_ok());
    }
}
