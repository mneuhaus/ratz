// Ratz, GPL-3.0-only. See LICENSE.
//! Sixty nights made up in code, so the window can be shown and photographed without anybody's
//! data.
//!
//! Nothing here is read from a file and nothing is modelled on a real recording: every curve
//! comes out of a few sine waves and one small deterministic noise function, and every figure is
//! counted from what was generated, so the sentences, the tiles and the marks agree. The dates
//! are obviously made up — the first days of 2001 — and the nights differ from one another, so
//! choosing another one in the list really shows another night.
//!
//! The sentences above the chart are written by [`ratz_core::brief`] from facts built here, and
//! the trend by [`ratz_core::trend`], so the demonstration goes through the same code the real
//! data does rather than around it.

use std::sync::Arc;

use chrono::{Days, NaiveDate, NaiveTime};
use ratz_core::mat::Stage;
use ratz_core::prisma_events::{Mode, SoftPap};
use ratz_core::{Baseline, Baselines, DenseHour, Lang, NightFacts, Setup, TrendNight};

use crate::fmt;
use crate::model::figures;
use crate::model::{
    Bracket, EventMark, LaneInput, NightModel, NightRow, Samples, Shade, StageRow, StageSpan,
    Tile, lanes,
};
use crate::state::Extra;
use crate::theme::Ink;
use crate::tr;
use crate::viewport::Seconds;

/// The newest night the demonstration shows, well away from any real recording.
const LAST_NIGHT: &str = "2001-03-02";
/// How many nights there are.
const NIGHTS: u64 = 60;
/// Nights older than this many back have no curves on the card, only the device's own summary.
const STATISTICS_BEFORE: u64 = 36;
/// One night in the middle of the raw stretch whose card was write-protected.
const WRITE_PROTECTED: u64 = 11;
/// The night whose events crowd into one hour.
const CROWDED: u64 = 6;
/// The night the pressure range was changed, counted back from the newest.
const SETTINGS_CHANGED: u64 = 28;

const EARLY_RANGE: (f64, f64) = (6.0, 10.0);
const LATER_RANGE: (f64, f64) = (7.5, 12.5);

fn last_night() -> NaiveDate {
    LAST_NIGHT.parse().unwrap_or_default()
}

/// The date of the night `back` nights before the newest one.
fn date_of(back: u64) -> NaiveDate {
    last_night()
        .checked_sub_days(Days::new(back))
        .unwrap_or_else(last_night)
}

/// How far back a date is, when it is one of the demonstration nights at all.
fn back_of(date: NaiveDate) -> Option<u64> {
    let days = (last_night() - date).num_days();
    (0..NIGHTS as i64).contains(&days).then_some(days as u64)
}

/// A smooth, repeatable pseudo-noise in `-1..1`; no randomness, so every screenshot matches.
fn wobble(t: f64, seed: f64) -> f64 {
    ((t * 0.0131 + seed).sin() * 43_758.545).sin()
}

/// One repeatable number per night, in `0..1`.
fn per_night(back: u64, seed: f64) -> f64 {
    (((back as f64 * 12.9898 + seed * 78.233).sin() * 43_758.545).sin() + 1.0) / 2.0
}

/// Whether the night `back` nights ago has curves on the card.
fn has_curves(back: u64) -> bool {
    back < STATISTICS_BEFORE && back != WRITE_PROTECTED
}

fn has_ring(back: u64) -> bool {
    has_curves(back) && back % 3 != 1 && back < 20
}

fn has_mat(back: u64) -> bool {
    has_curves(back) && back.is_multiple_of(2) && back < 20
}

/// Hours with the mask on.
fn hours_of(back: u64) -> f64 {
    5.6 + per_night(back, 1.0) * 3.4
}

/// Roughly how often events should come on a night, which is what the generator aims at. The
/// nights before the settings change sit a little higher than the ones after it.
fn wanted_rate(back: u64) -> f64 {
    let base = if back > SETTINGS_CHANGED { 7.4 } else { 3.1 };
    let rate = base + per_night(back, 2.0) * base * 0.9;
    if back == CROWDED { 13.5 } else { rate }
}

/// Events per hour, counted from the marks the night really has. The list, the trend, the
/// figures above the chart and the sentences all read this, so none of them can disagree.
fn rate_of(back: u64) -> f64 {
    let hours = hours_of(back);
    if hours <= 0.0 {
        return 0.0;
    }
    let counts = counts_of(back);
    (counts.0 + counts.1) as f64 / hours
}

/// The mask-on stretches of a night: two sessions with a short break, or one when it is short.
fn spans_of(back: u64) -> Vec<(f64, f64)> {
    let total = hours_of(back) * 3600.0;
    if hours_of(back) > 6.5 {
        vec![
            (0.0, total * 0.45),
            (total * 0.45 + 900.0, total + 900.0),
        ]
    } else {
        vec![(0.0, total)]
    }
}

/// How many events of each column a night has. Counted the same way wherever it is asked for.
fn counts_of(back: u64) -> (usize, usize, usize) {
    events(0.0, back, &spans_of(back)).1
}

/// The pressure range the machine was set to that night.
fn range_of(back: u64) -> (f64, f64) {
    if back >= SETTINGS_CHANGED {
        EARLY_RANGE
    } else {
        LATER_RANGE
    }
}

fn setup_of(back: u64) -> Setup {
    let (low, high) = range_of(back);
    Setup {
        mode: Mode::ApapStandard,
        pressure_min: Some(low),
        pressure_max: Some(high),
        soft_pap: Some(SoftPap::Standard),
    }
}

/// The list on the left: sixty nights, the newest at the top.
pub fn rows() -> Vec<NightRow> {
    (0..NIGHTS)
        .map(|back| {
            let date = date_of(back);
            NightRow {
                date,
                label: fmt::night_label(date),
                month: fmt::month_label(date),
                hours: hours_of(back),
                events_per_hour: rate_of(back),
                cpap: true,
                ring: has_ring(back),
                mat: has_mat(back),
                raw: has_curves(back),
            }
        })
        .collect()
}

/// Every night on one date axis, built by the core from the same figures the list shows.
pub fn trend(lang: Lang) -> ratz_core::Trend {
    let nights = (0..NIGHTS)
        .map(|back| TrendNight {
            date: date_of(back),
            events_per_hour: rate_of(back),
            hours: hours_of(back),
            events: rate_of(back) * hours_of(back),
            exact_hours: hours_of(back),
            statistics_only: !has_curves(back),
            ring: has_ring(back),
            mat: has_mat(back),
            setup: Some(setup_of(back)),
            rolling: None,
        })
        .collect();
    ratz_core::trend::build(nights, lang)
}

/// The newest night, which is the one the window opens on.
pub fn newest() -> NaiveDate {
    last_night()
}

/// The night whose events crowd into one hour, so the brief and the bracket have something to
/// say. The headless window tests choose it by name rather than by counting days.
#[cfg(test)]
pub fn crowded_night() -> NaiveDate {
    date_of(CROWDED)
}

/// The night the card was write-protected on: figures, no curves.
#[cfg(test)]
pub fn write_protected_night() -> NaiveDate {
    date_of(WRITE_PROTECTED)
}

/// One night, ready to draw. A date that is not one of the demonstration nights gives the
/// newest one, so nothing can ask for a night that does not exist.
pub fn night(date: NaiveDate, extra: &[Extra]) -> NightModel {
    let back = back_of(date).unwrap_or(0);
    if has_curves(back) {
        full_night(date, back, extra)
    } else {
        statistics_night(date, back)
    }
}

/// Unix seconds of a night's start: the evening of its date at 22:30. The demonstration's times
/// are built straight from the wall clock, so UTC prints them back unchanged.
fn origin(date: NaiveDate) -> Seconds {
    let at = date.and_time(NaiveTime::from_hms_opt(22, 30, 0).unwrap_or_default());
    at.and_utc().timestamp() as Seconds
}

/// A night with everything on it.
fn full_night(date: NaiveDate, back: u64, extra: &[Extra]) -> NightModel {
    let origin = origin(date);
    let hours = hours_of(back);
    let total = hours * 3600.0;
    let spans = spans_of(back);
    let mask_on: Vec<(Seconds, Seconds)> = spans
        .iter()
        .map(|(from, to)| (origin + from, origin + to))
        .collect();
    let (low, high) = range_of(back);

    let mut input = LaneInput::empty();
    input.stages = if has_mat(back) { stages(origin, back) } else { Vec::new() };
    let (marks, counts) = events(origin, back, &spans);
    input.ahi = ahi_curve(origin, &marks, spans.last().map_or(total, |(_, to)| *to));
    input.pressure_limits = (Some(low), Some(high));
    input.relief_apart = true;
    for (from, to) in &spans {
        let seconds = to - from;
        let t0 = origin + from;
        // The regulated level: a staircase that settles for a while and then moves.
        input.set_pressure.push(uniform(t0, 1.0, seconds, |t| {
            let step = ((t / 1500.0).sin() * 1.6 + (t / 5400.0).sin() * 1.4).round() * 0.5;
            (low + 1.0 + step).clamp(low, high)
        }));
        // The relief level sits a fixed step under it.
        input.exhale_pressure.push(uniform(t0, 1.0, seconds, |t| {
            let step = ((t / 1500.0).sin() * 1.6 + (t / 5400.0).sin() * 1.4).round() * 0.5;
            (low + 1.0 + step - 2.5).clamp(low - 2.5, high)
        }));
        // What arrives at the mask: the same, with the breath swing and some overshoot.
        input.measured_pressure.push(uniform(t0, 2.0, seconds, |t| {
            let step = ((t / 1500.0).sin() * 1.6 + (t / 5400.0).sin() * 1.4).round() * 0.5;
            let breath = (t * std::f64::consts::TAU / 4.3).sin();
            (low + 1.0 + step - 1.25 + breath * 1.6 + wobble(t, 7.0) * 0.3).max(0.0)
        }));
        input.leak.push(uniform(t0, 1.0, seconds, |t| {
            let drift = (t / 2_400.0).sin() * 2.2 + (t / 640.0).sin() * 0.8;
            (5.0 + drift + wobble(t, 1.0) * 1.6 + wobble(t * 7.3, 11.0) * 0.9).max(0.0)
        }));
        input.minute_volume.push(uniform(t0, 1.0, seconds, |t| {
            (98.0 + (t / 700.0).sin() * 26.0 + wobble(t, 8.0) * 18.0).clamp(0.0, 255.0)
        }));
        input.flow.push(uniform(t0, 0.2, seconds, |t| {
            // About fourteen breaths a minute, with a slowly changing depth and rate. The rate
            // has to drift: a breath of exactly the same length every time beats against the
            // pixel columns of the zoomed-out view and draws a pattern that is not in the data.
            let depth = 28.0 + (t / 600.0).sin() * 6.0;
            let phase = t * std::f64::consts::TAU / 4.3
                + (t / 240.0).sin() * 3.1
                + (t / 37.0).sin() * 0.6;
            let breath = phase.sin();
            breath * depth * (1.0 + 0.35 * breath.abs()) + wobble(t, 2.0) * 2.0
        }));
    }

    let drop_at = drops_of(back);
    if has_ring(back) {
        input.spo2 = Some(points(origin, 4.0, total, |t| {
            let base = 96.3 + (t / 2_400.0).sin() * 0.8 + wobble(t * 3.1, 12.0) * 0.9;
            (base - dip(t, &drop_at)).clamp(80.0, 100.0).round()
        }));
        input.ring_pulse = Some(points(origin, 4.0, total, |t| {
            (62.0 + (t / 1500.0).sin() * 7.0 + wobble(t, 3.0) * 2.5).round()
        }));
        input.movement = Some(points(origin, 4.0, total, |t| {
            // Mostly still, with a turn every so often: a slow gate decides when there is any
            // movement at all, and the noise decides how much.
            let gate = ((t / 540.0).sin() * 0.5 + 0.5).powi(4);
            let noise = wobble(t, 4.0) * 0.5 + 0.5;
            if noise * gate < 0.42 {
                0.0
            } else {
                (noise * 55.0).round()
            }
        }));
        input.spo2_drops = drop_spans(origin, total, &drop_at);
    }
    if has_mat(back) {
        input.mat_pulse = Some(points(origin, 60.0, total, |t| {
            (61.0 + (t / 1500.0).sin() * 6.0).round()
        }));
    }

    let scored: Vec<chrono::NaiveDateTime> = marks
        .iter()
        .filter(|mark| mark.row == 0)
        .filter_map(|mark| chrono::DateTime::from_timestamp(mark.from as i64, 0))
        .map(|at| at.naive_utc())
        .collect();
    let dense = ratz_core::brief::dense_hour(&scored, 60);
    input.dense_hour = dense.filter(DenseHour::notable).map(|dense| Bracket {
        from: dense.from.and_utc().timestamp() as Seconds,
        to: dense.to.and_utc().timestamp() as Seconds,
        label: if crate::i18n::german() {
            format!("{} von {}", dense.events, dense.total)
        } else {
            format!("{} of {}", dense.events, dense.total)
        },
    });
    input.marks = marks;

    // Every figure in the tiles and the sentences is read off the curves the chart draws, so
    // a demonstration screenshot cannot say one thing and show another.
    let median_of = |samples: &[Samples]| -> Option<f64> {
        let mut values: Vec<f64> = samples.iter().flat_map(Samples::values).collect();
        if values.is_empty() {
            return None;
        }
        values.sort_by(f64::total_cmp);
        Some(values[values.len() / 2])
    };
    let set_median = median_of(&input.set_pressure);
    let share_at_max = median_of(&input.set_pressure).map(|_| {
        let values: Vec<f64> = input.set_pressure.iter().flat_map(Samples::values).collect();
        let at_max = values.iter().filter(|v| **v >= high - 0.2).count();
        at_max as f64 / values.len().max(1) as f64
    });
    let leak_median = median_of(&input.leak);
    let rate = (counts.0 + counts.1) as f64 / hours;
    let obstructive = counts.0 as f64 / hours;
    let central = counts.1 as f64 / hours;
    let spo2: Vec<f64> = input.spo2.iter().flat_map(Samples::values).collect();
    let oxygen = (!spo2.is_empty()).then(|| {
        let mut sorted = spo2.clone();
        sorted.sort_by(f64::total_cmp);
        let under_90 = spo2.iter().filter(|v| **v < 90.0).count() as f64 * 4.0 / 60.0;
        ratz_core::brief::OxygenFacts {
            median: Some(sorted[sorted.len() / 2] as u16),
            lowest: Some(sorted[0] as u16),
            minutes_below_90: under_90,
            drops: drop_at.len(),
        }
    });
    let stage_minutes = |stage: Stage| -> f64 {
        input
            .stages
            .iter()
            .filter(|span| span.stage == stage)
            .map(|span| (span.to - span.from) / 60.0)
            .sum()
    };
    let sleep = has_mat(back).then(|| ratz_core::brief::SleepFacts {
        asleep_minutes: stage_minutes(Stage::Light)
            + stage_minutes(Stage::Deep)
            + stage_minutes(Stage::Rem),
        rem_minutes: stage_minutes(Stage::Rem),
        deep_minutes: stage_minutes(Stage::Deep),
    });
    let facts = NightFacts {
        statistics_only: false,
        raw_remnant: false,
        leak_median,
        hours,
        sessions: spans.len(),
        span: Some((
            chrono::DateTime::from_timestamp(mask_on[0].0 as i64, 0)
                .map(|at| at.naive_utc())
                .unwrap_or_default(),
            chrono::DateTime::from_timestamp(mask_on[mask_on.len() - 1].1 as i64, 0)
                .map(|at| at.naive_utc())
                .unwrap_or_default(),
        )),
        events: Some(counts.0 + counts.1),
        events_per_hour: Some(rate),
        obstructive_per_hour: Some(obstructive),
        central_per_hour: Some(central),
        dense_hour: dense,
        pressure_range: Some((low, high)),
        set_pressure_median: set_median,
        share_at_pressure_max: share_at_max,
        oxygen,
        sleep,
        baselines: baselines(back),
    };

    let span = (origin - 120.0, origin + total + 1200.0);
    NightModel {
        date,
        tz: chrono_tz::UTC,
        title: fmt::night_title(date),
        settings: format!(
            "{} · {}–{} hPa · {}",
            tr!("APAP (standard)", "APAP (Standard)"),
            fmt::number(low, 1),
            fmt::number(high, 1),
            tr!("softPAP standard", "softPAP Standard")
        ),
        clock_note: Some(
            tr!(
                "demonstration night, generated in code",
                "Beispielnacht, im Programm erzeugt"
            )
            .into(),
        ),
        brief: ratz_core::brief::compose(&facts, language()),
        tiles: tiles(&facts, back),
        curves: true,
        span,
        mask_on,
        lanes: lanes(input, extra),
        stage_rows: stage_rows(counts, &facts),
        kind_counts: kind_rows(counts),
        device_rows: Vec::new(),
    }
}

/// A night the card holds no curves for.
fn statistics_night(date: NaiveDate, back: u64) -> NightModel {
    let hours = hours_of(back);
    let rate = rate_of(back);
    let (low, high) = range_of(back);
    let facts = NightFacts {
        statistics_only: true,
        raw_remnant: false,
        hours,
        sessions: 0,
        events: Some((rate * hours).round() as usize),
        events_per_hour: Some(rate),
        pressure_range: Some((low, high)),
        baselines: baselines(back),
        ..NightFacts::empty()
    };
    let settings = format!(
        "{} · {}–{} hPa · {}",
        tr!("APAP (standard)", "APAP (Standard)"),
        fmt::number(low, 1),
        fmt::number(high, 1),
        tr!("softPAP standard", "softPAP Standard")
    );
    NightModel {
        date,
        tz: chrono_tz::UTC,
        title: fmt::night_title(date),
        settings: settings.clone(),
        clock_note: Some(
            tr!(
                "demonstration night, generated in code",
                "Beispielnacht, im Programm erzeugt"
            )
            .into(),
        ),
        brief: ratz_core::brief::compose(&facts, language()),
        tiles: tiles(&facts, back),
        curves: false,
        span: (origin(date), origin(date) + hours * 3600.0),
        mask_on: Vec::new(),
        lanes: Vec::new(),
        stage_rows: Vec::new(),
        kind_counts: Vec::new(),
        device_rows: vec![
            (
                tr!("Mask on", "Maske auf").to_string(),
                fmt::hours(hours),
            ),
            (
                tr!("Events an hour", "Ereignisse je Stunde").to_string(),
                fmt::number(rate, 2),
            ),
            (tr!("Settings", "Einstellungen").to_string(), settings),
        ],
    }
}

fn language() -> Lang {
    if crate::i18n::german() {
        Lang::De
    } else {
        Lang::En
    }
}

/// The medians of the fourteen nights before this one, taken over the same generated figures.
fn baselines(back: u64) -> Baselines {
    let before: Vec<u64> = ((back + 1)..(back + 15)).filter(|b| *b < NIGHTS).collect();
    let rates: Vec<f64> = before.iter().map(|b| rate_of(*b)).collect();
    let hours: Vec<f64> = before.iter().map(|b| hours_of(*b)).collect();
    let pressure: Vec<f64> = before
        .iter()
        .filter(|b| has_curves(**b))
        .map(|b| range_of(*b).0 + 1.0)
        .collect();
    let leak: Vec<f64> = before.iter().filter(|b| has_curves(**b)).map(|_| 5.0).collect();
    let oxygen: Vec<f64> = before.iter().filter(|b| has_ring(**b)).map(|_| 96.0).collect();
    let sleep: Vec<f64> = before
        .iter()
        .filter(|b| has_mat(**b))
        .map(|b| hours_of(*b) * 60.0 * 0.86)
        .collect();
    Baselines {
        events_per_hour: Baseline::of(&rates),
        hours: Baseline::of(&hours),
        set_pressure: Baseline::of(&pressure),
        leak: Baseline::of(&leak),
        oxygen: Baseline::of(&oxygen),
        sleep_minutes: Baseline::of(&sleep),
    }
}

/// Where oxygen is pulled down on one night.
fn drops_of(back: u64) -> Vec<(f64, f64, f64)> {
    let count = 4 + (per_night(back, 9.0) * 5.0) as usize;
    (0..count)
        .map(|index| {
            let at = 1_800.0 + index as f64 * 3_300.0 + per_night(back, index as f64) * 900.0;
            let length = 30.0 + per_night(back, index as f64 + 20.0) * 35.0;
            let depth = 4.0 + per_night(back, index as f64 + 40.0) * 5.0;
            (at, length, depth)
        })
        .collect()
}

/// How far oxygen is pulled down at `t`.
fn dip(t: f64, at: &[(f64, f64, f64)]) -> f64 {
    at.iter()
        .find_map(|(start, length, depth)| {
            let into = t - start;
            (into >= 0.0 && into <= *length).then(|| {
                // A smooth dip and recovery rather than a step.
                depth * (into / length * std::f64::consts::PI).sin()
            })
        })
        .unwrap_or(0.0)
}

fn drop_spans(origin: Seconds, total: f64, at: &[(f64, f64, f64)]) -> Vec<Shade> {
    at.iter()
        .filter(|(start, length, _)| *start + *length <= total)
        .map(|(start, length, _)| Shade {
            from: origin + start,
            to: origin + start + length,
        })
        .collect()
}

fn uniform(t0: Seconds, dt: f64, seconds: f64, mut value: impl FnMut(f64) -> f64) -> Samples {
    let count = (seconds / dt).max(1.0) as usize;
    Samples::Uniform {
        t0,
        dt,
        values: Arc::new((0..count).map(|i| value(i as f64 * dt)).collect()),
    }
}

fn points(t0: Seconds, dt: f64, seconds: f64, mut value: impl FnMut(f64) -> f64) -> Samples {
    let count = (seconds / dt).max(1.0) as usize;
    Samples::points(
        (0..count)
            .map(|i| {
                let t = i as f64 * dt;
                (t0 + t, value(t))
            })
            .collect(),
    )
}

/// A plausible hypnogram: a few cycles of light and deep sleep with REM towards the morning.
fn stages(origin: Seconds, back: u64) -> Vec<StageSpan> {
    const PLAN: [(f64, Stage); 18] = [
        (12.0, Stage::Awake),
        (34.0, Stage::Light),
        (28.0, Stage::Deep),
        (22.0, Stage::Light),
        (16.0, Stage::Rem),
        (6.0, Stage::Awake),
        (41.0, Stage::Light),
        (24.0, Stage::Deep),
        (18.0, Stage::Light),
        (21.0, Stage::Rem),
        (9.0, Stage::Awake),
        (37.0, Stage::Light),
        (14.0, Stage::Deep),
        (26.0, Stage::Light),
        (25.0, Stage::Rem),
        (7.0, Stage::Awake),
        (29.0, Stage::Light),
        (19.0, Stage::Rem),
    ];
    // The same shape every night would make the list look like one night sixty times over.
    let stretch = 0.82 + per_night(back, 3.0) * 0.4;
    let mut at = origin;
    PLAN.iter()
        .map(|(minutes, stage)| {
            let span = StageSpan {
                from: at,
                to: at + minutes * 60.0 * stretch,
                stage: *stage,
            };
            at = span.to;
            span
        })
        .collect()
}

/// Event marks, and how many of each column there are.
fn events(origin: Seconds, back: u64, spans: &[(f64, f64)]) -> (Vec<EventMark>, (usize, usize, usize)) {
    let end = spans.last().map_or(0.0, |(_, to)| *to);
    let crowded = back == CROWDED;
    // The crowded night puts most of its events into one hour in the middle of the night.
    let dense_from = end * 0.38;
    let dense_to = dense_from + 3_600.0;
    let mut marks = Vec::new();
    let (mut obstructive, mut central, mut quiet) = (0, 0, 0);
    let mut t = 300.0;
    let mut step = 0usize;
    let gap = 3_600.0 / wanted_rate(back).max(0.5);
    while t < end {
        let masked = spans.iter().any(|(from, to)| (*from..*to).contains(&t));
        if masked {
            let length = 11.0 + wobble(t, 5.0).abs() * 14.0;
            let (ink, row) = match step % 5 {
                0 | 3 => {
                    obstructive += 1;
                    (Ink::Obstructive, 0)
                }
                1 | 4 => {
                    central += 1;
                    (Ink::Central, 0)
                }
                _ => {
                    quiet += 1;
                    (Ink::Quiet, 1)
                }
            };
            marks.push(EventMark {
                from: origin + t,
                to: origin + t + length,
                ink,
                row,
                name: match ink {
                    Ink::Obstructive => tr!("Obstructive hypopnea", "Obstruktive Hypopnoe"),
                    Ink::Central => tr!("Central hypopnea", "Zentrale Hypopnoe"),
                    _ => tr!("Flow limitation", "Flusslimitation"),
                },
            });
            step += 1;
        }
        let inside_dense = crowded && (dense_from..dense_to).contains(&t);
        let spacing = if crowded {
            if inside_dense { 55.0 } else { gap * 3.0 }
        } else {
            gap
        };
        t += spacing * (0.35 + wobble(t, 6.0).abs() * 1.0 + wobble(t * 2.7, 13.0).abs() * 0.45);
    }
    (marks, (obstructive, central, quiet))
}

/// A rolling events-per-hour curve over the generated marks, one point a minute.
fn ahi_curve(origin: Seconds, marks: &[EventMark], end: f64) -> Vec<(Seconds, f64)> {
    let scored: Vec<Seconds> = marks
        .iter()
        .filter(|mark| mark.row == 0)
        .map(|mark| mark.to)
        .collect();
    let mut curve = Vec::new();
    let mut t = origin;
    while t <= origin + end {
        let window = t - 3600.0;
        let count = scored.iter().filter(|at| **at > window && **at <= t).count();
        let covered = ((t - origin) / 3600.0).clamp(1.0 / 60.0, 1.0);
        curve.push((t, count as f64 / covered));
        t += 60.0;
    }
    curve
}

/// The six figures above the chart, from the same facts the sentences are written from.
fn tiles(facts: &NightFacts, back: u64) -> Vec<Tile> {
    let german = crate::i18n::german();
    let lang = language();
    let number = |value: f64, decimals: usize| ratz_core::text::number(value, decimals, lang);
    let rate = facts.events_per_hour.unwrap_or(0.0);
    let (low, high) = facts.pressure_range.unwrap_or((0.0, 0.0));

    let mask = Tile::new(tr!("Mask on", "Maske auf"), fmt::hours(facts.hours))
        .with(if facts.sessions == 0 {
            tr!("the device's own count", "aus der Gerätezählung").to_string()
        } else {
            crate::fmt::sessions(facts.sessions)
        })
        .context(facts.baselines.hours, fmt::hours);

    let events = Tile::new(tr!("Events", "Ereignisse"), figures::rate(rate))
    .with(
        match (facts.obstructive_per_hour, facts.central_per_hour) {
            (Some(obstructive), Some(central)) if german => format!(
                "obstruktiv {} · zentral {}",
                number(obstructive, 1),
                number(central, 1)
            ),
            (Some(obstructive), Some(central)) => format!(
                "obstructive {} · central {}",
                number(obstructive, 1),
                number(central, 1)
            ),
            _ => tr!("the device's own count", "aus der Gerätezählung").to_string(),
        },
    )
    .context(facts.baselines.events_per_hour, figures::rate);

    let pressure = match facts.set_pressure_median {
        Some(median) => Tile::new(
            tr!("Pressure, typical", "Druck, typisch"),
            figures::pressure(median),
        )
        .with(match facts.share_at_pressure_max {
            Some(share) if german => format!(
                "{} % der Zeit an der Obergrenze {}",
                number(share * 100.0, 0),
                number(high, 1)
            ),
            Some(share) => format!(
                "{} % of the time at the upper limit of {}",
                number(share * 100.0, 0),
                number(high, 1)
            ),
            None => format!(
                "{}–{} hPa {}",
                number(low, 1),
                number(high, 1),
                tr!("set", "eingestellt")
            ),
        })
        .context(facts.baselines.set_pressure, figures::pressure),
        None => Tile::missing(tr!("Pressure, typical", "Druck, typisch")),
    };

    let leak = match facts.leak_median {
        Some(median) => Tile::new(
            tr!("Leak, typical", "Leckage, typisch"),
            figures::leak(median),
        )
        .with(if german {
            format!("95 % der Zeit unter {} l/min", number(median * 1.8, 0))
        } else {
            format!("under {} l/min for 95 % of it", number(median * 1.8, 0))
        })
        .context(facts.baselines.leak, figures::leak),
        None => Tile::missing(tr!("Leak, typical", "Leckage, typisch")),
    };

    let oxygen = match facts.oxygen {
        Some(oxygen) => {
            let median = oxygen.median.map_or("–".to_string(), |v| v.to_string());
            let lowest = oxygen.lowest.map_or("–".to_string(), |v| v.to_string());
            Tile::new(
                tr!("Oxygen, typical", "Sauerstoff, typisch"),
                format!("{median} %"),
            )
            .with(if german {
                format!("tiefster Wert {lowest} % · {} Abfälle", oxygen.drops)
            } else {
                format!("lowest {lowest} % · {} dips", oxygen.drops)
            })
            .context(facts.baselines.oxygen, figures::percent)
        }
        None => Tile::missing(tr!("Oxygen, typical", "Sauerstoff, typisch")),
    };

    let sleep = match facts.sleep {
        Some(sleep) => Tile::new(
            tr!("Sleep (mat)", "Schlaf (Matte)"),
            fmt::minutes(sleep.asleep_minutes),
        )
        .with(if german {
            format!(
                "REM {} · tief {}",
                fmt::minutes(sleep.rem_minutes),
                fmt::minutes(sleep.deep_minutes)
            )
        } else {
            format!(
                "REM {} · deep {}",
                fmt::minutes(sleep.rem_minutes),
                fmt::minutes(sleep.deep_minutes)
            )
        })
        .context(facts.baselines.sleep_minutes, fmt::minutes),
        None => Tile::missing(tr!("Sleep (mat)", "Schlaf (Matte)")),
    };

    let _ = back;
    vec![mask, events, pressure, leak, oxygen, sleep]
}

fn stage_rows(counts: (usize, usize, usize), facts: &NightFacts) -> Vec<StageRow> {
    let Some(sleep) = facts.sleep else {
        return Vec::new();
    };
    let scored = counts.0 + counts.1;
    let light = (sleep.asleep_minutes - sleep.rem_minutes - sleep.deep_minutes).max(0.0) as usize;
    [
        (tr!("light", "leicht"), light, scored * 6 / 10),
        ("REM", sleep.rem_minutes as usize, scored * 2 / 10),
        (tr!("deep", "tief"), sleep.deep_minutes as usize, scored / 10),
        (tr!("awake", "wach"), 34, scored - scored * 9 / 10),
    ]
    .into_iter()
    .map(|(stage, minutes, events)| StageRow {
        stage: stage.into(),
        minutes,
        events,
        per_hour: if minutes > 0 {
            events as f64 / minutes as f64 * 60.0
        } else {
            0.0
        },
    })
    .collect()
}

fn kind_rows(counts: (usize, usize, usize)) -> Vec<(String, usize)> {
    let mut rows = vec![
        (
            tr!("Obstructive hypopnea", "Obstruktive Hypopnoe").to_string(),
            counts.0,
        ),
        (
            tr!("Central hypopnea", "Zentrale Hypopnoe").to_string(),
            counts.1,
        ),
        (tr!("Flow limitation", "Flusslimitation").to_string(), counts.2),
        (tr!("Snoring", "Schnarchen").to_string(), 7),
        (tr!("softSTART", "softSTART").to_string(), 2),
    ];
    rows.sort_by_key(|row| std::cmp::Reverse(row.1));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_are_sixty_different_nights() {
        let rows = rows();
        assert_eq!(rows.len(), NIGHTS as usize);
        // Newest first, every date its own.
        assert_eq!(rows[0].date, last_night());
        assert!(rows.windows(2).all(|pair| pair[0].date > pair[1].date));
        // The figures really differ from night to night.
        let rates: Vec<String> = rows
            .iter()
            .map(|row| format!("{:.2}", row.events_per_hour))
            .collect();
        let unique: std::collections::BTreeSet<&String> = rates.iter().collect();
        assert!(unique.len() > 50, "only {} different rates", unique.len());
        assert!(rows.iter().any(|row| !row.raw), "some nights have no curves");
        assert!(rows.iter().any(|row| row.ring), "some nights have the ring");
        assert!(rows.iter().any(|row| row.mat), "some nights have the mat");
    }

    #[test]
    fn the_list_and_the_figures_agree_about_every_night() {
        for back in 0..NIGHTS {
            let date = date_of(back);
            let row = rows()
                .into_iter()
                .find(|row| row.date == date)
                .expect("the night is in the list");
            let model = night(date, &[]);
            // The rate the list draws its bar from is the rate the tile prints.
            let tile = &model.tiles[1].value;
            let printed = ratz_core::text::number(row.events_per_hour, 1, Lang::De);
            assert!(
                tile.starts_with(&printed) || tile.starts_with(&printed.replace(',', ".")),
                "night {date}: the list says {printed} and the tile says {tile}"
            );
            assert_eq!(fmt::hours(row.hours), model.tiles[0].value);
        }
    }

    #[test]
    fn choosing_another_night_really_shows_another_night() {
        let first = night(date_of(0), &[]);
        let other = night(date_of(7), &[]);
        assert_ne!(first.date, other.date);
        assert_ne!(first.title, other.title);
        assert_ne!(first.tiles[1].value, other.tiles[1].value);
        assert_ne!(first.span, other.span);
    }

    #[test]
    fn one_night_crowds_its_events_into_an_hour() {
        let crowded = night(date_of(CROWDED), &[]);
        let bracket = crowded
            .lanes
            .iter()
            .find_map(|lane| lane.bracket.as_ref())
            .expect("the crowded night has a densest hour");
        assert!(bracket.to > bracket.from);
        assert!(
            crowded.brief.iter().any(|s| s.contains(':')),
            "{:#?}",
            crowded.brief
        );
        // A quiet night has no bracket worth drawing.
        let quiet = night(date_of(20), &[]);
        assert!(quiet.lanes.iter().all(|lane| lane.bracket.is_none()));
    }

    #[test]
    fn a_write_protected_night_has_figures_but_no_chart() {
        let night = night(date_of(WRITE_PROTECTED), &[]);
        assert!(!night.curves);
        assert!(night.lanes.is_empty());
        assert!(!night.device_rows.is_empty());
        assert!(!night.brief.is_empty());
    }

    #[test]
    fn the_settings_change_in_the_middle_shows_up_in_the_trend() {
        let trend = trend(Lang::De);
        assert_eq!(trend.nights.len(), NIGHTS as usize);
        assert_eq!(trend.changes.len(), 1, "{:#?}", trend.changes);
        assert_eq!(trend.changes[0].date, date_of(SETTINGS_CHANGED - 1));
        assert!(trend.unknown.is_empty());
        // The rolling value is filled in for every night.
        assert!(trend.nights.iter().all(|night| night.rolling.is_some()));
    }

    #[test]
    fn the_extra_lanes_are_only_built_when_they_are_asked_for() {
        use crate::model::LaneKey;
        let plain = night(date_of(0), &[]);
        assert!(plain.lanes.iter().all(|lane| lane.key != LaneKey::Pulse));
        let with_pulse = night(date_of(0), &[Extra::Pulse, Extra::Flow, Extra::Movement]);
        assert!(with_pulse.lanes.iter().any(|lane| lane.key == LaneKey::Pulse));
        assert!(with_pulse.lanes.iter().any(|lane| lane.key == LaneKey::Breathing));
        assert!(with_pulse.lanes.iter().any(|lane| lane.key == LaneKey::Movement));
    }
}
