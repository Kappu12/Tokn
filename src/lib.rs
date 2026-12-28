//! Quota projections for fixed provider windows.
//!
//! The caller supplies the provider's usage percentage, never a token estimate.

use crate::usage::Limit;
use std::time::Duration;

/// Display a provider percentage without rounding partial usage to a full or
/// empty allowance. Use the same boundaries in the tray, panel and popup.
pub fn quota_percent(value: f64) -> String {
    if !(0.0..=100.0).contains(&value) {
        "—".into()
    } else if value == 0.0 {
        "0%".into()
    } else if value < 1.0 {
        "<1%".into()
    } else if value > 99.0 && value < 100.0 {
        ">99%".into()
    } else {
        format!("{value:.0}%")
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pace {
    Unavailable,
    Unused,
    Exhausted,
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
    estimate(used_pct, window, stale, Duration::ZERO, |_| None)
}

/// History is sorted by observation time for one agent. Fit the rate through
/// the latest observation, then count down from it between provider updates.
pub fn quota_forecast(current: &Limit, history: &[Limit], now: i64) -> Reading {
    let window = current
        .reset
        .zip(current.minutes)
        .and_then(|(reset, minutes)| {
            Some(FixedWindow {
                duration: Duration::from_secs(u64::from(minutes) * 60),
                until_reset: Duration::from_secs(
                    reset.checked_sub(current.observed)?.try_into().ok()?,
                ),
            })
        });
    estimate(
        current.used,
        window,
        current.stale(now),
        Duration::from_secs(now.abs_diff(current.observed)),
        |w| recent_rate(current, history, w),
    )
}

fn estimate(
    used_pct: f64,
    window: Option<FixedWindow>,
    stale: bool,
    age: Duration,
    history_rate: impl FnOnce(FixedWindow) -> Option<f64>,
) -> Reading {
    let unavailable = Reading {
        tick_pct: None,
        pace: Pace::Unavailable,
    };
    if stale || !(0.0..=100.0).contains(&used_pct) {
        return unavailable;
    }
    let Some(w) = window else {
        return unavailable;
    };
    let FixedWindow {
        duration,
        until_reset,
    } = w;
    if until_reset <= age || until_reset > duration {
        return unavailable;
    }

    let elapsed = (duration - until_reset).as_secs_f64();
    let pace = if used_pct == 0.0 {
        Pace::Unused
    } else if used_pct == 100.0 {
        Pace::Exhausted
    } else if elapsed == 0.0 {
        Pace::Unavailable
    } else {
        let rate = history_rate(w).unwrap_or(used_pct / elapsed);
        project(used_pct, rate, until_reset, age)
    };
    Reading {
        tick_pct: Some(100.0 * (until_reset - age).as_secs_f64() / duration.as_secs_f64()),
        pace,
    }
}

fn project(used: f64, rate: f64, left: Duration, age: Duration) -> Pace {
    let projected = used + rate * left.as_secs_f64();
    if projected > 100.0 {
        Pace::Fast {
            until_exhaustion: Duration::from_secs_f64((100.0 - used) / rate).saturating_sub(age),
        }
    } else if projected >= 98.0 {
        Pace::Close
    } else {
        Pace::OnTrack {
            remaining_at_reset_pct: 100.0 - projected,
        }
    }
}

// Fit a constant rate to interval slopes by exponentially weighted least squares.
// Integrate the weight over time so a flood of log events has no extra influence.
// A weekly window has a 12-hour half-life, a five-hour window about 21 minutes.
fn recent_rate(current: &Limit, history: &[Limit], window: FixedWindow) -> Option<f64> {
    if history.is_empty() {
        return None;
    }
    let start = current
        .observed
        .checked_sub((window.duration - window.until_reset).as_secs() as i64)?;
    let half_life = (window.duration.as_secs_f64() / 14.0).min(12.0 * 3600.0);
    let mut end = current.observed;
    let mut used = current.used;
    let mut end_weight = 1.0;
    let mut weighted_rate = 0.0;
    let samples = history
        .iter()
        .rev()
        .take_while(|p| p.observed > start)
        .filter(|p| p.same_window(current))
        .map(|p| (p.observed, p.used));
    for (time, value) in samples.chain([(start, 0.0)]) {
        if time >= end || !(0.0..=100.0).contains(&value) {
            continue;
        }
        if time == start && end == current.observed {
            return None; // A single observation already uses the since-reset rate.
        }
        let weight = (-((current.observed - time) as f64) / half_life).exp2();
        // Treat downward corrections as a flat interval, not negative spending.
        let prior = value.min(used);
        weighted_rate += (end_weight - weight) * (used - prior) / (end - time) as f64;
        end = time;
        used = prior;
        end_weight = weight;
    }
    Some(weighted_rate / (1.0 - end_weight))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exact_quota_boundaries_show_empty_or_full() {
        for (value, label) in [
            (0., "0%"),
            (0.01, "<1%"),
            (1., "1%"),
            (51.7, "52%"),
            (99., "99%"),
            (99.99, ">99%"),
            (100., "100%"),
            (f64::NAN, "—"),
            (101., "—"),
        ] {
            assert_eq!(quota_percent(value), label);
        }
    }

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
    fn approaching_the_limit_at_reset_is_close() {
        for pct in [49.0, 50.0] {
            assert_eq!(quota_pace(pct, window(150), false).pace, Pace::Close);
        }
    }

    #[test]
    fn new_windows_use_the_rate_since_reset() {
        assert!(matches!(
            quota_pace(1.0, window(286), false).pace,
            Pace::OnTrack { .. }
        ));
        assert_eq!(quota_pace(5.0, window(285), false).pace, Pace::Close);
        assert_eq!(quota_pace(0.0, window(300), false).pace, Pace::Unused);
        assert_eq!(quota_pace(100.0, window(299), false).pace, Pace::Exhausted);
    }

    const HOUR: i64 = 3600;
    fn weekly(hours: i64, used: f64) -> Limit {
        Limit {
            observed: hours * HOUR,
            used,
            minutes: Some(7 * 24 * 60),
            reset: Some(168 * HOUR),
        }
    }

    #[test]
    fn early_burst_does_not_dominate_after_four_slower_days() {
        let current = weekly(120, 80.);
        let history = [
            weekly(24, 50.),
            weekly(48, 57.5),
            weekly(72, 65.),
            weekly(96, 72.5),
        ];
        let remaining =
            |samples: &[Limit]| match quota_forecast(&current, samples, current.observed).pace {
                Pace::OnTrack {
                    remaining_at_reset_pct,
                } => remaining_at_reset_pct,
                other => panic!("expected to stay within quota, got {other:?}"),
            };
        let dense = remaining(&history);
        assert!((4.0..5.1).contains(&dense));
        // A sparse log representing the same changes must yield the same result.
        assert!((remaining(&history[..1]) - dense).abs() < 1e-8);
    }

    #[test]
    fn recent_acceleration_can_reverse_a_safe_window_average() {
        let current = weekly(120, 60.);
        let prev = weekly(108, 30.);
        assert!(matches!(
            quota_forecast(&current, &[], current.observed).pace,
            Pace::OnTrack { .. }
        ));
        let r = quota_forecast(&current, &[prev], current.observed);
        assert!(
            matches!(r.pace, Pace::Fast { until_exhaustion: t } if (27..31).contains(&(t.as_secs()/3600)))
        );
    }

    #[test]
    fn small_reset_time_differences_do_not_erase_the_recent_rate() {
        let current = weekly(120, 60.);
        let prev = weekly(108, 30.);
        let forecast = |history: &[Limit]| quota_forecast(&current, history, current.observed);
        let matched = forecast(std::slice::from_ref(&prev));
        assert_ne!(matched, forecast(&[]));
        for offset in [-3, -1, 1, 3] {
            let jitter = Limit {
                reset: prev.reset.map(|t| t + offset),
                ..prev.clone()
            };
            assert_eq!(forecast(&[jitter]), matched);
        }
        let separate = Limit {
            reset: prev.reset.map(|t| t + 60),
            ..prev
        };
        assert_eq!(forecast(&[separate]), forecast(&[]));
    }

    #[test]
    fn use_only_matching_prior_readings_and_count_down_from_the_observation() {
        let current = weekly(4, 25.);
        let history = [
            weekly(-1, 90.),
            Limit {
                reset: Some(169 * HOUR),
                ..weekly(2, 24.)
            },
            Limit {
                minutes: Some(300),
                ..weekly(3, 10.)
            },
            weekly(3, f64::NAN),
            current.clone(),
            weekly(5, 95.),
        ];
        let r = quota_forecast(&current, &history, current.observed + 60);
        assert_eq!(
            r.pace,
            Pace::Fast {
                until_exhaustion: Duration::from_secs(12 * 3600 - 60)
            }
        );
        assert_eq!(
            quota_forecast(&current, &history, current.observed + 901).pace,
            Pace::Unavailable
        );
        assert_eq!(
            quota_forecast(&current, &history, current.observed - 1).pace,
            Pace::Unavailable
        );
        assert_eq!(
            quota_forecast(&weekly(168, 25.), &history, 168 * HOUR).pace,
            Pace::Unavailable
        );
    }

    #[test]
    fn duplicate_samples_and_corrections_do_not_inflate_spending() {
        let current = weekly(120, 80.);
        let prior = weekly(96, 80.);
        let once = quota_forecast(&current, std::slice::from_ref(&prior), current.observed);
        let repeated = quota_forecast(
            &current,
            &[prior.clone(), prior, weekly(108, 82.)],
            current.observed,
        );
        assert_eq!(once, repeated);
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
