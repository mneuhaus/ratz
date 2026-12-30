//! Reader for the Löwenstein prisma signal files (`signal_<N>.wmedf`).
//!
//! Ported from OSCAR 2.2.0 (commit 60c553ba), GPL 3:
//!   * `oscar/SleepLib/loader_plugins/edfparser.cpp`: `EDFInfo::getStartDT()`,
//!     `EDFInfo::parseHeader()`, `EDFInfo::Parse()` (the signal header block).
//!   * `oscar/SleepLib/loader_plugins/prisma_loader.cpp`: `WMEDFInfo::ParseSignalData()`,
//!     `WMEDFInfo::Read8S()`, `WMEDFInfo::Read8U()`, `PrismaImport::AddWaveform()`.
//!
//! Credit: The OSCAR Team; SleepyHead, Mark Watkins.
//!
//! WMEDF is EDF with one addition: the signal header's 32-byte reserved field says whether a
//! channel's samples are one byte (`#1`) or two (`#2`), so a record can mix widths.

use chrono::{NaiveDate, NaiveDateTime};

use crate::Error;

/// Bytes of the fixed file header.
const HEADER_SIZE: usize = 256;
/// Bytes of each signal's share of the signal header block.
const SIGNAL_HEADER_SIZE: usize = 256;

/// One signal of a WMEDF file: its header fields plus the raw samples.
#[derive(Debug, Clone)]
pub struct Signal {
    /// Channel name as the device writes it, e.g. `Pressure`, `LeakFlowBreath`.
    pub label: String,
    /// Source of the data; the device writes `Transducer <name>`.
    pub transducer: String,
    /// Unit of the physical values, e.g. `hPa`, `l/min`.
    pub dimension: String,
    pub physical_minimum: f64,
    pub physical_maximum: f64,
    pub digital_minimum: i32,
    pub digital_maximum: i32,
    /// Samples per one-second record: the channel's native rate.
    pub samples_per_record: usize,
    /// Bytes per sample, from the reserved field: 1 for `#1`, 2 for `#2`.
    pub sample_bytes: usize,
    /// Raw samples, `samples_per_record * records` of them, in file order.
    pub raw: Vec<i16>,
}

impl Signal {
    /// Raw integer times this, plus [`Signal::offset`], is the physical value.
    pub fn gain(&self) -> f64 {
        let span = f64::from(self.digital_maximum - self.digital_minimum);
        if span == 0.0 {
            return 0.0;
        }
        (self.physical_maximum - self.physical_minimum) / span
    }

    /// The additive term of the EDF scaling.
    ///
    /// OSCAR's `EDFInfo::Parse()` sets the offset to 0 and keeps only the gain, which is right
    /// whenever `physical_minimum == gain * digital_minimum`. Every channel this device writes
    /// satisfies that, so both give identical values here; the full EDF term is kept so a
    /// channel with a shifted digital range would still read correctly.
    pub fn offset(&self) -> f64 {
        self.physical_minimum - self.gain() * f64::from(self.digital_minimum)
    }

    /// The physical values of the whole signal, in file order.
    pub fn physical(&self) -> Vec<f64> {
        let (gain, offset) = (self.gain(), self.offset());
        // Written as the reference scripts write it, so the floating point result is identical:
        // physical_minimum + span * (raw - digital_minimum) / digital_span.
        let digital_span = f64::from(self.digital_maximum - self.digital_minimum);
        let physical_span = self.physical_maximum - self.physical_minimum;
        if digital_span == 0.0 {
            return vec![offset; self.raw.len()];
        }
        let _ = gain;
        self.raw
            .iter()
            .map(|raw| {
                self.physical_minimum
                    + physical_span * (f64::from(*raw) - f64::from(self.digital_minimum))
                        / digital_span
            })
            .collect()
    }

    /// Samples per second, given the record duration of the file.
    pub fn rate_hz(&self, record_seconds: f64) -> f64 {
        if record_seconds == 0.0 {
            return 0.0;
        }
        self.samples_per_record as f64 / record_seconds
    }
}

/// The header of a WMEDF file, without the samples.
#[derive(Debug, Clone)]
pub struct WmedfHeader {
    /// Start of the recording as the device wall clock read it (device time, UTC+1).
    pub start_device: NaiveDateTime,
    /// Seconds per data record; the device writes 1.
    pub record_seconds: f64,
    /// Data records actually present, from the file size (the header's own count is not
    /// trusted, exactly as OSCAR and the reference scripts do).
    pub records: usize,
    /// Bytes of the whole header block.
    pub header_bytes: usize,
    /// Signal headers, in file order, without samples.
    pub signals: Vec<Signal>,
}

impl WmedfHeader {
    /// Length of the recording in seconds.
    pub fn duration_seconds(&self) -> f64 {
        self.records as f64 * self.record_seconds
    }
}

/// A parsed WMEDF file.
#[derive(Debug, Clone)]
pub struct Wmedf {
    pub header: WmedfHeader,
    /// Signals with their samples, in file order.
    pub signals: Vec<Signal>,
}

impl Wmedf {
    /// A signal by its device label.
    pub fn signal(&self, label: &str) -> Option<&Signal> {
        self.signals.iter().find(|s| s.label == label)
    }
}

/// Reads only the header of a signal file: start time and record count, without decoding the
/// samples. This is what the night rule needs, and it is what makes listing fast.
///
/// Ported from `sig_header()` in the owner's `report.py`, which is itself the header half of
/// OSCAR's `EDFInfo::Parse()`.
pub fn read_header(data: &[u8]) -> Result<WmedfHeader, Error> {
    if data.len() <= HEADER_SIZE {
        return Err(Error::Format("WMEDF file is shorter than its header".into()));
    }
    let start_device = parse_start(text(&data[168..184])?.as_str())?;
    let header_bytes = parse_long(text(&data[184..192])?.as_str(), "header byte count")? as usize;
    let record_seconds = parse_double(text(&data[244..252])?.as_str(), "record duration")?;
    let num_signals = parse_long(text(&data[252..256])?.as_str(), "number of signals")?;
    if !(1..=256).contains(&num_signals) {
        return Err(Error::Format(format!(
            "WMEDF file claims {num_signals} signals"
        )));
    }
    let num_signals = num_signals as usize;
    let block_end = HEADER_SIZE + num_signals * SIGNAL_HEADER_SIZE;
    if data.len() < block_end {
        return Err(Error::Format("WMEDF signal header block is cut off".into()));
    }
    let block = &data[HEADER_SIZE..block_end];

    // The signal header is column major: every signal's label, then every transducer, and so on.
    let mut cursor = 0usize;
    let field = |width: usize, count: usize, cursor: &mut usize| -> Result<Vec<String>, Error> {
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            out.push(text(&block[*cursor + i * width..*cursor + (i + 1) * width])?);
        }
        *cursor += width * count;
        Ok(out)
    };
    let labels = field(16, num_signals, &mut cursor)?;
    let transducers = field(80, num_signals, &mut cursor)?;
    let dimensions = field(8, num_signals, &mut cursor)?;
    let physical_minima = field(8, num_signals, &mut cursor)?;
    let physical_maxima = field(8, num_signals, &mut cursor)?;
    let digital_minima = field(8, num_signals, &mut cursor)?;
    let digital_maxima = field(8, num_signals, &mut cursor)?;
    let _prefiltering = field(80, num_signals, &mut cursor)?;
    let sample_counts = field(8, num_signals, &mut cursor)?;
    let reserved = field(32, num_signals, &mut cursor)?;

    let mut signals = Vec::with_capacity(num_signals);
    for i in 0..num_signals {
        let samples_per_record = parse_long(&sample_counts[i], "sample count")?;
        if samples_per_record < 0 {
            return Err(Error::Format(format!(
                "signal {} has a negative sample count",
                labels[i]
            )));
        }
        signals.push(Signal {
            label: labels[i].clone(),
            transducer: transducers[i].clone(),
            dimension: dimensions[i].clone(),
            physical_minimum: parse_double(&physical_minima[i], "physical minimum")?,
            physical_maximum: parse_double(&physical_maxima[i], "physical maximum")?,
            digital_minimum: parse_long(&digital_minima[i], "digital minimum")? as i32,
            digital_maximum: parse_long(&digital_maxima[i], "digital maximum")? as i32,
            samples_per_record: samples_per_record as usize,
            // Signals with neither marker are allocated but never read, as in OSCAR.
            sample_bytes: match reserved[i].as_str() {
                "#1" => 1,
                "#2" => 2,
                _ => 0,
            },
            raw: Vec::new(),
        });
    }

    let record_bytes: usize = signals
        .iter()
        .map(|s| s.sample_bytes * s.samples_per_record)
        .sum();
    if record_bytes == 0 {
        return Err(Error::Format(
            "WMEDF file has no 8- or 16-bit signals".into(),
        ));
    }
    let records = data.len().saturating_sub(header_bytes) / record_bytes;

    Ok(WmedfHeader {
        start_device,
        record_seconds,
        records,
        header_bytes,
        signals,
    })
}

/// Reads a whole signal file. `wanted` limits which labels keep their samples; pass an empty
/// slice for all of them.
pub fn read(data: &[u8], wanted: &[&str]) -> Result<Wmedf, Error> {
    let header = read_header(data)?;
    let record_bytes: usize = header
        .signals
        .iter()
        .map(|s| s.sample_bytes * s.samples_per_record)
        .sum();
    let body_end = header.header_bytes + header.records * record_bytes;
    if data.len() < body_end {
        return Err(Error::Format("WMEDF sample data is cut off".into()));
    }
    let body = &data[header.header_bytes..body_end];

    // Offset of each signal inside one record, and whether its samples are kept.
    let mut offsets = Vec::with_capacity(header.signals.len());
    let mut at = 0usize;
    for signal in &header.signals {
        offsets.push(at);
        at += signal.sample_bytes * signal.samples_per_record;
    }

    let mut signals = header.signals.clone();
    for (index, signal) in signals.iter_mut().enumerate() {
        let keep = wanted.is_empty() || wanted.contains(&signal.label.as_str());
        if !keep || signal.sample_bytes == 0 {
            continue;
        }
        signal.raw.reserve(signal.samples_per_record * header.records);
        let signed_bytes = signal.digital_minimum < 0;
        for record in 0..header.records {
            let base = record * record_bytes + offsets[index];
            for j in 0..signal.samples_per_record {
                let value = match signal.sample_bytes {
                    1 => {
                        // An 8-bit channel is signed when its digital minimum is negative.
                        let byte = body[base + j];
                        if signed_bytes {
                            i16::from(byte as i8)
                        } else {
                            i16::from(byte)
                        }
                    }
                    _ => i16::from_le_bytes([body[base + 2 * j], body[base + 2 * j + 1]]),
                };
                signal.raw.push(value);
            }
        }
    }

    Ok(Wmedf { header, signals })
}

/// `dd.MM.yyHH.mm.ss`, as the device writes it. A two-digit year is read as 19yy and then
/// moved a century forward, exactly as `EDFInfo::parseHeader()` does.
fn parse_start(field: &str) -> Result<NaiveDateTime, Error> {
    let cleaned: String = field.chars().filter(|c| !c.is_whitespace()).collect();
    if cleaned.len() < 16 {
        return Err(Error::Format(format!(
            "WMEDF start stamp {field:?} is too short"
        )));
    }
    let date = NaiveDate::parse_from_str(&cleaned[..8], "%d.%m.%y")
        .map_err(|e| Error::Format(format!("WMEDF start date {field:?}: {e}")))?;
    let time = chrono::NaiveTime::parse_from_str(&cleaned[8..16], "%H.%M.%S")
        .map_err(|e| Error::Format(format!("WMEDF start time {field:?}: {e}")))?;
    Ok(date.and_time(time))
}

fn text(bytes: &[u8]) -> Result<String, Error> {
    Ok(String::from_utf8_lossy(bytes).trim().to_string())
}

fn parse_long(field: &str, what: &str) -> Result<i64, Error> {
    field
        .trim()
        .parse::<i64>()
        .map_err(|_| Error::Format(format!("WMEDF {what} {field:?} is not a number")))
}

fn parse_double(field: &str, what: &str) -> Result<f64, Error> {
    field
        .trim()
        .parse::<f64>()
        .map_err(|_| Error::Format(format!("WMEDF {what} {field:?} is not a number")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdata;

    #[test]
    fn reads_a_synthetic_file() {
        let file = testdata::wmedf(
            "02.01.0122.03.04",
            3,
            &[
                testdata::SignalSpec::byte("Pressure", "hPa", 0.0, 25.5, 0, 255, 2),
                testdata::SignalSpec::byte("LeakFlowBreath", "l/min", 0.0, 255.0, 0, 255, 1),
                testdata::SignalSpec::word("RespFlow", "l/min", -32768.0, 32767.0, -32768, 32767, 5),
            ],
            &[
                vec![100, 120],
                vec![7],
                vec![-10, -5, 0, 5, 10],
                vec![130, 130],
                vec![8],
                vec![1, 2, 3, 4, 5],
                vec![255, 0],
                vec![9],
                vec![0, 0, 0, 0, 0],
            ],
        );
        let wmedf = read(&file, &[]).unwrap();
        assert_eq!(wmedf.header.records, 3);
        assert_eq!(wmedf.header.record_seconds, 1.0);
        assert_eq!(
            wmedf.header.start_device.format("%Y-%m-%d %H:%M:%S").to_string(),
            "2001-01-02 22:03:04"
        );
        let pressure = wmedf.signal("Pressure").unwrap();
        assert_eq!(pressure.samples_per_record, 2);
        assert_eq!(pressure.sample_bytes, 1);
        let physical = pressure.physical();
        assert_eq!(physical.len(), 6);
        assert!((physical[0] - 10.0).abs() < 1e-9);
        assert!((physical[1] - 12.0).abs() < 1e-9);
        assert!((physical[4] - 25.5).abs() < 1e-9);
        let flow = wmedf.signal("RespFlow").unwrap();
        assert_eq!(flow.sample_bytes, 2);
        assert_eq!(flow.raw[0], -10);
        assert_eq!(flow.rate_hz(1.0), 5.0);
    }

    #[test]
    fn signed_eight_bit_channels_wrap_below_zero() {
        let file = testdata::wmedf(
            "02.01.0122.03.04",
            1,
            &[testdata::SignalSpec::byte(
                "Signed", "-", -128.0, 127.0, -128, 127, 2,
            )],
            &[vec![-1, -128]],
        );
        let wmedf = read(&file, &[]).unwrap();
        assert_eq!(wmedf.signal("Signed").unwrap().raw, vec![-1, -128]);
    }

    #[test]
    fn wanted_labels_skip_the_rest() {
        let file = testdata::wmedf(
            "02.01.0122.03.04",
            1,
            &[
                testdata::SignalSpec::byte("Pressure", "hPa", 0.0, 25.5, 0, 255, 1),
                testdata::SignalSpec::byte("Other", "-", 0.0, 255.0, 0, 255, 1),
            ],
            &[vec![100], vec![200]],
        );
        let wmedf = read(&file, &["Pressure"]).unwrap();
        assert_eq!(wmedf.signal("Pressure").unwrap().raw.len(), 1);
        assert!(wmedf.signal("Other").unwrap().raw.is_empty());
    }

    #[test]
    fn a_truncated_file_is_an_error() {
        assert!(read(&[0u8; 10], &[]).is_err());
    }
}
