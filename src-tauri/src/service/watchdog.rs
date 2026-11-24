//! Watchdog and heartbeat timer management per PROTOCOL.md.
//!
//! Enforces:
//! - 300 ms inactivity: zeroes gamepad state, releases mouse/keyboard, marks session stalled.
//! - 5 s silence: terminates session cleanly.
//! - Recovery on next valid frame.

use std::time::{Duration, Instant};

/// Status of the session watchdog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchdogState {
    Active,
    Stalled,
    Dead,
}

pub struct SessionWatchdog {
    last_valid_frame: Instant,
    is_stalled: bool,
}

impl SessionWatchdog {
    pub fn new() -> Self {
        Self {
            last_valid_frame: Instant::now(),
            is_stalled: false,
        }
    }

    /// Reset timer upon receiving a valid frame.
    /// Returns true if recovering from a stalled state.
    pub fn touch(&mut self) -> bool {
        self.last_valid_frame = Instant::now();
        if self.is_stalled {
            self.is_stalled = false;
            true
        } else {
            false
        }
    }

    /// Check watchdog status against elapsed time.
    pub fn check(&mut self) -> WatchdogState {
        let elapsed = self.last_valid_frame.elapsed();
        if elapsed >= Duration::from_secs(5) {
            WatchdogState::Dead
        } else if elapsed >= Duration::from_millis(300) {
            if !self.is_stalled {
                self.is_stalled = true;
                WatchdogState::Stalled
            } else {
                WatchdogState::Stalled
            }
        } else {
            WatchdogState::Active
        }
    }

    pub fn last_seen_age(&self) -> Duration {
        self.last_valid_frame.elapsed()
    }
}

impl Default for SessionWatchdog {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_watchdog_active_touch_and_stalled() {
        let mut wd = SessionWatchdog::new();
        assert_eq!(wd.check(), WatchdogState::Active);

        // Manually manipulate last_valid_frame to test stalled state (300 ms)
        wd.last_valid_frame = Instant::now() - Duration::from_millis(350);
        assert_eq!(wd.check(), WatchdogState::Stalled);

        // Touch restores active state and reports recovery
        assert!(wd.touch());
        assert_eq!(wd.check(), WatchdogState::Active);

        // Dead state after 5 seconds
        wd.last_valid_frame = Instant::now() - Duration::from_millis(5100);
        assert_eq!(wd.check(), WatchdogState::Dead);
    }
}
