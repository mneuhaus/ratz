//! Builders for the small synthetic fixtures the unit tests run on.
//!
//! No real recording ever enters the repository, so every test input is built here from
//! made-up numbers: a hand-assembled WMEDF file, a prisma event XML, a ring CSV and a mat JSON.

#![cfg(test)]

use std::path::{Path, PathBuf};

/// One signal header of a synthetic WMEDF file.
pub struct SignalSpec {
    pub label: &'static str,
    pub dimension: &'static str,
    pub physical_minimum: f64,
    pub physical_maximum: f64,
    pub digital_minimum: i32,
    pub digital_maximum: i32,
    pub samples_per_record: usize,
    pub sample_bytes: usize,
}

impl SignalSpec {
    /// A one-byte-per-sample channel (`#1`).
    #[allow(clippy::too_many_arguments)]
    pub fn byte(
        label: &'static str,
        dimension: &'static str,
        physical_minimum: f64,
        physical_maximum: f64,
        digital_minimum: i32,
        digital_maximum: i32,
        samples_per_record: usize,
    ) -> Self {
        SignalSpec {
            label,
            dimension,
            physical_minimum,
            physical_maximum,
            digital_minimum,
            digital_maximum,
            samples_per_record,
            sample_bytes: 1,
        }
    }

    /// A two-byte-per-sample channel (`#2`).
    #[allow(clippy::too_many_arguments)]
    pub fn word(
        label: &'static str,
        dimension: &'static str,
        physical_minimum: f64,
        physical_maximum: f64,
        digital_minimum: i32,
        digital_maximum: i32,
        samples_per_record: usize,
    ) -> Self {
        SignalSpec {
            sample_bytes: 2,
            ..SignalSpec::byte(
                label,
                dimension,
                physical_minimum,
                physical_maximum,
                digital_minimum,
                digital_maximum,
                samples_per_record,
            )
        }
    }
}

fn pad(text: &str, width: usize) -> Vec<u8> {
    let mut out = text.as_bytes().to_vec();
    out.resize(width, b' ');
    out
}

/// Builds a WMEDF file. `samples` holds one vector per (record, signal) pair, record major.
pub fn wmedf(
    start: &str,
    records: usize,
    specs: &[SignalSpec],
    samples: &[Vec<i16>],
) -> Vec<u8> {
    assert_eq!(samples.len(), records * specs.len());
    let header_bytes = 256 + specs.len() * 256;
    let mut header = Vec::new();
    header.extend(pad("1", 8));
    header.extend(pad("Patient Name", 80));
    header.extend(pad("Recording", 80));
    header.extend(pad(start, 16));
    header.extend(pad(&header_bytes.to_string(), 8));
    header.extend(pad("#s", 44));
    header.extend(pad(&records.to_string(), 8));
    header.extend(pad("1", 8));
    header.extend(pad(&specs.len().to_string(), 4));
    assert_eq!(header.len(), 256);

    let mut column = |width: usize, values: Vec<String>| {
        for value in values {
            header.extend(pad(&value, width));
        }
    };
    column(16, specs.iter().map(|s| s.label.to_string()).collect());
    column(
        80,
        specs.iter().map(|s| format!("Transducer {}", s.label)).collect(),
    );
    column(8, specs.iter().map(|s| s.dimension.to_string()).collect());
    column(8, specs.iter().map(|s| format!("{}", s.physical_minimum)).collect());
    column(8, specs.iter().map(|s| format!("{}", s.physical_maximum)).collect());
    column(8, specs.iter().map(|s| s.digital_minimum.to_string()).collect());
    column(8, specs.iter().map(|s| s.digital_maximum.to_string()).collect());
    column(80, specs.iter().map(|_| "None".to_string()).collect());
    column(8, specs.iter().map(|s| s.samples_per_record.to_string()).collect());
    column(
        32,
        specs
            .iter()
            .map(|s| if s.sample_bytes == 1 { "#1" } else { "#2" }.to_string())
            .collect(),
    );
    assert_eq!(header.len(), header_bytes);

    let mut body = Vec::new();
    for (index, block) in samples.iter().enumerate() {
        let spec = &specs[index % specs.len()];
        assert_eq!(block.len(), spec.samples_per_record);
        for value in block {
            if spec.sample_bytes == 1 {
                body.push((*value as i32 & 0xff) as u8);
            } else {
                body.extend_from_slice(&value.to_le_bytes());
            }
        }
    }
    header.extend(body);
    header
}

/// One `RespEvent` row: id, end time in tenths of a second, duration in tenths, strength.
pub struct RespSpec(pub i32, pub i64, pub i64, pub i32);

/// Builds a prisma event XML with the attribute spacing the device really writes
/// (`RespEventID = "151"`, spaces around the equals sign). Every number is made up.
pub fn event_xml(parameters: &[(i32, i32)], events: &[RespSpec]) -> String {
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<desc>\n");
    for (id, value) in parameters {
        xml.push_str(&format!(
            "<DeviceEvent  DeviceEventID=\"0\" Time=\"0\" ParameterID=\"{id}\" NewValue=\"{value}\"/>\n"
        ));
    }
    for RespSpec(id, end, duration, strength) in events {
        xml.push_str(&format!(
            "<RespEvent RespEventID = \"{id}\" EndTime = \"{end}\" Duration = \"{duration}\" Pressure = \"800\" Strength = \"{strength}\"/>\n"
        ));
    }
    xml.push_str("</desc>\n");
    xml
}

/// Builds an O2Ring CSV with the German header and a UTF-8 byte order mark.
/// Rows are `(time "HH:MM:SS dd/MM/yyyy", spo2, pulse, motion)`; `None` writes `--`.
pub fn ring_csv(rows: &[(&str, Option<i32>, Option<i32>, i32)]) -> Vec<u8> {
    let mut text = String::from("\u{feff}Zeit,Sauerstoff Stufe,Pulsfrequenz,Bewegung\n");
    for (time, spo2, pulse, motion) in rows {
        let spo2 = spo2.map(|v| v.to_string()).unwrap_or_else(|| "--".into());
        let pulse = pulse.map(|v| v.to_string()).unwrap_or_else(|| "--".into());
        text.push_str(&format!("{time},{spo2},{pulse},{motion}\n"));
    }
    text.into_bytes()
}

/// Builds a Withings sleep JSON: `(start, end, state)` segments with per-minute heart rates.
pub fn mat_json(date: &str, segments: &[(i64, i64, i32)]) -> String {
    let mut parts = Vec::new();
    for (start, end, state) in segments {
        let mut hr = Vec::new();
        let mut minute = *start;
        while minute < *end {
            hr.push(format!("\"{minute}\": {}", 55 + (minute % 7)));
            minute += 60;
        }
        parts.push(format!(
            "{{\"startdate\": {start}, \"enddate\": {end}, \"state\": {state}, \"hr\": {{{}}}}}",
            hr.join(", ")
        ));
    }
    let start = segments.first().map(|s| s.0).unwrap_or(0);
    let end = segments.last().map(|s| s.1).unwrap_or(0);
    format!(
        "{{\"summary\": {{\"date\": \"{date}\", \"startdate\": {start}, \"enddate\": {end}, \
         \"data\": {{\"total_sleep_time\": 1, \"night_events\": \"{{\\\"1\\\":[0]}}\"}}}}, \
         \"segments\": [{}]}}",
        parts.join(", ")
    )
}

/// A throw-away directory under the system temp dir, removed when the guard is dropped.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> Self {
        // Tests run in parallel and the clock is too coarse to tell two of them apart, so the
        // name carries a counter as well; otherwise one test's cleanup wipes another's files.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("ratz-{tag}-{pid}-{unique}"));
        std::fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Writes a file inside the directory, creating parent folders.
    pub fn write(&self, relative: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
