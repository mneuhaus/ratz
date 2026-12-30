//! Comparing two prescription periods.
//!
//! Ported from OSCAR 2.2.0 (commit 60c553ba), GPL 3:
//! `oscar/SleepLib/insights.cpp`: `pooledAhi()`, `pooledAhiError()`, `tCritical95()`,
//! `compareRxPeriods()`; `oscar/SleepLib/insights.h`: `struct NightCount`,
//! `struct RxComparison`, `enum class ChangeLabel`, `kRxMinNights`, `kMinAhiChange`.
//! Design note: `Notes/Design/2026-10-17-therapy-insights-prd.md`.
//! Credit: The OSCAR Team.

use serde::Serialize;

/// Minimum nights per period before comparing.
pub const RX_MIN_NIGHTS: usize = 5;
/// A difference in AHI smaller than this either way is reported as little or no change.
pub const MIN_AHI_CHANGE: f64 = 1.0;

/// One night of a period: how many events it had and how long the mask was on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NightCount {
    pub events: f64,
    pub hours: f64,
}

/// What the comparison says about the change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeLabel {
    /// Not enough nights to compare.
    NoComparison,
    /// The whole interval sits inside plus or minus [`MIN_AHI_CHANGE`].
    Within,
    /// The interval is clear of zero, downwards.
    Lower,
    /// The interval is clear of zero, upwards.
    Higher,
    /// The interval includes zero and reaches [`MIN_AHI_CHANGE`].
    Unclear,
}

/// Pooled AHI before and after a settings change, with a 95 % interval of the difference.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct RxComparison {
    /// `false` when either period is too short.
    pub valid: bool,
    /// Total events divided by total hours, before.
    pub ahi_before: f64,
    /// Total events divided by total hours, after.
    pub ahi_after: f64,
    /// Lower end of the 95 % interval of `ahi_after - ahi_before`.
    pub ci_low: f64,
    /// Upper end of that interval.
    pub ci_high: f64,
    pub label: ChangeLabel,
    /// Nights counted in each period.
    pub nights_before: usize,
    pub nights_after: usize,
}

impl Default for RxComparison {
    fn default() -> Self {
        RxComparison {
            valid: false,
            ahi_before: 0.0,
            ahi_after: 0.0,
            ci_low: 0.0,
            ci_high: 0.0,
            label: ChangeLabel::NoComparison,
            nights_before: 0,
            nights_after: 0,
        }
    }
}

/// Events over hours across `nights`; 0 when there are no hours.
pub fn pooled_ahi(nights: &[NightCount]) -> f64 {
    let mut events = 0.0;
    let mut hours = 0.0;
    for night in nights {
        events += night.events;
        hours += night.hours;
    }
    if hours > 0.0 { events / hours } else { 0.0 }
}

/// Standard error of the pooled AHI, with the nights as the sample.
///
/// A night's residual is its events minus what the period's AHI gives for its hours. The
/// residuals sum to zero, and their spread says how far the pooled AHI could be off.
pub fn pooled_ahi_error(nights: &[NightCount], ahi: f64) -> f64 {
    let count = nights.len();
    let mut hours = 0.0;
    let mut squares = 0.0;
    for night in nights {
        let residual = night.events - ahi * night.hours;
        squares += residual * residual;
        hours += night.hours;
    }
    if count < 2 || hours <= 0.0 {
        return 0.0;
    }
    (squares * count as f64 / (count - 1) as f64).sqrt() / hours
}

/// The two-sided 95 % point of Student's t with `df` degrees of freedom (df >= 2).
///
/// A Cornish-Fisher series around the normal value: within 0.01 of the tables from df = 4 up,
/// slightly low below that (4.17 against 4.30 at df = 2), which only matters with three nights.
pub fn t_critical_95(df: f64) -> f64 {
    let z = 1.959964;
    let z3 = z * z * z;
    let z5 = z3 * z * z;
    let z7 = z5 * z * z;
    z + (z3 + z) / (4.0 * df)
        + (5.0 * z5 + 16.0 * z3 + 3.0 * z) / (96.0 * df * df)
        + (3.0 * z7 + 19.0 * z5 + 17.0 * z3 - 15.0 * z) / (384.0 * df * df * df)
}

/// Compares the pooled AHI of `after` with `before`.
///
/// Each period's AHI gets t limits on the log scale (an AHI cannot go below 0 and its error
/// grows with its size, so the limits reach further up than down), and the two sets combine
/// into limits of the difference by Zou and Donner's MOVER method.
pub fn compare_rx_periods(
    before: &[NightCount],
    after: &[NightCount],
    min_nights: usize,
) -> RxComparison {
    let mut result = RxComparison {
        nights_before: before.len(),
        nights_after: after.len(),
        ..RxComparison::default()
    };
    // The spread of fewer nights is too uncertain to use.
    let min_nights = min_nights.max(3);
    if before.len() < min_nights || after.len() < min_nights {
        return result;
    }
    result.ahi_before = pooled_ahi(before);
    result.ahi_after = pooled_ahi(after);
    let change = result.ahi_after - result.ahi_before;

    let limits = |nights: &[NightCount], ahi: f64| -> (f64, f64) {
        let factor = if ahi > 0.0 {
            (t_critical_95((nights.len() - 1) as f64) * pooled_ahi_error(nights, ahi) / ahi).exp()
        } else {
            1.0
        };
        (ahi / factor, ahi * factor)
    };
    let (low_before, high_before) = limits(before, result.ahi_before);
    let (low_after, high_after) = limits(after, result.ahi_after);
    result.ci_low = change
        - (result.ahi_after - low_after).hypot(high_before - result.ahi_before);
    result.ci_high =
        change + (high_after - result.ahi_after).hypot(result.ahi_before - low_before);

    result.valid = true;
    result.label = if result.ci_low > -MIN_AHI_CHANGE && result.ci_high < MIN_AHI_CHANGE {
        ChangeLabel::Within
    } else if result.ci_high < 0.0 {
        ChangeLabel::Lower
    } else if result.ci_low > 0.0 {
        ChangeLabel::Higher
    } else {
        ChangeLabel::Unclear
    };
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nights(events: &[f64]) -> Vec<NightCount> {
        events
            .iter()
            .map(|e| NightCount {
                events: *e,
                hours: 8.0,
            })
            .collect()
    }

    #[test]
    fn too_few_nights_gives_no_comparison() {
        let result = compare_rx_periods(&nights(&[40.0, 40.0]), &nights(&[8.0, 8.0]), RX_MIN_NIGHTS);
        assert!(!result.valid);
        assert_eq!(result.label, ChangeLabel::NoComparison);
    }

    #[test]
    fn a_clear_improvement_is_labelled_lower() {
        let before = nights(&[48.0, 40.0, 56.0, 44.0, 52.0]);
        let after = nights(&[8.0, 12.0, 4.0, 8.0, 8.0]);
        let result = compare_rx_periods(&before, &after, RX_MIN_NIGHTS);
        assert!(result.valid);
        assert!((result.ahi_before - 6.0).abs() < 0.001);
        assert!((result.ahi_after - 1.0).abs() < 0.001);
        assert!(result.ci_high < 0.0);
        assert_eq!(result.label, ChangeLabel::Lower);
    }

    #[test]
    fn identical_periods_are_within_the_noise() {
        let before = nights(&[16.0, 16.0, 16.0, 16.0, 16.0]);
        let after = nights(&[16.0, 16.0, 16.0, 16.0, 16.0]);
        let result = compare_rx_periods(&before, &after, RX_MIN_NIGHTS);
        assert_eq!(result.label, ChangeLabel::Within);
        assert_eq!(result.ci_low, 0.0);
        assert_eq!(result.ci_high, 0.0);
    }

    #[test]
    fn a_noisy_small_change_is_unclear() {
        let before = nights(&[8.0, 40.0, 16.0, 56.0, 24.0]);
        let after = nights(&[48.0, 8.0, 32.0, 16.0, 40.0]);
        let result = compare_rx_periods(&before, &after, RX_MIN_NIGHTS);
        assert!(result.valid);
        assert!(result.ci_low < 0.0 && result.ci_high > 0.0);
        assert_eq!(result.label, ChangeLabel::Unclear);
    }

    #[test]
    fn pooled_figures_match_the_definition() {
        let sample = vec![
            NightCount { events: 10.0, hours: 5.0 },
            NightCount { events: 20.0, hours: 5.0 },
        ];
        assert_eq!(pooled_ahi(&sample), 3.0);
        // Residuals are -5 and +5 over ten hours: sqrt(50 * 2 / 1) / 10.
        assert!((pooled_ahi_error(&sample, 3.0) - (100.0f64).sqrt() / 10.0).abs() < 1e-12);
        assert_eq!(pooled_ahi(&[]), 0.0);
        assert_eq!(pooled_ahi_error(&sample[..1], 2.0), 0.0);
    }

    #[test]
    fn t_values_track_the_tables() {
        assert!((t_critical_95(4.0) - 2.776).abs() < 0.01);
        assert!((t_critical_95(10.0) - 2.228).abs() < 0.01);
        assert!((t_critical_95(30.0) - 2.042).abs() < 0.01);
    }
}
