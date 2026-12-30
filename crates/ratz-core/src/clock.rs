//! The clock model.
//!
//! Every CPAP timestamp is kept twice: as the device wrote it (device time) and as real local
//! time. Two corrections stand between them.
//!
//! 1. The device clock is fixed at UTC+1 and does not follow daylight saving time, so a device
//!    wall-clock reading is first read as UTC+1 and then expressed in the local zone
//!    (`Europe/Berlin` by default, never a hard-coded offset).
//! 2. On top of that the device clock runs slow. How slow is measured by hand and written to
//!    `clock.toml` in the configuration directory; between two anchors the lag is interpolated
//!    linearly, outside them the nearest anchor is held.
//!
//! ```toml
//! # ~/Library/Application Support/Ratz/clock.toml
//! timezone = "Europe/Berlin"       # optional, this is the default
//! device_utc_offset_minutes = 60   # optional, this is the default
//! nap_detection_from = "2001-01-02" # optional; see below
//!
//! [[anchor]]
//! date = "2001-01-02"              # night key (the evening the night starts)
//! seconds = 600                    # real time minus device time, in seconds
//! note = "how it was measured"
//! ```
//!
//! `nap_detection_from` is the first night whose start times are trustworthy enough to tell a
//! short daytime session from a night. A device whose clock was never set has start times that
//! mean nothing, and a nap cannot be recognised by one. Left out, every night is checked.
//!
//! Ring and mat timestamps are taken as real time and need neither correction.

use std::path::Path;

use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, TimeZone};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use crate::Error;

/// Minutes the device clock sits ahead of UTC. The prisma SMART is fixed at UTC+1 and does
/// not follow daylight saving time.
pub const DEFAULT_DEVICE_UTC_OFFSET_MINUTES: i32 = 60;

/// How a night's lag was arrived at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LagKind {
    /// An anchor was measured for exactly this night.
    Measured,
    /// Between two anchors: interpolated linearly.
    Interpolated,
    /// Before the first or after the last anchor: the nearest anchor is held.
    Extrapolated,
    /// No anchors at all; no lag is applied.
    None,
}

/// A measured clock anchor.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Anchor {
    /// Night key: the date of the evening the night starts.
    pub date: NaiveDate,
    /// Real time minus device time, in seconds (positive when the device runs slow).
    pub seconds: f64,
    /// Free text: how the anchor was measured.
    #[serde(default)]
    pub note: String,
}

/// The lag that applies to one night.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Lag {
    /// Real time minus device time, in seconds.
    pub seconds: f64,
    /// How this value was arrived at.
    pub kind: LagKind,
}

impl Lag {
    /// The lag as a chrono duration, kept to whole microseconds (an interpolated lag is not a
    /// round number of seconds, and rounding it to milliseconds would move a timestamp).
    pub fn duration(&self) -> Duration {
        Duration::microseconds((self.seconds * 1_000_000.0).round() as i64)
    }
}

/// Device clock plus the measured anchors.
#[derive(Debug, Clone)]
pub struct ClockModel {
    tz: Tz,
    device_utc_offset_minutes: i32,
    anchors: Vec<Anchor>,
    nap_detection_from: Option<NaiveDate>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawClock {
    timezone: Option<String>,
    device_utc_offset_minutes: Option<i32>,
    nap_detection_from: Option<NaiveDate>,
    #[serde(default, rename = "anchor")]
    anchors: Vec<Anchor>,
}

impl Default for ClockModel {
    fn default() -> Self {
        ClockModel {
            tz: chrono_tz::Europe::Berlin,
            device_utc_offset_minutes: DEFAULT_DEVICE_UTC_OFFSET_MINUTES,
            anchors: Vec::new(),
            nap_detection_from: None,
        }
    }
}

impl ClockModel {
    /// Reads `clock.toml`. A missing file gives the default model with no anchors.
    pub fn load(path: &Path) -> Result<Self, Error> {
        if !path.exists() {
            return Ok(ClockModel::default());
        }
        let text = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
        let raw: RawClock = toml::from_str(&text).map_err(|e| Error::Config {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?;
        let tz = match raw.timezone {
            Some(name) => name.parse::<Tz>().map_err(|_| Error::Config {
                path: path.to_path_buf(),
                message: format!("unknown timezone {name}"),
            })?,
            None => chrono_tz::Europe::Berlin,
        };
        let mut anchors = raw.anchors;
        anchors.sort_by_key(|a| a.date);
        Ok(ClockModel {
            tz,
            device_utc_offset_minutes: raw
                .device_utc_offset_minutes
                .unwrap_or(DEFAULT_DEVICE_UTC_OFFSET_MINUTES),
            anchors,
            nap_detection_from: raw.nap_detection_from,
        })
    }

    /// The local time zone every source is expressed in.
    pub fn timezone(&self) -> Tz {
        self.tz
    }

    /// The first night whose start times can be trusted to tell a nap from a night.
    pub fn nap_detection_from(&self) -> Option<NaiveDate> {
        self.nap_detection_from
    }

    /// The anchors, in date order.
    pub fn anchors(&self) -> &[Anchor] {
        &self.anchors
    }

    /// Step 1 only: a device wall-clock reading as real local time, without the per-night lag.
    ///
    /// Ported from `device_to_local()` at the top of the owner's `report.py`. That function
    /// reads the device reading as local wall time and shifts it by the zone offset it finds
    /// there; this reads it as UTC+1 and converts, which is the same thing outside the one
    /// ambiguous hour of a daylight-saving change.
    pub fn device_to_local(&self, device: NaiveDateTime) -> DateTime<Tz> {
        let utc = device - Duration::minutes(i64::from(self.device_utc_offset_minutes));
        self.tz.from_utc_datetime(&utc)
    }

    /// Step 1 and 2: a device wall-clock reading as real local time for a given night.
    pub fn device_to_real(&self, device: NaiveDateTime, night: NaiveDate) -> DateTime<Tz> {
        self.device_to_local(device) + self.lag(night).duration()
    }

    /// The lag of one night, interpolated between anchors and held outside them.
    pub fn lag(&self, night: NaiveDate) -> Lag {
        if self.anchors.is_empty() {
            return Lag {
                seconds: 0.0,
                kind: LagKind::None,
            };
        }
        if let Some(exact) = self.anchors.iter().find(|a| a.date == night) {
            return Lag {
                seconds: exact.seconds,
                kind: LagKind::Measured,
            };
        }
        let first = &self.anchors[0];
        if night < first.date {
            return Lag {
                seconds: first.seconds,
                kind: LagKind::Extrapolated,
            };
        }
        let last = &self.anchors[self.anchors.len() - 1];
        if night > last.date {
            return Lag {
                seconds: last.seconds,
                kind: LagKind::Extrapolated,
            };
        }
        for pair in self.anchors.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            if night > a.date && night < b.date {
                let span = (b.date - a.date).num_days() as f64;
                let share = (night - a.date).num_days() as f64 / span;
                return Lag {
                    seconds: a.seconds + (b.seconds - a.seconds) * share,
                    kind: LagKind::Interpolated,
                };
            }
        }
        Lag {
            seconds: last.seconds,
            kind: LagKind::Extrapolated,
        }
    }

    /// The epoch minute a real local instant falls in, the unit the mat and the ring are
    /// keyed by.
    pub fn epoch_minute(moment: DateTime<Tz>) -> i64 {
        moment.timestamp().div_euclid(60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn model(anchors: Vec<(&str, f64)>) -> ClockModel {
        ClockModel {
            anchors: anchors
                .into_iter()
                .map(|(d, s)| Anchor {
                    date: d.parse().unwrap(),
                    seconds: s,
                    note: String::new(),
                })
                .collect(),
            ..ClockModel::default()
        }
    }

    #[test]
    fn summer_readings_gain_an_hour_winter_readings_do_not() {
        let m = ClockModel::default();
        // 1 July, central european summer time: the device clock is an hour behind.
        let summer = NaiveDate::from_ymd_opt(2001, 7, 1)
            .unwrap()
            .and_hms_opt(23, 0, 0)
            .unwrap();
        assert_eq!(m.device_to_local(summer).format("%H:%M").to_string(), "00:00");
        // 1 January, central european time: the device clock is right.
        let winter = NaiveDate::from_ymd_opt(2001, 1, 1)
            .unwrap()
            .and_hms_opt(23, 0, 0)
            .unwrap();
        assert_eq!(m.device_to_local(winter).format("%H:%M").to_string(), "23:00");
    }

    #[test]
    fn lag_is_measured_interpolated_and_held() {
        let m = model(vec![("2001-01-01", 100.0), ("2001-01-11", 200.0)]);
        assert_eq!(
            m.lag("2001-01-01".parse().unwrap()),
            Lag {
                seconds: 100.0,
                kind: LagKind::Measured
            }
        );
        assert_eq!(
            m.lag("2001-01-06".parse().unwrap()),
            Lag {
                seconds: 150.0,
                kind: LagKind::Interpolated
            }
        );
        assert_eq!(
            m.lag("2000-12-01".parse().unwrap()),
            Lag {
                seconds: 100.0,
                kind: LagKind::Extrapolated
            }
        );
        assert_eq!(
            m.lag("2001-02-01".parse().unwrap()),
            Lag {
                seconds: 200.0,
                kind: LagKind::Extrapolated
            }
        );
    }

    #[test]
    fn no_anchors_means_no_lag() {
        let m = ClockModel::default();
        let lag = m.lag("2001-01-01".parse().unwrap());
        assert_eq!(lag.seconds, 0.0);
        assert_eq!(lag.kind, LagKind::None);
    }
}
