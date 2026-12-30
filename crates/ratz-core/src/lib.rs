//! Ratz core: one person's CPAP card, oximeter ring and sleep mat on one real-time axis.
//!
//! Parts of this crate are ported from OSCAR (GPL 3) and are marked as such in the file that
//! holds them; see the Credits section of the README.
//!
//! # What this crate reads
//!
//! * **CPAP**, a Löwenstein prisma SMART: signals at their native rates, events with start, end
//!   and duration, the settings each session ran with, and the device's own daily statistics
//!   for nights whose raw files are missing.
//! * **Oximeter ring**, a Wellue O2Ring exported as CSV: oxygen, pulse and movement every four
//!   seconds.
//! * **Sleep mat**, a Withings Sleep Analyzer: stage segments and per-minute series.
//!
//! # Time
//!
//! Every CPAP timestamp is kept twice: as the device wall clock wrote it, and as real local
//! time. The device clock is fixed at UTC+1 and runs slow; how slow is measured per night and
//! held in `clock.toml`. Ring and mat timestamps are real time already. See [`clock`].
//!
//! # The night key
//!
//! A night is keyed by **the date of the evening it starts**, which is how the device names its
//! day folders. See [`nights`].
//!
//! # Getting started
//!
//! ```no_run
//! let library = ratz_core::Library::open()?;
//! for night in library.nights()? {
//!     println!("{} {:.2} h AHI {:.2}", night.date, night.hours, night.ahi);
//! }
//! # Ok::<(), ratz_core::Error>(())
//! ```

pub mod brief;
pub mod calcs;
pub mod card;
pub mod clock;
pub mod config;
pub mod device_stats;
pub mod insights;
pub mod mat;
pub mod night;
pub mod nights;
pub mod num;
pub mod prisma_events;
pub mod ring;
pub mod text;
pub mod timeline;
pub mod trend;
pub mod wmedf;

mod testdata;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use chrono::NaiveDate;
use chrono_tz::Tz;
use serde::Serialize;

pub use brief::{Baseline, Baselines, DenseHour, NightFacts};
pub use card::Card;
pub use clock::{ClockModel, Lag, LagKind};
pub use config::Config;
pub use insights::{ChangeLabel, NightCount, RxComparison};
pub use mat::{MatData, Stage};
pub use night::{NightDetail, SpO2Drop};
pub use nights::{DecodedNight, NightEntry, NightRule, NightSource, SourcesPresent};
pub use prisma_events::{EventKind, Mode, RespEvent, SessionSettings, SoftPap};
pub use ring::RingData;
pub use text::Lang;
pub use timeline::{Bucket, Envelope, Timeline, TimelineRow};
pub use trend::{SettingsChange, Setup, Trend, TrendNight};

/// Everything that can go wrong while reading.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{path}: {message}")]
    Config { path: PathBuf, message: String },
    #[error("{0}")]
    Format(String),
    #[error("no CPAP card is configured; set cpap_card in {0}")]
    NoCard(PathBuf),
    #[error("no night {0}")]
    NoSuchNight(NaiveDate),
}

impl Error {
    fn io(path: &std::path::Path, source: std::io::Error) -> Error {
        Error::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}

/// Where one source was found and what it holds.
#[derive(Debug, Clone, Serialize)]
pub struct SourceReport {
    /// `cpap`, `ring` or `mat`.
    pub kind: String,
    /// Where it was configured to look.
    pub path: Option<PathBuf>,
    /// Whether anything was found there.
    pub found: bool,
    /// A line a person can read.
    pub detail: String,
}

/// The open library: configuration, clock model and the three sources.
///
/// A night is decoded once; the result is cached, so asking for its figures, its timeline and
/// an envelope in a row reads the files once.
pub struct Library {
    config: Config,
    clock: ClockModel,
    rule: NightRule,
    card: Option<Card>,
    stats: device_stats::DeviceStatistics,
    ring: RingData,
    mat: MatData,
    stage_by_minute: BTreeMap<i64, Stage>,
    pulse_by_minute: BTreeMap<i64, f64>,
    ring_by_minute: BTreeMap<i64, Vec<ring::RingSample>>,
    cache: Mutex<BTreeMap<NaiveDate, Arc<DecodedNight>>>,
    /// The night list, built once. Listing the nights walks every day folder on the card and
    /// reads a header out of each, which is far too much work to repeat for every figure that
    /// wants to know which nights exist.
    night_list: Mutex<Option<Arc<Vec<NightEntry>>>>,
    /// The few figures a night contributes to another night's context, kept per night so a
    /// fortnight of context is summarised once rather than once per night that asks for it.
    context: Mutex<BTreeMap<NaiveDate, NightContext>>,
}

/// What one night contributes to the context of the nights after it.
#[derive(Debug, Clone, Copy, Default)]
struct NightContext {
    events_per_hour: f64,
    hours: f64,
    set_pressure: Option<f64>,
    leak: Option<f64>,
    oxygen: Option<f64>,
    sleep_minutes: Option<f64>,
}

impl Library {
    /// Opens the library from the configuration file.
    pub fn open() -> Result<Library, Error> {
        Library::open_with(Config::load()?)
    }

    /// Opens the library with a configuration given in code.
    pub fn open_with(config: Config) -> Result<Library, Error> {
        let clock = ClockModel::load(&config.clock_path())?;
        let rule = NightRule {
            nap_detection_from: clock.nap_detection_from(),
        };
        let card = match &config.cpap_card {
            Some(path) if path.exists() => Some(Card::open(path)?),
            _ => None,
        };
        let stats = match &card {
            Some(card) => device_stats::DeviceStatistics::load(&card.statistics_path())?,
            None => device_stats::DeviceStatistics::default(),
        };
        let ring = RingData::load(&config.ring_csv)?;
        let mat = MatData::load(config.mat_json.as_deref())?;
        let tz = clock.timezone();
        Ok(Library {
            stage_by_minute: mat.stage_by_minute(),
            pulse_by_minute: mat.pulse_by_minute(),
            ring_by_minute: ring.by_epoch_minute(tz),
            config,
            clock,
            rule,
            card,
            stats,
            ring,
            mat,
            cache: Mutex::new(BTreeMap::new()),
            night_list: Mutex::new(None),
            context: Mutex::new(BTreeMap::new()),
        })
    }

    /// The configuration in force.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// The clock model in force.
    pub fn clock(&self) -> &ClockModel {
        &self.clock
    }

    /// The local time zone every source is expressed in.
    pub fn timezone(&self) -> Tz {
        self.clock.timezone()
    }

    /// What was found where.
    pub fn sources(&self) -> Vec<SourceReport> {
        let mut out = Vec::new();
        out.push(match &self.card {
            Some(card) => SourceReport {
                kind: "cpap".into(),
                path: Some(card.root.clone()),
                found: true,
                detail: format!(
                    "{} (device {}, hardware {}, firmware {}), data folder {}, {} day folders, \
                     {} days of device statistics, device settings: {}",
                    card.device.model,
                    card.device.device_id,
                    card.device.hardware_version,
                    card.device.firmware_version,
                    card.device.data_folder,
                    card.day_folders().map(|d| d.len()).unwrap_or(0),
                    self.stats.days.len(),
                    card.device.named_settings().summary()
                ),
            },
            None => SourceReport {
                kind: "cpap".into(),
                path: self.config.cpap_card.clone(),
                found: false,
                detail: "no card configured or the path does not exist".into(),
            },
        });
        out.push(SourceReport {
            kind: "ring".into(),
            path: self.config.ring_csv.first().cloned(),
            found: !self.ring.samples.is_empty(),
            detail: format!(
                "{} files, {} samples every {} s, {} duplicates dropped",
                self.ring.files.len(),
                self.ring.samples.len(),
                self.ring.period_seconds(),
                self.ring.duplicates
            ),
        });
        out.push(SourceReport {
            kind: "mat".into(),
            path: self.config.mat_json.clone(),
            found: !self.mat.nights.is_empty(),
            detail: format!(
                "{} nights, {} stage segments",
                self.mat.nights.len(),
                self.mat.nights.iter().map(|n| n.segments.len()).sum::<usize>()
            ),
        });
        out
    }

    /// Every night, in date order. Built on the first call and then kept.
    pub fn nights(&self) -> Result<Vec<NightEntry>, Error> {
        Ok((*self.night_list()?).clone())
    }

    /// The same list without copying it, for the calls inside this crate that only read it.
    fn night_list(&self) -> Result<Arc<Vec<NightEntry>>, Error> {
        if let Some(found) = self.night_list.lock().expect("night list").as_ref() {
            return Ok(found.clone());
        }
        let nights = Arc::new(self.read_nights()?);
        *self.night_list.lock().expect("night list") = Some(nights.clone());
        Ok(nights)
    }

    fn read_nights(&self) -> Result<Vec<NightEntry>, Error> {
        let mut nights = nights::list_nights(
            self.card.as_ref(),
            &self.stats,
            &self.clock,
            &self.rule,
        )?;
        // Which of the other two sources have something for each night.
        for night in nights.iter_mut() {
            if let Some(decoded) = self.peek_span(night)? {
                let (from, to) = decoded;
                night.sources.ring = !self
                    .ring
                    .between(
                        from - chrono::Duration::minutes(night::RING_MARGIN_MINUTES),
                        to + chrono::Duration::minutes(night::RING_MARGIN_MINUTES),
                    )
                    .is_empty();
                night.sources.mat = self
                    .mat
                    .best_overlap(
                        ring::local_timestamp(from, self.timezone()),
                        ring::local_timestamp(to, self.timezone()),
                    )
                    .is_some();
            }
        }
        Ok(nights)
    }

    /// The mask-on span of a night in real local time, without decoding its signals.
    fn peek_span(
        &self,
        night: &NightEntry,
    ) -> Result<Option<(chrono::NaiveDateTime, chrono::NaiveDateTime)>, Error> {
        let (Some(card), Some(folder)) = (self.card.as_ref(), night.day_folder.as_ref()) else {
            return Ok(None);
        };
        let decoded = nights::read_day(card, &self.clock, &self.rule, folder, false)?;
        Ok(decoded.real_span())
    }

    /// A night with its files read, from the cache when it has been read before.
    pub fn decoded_night(&self, date: NaiveDate) -> Result<Arc<DecodedNight>, Error> {
        if let Some(found) = self.cache.lock().expect("cache").get(&date) {
            return Ok(found.clone());
        }
        let night = self.read_night(date)?;
        let night = Arc::new(night);
        self.cache
            .lock()
            .expect("cache")
            .insert(date, night.clone());
        Ok(night)
    }

    fn read_night(&self, date: NaiveDate) -> Result<DecodedNight, Error> {
        let entry = self
            .night_list()?
            .iter()
            .find(|n| n.date == date)
            .cloned();
        // A device day whose sessions were all naps is not a night, but it is still readable.
        let folder = match &entry {
            Some(entry) => entry.day_folder.clone(),
            None => {
                let name = date.format("%Y%m%d").to_string();
                let on_card = self
                    .card
                    .as_ref()
                    .map(|c| c.day_folders().map(|d| d.contains(&name)).unwrap_or(false))
                    .unwrap_or(false);
                if !on_card {
                    return Err(Error::NoSuchNight(date));
                }
                Some(name)
            }
        };
        let device_day = self
            .stats
            .by_night_last_wins()
            .get(&date)
            .map(|d| (*d).clone());
        let mut night = match (&self.card, &folder) {
            (Some(card), Some(folder)) => {
                nights::read_day(card, &self.clock, &self.rule, folder, true)?
            }
            _ => DecodedNight {
                date,
                day_folder: None,
                lag: self.clock.lag(date),
                sessions: Vec::new(),
                naps: Vec::new(),
                device_day: None,
                source: NightSource::DeviceStatistics,
            },
        };
        night.device_day = device_day;
        night.source = entry.map(|e| e.source).unwrap_or(NightSource::Raw);
        Ok(night)
    }

    /// The figures of one night.
    pub fn night(&self, date: NaiveDate) -> Result<NightDetail, Error> {
        let decoded = self.decoded_night(date)?;
        let timeline = self.timeline_of(&decoded, timeline::DEFAULT_STEP_SECONDS);
        Ok(night::summarise(
            &decoded,
            &self.ring,
            &self.mat,
            self.timezone(),
            timeline.stage_events,
        ))
    }

    /// The timeline of one night, in steps of `step_seconds`.
    pub fn timeline(&self, date: NaiveDate, step_seconds: usize) -> Result<Timeline, Error> {
        let decoded = self.decoded_night(date)?;
        Ok(self.timeline_of(&decoded, step_seconds))
    }

    fn timeline_of(&self, night: &DecodedNight, step_seconds: usize) -> Timeline {
        timeline::build(
            night,
            &timeline::SourceIndex {
                stage_by_minute: &self.stage_by_minute,
                pulse_by_minute: &self.pulse_by_minute,
                ring_by_minute: &self.ring_by_minute,
            },
            self.timezone(),
            step_seconds,
        )
    }

    /// A min/max envelope of one signal of a night, down-sampled to `pixels` buckets. This is
    /// what a graph draws from.
    ///
    /// `label` is a CPAP channel as the device names it (see [`Library::channels`]), or one of
    /// the ring's and mat's own series: `SpO2`, `RingPulse`, `Movement`, `MatPulse`,
    /// `BreathingRate`, `Snoring`, `MatMovement`, `Sdnn`, `Rmssd`. A CPAP channel gives one
    /// envelope per session; a ring or mat signal gives one for the night.
    pub fn envelope(
        &self,
        date: NaiveDate,
        label: &str,
        pixels: usize,
    ) -> Result<Vec<Envelope>, Error> {
        let decoded = self.decoded_night(date)?;
        let cpap = timeline::envelopes(&decoded, label, pixels);
        if !cpap.is_empty() {
            return Ok(cpap);
        }
        let Some((from, to)) = decoded.real_span() else {
            return Ok(Vec::new());
        };
        let tz = self.timezone();
        let margin = chrono::Duration::minutes(night::RING_MARGIN_MINUTES);
        // (unit, series) of a ring or mat signal over the night, in real local time.
        let series: Option<(&str, Vec<(chrono::NaiveDateTime, f64)>)> = match label {
            "SpO2" | "RingPulse" | "Movement" => {
                let unit = if label == "SpO2" { "%" } else if label == "RingPulse" { "bpm" } else { "" };
                let pick = |sample: &ring::RingSample| -> Option<f64> {
                    match label {
                        "SpO2" => sample.spo2.map(f64::from),
                        "RingPulse" => sample.pulse.map(f64::from),
                        _ => sample.motion.map(f64::from),
                    }
                };
                Some((
                    unit,
                    self.ring
                        .between(from - margin, to + margin)
                        .iter()
                        .filter_map(|s| pick(s).map(|v| (s.at, v)))
                        .collect(),
                ))
            }
            "MatPulse" | "BreathingRate" | "Snoring" | "MatMovement" | "Sdnn" | "Rmssd" => {
                let unit = match label {
                    "MatPulse" => "bpm",
                    "BreathingRate" => "1/min",
                    _ => "",
                };
                let night = self
                    .mat
                    .best_overlap(
                        ring::local_timestamp(from, tz),
                        ring::local_timestamp(to, tz),
                    );
                let mut values = Vec::new();
                for segment in night.iter().flat_map(|n| n.segments.iter()) {
                    let source = match label {
                        "MatPulse" => &segment.heart_rate,
                        "BreathingRate" => &segment.breathing_rate,
                        "Snoring" => &segment.snoring,
                        "MatMovement" => &segment.movement,
                        "Sdnn" => &segment.sdnn,
                        _ => &segment.rmssd,
                    };
                    for (seconds, value) in source {
                        let at = chrono::DateTime::from_timestamp(*seconds, 0)
                            .map(|utc| utc.with_timezone(&tz).naive_local());
                        if let Some(at) = at {
                            values.push((at, *value));
                        }
                    }
                }
                values.sort_by_key(|(at, _)| *at);
                Some((unit, values))
            }
            _ => None,
        };
        let Some((unit, values)) = series else {
            return Ok(Vec::new());
        };
        Ok(timeline::envelope_of_series(label, unit, &values, pixels)
            .into_iter()
            .collect())
    }

    /// The signals a night offers [`Library::envelope`], with their unit and rate in hertz.
    /// The CPAP channels come from the signal file; the ring and mat series are added when
    /// that source has anything for the night.
    pub fn channels(&self, date: NaiveDate) -> Result<Vec<(String, String, f64)>, Error> {
        let decoded = self.decoded_night(date)?;
        let mut out = Vec::new();
        if let Some(session) = decoded.sessions.first()
            && let Some(wmedf) = &session.signals
        {
            for signal in &wmedf.signals {
                out.push((
                    signal.label.clone(),
                    signal.dimension.clone(),
                    signal.rate_hz(wmedf.header.record_seconds),
                ));
            }
        }
        if let Some((from, to)) = decoded.real_span() {
            let margin = chrono::Duration::minutes(night::RING_MARGIN_MINUTES);
            if !self.ring.between(from - margin, to + margin).is_empty() {
                let rate = 1.0 / self.ring.period_seconds() as f64;
                out.push(("SpO2".into(), "%".into(), rate));
                out.push(("RingPulse".into(), "bpm".into(), rate));
                out.push(("Movement".into(), "".into(), rate));
            }
            let tz = self.timezone();
            if self
                .mat
                .best_overlap(
                    ring::local_timestamp(from, tz),
                    ring::local_timestamp(to, tz),
                )
                .is_some()
            {
                for (label, unit) in [
                    ("MatPulse", "bpm"),
                    ("BreathingRate", "1/min"),
                    ("Snoring", ""),
                    ("MatMovement", ""),
                    ("Sdnn", ""),
                    ("Rmssd", ""),
                ] {
                    out.push((label.into(), unit.into(), 1.0 / 60.0));
                }
            }
        }
        Ok(out)
    }

    /// The ring samples of one night, real local time, with a half-hour margin either side.
    pub fn ring_samples(&self, date: NaiveDate) -> Result<Vec<ring::RingSample>, Error> {
        let decoded = self.decoded_night(date)?;
        let Some((from, to)) = decoded.real_span() else {
            return Ok(Vec::new());
        };
        let margin = chrono::Duration::minutes(night::RING_MARGIN_MINUTES);
        Ok(self.ring.between(from - margin, to + margin).to_vec())
    }

    /// The oxygen drops of one night as spans of real local time, for shading them under the
    /// SpO2 curve. The second value is the baseline they were measured against.
    pub fn spo2_drops(&self, date: NaiveDate) -> Result<(Vec<night::SpO2Drop>, f64), Error> {
        let decoded = self.decoded_night(date)?;
        let Some((from, to)) = decoded.real_span() else {
            return Ok((Vec::new(), 0.0));
        };
        let margin = chrono::Duration::minutes(night::RING_MARGIN_MINUTES);
        Ok(night::spo2_drops(
            &self.ring,
            from - margin,
            to + margin,
            self.timezone(),
        ))
    }

    /// Stretches of a night the ring recorded nothing in.
    pub fn ring_gaps(&self, date: NaiveDate) -> Result<Vec<ring::Gap>, Error> {
        let decoded = self.decoded_night(date)?;
        let Some((from, to)) = decoded.real_span() else {
            return Ok(Vec::new());
        };
        let margin = chrono::Duration::minutes(night::RING_MARGIN_MINUTES);
        Ok(self.ring.gaps(from - margin, to + margin))
    }

    /// The mat night that overlaps this night most, with its stage segments and series.
    pub fn mat_night(&self, date: NaiveDate) -> Result<Option<mat::MatNight>, Error> {
        let decoded = self.decoded_night(date)?;
        let Some((from, to)) = decoded.real_span() else {
            return Ok(None);
        };
        let tz = self.timezone();
        Ok(self
            .mat
            .best_overlap(
                ring::local_timestamp(from, tz),
                ring::local_timestamp(to, tz),
            )
            .cloned())
    }

    /// The mat's stage segments of one night as real local time spans.
    pub fn stage_spans(
        &self,
        date: NaiveDate,
    ) -> Result<Vec<(chrono::NaiveDateTime, chrono::NaiveDateTime, Stage)>, Error> {
        let tz = self.timezone();
        let local = |seconds: i64| {
            chrono::DateTime::from_timestamp(seconds, 0).map(|u| u.with_timezone(&tz).naive_local())
        };
        Ok(self
            .mat_night(date)?
            .into_iter()
            .flat_map(|night| night.segments)
            .filter_map(|segment| {
                Some((local(segment.start)?, local(segment.end)?, segment.stage))
            })
            .collect())
    }

    /// Every event of a night, with its times in both clocks. Sessions the night rule left out
    /// as naps are not in it; [`Library::all_events`] has those too.
    pub fn events(&self, date: NaiveDate) -> Result<Vec<NightEventRow>, Error> {
        self.event_rows(date, false)
    }

    /// Every event of the whole device day, including the sessions the night rule left out as
    /// naps. This is what a comparison against another reader of the same card needs.
    pub fn all_events(&self, date: NaiveDate) -> Result<Vec<NightEventRow>, Error> {
        self.event_rows(date, true)
    }

    fn event_rows(
        &self,
        date: NaiveDate,
        include_naps: bool,
    ) -> Result<Vec<NightEventRow>, Error> {
        let decoded = self.decoded_night(date)?;
        let mut out = Vec::new();
        let sessions = decoded
            .sessions
            .iter()
            .chain(decoded.naps.iter().filter(|_| include_naps));
        for (session, event) in sessions
            .flat_map(|session| session.events.iter().map(move |event| (session, event)))
        {
            out.push(NightEventRow {
                session_id: session.id,
                id: event.id,
                kind: event.kind,
                oscar_channel: event.kind.oscar_channel().map(str::to_string),
                start_device: session.start_device
                    + chrono::Duration::milliseconds(event.start_ms),
                end_device: session.start_device + chrono::Duration::milliseconds(event.end_ms),
                start_real: session.start_real + chrono::Duration::milliseconds(event.start_ms),
                end_real: session.start_real + chrono::Duration::milliseconds(event.end_ms),
                duration_seconds: event.duration_seconds,
                strength: event.strength,
            });
        }
        out.sort_by_key(|e| e.end_real);
        Ok(out)
    }

    /// The rolling AHI of a night, as OSCAR's graph draws it.
    pub fn ahi_graph(
        &self,
        date: NaiveDate,
        options: calcs::AhiGraphOptions,
    ) -> Result<Vec<calcs::AhiPoint>, Error> {
        let decoded = self.decoded_night(date)?;
        let tz = self.timezone();
        let mut points = Vec::new();
        for session in &decoded.sessions {
            let first = ring::local_timestamp(session.start_real, tz) * 1000;
            let last = ring::local_timestamp(session.end_real(), tz) * 1000;
            let events: Vec<i64> = session
                .events
                .iter()
                .filter(|e| e.kind.in_oscar_ahi())
                .map(|e| first + e.end_ms)
                .collect();
            points.extend(calcs::calc_ahi_graph(first, last, &events, options));
        }
        Ok(points)
    }

    /// The facts one night's brief is written from, including its own fortnight of context.
    ///
    /// Reading the context decodes the nights before this one, so this is the one call in the
    /// library that touches more than the night it was asked about.
    pub fn night_facts(&self, date: NaiveDate) -> Result<NightFacts, Error> {
        let detail = self.night(date)?;
        let decoded = self.decoded_night(date)?;
        let entry = self.nights()?.into_iter().find(|n| n.date == date);
        let statistics_only = detail.source == NightSource::DeviceStatistics;

        // The same set of events the rate divides, so "70 of 118" matches the figure above it.
        let event_times: Vec<chrono::NaiveDateTime> = self
            .events(date)?
            .into_iter()
            .filter(|event| nights::NIGHT_AHI_KINDS.contains(&event.kind))
            .map(|event| event.start_real)
            .collect();
        let events = match (statistics_only, &entry) {
            (true, Some(entry)) => Some(entry.events as usize),
            _ => Some(event_times.len()).filter(|count| *count > 0),
        };

        Ok(NightFacts {
            statistics_only,
            // The card does hold files for this night; they just cover too little of it.
            raw_remnant: statistics_only && !decoded.sessions.is_empty(),
            hours: detail.hours,
            sessions: detail.sessions.iter().filter(|s| !s.nap).count(),
            span: decoded.real_span(),
            events,
            events_per_hour: (detail.ahi > 0.0 || events.is_some()).then_some(detail.ahi),
            obstructive_per_hour: detail.obstructive_index,
            central_per_hour: detail.central_index,
            dense_hour: brief::dense_hour(&event_times, 60),
            pressure_range: detail
                .settings
                .as_ref()
                .and_then(|s| Some((s.pressure_min?, s.pressure_max?))),
            set_pressure_median: detail.set_pressure.map(|p| p.median),
            share_at_pressure_max: detail.share_at_pressure_max,
            leak_median: detail.leak.map(|l| l.median),
            oxygen: detail.ring.as_ref().map(|ring| brief::OxygenFacts {
                median: ring.spo2_median,
                lowest: ring.spo2_min,
                minutes_below_90: ring.minutes_below_90,
                drops: ring.spo2_drops,
            }),
            sleep: detail.mat.as_ref().map(|mat| {
                let minutes =
                    |stage: Stage| mat.minutes_per_stage.get(&stage).copied().unwrap_or(0.0);
                brief::SleepFacts {
                    asleep_minutes: minutes(Stage::Light)
                        + minutes(Stage::Deep)
                        + minutes(Stage::Rem),
                    rem_minutes: minutes(Stage::Rem),
                    deep_minutes: minutes(Stage::Deep),
                }
            }),
            baselines: self.baselines(date)?,
        })
    }

    /// "Die Nacht in Kürze": the night as a handful of plain sentences.
    pub fn brief(&self, date: NaiveDate, lang: Lang) -> Result<Vec<String>, Error> {
        Ok(brief::compose(&self.night_facts(date)?, lang))
    }

    /// The medians of the fourteen nights before `date`, one per figure the window shows.
    ///
    /// A figure only a raw night has — pressure, leak, oxygen, sleep — is taken over however
    /// many of those nights had it, and every baseline says how many nights that was.
    pub fn baselines(&self, date: NaiveDate) -> Result<Baselines, Error> {
        let before: Vec<NaiveDate> = self
            .night_list()?
            .iter()
            .filter(|night| night.date < date)
            .rev()
            .take(brief::BASELINE_NIGHTS)
            .map(|night| night.date)
            .collect();
        let (mut rates, mut hours) = (Vec::new(), Vec::new());
        let (mut pressure, mut leak, mut oxygen, mut sleep) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for night in before {
            let context = self.context_of(night)?;
            rates.push(context.events_per_hour);
            hours.push(context.hours);
            pressure.extend(context.set_pressure);
            leak.extend(context.leak);
            oxygen.extend(context.oxygen);
            sleep.extend(context.sleep_minutes);
        }
        Ok(Baselines {
            events_per_hour: Baseline::of(&rates),
            hours: Baseline::of(&hours),
            set_pressure: Baseline::of(&pressure),
            leak: Baseline::of(&leak),
            oxygen: Baseline::of(&oxygen),
            sleep_minutes: Baseline::of(&sleep),
        })
    }

    /// What one night contributes to the context of the nights after it, summarised once.
    fn context_of(&self, date: NaiveDate) -> Result<NightContext, Error> {
        if let Some(found) = self.context.lock().expect("context").get(&date) {
            return Ok(*found);
        }
        let detail = self.night(date)?;
        let minutes_of = |mat: &night::MatSummary| {
            let minutes = |stage: Stage| mat.minutes_per_stage.get(&stage).copied().unwrap_or(0.0);
            minutes(Stage::Light) + minutes(Stage::Deep) + minutes(Stage::Rem)
        };
        let context = NightContext {
            events_per_hour: detail.ahi,
            hours: detail.hours,
            set_pressure: detail.set_pressure.map(|p| p.median),
            leak: detail.leak.map(|l| l.median),
            oxygen: detail.ring.as_ref().and_then(|r| r.spo2_median).map(f64::from),
            sleep_minutes: detail.mat.as_ref().map(minutes_of),
        };
        self.context.lock().expect("context").insert(date, context);
        Ok(context)
    }

    /// Every night on one date axis, with the rolling middle value and the settings changes.
    pub fn trend(&self, lang: Lang) -> Result<Trend, Error> {
        let by_night = self.stats.by_night_last_wins();
        let mut rows = Vec::new();
        for night in self.night_list()?.iter() {
            // The settings of a night: its own session files first, and otherwise the `cfg` the
            // machine wrote into its daily statistics for that day.
            let own = match &night.day_folder {
                Some(folder) if self.card.is_some() => nights::read_day(
                    self.card.as_ref().expect("checked"),
                    &self.clock,
                    &self.rule,
                    folder,
                    false,
                )?
                .settings()
                .cloned(),
                _ => None,
            };
            let setup = own
                .or_else(|| {
                    by_night
                        .get(&night.date)
                        .and_then(|day| day.settings.clone())
                })
                .as_ref()
                .map(Setup::of);
            rows.push(TrendNight {
                date: night.date,
                events_per_hour: night.ahi,
                hours: night.hours,
                events: night.events,
                exact_hours: night.exact_hours,
                statistics_only: night.source == NightSource::DeviceStatistics,
                ring: night.sources.ring,
                mat: night.sources.mat,
                setup,
                rolling: None,
            });
        }
        Ok(trend::build(rows, lang))
    }

    /// Compares two periods of nights, OSCAR's `RxComparison`.
    ///
    /// Nights taken from the device statistics are counted too: their event count is the
    /// device's own, and `RxComparison` only ever needs events and hours.
    pub fn compare(
        &self,
        before: (NaiveDate, NaiveDate),
        after: (NaiveDate, NaiveDate),
    ) -> Result<RxComparison, Error> {
        let nights = self.night_list()?;
        let pick = |range: (NaiveDate, NaiveDate)| -> Vec<NightCount> {
            nights
                .iter()
                .filter(|n| n.date >= range.0 && n.date <= range.1 && n.exact_hours > 0.0)
                .map(|n| NightCount {
                    events: n.events,
                    hours: n.exact_hours,
                })
                .collect()
        };
        Ok(insights::compare_rx_periods(
            &pick(before),
            &pick(after),
            insights::RX_MIN_NIGHTS,
        ))
    }
}

/// One event of a night, in both clocks.
#[derive(Debug, Clone, Serialize)]
pub struct NightEventRow {
    pub session_id: u64,
    /// The device's own event id.
    pub id: i32,
    pub kind: EventKind,
    /// The OSCAR channel it would be imported into, when there is one.
    pub oscar_channel: Option<String>,
    pub start_device: chrono::NaiveDateTime,
    pub end_device: chrono::NaiveDateTime,
    pub start_real: chrono::NaiveDateTime,
    pub end_real: chrono::NaiveDateTime,
    pub duration_seconds: i64,
    pub strength: i32,
}

