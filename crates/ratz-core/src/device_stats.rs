//! The device's own daily statistics (`statistic.psstat`).
//!
//! The machine keeps a day-by-day summary internally and writes it to the card. It is the only
//! source for nights whose raw files are missing, for instance while the card is
//! write-protected. The device day runs from noon to noon and includes naps.
//!
//! The field ids are the device's own and the vendor documents none of them. What the owner's
//! reference scripts rely on, and what this reader therefore names:
//!   * `5`  first start of the day, as a unix timestamp of the device wall clock,
//!   * `6`  usage in minutes,
//!   * `16` + `17` the event count the device's AHI is built from
//!     (`report.py` labels the pair "apneas + hypopneas"),
//!   * `18` the count `report.py` labels RERA.
//!
//! Every scalar field is kept in `fields` as well.

use std::collections::BTreeMap;
use std::path::Path;

use chrono::{DateTime, NaiveDate, Utc};

use crate::Error;

/// One day as the device summarised it.
#[derive(Debug, Clone)]
pub struct DeviceDay {
    /// Field 5: first start of the day, unix seconds of the device wall clock.
    pub first_start_epoch: i64,
    /// Field 6: usage in minutes.
    pub usage_minutes: i64,
    /// Field 16 plus field 17: the events the device's own AHI counts.
    pub ahi_events: i64,
    /// Field 18.
    pub rera_count: i64,
    /// Every scalar field of the entry, by id.
    pub fields: BTreeMap<String, i64>,
    /// The settings the machine was carrying that day, from the entry's own `cfg` field.
    ///
    /// `cfg` is a string holding a small JSON document whose inner `cfg` object uses the same
    /// parameter ids as a session's event file, so a night with no raw files still knows which
    /// pressure range and mode it ran on. `None` when the entry has no `cfg` or it will not
    /// parse.
    pub settings: Option<crate::prisma_events::SessionSettings>,
}

impl DeviceDay {
    /// Usage in hours.
    pub fn hours(&self) -> f64 {
        self.usage_minutes as f64 / 60.0
    }

    /// The night key this device day belongs to: twelve hours before the first start, taken as
    /// a UTC date. This is the rule `naechte_rechnen.py` uses, kept exactly.
    pub fn night_key(&self) -> NaiveDate {
        DateTime::<Utc>::from_timestamp(self.first_start_epoch - 12 * 3600, 0)
            .unwrap_or_else(|| DateTime::<Utc>::from_timestamp(0, 0).unwrap())
            .date_naive()
    }

    /// Whether the entry carries a usable day (the reference skips entries without a start or
    /// without usage).
    pub fn usable(&self) -> bool {
        self.first_start_epoch != 0 && self.usage_minutes > 0
    }
}

/// The settings inside a day entry's `cfg` string: a JSON document of its own, whose `cfg`
/// object holds the same parameter ids an event file uses.
fn settings_of(text: &str) -> Option<crate::prisma_events::SessionSettings> {
    let json: serde_json::Value = serde_json::from_str(text).ok()?;
    let mut parameters = BTreeMap::new();
    for (key, value) in json.get("cfg")?.as_object()? {
        if let (Ok(id), Some(number)) = (key.parse::<i32>(), value.as_i64()) {
            parameters.insert(id, number as i32);
        }
    }
    if parameters.is_empty() {
        return None;
    }
    Some(crate::prisma_events::settings_from_parameters(&parameters))
}

/// The whole statistics file, in file order.
#[derive(Debug, Clone, Default)]
pub struct DeviceStatistics {
    pub days: Vec<DeviceDay>,
}

impl DeviceStatistics {
    /// Reads `statistic.psstat`. A missing file gives an empty set.
    pub fn load(path: &Path) -> Result<Self, Error> {
        if !path.exists() {
            return Ok(DeviceStatistics::default());
        }
        let text = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
        let json: serde_json::Value = serde_json::from_str(&text)
            .map_err(|e| Error::Format(format!("statistic.psstat is not valid JSON: {e}")))?;
        let mut days = Vec::new();
        for entry in json["days"].as_array().into_iter().flatten() {
            let Some(day) = entry["day"].as_object() else {
                continue;
            };
            let mut fields = BTreeMap::new();
            for (key, value) in day {
                if let Some(number) = value.as_i64() {
                    fields.insert(key.clone(), number);
                }
            }
            let get = |id: &str| fields.get(id).copied().unwrap_or(0);
            days.push(DeviceDay {
                first_start_epoch: get("5"),
                usage_minutes: get("6"),
                ahi_events: get("16") + get("17"),
                rera_count: get("18"),
                settings: day.get("cfg").and_then(|value| settings_of(value.as_str()?)),
                fields,
            });
        }
        Ok(DeviceStatistics { days })
    }

    /// The usable days keyed by night, first entry of the file winning, as the reference does
    /// when it fills gaps.
    pub fn by_night_first_wins(&self) -> BTreeMap<NaiveDate, &DeviceDay> {
        let mut out = BTreeMap::new();
        for day in self.days.iter().filter(|d| d.usable()) {
            out.entry(day.night_key()).or_insert(day);
        }
        out
    }

    /// The usable days keyed by night, last entry of the file winning. The reference builds
    /// its remnant lookup this way, so the two differ when a night appears twice.
    pub fn by_night_last_wins(&self) -> BTreeMap<NaiveDate, &DeviceDay> {
        let mut out = BTreeMap::new();
        for day in self.days.iter().filter(|d| d.usable()) {
            out.insert(day.night_key(), day);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdata::TempDir;

    #[test]
    fn reads_days_and_keys_them_by_night() {
        let dir = TempDir::new("psstat");
        // 2001-01-02 22:00:00 UTC = 978472800; minus twelve hours is still 2001-01-02.
        let path = dir.write(
            "statistic.psstat",
            r#"{"days":[
                 {"day":{"5":978472800,"6":480,"16":10,"17":20,"18":5}},
                 {"day":{"5":978472800,"6":60,"16":1,"17":1,"18":0}},
                 {"day":{"5":0,"6":0}}
               ]}"#,
        );
        let stats = DeviceStatistics::load(&path).unwrap();
        assert_eq!(stats.days.len(), 3);
        assert_eq!(stats.days[0].ahi_events, 30);
        assert_eq!(stats.days[0].hours(), 8.0);
        assert_eq!(
            stats.days[0].night_key(),
            "2001-01-02".parse::<NaiveDate>().unwrap()
        );
        assert!(!stats.days[2].usable());
        let first = stats.by_night_first_wins();
        assert_eq!(first.len(), 1);
        assert_eq!(first.values().next().unwrap().usage_minutes, 480);
        let last = stats.by_night_last_wins();
        assert_eq!(last.values().next().unwrap().usage_minutes, 60);
    }

    #[test]
    fn a_day_carries_the_settings_the_machine_had_that_day() {
        let dir = TempDir::new("psstat-cfg");
        // The `cfg` field is a string holding its own JSON, exactly as the device writes it.
        let path = dir.write(
            "statistic.psstat",
            r#"{"days":[
                 {"day":{"5":978472800,"6":480,"16":1,"17":1,
                         "cfg":"{\"devid\":\"0x92\",\"cfg\":{\"6\":2,\"9\":700,\"10\":900,\"13\":2,\"15\":1}}"}},
                 {"day":{"5":978559200,"6":480,"16":1,"17":1,"cfg":"not json at all"}},
                 {"day":{"5":978645600,"6":480,"16":1,"17":1}}
               ]}"#,
        );
        let stats = DeviceStatistics::load(&path).unwrap();
        let settings = stats.days[0].settings.as_ref().expect("settings from cfg");
        assert_eq!(settings.pressure_min, Some(7.0));
        assert_eq!(settings.pressure_max, Some(9.0));
        assert_eq!(settings.mode, crate::prisma_events::Mode::ApapStandard);
        // Neither a broken nor a missing `cfg` is an error; the day simply has no settings.
        assert!(stats.days[1].settings.is_none());
        assert!(stats.days[2].settings.is_none());
    }

    #[test]
    fn a_missing_file_is_empty() {
        let stats = DeviceStatistics::load(Path::new("/nonexistent/statistic.psstat")).unwrap();
        assert!(stats.days.is_empty());
    }
}
