//! "Die Nacht in Kürze": a handful of plain sentences about one night.
//!
//! Someone who knows nothing about sleep medicine should understand from these what happened,
//! so they state facts and nothing else: no verdict, no advice, no threshold anybody is said to
//! be over or under. Where a figure means little on its own it is given the person's own
//! context instead — what the fortnight before looked like.
//!
//! [`compose`] is a pure function of [`NightFacts`], which is why it can be tested on nights
//! made up in code. [`crate::Library::brief`] does nothing but fill the facts in.

use chrono::NaiveDateTime;
use serde::Serialize;

use crate::text::{self, Lang};

/// At most this many sentences; past that a brief stops being a brief.
///
/// Six is what the fullest night comes to: the mask, the events with their split and their
/// context, the densest hour, the pressure, the oxygen and the mat's estimate. The limit is a
/// guard, not a budget anything is normally cut from.
const MAX_SENTENCES: usize = 6;

/// Fewer nights than this make no median worth printing.
pub const MIN_BASELINE_NIGHTS: usize = 3;

/// How many nights before a night its context is taken from.
pub const BASELINE_NIGHTS: usize = 14;

/// How far apart the obstructive and the central rate may be and still be called even.
const EVEN_WITHIN: f64 = 0.2;

/// The densest hour of a night counts only when it holds at least this share of the events.
const DENSE_HOUR_SHARE: f64 = 1.0 / 3.0;

/// The oxygen level the sentences speak about going under.
const SPO2_LOW: u16 = 90;

/// The sixty minutes of a night that hold the most events.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct DenseHour {
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    /// Events inside the window.
    pub events: usize,
    /// Events in the whole night, so the window can be read as a share.
    pub total: usize,
}

impl DenseHour {
    /// Whether the window holds enough of the night to be worth pointing at. A night whose
    /// events are spread evenly has no densest hour worth naming.
    pub fn notable(&self) -> bool {
        self.total > 0 && self.events as f64 >= self.total as f64 * DENSE_HOUR_SHARE
    }
}

/// The sixty-minute window of `times` holding the most of them. The window starts at an event,
/// which is enough: moving it further can only lose events, never gain any.
pub fn dense_hour(times: &[NaiveDateTime], window_minutes: i64) -> Option<DenseHour> {
    let mut times = times.to_vec();
    times.sort_unstable();
    let window = chrono::Duration::minutes(window_minutes);
    let mut best: Option<(usize, usize)> = None;
    let mut end = 0usize;
    for start in 0..times.len() {
        end = end.max(start);
        while end < times.len() && times[end] - times[start] < window {
            end += 1;
        }
        let count = end - start;
        if best.is_none_or(|(best_count, _)| count > best_count) {
            best = Some((count, start));
        }
    }
    let (count, start) = best?;
    Some(DenseHour {
        from: times[start],
        to: times[start] + window,
        events: count,
        total: times.len(),
    })
}

/// A figure's own history: the median of the nights before this one that had the figure at all.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Baseline {
    pub median: f64,
    /// How many nights the median was taken over. Never claimed to be fourteen when it is not.
    pub nights: usize,
}

impl Baseline {
    /// The median of the values, or `None` when there are too few to mean anything.
    pub fn of(values: &[f64]) -> Option<Baseline> {
        let mut values: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
        if values.len() < MIN_BASELINE_NIGHTS {
            return None;
        }
        values.sort_by(f64::total_cmp);
        let middle = values.len() / 2;
        let median = if values.len().is_multiple_of(2) {
            (values[middle - 1] + values[middle]) / 2.0
        } else {
            values[middle]
        };
        Some(Baseline {
            median,
            nights: values.len(),
        })
    }

    /// `14 Nächte davor: 2,6 je Stunde` — the quiet third line of a tile. The caller formats
    /// the figure, so the third line reads in the same units as the line above it.
    pub fn tile_line(&self, value: &str, lang: Lang) -> String {
        format!(
            "{} {}: {value}",
            text::nights(self.nights, lang),
            lang.pick("before", "davor")
        )
    }
}

/// The medians of the nights before one night, one per figure the window shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Baselines {
    pub events_per_hour: Option<Baseline>,
    pub hours: Option<Baseline>,
    /// Median of the per-night medians of the set pressure.
    pub set_pressure: Option<Baseline>,
    pub leak: Option<Baseline>,
    pub oxygen: Option<Baseline>,
    /// Minutes the mat called sleep.
    pub sleep_minutes: Option<Baseline>,
}

/// What the oximeter ring saw, as the brief needs it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct OxygenFacts {
    pub median: Option<u16>,
    pub lowest: Option<u16>,
    pub minutes_below_90: f64,
    pub drops: usize,
}

/// What the mat estimated, as the brief needs it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct SleepFacts {
    pub asleep_minutes: f64,
    pub rem_minutes: f64,
    pub deep_minutes: f64,
}

/// Everything a brief is written from.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NightFacts {
    /// `true` for a night the card holds no curves for, only the device's own daily summary.
    pub statistics_only: bool,
    /// `true` when the card does hold raw files for the night but they cover only a remnant of
    /// it, so the device's own figures were used instead. The two read differently: one night
    /// was never written to the card at all, the other only partly.
    pub raw_remnant: bool,
    /// Hours with the mask on.
    pub hours: f64,
    /// Sessions the night was made of. 0 for a night taken from the device's statistics, which
    /// does not say.
    pub sessions: usize,
    /// First mask-on and last mask-off, in real local time.
    pub span: Option<(NaiveDateTime, NaiveDateTime)>,
    /// Breathing events behind the rate.
    pub events: Option<usize>,
    pub events_per_hour: Option<f64>,
    pub obstructive_per_hour: Option<f64>,
    pub central_per_hour: Option<f64>,
    pub dense_hour: Option<DenseHour>,
    /// The range the machine was set to regulate in.
    pub pressure_range: Option<(f64, f64)>,
    /// Median of the pressure the automatic regulated to.
    pub set_pressure_median: Option<f64>,
    /// Share of the night the set pressure sat at the upper limit, 0 to 1.
    pub share_at_pressure_max: Option<f64>,
    /// Median leak, in l/min. The sentences do not use it; the figures above the chart do, and
    /// keeping it here is what lets them be built from one set of facts.
    pub leak_median: Option<f64>,
    pub oxygen: Option<OxygenFacts>,
    pub sleep: Option<SleepFacts>,
    pub baselines: Baselines,
}

impl NightFacts {
    /// A night nothing is known about: every sentence then simply has nothing to say.
    pub fn empty() -> NightFacts {
        NightFacts {
            statistics_only: false,
            raw_remnant: false,
            hours: 0.0,
            sessions: 0,
            span: None,
            events: None,
            events_per_hour: None,
            obstructive_per_hour: None,
            central_per_hour: None,
            dense_hour: None,
            pressure_range: None,
            set_pressure_median: None,
            share_at_pressure_max: None,
            leak_median: None,
            oxygen: None,
            sleep: None,
            baselines: Baselines::default(),
        }
    }
}

/// The sentences, in the order they are read.
pub fn compose(facts: &NightFacts, lang: Lang) -> Vec<String> {
    let mut sentences = Vec::new();
    if let Some(mask) = mask_sentence(facts, lang) {
        sentences.push(mask);
    }
    if let Some(events) = events_sentence(facts, lang) {
        sentences.push(events);
    }
    if let Some(dense) = dense_sentence(facts, lang) {
        sentences.push(dense);
    }
    if let Some(pressure) = pressure_sentence(facts, lang) {
        sentences.push(pressure);
    }
    if let Some(oxygen) = oxygen_sentence(facts, lang) {
        sentences.push(oxygen);
    }
    if let Some(sleep) = sleep_sentence(facts, lang) {
        sentences.push(sleep);
    }
    if facts.statistics_only {
        sentences.push(
            match (lang, facts.raw_remnant) {
                (Lang::De, false) => "Für diese Nacht liegen keine Kurven auf der Karte; die \
                     Zahlen oben kommen aus der Tageszusammenfassung des Geräts.",
                (Lang::De, true) => "Die Karte hat von dieser Nacht nur ein Bruchstück \
                     aufgezeichnet; die Zahlen oben kommen deshalb aus der \
                     Tageszusammenfassung des Geräts, Kurven gibt es dazu nicht.",
                (Lang::En, false) => "The card holds no curves for this night; the figures \
                     above come from the machine's own daily statistics.",
                (Lang::En, true) => "The card recorded only a fragment of this night, so the \
                     figures above come from the machine's own daily summary, and there are no \
                     curves to go with them.",
            }
            .to_string(),
        );
    }
    sentences.truncate(MAX_SENTENCES);
    sentences
}

fn mask_sentence(facts: &NightFacts, lang: Lang) -> Option<String> {
    if facts.hours <= 0.0 {
        return None;
    }
    let worn = text::hours(facts.hours);
    let when = facts.span.map(|(from, to)| (text::clock(from), text::clock(to)));
    Some(match (lang, when, facts.sessions) {
        (Lang::De, Some((from, to)), 0 | 1) => {
            format!("Die Maske lief {worn}, von {from} bis {to} Uhr.")
        }
        (Lang::De, Some((from, to)), sessions) => format!(
            "Die Maske lief {worn} in {} Sitzungen, von {from} bis {to} Uhr.",
            text::counted(sessions, lang)
        ),
        (Lang::De, None, _) => {
            format!("Die Maske lief {worn}; wann genau, hat das Gerät nicht gespeichert.")
        }
        (Lang::En, Some((from, to)), 0 | 1) => {
            format!("The mask ran for {worn}, from {from} to {to}.")
        }
        (Lang::En, Some((from, to)), sessions) => format!(
            "The mask ran for {worn} in {} sessions, from {from} to {to}.",
            text::counted(sessions, lang)
        ),
        (Lang::En, None, _) => {
            format!("The mask ran for {worn}; the machine did not record when exactly.")
        }
    })
}

fn events_sentence(facts: &NightFacts, lang: Lang) -> Option<String> {
    let rate = facts.events_per_hour?;
    let per_hour = text::number(rate, 1, lang);
    let counted = facts.events.filter(|count| *count > 0);
    let mut sentence = match (lang, counted) {
        (Lang::De, Some(count)) => format!(
            "Das Gerät hat {count} Atmungsereignisse gezählt, {per_hour} je Stunde"
        ),
        (Lang::De, None) => format!("Das Gerät kam auf {per_hour} Atmungsereignisse je Stunde"),
        (Lang::En, Some(count)) => {
            format!("The machine counted {count} breathing events, {per_hour} an hour")
        }
        (Lang::En, None) => format!("The machine came to {per_hour} breathing events an hour"),
    };
    if let Some(split) = split_clause(facts, lang) {
        sentence.push_str(&split);
    }
    if let Some(baseline) = facts.baselines.events_per_hour {
        let median = text::number(baseline.median, 1, lang);
        let nights = baseline.nights;
        sentence.push_str(&match lang {
            Lang::De => format!(
                "; in den {nights} Nächten davor lag der mittlere Wert bei {median} je Stunde"
            ),
            Lang::En => {
                format!("; the middle value of the {nights} nights before was {median}")
            }
        });
    }
    sentence.push('.');
    Some(sentence)
}

/// How the events split between obstructive and central, as a clause of the events sentence.
/// It belongs to that sentence rather than standing alone: it is the same events, described.
fn split_clause(facts: &NightFacts, lang: Lang) -> Option<String> {
    let (obstructive, central) = (facts.obstructive_per_hour?, facts.central_per_hour?);
    if obstructive + central <= 0.0 {
        return None;
    }
    let (first, second) = (
        text::number(obstructive, 1, lang),
        text::number(central, 1, lang),
    );
    // "About half and half" only when they really are: within a fifth of each other.
    let even = (obstructive - central).abs() <= (obstructive + central) / 2.0 * EVEN_WITHIN;
    Some(match (lang, even) {
        (Lang::De, true) => ", etwa je zur Hälfte obstruktive und zentrale".to_string(),
        (Lang::De, false) => {
            format!(", davon {first} obstruktive und {second} zentrale je Stunde")
        }
        (Lang::En, true) => ", about half of them obstructive and half central".to_string(),
        (Lang::En, false) => {
            format!(", of which {first} an hour were obstructive and {second} central")
        }
    })
}

fn dense_sentence(facts: &NightFacts, lang: Lang) -> Option<String> {
    let dense = facts.dense_hour.filter(DenseHour::notable)?;
    let (from, to) = (text::clock(dense.from), text::clock(dense.to));
    let (events, total) = (dense.events, dense.total);
    Some(match lang {
        Lang::De => format!(
            "Am dichtesten lagen sie zwischen {from} und {to} Uhr: {events} von {total} \
             Ereignissen."
        ),
        Lang::En => {
            format!("They sat closest together between {from} and {to}: {events} of {total}.")
        }
    })
}

fn pressure_sentence(facts: &NightFacts, lang: Lang) -> Option<String> {
    let median = facts.set_pressure_median;
    let range = facts.pressure_range;
    if median.is_none() && range.is_none() {
        return None;
    }
    let mut sentence = match (lang, range, median) {
        (Lang::De, Some((low, high)), Some(median)) => format!(
            "Der Druck wurde zwischen {} und {} hPa geregelt und lag meist bei {} hPa",
            text::number(low, 1, lang),
            text::number(high, 1, lang),
            text::number(median, 1, lang)
        ),
        (Lang::De, Some((low, high)), None) => format!(
            "Das Gerät war auf {} bis {} hPa eingestellt",
            text::number(low, 1, lang),
            text::number(high, 1, lang)
        ),
        (Lang::De, None, Some(median)) => format!(
            "Der eingestellte Druck lag meist bei {} hPa",
            text::number(median, 1, lang)
        ),
        (Lang::En, Some((low, high)), Some(median)) => format!(
            "The pressure was regulated between {} and {} hPa and was typically {} hPa",
            text::number(low, 1, lang),
            text::number(high, 1, lang),
            text::number(median, 1, lang)
        ),
        (Lang::En, Some((low, high)), None) => format!(
            "The machine was set to {} to {} hPa",
            text::number(low, 1, lang),
            text::number(high, 1, lang)
        ),
        (Lang::En, None, Some(median)) => format!(
            "The set pressure was typically {} hPa",
            text::number(median, 1, lang)
        ),
        (_, None, None) => return None,
    };
    // The same trap: a share that rounds to nothing is not the same as never being there.
    if let Some(share) = facts.share_at_pressure_max {
        let percent = text::number(share * 100.0, 0, lang);
        let rounds_away = share > 0.0 && share * 100.0 < 0.5;
        sentence.push_str(&match (lang, share > 0.0, rounds_away) {
            (Lang::De, false, _) => "; die Obergrenze erreichte er nicht".to_string(),
            (Lang::De, true, true) => {
                "; an der Obergrenze stand er weniger als 1 % der Zeit".to_string()
            }
            (Lang::De, true, false) => {
                format!("; {percent} % der Zeit stand er an der Obergrenze")
            }
            (Lang::En, false, _) => "; it never reached the upper limit".to_string(),
            (Lang::En, true, true) => {
                "; it sat at the upper limit for less than 1 % of the night".to_string()
            }
            (Lang::En, true, false) => {
                format!("; for {percent} % of the night it sat at the upper limit")
            }
        });
    }
    sentence.push('.');
    Some(sentence)
}

fn oxygen_sentence(facts: &NightFacts, lang: Lang) -> Option<String> {
    let oxygen = facts.oxygen?;
    let median = oxygen.median?;
    let mut sentence = match (lang, oxygen.lowest) {
        (Lang::De, Some(lowest)) => format!(
            "Der Sauerstoff lag meist bei {median} %, am tiefsten bei {lowest} %"
        ),
        (Lang::De, None) => format!("Der Sauerstoff lag meist bei {median} %"),
        (Lang::En, Some(lowest)) => {
            format!("Oxygen was typically {median} % and reached down to {lowest} %")
        }
        (Lang::En, None) => format!("Oxygen was typically {median} %"),
    };
    // A night that touched 88 % did go under 90 %, however short that was. Rounding the time
    // down to nothing must never turn into the sentence saying it did not happen.
    let low_minutes = oxygen.minutes_below_90;
    let went_under = low_minutes > 0.0 || oxygen.lowest.is_some_and(|low| low < SPO2_LOW);
    sentence.push_str(&match (lang, went_under, low_minutes >= 0.5) {
        (Lang::De, true, true) => format!(
            "; unter 90 % war er {} lang",
            text::minutes(low_minutes, lang)
        ),
        (Lang::De, true, false) => "; unter 90 % war er weniger als eine Minute".to_string(),
        (Lang::De, false, _) => "; unter 90 % kam er nicht".to_string(),
        (Lang::En, true, true) => format!(
            "; it was under 90 % for {}",
            text::minutes(low_minutes, lang)
        ),
        (Lang::En, true, false) => "; it was under 90 % for less than a minute".to_string(),
        (Lang::En, false, _) => "; it never went under 90 %".to_string(),
    });
    if oxygen.drops > 0 {
        let drops = oxygen.drops;
        sentence.push_str(&match lang {
            Lang::De => format!(", gezählt wurden {drops} Abfälle"),
            Lang::En => format!(", and {drops} dips were counted"),
        });
    }
    sentence.push('.');
    Some(sentence)
}

fn sleep_sentence(facts: &NightFacts, lang: Lang) -> Option<String> {
    let sleep = facts.sleep.filter(|s| s.asleep_minutes > 0.0)?;
    let asleep = text::minutes(sleep.asleep_minutes, lang);
    let rem = text::minutes(sleep.rem_minutes, lang);
    let deep = text::minutes(sleep.deep_minutes, lang);
    Some(match lang {
        Lang::De => format!(
            "Die Matte schätzt {asleep} Schlaf, davon {rem} REM und {deep} Tiefschlaf."
        ),
        Lang::En => {
            format!("The mat estimates {asleep} of sleep, {rem} of it REM and {deep} deep.")
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> NaiveDateTime {
        text.parse().unwrap()
    }

    /// A made-up night with everything in it. No figure here is anybody's.
    fn full_night() -> NightFacts {
        NightFacts {
            hours: 6.0,
            sessions: 3,
            span: Some((at("2001-01-02T22:10:00"), at("2001-01-03T05:30:00"))),
            events: Some(42),
            events_per_hour: Some(7.02),
            obstructive_per_hour: Some(3.4),
            central_per_hour: Some(3.62),
            pressure_range: Some((5.0, 9.0)),
            set_pressure_median: Some(6.5),
            share_at_pressure_max: Some(0.182),
            oxygen: Some(OxygenFacts {
                median: Some(93),
                lowest: Some(84),
                minutes_below_90: 11.0,
                drops: 9,
            }),
            sleep: Some(SleepFacts {
                asleep_minutes: 320.0,
                rem_minutes: 55.0,
                deep_minutes: 80.0,
            }),
            baselines: Baselines {
                events_per_hour: Some(Baseline {
                    median: 2.1,
                    nights: 14,
                }),
                ..Baselines::default()
            },
            ..NightFacts::empty()
        }
    }

    #[test]
    fn a_full_night_reads_as_german_sentences() {
        let sentences = compose(&full_night(), Lang::De);
        assert!(
            sentences.len() <= MAX_SENTENCES,
            "a brief stays short: {sentences:#?}"
        );
        assert_eq!(
            sentences[0],
            "Die Maske lief 6:00 h in drei Sitzungen, von 22:10 bis 05:30 Uhr."
        );
        assert_eq!(
            sentences[1],
            "Das Gerät hat 42 Atmungsereignisse gezählt, 7,0 je Stunde, etwa je zur Hälfte \
             obstruktive und zentrale; in den 14 Nächten davor lag der mittlere Wert bei 2,1 \
             je Stunde."
        );
        assert!(
            sentences
                .iter()
                .any(|s| s == "Der Druck wurde zwischen 5,0 und 9,0 hPa geregelt und lag \
                              meist bei 6,5 hPa; 18 % der Zeit stand er an der Obergrenze."),
            "{sentences:#?}"
        );
        assert!(
            sentences.iter().any(|s| s
                == "Der Sauerstoff lag meist bei 93 %, am tiefsten bei 84 %; unter 90 % war \
                    er 11 min lang, gezählt wurden 9 Abfälle."),
            "{sentences:#?}"
        );
        assert_eq!(
            sentences[sentences.len() - 1],
            "Die Matte schätzt 5 h 20 min Schlaf, davon 55 min REM und 1 h 20 min Tiefschlaf."
        );
        // Every sentence is a sentence: it ends in a full stop and starts with a capital.
        for sentence in &sentences {
            assert!(sentence.ends_with('.'), "{sentence:?} is not a sentence");
            assert!(
                sentence.chars().next().is_some_and(char::is_uppercase),
                "{sentence:?} does not start with a capital"
            );
            assert!(!sentence.contains(".0 "), "{sentence:?} has an English decimal point");
        }
    }

    #[test]
    fn the_same_night_reads_as_english_sentences() {
        let sentences = compose(&full_night(), Lang::En);
        assert_eq!(
            sentences[0],
            "The mask ran for 6:00 h in three sessions, from 22:10 to 05:30."
        );
        assert_eq!(
            sentences[1],
            "The machine counted 42 breathing events, 7.0 an hour, about half of them \
             obstructive and half central; the middle value of the 14 nights before was 2.1."
        );
        for sentence in &sentences {
            assert!(sentence.ends_with('.'), "{sentence:?}");
        }
    }

    #[test]
    fn an_even_split_is_said_to_be_even() {
        let mut facts = full_night();
        let sentences = compose(&facts, Lang::De);
        assert!(
            sentences[1].contains("etwa je zur Hälfte obstruktive und zentrale"),
            "{sentences:#?}"
        );
        // Far apart, and the clause names both rates instead.
        facts.central_per_hour = Some(0.9);
        let sentences = compose(&facts, Lang::De);
        assert!(
            sentences[1].contains("davon 3,4 obstruktive und 0,9 zentrale je Stunde"),
            "{sentences:#?}"
        );
    }

    #[test]
    fn the_densest_hour_is_named_only_when_it_holds_a_third() {
        let mut facts = full_night();
        facts.sleep = None;
        facts.dense_hour = Some(DenseHour {
            from: at("2001-01-03T02:09:00"),
            to: at("2001-01-03T03:09:00"),
            events: 19,
            total: 42,
        });
        let sentences = compose(&facts, Lang::De);
        assert!(
            sentences.iter().any(|s| s
                == "Am dichtesten lagen sie zwischen 02:09 und 03:09 Uhr: 19 von 42 Ereignissen."),
            "{sentences:#?}"
        );
        // Spread evenly: no densest hour worth naming.
        facts.dense_hour = Some(DenseHour {
            from: at("2001-01-03T02:09:00"),
            to: at("2001-01-03T03:09:00"),
            events: 5,
            total: 42,
        });
        let sentences = compose(&facts, Lang::De);
        assert!(
            !sentences.iter().any(|s| s.starts_with("Am dichtesten")),
            "{sentences:#?}"
        );
    }

    #[test]
    fn a_night_from_the_device_statistics_still_has_something_to_say() {
        let facts = NightFacts {
            statistics_only: true,
            hours: 5.5,
            sessions: 0,
            events: Some(26),
            events_per_hour: Some(4.75),
            baselines: Baselines {
                events_per_hour: Some(Baseline {
                    median: 6.1,
                    nights: 9,
                }),
                ..Baselines::default()
            },
            ..NightFacts::empty()
        };
        let sentences = compose(&facts, Lang::De);
        assert_eq!(
            sentences,
            vec![
                "Die Maske lief 5:30 h; wann genau, hat das Gerät nicht gespeichert."
                    .to_string(),
                "Das Gerät hat 26 Atmungsereignisse gezählt, 4,8 je Stunde; in den 9 Nächten \
                 davor lag der mittlere Wert bei 6,1 je Stunde."
                    .to_string(),
                "Für diese Nacht liegen keine Kurven auf der Karte; die Zahlen oben kommen \
                 aus der Tageszusammenfassung des Geräts."
                    .to_string(),
            ]
        );
    }

    #[test]
    fn a_night_with_nothing_in_it_says_nothing() {
        assert!(compose(&NightFacts::empty(), Lang::De).is_empty());
        assert!(compose(&NightFacts::empty(), Lang::En).is_empty());
    }

    #[test]
    fn oxygen_that_never_dropped_is_said_so() {
        let facts = NightFacts {
            oxygen: Some(OxygenFacts {
                median: Some(98),
                lowest: Some(94),
                minutes_below_90: 0.0,
                drops: 0,
            }),
            ..NightFacts::empty()
        };
        assert_eq!(
            compose(&facts, Lang::De),
            vec!["Der Sauerstoff lag meist bei 98 %, am tiefsten bei 94 %; unter 90 % kam \
                  er nicht."]
        );
    }

    #[test]
    fn a_dip_too_short_to_count_in_minutes_is_still_a_dip() {
        // The lowest reading is under 90 but the time there rounds to nothing: the sentence
        // must not then claim it never happened.
        let facts = NightFacts {
            oxygen: Some(OxygenFacts {
                median: Some(96),
                lowest: Some(87),
                minutes_below_90: 0.2,
                drops: 7,
            }),
            ..NightFacts::empty()
        };
        assert_eq!(
            compose(&facts, Lang::De),
            vec!["Der Sauerstoff lag meist bei 96 %, am tiefsten bei 87 %; unter 90 % war \
                  er weniger als eine Minute, gezählt wurden 7 Abfälle."]
        );
        assert_eq!(
            compose(&facts, Lang::En),
            vec!["Oxygen was typically 96 % and reached down to 87 %; it was under 90 % \
                  for less than a minute, and 7 dips were counted."]
        );
        // Nothing under 90 at all, and the sentence may say so.
        let never = NightFacts {
            oxygen: Some(OxygenFacts {
                median: Some(96),
                lowest: Some(93),
                minutes_below_90: 0.0,
                drops: 0,
            }),
            ..NightFacts::empty()
        };
        assert!(compose(&never, Lang::De)[0].ends_with("unter 90 % kam er nicht."));
        assert!(compose(&never, Lang::En)[0].ends_with("it never went under 90 %."));
    }

    #[test]
    fn a_share_that_rounds_to_nothing_is_not_the_same_as_never() {
        let at = |share: f64| NightFacts {
            pressure_range: Some((5.0, 9.0)),
            set_pressure_median: Some(6.5),
            share_at_pressure_max: Some(share),
            ..NightFacts::empty()
        };
        assert!(
            compose(&at(0.0), Lang::De)[0].ends_with("die Obergrenze erreichte er nicht."),
            "{:?}",
            compose(&at(0.0), Lang::De)
        );
        assert!(compose(&at(0.0), Lang::En)[0].ends_with("it never reached the upper limit."));
        assert!(
            compose(&at(0.002), Lang::De)[0]
                .ends_with("an der Obergrenze stand er weniger als 1 % der Zeit."),
            "{:?}",
            compose(&at(0.002), Lang::De)
        );
        assert!(
            compose(&at(0.002), Lang::En)[0]
                .ends_with("it sat at the upper limit for less than 1 % of the night.")
        );
        assert!(compose(&at(0.31), Lang::De)[0].ends_with("31 % der Zeit stand er an der Obergrenze."));
    }

    #[test]
    fn the_densest_window_is_found_and_counted() {
        // Twenty events in ten minutes, then five spread over three hours.
        let mut times: Vec<NaiveDateTime> = (0..20)
            .map(|i| at("2001-01-03T02:00:00") + chrono::Duration::seconds(i * 30))
            .collect();
        times.extend(
            (0..5).map(|i| at("2001-01-03T04:00:00") + chrono::Duration::minutes(i * 36)),
        );
        let dense = dense_hour(&times, 60).expect("a window");
        assert_eq!(dense.events, 20);
        assert_eq!(dense.total, 25);
        assert_eq!(dense.from, at("2001-01-03T02:00:00"));
        assert_eq!(dense.to, at("2001-01-03T03:00:00"));
        assert!(dense.notable());
        assert!(dense_hour(&[], 60).is_none());
        // One event is its own densest hour, but never a notable one.
        let single = dense_hour(&times[..1], 60).unwrap();
        assert_eq!(single.events, 1);
        assert!(single.notable(), "one of one is all of them");
    }

    #[test]
    fn a_baseline_needs_enough_nights() {
        assert!(Baseline::of(&[1.0, 2.0]).is_none());
        let three = Baseline::of(&[3.0, 1.0, 2.0]).unwrap();
        assert_eq!(three.median, 2.0);
        assert_eq!(three.nights, 3);
        // An even count takes the middle pair.
        assert_eq!(Baseline::of(&[1.0, 2.0, 3.0, 4.0]).unwrap().median, 2.5);
        // Values that are not numbers do not count towards the night tally either.
        assert!(Baseline::of(&[1.0, f64::NAN, 2.0]).is_none());
        assert_eq!(
            Baseline::of(&[5.3, 5.3, 5.3])
                .unwrap()
                .tile_line("5,3 je Stunde", Lang::De),
            "3 Nächte davor: 5,3 je Stunde"
        );
    }
}
