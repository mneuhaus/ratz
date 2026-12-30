//! Algorithms ported from OSCAR 2.2.0 (commit 60c553ba), GPL 3.
//!
//! Source files and functions:
//!   * `oscar/SleepLib/calcs.cpp`: `oximetryReadings()`, `spo2Percentile()`, `calcSPO2Drop()`,
//!     `calcPulseChange()`, `calcAHIGraph()`.
//!   * `oscar/SleepLib/loader_plugins/csvoximetry.cpp`: `reading()`, `addChannel()`,
//!     `parse()` (the gap split that makes one recording per continuous stretch) — this is how
//!     OSCAR turns a CSV oximetry export, which is exactly what the ring writes, into the
//!     readings the two oximetry calculations run on.
//!   * `oscar/SleepLib/profiles.h`: `defaultValue_OS_*`, `enum SpO2BaselineMethod`,
//!     `STR_CS_AHIWindow` / `STR_CS_AHIReset` defaults.
//!   * `oscar/SleepLib/schema.cpp`: `ahiChannels` (which events the rolling AHI counts).
//!
//! Credit: The OSCAR Team; SleepyHead, Mark Watkins.
//!
//! OSCAR's `EventDataType` is a 32-bit float and its comparisons are done at that width, so the
//! reading values and the threshold tests here are `f32` too; only the accumulators OSCAR keeps
//! as `double` are `f64`.

use serde::Serialize;

/// Seconds SpO2 must stay down for a drop to be flagged (`defaultValue_OS_SPO2DropDuration`).
pub const DEFAULT_SPO2_DROP_DURATION_SECONDS: f64 = 8.0;
/// Points below the baseline that count as a drop (`defaultValue_OS_SPO2DropPercentage`).
pub const DEFAULT_SPO2_DROP_PERCENTAGE: f32 = 3.0;
/// Seconds the pulse change is looked for in (`defaultValue_OS_PulseChangeDuration`).
pub const DEFAULT_PULSE_CHANGE_DURATION_SECONDS: f64 = 8.0;
/// Beats per minute that count as a pulse change (`defaultValue_OS_PulseChangeBPM`).
pub const DEFAULT_PULSE_CHANGE_BPM: f32 = 5.0;
/// Seconds the rolling baseline looks back over (`defaultValue_OS_SpO2BaselineWindow`).
pub const DEFAULT_SPO2_BASELINE_WINDOW_SECONDS: i64 = 120;
/// Percentile for the whole-night and first-hour baselines.
pub const DEFAULT_SPO2_BASELINE_PERCENTILE: i32 = 50;
/// The fixed baseline of `SpO2BaselineMethod::Manual`.
pub const DEFAULT_SPO2_MANUAL_BASELINE: f32 = 95.0;
/// Minutes the rolling AHI averages over (`STR_CS_AHIWindow`).
pub const DEFAULT_AHI_WINDOW_MINUTES: f64 = 60.0;
/// Whether the rolling AHI restarts each window (`STR_CS_AHIReset`).
pub const DEFAULT_AHI_RESET: bool = false;
/// Seconds without a reading that split an oximetry file into separate recordings
/// (`CsvOximetry::read()`'s `gapSeconds` default).
pub const DEFAULT_OXIMETRY_GAP_SECONDS: i64 = 300;

/// How the baseline a drop is measured from is found (`enum SpO2BaselineMethod`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpO2BaselineMethod {
    /// Mean of the readings before each sample, earlier drops left out. OSCAR's default.
    #[default]
    Rolling,
    /// A percentile of the whole recording.
    WholeNight,
    /// A percentile of the first hour.
    FirstHour,
    /// A fixed value.
    Manual,
}

/// One reading of an oximetry channel. It lasts until the next reading of its list, or until
/// the list ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OxiReading {
    /// Milliseconds since the unix epoch.
    pub time: i64,
    /// Milliseconds since the unix epoch; equal to `time` for the last reading of a list.
    pub end: i64,
    /// The reading; 0 means a dropout (finger out, no signal).
    pub value: f32,
}

/// A flagged event: an SpO2 drop or a pulse change.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct OxiFlag {
    /// Milliseconds since the unix epoch, at the end of the event, as OSCAR stores it.
    pub time: i64,
    /// Length in whole seconds.
    pub duration_seconds: f32,
    /// Depth in SpO2 points, or size of the pulse change in beats per minute.
    pub size: f32,
}

/// What `calcSPO2Drop()` produced.
#[derive(Debug, Clone, Default)]
pub struct SpO2Drops {
    pub flags: Vec<OxiFlag>,
    /// The baseline OSCAR stores as "SpO2 Baseline Used"; for the rolling method it is the
    /// time-weighted average over the recording.
    pub baseline: f32,
}

/// Settings of [`calc_spo2_drop`], OSCAR's preferences by another name.
#[derive(Debug, Clone, Copy)]
pub struct SpO2DropOptions {
    pub duration_seconds: f64,
    pub percentage: f32,
    pub method: SpO2BaselineMethod,
    pub baseline_window_seconds: i64,
    pub baseline_percentile: i32,
    pub manual_baseline: f32,
}

impl Default for SpO2DropOptions {
    fn default() -> Self {
        SpO2DropOptions {
            duration_seconds: DEFAULT_SPO2_DROP_DURATION_SECONDS,
            percentage: DEFAULT_SPO2_DROP_PERCENTAGE,
            method: SpO2BaselineMethod::default(),
            baseline_window_seconds: DEFAULT_SPO2_BASELINE_WINDOW_SECONDS,
            baseline_percentile: DEFAULT_SPO2_BASELINE_PERCENTILE,
            manual_baseline: DEFAULT_SPO2_MANUAL_BASELINE,
        }
    }
}

/// Settings of [`calc_pulse_change`].
#[derive(Debug, Clone, Copy)]
pub struct PulseChangeOptions {
    pub duration_seconds: f64,
    pub bpm: f32,
}

impl Default for PulseChangeOptions {
    fn default() -> Self {
        PulseChangeOptions {
            duration_seconds: DEFAULT_PULSE_CHANGE_DURATION_SECONDS,
            bpm: DEFAULT_PULSE_CHANGE_BPM,
        }
    }
}

/// A raw sample as it comes out of an oximetry file: a time in milliseconds and a value that
/// is 0 when the device had no reading.
pub type Sample = (i64, f32);

/// OSCAR's `CsvOximetry::reading()`: out of range or unreadable is no reading, and the value
/// is rounded half up.
pub fn csv_reading(value: Option<u16>, low: f64, high: f64) -> f32 {
    let Some(value) = value else { return 0.0 };
    let value = f64::from(value);
    if value < low || value > high {
        return 0.0;
    }
    ((value + 0.5) as i32) as f32
}

/// The SpO2 range OSCAR accepts from a CSV oximetry file.
pub const SPO2_RANGE: (f64, f64) = (50.0, 100.0);
/// The pulse range OSCAR accepts; 255 is a common "no reading".
pub const PULSE_RANGE: (f64, f64) = (20.0, 250.0);

/// Splits samples into recordings wherever the readings pause for longer than `gap_seconds`,
/// as `CsvOximetry::parse()` does. Each recording becomes one OSCAR session, and the two
/// oximetry calculations run per session.
pub fn split_recordings(samples: &[Sample], gap_seconds: i64) -> Vec<Vec<Sample>> {
    let mut out: Vec<Vec<Sample>> = Vec::new();
    let mut current: Vec<Sample> = Vec::new();
    for sample in samples {
        if let Some(last) = current.last()
            && (sample.0 - last.0) / 1000 > gap_seconds
        {
            out.push(std::mem::take(&mut current));
        }
        current.push(*sample);
    }
    out.push(current);
    // A recording with no reading at all is of no use.
    out.retain(|rec| rec.iter().any(|s| s.1 > 0.0));
    out
}

/// Turns the samples of one recording into the readings the calculations work on.
///
/// Ported from `CsvOximetry::addChannel()` together with `calcs.cpp`'s `oximetryReadings()`:
/// a value is stored only when it changes, the old level is closed off at the same instant,
/// and a dropout ends the list so the gap is not bridged. Each reading then lasts until the
/// next one of its own list.
pub fn oximetry_readings(samples: &[Sample]) -> Vec<OxiReading> {
    // One list per continuous stretch of readings; each holds (time, value) events.
    let mut lists: Vec<Vec<(i64, f32)>> = Vec::new();
    let mut current: Option<Vec<(i64, f32)>> = None;
    let mut last = 0.0f32;
    let mut last_time = 0i64;
    for (time, value) in samples.iter().copied() {
        if value > 0.0 {
            let list = current.get_or_insert_with(Vec::new);
            if value != last {
                if last > 0.0 {
                    list.push((time, last));
                }
                list.push((time, value));
            }
            last_time = time;
        } else if last > 0.0
            && let Some(mut list) = current.take()
        {
            list.push((time, last));
            lists.push(list);
        }
        last = value;
    }
    if let Some(mut list) = current.take()
        && last > 0.0
    {
        list.push((last_time, last));
        lists.push(list);
    }

    let mut readings = Vec::new();
    for list in &lists {
        let list_last = list.last().map(|(t, _)| *t).unwrap_or(0);
        for (index, (time, value)) in list.iter().enumerate() {
            let end = if index + 1 < list.len() {
                list[index + 1].0
            } else {
                (*time).max(list_last)
            };
            readings.push(OxiReading {
                time: *time,
                end,
                value: *value,
            });
        }
    }
    readings.sort_by_key(|r| r.time); // stable, as OSCAR's std::stable_sort is
    readings
}

/// The SpO2 level that readings are at or below for `percentile`% of the time up to `until`
/// (0 for all of them), ignoring dropouts. Weighted by time, not by count.
pub fn spo2_percentile(readings: &[OxiReading], until: i64, percentile: i32) -> f32 {
    let mut lasted: Vec<(f32, i64)> = Vec::new();
    let mut total = 0i64;
    for r in readings {
        if until != 0 && r.time >= until {
            break;
        }
        let end = if until != 0 { r.end.min(until) } else { r.end };
        if r.value > 0.0 && end > r.time {
            lasted.push((r.value, end - r.time));
            total += end - r.time;
        }
    }
    if total == 0 {
        return 0.0;
    }
    lasted.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let target = (total as f64 * f64::from(percentile) / 100.0) as i64;
    let mut sofar = 0i64;
    for (value, length) in &lasted {
        sofar += length;
        if sofar > target {
            return *value;
        }
    }
    lasted.last().map(|(v, _)| *v).unwrap_or(0.0)
}

/// Flags the SpO2 drops of one recording. Ported from `calcSPO2Drop()`.
pub fn calc_spo2_drop(readings: &[OxiReading], options: SpO2DropOptions) -> SpO2Drops {
    let count = readings.len();
    if count == 0 {
        return SpO2Drops::default();
    }
    let window = (options.duration_seconds as i64) * 1000;
    let change = options.percentage;
    let rolling = options.method == SpO2BaselineMethod::Rolling;

    let mut baseline: f32 = match options.method {
        SpO2BaselineMethod::Manual => options.manual_baseline,
        SpO2BaselineMethod::FirstHour => spo2_percentile(
            readings,
            readings[0].time + 3_600_000,
            options.baseline_percentile,
        ),
        SpO2BaselineMethod::WholeNight => {
            spo2_percentile(readings, 0, options.baseline_percentile)
        }
        SpO2BaselineMethod::Rolling => 0.0,
    };
    if !rolling && baseline <= 0.0 {
        return SpO2Drops::default();
    }

    let base_window = options.baseline_window_seconds * 1000;
    let mut baseline_sum = 0.0f64;
    let mut baseline_time = 0i64;
    // Readings already in a drop, which the rolling baseline leaves out so that a long drop
    // cannot lower the baseline of the next one.
    let mut in_drop = vec![false; if rolling { count } else { 0 }];
    let mut flags: Vec<OxiFlag> = Vec::new();

    let mut i = 0usize;
    while i < count {
        let reading = readings[i];
        let mut base = baseline;

        if rolling {
            // At least half the window must have passed, so the start of a recording is not
            // measured against a handful of readings.
            if reading.time - readings[0].time < base_window / 2 {
                i += 1;
                continue;
            }
            let from = reading.time - base_window;
            let mut sum = 0.0f64;
            let mut covered = 0i64;
            for k in (0..i).rev() {
                let r = readings[k];
                if r.end <= from {
                    break;
                }
                if r.value <= 0.0 || in_drop[k] {
                    continue;
                }
                let start = r.time.max(from);
                let end = r.end.min(reading.time);
                if end <= start {
                    continue;
                }
                sum += f64::from(r.value) * ((end - start) as f64);
                covered += end - start;
            }
            if covered == 0 {
                i += 1;
                continue;
            }
            base = (sum / covered as f64) as f32;
        }

        let current = reading.value;
        if current == 0.0 {
            i += 1;
            continue;
        }

        if rolling && reading.end > reading.time {
            baseline_sum += f64::from(base) * ((reading.end - reading.time) as f64);
            baseline_time += reading.end - reading.time;
        }

        if current > base - change {
            i += 1;
            continue;
        }

        // Scan ahead while SpO2 stays down, tracking the lowest reading.
        let mut nadir = current;
        let mut end = reading.end;
        let mut li = i + 1;
        for j in i + 1..count {
            let r = readings[j];
            // A gap in the data ends the drop where the data stopped.
            if r.time > readings[j - 1].end {
                break;
            }
            // A zero is a dropout, not a desaturation.
            if r.value == 0.0 || r.value > base - change {
                end = r.time;
                break;
            }
            if r.value < nadir {
                nadir = r.value;
            }
            end = r.end;
            li = j + 1;
        }

        let len = end - reading.time;
        if len >= window {
            flags.push(OxiFlag {
                time: end,
                duration_seconds: (len / 1000) as f32,
                size: base - nadir,
            });
            if rolling {
                for item in in_drop.iter_mut().take(li).skip(i) {
                    *item = true;
                }
            }
            i = li;
            continue;
        }
        i += 1;
    }

    if rolling {
        baseline = if baseline_time != 0 {
            (baseline_sum / baseline_time as f64) as f32
        } else {
            0.0
        };
    }
    SpO2Drops { flags, baseline }
}

/// Flags the pulse changes of one recording. Ported from `calcPulseChange()`.
pub fn calc_pulse_change(readings: &[OxiReading], options: PulseChangeOptions) -> Vec<OxiFlag> {
    let count = readings.len();
    if count == 0 {
        return Vec::new();
    }
    let window = (options.duration_seconds as i64) * 1000;
    let change = options.bpm;
    let mut flags = Vec::new();

    let mut i = 0usize;
    while i < count {
        let val = readings[i].value;
        let time = readings[i].time;
        // A zero is a dropout, not a pulse rate.
        if val == 0.0 {
            i += 1;
            continue;
        }
        let mut lastt = 0i64;
        let mut max = 0.0f32;
        let mut li = 0usize;
        // The index is carried on past the loop, as in OSCAR, so this is a range loop.
        #[allow(clippy::needless_range_loop)]
        for j in i + 1..count {
            let time2 = readings[j].time;
            if time2 > time + window {
                break;
            }
            let val2 = readings[j].value;
            if val2 == 0.0 {
                continue;
            }
            let tmp = (val2 - val).abs();
            if tmp >= change {
                lastt = time2;
                if tmp > max {
                    max = tmp;
                }
                li = j;
            }
        }
        if lastt > 0 {
            flags.push(OxiFlag {
                time: lastt,
                duration_seconds: ((lastt - time) / 1000) as f32,
                size: max,
            });
            i = li;
        }
        i += 1;
    }
    flags
}

/// One point of the rolling AHI graph.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct AhiPoint {
    /// Milliseconds since the unix epoch.
    pub time: i64,
    /// Events per hour over the window that ends here.
    pub ahi: f64,
}

/// Settings of [`calc_ahi_graph`].
#[derive(Debug, Clone, Copy)]
pub struct AhiGraphOptions {
    pub window_minutes: f64,
    /// `true` restarts the window every `window_minutes`, which is OSCAR's `AHIReset`.
    pub reset: bool,
}

impl Default for AhiGraphOptions {
    fn default() -> Self {
        AhiGraphOptions {
            window_minutes: DEFAULT_AHI_WINDOW_MINUTES,
            reset: DEFAULT_AHI_RESET,
        }
    }
}

/// The rolling AHI across a session. `event_times` are the instants OSCAR stores an event at,
/// which is its *end*, in milliseconds since the epoch; which kinds they are is the caller's
/// choice (OSCAR counts `ahiChannels`).
///
/// Ported from `calcAHIGraph()`, including the step: the sliding branch adds `window_step`
/// twice per pass, so points sit 60 seconds apart although the comment says 30.
pub fn calc_ahi_graph(
    first: i64,
    last: i64,
    event_times: &[i64],
    options: AhiGraphOptions,
) -> Vec<AhiPoint> {
    const WINDOW_STEP: i64 = 30_000;
    let window_size_ms = (options.window_minutes * 60_000.0) as i64;
    let hours = options.window_minutes / 60.0;
    let mut points = Vec::new();
    if last <= first || hours == 0.0 {
        return points;
    }
    // A span no real session can have would cost one iteration per minute of it.
    const MAX_SPAN_MS: i64 = 7 * 24 * 60 * 60 * 1000;
    if last - first > MAX_SPAN_MS {
        return points;
    }
    let count = |from: i64, to: i64| -> f64 {
        event_times.iter().filter(|t| **t >= from && **t <= to).count() as f64
    };

    if options.reset {
        let mut ti = first;
        loop {
            let mut t = ti;
            while t < ti + window_size_ms {
                if t > last {
                    break;
                }
                points.push(AhiPoint {
                    time: t,
                    ahi: count(ti, t) / hours,
                });
                t += WINDOW_STEP;
            }
            ti += window_size_ms;
            if ti >= last {
                break;
            }
        }
    } else {
        let mut ti = first;
        while ti < last {
            points.push(AhiPoint {
                time: ti,
                ahi: count(ti - window_size_ms, ti) / hours,
            });
            // Two increments per pass, exactly as in OSCAR.
            ti += WINDOW_STEP;
            ti += WINDOW_STEP;
        }
    }
    points.push(AhiPoint {
        time: last,
        ahi: 0.0,
    });
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A four-second raster, as the ring writes it. `None` is a dropout.
    fn raster(start_ms: i64, values: &[Option<u16>]) -> Vec<Sample> {
        values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                (
                    start_ms + i as i64 * 4000,
                    csv_reading(*v, SPO2_RANGE.0, SPO2_RANGE.1),
                )
            })
            .collect()
    }

    fn pulse_raster(start_ms: i64, values: &[Option<u16>]) -> Vec<Sample> {
        values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                (
                    start_ms + i as i64 * 4000,
                    csv_reading(*v, PULSE_RANGE.0, PULSE_RANGE.1),
                )
            })
            .collect()
    }

    fn triples(readings: &[OxiReading]) -> Vec<(i64, i64, f32)> {
        readings.iter().map(|r| (r.time, r.end, r.value)).collect()
    }

    fn flags(flags: &[OxiFlag]) -> Vec<(i64, f32, f32)> {
        flags
            .iter()
            .map(|f| (f.time, f.duration_seconds, f.size))
            .collect()
    }

    #[test]
    fn readings_store_only_changes_and_break_at_dropouts() {
        let samples = raster(0, &[Some(96), Some(96), Some(94), None, Some(95)]);
        // 96 runs from 0 and is closed at 8000 where 94 starts; the dropout at 12000 closes 94
        // and ends the list, so that last reading has no length; 95 is a list of its own, and
        // its level is written twice, once as the change and once to close the list off, as
        // OSCAR's `addChannel()` does.
        assert_eq!(
            triples(&oximetry_readings(&samples)),
            vec![
                (0, 8000, 96.0),
                (8000, 8000, 96.0),
                (8000, 12000, 94.0),
                (12000, 12000, 94.0),
                (16000, 16000, 95.0),
                (16000, 16000, 95.0),
            ]
        );
    }

    #[test]
    fn a_steady_recording_is_one_reading_and_its_close() {
        let samples = raster(0, &[Some(97); 4]);
        assert_eq!(
            triples(&oximetry_readings(&samples)),
            vec![(0, 12000, 97.0), (12000, 12000, 97.0)]
        );
    }

    #[test]
    fn out_of_range_values_are_dropouts() {
        assert_eq!(csv_reading(Some(96), SPO2_RANGE.0, SPO2_RANGE.1), 96.0);
        assert_eq!(csv_reading(Some(255), SPO2_RANGE.0, SPO2_RANGE.1), 0.0);
        assert_eq!(csv_reading(Some(255), PULSE_RANGE.0, PULSE_RANGE.1), 0.0);
        assert_eq!(csv_reading(Some(19), PULSE_RANGE.0, PULSE_RANGE.1), 0.0);
        assert_eq!(csv_reading(Some(20), PULSE_RANGE.0, PULSE_RANGE.1), 20.0);
        assert_eq!(csv_reading(None, SPO2_RANGE.0, SPO2_RANGE.1), 0.0);
    }

    #[test]
    fn percentile_is_weighted_by_time() {
        let readings = vec![
            OxiReading { time: 0, end: 1000, value: 90.0 },
            OxiReading { time: 1000, end: 10_000, value: 96.0 },
            OxiReading { time: 10_000, end: 10_000, value: 99.0 },
        ];
        // 90 lasts one second of ten, so the median is 96, not 96-ish by count.
        assert_eq!(spo2_percentile(&readings, 0, 50), 96.0);
        // The first ten percent of the time is at 90.
        assert_eq!(spo2_percentile(&readings, 0, 5), 90.0);
        // `until` cuts the readings off: only the first second counts.
        assert_eq!(spo2_percentile(&readings, 1000, 50), 90.0);
        assert_eq!(spo2_percentile(&[], 0, 50), 0.0);
    }

    #[test]
    fn a_rolling_baseline_drop_is_flagged_with_depth_and_length() {
        // Two minutes at 96 to fill the baseline window, a minute at 90, then 96 again.
        let mut values: Vec<Option<u16>> = vec![Some(96); 40];
        values.extend(vec![Some(90); 15]);
        values.extend(vec![Some(96); 10]);
        let readings = oximetry_readings(&raster(0, &values));
        let drops = calc_spo2_drop(&readings, SpO2DropOptions::default());
        // The drop runs 160000 to 220000 ms and is six points deep; it is stored at its end.
        assert_eq!(flags(&drops.flags), vec![(220_000, 60.0, 6.0)]);
        assert_eq!(drops.baseline, 96.0);
    }

    #[test]
    fn an_earlier_drop_is_left_out_of_the_next_baseline() {
        // 98, a minute at 90, twenty seconds at 98, another minute at 90. Without the
        // exclusion the second baseline would be 94 and the second drop only four deep.
        let mut values: Vec<Option<u16>> = vec![Some(98); 40];
        values.extend(vec![Some(90); 15]);
        values.extend(vec![Some(98); 5]);
        values.extend(vec![Some(90); 15]);
        values.extend(vec![Some(98); 10]);
        let readings = oximetry_readings(&raster(0, &values));
        let drops = calc_spo2_drop(&readings, SpO2DropOptions::default());
        assert_eq!(
            flags(&drops.flags),
            vec![(220_000, 60.0, 8.0), (300_000, 60.0, 8.0)]
        );
    }

    #[test]
    fn a_gap_ends_a_drop_where_the_data_stopped() {
        // Twelve seconds at 90, then the ring loses the finger for eight seconds.
        let mut values: Vec<Option<u16>> = vec![Some(96); 40];
        values.extend(vec![Some(90); 3]);
        values.extend(vec![None; 2]);
        values.extend(vec![Some(96); 10]);
        let readings = oximetry_readings(&raster(0, &values));
        let drops = calc_spo2_drop(&readings, SpO2DropOptions::default());
        // It ends at 172000, where the readings stop, not at 180000 where they come back.
        assert_eq!(flags(&drops.flags), vec![(172_000, 12.0, 6.0)]);
    }

    #[test]
    fn a_zero_reading_ends_a_drop() {
        // Devices that store SpO2 only when it changes write a 0 for a dropout rather than
        // starting a new list, so this branch is reached with readings built by hand.
        let readings = vec![
            OxiReading { time: 0, end: 120_000, value: 96.0 },
            OxiReading { time: 120_000, end: 140_000, value: 90.0 },
            OxiReading { time: 140_000, end: 160_000, value: 0.0 },
            OxiReading { time: 160_000, end: 160_000, value: 96.0 },
        ];
        let drops = calc_spo2_drop(&readings, SpO2DropOptions::default());
        // The drop ends at 140000, where the zero starts.
        assert_eq!(flags(&drops.flags), vec![(140_000, 20.0, 6.0)]);
    }

    #[test]
    fn a_short_dip_is_not_a_drop() {
        // The dip lasts 4 s, under the 8 s the default asks for.
        let mut values: Vec<Option<u16>> = vec![Some(96); 40];
        values.push(Some(90));
        values.extend(vec![Some(96); 10]);
        let readings = oximetry_readings(&raster(0, &values));
        assert!(calc_spo2_drop(&readings, SpO2DropOptions::default())
            .flags
            .is_empty());
    }

    #[test]
    fn the_start_of_a_recording_has_no_rolling_baseline() {
        // Only half a minute of data, less than half the 120 s window.
        let values: Vec<Option<u16>> = vec![Some(80); 8];
        let readings = oximetry_readings(&raster(0, &values));
        let drops = calc_spo2_drop(&readings, SpO2DropOptions::default());
        assert!(drops.flags.is_empty());
        assert_eq!(drops.baseline, 0.0);
    }

    #[test]
    fn a_manual_baseline_needs_no_history() {
        let values: Vec<Option<u16>> = vec![Some(88); 10];
        let readings = oximetry_readings(&raster(0, &values));
        let drops = calc_spo2_drop(
            &readings,
            SpO2DropOptions {
                method: SpO2BaselineMethod::Manual,
                ..SpO2DropOptions::default()
            },
        );
        // 95 manual baseline minus 88, over the 36 s the readings cover.
        assert_eq!(flags(&drops.flags), vec![(36_000, 36.0, 7.0)]);
        assert_eq!(drops.baseline, 95.0);
    }

    #[test]
    fn a_whole_night_baseline_is_the_median_of_the_recording() {
        let mut values: Vec<Option<u16>> = vec![Some(97); 30];
        values.extend(vec![Some(91); 10]);
        let readings = oximetry_readings(&raster(0, &values));
        let drops = calc_spo2_drop(
            &readings,
            SpO2DropOptions {
                method: SpO2BaselineMethod::WholeNight,
                ..SpO2DropOptions::default()
            },
        );
        assert_eq!(drops.baseline, 97.0);
        assert_eq!(flags(&drops.flags), vec![(156_000, 36.0, 6.0)]);
    }

    #[test]
    fn pulse_change_takes_the_largest_step_in_the_window() {
        let readings = oximetry_readings(&pulse_raster(
            0,
            &[Some(60), Some(61), Some(70), Some(66), Some(61)],
        ));
        // A ten-beat jump eight seconds in, then a nine-beat fall four seconds after that.
        assert_eq!(
            flags(&calc_pulse_change(&readings, PulseChangeOptions::default())),
            vec![(8000, 8.0, 10.0), (16_000, 4.0, 9.0)]
        );
    }

    #[test]
    fn a_steady_pulse_is_not_flagged() {
        let readings = oximetry_readings(&pulse_raster(0, &[Some(62); 20]));
        assert!(calc_pulse_change(&readings, PulseChangeOptions::default()).is_empty());
    }

    #[test]
    fn a_change_just_outside_the_window_is_not_flagged() {
        // The step comes twelve seconds later, past the eight-second window.
        let readings = oximetry_readings(&pulse_raster(
            0,
            &[Some(60), Some(60), Some(60), Some(60), Some(80)],
        ));
        let found = calc_pulse_change(&readings, PulseChangeOptions::default());
        // The reading at 0 cannot see the step: the level only changes at 16000, which is past
        // its window. The change is found from the closing reading of the old level, which sits
        // at the same instant, so the flag has no length at all.
        assert_eq!(flags(&found), vec![(16_000, 0.0, 20.0)]);
    }

    #[test]
    fn the_rolling_ahi_steps_by_sixty_seconds() {
        // Two events, one hour window, a two-hour session.
        let (first, last) = (0i64, 7_200_000i64);
        let events = vec![600_000i64, 1_200_000];
        let points = calc_ahi_graph(first, last, &events, AhiGraphOptions::default());
        // 120 windows of 60 s across two hours, plus the closing zero.
        assert_eq!(points.len(), 121);
        assert_eq!(points[0], AhiPoint { time: 0, ahi: 0.0 });
        assert_eq!(points[1].time, 60_000);
        assert_eq!(points[2].time, 120_000);
        assert_eq!(points.last(), Some(&AhiPoint { time: last, ahi: 0.0 }));
        // At ten minutes the first event is in the trailing hour, at twenty both are.
        assert_eq!(
            points.iter().find(|p| p.time == 600_000).unwrap().ahi,
            1.0
        );
        assert_eq!(
            points.iter().find(|p| p.time == 1_200_000).unwrap().ahi,
            2.0
        );
        // Two hours in, both have fallen out of the window.
        assert_eq!(points.iter().find(|p| p.time == 7_140_000).unwrap().ahi, 0.0);
    }

    #[test]
    fn the_resetting_ahi_restarts_every_window() {
        let (first, last) = (0i64, 7_200_000i64);
        let events = vec![600_000i64, 1_200_000];
        let points = calc_ahi_graph(
            first,
            last,
            &events,
            AhiGraphOptions {
                window_minutes: DEFAULT_AHI_WINDOW_MINUTES,
                reset: true,
            },
        );
        // Two windows of 120 points each, 30 s apart, plus the closing zero.
        assert_eq!(points.len(), 241);
        assert_eq!(points[1].time, 30_000);
        assert_eq!(points[120].time, 3_600_000);
        // The count runs from the start of the window, so it only grows inside one.
        assert_eq!(points.iter().find(|p| p.time == 600_000).unwrap().ahi, 1.0);
        assert_eq!(points.iter().find(|p| p.time == 1_200_000).unwrap().ahi, 2.0);
        assert_eq!(points.iter().find(|p| p.time == 3_570_000).unwrap().ahi, 2.0);
        // The second window starts from nothing again.
        assert_eq!(points[120].ahi, 0.0);
    }

    #[test]
    fn an_implausible_span_gets_no_graph() {
        let points = calc_ahi_graph(0, 8 * 24 * 3_600_000, &[0], AhiGraphOptions::default());
        assert!(points.is_empty());
    }

    #[test]
    fn recordings_split_at_a_long_pause() {
        let mut samples = raster(0, &[Some(96), Some(96)]);
        samples.extend(raster(1_000_000, &[Some(95), Some(95)]));
        let recordings = split_recordings(&samples, DEFAULT_OXIMETRY_GAP_SECONDS);
        assert_eq!(recordings.len(), 2);
        assert_eq!(recordings[0].len(), 2);
        // A pause of exactly the limit is not a split.
        let mut tight = raster(0, &[Some(96)]);
        tight.extend(raster(DEFAULT_OXIMETRY_GAP_SECONDS * 1000, &[Some(95)]));
        assert_eq!(split_recordings(&tight, DEFAULT_OXIMETRY_GAP_SECONDS).len(), 1);
        // A recording without a single reading is dropped.
        assert!(split_recordings(&raster(0, &[None, None]), DEFAULT_OXIMETRY_GAP_SECONDS).is_empty());
    }
}
