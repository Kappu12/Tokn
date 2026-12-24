//! Quota projections for fixed provider windows.
//!
//! The caller supplies the provider's usage percentage, never a token estimate.

use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pace {
    Unavailable,
    Unused,
    Exhausted,
    TooEarly,
    Close,
    OnTrack { remaining_at_reset_pct: f64 },
    Fast { until_exhaustion: Duration },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    /// Position of the even-pace tick on a remaining-quota bar.
    pub tick_pct: Option<f64>,
    pub pace: Pace,
}

#[derive(Debug, Clone, Copy)]
pub struct FixedWindow {
    pub duration: Duration,
    pub until_reset: Duration,
}

/// Pass None for a rolling window or unknown reset time. Stale data never
/// produces a forecast, even when the previous reading showed full usage.
pub fn quota_pace(used_pct: f64, window: Option<FixedWindow>, stale: bool) -> Reading {
    let unavailable = Reading {
        tick_pct: None,
        pace: Pace::Unavailable,
    };
    if stale || !(0.0..=100.0).contains(&used_pct) {
        return unavailable;
    }
    let Some(FixedWindow {
        duration,
        until_reset,
    }) = window
    else {
        return unavailable;
    };
    if until_reset.is_zero() || until_reset > duration {
        return unavailable;
    }

    let elapsed = (duration - until_reset).as_secs_f64() / duration.as_secs_f64();
    let pace = if used_pct == 0.0 {
        Pace::Unused
    } else if used_pct == 100.0 {
        Pace::Exhausted
    } else if elapsed < 0.05 {
        Pace::TooEarly
    } else {
        let projected = used_pct / elapsed;
        if projected > 102.0 {
            let seconds = (duration - until_reset).as_secs_f64() * (100.0 - used_pct) / used_pct;
            Pace::Fast {
                until_exhaustion: Duration::from_secs_f64(seconds),
            }
        } else if projected >= 98.0 {
            Pace::Close
        } else {
            Pace::OnTrack {
                remaining_at_reset_pct: 100.0 - projected,
            }
        }
    };
    Reading {
        tick_pct: Some(100.0 * (1.0 - elapsed)),
        pace,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn window(minutes: u64) -> Option<FixedWindow> {
        Some(FixedWindow {
            duration: Duration::from_secs(300 * 60),
            until_reset: Duration::from_secs(minutes * 60),
        })
    }

    #[test]
    fn short_window_projects_remaining_at_reset() {
        let reading = quota_pace(32.0, window(180), false);
        assert_eq!(reading.tick_pct, Some(60.0));
        assert_eq!(
            reading.pace,
            Pace::OnTrack {
                remaining_at_reset_pct: 20.0
            }
        );
    }

    #[test]
    fn weekly_projection_counts_from_now() {
        let hour = Duration::from_secs(3600);
        let weekly = FixedWindow {
            duration: hour * 168,
            until_reset: hour * 84,
        };
        assert_eq!(
            quota_pace(60.0, Some(weekly), false).pace,
            Pace::Fast {
                until_exhaustion: hour * 56
            }
        );
    }

    #[test]
    fn close_includes_both_thresholds() {
        for pct in [49.0, 50.0, 51.0] {
            assert_eq!(quota_pace(pct, window(150), false).pace, Pace::Close);
        }
    }

    #[test]
    fn new_windows_wait_before_projecting() {
        assert_eq!(quota_pace(1.0, window(286), false).pace, Pace::TooEarly);
        assert_eq!(quota_pace(5.0, window(285), false).pace, Pace::Close);
        assert_eq!(quota_pace(0.0, window(300), false).pace, Pace::Unused);
        assert_eq!(quota_pace(100.0, window(299), false).pace, Pace::Exhausted);
    }

    #[test]
    fn incomplete_or_invalid_readings_have_no_tick_or_forecast() {
        let expected = Reading {
            tick_pct: None,
            pace: Pace::Unavailable,
        };
        for w in [None, window(0), window(301)] {
            assert_eq!(quota_pace(20.0, w, false), expected);
        }
        for pct in [f64::NAN, f64::INFINITY, -0.01, 100.01] {
            assert_eq!(quota_pace(pct, window(150), false), expected);
        }
        assert_eq!(quota_pace(100.0, window(1), true), expected);
    }
}
pub mod collector;
pub mod usage;

pub mod pricing;

pub mod sync;
