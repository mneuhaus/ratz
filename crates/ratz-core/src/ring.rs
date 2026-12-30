//! Reader for the Wellue O2Ring exports (CSV written by the ViHealth phone app).
//!
//! The export is UTF-8 with a byte order mark and one row every four seconds (some exporters
//! write every second). The header is localised: `Zeit,Sauerstoff Stufe,Pulsfrequenz,Bewegung`
//! in German, `Time,Oxygen Level,Pulse Rate,Motion` in English, so columns are found by
//! keyword exactly as the owner's `spo2.py` does. `--` means the ring had no reading.
//!
//! Ring timestamps are real local time and need no clock correction.

use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::{DateTime, NaiveDateTime};
use chrono_tz::Tz;

use crate::Error;

/// One four-second sample of the ring.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RingSample {
    /// Real local time of the sample.
    pub at: NaiveDateTime,
    /// Oxygen saturation in percent, `None` while the ring had no reading.
    pub spo2: Option<u16>,
    /// Pulse rate in beats per minute, `None` while the ring had no reading.
    pub pulse: Option<u16>,
    /// The ring's movement score.
    pub motion: Option<i32>,
}

/// A stretch with no samples at all.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gap {
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub seconds: i64,
}

/// Every ring sample found, deduplicated and in time order.
#[derive(Debug, Clone, Default)]
pub struct RingData {
    /// Samples in time order; at most one per timestamp.
    pub samples: Vec<RingSample>,
    /// The files the samples came from, in read order.
    pub files: Vec<PathBuf>,
    /// Samples dropped because another file already had that timestamp.
    pub duplicates: usize,
}

impl RingData {
    /// Reads every CSV named by `sources`. A source may be a file or a folder; folders are read
    /// one level deep only, so a folder of raw copies next to the corrected ones is not picked
    /// up by accident.
    pub fn load(sources: &[PathBuf]) -> Result<Self, Error> {
        let mut paths: Vec<PathBuf> = Vec::new();
        for source in sources {
            if source.is_dir() {
                let mut found: Vec<PathBuf> = std::fs::read_dir(source)
                    .map_err(|e| Error::io(source, e))?
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.is_file()
                            && p.extension()
                                .is_some_and(|e| e.eq_ignore_ascii_case("csv"))
                    })
                    .collect();
                found.sort();
                paths.extend(found);
            } else if source.is_file() {
                paths.push(source.clone());
            }
        }

        // Keyed by timestamp: the first file that carries a sample wins, later copies of the
        // same instant are counted and dropped.
        let mut by_time: BTreeMap<NaiveDateTime, RingSample> = BTreeMap::new();
        let mut duplicates = 0usize;
        let mut files = Vec::new();
        for path in paths {
            let bytes = std::fs::read(&path).map_err(|e| Error::io(&path, e))?;
            let samples = parse(&bytes)?;
            if samples.is_empty() {
                continue;
            }
            files.push(path);
            for sample in samples {
                match by_time.entry(sample.at) {
                    std::collections::btree_map::Entry::Vacant(slot) => {
                        slot.insert(sample);
                    }
                    std::collections::btree_map::Entry::Occupied(_) => duplicates += 1,
                }
            }
        }
        Ok(RingData {
            samples: by_time.into_values().collect(),
            files,
            duplicates,
        })
    }

    /// Samples inside a half-open window of real local time.
    pub fn between(&self, from: NaiveDateTime, to: NaiveDateTime) -> &[RingSample] {
        let start = self.samples.partition_point(|s| s.at < from);
        let end = self.samples.partition_point(|s| s.at < to);
        &self.samples[start..end]
    }

    /// The typical gap between samples, in seconds: the median difference, which is 4 for the
    /// O2Ring and 1 for the one-second exporters.
    pub fn period_seconds(&self) -> i64 {
        if self.samples.len() < 2 {
            return 4;
        }
        let mut deltas: Vec<i64> = self
            .samples
            .windows(2)
            .map(|w| (w[1].at - w[0].at).num_seconds())
            .collect();
        deltas.sort_unstable();
        deltas[deltas.len() / 2].max(1)
    }

    /// Stretches inside a window where the ring recorded nothing for longer than twice the
    /// usual period.
    pub fn gaps(&self, from: NaiveDateTime, to: NaiveDateTime) -> Vec<Gap> {
        let period = self.period_seconds();
        let samples = self.between(from, to);
        let mut gaps = Vec::new();
        for pair in samples.windows(2) {
            let seconds = (pair[1].at - pair[0].at).num_seconds();
            if seconds > period * 2 {
                gaps.push(Gap {
                    from: pair[0].at,
                    to: pair[1].at,
                    seconds,
                });
            }
        }
        gaps
    }

    /// The samples grouped by the epoch minute they fall in, which is the unit the timeline
    /// and the mat are keyed by.
    pub fn by_epoch_minute(&self, tz: Tz) -> BTreeMap<i64, Vec<RingSample>> {
        let mut out: BTreeMap<i64, Vec<RingSample>> = BTreeMap::new();
        for sample in &self.samples {
            out.entry(epoch_minute(sample.at, tz))
                .or_default()
                .push(*sample);
        }
        out
    }
}

/// The epoch minute a local wall-clock reading falls in.
pub fn epoch_minute(at: NaiveDateTime, tz: Tz) -> i64 {
    local_timestamp(at, tz).div_euclid(60)
}

/// A local wall-clock reading as unix seconds. An hour that occurs twice takes the earlier
/// reading, an hour that does not occur takes the instant the clock jumped to.
pub fn local_timestamp(at: NaiveDateTime, tz: Tz) -> i64 {
    use chrono::offset::LocalResult;
    use chrono::TimeZone;
    match tz.from_local_datetime(&at) {
        LocalResult::Single(dt) => dt.timestamp(),
        LocalResult::Ambiguous(earlier, _) => earlier.timestamp(),
        LocalResult::None => {
            let utc: DateTime<Tz> = tz.from_utc_datetime(&at);
            utc.timestamp()
        }
    }
}

/// Parses one CSV export.
pub fn parse(bytes: &[u8]) -> Result<Vec<RingSample>, Error> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let Some(header) = lines.next() else {
        return Ok(Vec::new());
    };
    let columns: Vec<String> = split(header).iter().map(|c| c.to_lowercase()).collect();
    let find = |want: &[&str]| columns.iter().position(|c| want.iter().any(|w| c.contains(w)));
    let time_index = find(&["time", "zeit", "datum"]).unwrap_or(0);
    let Some(spo2_index) = find(&["spo2", "oxygen", "sauerstoff"]) else {
        return Ok(Vec::new()); // not an oximetry export
    };
    let pulse_index = columns
        .iter()
        .position(|c| c == "hr")
        .or_else(|| find(&["puls", "heart"]));
    let motion_index = find(&["bewegung", "motion"]);

    let mut samples = Vec::new();
    for line in lines {
        let fields = split(line);
        let Some(raw_time) = fields.get(time_index) else {
            continue;
        };
        let Some(at) = parse_time(raw_time) else {
            continue;
        };
        let number = |index: Option<usize>| -> Option<u16> {
            let field = fields.get(index?)?.trim();
            let value: f64 = field.replace(',', ".").parse().ok()?;
            Some((value + 0.5) as u16)
        };
        samples.push(RingSample {
            at,
            spo2: number(Some(spo2_index)),
            pulse: number(pulse_index),
            motion: motion_index
                .and_then(|i| fields.get(i))
                .and_then(|f| f.trim().parse::<i32>().ok()),
        });
    }
    samples.sort_by_key(|s| s.at);
    Ok(samples)
}

/// Fields of one line, with the separator the line has most of.
fn split(line: &str) -> Vec<&str> {
    let tabs = line.matches('\t').count();
    let semis = line.matches(';').count();
    let commas = line.matches(',').count();
    let separator = if tabs > 0 && tabs >= semis && tabs >= commas {
        '\t'
    } else if semis > commas {
        ';'
    } else {
        ','
    };
    line.split(separator).map(str::trim).collect()
}

/// The stamp formats seen in these exports, in the order `spo2.py` tries them.
fn parse_time(text: &str) -> Option<NaiveDateTime> {
    const FORMATS: [&str; 5] = [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
        "%d.%m.%Y %H:%M:%S",
        "%H:%M:%S %d/%m/%Y",
        "%m/%d/%Y %H:%M:%S",
    ];
    let text = text.trim();
    let head: String = text.chars().take(19).collect();
    for format in FORMATS {
        if let Ok(stamp) = NaiveDateTime::parse_from_str(&head, format) {
            return Some(stamp);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdata;

    #[test]
    fn reads_the_german_header_and_double_dashes() {
        let csv = testdata::ring_csv(&[
            ("22:10:00 02/01/2001", Some(98), Some(64), 0),
            ("22:10:04 02/01/2001", None, None, 17),
            ("22:10:08 02/01/2001", Some(94), Some(66), 3),
        ]);
        let samples = parse(&csv).unwrap();
        assert_eq!(samples.len(), 3);
        assert_eq!(samples[0].spo2, Some(98));
        assert_eq!(samples[0].pulse, Some(64));
        assert_eq!(samples[1].spo2, None);
        assert_eq!(samples[1].pulse, None);
        // A row without a reading still carries its movement score.
        assert_eq!(samples[1].motion, Some(17));
        assert_eq!(
            samples[0].at.format("%Y-%m-%d %H:%M:%S").to_string(),
            "2001-01-02 22:10:00"
        );
    }

    #[test]
    fn reads_the_english_header() {
        let csv = b"\xef\xbb\xbfTime,Oxygen Level,Pulse Rate,Motion\n2001-01-02 22:10:00,98,64,0\n";
        let samples = parse(csv).unwrap();
        assert_eq!(samples.len(), 1);
        assert_eq!(samples[0].spo2, Some(98));
        assert_eq!(samples[0].motion, Some(0));
    }

    #[test]
    fn overlapping_files_are_deduplicated() {
        let dir = testdata::TempDir::new("ring");
        dir.write(
            "a.csv",
            testdata::ring_csv(&[
                ("00:00:00 02/01/2001", Some(96), Some(60), 0),
                ("00:00:04 02/01/2001", Some(95), Some(61), 0),
            ]),
        );
        dir.write(
            "b.csv",
            testdata::ring_csv(&[
                ("00:00:04 02/01/2001", Some(90), Some(70), 9),
                ("00:00:08 02/01/2001", Some(94), Some(62), 1),
            ]),
        );
        let data = RingData::load(&[dir.path().to_path_buf()]).unwrap();
        assert_eq!(data.samples.len(), 3);
        assert_eq!(data.duplicates, 1);
        // The first file wins the shared timestamp.
        assert_eq!(data.samples[1].spo2, Some(95));
        assert_eq!(data.files.len(), 2);
    }

    #[test]
    fn finds_gaps_and_the_period() {
        let csv = testdata::ring_csv(&[
            ("00:00:00 02/01/2001", Some(96), Some(60), 0),
            ("00:00:04 02/01/2001", Some(96), Some(60), 0),
            ("00:01:00 02/01/2001", Some(96), Some(60), 0),
            ("00:01:04 02/01/2001", Some(96), Some(60), 0),
        ]);
        let dir = testdata::TempDir::new("gaps");
        let path = dir.write("ring.csv", csv);
        let data = RingData::load(&[path]).unwrap();
        assert_eq!(data.period_seconds(), 4);
        let from = "2001-01-02T00:00:00".parse::<NaiveDateTime>().unwrap();
        let to = "2001-01-02T01:00:00".parse::<NaiveDateTime>().unwrap();
        let gaps = data.gaps(from, to);
        assert_eq!(gaps.len(), 1);
        assert_eq!(gaps[0].seconds, 56);
    }
}
