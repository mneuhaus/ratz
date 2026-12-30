//! Reader for the Löwenstein prisma event files (`event_<N>.xml`) and the settings they carry.
//!
//! Ported from OSCAR 2.2.0 (commit 60c553ba), GPL 3:
//!   * `oscar/SleepLib/loader_plugins/prisma_loader.cpp`: `PrismaEventFile::PrismaEventFile()`,
//!     `PrismaImport::AddEvents()`, and the prisma SMART settings block of `PrismaImport::run()`.
//!   * `oscar/SleepLib/loader_plugins/prisma_loader.h`: `enum Prisma_Parameters`,
//!     `enum Prisma_Event_Type`, `enum Prisma_Mode`, `enum Prisma_APAP_Mode`,
//!     `enum Prisma_SoftPAP_Mode`.
//!
//! Credit: The OSCAR Team; SleepyHead, Mark Watkins.
//!
//! Times in the file are tenths of a second counted from the start of the session; OSCAR turns
//! `EndTime` into milliseconds and `Duration` into whole seconds (an integer division that
//! drops the tenths). Both are kept here, so nothing the device wrote is lost.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::Error;

/// The quantum of the time attributes: tenths of a second.
const TIME_QUANTUM: i64 = 10;

/// One respiratory event, as the device scored it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RespEvent {
    /// The device's own event id.
    pub id: i32,
    /// What the id means, using OSCAR's channel naming.
    pub kind: EventKind,
    /// Milliseconds from the start of the session to the end of the event.
    pub end_ms: i64,
    /// Milliseconds from the start of the session to the start of the event
    /// (`end_ms` minus the whole-second duration, as OSCAR reconstructs it).
    pub start_ms: i64,
    /// Duration in whole seconds, as OSCAR stores it.
    pub duration_seconds: i64,
    /// Duration in tenths of a second, exactly as the file has it.
    pub duration_tenths: i64,
    /// The device's `Strength` attribute.
    pub strength: i32,
    /// The device's `Pressure` attribute, in hundredths of hPa.
    pub pressure: i32,
}

/// The event kinds this device writes, named as OSCAR names their channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    /// 1: a two-minute epoch scored as severe obstruction.
    EpochSevereObstruction,
    /// 2: a two-minute epoch scored as mild obstruction.
    EpochMildObstruction,
    /// 3: a two-minute epoch scored as flow limitation.
    EpochFlowLimitation,
    /// 4: a two-minute epoch scored as snoring.
    EpochSnore,
    /// 5: a two-minute epoch scored as periodic breathing. OSCAR does not import it.
    EpochPeriodicBreathing,
    /// 101, OSCAR channel `Obstructive`.
    Obstructive,
    /// 102, OSCAR channel `ClearAirway` (a central apnea).
    ClearAirway,
    /// 103, OSCAR channel `Apnea`: an apnea the device could not classify, during leakage.
    ApneaLeakage,
    /// 105, OSCAR channel `Apnea`: an apnea at the pressure limit.
    ApneaHighPressure,
    /// 106, OSCAR channel `Apnea`: an apnea during movement.
    ApneaMovement,
    /// 111, OSCAR channel `ObstructiveHypopnea`.
    ObstructiveHypopnea,
    /// 112, OSCAR channel `CentralHypopnea`.
    CentralHypopnea,
    /// 113, OSCAR channel `Prisma_HypopneaLeak`. OSCAR keeps it out of the AHI.
    HypopneaLeakage,
    /// 121, OSCAR channel `RERA`.
    Rera,
    /// 131, OSCAR channel `VSnore`.
    Snore,
    /// 141, OSCAR channel `Prisma_Artifact`.
    Artifact,
    /// 151, OSCAR channel `FlowLimit`.
    FlowLimitation,
    /// 161, OSCAR channel `Prisma_CriticalLeak`.
    CriticalLeakage,
    /// 171, OSCAR channel `PrismaVent_Disconnect`.
    Disconnection,
    /// 181, OSCAR channel `CSR` (Cheyne-Stokes respiration).
    CsRespiration,
    /// 221, OSCAR channel `Prisma_TimedBreath`.
    TimedBreath,
    /// 241, OSCAR channel `Ramp` (softSTART).
    SoftStart,
    /// 261, OSCAR channel `Prisma_DeepSleep`.
    EpochDeepSleep,
    /// 305, OSCAR channel `Prisma_LeakAlarm`. 304 marks the same alarm's start.
    LeakageAlarm,
    /// 330, OSCAR channel `PrismaVent_SEL` (sudden end of leakage).
    SuddenEndOfLeakage,
    /// An id neither OSCAR nor this reader knows. The device also writes a parallel block of
    /// four-digit ids (1007, 1101, 1111 ...) that OSCAR ignores.
    Unknown,
}

impl EventKind {
    /// The kind of a device event id.
    pub fn from_id(id: i32) -> EventKind {
        match id {
            1 => EventKind::EpochSevereObstruction,
            2 => EventKind::EpochMildObstruction,
            3 => EventKind::EpochFlowLimitation,
            4 => EventKind::EpochSnore,
            5 => EventKind::EpochPeriodicBreathing,
            101 => EventKind::Obstructive,
            102 => EventKind::ClearAirway,
            103 => EventKind::ApneaLeakage,
            105 => EventKind::ApneaHighPressure,
            106 => EventKind::ApneaMovement,
            111 => EventKind::ObstructiveHypopnea,
            112 => EventKind::CentralHypopnea,
            113 => EventKind::HypopneaLeakage,
            121 => EventKind::Rera,
            131 => EventKind::Snore,
            141 => EventKind::Artifact,
            151 => EventKind::FlowLimitation,
            161 => EventKind::CriticalLeakage,
            171 => EventKind::Disconnection,
            181 => EventKind::CsRespiration,
            221 => EventKind::TimedBreath,
            241 => EventKind::SoftStart,
            261 => EventKind::EpochDeepSleep,
            305 => EventKind::LeakageAlarm,
            330 => EventKind::SuddenEndOfLeakage,
            _ => EventKind::Unknown,
        }
    }

    /// The OSCAR channel this kind is imported into, or `None` when OSCAR drops the id.
    pub fn oscar_channel(&self) -> Option<&'static str> {
        Some(match self {
            EventKind::EpochSevereObstruction => "Prisma_eSO",
            EventKind::EpochMildObstruction => "Prisma_eMO",
            EventKind::EpochFlowLimitation => "Prisma_eFL",
            EventKind::EpochSnore => "Prisma_eS",
            EventKind::Obstructive => "Obstructive",
            EventKind::ClearAirway => "ClearAirway",
            EventKind::ApneaLeakage | EventKind::ApneaHighPressure | EventKind::ApneaMovement => {
                "Apnea"
            }
            EventKind::ObstructiveHypopnea => "ObstructiveHypopnea",
            EventKind::CentralHypopnea => "CentralHypopnea",
            EventKind::HypopneaLeakage => "Prisma_HypopneaLeak",
            EventKind::Rera => "RERA",
            EventKind::Snore => "VSnore",
            EventKind::Artifact => "Prisma_Artifact",
            EventKind::FlowLimitation => "FlowLimit",
            EventKind::CriticalLeakage => "Prisma_CriticalLeak",
            EventKind::Disconnection => "PrismaVent_Disconnect",
            EventKind::CsRespiration => "CSR",
            // The channel's code is "Prisma_TB", although its variable is Prisma_TimedBreath.
            EventKind::TimedBreath => "Prisma_TB",
            EventKind::SoftStart => "Ramp",
            EventKind::EpochDeepSleep => "Prisma_DS",
            EventKind::LeakageAlarm => "Prisma_LeakAlarm",
            EventKind::SuddenEndOfLeakage => "PrismaVent_SEL",
            // Ids 5 and anything unknown never reach a channel.
            EventKind::EpochPeriodicBreathing | EventKind::Unknown => return None,
        })
    }

    /// Whether this kind counts towards OSCAR's AHI (`schema::init()`'s `ahiChannels`).
    /// `Prisma_HypopneaLeak` is deliberately left out there.
    pub fn in_oscar_ahi(&self) -> bool {
        matches!(
            self,
            EventKind::Obstructive
                | EventKind::ClearAirway
                | EventKind::ApneaLeakage
                | EventKind::ApneaHighPressure
                | EventKind::ApneaMovement
                | EventKind::ObstructiveHypopnea
                | EventKind::CentralHypopnea
        )
    }

    /// Whether OSCAR counts this kind as central (`cahiChannels`).
    pub fn in_oscar_central(&self) -> bool {
        matches!(self, EventKind::ClearAirway | EventKind::CentralHypopnea)
    }
}

impl RespEvent {
    /// Whether OSCAR's `PrismaImport::AddEvents()` would import this row. It drops ids it does
    /// not know, and softSTART and disconnection rows with no duration.
    pub fn imported_by_oscar(&self) -> bool {
        if self.kind.oscar_channel().is_none() {
            return false;
        }
        if self.duration_seconds == 0
            && matches!(self.kind, EventKind::SoftStart | EventKind::Disconnection)
        {
            return false;
        }
        true
    }
}

/// The pressure relief setting, `enum Prisma_SoftPAP_Mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SoftPap {
    Off,
    Slight,
    Standard,
    Unknown(i32),
}

impl SoftPap {
    fn from_value(value: i32) -> SoftPap {
        match value {
            0 => SoftPap::Off,
            1 => SoftPap::Slight,
            2 => SoftPap::Standard,
            other => SoftPap::Unknown(other),
        }
    }
}

/// The therapy mode, as OSCAR's `Prisma_Combined_Mode` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Cpap,
    ApapStandard,
    ApapDynamic,
    Unknown,
}

impl Mode {
    /// The label OSCAR shows for the mode.
    pub fn label(&self) -> &'static str {
        match self {
            Mode::Cpap => "CPAP",
            Mode::ApapStandard => "APAP (std)",
            Mode::ApapDynamic => "APAP (dyn)",
            Mode::Unknown => "UNKNOWN",
        }
    }
}

/// The settings a prisma SMART session was run with.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SessionSettings {
    pub mode: Mode,
    /// Lower end of the pressure range, hPa (parameter 9).
    pub pressure_min: Option<f64>,
    /// Upper end of the pressure range, hPa (parameter 10).
    pub pressure_max: Option<f64>,
    /// Pressure relief during exhalation (parameter 13).
    pub soft_pap: Option<SoftPap>,
    /// Soft start pressure, hPa (parameter 12).
    pub soft_start_pressure: Option<f64>,
    /// Soft start minimum pressure, hPa (parameter 11).
    pub soft_start_pressure_min: Option<f64>,
    /// Soft start time, minutes (parameter 19).
    pub soft_start_minutes: Option<i32>,
    /// Soft start maximum time, minutes (parameter 18).
    pub soft_start_minutes_max: Option<i32>,
    /// Start the blower on the first breath (parameter 17).
    pub auto_start: Option<bool>,
    /// Tube diameter, mm (parameter 21, tenths).
    pub tube_type: Option<f64>,
    /// Pressure cap for obstructive apneas, hPa (parameter 38).
    ///
    /// OSCAR divides this one by an integer 100, dropping the fraction; kept as it does.
    pub p_max_oa: Option<i32>,
    /// Humidifier level (parameter 16).
    pub humidifier_level: Option<i32>,
    /// Every parameter of the file, by id, for anything not named above.
    pub raw: BTreeMap<i32, i32>,
}

impl SessionSettings {
    /// A one-line summary: the fields a prescription change is recognised by.
    pub fn summary(&self) -> String {
        let number = |v: Option<f64>| v.map(|v| format!("{v:.1}")).unwrap_or_else(|| "-".into());
        format!(
            "{} {}-{} softPAP {}",
            self.mode.label(),
            number(self.pressure_min),
            number(self.pressure_max),
            match self.soft_pap {
                Some(SoftPap::Off) => "off".to_string(),
                Some(SoftPap::Slight) => "slight".to_string(),
                Some(SoftPap::Standard) => "standard".to_string(),
                Some(SoftPap::Unknown(v)) => v.to_string(),
                None => "-".to_string(),
            }
        )
    }
}

/// A parsed event file: the events, the settings and the runtime parameter changes.
#[derive(Debug, Clone)]
pub struct EventFile {
    /// Every `RespEvent` row, in file order.
    pub events: Vec<RespEvent>,
    /// The settings in force at the start of the session.
    pub settings: SessionSettings,
    /// Runtime parameter changes: `(parameter id, milliseconds from the session start, value)`,
    /// in time order (a stable sort, so same-time rows keep file order).
    pub parameter_changes: Vec<(i32, i64, i32)>,
}

/// Reads an event file.
pub fn read(text: &str) -> Result<EventFile, Error> {
    let mut parameters: BTreeMap<i32, i32> = BTreeMap::new();
    let mut parameter_changes: Vec<(i32, i64, i32)> = Vec::new();
    let mut events: Vec<RespEvent> = Vec::new();

    for element in Elements::new(text) {
        match element.name {
            "DeviceEvent" => {
                let event_id = element.int("DeviceEventID").unwrap_or(0);
                let parameter_id = element.int("ParameterID").unwrap_or(0) as i32;
                let value = element.int("NewValue").unwrap_or(0) as i32;
                if event_id == 0 {
                    // A repeated id wins with its last value, as QHash assignment does.
                    parameters.insert(parameter_id, value);
                } else if event_id == 1 {
                    let time_ms = element.int("Time").unwrap_or(0) * 1000 / TIME_QUANTUM;
                    parameter_changes.push((parameter_id, time_ms, value));
                }
            }
            "RespEvent" => {
                let id = element.int("RespEventID").unwrap_or(0) as i32;
                let end_ms = element.int("EndTime").unwrap_or(0) * 1000 / TIME_QUANTUM;
                let duration_tenths = element.int("Duration").unwrap_or(0);
                let duration_seconds = duration_tenths / TIME_QUANTUM;
                events.push(RespEvent {
                    id,
                    kind: EventKind::from_id(id),
                    end_ms,
                    start_ms: end_ms - duration_seconds * 1000,
                    duration_seconds,
                    duration_tenths,
                    strength: element.int("Strength").unwrap_or(0) as i32,
                    pressure: element.int("Pressure").unwrap_or(0) as i32,
                });
            }
            _ => {}
        }
    }

    parameter_changes.sort_by_key(|(_, time, _)| *time);

    Ok(EventFile {
        settings: settings_from_parameters(&parameters),
        events,
        parameter_changes,
    })
}

/// Turns the parameter ids into named fields. Ported from the prisma SMART branch of
/// `PrismaImport::run()`. The device-wide block in `config.pscfg` uses the same ids, so it is
/// read with this too.
pub fn settings_from_parameters(parameters: &BTreeMap<i32, i32>) -> SessionSettings {
    // enum Prisma_Parameters, the prisma SMART half.
    const MODE: i32 = 6;
    const PRESSURE: i32 = 9;
    const PRESSURE_MAX: i32 = 10;
    const PSOFT_MIN: i32 = 11;
    const PSOFT: i32 = 12;
    const SOFTPAP: i32 = 13;
    const APAP_DYNAMIC: i32 = 15;
    const HUMIDLEVEL: i32 = 16;
    const AUTOSTART: i32 = 17;
    const SOFTSTART_TIME_MAX: i32 = 18;
    const SOFTSTART_TIME: i32 = 19;
    const TUBE_TYPE: i32 = 21;
    const PMAXOA: i32 = 38;
    // enum Prisma_Mode / Prisma_APAP_Mode.
    const MODE_CPAP: i32 = 1;
    const MODE_APAP: i32 = 2;
    const APAP_MODE_STANDARD: i32 = 1;
    const APAP_MODE_DYNAMIC: i32 = 2;

    let get = |id: i32| parameters.get(&id).copied();
    let hundredths = |id: i32| get(id).map(|v| f64::from(v) / 100.0);

    let mode = match get(MODE) {
        Some(MODE_CPAP) => Mode::Cpap,
        Some(MODE_APAP) => match get(APAP_DYNAMIC) {
            Some(APAP_MODE_STANDARD) => Mode::ApapStandard,
            Some(APAP_MODE_DYNAMIC) => Mode::ApapDynamic,
            _ => Mode::Unknown,
        },
        _ => Mode::Unknown,
    };

    SessionSettings {
        mode,
        pressure_min: hundredths(PRESSURE),
        pressure_max: hundredths(PRESSURE_MAX),
        soft_pap: get(SOFTPAP).map(SoftPap::from_value),
        soft_start_pressure: hundredths(PSOFT),
        soft_start_pressure_min: hundredths(PSOFT_MIN),
        soft_start_minutes: get(SOFTSTART_TIME),
        soft_start_minutes_max: get(SOFTSTART_TIME_MAX),
        auto_start: get(AUTOSTART).map(|v| v != 0),
        tube_type: get(TUBE_TYPE).map(|v| f64::from(v) / 10.0),
        // OSCAR writes `parameters[PRISMA_SMART_PMAXOA] / 100` on two ints, so the fraction is
        // dropped. Ported as it stands rather than corrected.
        p_max_oa: get(PMAXOA).map(|v| v / 100),
        humidifier_level: get(HUMIDLEVEL),
        raw: parameters.clone(),
    }
}

/// One `<Tag attr="value" .../>` element of the file.
struct Element<'a> {
    name: &'a str,
    attributes: Vec<(&'a str, &'a str)>,
}

impl Element<'_> {
    fn int(&self, name: &str) -> Option<i64> {
        self.attributes
            .iter()
            .find(|(key, _)| *key == name)
            .and_then(|(_, value)| value.trim().parse::<i64>().ok())
    }
}

/// Walks the elements of the file. The device writes flat, machine-generated XML with no
/// nesting below `<desc>` and no entities, but the attribute spacing varies between the
/// `DeviceEvent` rows (`DeviceEventID="0"`) and the `RespEvent` rows
/// (`RespEventID = "101"`), so spaces around the equals sign are allowed.
struct Elements<'a> {
    rest: &'a str,
}

impl<'a> Elements<'a> {
    fn new(text: &'a str) -> Self {
        Elements { rest: text }
    }
}

impl<'a> Iterator for Elements<'a> {
    type Item = Element<'a>;

    fn next(&mut self) -> Option<Element<'a>> {
        loop {
            let open = self.rest.find('<')?;
            let after = &self.rest[open + 1..];
            let close = after.find('>')?;
            let body = &after[..close];
            self.rest = &after[close + 1..];
            // Skip the declaration, comments and closing tags.
            if body.starts_with('?') || body.starts_with('!') || body.starts_with('/') {
                continue;
            }
            let body = body.strip_suffix('/').unwrap_or(body);
            let mut chars = body.char_indices();
            let name_end = loop {
                match chars.next() {
                    Some((index, c)) if c.is_whitespace() => break index,
                    Some(_) => continue,
                    None => break body.len(),
                }
            };
            let name = &body[..name_end];
            if name.is_empty() {
                continue;
            }
            return Some(Element {
                name,
                attributes: attributes(&body[name_end..]),
            });
        }
    }
}

/// `name = "value"` pairs, with any amount of space around the equals sign.
fn attributes(text: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(equals) = rest.find('=') {
        let name = rest[..equals].trim();
        let after = &rest[equals + 1..];
        let Some(open) = after.find('"') else { break };
        let Some(length) = after[open + 1..].find('"') else {
            break;
        };
        let value = &after[open + 1..open + 1 + length];
        if !name.is_empty() {
            out.push((name, value));
        }
        rest = &after[open + 2 + length..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdata::{self, RespSpec};

    #[test]
    fn reads_events_with_start_end_and_duration() {
        let xml = testdata::event_xml(
            &[(6, 1), (9, 700)],
            &[
                RespSpec(101, 1200, 155, 42),
                RespSpec(151, 1500, 200, 0),
                RespSpec(241, 100, 0, 7),
                RespSpec(1111, 1800, 90, 0),
            ],
        );
        let file = read(&xml).unwrap();
        assert_eq!(file.events.len(), 4);
        let obstructive = &file.events[0];
        assert_eq!(obstructive.kind, EventKind::Obstructive);
        assert_eq!(obstructive.end_ms, 120_000);
        assert_eq!(obstructive.duration_tenths, 155);
        assert_eq!(obstructive.duration_seconds, 15); // tenths, truncated as OSCAR does
        assert_eq!(obstructive.start_ms, 105_000);
        assert_eq!(obstructive.strength, 42);
        assert_eq!(obstructive.pressure, 800);
        assert!(obstructive.imported_by_oscar());
        // A softSTART row without a duration is dropped by OSCAR.
        assert!(!file.events[2].imported_by_oscar());
        // The parallel four-digit block is unknown to both.
        assert_eq!(file.events[3].kind, EventKind::Unknown);
        assert!(!file.events[3].imported_by_oscar());
    }

    #[test]
    fn reads_the_settings() {
        // Made-up settings: APAP from 7.0 to 9.0 hPa, soft start at 5.0 from 4.5.
        let xml = testdata::event_xml(
            &[
                (6, 2),
                (9, 700),
                (10, 900),
                (11, 450),
                (12, 500),
                (13, 1),
                (15, 2),
                (16, 2),
                (17, 1),
                (18, 20),
                (19, 10),
                (21, 15),
                (38, 1250),
            ],
            &[],
        );
        let settings = read(&xml).unwrap().settings;
        assert_eq!(settings.mode, Mode::ApapDynamic);
        assert_eq!(settings.pressure_min, Some(7.0));
        assert_eq!(settings.pressure_max, Some(9.0));
        assert_eq!(settings.soft_pap, Some(SoftPap::Slight));
        assert_eq!(settings.soft_start_pressure, Some(5.0));
        assert_eq!(settings.soft_start_pressure_min, Some(4.5));
        assert_eq!(settings.soft_start_minutes, Some(10));
        assert_eq!(settings.soft_start_minutes_max, Some(20));
        assert_eq!(settings.auto_start, Some(true));
        assert_eq!(settings.tube_type, Some(1.5));
        assert_eq!(settings.humidifier_level, Some(2));
        // OSCAR's integer division drops the .5
        assert_eq!(settings.p_max_oa, Some(12));
        assert_eq!(settings.summary(), "APAP (dyn) 7.0-9.0 softPAP slight");
    }

    #[test]
    fn runtime_parameter_changes_come_out_in_time_order() {
        let xml = "<desc>\
            <DeviceEvent  DeviceEventID=\"1\" Time=\"200\" ParameterID=\"271\" NewValue=\"3\"/>\
            <DeviceEvent  DeviceEventID=\"1\" Time=\"0\" ParameterID=\"271\" NewValue=\"1\"/>\
            </desc>";
        let file = read(xml).unwrap();
        assert_eq!(
            file.parameter_changes,
            vec![(271, 0, 1), (271, 20_000, 3)]
        );
    }

    #[test]
    fn oscar_ahi_leaves_out_the_leak_hypopnea() {
        assert!(EventKind::ObstructiveHypopnea.in_oscar_ahi());
        assert!(EventKind::ApneaMovement.in_oscar_ahi());
        assert!(!EventKind::HypopneaLeakage.in_oscar_ahi());
        assert!(!EventKind::FlowLimitation.in_oscar_ahi());
        assert!(EventKind::CentralHypopnea.in_oscar_central());
        assert!(!EventKind::ObstructiveHypopnea.in_oscar_central());
    }
}
