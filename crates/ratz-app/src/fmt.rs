// Ratz, GPL-3.0-only. See LICENSE.
//! Numbers, clock times and dates as the interface shows them. One formatter for all of them,
//! so an axis label, a tile and the readout never disagree about the decimal mark.
//!
//! Each function that reads differently in the two languages has a `_in` twin that takes the
//! language, which is what the tests use: the language itself is decided once per process.

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime, Timelike};

use crate::i18n;

/// Weekdays, Monday first, as the night list abbreviates them.
const WEEKDAYS_DE: [&str; 7] = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"];
const WEEKDAYS_EN: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

const MONTHS_DE: [&str; 12] = [
    "Januar",
    "Februar",
    "März",
    "April",
    "Mai",
    "Juni",
    "Juli",
    "August",
    "September",
    "Oktober",
    "November",
    "Dezember",
];
const MONTHS_EN: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// A number with `decimals` places, with a decimal comma when the interface is German.
pub fn number(value: f64, decimals: usize) -> String {
    number_in(value, decimals, i18n::german())
}

fn number_in(value: f64, decimals: usize, german: bool) -> String {
    if !value.is_finite() {
        return "–".into();
    }
    let text = format!("{value:.decimals$}");
    if german { text.replace('.', ",") } else { text }
}

/// Hours as `7:14 h`.
pub fn hours(value: f64) -> String {
    if !value.is_finite() || value < 0.0 {
        return "–".into();
    }
    let minutes = (value * 60.0).round() as i64;
    format!("{}:{:02} h", minutes / 60, minutes % 60)
}

/// Minutes as `2 h 14 min`, or `47 min` under an hour.
pub fn minutes(value: f64) -> String {
    if !value.is_finite() || value < 0.0 {
        return "–".into();
    }
    let total = value.round() as i64;
    if total >= 60 {
        format!("{} h {:02} min", total / 60, total % 60)
    } else {
        format!("{total} min")
    }
}

/// A span of seconds as `12 s` or `2:05 min`.
pub fn duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "–".into();
    }
    let whole = seconds.round() as i64;
    if whole < 90 {
        format!("{whole} s")
    } else {
        format!("{}:{:02} min", whole / 60, whole % 60)
    }
}

/// `23:59`.
pub fn clock(at: NaiveDateTime) -> String {
    format!("{:02}:{:02}", at.hour(), at.minute())
}

/// `23:59:04`.
pub fn clock_seconds(at: NaiveDateTime) -> String {
    format!("{:02}:{:02}:{:02}", at.hour(), at.minute(), at.second())
}

/// The short label of one night in the list: `Di 29.12.` in German, `Tue 29 Dec` in English.
pub fn night_label(date: NaiveDate) -> String {
    night_label_in(date, i18n::german())
}

fn night_label_in(date: NaiveDate, german: bool) -> String {
    let index = date.weekday().num_days_from_monday() as usize;
    if german {
        format!(
            "{} {}.{}.",
            WEEKDAYS_DE[index],
            date.day(),
            date.month()
        )
    } else {
        format!(
            "{} {} {}",
            WEEKDAYS_EN[index],
            date.day(),
            &MONTHS_EN[date.month0() as usize][..3]
        )
    }
}

/// The language finished text is written in.
pub fn lang() -> ratz_core::Lang {
    if i18n::german() {
        ratz_core::Lang::De
    } else {
        ratz_core::Lang::En
    }
}

/// `1 Sitzung` or `2 Sitzungen`.
pub fn sessions(count: usize) -> String {
    ratz_core::text::sessions(count, lang())
}

/// `1 Nacht` or `14 Nächte`.
pub fn nights(count: usize) -> String {
    ratz_core::text::nights(count, lang())
}

/// The three-letter month the trend's date axis carries: `Dez`.
pub fn month_short(date: NaiveDate) -> String {
    let months = if i18n::german() { MONTHS_DE } else { MONTHS_EN };
    let name = months[date.month0() as usize];
    let short: String = name.chars().take(3).collect();
    if date.month() == 1 {
        format!("{short} {}", date.year())
    } else {
        short
    }
}

/// The heading one group of the night list carries: `Dezember 2026`.
pub fn month_label(date: NaiveDate) -> String {
    let months = if i18n::german() { MONTHS_DE } else { MONTHS_EN };
    format!("{} {}", months[date.month0() as usize], date.year())
}

/// The title of a night: `Nacht vom 29. auf den 30.12.2026`, over a month or a year boundary
/// too (`Nacht vom 31.12.2026 auf den 1.1.2027`).
pub fn night_title(date: NaiveDate) -> String {
    night_title_in(date, i18n::german())
}

fn night_title_in(date: NaiveDate, german: bool) -> String {
    let next = date.succ_opt().unwrap_or(date);
    let same_month = next.month() == date.month() && next.year() == date.year();
    match (german, same_month) {
        (true, true) => format!(
            "Nacht vom {}. auf den {}.{}.{}",
            date.day(),
            next.day(),
            next.month(),
            next.year()
        ),
        (true, false) => format!(
            "Nacht vom {}.{}.{} auf den {}.{}.{}",
            date.day(),
            date.month(),
            date.year(),
            next.day(),
            next.month(),
            next.year()
        ),
        (false, true) => format!(
            "Night of {} to {} {} {}",
            date.day(),
            next.day(),
            MONTHS_EN[next.month0() as usize],
            next.year()
        ),
        (false, false) => format!(
            "Night of {} {} {} to {} {} {}",
            date.day(),
            MONTHS_EN[date.month0() as usize],
            date.year(),
            next.day(),
            MONTHS_EN[next.month0() as usize],
            next.year()
        ),
    }
}

/// `HH:MM`, or `HH:MM:SS` once the window is short enough for seconds to matter.
pub fn axis_time(at: NaiveDateTime, window_seconds: f64) -> String {
    if window_seconds <= 600.0 {
        clock_seconds(at)
    } else {
        clock(at)
    }
}

/// Parses `HH:MM` or `HH:MM:SS` from one of the screenshot environment variables.
pub fn parse_clock(text: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(text.trim(), "%H:%M:%S")
        .or_else(|_| NaiveTime::parse_from_str(text.trim(), "%H:%M"))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    #[test]
    fn the_night_title_survives_a_month_and_a_year_boundary() {
        assert_eq!(
            night_title_in(date("2001-01-02"), true),
            "Nacht vom 2. auf den 3.1.2001"
        );
        assert_eq!(
            night_title_in(date("2001-01-31"), true),
            "Nacht vom 31.1.2001 auf den 1.2.2001"
        );
        assert_eq!(
            night_title_in(date("2001-12-31"), true),
            "Nacht vom 31.12.2001 auf den 1.1.2002"
        );
        assert_eq!(
            night_title_in(date("2001-01-02"), false),
            "Night of 2 to 3 January 2001"
        );
    }

    #[test]
    fn a_night_label_names_the_weekday_of_the_evening() {
        // 2 January 2001 was a Tuesday.
        assert_eq!(night_label_in(date("2001-01-02"), true), "Di 2.1.");
        assert_eq!(night_label_in(date("2001-01-02"), false), "Tue 2 Jan");
    }

    #[test]
    fn german_numbers_carry_a_decimal_comma() {
        assert_eq!(number_in(12.75, 2, true), "12,75");
        assert_eq!(number_in(12.75, 2, false), "12.75");
        assert_eq!(number_in(f64::NAN, 1, true), "–");
    }

    #[test]
    fn durations_and_hours_read_as_a_clock() {
        assert_eq!(hours(7.5), "7:30 h");
        assert_eq!(hours(0.0), "0:00 h");
        assert_eq!(hours(f64::NAN), "–");
        assert_eq!(minutes(47.0), "47 min");
        assert_eq!(minutes(134.0), "2 h 14 min");
        assert_eq!(duration(12.0), "12 s");
        assert_eq!(duration(125.0), "2:05 min");
    }

    #[test]
    fn clock_times_are_two_digits() {
        let at: NaiveDateTime = "2001-01-02T03:04:05".parse().unwrap();
        assert_eq!(clock(at), "03:04");
        assert_eq!(clock_seconds(at), "03:04:05");
        assert_eq!(axis_time(at, 3600.0), "03:04");
        assert_eq!(axis_time(at, 120.0), "03:04:05");
    }

    #[test]
    fn a_clock_string_parses_with_and_without_seconds() {
        assert_eq!(parse_clock("23:59"), NaiveTime::from_hms_opt(23, 59, 0));
        assert_eq!(parse_clock(" 03:04:05 "), NaiveTime::from_hms_opt(3, 4, 5));
        assert_eq!(parse_clock("nonsense"), None);
    }
}
