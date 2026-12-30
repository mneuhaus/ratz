//! Every night on one date axis: the events per hour per night, how it moves, and when the
//! machine's settings changed.
//!
//! The settings of a night come from its own session files when the card holds them, and from
//! the `cfg` the machine writes into its daily statistics when it does not (see
//! [`crate::device_stats`]), so the history does not break where the raw files stop.
//!
//! Like [`crate::brief`], everything here is a pure function of plain rows, so the trend can be
//! tested, and generated for the demonstration nights, without any files.

use chrono::NaiveDate;
use serde::Serialize;

use crate::prisma_events::{Mode, SessionSettings, SoftPap};
use crate::text::{self, Lang};

/// How many nights the rolling middle value is taken over.
pub const ROLLING_NIGHTS: usize = 14;

/// The settings as far as a change is recognised by them: the range, the mode and the relief.
/// Two nights with the same [`Setup`] were run the same way.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Setup {
    pub mode: Mode,
    pub pressure_min: Option<f64>,
    pub pressure_max: Option<f64>,
    pub soft_pap: Option<SoftPap>,
}

impl Setup {
    pub fn of(settings: &SessionSettings) -> Setup {
        Setup {
            mode: settings.mode,
            pressure_min: settings.pressure_min,
            pressure_max: settings.pressure_max,
            soft_pap: settings.soft_pap,
        }
    }

    /// The short label a marker carries: `7,0–11,0 hPa`, with the mode added when the range is
    /// the same but the mode is not.
    pub fn label(&self, lang: Lang) -> String {
        match (self.pressure_min, self.pressure_max) {
            (Some(low), Some(high)) => format!(
                "{}–{} hPa",
                text::number(low, 1, lang),
                text::number(high, 1, lang)
            ),
            (Some(only), None) | (None, Some(only)) => {
                format!("{} hPa", text::number(only, 1, lang))
            }
            (None, None) => self.mode.label().to_string(),
        }
    }

    /// What changed between two setups, as a person would say it.
    pub fn difference(&self, before: &Setup, lang: Lang) -> String {
        let mut parts = Vec::new();
        if (self.pressure_min, self.pressure_max) != (before.pressure_min, before.pressure_max) {
            parts.push(self.label(lang));
        }
        if self.mode != before.mode {
            parts.push(self.mode.label().to_string());
        }
        if self.soft_pap != before.soft_pap {
            parts.push(match self.soft_pap {
                Some(SoftPap::Off) => lang.pick("relief off", "softPAP aus").to_string(),
                Some(SoftPap::Slight) => lang.pick("relief slight", "softPAP leicht").to_string(),
                Some(SoftPap::Standard) => {
                    lang.pick("relief standard", "softPAP Standard").to_string()
                }
                Some(SoftPap::Unknown(value)) => format!("softPAP {value}"),
                None => lang.pick("relief unknown", "softPAP unbekannt").to_string(),
            });
        }
        if parts.is_empty() {
            parts.push(self.label(lang));
        }
        parts.join(" · ")
    }
}

/// One night on the date axis.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TrendNight {
    pub date: NaiveDate,
    /// Events per hour, the figure the dots are drawn from. Rounded for reading.
    pub events_per_hour: f64,
    /// Hours with the mask on, rounded for reading.
    pub hours: f64,
    /// The events behind the rate, unrounded: what a comparison divides.
    pub events: f64,
    /// Hours with the mask on, unrounded: what a comparison divides by.
    pub exact_hours: f64,
    /// `true` for a night the card holds no curves for: drawn paler.
    pub statistics_only: bool,
    pub ring: bool,
    pub mat: bool,
    /// The settings in force, when anything says what they were.
    pub setup: Option<Setup>,
    /// The middle events-per-hour of this night and the thirteen before it, once there are
    /// enough of them.
    pub rolling: Option<f64>,
}

/// A night on which the settings were found to differ from the night before.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SettingsChange {
    /// The first night run on the new settings.
    pub date: NaiveDate,
    /// What the marker says, e.g. `10–13 hPa`.
    pub label: String,
    pub setup: Setup,
}

/// A stretch of nights nothing says the settings of.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct UnknownStretch {
    pub from: NaiveDate,
    pub to: NaiveDate,
}

/// Everything the trend view draws.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Trend {
    pub nights: Vec<TrendNight>,
    pub changes: Vec<SettingsChange>,
    /// Stretches whose settings no source gives.
    pub unknown: Vec<UnknownStretch>,
}

/// Fills in the rolling middle value and finds the settings changes.
///
/// `nights` must be in date order; the first night never counts as a change, because there is
/// nothing before it to have changed from.
pub fn build(mut nights: Vec<TrendNight>, lang: Lang) -> Trend {
    nights.sort_by_key(|night| night.date);
    for index in 0..nights.len() {
        let first = (index + 1).saturating_sub(ROLLING_NIGHTS);
        let window: Vec<f64> = nights[first..=index]
            .iter()
            .map(|night| night.events_per_hour)
            .collect();
        nights[index].rolling = median(&window);
    }

    let mut changes = Vec::new();
    let mut previous: Option<Setup> = None;
    for night in &nights {
        let Some(setup) = night.setup else { continue };
        match previous {
            Some(before) if before != setup => changes.push(SettingsChange {
                date: night.date,
                label: setup.difference(&before, lang),
                setup,
            }),
            _ => {}
        }
        previous = Some(setup);
    }

    let mut unknown: Vec<UnknownStretch> = Vec::new();
    for night in &nights {
        if night.setup.is_some() {
            continue;
        }
        match unknown.last_mut() {
            Some(last) if last.to.succ_opt() == Some(night.date) => last.to = night.date,
            _ => unknown.push(UnknownStretch {
                from: night.date,
                to: night.date,
            }),
        }
    }

    Trend {
        nights,
        changes,
        unknown,
    }
}

/// The middle of a set of values, or `None` when it is empty.
fn median(values: &[f64]) -> Option<f64> {
    let mut values: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    Some(if values.len().is_multiple_of(2) {
        (values[middle - 1] + values[middle]) / 2.0
    } else {
        values[middle]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    fn setup(low: f64, high: f64) -> Setup {
        Setup {
            mode: Mode::ApapStandard,
            pressure_min: Some(low),
            pressure_max: Some(high),
            soft_pap: Some(SoftPap::Standard),
        }
    }

    fn night(day: u32, rate: f64, setup: Option<Setup>) -> TrendNight {
        TrendNight {
            date: NaiveDate::from_ymd_opt(2001, 1, day).unwrap(),
            events_per_hour: rate,
            hours: 7.0,
            events: rate * 7.0,
            exact_hours: 7.0,
            statistics_only: false,
            ring: false,
            mat: false,
            setup,
            rolling: None,
        }
    }

    #[test]
    fn the_rolling_value_grows_into_its_window() {
        let nights = (1..=20)
            .map(|day| night(day, f64::from(day), Some(setup(5.0, 9.0))))
            .collect();
        let trend = build(nights, Lang::De);
        // The first night is its own middle value.
        assert_eq!(trend.nights[0].rolling, Some(1.0));
        // By the fourteenth it covers a full fortnight: 1..14, middle pair 7 and 8.
        assert_eq!(trend.nights[13].rolling, Some(7.5));
        // And then it slides: 7..20, middle pair 13 and 14.
        assert_eq!(trend.nights[19].rolling, Some(13.5));
        assert!(trend.changes.is_empty(), "nothing changed");
        assert!(trend.unknown.is_empty());
    }

    #[test]
    fn a_settings_change_is_found_and_labelled() {
        let trend = build(
            vec![
                night(1, 4.0, Some(setup(5.0, 9.0))),
                night(2, 5.0, Some(setup(5.0, 9.0))),
                night(3, 3.0, Some(setup(7.0, 11.0))),
                night(4, 3.0, Some(setup(7.0, 11.0))),
            ],
            Lang::De,
        );
        assert_eq!(trend.changes.len(), 1);
        assert_eq!(trend.changes[0].date, date("2001-01-03"));
        assert_eq!(trend.changes[0].label, "7,0–11,0 hPa");
        // The very first night is not a change: there is nothing before it.
        assert!(trend.changes.iter().all(|c| c.date != date("2001-01-01")));
    }

    #[test]
    fn a_change_of_mode_or_relief_alone_is_still_a_change() {
        let mut later = setup(7.0, 11.0);
        later.soft_pap = Some(SoftPap::Off);
        let trend = build(
            vec![
                night(1, 4.0, Some(setup(7.0, 11.0))),
                night(2, 4.0, Some(later)),
            ],
            Lang::De,
        );
        assert_eq!(trend.changes.len(), 1);
        assert_eq!(trend.changes[0].label, "softPAP aus");
        let trend = build(
            vec![
                night(1, 4.0, Some(setup(7.0, 11.0))),
                night(2, 4.0, Some(setup(7.0, 11.0))),
            ],
            Lang::En,
        );
        assert!(trend.changes.is_empty());
    }

    #[test]
    fn nights_nothing_says_the_settings_of_become_one_stretch() {
        let trend = build(
            vec![
                night(1, 4.0, Some(setup(7.0, 11.0))),
                night(2, 4.0, None),
                night(3, 4.0, None),
                night(4, 4.0, Some(setup(7.0, 11.0))),
                night(6, 4.0, None),
            ],
            Lang::De,
        );
        assert_eq!(
            trend.unknown,
            vec![
                UnknownStretch {
                    from: date("2001-01-02"),
                    to: date("2001-01-03")
                },
                UnknownStretch {
                    from: date("2001-01-06"),
                    to: date("2001-01-06")
                },
            ]
        );
        // A gap in the settings is not a change when they come back the same.
        assert!(trend.changes.is_empty());
    }

    #[test]
    fn rows_arrive_in_date_order_whatever_order_they_were_given_in() {
        let trend = build(
            vec![night(3, 1.0, None), night(1, 2.0, None), night(2, 3.0, None)],
            Lang::De,
        );
        let dates: Vec<u32> = trend
            .nights
            .iter()
            .map(|n| chrono::Datelike::day(&n.date))
            .collect();
        assert_eq!(dates, vec![1, 2, 3]);
    }
}
