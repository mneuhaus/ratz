//! Numbers, clock times and counts as a person reads them, in German or English.
//!
//! The core needs these because it writes finished sentences ([`crate::brief`]); the window has
//! its own copy for axis labels and tiles. Both agree on the decimal mark, which is what matters:
//! a sentence saying `16,3` must never sit over a tile saying `16.3`.

/// Which language finished text is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    De,
    En,
}

impl Lang {
    /// Picks the German or the English string.
    pub fn pick(self, en: &'static str, de: &'static str) -> &'static str {
        match self {
            Lang::De => de,
            Lang::En => en,
        }
    }
}

/// A number with `decimals` places, with a decimal comma in German.
pub fn number(value: f64, decimals: usize, lang: Lang) -> String {
    if !value.is_finite() {
        return "–".into();
    }
    let text = format!("{value:.decimals$}");
    match lang {
        Lang::De => text.replace('.', ","),
        Lang::En => text,
    }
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
pub fn minutes(value: f64, lang: Lang) -> String {
    if !value.is_finite() || value < 0.0 {
        return "–".into();
    }
    let total = value.round() as i64;
    let _ = lang;
    if total >= 60 {
        format!("{} h {:02} min", total / 60, total % 60)
    } else {
        format!("{total} min")
    }
}

/// `02:09`, the way every time in a sentence is written.
pub fn clock(at: chrono::NaiveDateTime) -> String {
    use chrono::Timelike as _;
    format!("{:02}:{:02}", at.hour(), at.minute())
}

/// A small count as a word, which reads better than a figure in a sentence: `in zwei Sitzungen`
/// rather than `in 2 Sitzungen`. Above twelve the figure is clearer than the word.
pub fn counted(count: usize, lang: Lang) -> String {
    const DE: [&str; 13] = [
        "null", "einer", "zwei", "drei", "vier", "fünf", "sechs", "sieben", "acht", "neun",
        "zehn", "elf", "zwölf",
    ];
    const EN: [&str; 13] = [
        "no", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
        "eleven", "twelve",
    ];
    match (lang, DE.get(count), EN.get(count)) {
        (Lang::De, Some(word), _) => (*word).to_string(),
        (Lang::En, _, Some(word)) => (*word).to_string(),
        _ => count.to_string(),
    }
}

/// `1 Nacht` / `14 Nächte`, `1 night` / `14 nights`: a count with its noun, in the right
/// number. German and English both change the noun, so neither can be written with a bare `s`.
pub fn plural(count: usize, lang: Lang, one: (&str, &str), many: (&str, &str)) -> String {
    let word = match (lang, count == 1) {
        (Lang::De, true) => one.1,
        (Lang::De, false) => many.1,
        (Lang::En, true) => one.0,
        (Lang::En, false) => many.0,
    };
    format!("{count} {word}")
}

/// `1 Nacht` / `14 Nächte`.
pub fn nights(count: usize, lang: Lang) -> String {
    plural(count, lang, ("night", "Nacht"), ("nights", "Nächte"))
}

/// `1 Sitzung` / `2 Sitzungen`.
pub fn sessions(count: usize, lang: Lang) -> String {
    plural(count, lang, ("session", "Sitzung"), ("sessions", "Sitzungen"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn german_numbers_carry_a_decimal_comma() {
        assert_eq!(number(5.27, 1, Lang::De), "5,3");
        assert_eq!(number(5.27, 1, Lang::En), "5.3");
        assert_eq!(number(f64::NAN, 1, Lang::De), "–");
    }

    #[test]
    fn hours_and_minutes_read_as_a_clock() {
        assert_eq!(hours(7.5), "7:30 h");
        assert_eq!(hours(-1.0), "–");
        assert_eq!(minutes(47.0, Lang::De), "47 min");
        assert_eq!(minutes(134.0, Lang::De), "2 h 14 min");
    }

    #[test]
    fn a_time_in_a_sentence_has_two_digits() {
        let at: chrono::NaiveDateTime = "2001-01-02T02:09:40".parse().unwrap();
        assert_eq!(clock(at), "02:09");
    }

    #[test]
    fn counts_carry_their_noun_in_the_right_number() {
        assert_eq!(nights(1, Lang::De), "1 Nacht");
        assert_eq!(nights(14, Lang::De), "14 Nächte");
        assert_eq!(nights(1, Lang::En), "1 night");
        assert_eq!(nights(14, Lang::En), "14 nights");
        assert_eq!(sessions(1, Lang::De), "1 Sitzung");
        assert_eq!(sessions(2, Lang::En), "2 sessions");
    }

    #[test]
    fn small_counts_become_words() {
        assert_eq!(counted(2, Lang::De), "zwei");
        assert_eq!(counted(2, Lang::En), "two");
        assert_eq!(counted(14, Lang::De), "14");
    }
}
