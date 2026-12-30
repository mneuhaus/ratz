// Ratz, GPL-3.0-only. See LICENSE.
//! What the window draws: plain data, no reader and no library behind it.
//!
//! Everything the chart shows is already in unix seconds here, so the lanes share one axis and
//! the window never has to think about which device a time came from. The real reader
//! ([`crate::library`]) and the demo generator ([`crate::demo`]) both produce these structures,
//! which is what lets the window be shown without any data at all.

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::NaiveDate;
use ratz_core::mat::Stage;
use ratz_core::prisma_events::EventKind;
use ratz_core::timeline::{self, Bucket};

use crate::fmt;
use crate::state::Extra;
use crate::theme::Ink;
use crate::viewport::Seconds;

/// From this window width down, in seconds, the breathing lane shows the flow waveform instead
/// of the minute volume. At about this width a single breath is a handful of pixels wide, which
/// is the point at which the waveform says more than the envelope of it does.
pub const FLOW_WAVEFORM_FROM: Seconds = 900.0;

/// One night in the list on the left.
#[derive(Debug, Clone)]
pub struct NightRow {
    pub date: NaiveDate,
    /// `Di 29.12.`
    pub label: String,
    /// The month heading this row groups under.
    pub month: String,
    pub hours: f64,
    pub events_per_hour: f64,
    pub cpap: bool,
    pub ring: bool,
    pub mat: bool,
    /// `false` for a night that exists only as device statistics: selectable, but quieter.
    pub raw: bool,
}

/// The samples of one drawn series.
#[derive(Debug, Clone)]
pub enum Samples {
    /// Evenly spaced: `t0` is the time of the first value, `dt` the spacing in seconds.
    Uniform {
        t0: Seconds,
        dt: f64,
        values: Arc<Vec<f64>>,
    },
    /// Irregular, in time order. `typical` is the usual gap between two samples, which is what
    /// decides how far from a sample the readout still answers.
    Points {
        typical: f64,
        points: Arc<Vec<(Seconds, f64)>>,
    },
}

impl Samples {
    /// An irregular series, with its usual sample spacing measured once.
    pub fn points(values: Vec<(Seconds, f64)>) -> Samples {
        let mut gaps: Vec<f64> = values.windows(2).map(|pair| pair[1].0 - pair[0].0).collect();
        gaps.sort_by(f64::total_cmp);
        let typical = gaps.get(gaps.len() / 2).copied().unwrap_or(1.0).max(1.0);
        Samples::Points {
            typical,
            points: Arc::new(values),
        }
    }

    /// The part of the series that falls in `[from, to)`, down to one bucket per pixel.
    pub fn envelope(&self, from: Seconds, to: Seconds, pixels: usize) -> Vec<Bucket> {
        match self {
            Samples::Uniform { t0, dt, values } => {
                timeline::envelope_uniform(*t0, *dt, values, from, to, pixels)
            }
            Samples::Points { points, .. } => timeline::envelope_points(points, from, to, pixels),
        }
    }

    /// The value at a moment, for the readout: the nearest sample within `tolerance` seconds.
    pub fn value_at(&self, at: Seconds, tolerance: f64) -> Option<f64> {
        match self {
            Samples::Uniform { t0, dt, values } => {
                if *dt <= 0.0 || values.is_empty() {
                    return None;
                }
                let index = ((at - t0) / dt).round();
                if index < 0.0 || index >= values.len() as f64 {
                    return None;
                }
                let index = index as usize;
                let distance = (t0 + index as f64 * dt - at).abs();
                (distance <= tolerance.max(*dt)).then(|| values[index])
            }
            Samples::Points { typical, points } => {
                if points.is_empty() {
                    return None;
                }
                let after = points.partition_point(|(time, _)| *time < at);
                let before = after.saturating_sub(1);
                // A series answers over its own sample spacing: one taken every minute still
                // reads at a two-minute zoom, while a stretch the ring did not record stays
                // empty rather than being filled in from far away.
                let reach = tolerance.max(typical * 1.5);
                [points.get(before), points.get(after)]
                    .into_iter()
                    .flatten()
                    .filter(|(time, _)| (time - at).abs() <= reach)
                    .min_by(|a, b| {
                        (a.0 - at)
                            .abs()
                            .partial_cmp(&(b.0 - at).abs())
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .map(|(_, value)| *value)
            }
        }
    }

    /// The lowest and highest value in the whole series.
    pub fn extent(&self) -> Option<(f64, f64)> {
        let fold = |values: &mut dyn Iterator<Item = f64>| {
            values.fold(None, |found: Option<(f64, f64)>, value| match found {
                Some((low, high)) => Some((low.min(value), high.max(value))),
                None => Some((value, value)),
            })
        };
        match self {
            Samples::Uniform { values, .. } => fold(&mut values.iter().copied()),
            Samples::Points { points, .. } => fold(&mut points.iter().map(|(_, value)| *value)),
        }
    }

    /// Every value, in time order.
    pub fn values(&self) -> Box<dyn Iterator<Item = f64> + '_> {
        match self {
            Samples::Uniform { values, .. } => Box::new(values.iter().copied()),
            Samples::Points { points, .. } => Box::new(points.iter().map(|(_, value)| *value)),
        }
    }

    /// The time of the first and the last sample.
    pub fn span(&self) -> Option<(Seconds, Seconds)> {
        match self {
            Samples::Uniform { t0, dt, values } => (!values.is_empty())
                .then(|| (*t0, *t0 + (values.len() - 1) as f64 * dt)),
            Samples::Points { points, .. } => Some((points.first()?.0, points.last()?.0)),
        }
    }
}

/// How a series is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// A line, which keeps the extremes of every pixel column it covers.
    Line,
    /// The same, drawn thinner: a second curve in the same lane, told apart by weight as well
    /// as by tone.
    Thin,
    /// Small bars from the lane's floor.
    Bars,
}

#[derive(Debug, Clone)]
pub struct Series {
    pub ink: Ink,
    pub shape: Shape,
    /// What the readout calls it, when a lane has more than one series.
    pub name: Option<&'static str>,
    pub samples: Samples,
}

/// A stretch of one sleep stage.
#[derive(Debug, Clone, Copy)]
pub struct StageSpan {
    pub from: Seconds,
    pub to: Seconds,
    pub stage: Stage,
}

/// A stretch shaded inside a lane, such as an oxygen drop.
#[derive(Debug, Clone, Copy)]
pub struct Shade {
    pub from: Seconds,
    pub to: Seconds,
}

/// A thin line across a lane at one value, such as the configured pressure maximum.
#[derive(Debug, Clone)]
pub struct Guide {
    pub value: f64,
    pub label: String,
}

/// One scored event, as the chart marks it.
#[derive(Debug, Clone)]
pub struct EventMark {
    pub from: Seconds,
    pub to: Seconds,
    pub ink: Ink,
    /// 0 for the apneas and hypopneas, 1 for the quieter row under them.
    pub row: u8,
    /// The German name shown when the mark is clicked.
    pub name: &'static str,
}

/// What a lane is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaneKind {
    /// The hypnogram band.
    Stages,
    /// Event marks, one row for the apneas and hypopneas and a quieter one under it.
    Events,
    /// Curves on the lane's own scale.
    Signal,
}

/// Which lane this is, so the window can find one without matching on its title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaneKey {
    Stages,
    Events,
    /// Events per hour, on a lane of its own rather than hidden under the marks.
    EventRate,
    Pressure,
    Leak,
    Oxygen,
    Breathing,
    Pulse,
    Movement,
}

impl LaneKey {
    /// The lane one of the switches under "Weitere Spuren" turns on.
    pub fn of(extra: Extra) -> LaneKey {
        match extra {
            Extra::Flow => LaneKey::Breathing,
            Extra::Pulse => LaneKey::Pulse,
            Extra::Movement => LaneKey::Movement,
        }
    }
}

/// A quiet bracket drawn over a lane with a count: the densest hour of the night.
#[derive(Debug, Clone)]
pub struct Bracket {
    pub from: Seconds,
    pub to: Seconds,
    /// How many of the night's events it holds, e.g. `12 von 31`.
    pub label: String,
}

/// What a lane shows instead of its usual face once the window is short enough. The breathing
/// lane uses this: a whole night of flow waveform is a grey block, so it shows the minute
/// volume until single breaths are actually wide enough to see.
#[derive(Debug, Clone)]
pub struct LaneDetail {
    /// From this window width down, in seconds, the detail is shown.
    pub from_window: Seconds,
    pub title: &'static str,
    pub unit: &'static str,
    pub y: (f64, f64),
    pub ticks: Vec<f64>,
    pub decimals: usize,
    pub series: Vec<Series>,
}

/// The face a lane is wearing at one zoom: everything a paint or a readout needs from it.
pub struct LaneFace<'a> {
    pub title: &'a str,
    pub unit: &'a str,
    pub y: (f64, f64),
    pub ticks: &'a [f64],
    pub decimals: usize,
    pub series: &'a [Series],
}

/// One lane of the chart.
#[derive(Debug, Clone)]
pub struct Lane {
    /// Which lane this is. The window matches on it rather than on the title, which changes
    /// with the interface language.
    pub key: LaneKey,
    /// The short German noun: `Druck`, `Leckage`, `Atemfluss` …
    pub title: &'static str,
    pub unit: &'static str,
    /// A quiet note next to the title, such as that the stages are an estimate.
    pub note: Option<&'static str>,
    pub kind: LaneKind,
    /// How much of the chart's height this lane takes, relative to the others.
    pub weight: f32,
    /// The height this lane needs to stay readable, whatever the window does.
    pub min_height: f32,
    pub y: (f64, f64),
    pub ticks: Vec<f64>,
    pub decimals: usize,
    /// Drawn behind the series and much paler: the pressure measured at the mask behind the
    /// pressure the machine set.
    pub band: Vec<Series>,
    pub series: Vec<Series>,
    pub stages: Vec<StageSpan>,
    pub shades: Vec<Shade>,
    pub marks: Vec<EventMark>,
    pub guides: Vec<Guide>,
    /// Colour chips next to the lane's name, so a colour never has to be guessed.
    pub legend: Vec<(Ink, &'static str)>,
    pub bracket: Option<Bracket>,
    pub detail: Option<Box<LaneDetail>>,
    /// Whether time without the mask on is shaded across this lane.
    pub follows_mask: bool,
    /// `Some` for a lane with no data: the chart collapses it to this one quiet line.
    pub empty: Option<String>,
}

impl Lane {
    /// Whether the lane has swapped its usual face for its detail at this zoom. A guide that
    /// belongs to the usual face — the 100 % line of the minute volume — means nothing over
    /// the flow waveform, so it is left out then.
    pub fn showing_detail(&self, window_seconds: Seconds) -> bool {
        self.detail.as_ref().is_some_and(|detail| {
            window_seconds <= detail.from_window && !detail.series.is_empty()
        })
    }

    /// What the lane shows at a given window width.
    pub fn face(&self, window_seconds: Seconds) -> LaneFace<'_> {
        match &self.detail {
            Some(detail) if window_seconds <= detail.from_window && !detail.series.is_empty() => {
                LaneFace {
                    title: detail.title,
                    unit: detail.unit,
                    y: detail.y,
                    ticks: &detail.ticks,
                    decimals: detail.decimals,
                    series: &detail.series,
                }
            }
            _ => LaneFace {
                title: self.title,
                unit: self.unit,
                y: self.y,
                ticks: &self.ticks,
                decimals: self.decimals,
                series: &self.series,
            },
        }
    }

    fn empty(key: LaneKey, title: &'static str, unit: &'static str, reason: String) -> Lane {
        Lane {
            empty: Some(reason),
            ..Lane::signal(key, title, unit, 0.0, (0.0, 1.0), 0, Vec::new())
        }
    }

    fn signal(
        key: LaneKey,
        title: &'static str,
        unit: &'static str,
        weight: f32,
        y: (f64, f64),
        decimals: usize,
        series: Vec<Series>,
    ) -> Lane {
        Lane {
            key,
            title,
            unit,
            note: None,
            kind: LaneKind::Signal,
            weight,
            min_height: 18.0,
            y,
            ticks: crate::viewport::value_ticks(y.0, y.1),
            decimals,
            band: Vec::new(),
            series,
            stages: Vec::new(),
            shades: Vec::new(),
            marks: Vec::new(),
            guides: Vec::new(),
            legend: Vec::new(),
            bracket: None,
            detail: None,
            follows_mask: false,
            empty: None,
        }
    }
}

/// One row of the "events per sleep stage" table.
#[derive(Debug, Clone)]
pub struct StageRow {
    pub stage: String,
    pub minutes: usize,
    pub events: usize,
    pub per_hour: f64,
}

/// How each of the six figures is written, so the big line, the small label and the quiet
/// third line of a tile always agree about units.
pub mod figures {
    use crate::fmt;

    /// `2,6 je Stunde`
    pub fn rate(value: f64) -> String {
        if crate::i18n::german() {
            format!("{} je Stunde", fmt::number(value, 1))
        } else {
            format!("{} an hour", fmt::number(value, 1))
        }
    }

    /// `8,5 hPa`
    pub fn pressure(value: f64) -> String {
        format!("{} hPa", fmt::number(value, 1))
    }

    /// `5 l/min`
    pub fn leak(value: f64) -> String {
        format!("{} l/min", fmt::number(value, 0))
    }

    /// `96 %`
    pub fn percent(value: f64) -> String {
        format!("{} %", fmt::number(value, 0))
    }
}

/// One figure above the chart. Six of them, each with its unit inside the number line, a second
/// line that splits the figure up, and a third that says what the fortnight before looked like.
#[derive(Debug, Clone)]
pub struct Tile {
    pub label: String,
    pub value: String,
    pub second: Option<String>,
    /// The person's own context: `14 Nächte: 5,3`.
    pub third: Option<String>,
    /// `true` for a source that said nothing: shown quietly, never as a zero.
    pub missing: bool,
}

impl Tile {
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Tile {
        Tile {
            label: label.into(),
            value: value.into(),
            second: None,
            third: None,
            missing: false,
        }
    }

    pub fn with(mut self, second: impl Into<String>) -> Tile {
        self.second = Some(second.into());
        self
    }

    /// The quiet third line, from a baseline that exists. `shape` writes the median in the
    /// same units as the line above it, so the two can be read against each other.
    pub fn context(
        mut self,
        baseline: Option<ratz_core::Baseline>,
        shape: impl Fn(f64) -> String,
    ) -> Tile {
        self.third = baseline.map(|baseline| {
            baseline.tile_line(
                &shape(baseline.median),
                if crate::i18n::german() {
                    ratz_core::Lang::De
                } else {
                    ratz_core::Lang::En
                },
            )
        });
        self
    }

    pub fn missing(label: impl Into<String>) -> Tile {
        Tile {
            label: label.into(),
            value: crate::tr!("no data", "keine Daten").into(),
            second: None,
            third: None,
            missing: true,
        }
    }
}

/// One night, ready to draw.
#[derive(Debug, Clone)]
pub struct NightModel {
    pub date: NaiveDate,
    /// The zone every time in this model is expressed in, so the axis can print a clock.
    pub tz: chrono_tz::Tz,
    /// `Nacht vom 29. auf den 30.12.2026`
    pub title: String,
    /// The settings in force, as one line.
    pub settings: String,
    /// The clock correction, quietly.
    pub clock_note: Option<String>,
    /// "Die Nacht in Kürze": the night in four to six plain sentences, straight from the core.
    pub brief: Vec<String>,
    pub tiles: Vec<Tile>,
    /// `false` for a night the card holds no curves for: the chart is left out entirely rather
    /// than drawn as an empty box.
    pub curves: bool,
    /// The whole night, unix seconds.
    pub span: (Seconds, Seconds),
    /// The stretches with the mask on.
    pub mask_on: Vec<(Seconds, Seconds)>,
    pub lanes: Vec<Lane>,
    pub stage_rows: Vec<StageRow>,
    pub kind_counts: Vec<(String, usize)>,
    /// The few figures a night without curves still has, as label and value.
    pub device_rows: Vec<(String, String)>,
}

/// The German name of an event kind, and which column of the chart it belongs in.
pub fn event_name(kind: EventKind) -> &'static str {
    match kind {
        EventKind::Obstructive => crate::tr!("Obstructive apnea", "Obstruktive Apnoe"),
        EventKind::ClearAirway => crate::tr!("Central apnea", "Zentrale Apnoe"),
        EventKind::ApneaLeakage => crate::tr!("Apnea during leakage", "Apnoe bei Leckage"),
        EventKind::ApneaHighPressure => {
            crate::tr!("Apnea at the pressure limit", "Apnoe am Druckmaximum")
        }
        EventKind::ApneaMovement => crate::tr!("Apnea during movement", "Apnoe bei Bewegung"),
        EventKind::ObstructiveHypopnea => {
            crate::tr!("Obstructive hypopnea", "Obstruktive Hypopnoe")
        }
        EventKind::CentralHypopnea => crate::tr!("Central hypopnea", "Zentrale Hypopnoe"),
        EventKind::HypopneaLeakage => crate::tr!("Hypopnea during leakage", "Hypopnoe bei Leckage"),
        EventKind::Rera => crate::tr!("RERA", "RERA"),
        EventKind::Snore => crate::tr!("Snoring", "Schnarchen"),
        EventKind::FlowLimitation => crate::tr!("Flow limitation", "Flusslimitation"),
        EventKind::CsRespiration => crate::tr!("Cheyne-Stokes breathing", "Cheyne-Stokes-Atmung"),
        EventKind::TimedBreath => crate::tr!("Timed breath", "Zeitgesteuerter Atemzug"),
        EventKind::SoftStart => crate::tr!("softSTART", "softSTART"),
        EventKind::Artifact => crate::tr!("Artefact", "Artefakt"),
        EventKind::CriticalLeakage => crate::tr!("Critical leakage", "Kritische Leckage"),
        EventKind::LeakageAlarm => crate::tr!("Leakage alarm", "Leckage-Alarm"),
        EventKind::SuddenEndOfLeakage => crate::tr!("Leakage ended", "Leckage beendet"),
        EventKind::Disconnection => crate::tr!("Disconnected", "Getrennt"),
        EventKind::EpochSevereObstruction => {
            crate::tr!("Epoch: severe obstruction", "Epoche: starke Obstruktion")
        }
        EventKind::EpochMildObstruction => {
            crate::tr!("Epoch: mild obstruction", "Epoche: leichte Obstruktion")
        }
        EventKind::EpochFlowLimitation => {
            crate::tr!("Epoch: flow limitation", "Epoche: Flusslimitation")
        }
        EventKind::EpochSnore => crate::tr!("Epoch: snoring", "Epoche: Schnarchen"),
        EventKind::EpochPeriodicBreathing => {
            crate::tr!("Epoch: periodic breathing", "Epoche: periodische Atmung")
        }
        EventKind::EpochDeepSleep => crate::tr!("Epoch: deep sleep", "Epoche: Tiefschlaf"),
        EventKind::Unknown => crate::tr!("Unknown", "Unbekannt"),
    }
}

/// Which colour an event kind is marked in, and which row it sits on. `None` for the kinds the
/// chart does not mark at all.
pub fn event_ink(kind: EventKind) -> Option<(Ink, u8)> {
    match kind {
        EventKind::Obstructive | EventKind::ObstructiveHypopnea => Some((Ink::Obstructive, 0)),
        EventKind::ClearAirway | EventKind::CentralHypopnea => Some((Ink::Central, 0)),
        // Counted in the events per hour, but the device did not say which kind they were.
        EventKind::ApneaLeakage
        | EventKind::ApneaHighPressure
        | EventKind::ApneaMovement
        | EventKind::HypopneaLeakage => Some((Ink::Unclassified, 0)),
        EventKind::FlowLimitation | EventKind::Rera => Some((Ink::Quiet, 1)),
        _ => None,
    }
}

/// The German name of a sleep stage.
pub fn stage_name(stage: Option<Stage>) -> String {
    match stage {
        Some(Stage::Awake) => crate::tr!("awake", "wach").into(),
        Some(Stage::Rem) => "REM".into(),
        Some(Stage::Light) => crate::tr!("light", "leicht").into(),
        Some(Stage::Deep) => crate::tr!("deep", "tief").into(),
        Some(Stage::Unknown) => crate::tr!("unknown", "unbekannt").into(),
        None => crate::tr!("no mat", "keine Matte").into(),
    }
}

/// Where a stage sits in the band, 0 for awake down to 3 for deep sleep.
pub fn stage_depth(stage: Stage) -> Option<usize> {
    match stage {
        Stage::Awake => Some(0),
        Stage::Rem => Some(1),
        Stage::Light => Some(2),
        Stage::Deep => Some(3),
        Stage::Unknown => None,
    }
}

/// Everything the lanes are built from, whatever produced it.
pub struct LaneInput {
    pub stages: Vec<StageSpan>,
    pub marks: Vec<EventMark>,
    pub ahi: Vec<(Seconds, f64)>,
    /// The densest hour, when the night has one worth marking.
    pub dense_hour: Option<Bracket>,
    /// The pressure the machine regulated to, one series per session.
    pub set_pressure: Vec<Samples>,
    /// The relief level it dropped to while breathing out.
    pub exhale_pressure: Vec<Samples>,
    /// The pressure measured at the mask: the pale band behind the two.
    pub measured_pressure: Vec<Samples>,
    /// Whether the relief level really sits below the set pressure, which is what decides
    /// against drawing two lines on top of each other with relief switched off.
    pub relief_apart: bool,
    pub pressure_limits: (Option<f64>, Option<f64>),
    pub leak: Vec<Samples>,
    /// The relative minute volume: what the breathing lane shows over a whole night.
    pub minute_volume: Vec<Samples>,
    /// The flow waveform: what it shows once single breaths are wide enough to see.
    pub flow: Vec<Samples>,
    pub spo2: Option<Samples>,
    pub spo2_drops: Vec<Shade>,
    pub ring_pulse: Option<Samples>,
    pub mat_pulse: Option<Samples>,
    pub movement: Option<Samples>,
}

impl LaneInput {
    pub fn empty() -> LaneInput {
        LaneInput {
            stages: Vec::new(),
            marks: Vec::new(),
            ahi: Vec::new(),
            dense_hour: None,
            set_pressure: Vec::new(),
            exhale_pressure: Vec::new(),
            measured_pressure: Vec::new(),
            relief_apart: false,
            pressure_limits: (None, None),
            leak: Vec::new(),
            minute_volume: Vec::new(),
            flow: Vec::new(),
            spo2: None,
            spo2_drops: Vec::new(),
            ring_pulse: None,
            mat_pulse: None,
            movement: None,
        }
    }
}

/// Lays the lanes out in the fixed order the window shows them in.
///
/// Six lanes are always there; `extra` says which of the three quieter ones were switched on
/// under "Weitere Spuren". A lane whose source said nothing stays in the list, in its place,
/// and collapses to one line of text rather than disappearing — so the order of the chart never
/// depends on which sources a night happens to have.
pub fn lanes(input: LaneInput, extra: &[Extra]) -> Vec<Lane> {
    let mut lanes = Vec::new();

    // Sleep stages, the mat's own estimate.
    lanes.push(if input.stages.is_empty() {
        Lane::empty(
            LaneKey::Stages,
            crate::tr!("Sleep stages", "Schlafphasen"),
            "",
            crate::tr!("no sleep mat for this night", "keine Matte für diese Nacht").into(),
        )
    } else {
        Lane {
            note: Some(crate::tr!("estimate", "Schätzung")),
            kind: LaneKind::Stages,
            stages: input.stages,
            // The band names its own four rows; a numeric scale would mean nothing here.
            ticks: Vec::new(),
            // Four rows that each have to carry a name: this lane never shrinks below that.
            min_height: 50.0,
            ..Lane::signal(
                LaneKey::Stages,
                crate::tr!("Sleep stages", "Schlafphasen"),
                "",
                1.0,
                (0.0, 4.0),
                0,
                Vec::new(),
            )
        }
    });

    // The events themselves: marks, their colours named next to the lane, and a bracket over
    // the densest hour. No curve at all here — the rate has a lane of its own below.
    lanes.push(if input.marks.is_empty() {
        Lane::empty(
            LaneKey::Events,
            crate::tr!("Events", "Ereignisse"),
            "",
            crate::tr!("no scored events", "keine bewerteten Ereignisse").into(),
        )
    } else {
        Lane {
            kind: LaneKind::Events,
            marks: input.marks,
            legend: vec![
                (Ink::Obstructive, crate::tr!("obstructive", "obstruktiv")),
                (Ink::Central, crate::tr!("central", "zentral")),
                (
                    Ink::Quiet,
                    crate::tr!("flow limitation / RERA", "Flusslimitation / RERA"),
                ),
            ],
            bracket: input.dense_hour,
            follows_mask: true,
            ticks: Vec::new(),
            // Two rows of marks, a bracket above them and three colour chips beside them.
            min_height: 62.0,
            ..Lane::signal(
                LaneKey::Events,
                crate::tr!("Events", "Ereignisse"),
                "",
                0.9,
                (0.0, 1.0),
                0,
                Vec::new(),
            )
        }
    });

    // Events per hour, where it can actually be read against a scale.
    lanes.push(if input.ahi.is_empty() {
        Lane::empty(
            LaneKey::EventRate,
            crate::tr!("Events an hour", "Ereignisse/h"),
            "",
            crate::tr!("no scored events", "keine bewerteten Ereignisse").into(),
        )
    } else {
        let top = input
            .ahi
            .iter()
            .map(|(_, value)| *value)
            .fold(10.0f64, f64::max)
            .ceil();
        Lane {
            follows_mask: true,
            ..Lane::signal(
                LaneKey::EventRate,
                crate::tr!("Events an hour", "Ereignisse/h"),
                "",
                0.8,
                (0.0, top),
                0,
                vec![Series {
                    ink: Ink::Muted,
                    shape: Shape::Line,
                    name: None,
                    samples: Samples::points(input.ahi),
                }],
            )
        }
    });

    // Pressure: the level the machine set, drawn as a clean line, with what was measured at the
    // mask as a pale band behind it, and the configured range as hairlines.
    lanes.push(if input.set_pressure.is_empty() && input.measured_pressure.is_empty() {
        Lane::empty(
            LaneKey::Pressure,
            crate::tr!("Pressure", "Druck"),
            "hPa",
            crate::tr!("no signal files", "keine Signaldateien").into(),
        )
    } else {
        // Stretches where the machine delivers nothing read as zero, and softSTART begins well
        // under the set minimum; both would squash the range the therapy actually ran in. The
        // scale therefore follows the configured range and reaches at most this far below it.
        const BELOW_SETTING: f64 = 3.0;
        let drawn: Vec<&Vec<Samples>> = vec![&input.set_pressure, &input.exhale_pressure];
        let (low, high) = drawn
            .into_iter()
            .filter_map(|samples| extent_above(samples, 0.5))
            .fold(None, |found: Option<(f64, f64)>, (low, high)| match found {
                Some((a, b)) => Some((a.min(low), b.max(high))),
                None => Some((low, high)),
            })
            .unwrap_or((4.0, 20.0));
        let low = match input.pressure_limits.0 {
            Some(min) => low.max(min - BELOW_SETTING).min(min),
            None => low,
        };
        let high = input.pressure_limits.1.unwrap_or(high).max(high);
        let padding = ((high - low) * 0.15).max(0.5);
        let mut guides = Vec::new();
        if let Some(max) = input.pressure_limits.1 {
            guides.push(Guide {
                value: max,
                label: format!(
                    "{} {}",
                    crate::tr!("max", "max"),
                    fmt::number(max, 1)
                ),
            });
        }
        if let Some(min) = input.pressure_limits.0 {
            guides.push(Guide {
                value: min,
                label: format!(
                    "{} {}",
                    crate::tr!("min", "min"),
                    fmt::number(min, 1)
                ),
            });
        }
        // The relief level only earns a line of its own when it really sits below the set
        // pressure; with relief switched off the two curves would lie on top of each other.
        let relief_apart = input.relief_apart && !input.exhale_pressure.is_empty();
        let mut series = series_of(
            input.set_pressure,
            Ink::Signal,
            Shape::Line,
            Some(crate::tr!("set", "eingestellt")),
        );
        let mut legend = vec![(Ink::Signal, crate::tr!("set", "eingestellt"))];
        if relief_apart {
            series.extend(series_of(
                input.exhale_pressure,
                Ink::SignalSoft,
                Shape::Thin,
                Some(crate::tr!("exhaling", "Ausatmung")),
            ));
            legend.push((Ink::SignalSoft, crate::tr!("exhaling", "Ausatmung")));
        }
        legend.push((Ink::Muted, crate::tr!("at the mask", "an der Maske")));
        Lane {
            guides,
            legend,
            band: series_of(
                input.measured_pressure,
                Ink::Muted,
                Shape::Line,
                Some(crate::tr!("at the mask", "an der Maske")),
            ),
            follows_mask: true,
            // A name, a unit and three colour chips have to fit beside this lane.
            min_height: 62.0,
            ..Lane::signal(
                LaneKey::Pressure,
                crate::tr!("Pressure", "Druck"),
                "hPa",
                1.1,
                (low - padding, high + padding),
                1,
                series,
            )
        }
    });

    // Leak.
    lanes.push(if input.leak.is_empty() {
        Lane::empty(
            LaneKey::Leak,
            crate::tr!("Leak", "Leckage"),
            "l/min",
            crate::tr!("no signal files", "keine Signaldateien").into(),
        )
    } else {
        let high = extent(&input.leak).map_or(20.0, |(_, high)| high.max(10.0));
        Lane {
            follows_mask: true,
            ..Lane::signal(
                LaneKey::Leak,
                crate::tr!("Leak", "Leckage"),
                "l/min",
                0.7,
                (0.0, high * 1.1),
                0,
                series_of(input.leak, Ink::Leak, Shape::Line, None),
            )
        }
    });

    // Oxygen, with the drops shaded and a thin line at 90 %.
    lanes.push(match input.spo2 {
        None => Lane::empty(
            LaneKey::Oxygen,
            crate::tr!("Oxygen", "Sauerstoff"),
            "%",
            crate::tr!("no ring for this night", "kein Ring für diese Nacht").into(),
        ),
        Some(samples) => {
            let low = samples.extent().map_or(85.0, |(low, _)| low.min(92.0)) - 1.0;
            Lane {
                shades: input.spo2_drops,
                guides: vec![Guide {
                    value: 90.0,
                    label: "90 %".into(),
                }],
                ..Lane::signal(
                    LaneKey::Oxygen,
                    crate::tr!("Oxygen", "Sauerstoff"),
                    "%",
                    1.0,
                    (low.floor(), 100.0),
                    0,
                    vec![Series {
                        ink: Ink::Oxygen,
                        shape: Shape::Line,
                        name: None,
                        samples,
                    }],
                )
            }
        }
    });

    // Breathing, only when asked for. Over a whole night the flow waveform is a solid block, so
    // the lane shows the machine's relative minute volume until the window is short enough for
    // single breaths to be wide enough to see.
    if extra.contains(&Extra::Flow) {
        lanes.push(
            if input.minute_volume.is_empty() && input.flow.is_empty() {
                Lane::empty(
                    LaneKey::Breathing,
                    crate::tr!("Breathing", "Atemfluss"),
                    "",
                    crate::tr!("no signal files", "keine Signaldateien").into(),
                )
            } else {
                let detail = (!input.flow.is_empty()).then(|| {
                    let reach = extent(&input.flow)
                        .map_or(100.0, |(low, high)| low.abs().max(high.abs()).max(20.0));
                    Box::new(LaneDetail {
                        from_window: FLOW_WAVEFORM_FROM,
                        title: crate::tr!("Breathing flow", "Atemfluss"),
                        unit: "l/min",
                        y: (-reach, reach),
                        ticks: crate::viewport::value_ticks(-reach, reach),
                        decimals: 0,
                        series: series_of(input.flow, Ink::Muted, Shape::Line, None),
                    })
                });
                let high = extent(&input.minute_volume).map_or(200.0, |(_, high)| high.max(120.0));
                Lane {
                    detail,
                    note: Some(crate::tr!("of the usual", "vom üblichen Wert")),
                    guides: vec![Guide {
                        value: 100.0,
                        label: "100 %".into(),
                    }],
                    follows_mask: true,
                    ..Lane::signal(
                        LaneKey::Breathing,
                        crate::tr!("Breath volume", "Atemvolumen"),
                        "%",
                        0.9,
                        (0.0, high),
                        0,
                        series_of(input.minute_volume, Ink::Muted, Shape::Line, None),
                    )
                }
            },
        );
    }

    // Pulse: the ring solid, the mat as a thinner line in a different tone, both named.
    if extra.contains(&Extra::Pulse) {
        let mut pulse = Vec::new();
        let mut legend = Vec::new();
        if let Some(samples) = input.ring_pulse {
            pulse.push(Series {
                ink: Ink::Pulse,
                shape: Shape::Line,
                name: Some(crate::tr!("ring", "Ring")),
                samples,
            });
            legend.push((Ink::Pulse, crate::tr!("ring", "Ring")));
        }
        if let Some(samples) = input.mat_pulse {
            pulse.push(Series {
                ink: Ink::PulseMat,
                shape: Shape::Thin,
                name: Some(crate::tr!("mat", "Matte")),
                samples,
            });
            legend.push((Ink::PulseMat, crate::tr!("mat", "Matte")));
        }
        lanes.push(if pulse.is_empty() {
            Lane::empty(
                LaneKey::Pulse,
                crate::tr!("Pulse", "Puls"),
                "bpm",
                crate::tr!("neither ring nor mat", "weder Ring noch Matte").into(),
            )
        } else {
            let (low, high) = pulse
                .iter()
                .filter_map(|series| series.samples.extent())
                .fold(None, |found: Option<(f64, f64)>, (low, high)| match found {
                    Some((a, b)) => Some((a.min(low), b.max(high))),
                    None => Some((low, high)),
                })
                .unwrap_or((50.0, 100.0));
            Lane {
                legend,
                min_height: 46.0,
                ..Lane::signal(
                    LaneKey::Pulse,
                    crate::tr!("Pulse", "Puls"),
                    "bpm",
                    0.9,
                    ((low - 5.0).max(0.0), high + 5.0),
                    0,
                    pulse,
                )
            }
        });
    }

    // Movement, as small bars.
    if extra.contains(&Extra::Movement) {
        lanes.push(match input.movement {
            None => Lane::empty(
                LaneKey::Movement,
                crate::tr!("Movement", "Bewegung"),
                "",
                crate::tr!("no ring for this night", "kein Ring für diese Nacht").into(),
            ),
            Some(samples) => {
                let high = samples.extent().map_or(10.0, |(_, high)| high.max(1.0));
                Lane::signal(
                    LaneKey::Movement,
                    crate::tr!("Movement", "Bewegung"),
                    "",
                    0.5,
                    (0.0, high),
                    0,
                    vec![Series {
                        ink: Ink::Muted,
                        shape: Shape::Bars,
                        name: None,
                        samples,
                    }],
                )
            }
        });
    }

    lanes
}

fn series_of(
    samples: Vec<Samples>,
    ink: Ink,
    shape: Shape,
    name: Option<&'static str>,
) -> Vec<Series> {
    samples
        .into_iter()
        .map(|samples| Series {
            ink,
            shape,
            name,
            samples,
        })
        .collect()
}

fn extent(samples: &[Samples]) -> Option<(f64, f64)> {
    samples
        .iter()
        .filter_map(Samples::extent)
        .fold(None, |found: Option<(f64, f64)>, (low, high)| match found {
            Some((a, b)) => Some((a.min(low), b.max(high))),
            None => Some((low, high)),
        })
}

/// The extent of a set of series, leaving out everything at or under `floor`.
fn extent_above(samples: &[Samples], floor: f64) -> Option<(f64, f64)> {
    let mut found: Option<(f64, f64)> = None;
    for value in samples.iter().flat_map(Samples::values).filter(|v| *v > floor) {
        found = Some(match found {
            Some((low, high)) => (low.min(value), high.max(value)),
            None => (value, value),
        });
    }
    found
}

/// Turns the device's event counts into the list shown under the chart, most first.
pub fn kind_counts(counts: &BTreeMap<EventKind, usize>) -> Vec<(String, usize)> {
    let mut rows: Vec<(String, usize)> = counts
        .iter()
        .filter(|(kind, count)| **count > 0 && **kind != EventKind::Unknown)
        .map(|(kind, count)| (event_name(*kind).to_string(), *count))
        .collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_uniform_series_answers_the_readout() {
        let samples = Samples::Uniform {
            t0: 1000.0,
            dt: 0.5,
            values: Arc::new(vec![1.0, 2.0, 3.0, 4.0]),
        };
        assert_eq!(samples.value_at(1000.0, 1.0), Some(1.0));
        assert_eq!(samples.value_at(1001.4, 1.0), Some(4.0));
        assert_eq!(samples.value_at(2000.0, 1.0), None);
        assert_eq!(samples.extent(), Some((1.0, 4.0)));
        assert_eq!(samples.span(), Some((1000.0, 1001.5)));
    }

    #[test]
    fn a_point_series_answers_the_nearest_sample_only() {
        // A ring: every four seconds, then nothing for a few minutes, then one more sample.
        let mut values: Vec<(Seconds, f64)> = (0..20)
            .map(|i| (1000.0 + f64::from(i) * 4.0, if i == 1 { 95.0 } else { 97.0 }))
            .collect();
        values.push((1400.0, 90.0));
        let samples = Samples::points(values);
        assert_eq!(samples.value_at(1003.0, 4.0), Some(95.0));
        // Halfway through the stretch the ring did not record: nothing to read.
        assert_eq!(samples.value_at(1250.0, 4.0), None);
        // However far the chart is zoomed in, the series still answers over its own spacing.
        assert_eq!(samples.value_at(1003.0, 0.1), Some(95.0));
        // A series taken once a minute answers over a minute.
        let sparse = Samples::points((0..5).map(|i| (1000.0 + f64::from(i) * 60.0, 10.0)).collect());
        assert_eq!(sparse.value_at(1030.0, 0.1), Some(10.0));
        assert_eq!(sparse.value_at(1500.0, 0.1), None);
        assert_eq!(samples.extent(), Some((90.0, 97.0)));
        assert_eq!(samples.span(), Some((1000.0, 1400.0)));
    }

    #[test]
    fn lanes_without_data_collapse_but_stay_in_order() {
        let lanes = lanes(LaneInput::empty(), &[]);
        // Six lanes are always there, whatever a night happens to hold.
        let keys: Vec<LaneKey> = lanes.iter().map(|lane| lane.key).collect();
        assert_eq!(
            keys,
            vec![
                LaneKey::Stages,
                LaneKey::Events,
                LaneKey::EventRate,
                LaneKey::Pressure,
                LaneKey::Leak,
                LaneKey::Oxygen,
            ]
        );
        assert!(lanes.iter().all(|lane| lane.empty.is_some()));
        assert_eq!(lanes[0].title, crate::tr!("Sleep stages", "Schlafphasen"));
        // The three quieter ones only appear when they were asked for, in their own order.
        let all = super::lanes(LaneInput::empty(), &Extra::ALL);
        let keys: Vec<LaneKey> = all.iter().skip(6).map(|lane| lane.key).collect();
        assert_eq!(
            keys,
            vec![LaneKey::Breathing, LaneKey::Pulse, LaneKey::Movement]
        );
    }

    #[test]
    fn a_lane_swaps_its_face_once_the_window_is_short_enough() {
        let series = |value: f64| Series {
            ink: Ink::Muted,
            shape: Shape::Line,
            name: None,
            samples: Samples::Uniform {
                t0: 0.0,
                dt: 1.0,
                values: Arc::new(vec![value; 4]),
            },
        };
        let lane = Lane {
            detail: Some(Box::new(LaneDetail {
                from_window: 900.0,
                title: "Atemfluss",
                unit: "l/min",
                y: (-100.0, 100.0),
                ticks: vec![0.0],
                decimals: 0,
                series: vec![series(42.0)],
            })),
            ..Lane::signal(
                LaneKey::Breathing,
                "Atemvolumen",
                "%",
                1.0,
                (0.0, 200.0),
                0,
                vec![series(7.0)],
            )
        };
        // A whole night: the minute volume, on its own scale.
        let wide = lane.face(8.0 * 3600.0);
        assert_eq!(wide.title, "Atemvolumen");
        assert_eq!(wide.unit, "%");
        assert_eq!(wide.y, (0.0, 200.0));
        // Zoomed in far enough for single breaths: the waveform.
        let close = lane.face(600.0);
        assert_eq!(close.title, "Atemfluss");
        assert_eq!(close.unit, "l/min");
        assert_eq!(close.y, (-100.0, 100.0));
        // Exactly at the threshold the detail is already showing.
        assert_eq!(lane.face(900.0).title, "Atemfluss");
        // A lane with no detail keeps one face at every zoom.
        let plain = Lane::signal(LaneKey::Leak, "Leckage", "l/min", 1.0, (0.0, 10.0), 0, vec![]);
        assert_eq!(plain.face(60.0).title, "Leckage");
    }

    #[test]
    fn every_apnea_and_hypopnea_of_the_events_per_hour_set_gets_a_mark() {
        for kind in ratz_core::nights::NIGHT_AHI_KINDS {
            let (_, row) = event_ink(kind).expect("a kind counted in the AHI must be drawn");
            assert_eq!(row, 0);
        }
        assert_eq!(event_ink(EventKind::Rera).map(|(_, row)| row), Some(1));
        assert!(event_ink(EventKind::Unknown).is_none());
    }
}
