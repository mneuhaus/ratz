// Ratz, GPL-3.0-only. See LICENSE.
//! What part of the night the chart shows, and the arithmetic of zooming and panning it.
//!
//! Kept apart from the window so it can be tested without opening one: the mouse handlers and
//! the screenshot environment variables both go through these methods.

/// Unix seconds. Every time in the chart is one of these.
pub type Seconds = f64;

/// The shortest window the chart zooms to: about two minutes, where the breathing flow is a
/// waveform rather than an envelope.
pub const MIN_WINDOW: Seconds = 120.0;

/// The visible time window inside the night it belongs to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// The whole night: the chart never shows anything outside it.
    pub span: (Seconds, Seconds),
    pub from: Seconds,
    pub to: Seconds,
}

impl Viewport {
    /// A viewport showing the whole night. An empty or backwards span becomes one minute wide
    /// so nothing downstream divides by zero.
    pub fn whole(span: (Seconds, Seconds)) -> Viewport {
        let (from, to) = if span.1 - span.0 >= 1.0 {
            span
        } else {
            (span.0, span.0 + 60.0)
        };
        Viewport {
            span: (from, to),
            from,
            to,
        }
    }

    pub fn window(&self) -> Seconds {
        self.to - self.from
    }

    pub fn whole_night(&self) -> bool {
        self.from <= self.span.0 && self.to >= self.span.1
    }

    /// Where a time sits in the window, 0 at the left edge and 1 at the right.
    pub fn fraction_of(&self, at: Seconds) -> f64 {
        (at - self.from) / self.window()
    }

    /// The time at a fraction of the window.
    pub fn time_at(&self, fraction: f64) -> Seconds {
        self.from + fraction * self.window()
    }

    /// Zooms by `factor` (above 1 zooms in) and keeps the time under `anchor` — a fraction of
    /// the window — where it is.
    pub fn zoom(&mut self, factor: f64, anchor: f64) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let anchor = anchor.clamp(0.0, 1.0);
        let at = self.time_at(anchor);
        let longest = (self.span.1 - self.span.0).max(MIN_WINDOW);
        let window = (self.window() / factor).clamp(MIN_WINDOW.min(longest), longest);
        self.from = at - anchor * window;
        self.to = self.from + window;
        self.clamp();
    }

    /// Moves the window by `seconds` without changing its width.
    pub fn pan(&mut self, seconds: Seconds) {
        if !seconds.is_finite() {
            return;
        }
        self.from += seconds;
        self.to += seconds;
        self.clamp();
    }

    /// Moves the window by a share of its own width.
    pub fn pan_fraction(&mut self, fraction: f64) {
        self.pan(self.window() * fraction);
    }

    /// Shows a window of `seconds` starting at `from`, as far as the night allows.
    pub fn show(&mut self, from: Seconds, seconds: Seconds) {
        let longest = (self.span.1 - self.span.0).max(MIN_WINDOW);
        let window = seconds.clamp(MIN_WINDOW.min(longest), longest);
        self.from = from;
        self.to = from + window;
        self.clamp();
    }

    pub fn reset(&mut self) {
        self.from = self.span.0;
        self.to = self.span.1;
    }

    /// Keeps the window inside the night, sliding rather than shrinking it.
    fn clamp(&mut self) {
        let window = self.window();
        if window >= self.span.1 - self.span.0 {
            self.reset();
            return;
        }
        if self.from < self.span.0 {
            self.from = self.span.0;
            self.to = self.from + window;
        }
        if self.to > self.span.1 {
            self.to = self.span.1;
            self.from = self.to - window;
        }
    }
}

/// Grid steps for the time axis, in seconds: the largest that still leaves a readable number of
/// lines across the window.
const TIME_STEPS: [f64; 14] = [
    10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0, 7200.0, 10800.0, 21600.0,
    43200.0,
];

/// The time between two grid lines for a window, aiming at about `target` lines.
pub fn time_step(window_seconds: f64, target: f64) -> f64 {
    let wanted = window_seconds / target.max(1.0);
    *TIME_STEPS
        .iter()
        .find(|step| **step >= wanted)
        .unwrap_or(&TIME_STEPS[TIME_STEPS.len() - 1])
}

/// How many grid values a lane aims for.
const WANTED_TICKS: usize = 3;

/// Two or three quiet values for a lane's own scale, rounded to something a person reads.
///
/// The step is chosen by what it produces rather than by arithmetic alone: of the usual round
/// steps, the one whose values land closest to [`WANTED_TICKS`] inside the range wins, and the
/// larger step wins a tie, so a lane never fills up with lines.
pub fn value_ticks(low: f64, high: f64) -> Vec<f64> {
    if !low.is_finite() || !high.is_finite() || high <= low {
        return Vec::new();
    }
    let span = high - low;
    let magnitude = 10f64.powf((span / WANTED_TICKS as f64).log10().floor());
    let mut best: Option<(usize, f64, Vec<f64>)> = None;
    for factor in [1.0, 2.0, 2.5, 5.0, 10.0, 20.0] {
        let step = factor * magnitude;
        let ticks = steps_in(low, high, step);
        if ticks.is_empty() {
            continue;
        }
        let miss = ticks.len().abs_diff(WANTED_TICKS);
        let better = match &best {
            None => true,
            Some((best_miss, best_step, _)) => miss < *best_miss
                || (miss == *best_miss && step > *best_step),
        };
        if better {
            best = Some((miss, step, ticks));
        }
    }
    best.map(|(_, _, ticks)| ticks).unwrap_or_default()
}

/// The multiples of `step` inside `[low, high]`, at most five.
fn steps_in(low: f64, high: f64, step: f64) -> Vec<f64> {
    if step <= 0.0 || !step.is_finite() {
        return Vec::new();
    }
    let mut ticks = Vec::new();
    let mut value = (low / step).ceil() * step;
    while value <= high + step * 1e-9 && ticks.len() < 5 {
        // -0.0 prints as "-0"; fold it onto zero.
        ticks.push(if value == 0.0 { 0.0 } else { value });
        value += step;
    }
    ticks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn night() -> Viewport {
        // Eight hours.
        Viewport::whole((0.0, 28_800.0))
    }

    #[test]
    fn a_fresh_viewport_shows_the_whole_night() {
        let view = night();
        assert!(view.whole_night());
        assert_eq!(view.window(), 28_800.0);
        assert_eq!(view.fraction_of(14_400.0), 0.5);
        assert_eq!(view.time_at(0.25), 7_200.0);
    }

    #[test]
    fn zooming_keeps_the_time_under_the_cursor() {
        let mut view = night();
        let under_cursor = view.time_at(0.3);
        view.zoom(4.0, 0.3);
        assert!((view.window() - 7_200.0).abs() < 1e-9);
        assert!((view.time_at(0.3) - under_cursor).abs() < 1e-6);
        // And again, from the zoomed state.
        let under_cursor = view.time_at(0.7);
        view.zoom(4.0, 0.7);
        assert!((view.window() - 1_800.0).abs() < 1e-9);
        assert!((view.time_at(0.7) - under_cursor).abs() < 1e-6);
    }

    #[test]
    fn zooming_stops_at_two_minutes_and_at_the_whole_night() {
        let mut view = night();
        for _ in 0..40 {
            view.zoom(2.0, 0.5);
        }
        assert_eq!(view.window(), MIN_WINDOW);
        for _ in 0..40 {
            view.zoom(0.5, 0.5);
        }
        assert!(view.whole_night());
        assert_eq!(view.window(), 28_800.0);
    }

    #[test]
    fn panning_slides_the_window_and_stops_at_the_edges() {
        let mut view = night();
        view.zoom(8.0, 0.5);
        let window = view.window();
        view.pan(-100_000.0);
        assert_eq!(view.from, 0.0);
        assert!((view.window() - window).abs() < 1e-9);
        view.pan(100_000.0);
        assert_eq!(view.to, 28_800.0);
        assert!((view.window() - window).abs() < 1e-9);
    }

    #[test]
    fn a_short_night_still_has_a_usable_window() {
        let mut view = Viewport::whole((500.0, 500.0));
        assert_eq!(view.window(), 60.0);
        view.zoom(100.0, 0.5);
        assert!(view.window() >= 60.0);
    }

    #[test]
    fn showing_a_window_clamps_it_into_the_night() {
        let mut view = night();
        view.show(3_600.0, 1_800.0);
        assert_eq!((view.from, view.to), (3_600.0, 5_400.0));
        // Past the end: the window slides back rather than shrinking.
        view.show(28_000.0, 1_800.0);
        assert_eq!(view.to, 28_800.0);
        assert!((view.window() - 1_800.0).abs() < 1e-9);
        // Wider than the night: the whole night.
        view.show(0.0, 100_000.0);
        assert!(view.whole_night());
    }

    #[test]
    fn the_time_step_keeps_the_grid_readable() {
        assert_eq!(time_step(28_800.0, 8.0), 3_600.0);
        assert_eq!(time_step(1_800.0, 6.0), 300.0);
        assert_eq!(time_step(120.0, 6.0), 30.0);
    }

    #[test]
    fn value_ticks_are_round_numbers_inside_the_range() {
        assert_eq!(value_ticks(0.0, 100.0), vec![0.0, 50.0, 100.0]);
        // A pressure lane whose range is narrow: three lines rather than one lonely one.
        assert_eq!(value_ticks(6.1, 13.9), vec![7.5, 10.0, 12.5]);
        // An oxygen lane.
        assert_eq!(value_ticks(89.0, 100.0), vec![90.0, 95.0, 100.0]);
        assert!(value_ticks(1.0, 1.0).is_empty());
        assert!(value_ticks(f64::NAN, 1.0).is_empty());
        // Whatever the range, a lane never fills up with lines.
        for (low, high) in [(0.0, 7.0), (-120.0, 120.0), (48.0, 101.0), (0.0, 0.4)] {
            let ticks = value_ticks(low, high);
            assert!(ticks.len() <= 5, "{low}..{high} gave {ticks:?}");
            for tick in ticks {
                assert!((low..=high).contains(&tick), "{tick} outside {low}..{high}");
            }
        }
    }
}
