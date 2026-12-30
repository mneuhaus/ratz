//! One night on a single real-time axis.
//!
//! The table steps through each session from its own start in steps of N seconds (300 by
//! default) and puts the CPAP, the mat and the ring side by side. Times are real local time:
//! the device clock correction and the night's measured lag are already in them.
//!
//! This follows the owner's `nacht_fein.py`, down to the details that decide the numbers: the
//! steps are anchored at each session's start rather than on a wall-clock grid, the mat and
//! ring values come from the whole epoch minutes that start at the step, percentiles use the
//! project's ties-to-even rule, and a stage tie goes to the first minute seen.

use std::collections::BTreeMap;

use chrono::{Duration, NaiveDateTime};
use chrono_tz::Tz;
use serde::Serialize;

use crate::clock::Lag;
use crate::mat::Stage;
use crate::nights::{DecodedNight, DecodedSession};
use crate::num::percentile_sorted;
use crate::prisma_events::EventKind;
use crate::ring::{epoch_minute, RingSample};

/// Default step of the table, in seconds.
pub const DEFAULT_STEP_SECONDS: usize = 300;

/// The kinds the timeline counts as obstructive: the apnea and the hypopnea the device scored
/// as obstructive. The apneas it could not classify (leakage, movement, high pressure) and the
/// leak hypopnea are not in either column.
pub const TIMELINE_OBSTRUCTIVE_KINDS: [EventKind; 2] =
    [EventKind::Obstructive, EventKind::ObstructiveHypopnea];
/// The kinds the timeline counts as central.
pub const TIMELINE_CENTRAL_KINDS: [EventKind; 2] =
    [EventKind::ClearAirway, EventKind::CentralHypopnea];

/// Device channel labels the timeline reads.
const LEAK: &str = "LeakFlowBreath";
const OBSTRUCT: &str = "ObstructLevel";
const PRESSURE: &str = "Pressure";

/// One row of the table.
#[derive(Debug, Clone, Serialize)]
pub struct TimelineRow {
    /// The device session this row belongs to.
    pub session_id: u64,
    /// Seconds from the start of that session.
    pub offset_seconds: usize,
    /// Start of the step as the device clock read it.
    pub at_device: NaiveDateTime,
    /// Start of the step in real local time.
    pub at_real: NaiveDateTime,
    /// Leak in l/min: 5th, 50th and 95th percentile over the step.
    pub leak_p5: Option<f64>,
    pub leak_median: Option<f64>,
    pub leak_p95: Option<f64>,
    /// The device's obstruction level in percent, median over the step.
    pub obstruction_level: Option<f64>,
    /// Target pressure in hPa, median over the step.
    pub pressure: Option<f64>,
    /// Obstructive events whose end falls in the step.
    pub events_obstructive: usize,
    /// Central events whose end falls in the step.
    pub events_central: usize,
    /// The mat's stage: the one covering most minutes of the step.
    pub stage: Option<Stage>,
    /// The mat's heart rate, mean over the minutes of the step.
    pub mat_pulse: Option<f64>,
    /// The ring's oxygen saturation, median over the step.
    pub spo2_median: Option<u16>,
    /// The ring's lowest oxygen saturation in the step.
    pub spo2_min: Option<u16>,
    /// The ring's pulse rate, mean over the step.
    pub ring_pulse: Option<f64>,
    /// The ring's movement score, mean over the step.
    pub movement: Option<f64>,
}

/// Time and events in one sleep stage.
#[derive(Debug, Clone, Serialize)]
pub struct StageEvents {
    /// The stage, or `None` for time the mat said nothing about.
    pub stage: Option<Stage>,
    /// Minutes with the mask on in that stage.
    pub minutes: usize,
    /// Obstructive and central events scored in it.
    pub events: usize,
    /// Those events per hour.
    pub per_hour: f64,
}

/// The whole table for one night.
#[derive(Debug, Clone, Serialize)]
pub struct Timeline {
    pub date: chrono::NaiveDate,
    pub step_seconds: usize,
    /// The CPAP clock lag applied to every CPAP time in this table.
    pub lag: Lag,
    pub rows: Vec<TimelineRow>,
    /// The events-per-stage table, most time first.
    pub stage_events: Vec<StageEvents>,
}

/// Everything the timeline needs from the mat and the ring, keyed by epoch minute.
pub struct SourceIndex<'a> {
    pub stage_by_minute: &'a BTreeMap<i64, Stage>,
    pub pulse_by_minute: &'a BTreeMap<i64, f64>,
    pub ring_by_minute: &'a BTreeMap<i64, Vec<RingSample>>,
}

/// Builds the table.
pub fn build(
    night: &DecodedNight,
    index: &SourceIndex<'_>,
    tz: Tz,
    step_seconds: usize,
) -> Timeline {
    let step = step_seconds.max(1);
    let mut rows = Vec::new();
    let mut stage_minutes: Vec<(Option<Stage>, usize)> = Vec::new();
    let mut stage_event_counts: BTreeMap<Option<Stage>, usize> = BTreeMap::new();

    for session in &night.sessions {
        // Minutes with the mask on, by stage.
        let from = epoch_minute(session.start_real, tz);
        let to = epoch_minute(session.end_real(), tz);
        for minute in from..to {
            let stage = index.stage_by_minute.get(&minute).copied();
            match stage_minutes.iter_mut().find(|(s, _)| *s == stage) {
                Some((_, count)) => *count += 1,
                None => stage_minutes.push((stage, 1)),
            }
        }
        // Events by the stage their end falls in.
        for event in &session.events {
            if !TIMELINE_OBSTRUCTIVE_KINDS.contains(&event.kind)
                && !TIMELINE_CENTRAL_KINDS.contains(&event.kind)
            {
                continue;
            }
            let at = session.start_real + Duration::milliseconds(event.end_ms);
            let stage = index.stage_by_minute.get(&epoch_minute(at, tz)).copied();
            *stage_event_counts.entry(stage).or_insert(0) += 1;
        }

        rows.extend(session_rows(session, index, tz, step));
    }

    // Most time first; a stable sort, so stages with equal time keep the order they appeared in.
    stage_minutes.sort_by_key(|(_, minutes)| std::cmp::Reverse(*minutes));
    let stage_events = stage_minutes
        .into_iter()
        .map(|(stage, minutes)| {
            let events = stage_event_counts.get(&stage).copied().unwrap_or(0);
            StageEvents {
                stage,
                minutes,
                events,
                per_hour: if minutes > 0 {
                    events as f64 / minutes as f64 * 60.0
                } else {
                    0.0
                },
            }
        })
        .collect();

    Timeline {
        date: night.date,
        step_seconds: step,
        lag: night.lag,
        rows,
        stage_events,
    }
}

fn session_rows(
    session: &DecodedSession,
    index: &SourceIndex<'_>,
    tz: Tz,
    step: usize,
) -> Vec<TimelineRow> {
    let seconds = session.seconds;
    let leak = session.channel(LEAK);
    let obstruct = session.channel(OBSTRUCT);
    let pressure = session.channel(PRESSURE);

    let mut rows = Vec::with_capacity(seconds / step + 1);
    let mut offset = 0usize;
    while offset < seconds {
        // The slice of a channel that covers this step, taken the way the reference takes it:
        // the sample index is the second times the channel's samples per second, truncated.
        let slice = |values: &Option<Vec<f64>>| -> Option<Vec<f64>> {
            let values = values.as_ref()?;
            if values.is_empty() || seconds == 0 {
                return None;
            }
            let rate = values.len() as f64 / seconds as f64;
            let from = ((offset as f64) * rate) as usize;
            let to = (((offset + step) as f64) * rate) as usize;
            let mut window: Vec<f64> = values[from.min(values.len())..to.min(values.len())].to_vec();
            window.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            Some(window)
        };
        let leak_window = slice(&leak);
        let obstruct_window = slice(&obstruct);
        let pressure_window = slice(&pressure);
        let pick = |window: &Option<Vec<f64>>, p: f64| -> Option<f64> {
            window.as_ref().map(|w| percentile_sorted(w, p))
        };

        let at_real = session.start_real + Duration::seconds(offset as i64);
        let at_device = session.start_device + Duration::seconds(offset as i64);
        let step_end = offset + step;
        let in_step = |end_ms: i64| {
            let end_seconds = end_ms / 1000;
            end_seconds >= offset as i64 && end_seconds < step_end as i64
        };
        let events_obstructive = session
            .events
            .iter()
            .filter(|e| TIMELINE_OBSTRUCTIVE_KINDS.contains(&e.kind) && in_step(e.end_ms))
            .count();
        let events_central = session
            .events
            .iter()
            .filter(|e| TIMELINE_CENTRAL_KINDS.contains(&e.kind) && in_step(e.end_ms))
            .count();

        // The mat and the ring are read by whole epoch minutes, starting at this step.
        let first_minute = epoch_minute(at_real, tz);
        let minutes: Vec<i64> = (0..(step / 60).max(1) as i64)
            .map(|i| first_minute + i)
            .collect();

        // A stage tie goes to the first minute seen, as Counter.most_common does.
        let mut stage_counts: Vec<(Stage, usize)> = Vec::new();
        for minute in &minutes {
            if let Some(stage) = index.stage_by_minute.get(minute) {
                match stage_counts.iter_mut().find(|(s, _)| s == stage) {
                    Some((_, count)) => *count += 1,
                    None => stage_counts.push((*stage, 1)),
                }
            }
        }
        let stage = stage_counts
            .iter()
            .enumerate()
            .max_by_key(|(order, (_, count))| (*count, std::cmp::Reverse(*order)))
            .map(|(_, (stage, _))| *stage);

        let beats: Vec<f64> = minutes
            .iter()
            .filter_map(|m| index.pulse_by_minute.get(m).copied())
            .collect();
        let samples: Vec<RingSample> = minutes
            .iter()
            .filter_map(|m| index.ring_by_minute.get(m))
            .flatten()
            .copied()
            .collect();
        let mut spo2: Vec<u16> = samples.iter().filter_map(|s| s.spo2).collect();
        spo2.sort_unstable();
        let pulses: Vec<f64> = samples
            .iter()
            .filter_map(|s| s.pulse.map(f64::from))
            .collect();
        let moves: Vec<f64> = samples
            .iter()
            .filter_map(|s| s.motion.map(f64::from))
            .collect();
        let mean = |values: &[f64]| -> Option<f64> {
            if values.is_empty() {
                None
            } else {
                Some(values.iter().sum::<f64>() / values.len() as f64)
            }
        };

        rows.push(TimelineRow {
            session_id: session.id,
            offset_seconds: offset,
            at_device,
            at_real,
            leak_p5: pick(&leak_window, 5.0),
            leak_median: pick(&leak_window, 50.0),
            leak_p95: pick(&leak_window, 95.0),
            obstruction_level: pick(&obstruct_window, 50.0),
            pressure: pick(&pressure_window, 50.0),
            events_obstructive,
            events_central,
            stage,
            mat_pulse: mean(&beats),
            spo2_median: spo2.get(spo2.len() / 2).copied(),
            spo2_min: spo2.first().copied(),
            ring_pulse: mean(&pulses),
            movement: mean(&moves),
        });
        offset += step;
    }
    rows
}

/// One bucket of a down-sampled signal.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct EnvelopePoint {
    /// Start of the bucket in real local time.
    pub at_real: NaiveDateTime,
    /// Seconds from the start of the session.
    pub offset_seconds: f64,
    pub min: f64,
    pub max: f64,
}

/// A min/max envelope of one channel, ready to draw at a given pixel width.
#[derive(Debug, Clone, Serialize)]
pub struct Envelope {
    pub session_id: u64,
    pub label: String,
    /// The unit the device gives the channel in.
    pub unit: String,
    /// Samples per second of the channel.
    pub rate_hz: f64,
    pub points: Vec<EnvelopePoint>,
}

/// Down-samples one channel of every session of a night to `pixels` buckets each.
///
/// Each bucket carries the lowest and the highest sample it covers, so a drawn line keeps its
/// spikes however far the night is zoomed out.
pub fn envelopes(night: &DecodedNight, label: &str, pixels: usize) -> Vec<Envelope> {
    let pixels = pixels.max(1);
    let mut out = Vec::new();
    for session in &night.sessions {
        let Some(signal) = session.signals.as_ref().and_then(|w| w.signal(label)) else {
            continue;
        };
        if signal.raw.is_empty() {
            continue;
        }
        let record_seconds = session
            .signals
            .as_ref()
            .map(|w| w.header.record_seconds)
            .unwrap_or(1.0);
        let values = signal.physical();
        let total = values.len();
        let seconds_per_sample = if total > 0 {
            session.seconds as f64 / total as f64
        } else {
            0.0
        };
        let buckets = pixels.min(total);
        let mut points = Vec::with_capacity(buckets);
        for bucket in 0..buckets {
            let from = bucket * total / buckets;
            let to = ((bucket + 1) * total / buckets).max(from + 1).min(total);
            let window = &values[from..to];
            let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
            for value in window {
                low = low.min(*value);
                high = high.max(*value);
            }
            let offset_seconds = from as f64 * seconds_per_sample;
            points.push(EnvelopePoint {
                at_real: session.start_real + Duration::milliseconds((offset_seconds * 1000.0) as i64),
                offset_seconds,
                min: low,
                max: high,
            });
        }
        out.push(Envelope {
            session_id: session.id,
            label: signal.label.clone(),
            unit: signal.dimension.clone(),
            rate_hz: signal.rate_hz(record_seconds),
            points,
        });
    }
    out
}

/// Down-samples a ring or mat series, which is one series for the whole night rather than one
/// per session. `values` must be in time order.
pub fn envelope_of_series(
    label: &str,
    unit: &str,
    values: &[(NaiveDateTime, f64)],
    pixels: usize,
) -> Option<Envelope> {
    let pixels = pixels.max(1);
    if values.is_empty() {
        return None;
    }
    let total = values.len();
    let buckets = pixels.min(total);
    let start = values[0].0;
    let mut points = Vec::with_capacity(buckets);
    for bucket in 0..buckets {
        let from = bucket * total / buckets;
        let to = ((bucket + 1) * total / buckets).max(from + 1).min(total);
        let window = &values[from..to];
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        for (_, value) in window {
            low = low.min(*value);
            high = high.max(*value);
        }
        points.push(EnvelopePoint {
            at_real: window[0].0,
            offset_seconds: (window[0].0 - start).num_milliseconds() as f64 / 1000.0,
            min: low,
            max: high,
        });
    }
    // A span measured in samples, so the rate is the mean spacing over the night.
    let seconds = (values[total - 1].0 - start).num_seconds() as f64;
    Some(Envelope {
        session_id: 0,
        label: label.to_string(),
        unit: unit.to_string(),
        rate_hz: if seconds > 0.0 {
            (total - 1) as f64 / seconds
        } else {
            0.0
        },
        points,
    })
}

/// One bucket of a signal drawn over a time range.
///
/// A graph has one bucket per pixel column: `min` and `max` keep the extremes the column
/// covers so no spike is lost, `first` and `last` let a line be drawn through the samples
/// themselves once there are fewer samples than columns.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Bucket {
    /// Time of the first sample in the bucket, unix seconds.
    pub at: f64,
    pub min: f64,
    pub max: f64,
    /// The first and the last sample of the bucket, in time order.
    pub first: f64,
    pub last: f64,
}

/// Down-samples the part of a uniformly sampled signal that falls in `[from, to)` to at most
/// `pixels` buckets. `t0` is the time of `values[0]` and `dt` the spacing, both unix seconds.
///
/// This is what a zoomed graph draws from: only the visible samples are read, so the cost
/// follows the window rather than the night.
pub fn envelope_uniform(
    t0: f64,
    dt: f64,
    values: &[f64],
    from: f64,
    to: f64,
    pixels: usize,
) -> Vec<Bucket> {
    if values.is_empty() || pixels == 0 || !usable_range(from, to) || dt <= 0.0 || !dt.is_finite() {
        return Vec::new();
    }
    let index_of = |time: f64| ((time - t0) / dt).ceil();
    let first = index_of(from).max(0.0) as usize;
    let last = index_of(to).clamp(0.0, values.len() as f64) as usize;
    if last <= first {
        return Vec::new();
    }
    bucketise(last - first, pixels, |a, b| {
        let window = &values[first + a..first + b];
        bucket_of(t0 + (first + a) as f64 * dt, window.iter().copied())
    })
}

/// Down-samples the part of an irregular series that falls in `[from, to)`. `values` must be in
/// time order, with the times in unix seconds.
pub fn envelope_points(values: &[(f64, f64)], from: f64, to: f64, pixels: usize) -> Vec<Bucket> {
    if values.is_empty() || pixels == 0 || !usable_range(from, to) {
        return Vec::new();
    }
    let first = values.partition_point(|(at, _)| *at < from);
    let last = values.partition_point(|(at, _)| *at < to);
    if last <= first {
        return Vec::new();
    }
    bucketise(last - first, pixels, |a, b| {
        let window = &values[first + a..first + b];
        bucket_of(window[0].0, window.iter().map(|(_, value)| *value))
    })
}

/// Whether a time range is a finite, non-empty window.
fn usable_range(from: f64, to: f64) -> bool {
    from.is_finite() && to.is_finite() && to > from
}

/// Splits `count` samples into at most `pixels` buckets of equal sample count and builds each.
fn bucketise(
    count: usize,
    pixels: usize,
    mut build: impl FnMut(usize, usize) -> Bucket,
) -> Vec<Bucket> {
    let buckets = pixels.min(count);
    let mut out = Vec::with_capacity(buckets);
    for bucket in 0..buckets {
        let a = bucket * count / buckets;
        let b = ((bucket + 1) * count / buckets).max(a + 1).min(count);
        out.push(build(a, b));
    }
    out
}

fn bucket_of(at: f64, values: impl Iterator<Item = f64>) -> Bucket {
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    let mut first = 0.0;
    let mut last = 0.0;
    for (index, value) in values.enumerate() {
        if index == 0 {
            first = value;
        }
        last = value;
        min = min.min(value);
        max = max.max(value);
    }
    Bucket {
        at,
        min,
        max,
        first,
        last,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::{ClockModel, LagKind};
    use crate::nights::NightSource;
    use crate::testdata::{self, RespSpec, SignalSpec};
    use crate::wmedf;
    use std::sync::Arc;

    fn night_with_one_session() -> DecodedNight {
        // Ten minutes: pressure at 2 Hz rising, leak at 1 Hz, obstruction at 1 Hz.
        let records = 600usize;
        let mut samples: Vec<Vec<i16>> = Vec::new();
        for r in 0..records {
            samples.push(vec![100 + (r / 300) as i16 * 10, 100 + (r / 300) as i16 * 10]);
            samples.push(vec![(r % 20) as i16]);
            samples.push(vec![if r < 300 { 0 } else { 40 }]);
        }
        let file = testdata::wmedf(
            "02.01.0123.00.00",
            records,
            &[
                SignalSpec::byte("Pressure", "hPa", 0.0, 25.5, 0, 255, 2),
                SignalSpec::byte("LeakFlowBreath", "l/min", 0.0, 255.0, 0, 255, 1),
                SignalSpec::byte("ObstructLevel", "%", 0.0, 255.0, 0, 255, 1),
            ],
            &samples,
        );
        let parsed = wmedf::read(&file, &[]).unwrap();
        let clock = ClockModel::default();
        let start_device = parsed.header.start_device;
        let start_real = clock.device_to_local(start_device).naive_local();
        let events = crate::prisma_events::read(&testdata::event_xml(
            &[],
            &[
                RespSpec(101, 600, 150, 0),   // 60 s: first step
                RespSpec(112, 3100, 150, 0),  // 310 s: second step
                RespSpec(113, 3200, 150, 0),  // not counted in either column
            ],
        ))
        .unwrap();
        DecodedNight {
            date: "2001-01-02".parse().unwrap(),
            day_folder: Some("20010102".into()),
            lag: crate::clock::Lag { seconds: 0.0, kind: LagKind::None },
            sessions: vec![DecodedSession {
                id: 1,
                start_device,
                start_real,
                seconds: records,
                signals: Some(Arc::new(parsed)),
                events: events.events,
                settings: Some(events.settings),
                nap: false,
            }],
            naps: Vec::new(),
            device_day: None,
            source: NightSource::Raw,
        }
    }

    #[test]
    fn steps_through_a_session_from_its_own_start() {
        let night = night_with_one_session();
        let (stages, pulses, ring) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
        let index = SourceIndex {
            stage_by_minute: &stages,
            pulse_by_minute: &pulses,
            ring_by_minute: &ring,
        };
        let timeline = build(&night, &index, chrono_tz::Europe::Berlin, DEFAULT_STEP_SECONDS);
        assert_eq!(timeline.rows.len(), 2);
        assert_eq!(timeline.rows[0].offset_seconds, 0);
        assert_eq!(timeline.rows[1].offset_seconds, 300);
        // Pressure steps up halfway through, at sample 300 of 1200 per channel pair.
        assert!((timeline.rows[0].pressure.unwrap() - 10.0).abs() < 1e-9);
        assert!((timeline.rows[1].pressure.unwrap() - 11.0).abs() < 1e-9);
        // Obstruction is 0 for the first half and 40 for the second.
        assert_eq!(timeline.rows[0].obstruction_level, Some(0.0));
        assert_eq!(timeline.rows[1].obstruction_level, Some(40.0));
        // Leak cycles 0..19, so the median of a 300 s window sits mid-range.
        assert!(timeline.rows[0].leak_p5.unwrap() < timeline.rows[0].leak_median.unwrap());
        assert!(timeline.rows[0].leak_p95.unwrap() > timeline.rows[0].leak_median.unwrap());
        // One obstructive event in the first step, one central in the second.
        assert_eq!(timeline.rows[0].events_obstructive, 1);
        assert_eq!(timeline.rows[0].events_central, 0);
        assert_eq!(timeline.rows[1].events_obstructive, 0);
        assert_eq!(timeline.rows[1].events_central, 1);
    }

    #[test]
    fn mat_and_ring_come_from_the_minutes_of_the_step() {
        let night = night_with_one_session();
        let tz = chrono_tz::Europe::Berlin;
        let first_minute = epoch_minute(night.sessions[0].start_real, tz);
        let mut stages = BTreeMap::new();
        stages.insert(first_minute, Stage::Light);
        stages.insert(first_minute + 1, Stage::Deep);
        stages.insert(first_minute + 2, Stage::Deep);
        let mut pulses = BTreeMap::new();
        pulses.insert(first_minute, 60.0);
        pulses.insert(first_minute + 1, 64.0);
        let mut ring: BTreeMap<i64, Vec<RingSample>> = BTreeMap::new();
        let at = night.sessions[0].start_real;
        ring.insert(
            first_minute,
            vec![
                RingSample { at, spo2: Some(95), pulse: Some(70), motion: Some(0) },
                RingSample { at, spo2: Some(91), pulse: Some(72), motion: Some(10) },
                RingSample { at, spo2: None, pulse: None, motion: Some(20) },
            ],
        );
        let index = SourceIndex {
            stage_by_minute: &stages,
            pulse_by_minute: &pulses,
            ring_by_minute: &ring,
        };
        let timeline = build(&night, &index, tz, DEFAULT_STEP_SECONDS);
        let row = &timeline.rows[0];
        // Deep covers two of the five minutes, light one: deep wins.
        assert_eq!(row.stage, Some(Stage::Deep));
        assert_eq!(row.mat_pulse, Some(62.0));
        assert_eq!(row.spo2_min, Some(91));
        assert_eq!(row.spo2_median, Some(95));
        assert_eq!(row.ring_pulse, Some(71.0));
        assert_eq!(row.movement, Some(10.0));
        // The second step has no sources.
        assert_eq!(timeline.rows[1].stage, None);
        assert_eq!(timeline.rows[1].spo2_median, None);
    }

    #[test]
    fn stage_ties_go_to_the_first_minute_seen() {
        let night = night_with_one_session();
        let tz = chrono_tz::Europe::Berlin;
        let first_minute = epoch_minute(night.sessions[0].start_real, tz);
        let mut stages = BTreeMap::new();
        stages.insert(first_minute, Stage::Rem);
        stages.insert(first_minute + 1, Stage::Light);
        let (pulses, ring) = (BTreeMap::new(), BTreeMap::new());
        let index = SourceIndex {
            stage_by_minute: &stages,
            pulse_by_minute: &pulses,
            ring_by_minute: &ring,
        };
        let timeline = build(&night, &index, tz, DEFAULT_STEP_SECONDS);
        assert_eq!(timeline.rows[0].stage, Some(Stage::Rem));
    }

    #[test]
    fn stage_table_counts_minutes_and_events() {
        let night = night_with_one_session();
        let tz = chrono_tz::Europe::Berlin;
        let first_minute = epoch_minute(night.sessions[0].start_real, tz);
        let mut stages = BTreeMap::new();
        for i in 0..10 {
            stages.insert(first_minute + i, Stage::Light);
        }
        let (pulses, ring) = (BTreeMap::new(), BTreeMap::new());
        let index = SourceIndex {
            stage_by_minute: &stages,
            pulse_by_minute: &pulses,
            ring_by_minute: &ring,
        };
        let timeline = build(&night, &index, tz, DEFAULT_STEP_SECONDS);
        assert_eq!(timeline.stage_events.len(), 1);
        assert_eq!(timeline.stage_events[0].stage, Some(Stage::Light));
        assert_eq!(timeline.stage_events[0].minutes, 10);
        assert_eq!(timeline.stage_events[0].events, 2);
        assert!((timeline.stage_events[0].per_hour - 12.0).abs() < 1e-9);
    }

    #[test]
    fn the_envelope_keeps_the_extremes() {
        let night = night_with_one_session();
        let envelopes = envelopes(&night, "LeakFlowBreath", 10);
        assert_eq!(envelopes.len(), 1);
        let envelope = &envelopes[0];
        assert_eq!(envelope.points.len(), 10);
        assert_eq!(envelope.unit, "l/min");
        assert_eq!(envelope.rate_hz, 1.0);
        // Leak cycles 0..19 every twenty seconds, so every 60 s bucket sees both ends.
        assert_eq!(envelope.points[0].min, 0.0);
        assert_eq!(envelope.points[0].max, 19.0);
        // Asking for more buckets than samples gives one per sample at most.
        let fine = envelopes_len(&night, "Pressure", 100_000);
        assert_eq!(fine, 1200);
    }

    fn envelopes_len(night: &DecodedNight, label: &str, pixels: usize) -> usize {
        envelopes(night, label, pixels)[0].points.len()
    }

    #[test]
    fn a_ring_series_down_samples_to_one_envelope() {
        let start = "2001-01-02T23:00:00".parse::<NaiveDateTime>().unwrap();
        let values: Vec<(NaiveDateTime, f64)> = (0..100)
            .map(|i| {
                (
                    start + Duration::seconds(i * 4),
                    if i % 10 == 0 { 90.0 } else { 97.0 },
                )
            })
            .collect();
        let envelope = envelope_of_series("SpO2", "%", &values, 10).unwrap();
        assert_eq!(envelope.label, "SpO2");
        assert_eq!(envelope.unit, "%");
        assert_eq!(envelope.points.len(), 10);
        assert_eq!(envelope.session_id, 0);
        // Every bucket of ten samples holds one dip and nine normal readings.
        for point in &envelope.points {
            assert_eq!((point.min, point.max), (90.0, 97.0));
        }
        assert_eq!(envelope.points[0].offset_seconds, 0.0);
        assert_eq!(envelope.points[1].offset_seconds, 40.0);
        // 99 gaps of four seconds.
        assert!((envelope.rate_hz - 0.25).abs() < 1e-12);
        assert!(envelope_of_series("SpO2", "%", &[], 10).is_none());
    }

    #[test]
    fn a_range_envelope_reads_only_the_visible_samples() {
        // 1 Hz ramp 0, 1, 2 … 99 starting at t = 1000.
        let values: Vec<f64> = (0..100).map(f64::from).collect();
        // The whole stretch into ten buckets of ten samples each.
        let whole = envelope_uniform(1000.0, 1.0, &values, 1000.0, 1100.0, 10);
        assert_eq!(whole.len(), 10);
        assert_eq!(whole[0].at, 1000.0);
        assert_eq!((whole[0].min, whole[0].max), (0.0, 9.0));
        assert_eq!((whole[0].first, whole[0].last), (0.0, 9.0));
        assert_eq!((whole[9].min, whole[9].max), (90.0, 99.0));

        // Twenty seconds in the middle: samples 40..60, one bucket per sample at most.
        let zoomed = envelope_uniform(1000.0, 1.0, &values, 1040.0, 1060.0, 1000);
        assert_eq!(zoomed.len(), 20);
        assert_eq!(zoomed[0].at, 1040.0);
        assert_eq!((zoomed[0].min, zoomed[0].max), (40.0, 40.0));
        assert_eq!(zoomed[19].at, 1059.0);

        // A window outside the samples, an empty signal and a backwards window give nothing.
        assert!(envelope_uniform(1000.0, 1.0, &values, 2000.0, 2100.0, 10).is_empty());
        assert!(envelope_uniform(1000.0, 1.0, &[], 1000.0, 1100.0, 10).is_empty());
        assert!(envelope_uniform(1000.0, 1.0, &values, 1100.0, 1000.0, 10).is_empty());
        assert!(envelope_uniform(1000.0, 0.0, &values, 1000.0, 1100.0, 10).is_empty());
    }

    #[test]
    fn a_range_envelope_of_a_series_clips_to_the_window() {
        // Every four seconds, dipping every tenth sample.
        let values: Vec<(f64, f64)> = (0..100)
            .map(|i| (1000.0 + f64::from(i) * 4.0, if i % 10 == 0 { 90.0 } else { 97.0 }))
            .collect();
        let whole = envelope_points(&values, 1000.0, 1400.0, 10);
        assert_eq!(whole.len(), 10);
        for bucket in &whole {
            assert_eq!((bucket.min, bucket.max), (90.0, 97.0));
        }
        // Samples 10..20 only: the dip is the first of them.
        let zoomed = envelope_points(&values, 1040.0, 1080.0, 100);
        assert_eq!(zoomed.len(), 10);
        assert_eq!(zoomed[0].at, 1040.0);
        assert_eq!(zoomed[0].first, 90.0);
        assert_eq!(zoomed[1].first, 97.0);
        assert!(envelope_points(&values, 5000.0, 5100.0, 10).is_empty());
        assert!(envelope_points(&[], 1000.0, 1100.0, 10).is_empty());
    }

    #[test]
    fn the_range_envelope_agrees_with_the_whole_night_envelope() {
        // Over the full span both ways of down-sampling see the same extremes.
        let night = night_with_one_session();
        let session = &night.sessions[0];
        let values = session.channel("LeakFlowBreath").unwrap();
        let start = crate::ring::local_timestamp(session.start_real, chrono_tz::Europe::Berlin);
        let dt = session.seconds as f64 / values.len() as f64;
        let buckets = envelope_uniform(
            start as f64,
            dt,
            &values,
            start as f64,
            (start + session.seconds as i64) as f64,
            10,
        );
        let reference = &envelopes(&night, "LeakFlowBreath", 10)[0];
        assert_eq!(buckets.len(), reference.points.len());
        for (bucket, point) in buckets.iter().zip(&reference.points) {
            assert_eq!((bucket.min, bucket.max), (point.min, point.max));
        }
    }
}
