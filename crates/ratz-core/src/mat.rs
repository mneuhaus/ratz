//! Reader for the Withings Sleep Analyzer nights.
//!
//! One JSON per night, named after the wake-up date, written by the owner's `withings_holen.py`:
//! `{"summary": {...}, "segments": [...]}`. A segment carries a stage and per-minute series
//! keyed by unix seconds. The cloud is never contacted from here; only the files are read.
//!
//! Mat stages are the device's estimate from movement, heart rate and breathing, not a scored
//! polysomnogram.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use crate::Error;

/// The sleep stages the mat reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Awake,
    Light,
    Deep,
    Rem,
    /// A state the mat wrote that is none of the four above.
    Unknown,
}

impl Stage {
    /// The mat's numeric state.
    pub fn from_state(state: i64) -> Stage {
        match state {
            0 => Stage::Awake,
            1 => Stage::Light,
            2 => Stage::Deep,
            3 => Stage::Rem,
            _ => Stage::Unknown,
        }
    }

    /// The single letter the timeline prints: `W`, `L`, `T`, `R`, `?`.
    pub fn letter(&self) -> char {
        match self {
            Stage::Awake => 'W',
            Stage::Light => 'L',
            Stage::Deep => 'T',
            Stage::Rem => 'R',
            Stage::Unknown => '?',
        }
    }
}

/// One stage segment of a night.
#[derive(Debug, Clone)]
pub struct Segment {
    /// Unix seconds, real time.
    pub start: i64,
    /// Unix seconds, real time.
    pub end: i64,
    pub stage: Stage,
    /// Heart rate per minute, keyed by unix seconds.
    pub heart_rate: BTreeMap<i64, f64>,
    /// Breathing rate per minute.
    pub breathing_rate: BTreeMap<i64, f64>,
    /// Snoring per minute.
    pub snoring: BTreeMap<i64, f64>,
    /// Heart rate variability, standard deviation of normal beats.
    pub sdnn: BTreeMap<i64, f64>,
    /// Heart rate variability, root mean square of successive differences.
    pub rmssd: BTreeMap<i64, f64>,
    /// Movement score per minute.
    pub movement: BTreeMap<i64, f64>,
}

/// One mat night.
#[derive(Debug, Clone)]
pub struct MatNight {
    /// Wake-up date, the name the file carries.
    pub date: String,
    /// Unix seconds, real time.
    pub start: i64,
    /// Unix seconds, real time.
    pub end: i64,
    /// The whole `summary.data` block, as the cloud sent it.
    pub summary: BTreeMap<String, Value>,
    pub segments: Vec<Segment>,
    pub path: PathBuf,
}

impl MatNight {
    /// Minutes spent in each stage, from the segment lengths.
    pub fn minutes_per_stage(&self) -> BTreeMap<Stage, f64> {
        let mut out: BTreeMap<Stage, f64> = BTreeMap::new();
        for segment in &self.segments {
            *out.entry(segment.stage).or_default() +=
                (segment.end - segment.start) as f64 / 60.0;
        }
        out
    }

    /// A numeric field of `summary.data`.
    pub fn summary_number(&self, key: &str) -> Option<f64> {
        self.summary.get(key).and_then(|v| v.as_f64())
    }

    /// `summary.data.night_events`, which the cloud sends as a JSON string.
    pub fn night_events(&self) -> BTreeMap<String, Vec<i64>> {
        let mut out = BTreeMap::new();
        let Some(text) = self.summary.get("night_events").and_then(|v| v.as_str()) else {
            return out;
        };
        let Ok(parsed) = serde_json::from_str::<Value>(text) else {
            return out;
        };
        for (key, value) in parsed.as_object().into_iter().flatten() {
            let times = value
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_i64()).collect())
                .unwrap_or_default();
            out.insert(key.clone(), times);
        }
        out
    }

    /// Whether this night's segments overlap a window of unix seconds.
    pub fn overlaps(&self, from: i64, to: i64) -> bool {
        self.start < to && self.end > from
    }
}

/// Every mat night that was found.
#[derive(Debug, Clone, Default)]
pub struct MatData {
    pub nights: Vec<MatNight>,
}

impl MatData {
    /// Reads every JSON in `dir`. A missing folder gives an empty set.
    pub fn load(dir: Option<&Path>) -> Result<Self, Error> {
        let Some(dir) = dir else {
            return Ok(MatData::default());
        };
        if !dir.is_dir() {
            return Ok(MatData::default());
        }
        let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
            .map_err(|e| Error::io(dir, e))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            })
            .collect();
        paths.sort();
        let mut nights = Vec::new();
        for path in paths {
            let text = std::fs::read_to_string(&path).map_err(|e| Error::io(&path, e))?;
            match parse(&text, &path) {
                Ok(night) => nights.push(night),
                Err(_) => continue, // a file that is not a mat night is skipped
            }
        }
        nights.sort_by_key(|n| n.start);
        Ok(MatData { nights })
    }

    /// Stage per epoch minute across every night, as the timeline reads it.
    pub fn stage_by_minute(&self) -> BTreeMap<i64, Stage> {
        let mut out = BTreeMap::new();
        for night in &self.nights {
            for segment in &night.segments {
                for minute in segment.start.div_euclid(60)..segment.end.div_euclid(60) {
                    out.insert(minute, segment.stage);
                }
            }
        }
        out
    }

    /// Heart rate per epoch minute across every night.
    pub fn pulse_by_minute(&self) -> BTreeMap<i64, f64> {
        let mut out = BTreeMap::new();
        for night in &self.nights {
            for segment in &night.segments {
                for (seconds, bpm) in &segment.heart_rate {
                    out.insert(seconds.div_euclid(60), *bpm);
                }
            }
        }
        out
    }

    /// The night whose segments overlap a window most.
    pub fn best_overlap(&self, from: i64, to: i64) -> Option<&MatNight> {
        self.nights
            .iter()
            .filter(|n| n.overlaps(from, to))
            .max_by_key(|n| n.end.min(to) - n.start.max(from))
    }
}

fn series(value: &Value, key: &str) -> BTreeMap<i64, f64> {
    let mut out = BTreeMap::new();
    for (stamp, measurement) in value[key].as_object().into_iter().flatten() {
        if let (Ok(seconds), Some(number)) = (stamp.parse::<i64>(), measurement.as_f64()) {
            out.insert(seconds, number);
        }
    }
    out
}

/// Parses one mat night.
pub fn parse(text: &str, path: &Path) -> Result<MatNight, Error> {
    let json: Value = serde_json::from_str(text)
        .map_err(|e| Error::Format(format!("mat night is not valid JSON: {e}")))?;
    let summary = &json["summary"];
    if !summary.is_object() {
        return Err(Error::Format("mat night has no summary".into()));
    }
    let mut segments = Vec::new();
    for raw in json["segments"].as_array().into_iter().flatten() {
        let (Some(start), Some(end)) = (raw["startdate"].as_i64(), raw["enddate"].as_i64()) else {
            continue;
        };
        segments.push(Segment {
            start,
            end,
            stage: Stage::from_state(raw["state"].as_i64().unwrap_or(-1)),
            heart_rate: series(raw, "hr"),
            breathing_rate: series(raw, "rr"),
            snoring: series(raw, "snoring"),
            sdnn: series(raw, "sdnn_1"),
            rmssd: series(raw, "rmssd"),
            movement: series(raw, "mvt_score"),
        });
    }
    segments.sort_by_key(|s| s.start);
    let mut data = BTreeMap::new();
    for (key, value) in summary["data"].as_object().into_iter().flatten() {
        data.insert(key.clone(), value.clone());
    }
    Ok(MatNight {
        date: summary["date"].as_str().unwrap_or_default().to_string(),
        start: summary["startdate"]
            .as_i64()
            .or_else(|| segments.first().map(|s| s.start))
            .unwrap_or(0),
        end: summary["enddate"]
            .as_i64()
            .or_else(|| segments.last().map(|s| s.end))
            .unwrap_or(0),
        summary: data,
        segments,
        path: path.to_path_buf(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdata;

    #[test]
    fn reads_segments_stages_and_series() {
        let json = testdata::mat_json(
            "2001-01-03",
            &[
                (978_480_000, 978_480_600, 0),
                (978_480_600, 978_482_400, 1),
                (978_482_400, 978_483_000, 3),
            ],
        );
        let night = parse(&json, Path::new("/tmp/x.json")).unwrap();
        assert_eq!(night.date, "2001-01-03");
        assert_eq!(night.segments.len(), 3);
        assert_eq!(night.segments[0].stage, Stage::Awake);
        assert_eq!(night.segments[2].stage, Stage::Rem);
        assert_eq!(night.segments[1].stage.letter(), 'L');
        assert!(!night.segments[1].heart_rate.is_empty());
        let minutes = night.minutes_per_stage();
        assert_eq!(minutes[&Stage::Awake], 10.0);
        assert_eq!(minutes[&Stage::Light], 30.0);
        assert_eq!(night.night_events().get("1"), Some(&vec![0]));
        assert!(night.overlaps(978_480_500, 978_480_700));
        assert!(!night.overlaps(978_000_000, 978_100_000));
    }

    #[test]
    fn maps_stages_onto_epoch_minutes() {
        let dir = testdata::TempDir::new("mat");
        dir.write(
            "2001-01-03.json",
            testdata::mat_json("2001-01-03", &[(978_480_000, 978_480_120, 2)]),
        );
        let data = MatData::load(Some(dir.path())).unwrap();
        assert_eq!(data.nights.len(), 1);
        let stages = data.stage_by_minute();
        assert_eq!(stages.len(), 2);
        assert_eq!(stages[&(978_480_000 / 60)], Stage::Deep);
        assert!(data.best_overlap(978_480_000, 978_480_060).is_some());
    }
}
