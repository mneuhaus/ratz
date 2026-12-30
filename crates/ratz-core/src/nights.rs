//! The night rule: which sessions belong to which night, and which nights exist at all.
//!
//! **The night key is the date of the evening the night starts.** The device names its day
//! folders that way (its day turns over around noon), so a night that runs from 23:40 to 07:00
//! is keyed to the evening date, not to the morning.
//!
//! Three things make a night:
//!   * the sessions in one device day folder, naps left out,
//!   * the device's own daily statistics, for nights whose raw files are missing,
//!   * the same statistics again, for a night whose raw files cover only a remnant.
//!
//! This mirrors the owner's `naechte_rechnen.py` and the night loop of `report.py`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use chrono::{NaiveDate, NaiveDateTime, Timelike};
use serde::Serialize;

use crate::card::{Card, SessionFiles};
use crate::clock::{ClockModel, Lag};
use crate::device_stats::{DeviceDay, DeviceStatistics};
use crate::num::round_to;
use crate::prisma_events::{EventFile, EventKind, RespEvent, SessionSettings};
use crate::wmedf::{Wmedf, WmedfHeader};
use crate::Error;

/// A session shorter than this may be a nap.
const NAP_MAX_SECONDS: usize = 3 * 3600;
/// A nap starts at or after this hour of local time.
const NAP_FROM_HOUR: u32 = 11;
/// A nap starts before this hour of local time.
const NAP_TO_HOUR: u32 = 21;
/// The device's figure replaces the raw files when it is this many hours longer ...
const REMNANT_GAP_HOURS: f64 = 3.0;
/// ... and the raw files cover less than this.
const REMNANT_MAX_HOURS: f64 = 3.0;

/// The event ids the night AHI counts: every apnea the device scored, however it classified
/// it, plus every hypopnea including the one it blames on leakage.
///
/// This is the set `naechte_rechnen.py` uses, and it is what [`NightEntry::ahi`] reports.
/// OSCAR's own AHI leaves the leak hypopnea out; both are available per night.
pub const NIGHT_AHI_KINDS: [EventKind; 8] = [
    EventKind::Obstructive,
    EventKind::ClearAirway,
    EventKind::ApneaLeakage,
    EventKind::ApneaHighPressure,
    EventKind::ApneaMovement,
    EventKind::ObstructiveHypopnea,
    EventKind::CentralHypopnea,
    EventKind::HypopneaLeakage,
];

/// Where a night's hours and AHI come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NightSource {
    /// Counted from the raw signal and event files.
    Raw,
    /// Taken from the device's own daily statistics.
    DeviceStatistics,
}

/// Which sources have something to say about a night.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct SourcesPresent {
    /// Raw signal or event files on the card.
    pub cpap_raw: bool,
    /// An entry in the device's daily statistics.
    pub cpap_device: bool,
    /// Oximeter ring samples overlapping the night.
    pub ring: bool,
    /// A sleep mat night overlapping it.
    pub mat: bool,
}

/// One night in the list.
#[derive(Debug, Clone, Serialize)]
pub struct NightEntry {
    /// Night key: the date of the evening the night starts.
    pub date: NaiveDate,
    /// The device day folder it was read from, `YYYYMMDD`, when there is one.
    pub day_folder: Option<String>,
    /// Hours with the mask on, rounded to two decimals.
    pub hours: f64,
    /// Events per hour, rounded to two decimals. See [`NIGHT_AHI_KINDS`].
    pub ahi: f64,
    /// The events behind the AHI, unrounded: scored events for a raw night, the device's own
    /// count for a night taken from its statistics. A comparison divides by `exact_hours`,
    /// not by the rounded figures above.
    pub events: f64,
    /// Hours with the mask on, unrounded.
    pub exact_hours: f64,
    pub source: NightSource,
    pub sources: SourcesPresent,
    /// The CPAP clock lag that applies to this night.
    pub lag: Lag,
}

/// One session of a night after its files have been read.
#[derive(Debug, Clone)]
pub struct DecodedSession {
    /// The device's session number.
    pub id: u64,
    /// Start as the device wall clock read it.
    pub start_device: NaiveDateTime,
    /// Start in real local time, including the night's lag.
    pub start_real: NaiveDateTime,
    /// Length in seconds, one per data record.
    pub seconds: usize,
    /// The signal file, when there was one.
    pub signals: Option<Arc<Wmedf>>,
    /// Every `RespEvent` row of the event file.
    pub events: Vec<RespEvent>,
    /// The settings the session ran with.
    pub settings: Option<SessionSettings>,
    /// Whether the night rule classed this session as a nap.
    pub nap: bool,
}

impl DecodedSession {
    /// End as the device wall clock read it.
    pub fn end_device(&self) -> NaiveDateTime {
        self.start_device + chrono::Duration::seconds(self.seconds as i64)
    }

    /// End in real local time.
    pub fn end_real(&self) -> NaiveDateTime {
        self.start_real + chrono::Duration::seconds(self.seconds as i64)
    }

    /// The physical values of one channel, at its native rate.
    pub fn channel(&self, label: &str) -> Option<Vec<f64>> {
        self.signals
            .as_ref()
            .and_then(|w| w.signal(label))
            .filter(|s| !s.raw.is_empty())
            .map(|s| s.physical())
    }
}

/// A night with its files read and decoded. Held in the cache so a night is decoded once.
#[derive(Debug, Clone)]
pub struct DecodedNight {
    pub date: NaiveDate,
    pub day_folder: Option<String>,
    pub lag: Lag,
    /// Sessions counted into the night, in start order.
    pub sessions: Vec<DecodedSession>,
    /// Sessions the night rule left out as naps.
    pub naps: Vec<DecodedSession>,
    /// The device's own figures for the night, when it has any.
    pub device_day: Option<DeviceDay>,
    /// Whether the night's hours and AHI come from the device rather than the raw files.
    pub source: NightSource,
}

impl DecodedNight {
    /// Seconds with the mask on, summed over the counted sessions.
    pub fn raw_seconds(&self) -> usize {
        self.sessions.iter().map(|s| s.seconds).sum()
    }

    /// Hours with the mask on: the device's figure when the night comes from it.
    pub fn hours(&self) -> f64 {
        match (self.source, &self.device_day) {
            (NightSource::DeviceStatistics, Some(day)) => day.hours(),
            _ => self.raw_seconds() as f64 / 3600.0,
        }
    }

    /// Every event of the counted sessions, with the session it came from.
    pub fn events(&self) -> impl Iterator<Item = (&DecodedSession, &RespEvent)> {
        self.sessions
            .iter()
            .flat_map(|session| session.events.iter().map(move |event| (session, event)))
    }

    /// How many events of each kind the counted sessions hold.
    pub fn event_counts(&self) -> BTreeMap<EventKind, usize> {
        let mut counts = BTreeMap::new();
        for (_, event) in self.events() {
            *counts.entry(event.kind).or_insert(0) += 1;
        }
        counts
    }

    /// Events per hour over a set of kinds, from the raw counts.
    pub fn index_of(&self, kinds: &[EventKind]) -> f64 {
        let hours = self.raw_seconds() as f64 / 3600.0;
        if hours == 0.0 {
            return 0.0;
        }
        let count = self
            .events()
            .filter(|(_, e)| kinds.contains(&e.kind))
            .count();
        count as f64 / hours
    }

    /// Start and end of the night in real local time, over the counted sessions.
    pub fn real_span(&self) -> Option<(NaiveDateTime, NaiveDateTime)> {
        let start = self.sessions.iter().map(|s| s.start_real).min()?;
        let end = self.sessions.iter().map(|s| s.end_real()).max()?;
        Some((start, end))
    }

    /// The settings the night actually ran on.
    ///
    /// Not the first session's: the device writes its parameters into every session file, and a
    /// machine reconfigured in the evening leaves the earlier, short sessions of the same device
    /// day still carrying the old numbers. What a night was run on is what its **main** sleep
    /// ran on, so this takes the last session long enough to be that — at least a quarter of
    /// the night's longest — and falls back to the last session that reported anything.
    pub fn settings(&self) -> Option<&SessionSettings> {
        let longest = self.sessions.iter().map(|s| s.seconds).max().unwrap_or(0);
        let main = longest / 4;
        self.sessions
            .iter()
            .rfind(|s| s.settings.is_some() && s.seconds >= main)
            .or_else(|| self.sessions.iter().rfind(|s| s.settings.is_some()))
            .and_then(|s| s.settings.as_ref())
    }

    /// Whether the night's main sessions did not all run on the same settings, so the figures
    /// above describe its later part only.
    pub fn settings_changed_during(&self) -> bool {
        let longest = self.sessions.iter().map(|s| s.seconds).max().unwrap_or(0);
        let main = longest / 4;
        let mut seen: Option<&SessionSettings> = None;
        for session in self
            .sessions
            .iter()
            .filter(|s| s.seconds >= main)
            .filter_map(|s| s.settings.as_ref())
        {
            match seen {
                Some(first) if first != session => return true,
                _ => seen = Some(session),
            }
        }
        false
    }
}

/// The parts of the night rule that depend on this device's history.
#[derive(Debug, Clone, Copy, Default)]
pub struct NightRule {
    /// The first night whose start times are trustworthy enough to tell a nap from a night.
    /// Before it, every session counts. `None` means every night is checked.
    pub nap_detection_from: Option<NaiveDate>,
}

impl NightRule {
    /// Whether a session is a short daytime session rather than part of a night.
    ///
    /// Ported from `is_nap()` in the owner's `report.py`: shorter than three hours and started
    /// between 11:00 and 21:00 local time, the clock correction already applied.
    pub fn is_nap(&self, night: NaiveDate, start_local: NaiveDateTime, seconds: usize) -> bool {
        if let Some(from) = self.nap_detection_from
            && night < from
        {
            return false;
        }
        let hour = start_local.hour();
        seconds < NAP_MAX_SECONDS && (NAP_FROM_HOUR..NAP_TO_HOUR).contains(&hour)
    }
}

/// Turns a device day folder name into a night key.
pub fn night_key(day_folder: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(day_folder, "%Y%m%d").ok()
}

/// Reads one device day folder. `decode_signals` says whether the sample data is read too;
/// listing nights only needs the headers.
pub fn read_day(
    card: &Card,
    clock: &ClockModel,
    rule: &NightRule,
    day_folder: &str,
    decode_signals: bool,
) -> Result<DecodedNight, Error> {
    let date = night_key(day_folder)
        .ok_or_else(|| Error::Format(format!("day folder {day_folder} is not a date")))?;
    let lag = clock.lag(date);
    let lag_duration = lag.duration();

    let mut sessions = Vec::new();
    let mut naps = Vec::new();
    for files in card.sessions_of(day_folder)? {
        let decoded = read_session(clock, rule, date, &files, decode_signals, lag_duration)?;
        if decoded.nap {
            naps.push(decoded);
        } else {
            sessions.push(decoded);
        }
    }
    sessions.sort_by_key(|s| s.start_device);
    naps.sort_by_key(|s| s.start_device);

    Ok(DecodedNight {
        date,
        day_folder: Some(day_folder.to_string()),
        lag,
        sessions,
        naps,
        device_day: None,
        source: NightSource::Raw,
    })
}

fn read_session(
    clock: &ClockModel,
    rule: &NightRule,
    date: NaiveDate,
    files: &SessionFiles,
    decode_signals: bool,
    lag: chrono::Duration,
) -> Result<DecodedSession, Error> {
    let mut start_device = NaiveDateTime::default();
    let mut seconds = 0usize;
    let mut signals = None;
    let mut have_signal = false;

    if let Some(path) = &files.signal {
        let bytes = std::fs::read(path).map_err(|e| Error::io(path, e))?;
        if decode_signals {
            let wmedf = crate::wmedf::read(&bytes, &[])?;
            start_device = wmedf.header.start_device;
            seconds = wmedf.header.records;
            signals = Some(Arc::new(wmedf));
        } else {
            let header: WmedfHeader = crate::wmedf::read_header(&bytes)?;
            start_device = header.start_device;
            seconds = header.records;
        }
        have_signal = true;
    }

    // A session without a signal file still has its events counted, exactly as the reference
    // does; it just contributes no hours.
    let (events, settings) = match &files.event {
        Some(path) => {
            let text = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
            let file: EventFile = crate::prisma_events::read(&text)?;
            (file.events, Some(file.settings))
        }
        None => (Vec::new(), None),
    };

    // The nap test looks at the device clock corrected to local time only; the measured lag is
    // not part of it, as in the reference.
    let start_local = clock.device_to_local(start_device).naive_local();
    let nap = have_signal && rule.is_nap(date, start_local, seconds);

    Ok(DecodedSession {
        id: files.id,
        start_device,
        start_real: start_local + lag,
        seconds,
        signals,
        events,
        settings,
        nap,
    })
}

/// Builds the night list.
///
/// Ported from the owner's `naechte_rechnen.py`, including its order of operations: the raw
/// nights first, then the device statistics for nights that have none (the first entry of the
/// file winning), then the remnant rule (whose lookup is last-entry-wins).
pub fn list_nights(
    card: Option<&Card>,
    stats: &DeviceStatistics,
    clock: &ClockModel,
    rule: &NightRule,
) -> Result<Vec<NightEntry>, Error> {
    let mut nights: Vec<NightEntry> = Vec::new();
    let mut have: BTreeSet<NaiveDate> = BTreeSet::new();

    if let Some(card) = card {
        for day_folder in card.day_folders()? {
            let night = read_day(card, clock, rule, &day_folder, false)?;
            let seconds = night.raw_seconds();
            if seconds == 0 {
                continue;
            }
            let hours = seconds as f64 / 3600.0;
            let count = night
                .events()
                .filter(|(_, e)| NIGHT_AHI_KINDS.contains(&e.kind))
                .count();
            nights.push(NightEntry {
                date: night.date,
                day_folder: night.day_folder.clone(),
                hours: round_to(hours, 2),
                ahi: round_to(count as f64 / hours, 2),
                events: count as f64,
                exact_hours: hours,
                source: NightSource::Raw,
                sources: SourcesPresent {
                    cpap_raw: true,
                    ..SourcesPresent::default()
                },
                lag: night.lag,
            });
            have.insert(night.date);
        }
    }

    // Nights the card has no raw files for. Only from the first raw night on: the device keeps
    // statistics for the whole life of the machine, and nothing before the first recording can
    // be lined up with it.
    if let Some(first) = nights.first().map(|n| n.date) {
        for (date, day) in stats.by_night_first_wins() {
            if date < first || have.contains(&date) {
                continue;
            }
            let hours = day.hours();
            nights.push(NightEntry {
                date,
                day_folder: None,
                hours: round_to(hours, 2),
                ahi: round_to(day.ahi_events as f64 / hours, 2),
                events: day.ahi_events as f64,
                exact_hours: hours,
                source: NightSource::DeviceStatistics,
                sources: SourcesPresent {
                    cpap_device: true,
                    ..SourcesPresent::default()
                },
                lag: clock.lag(date),
            });
            have.insert(date);
        }
    }

    // A night whose raw files cover only a remnant: the card went back in after the night had
    // already started, so the device's own figure is the better one.
    let by_night = stats.by_night_last_wins();
    for night in nights.iter_mut() {
        if night.source != NightSource::Raw {
            continue;
        }
        let Some(day) = by_night.get(&night.date) else {
            continue;
        };
        night.sources.cpap_device = true;
        let hours = day.hours();
        // Compared against the rounded hours, as the reference does.
        if hours - night.hours > REMNANT_GAP_HOURS && night.hours < REMNANT_MAX_HOURS {
            night.hours = round_to(hours, 2);
            night.ahi = round_to(day.ahi_events as f64 / hours, 2);
            night.events = day.ahi_events as f64;
            night.exact_hours = hours;
            night.source = NightSource::DeviceStatistics;
        }
    }

    nights.sort_by_key(|n| n.date);
    Ok(nights)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdata::{self, RespSpec, SignalSpec, TempDir};

    fn one_signal(start: &str, records: usize) -> Vec<u8> {
        let samples: Vec<Vec<i16>> = (0..records).map(|_| vec![100]).collect();
        testdata::wmedf(
            start,
            records,
            &[SignalSpec::byte("Pressure", "hPa", 0.0, 25.5, 0, 255, 1)],
            &samples,
        )
    }

    /// A card with one three-hour night and one short afternoon session.
    fn card_with_two_days() -> TempDir {
        let dir = TempDir::new("nights");
        dir.write(
            crate::card::CONFIG_FILE,
            r#"{"devid":"0x92","dev":{"sn":"1","hwversion":"","fwversion":""},"cfg":{}}"#,
        );
        // Night of 2 January: starts 23:00 device time, 7200 records.
        dir.write(
            "0000000001/20010102/0002/signal_1.wmedf",
            one_signal("02.01.0123.00.00", 7200),
        );
        dir.write(
            "0000000001/20010102/0002/event_1.xml",
            testdata::event_xml(&[(6, 1), (9, 700)], &[RespSpec(101, 100, 150, 0), RespSpec(112, 200, 150, 0)]),
        );
        // Afternoon of 3 January: 14:00 device time, one hour.
        dir.write(
            "0000000001/20010103/0002/signal_2.wmedf",
            one_signal("03.01.0114.00.00", 3600),
        );
        dir.write(
            "0000000001/20010103/0002/event_2.xml",
            testdata::event_xml(&[], &[RespSpec(101, 100, 150, 0)]),
        );
        dir
    }

    #[test]
    fn a_night_runs_on_the_settings_of_its_main_sleep_not_its_first_session() {
        // A machine set differently in the evening: the short session before the change still
        // carries the old numbers, the night itself ran on the new ones.
        let dir = TempDir::new("settings-change");
        dir.write(
            crate::card::CONFIG_FILE,
            r#"{"devid":"0x92","dev":{"sn":"1","hwversion":"","fwversion":""},"cfg":{}}"#,
        );
        dir.write(
            "0000000001/20010102/0002/signal_1.wmedf",
            one_signal("02.01.0121.30.00", 600),
        );
        dir.write(
            "0000000001/20010102/0002/event_1.xml",
            testdata::event_xml(&[(6, 2), (9, 900), (10, 1800)], &[]),
        );
        dir.write(
            "0000000001/20010102/0003/signal_2.wmedf",
            one_signal("02.01.0123.00.00", 25_200),
        );
        dir.write(
            "0000000001/20010102/0003/event_2.xml",
            testdata::event_xml(&[(6, 2), (9, 900), (10, 1300)], &[]),
        );
        let card = Card::open(dir.path()).unwrap();
        let night = read_day(
            &card,
            &ClockModel::default(),
            &NightRule::default(),
            "20010102",
            false,
        )
        .unwrap();
        let settings = night.settings().expect("settings");
        assert_eq!(
            settings.pressure_max,
            Some(13.0),
            "the night ran on 13, not on the 18 its first short session still carried"
        );
        // The short one is under a quarter of the main sleep, so nothing was changed mid-night.
        assert!(!night.settings_changed_during());
    }

    #[test]
    fn counts_a_night_from_the_raw_files() {
        let dir = card_with_two_days();
        let card = Card::open(dir.path()).unwrap();
        let clock = ClockModel::default();
        let rule = NightRule::default();
        let nights = list_nights(Some(&card), &DeviceStatistics::default(), &clock, &rule).unwrap();
        // The afternoon session is a nap and drops out, leaving one night.
        assert_eq!(nights.len(), 1);
        assert_eq!(nights[0].date, "2001-01-02".parse::<NaiveDate>().unwrap());
        assert_eq!(nights[0].hours, 2.0);
        assert_eq!(nights[0].ahi, 1.0);
        assert_eq!(nights[0].source, NightSource::Raw);
        assert!(nights[0].sources.cpap_raw);
    }

    #[test]
    fn nap_detection_can_start_at_a_given_night() {
        let dir = card_with_two_days();
        let card = Card::open(dir.path()).unwrap();
        let clock = ClockModel::default();
        // Nap detection only from 4 January on: the afternoon session now counts as a night.
        let rule = NightRule {
            nap_detection_from: Some("2001-01-04".parse().unwrap()),
        };
        let nights = list_nights(Some(&card), &DeviceStatistics::default(), &clock, &rule).unwrap();
        assert_eq!(nights.len(), 2);
        assert_eq!(nights[1].hours, 1.0);
    }

    #[test]
    fn device_statistics_fill_gaps_and_replace_a_remnant() {
        let dir = card_with_two_days();
        // A remnant night: the raw files cover half an hour, the device saw seven hours.
        dir.write(
            "0000000001/20010105/0002/signal_3.wmedf",
            one_signal("06.01.0107.30.00", 1800),
        );
        dir.write("0000000001/20010105/0002/event_3.xml", "<desc/>");
        let card = Card::open(dir.path()).unwrap();
        // 2001-01-04 12:00 UTC and 2001-01-05 23:00 UTC, both minus twelve hours.
        let stats_json = format!(
            r#"{{"days":[{{"day":{{"5":{},"6":420,"16":10,"17":11}}}},
                        {{"day":{{"5":{},"6":420,"16":5,"17":2}}}}]}}"#,
            978_609_600, 978_735_600
        );
        let stats_dir = TempDir::new("stats");
        let path = stats_dir.write("statistic.psstat", stats_json);
        let stats = DeviceStatistics::load(&path).unwrap();
        let nights = list_nights(Some(&card), &stats, &ClockModel::default(), &NightRule::default())
            .unwrap();
        let dates: Vec<String> = nights.iter().map(|n| n.date.to_string()).collect();
        assert_eq!(dates, vec!["2001-01-02", "2001-01-04", "2001-01-05"]);
        // Filled from the device.
        assert_eq!(nights[1].source, NightSource::DeviceStatistics);
        assert_eq!(nights[1].hours, 7.0);
        assert_eq!(nights[1].ahi, 3.0);
        // The remnant night was replaced: the raw files said 0.5 h.
        assert_eq!(nights[2].source, NightSource::DeviceStatistics);
        assert_eq!(nights[2].hours, 7.0);
        assert_eq!(nights[2].ahi, 1.0);
        assert!(nights[2].sources.cpap_raw && nights[2].sources.cpap_device);
    }

    #[test]
    fn nights_before_the_first_raw_night_are_skipped() {
        let dir = card_with_two_days();
        let card = Card::open(dir.path()).unwrap();
        // 2000-12-20 23:00 UTC, well before the first raw night.
        let stats_dir = TempDir::new("stats-old");
        let path = stats_dir.write(
            "statistic.psstat",
            r#"{"days":[{"day":{"5":977353200,"6":420,"16":1,"17":1}}]}"#,
        );
        let stats = DeviceStatistics::load(&path).unwrap();
        let nights =
            list_nights(Some(&card), &stats, &ClockModel::default(), &NightRule::default()).unwrap();
        assert_eq!(nights.len(), 1);
    }
}
