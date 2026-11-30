//! The fixed-step frame clock shared by every windowed entry point (the
//! development client, the editor's play mode, and the player). Wall time is
//! accumulated and exchanged for whole logic ticks; a bounded catch-up cap
//! keeps a slow frame from spiralling into unbounded work, and the next tick
//! deadline drives `ControlFlow::WaitUntil` so the event loop sleeps instead
//! of polling.
//!
//! Time is tracked in integer "tick units" (one billionth of a tick), so
//! tick rates whose period is not a whole number of nanoseconds (24, 30,
//! 90, 144 Hz) never drift over long runs.

use std::time::Duration;

use crate::engine::{DEFAULT_TICK_RATE, EngineError};

/// Ticks a single frame may run after a stall; anything beyond is dropped so
/// the simulation catches up without freezing the window.
pub const DEFAULT_MAX_CATCH_UP: u64 = 5;

/// Tick units per whole tick.
const UNITS_PER_TICK: u128 = 1_000_000_000;

/// Shortest wait the clock reports; the host timer resolution is coarser
/// than this, and it keeps the loop from spinning on sub-millisecond rests.
const MIN_DEADLINE: Duration = Duration::from_millis(1);

#[derive(Debug, Clone)]
pub struct FrameClock {
    tick_rate: u32,
    max_catch_up: u64,
    /// Unprocessed time in tick units (one billionth of a tick).
    phase: u128,
    /// Whole ticks this clock has handed out since creation or the last reset.
    total_ticks: u64,
    /// Whole ticks dropped because a frame exceeded the catch-up cap.
    dropped_ticks: u64,
}

impl FrameClock {
    /// Creates a clock for `tick_rate` ticks per second (1..=1000, the same
    /// range the simulation plugin accepts).
    pub fn new(tick_rate: u32) -> Result<Self, EngineError> {
        if !(1..=1000).contains(&tick_rate) {
            return Err(EngineError::new(
                "invalid_tick_rate",
                format!("tick rate must be between 1 and 1000, got {tick_rate}"),
            ));
        }
        Ok(Self {
            tick_rate,
            max_catch_up: DEFAULT_MAX_CATCH_UP,
            phase: 0,
            total_ticks: 0,
            dropped_ticks: 0,
        })
    }

    /// Clock at the engine's default tick rate.
    pub fn default_rate() -> Self {
        Self::new(DEFAULT_TICK_RATE).expect("the default tick rate is in range")
    }

    pub fn tick_rate(&self) -> u32 {
        self.tick_rate
    }

    pub fn max_catch_up(&self) -> u64 {
        self.max_catch_up
    }

    /// Sets the per-frame catch-up cap; a zero cap would freeze the
    /// simulation, so it is rejected.
    pub fn set_max_catch_up(&mut self, max_catch_up: u64) -> Result<(), EngineError> {
        if max_catch_up == 0 {
            return Err(EngineError::new(
                "invalid_catch_up",
                "the catch-up cap must be at least 1",
            ));
        }
        self.max_catch_up = max_catch_up;
        Ok(())
    }

    /// Changes the tick rate. The phase is expressed in tick units, so the
    /// already accumulated fraction of a tick carries over unchanged.
    pub fn set_tick_rate(&mut self, tick_rate: u32) -> Result<(), EngineError> {
        FrameClock::new(tick_rate)?;
        self.tick_rate = tick_rate;
        Ok(())
    }

    pub fn tick_duration(&self) -> Duration {
        Duration::from_secs_f64(1.0 / f64::from(self.tick_rate))
    }

    /// Feeds `elapsed` wall time in and returns how many whole ticks the
    /// caller must run now. Backlog beyond the catch-up cap is dropped (and
    /// counted) so one slow frame cannot schedule unbounded work.
    pub fn advance(&mut self, elapsed: Duration) -> u64 {
        // One second is `tick_rate` ticks, so nanoseconds become tick units
        // by multiplying with the rate alone.
        let elapsed_units = elapsed.as_nanos() * u128::from(self.tick_rate);
        self.phase = self.phase.saturating_add(elapsed_units);
        let due = u64::try_from(self.phase / UNITS_PER_TICK).unwrap_or(u64::MAX);
        let ticks = due.min(self.max_catch_up);
        self.dropped_ticks = self.dropped_ticks.saturating_add(due - ticks);
        if due > self.max_catch_up {
            // The backlog is dropped: restart from a whole tick boundary.
            self.phase = 0;
        } else {
            self.phase -= u128::from(due) * UNITS_PER_TICK;
        }
        self.total_ticks = self.total_ticks.saturating_add(ticks);
        ticks
    }

    /// Time remaining until the next tick is due; the event loop waits for
    /// exactly this long instead of polling.
    pub fn next_deadline(&self) -> Duration {
        let remaining_units = UNITS_PER_TICK.saturating_sub(self.phase);
        if remaining_units == 0 {
            return Duration::ZERO;
        }
        // units per second = UNITS_PER_TICK * tick_rate.
        let seconds = remaining_units as f64 / (UNITS_PER_TICK as f64 * f64::from(self.tick_rate));
        Duration::from_secs_f64(seconds).max(MIN_DEADLINE)
    }

    /// Fraction of a tick that has elapsed since the last whole tick, for
    /// callers that interpolate rendering between logic ticks.
    pub fn alpha(&self) -> f32 {
        (self.phase as f64 / UNITS_PER_TICK as f64) as f32
    }

    pub fn total_ticks(&self) -> u64 {
        self.total_ticks
    }

    pub fn dropped_ticks(&self) -> u64 {
        self.dropped_ticks
    }

    /// Forgets accumulated time and counters, for example after a scene load.
    pub fn reset(&mut self) {
        self.phase = 0;
        self.total_ticks = 0;
        self.dropped_ticks = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_ticks_follow_elapsed_time() {
        let mut clock = FrameClock::new(60).expect("valid rate");
        assert_eq!(clock.advance(Duration::ZERO), 0);
        // Half a tick is not a tick.
        assert_eq!(clock.advance(Duration::from_millis(8)), 0);
        assert_eq!(clock.advance(Duration::from_millis(9)), 1);
        assert_eq!(clock.total_ticks(), 1);
        assert_eq!(clock.dropped_ticks(), 0);
    }

    #[test]
    fn every_tick_rate_counts_ticks_exactly_over_long_runs() {
        for rate in [1u32, 7, 24, 30, 60, 90, 144, 250, 1000] {
            let mut clock = FrameClock::new(rate).expect("valid rate");
            // Ten seconds fed in irregular slices of at most 5 ms (so no
            // slice exceeds the catch-up cap even at 1000 Hz): integer tick
            // units must neither lose nor gain a single tick.
            let mut total = 0;
            let mut fed = 0u64;
            let mut slice = 0u64;
            while fed < 10_000 {
                slice = (slice % 5) + 1;
                let step = slice.min(10_000 - fed);
                total += clock.advance(Duration::from_millis(step));
                fed += step;
            }
            assert_eq!(total, u64::from(rate) * 10, "rate {rate}");
        }
    }

    #[test]
    fn a_stall_drops_backlog_beyond_the_cap() {
        let mut clock = FrameClock::new(60).expect("valid rate");
        // One second of stall = 60 due ticks; only the cap runs.
        assert_eq!(clock.advance(Duration::from_secs(1)), DEFAULT_MAX_CATCH_UP);
        assert_eq!(clock.dropped_ticks(), 60 - DEFAULT_MAX_CATCH_UP);
        // The backlog is gone: the next whole tick is a full tick away.
        assert_eq!(clock.next_deadline(), clock.tick_duration());
        assert_eq!(clock.advance(Duration::from_millis(16)), 0);
        assert_eq!(clock.advance(Duration::from_millis(1)), 1);
    }

    #[test]
    fn the_cap_is_configurable_and_never_zero() {
        let mut clock = FrameClock::new(60).expect("valid rate");
        clock.set_max_catch_up(10).expect("positive cap");
        assert_eq!(clock.advance(Duration::from_millis(200)), 10);
        let error = clock
            .set_max_catch_up(0)
            .expect_err("a zero cap would freeze the simulation");
        assert_eq!(error.code, "invalid_catch_up");
    }

    #[test]
    fn deadline_shrinks_as_time_accumulates() {
        let mut clock = FrameClock::new(60).expect("valid rate");
        let tick = clock.tick_duration();
        assert_eq!(clock.next_deadline(), tick);
        clock.advance(Duration::from_millis(8));
        assert_eq!(clock.next_deadline(), tick - Duration::from_millis(8));
        assert!((clock.alpha() - 0.48).abs() < 0.01);
    }

    #[test]
    fn invalid_rates_are_rejected_and_changes_keep_the_phase() {
        let error = FrameClock::new(0).expect_err("zero rate");
        assert_eq!(error.code, "invalid_tick_rate");
        let error = FrameClock::new(1001).expect_err("rate above the range");
        assert_eq!(error.code, "invalid_tick_rate");

        let mut clock = FrameClock::new(60).expect("valid rate");
        // 25 ms at 60 Hz is one whole tick plus half a tick.
        assert_eq!(clock.advance(Duration::from_millis(25)), 1);
        assert!((clock.alpha() - 0.5).abs() < 0.001);
        clock.set_tick_rate(120).expect("valid rate");
        // Half a tick carries over as half a tick at the new rate.
        assert!((clock.alpha() - 0.5).abs() < 0.001);
        let error = clock.set_tick_rate(0).expect_err("zero rate");
        assert_eq!(error.code, "invalid_tick_rate");
        assert_eq!(clock.tick_rate(), 120, "a rejected change leaves the rate");
    }

    #[test]
    fn reset_clears_time_and_counters() {
        let mut clock = FrameClock::new(60).expect("valid rate");
        clock.advance(Duration::from_secs(1));
        assert!(clock.total_ticks() > 0 && clock.dropped_ticks() > 0);
        clock.reset();
        assert_eq!(clock.total_ticks(), 0);
        assert_eq!(clock.dropped_ticks(), 0);
        assert_eq!(clock.next_deadline(), clock.tick_duration());
    }
}
