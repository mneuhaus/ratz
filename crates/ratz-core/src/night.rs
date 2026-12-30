//! The figures of one night, from all three sources.

use std::collections::BTreeMap;

use chrono::{NaiveDate, NaiveDateTime};
use chrono_tz::Tz;
use serde::Serialize;

use crate::calcs::{
    self, PulseChangeOptions, SpO2DropOptions, DEFAULT_OXIMETRY_GAP_SECONDS, PULSE_RANGE,
    SPO2_RANGE,
};
use crate::clock::Lag;
use crate::mat::{MatData, MatNight, Stage};
use crate::nights::{DecodedNight, NightSource, SourcesPresent, NIGHT_AHI_KINDS};
use crate::num::{max_or_zero, percentile_sorted};
use crate::prisma_events::{EventKind, SessionSettings};
use crate::ring::{local_timestamp, RingData};
use crate::timeline::{StageEvents, TIMELINE_CENTRAL_KINDS, TIMELINE_OBSTRUCTIVE_KINDS};

/// How far below the maximum setting still counts as "at the maximum".
/// OSCAR's `Insights::kAtMaxToleranceCmH2O`.
pub const AT_MAX_TOLERANCE: f64 = 0.2;
/// Oxygen saturation under which time is counted as T90.
pub const SPO2_LOW_THRESHOLD: u16 = 90;
/// Oxygen saturation at or under which time is counted as well.
pub const SPO2_MILD_THRESHOLD: u16 = 92;
/// How far outside the mask-on span ring samples still belong to the night.
pub const RING_MARGIN_MINUTES: i64 = 30;

/// Device channel labels the figures read.
const LEAK: &str = "LeakFlowBreath";
/// The pressure actually delivered, which swings between the exhale and the inhale level with
/// every breath when pressure relief is on.
const PRESSURE: &str = "Pressure";
/// The pressure the automatic regulates to — the level the machine has decided on, without the
/// per-breath relief swing. This is the one a person means by "the pressure tonight".
const SET_PRESSURE: &str = "CPAPPressure";
/// The relief level the machine drops to while breathing out. Equal to [`SET_PRESSURE`] when
/// pressure relief is off.
const EXHALE_PRESSURE: &str = "EPAP";
/// The pressure measured at the mask, overshoot and all.
const MEASURED_PRESSURE: &str = "PressureMeasured";

/// Median, 95th percentile and maximum of a channel over the night.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct ChannelStats {
    pub median: f64,
    pub p95: f64,
    pub max: f64,
    /// Samples the figures were taken from.
    pub samples: usize,
}

impl ChannelStats {
    fn of(values: &mut [f64]) -> ChannelStats {
        values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        ChannelStats {
            median: percentile_sorted(values, 50.0),
            p95: percentile_sorted(values, 95.0),
            max: max_or_zero(values),
            samples: values.len(),
        }
    }
}

/// What the oximeter ring saw during the night.
#[derive(Debug, Clone, Serialize)]
pub struct RingSummary {
    /// Samples inside the night window.
    pub samples: usize,
    /// Seconds between samples, as measured.
    pub period_seconds: i64,
    pub spo2_median: Option<u16>,
    pub spo2_min: Option<u16>,
    /// Minutes with oxygen saturation under 90 %.
    pub minutes_below_90: f64,
    /// Minutes with oxygen saturation at or under 92 %.
    pub minutes_at_or_below_92: f64,
    pub pulse_median: Option<u16>,
    pub pulse_min: Option<u16>,
    pub pulse_max: Option<u16>,
    /// OSCAR's SpO2 drops.
    pub spo2_drops: usize,
    pub spo2_drops_per_hour: f64,
    /// The baseline OSCAR's rolling method arrived at, averaged over the recordings.
    pub spo2_baseline: f64,
    /// OSCAR's pulse changes.
    pub pulse_changes: usize,
    pub pulse_changes_per_hour: f64,
    /// Stretches the ring recorded nothing in.
    pub gaps: usize,
    /// Hours the ring itself covered, which is what the per-hour figures divide by.
    pub hours: f64,
}

/// One oxygen drop OSCAR's rolling method flagged, as a span of real local time. A graph shades
/// these under the SpO2 curve; [`RingSummary::spo2_drops`] counts the same spans.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct SpO2Drop {
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    /// How far under the rolling baseline the lowest reading of the drop was, in points.
    pub size: f64,
}

/// The oxygen drops in a window of real local time, with the baseline they were measured
/// against (the mean over the recordings the window splits into, as OSCAR's CSV importer
/// feeds them).
pub fn spo2_drops(
    ring: &RingData,
    from: NaiveDateTime,
    to: NaiveDateTime,
    tz: Tz,
) -> (Vec<SpO2Drop>, f64) {
    let samples: Vec<calcs::Sample> = ring
        .between(from, to)
        .iter()
        .map(|s| {
            (
                local_timestamp(s.at, tz) * 1000,
                calcs::csv_reading(s.spo2, SPO2_RANGE.0, SPO2_RANGE.1),
            )
        })
        .collect();
    let local = |millis: i64| {
        chrono::DateTime::from_timestamp_millis(millis).map(|u| u.with_timezone(&tz).naive_local())
    };
    let mut drops = Vec::new();
    let mut baseline_sum = 0.0f64;
    let mut baseline_count = 0usize;
    for recording in calcs::split_recordings(&samples, DEFAULT_OXIMETRY_GAP_SECONDS) {
        let readings = calcs::oximetry_readings(&recording);
        let result = calcs::calc_spo2_drop(&readings, SpO2DropOptions::default());
        for flag in &result.flags {
            // A flag is stamped at the end of the drop and carries its length.
            let length = (f64::from(flag.duration_seconds) * 1000.0) as i64;
            if let (Some(start), Some(end)) = (local(flag.time - length), local(flag.time)) {
                drops.push(SpO2Drop {
                    from: start,
                    to: end,
                    size: f64::from(flag.size),
                });
            }
        }
        if result.baseline > 0.0 {
            baseline_sum += f64::from(result.baseline);
            baseline_count += 1;
        }
    }
    let baseline = if baseline_count > 0 {
        baseline_sum / baseline_count as f64
    } else {
        0.0
    };
    (drops, baseline)
}

/// What the sleep mat saw. Its stages are the device's estimate, not a scored study.
#[derive(Debug, Clone, Serialize)]
pub struct MatSummary {
    /// The wake-up date the file is named after.
    pub date: String,
    /// Minutes in each stage, from the segment lengths.
    pub minutes_per_stage: BTreeMap<Stage, f64>,
    /// The numeric fields of the night's summary, as the cloud sent them.
    pub summary: BTreeMap<String, f64>,
    /// `night_events`, by the cloud's own event number.
    pub night_events: BTreeMap<String, Vec<i64>>,
}

/// One session of the night in the detail view.
#[derive(Debug, Clone, Serialize)]
pub struct SessionSummary {
    pub id: u64,
    pub start_device: NaiveDateTime,
    pub end_device: NaiveDateTime,
    pub start_real: NaiveDateTime,
    pub end_real: NaiveDateTime,
    pub hours: f64,
    /// `true` for a short daytime session the night rule left out.
    pub nap: bool,
    pub events: usize,
}

/// Everything known about one night.
#[derive(Debug, Clone, Serialize)]
pub struct NightDetail {
    /// Night key: the date of the evening the night starts.
    pub date: NaiveDate,
    pub day_folder: Option<String>,
    pub source: NightSource,
    pub sources: SourcesPresent,
    /// The CPAP clock lag applied to this night's device times.
    pub lag: Lag,
    /// Hours with the mask on.
    pub hours: f64,
    /// Events per hour over [`NIGHT_AHI_KINDS`].
    pub ahi: f64,
    /// Events per hour the way OSCAR counts them: the leak hypopnea is left out. `None` for a
    /// night taken from the device's statistics, which do not say how it classified them.
    pub ahi_oscar: Option<f64>,
    /// Obstructive apneas and hypopneas per hour, `None` without scored events.
    pub obstructive_index: Option<f64>,
    /// Central apneas and hypopneas per hour, `None` without scored events.
    pub central_index: Option<f64>,
    /// Flow limitations the device scored, `None` without scored events.
    pub flow_limitation_count: Option<usize>,
    /// Every event kind by name, with how many there were. Empty without scored events.
    pub event_counts: BTreeMap<EventKind, usize>,
    /// The pressure delivered breath by breath, in hPa. With pressure relief on this swings
    /// between the exhale and the inhale level, so its median sits below the set pressure.
    pub pressure: Option<ChannelStats>,
    /// The pressure the automatic regulated to, in hPa: the level the machine settled on.
    /// This is what the chart draws as a line and what the figures above it report.
    pub set_pressure: Option<ChannelStats>,
    /// The relief level during exhalation, in hPa. Equal to [`NightDetail::set_pressure`] when
    /// pressure relief is off, which is how the chart decides whether to draw a second line.
    pub exhale_pressure: Option<ChannelStats>,
    /// The pressure measured at the mask, in hPa.
    pub measured_pressure: Option<ChannelStats>,
    /// Share of mask-on samples whose **set** pressure sat at the configured maximum, counting
    /// anything within [`AT_MAX_TOLERANCE`] of it.
    ///
    /// Measured on the set pressure, not on the delivered one: the question is how long the
    /// machine held the top of its range, and the delivered pressure only touches the top at
    /// the peak of each breath.
    pub share_at_pressure_max: Option<f64>,
    /// How far below the maximum setting still counted, so the figure can be reproduced or
    /// recomputed with another tolerance.
    pub pressure_max_tolerance: f64,
    /// Leak in l/min.
    pub leak: Option<ChannelStats>,
    /// The settings in force.
    pub settings: Option<SessionSettings>,
    pub sessions: Vec<SessionSummary>,
    pub ring: Option<RingSummary>,
    pub mat: Option<MatSummary>,
    /// Events per sleep stage, most time first.
    pub events_per_stage: Vec<StageEvents>,
    /// What the device's own daily statistics say, when it has an entry.
    pub device_hours: Option<f64>,
    pub device_ahi: Option<f64>,
}

/// Builds the figures of one night.
pub fn summarise(
    night: &DecodedNight,
    ring: &RingData,
    mat: &MatData,
    tz: Tz,
    events_per_stage: Vec<StageEvents>,
) -> NightDetail {
    let hours = night.hours();
    let raw_hours = night.raw_seconds() as f64 / 3600.0;
    let counts = night.event_counts();

    let gather = |label: &str| -> Vec<f64> {
        night
            .sessions
            .iter()
            .filter_map(|session| session.channel(label))
            .flatten()
            .collect()
    };
    let mut pressure_values = gather(PRESSURE);
    let set_pressure_values = gather(SET_PRESSURE);
    let mut exhale_values = gather(EXHALE_PRESSURE);
    let mut measured_values = gather(MEASURED_PRESSURE);
    let mut leak_values = gather(LEAK);
    // A night with no raw files still knows what the machine was set to: the device writes its
    // configuration into every day of its own statistics.
    let settings = night.settings().cloned().or_else(|| {
        night
            .device_day
            .as_ref()
            .and_then(|day| day.settings.clone())
    });
    let share_at_pressure_max = settings
        .as_ref()
        .and_then(|s| s.pressure_max)
        .filter(|_| !set_pressure_values.is_empty())
        .map(|max| {
            let threshold = max - AT_MAX_TOLERANCE;
            let at_max = set_pressure_values.iter().filter(|v| **v >= threshold).count();
            at_max as f64 / set_pressure_values.len() as f64
        });
    let mut set_pressure_values = set_pressure_values;
    let pressure = (!pressure_values.is_empty()).then(|| ChannelStats::of(&mut pressure_values));
    let set_pressure =
        (!set_pressure_values.is_empty()).then(|| ChannelStats::of(&mut set_pressure_values));
    let exhale_pressure =
        (!exhale_values.is_empty()).then(|| ChannelStats::of(&mut exhale_values));
    let measured_pressure =
        (!measured_values.is_empty()).then(|| ChannelStats::of(&mut measured_values));
    let leak = (!leak_values.is_empty()).then(|| ChannelStats::of(&mut leak_values));

    let span = night.real_span();
    let ring_summary = span.and_then(|(from, to)| summarise_ring(ring, from, to, tz));
    let mat_summary = span.and_then(|(from, to)| {
        mat.best_overlap(local_timestamp(from, tz), local_timestamp(to, tz))
            .map(summarise_mat)
    });

    let sessions = night
        .sessions
        .iter()
        .chain(night.naps.iter())
        .map(|s| SessionSummary {
            id: s.id,
            start_device: s.start_device,
            end_device: s.end_device(),
            start_real: s.start_real,
            end_real: s.end_real(),
            hours: s.seconds as f64 / 3600.0,
            nap: s.nap,
            events: s.events.len(),
        })
        .collect();

    let ahi_events: usize = counts
        .iter()
        .filter(|(kind, _)| NIGHT_AHI_KINDS.contains(kind))
        .map(|(_, count)| *count)
        .sum();
    let oscar_events: usize = counts
        .iter()
        .filter(|(kind, _)| kind.in_oscar_ahi())
        .map(|(_, count)| *count)
        .sum();
    let per_hour = |count: usize| {
        if raw_hours > 0.0 {
            count as f64 / raw_hours
        } else {
            0.0
        }
    };
    // A night taken from the device statistics has no raw events to divide, so its AHI is the
    // device's own and nothing can be said about how it classified them.
    let from_device = matches!(night.source, NightSource::DeviceStatistics);
    let device_ahi = night
        .device_day
        .as_ref()
        .filter(|d| d.hours() > 0.0)
        .map(|d| d.ahi_events as f64 / d.hours());
    let scored = !from_device && raw_hours > 0.0;
    let ahi = match (from_device, device_ahi) {
        (true, Some(device_ahi)) => device_ahi,
        _ => per_hour(ahi_events),
    };

    NightDetail {
        date: night.date,
        day_folder: night.day_folder.clone(),
        source: night.source,
        sources: SourcesPresent {
            cpap_raw: !night.sessions.is_empty() || !night.naps.is_empty(),
            cpap_device: night.device_day.is_some(),
            ring: ring_summary.is_some(),
            mat: mat_summary.is_some(),
        },
        lag: night.lag,
        hours,
        ahi,
        ahi_oscar: scored.then(|| per_hour(oscar_events)),
        obstructive_index: scored.then(|| night.index_of(&TIMELINE_OBSTRUCTIVE_KINDS)),
        central_index: scored.then(|| night.index_of(&TIMELINE_CENTRAL_KINDS)),
        flow_limitation_count: scored
            .then(|| counts.get(&EventKind::FlowLimitation).copied().unwrap_or(0)),
        event_counts: counts,
        pressure,
        set_pressure,
        exhale_pressure,
        measured_pressure,
        share_at_pressure_max,
        pressure_max_tolerance: AT_MAX_TOLERANCE,
        leak,
        settings,
        sessions,
        ring: ring_summary,
        mat: mat_summary,
        events_per_stage,
        device_hours: night.device_day.as_ref().map(|d| d.hours()),
        device_ahi,
    }
}

fn summarise_ring(
    ring: &RingData,
    from: NaiveDateTime,
    to: NaiveDateTime,
    tz: Tz,
) -> Option<RingSummary> {
    let margin = chrono::Duration::minutes(RING_MARGIN_MINUTES);
    let window = ring.between(from - margin, to + margin);
    if window.is_empty() {
        return None;
    }
    let period = ring.period_seconds();
    let mut spo2: Vec<u16> = window.iter().filter_map(|s| s.spo2).collect();
    let mut pulse: Vec<u16> = window.iter().filter_map(|s| s.pulse).collect();
    spo2.sort_unstable();
    pulse.sort_unstable();
    let minutes_of = |count: usize| count as f64 * period as f64 / 60.0;

    // The two oximetry calculations run per recording, the way OSCAR's CSV importer feeds
    // them: a pause longer than the gap limit starts a new one.
    let (spo2_drops, spo2_baseline) = spo2_drops(ring, from - margin, to + margin, tz);
    let drops = spo2_drops.len();
    let pulse_samples: Vec<calcs::Sample> = window
        .iter()
        .map(|s| {
            (
                local_timestamp(s.at, tz) * 1000,
                calcs::csv_reading(s.pulse, PULSE_RANGE.0, PULSE_RANGE.1),
            )
        })
        .collect();
    let mut changes = 0usize;
    for recording in calcs::split_recordings(&pulse_samples, DEFAULT_OXIMETRY_GAP_SECONDS) {
        let readings = calcs::oximetry_readings(&recording);
        changes += calcs::calc_pulse_change(&readings, PulseChangeOptions::default()).len();
    }

    let hours = ((window[window.len() - 1].at - window[0].at).num_seconds() as f64) / 3600.0;
    let per_hour = |count: usize| if hours > 0.0 { count as f64 / hours } else { 0.0 };

    Some(RingSummary {
        samples: window.len(),
        period_seconds: period,
        spo2_median: spo2.get(spo2.len() / 2).copied(),
        spo2_min: spo2.first().copied(),
        minutes_below_90: minutes_of(spo2.iter().filter(|v| **v < SPO2_LOW_THRESHOLD).count()),
        minutes_at_or_below_92: minutes_of(
            spo2.iter().filter(|v| **v <= SPO2_MILD_THRESHOLD).count(),
        ),
        pulse_median: pulse.get(pulse.len() / 2).copied(),
        pulse_min: pulse.first().copied(),
        pulse_max: pulse.last().copied(),
        spo2_drops: drops,
        spo2_drops_per_hour: per_hour(drops),
        spo2_baseline,
        pulse_changes: changes,
        pulse_changes_per_hour: per_hour(changes),
        gaps: ring.gaps(from - margin, to + margin).len(),
        hours,
    })
}

fn summarise_mat(night: &MatNight) -> MatSummary {
    let mut summary = BTreeMap::new();
    for (key, value) in &night.summary {
        if let Some(number) = value.as_f64() {
            summary.insert(key.clone(), number);
        }
    }
    MatSummary {
        date: night.date.clone(),
        minutes_per_stage: night.minutes_per_stage(),
        summary,
        night_events: night.night_events(),
    }
}
