//! The SD card of a Löwenstein prisma SMART: what is on it and where.
//!
//! The folder that holds the recordings is named after the device serial number, so it is
//! discovered rather than configured: `config.pscfg` carries the serial as hexadecimal text,
//! and the folder name is that value as a ten-digit decimal.
//!
//! Ported from OSCAR 2.2.0 (commit 60c553ba), GPL 3:
//! `oscar/SleepLib/loader_plugins/prisma_loader.cpp`: `PrismaLoader::Detect()`,
//! `PrismaLoader::PeekInfoFromConfig()`, `PrismaLoader::Open()` (the serial-to-folder step),
//! `PrismaLoader::ScanFiles()`, `PrismaLoader::ImportDataDir()`.
//! Credit: The OSCAR Team; SleepyHead, Mark Watkins.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::Error;

/// Name of the prisma SMART configuration file at the root of the card.
pub const CONFIG_FILE: &str = "config.pscfg";
/// Name of the device's own daily statistics file at the root of the card.
pub const STATISTICS_FILE: &str = "statistic.psstat";

/// What `config.pscfg` says about the device. The serial number itself is deliberately not
/// kept: only the folder name derived from it, which is what the reader needs.
#[derive(Debug, Clone)]
pub struct DeviceInfo {
    /// The device id, e.g. `0x92` for a prisma SMART.
    pub device_id: String,
    /// The model name OSCAR's tested-models table gives for that id.
    pub model: String,
    /// Hardware version.
    pub hardware_version: String,
    /// Firmware version.
    pub firmware_version: String,
    /// The recordings folder, ten decimal digits derived from the serial number.
    pub data_folder: String,
    /// The device-wide settings block (`cfg`), by parameter id.
    pub settings: BTreeMap<i32, i64>,
}

impl DeviceInfo {
    /// The device-wide settings as named fields, read with the same parameter table as a
    /// session's own settings (`config.pscfg`'s `cfg` block uses the same ids).
    pub fn named_settings(&self) -> crate::prisma_events::SessionSettings {
        crate::prisma_events::settings_from_parameters(
            &self
                .settings
                .iter()
                .map(|(id, value)| (*id, *value as i32))
                .collect(),
        )
    }
}

/// OSCAR's table of models it has been tested against (`s_PrismaTestedModels`).
pub fn model_name(device_id: &str) -> &'static str {
    match device_id {
        "0x92" => "Prisma Smart",
        "0x91" => "Prisma Soft",
        "10" => "prisma20A",
        "13" => "prismaCR",
        "22" => "prisma25S",
        "23" => "prisma25ST",
        _ => "Unknown Model",
    }
}

/// One session on the card: the pair of files the device writes per mask-on period.
#[derive(Debug, Clone)]
pub struct SessionFiles {
    /// The device's session number, the `<N>` of `signal_<N>.wmedf`.
    pub id: u64,
    /// The day folder it sits in, `YYYYMMDD` as the device named it.
    pub day: String,
    /// The signal file, when the card has one.
    pub signal: Option<PathBuf>,
    /// The event file, when the card has one.
    pub event: Option<PathBuf>,
}

/// A card that has been found and read.
#[derive(Debug, Clone)]
pub struct Card {
    /// Root of the card mirror.
    pub root: PathBuf,
    pub device: DeviceInfo,
}

impl Card {
    /// Whether a folder looks like a prisma SMART card.
    pub fn detect(path: &Path) -> bool {
        path.join(CONFIG_FILE).is_file()
    }

    /// Opens the card at `path`, or one of its immediate subfolders when the mirror sits one
    /// level down (OSCAR's `findCardPath()`).
    pub fn open(path: &Path) -> Result<Card, Error> {
        let root = find_card_path(path);
        let config = root.join(CONFIG_FILE);
        let text = std::fs::read_to_string(&config).map_err(|e| Error::io(&config, e))?;
        let json: Value = serde_json::from_str(&text)
            .map_err(|e| Error::Format(format!("{CONFIG_FILE} is not valid JSON: {e}")))?;
        let device_id = json["devid"].as_str().unwrap_or_default().to_string();
        let serial = json["dev"]["sn"]
            .as_str()
            .ok_or_else(|| Error::Format(format!("{CONFIG_FILE} has no dev.sn")))?;
        // OSCAR reads the serial with `sscanf("%x")` and prints it with `%010d`.
        let numeric = scan_hex(serial)
            .ok_or_else(|| Error::Format(format!("{CONFIG_FILE} dev.sn is not hexadecimal")))?;
        let mut settings = BTreeMap::new();
        if let Some(cfg) = json["cfg"].as_object() {
            for (key, value) in cfg {
                if let (Ok(id), Some(number)) = (key.parse::<i32>(), value.as_i64()) {
                    settings.insert(id, number);
                }
            }
        }
        Ok(Card {
            device: DeviceInfo {
                model: model_name(&device_id).to_string(),
                device_id,
                hardware_version: json["dev"]["hwversion"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                firmware_version: json["dev"]["fwversion"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                data_folder: format!("{numeric:010}"),
                settings,
            },
            root,
        })
    }

    /// The folder holding the day folders.
    pub fn data_dir(&self) -> PathBuf {
        self.root.join(&self.device.data_folder)
    }

    /// The day folders on the card, in name order. The device names them `YYYYMMDD` in its
    /// own time; the reference scripts select them with the glob `2*`.
    pub fn day_folders(&self) -> Result<Vec<String>, Error> {
        let dir = self.data_dir();
        let mut days = Vec::new();
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(days),
            Err(e) => return Err(Error::io(&dir, e)),
        };
        for entry in entries {
            let entry = entry.map_err(|e| Error::io(&dir, e))?;
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('2') && name.len() == 8 && name.chars().all(|c| c.is_ascii_digit())
            {
                days.push(name);
            }
        }
        days.sort();
        Ok(days)
    }

    /// The sessions of one day folder, in path order.
    ///
    /// The device puts them in a numbered subfolder (`0002`); OSCAR also reads files lying
    /// directly in the day folder when there is no subfolder, and so does this.
    pub fn sessions_of(&self, day: &str) -> Result<Vec<SessionFiles>, Error> {
        let day_dir = self.data_dir().join(day);
        let mut folders: Vec<PathBuf> = Vec::new();
        let entries = match std::fs::read_dir(&day_dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(Error::io(&day_dir, e)),
        };
        for entry in entries {
            let entry = entry.map_err(|e| Error::io(&day_dir, e))?;
            if entry.path().is_dir() {
                folders.push(entry.path());
            }
        }
        folders.sort();
        if folders.is_empty() {
            folders.push(day_dir.clone());
        }

        let mut sessions: BTreeMap<u64, SessionFiles> = BTreeMap::new();
        for folder in folders {
            let entries = match std::fs::read_dir(&folder) {
                Ok(entries) => entries,
                Err(_) => continue,
            };
            let mut names: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            names.sort();
            for path in names {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                let (prefix, suffix) = if name.starts_with("event_") && name.ends_with(".xml") {
                    ("event_", ".xml")
                } else if name.starts_with("signal_") && name.ends_with(".wmedf") {
                    ("signal_", ".wmedf")
                } else {
                    continue;
                };
                let Ok(id) = name[prefix.len()..name.len() - suffix.len()].parse::<u64>() else {
                    continue;
                };
                let entry = sessions.entry(id).or_insert_with(|| SessionFiles {
                    id,
                    day: day.to_string(),
                    signal: None,
                    event: None,
                });
                if prefix == "event_" {
                    entry.event = Some(path);
                } else {
                    entry.signal = Some(path);
                }
            }
        }
        Ok(sessions.into_values().collect())
    }

    /// Path of the device's own daily statistics file.
    pub fn statistics_path(&self) -> PathBuf {
        self.root.join(STATISTICS_FILE)
    }
}

/// C's `sscanf("%x")`: leading space, an optional `0x` prefix, then as many hexadecimal digits
/// as there are, and whatever follows is ignored. The device writes its serial with the prefix.
fn scan_hex(text: &str) -> Option<i64> {
    let text = text.trim_start();
    let digits = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"));
    // A bare "0" followed by something that is not a hex digit still reads as 0.
    let (digits, zero_prefix) = match digits {
        Some(rest) => (rest, true),
        None => (text, false),
    };
    let length = digits
        .find(|c: char| !c.is_ascii_hexdigit())
        .unwrap_or(digits.len());
    if length == 0 {
        return if zero_prefix { Some(0) } else { None };
    }
    i64::from_str_radix(&digits[..length], 16).ok()
}

/// `path` itself when it holds the config file, else the first immediate subfolder that does.
fn find_card_path(path: &Path) -> PathBuf {
    if Card::detect(path) {
        return path.to_path_buf();
    }
    let mut subdirs: Vec<PathBuf> = std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    subdirs.sort();
    for sub in subdirs {
        if Card::detect(&sub) {
            return sub;
        }
    }
    path.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdata::TempDir;

    fn card_dir() -> TempDir {
        let dir = TempDir::new("card");
        dir.write(
            CONFIG_FILE,
            r#"{"version":"1.0.0","devid":"0x92","dev":{"sn":"1234abc","hwversion":"003",
               "fwversion":"1.2.3"},"cfg":{"6":2,"9":700,"10":900}}"#,
        );
        dir
    }

    #[test]
    fn derives_the_data_folder_from_the_serial() {
        let dir = card_dir();
        let card = Card::open(dir.path()).unwrap();
        // 0x1234abc = 19090108, printed with ten digits.
        assert_eq!(card.device.data_folder, "0019090108");
        assert_eq!(card.device.model, "Prisma Smart");
        assert_eq!(card.device.settings.get(&10), Some(&900));
        assert_eq!(card.device.named_settings().pressure_max, Some(9.0));
    }

    #[test]
    fn reads_a_serial_the_way_sscanf_does() {
        assert_eq!(scan_hex("1234abc"), Some(19_090_108));
        // The device writes the prefix, and a trailing suffix is ignored.
        assert_eq!(scan_hex("0x1234abc"), Some(19_090_108));
        assert_eq!(scan_hex(" 0X1234ABC-rev2"), Some(19_090_108));
        assert_eq!(scan_hex("12 34"), Some(0x12));
        assert_eq!(scan_hex("0"), Some(0));
        assert_eq!(scan_hex("zz"), None);
    }

    #[test]
    fn finds_a_card_one_level_down() {
        let outer = TempDir::new("outer");
        std::fs::create_dir_all(outer.path().join("backup")).unwrap();
        std::fs::write(
            outer.path().join("backup").join(CONFIG_FILE),
            r#"{"devid":"0x92","dev":{"sn":"1","hwversion":"","fwversion":""},"cfg":{}}"#,
        )
        .unwrap();
        let card = Card::open(outer.path()).unwrap();
        assert!(card.root.ends_with("backup"));
        assert_eq!(card.device.data_folder, "0000000001");
    }

    #[test]
    fn lists_day_folders_and_sessions() {
        let dir = card_dir();
        let base = "0019090108/20010102/0002";
        dir.write(&format!("{base}/signal_7.wmedf"), [0u8; 4]);
        dir.write(&format!("{base}/event_7.xml"), "<desc/>");
        dir.write(&format!("{base}/event_8.xml"), "<desc/>");
        dir.write("0019090108/log/notes.txt", "x");
        let card = Card::open(dir.path()).unwrap();
        assert_eq!(card.day_folders().unwrap(), vec!["20010102".to_string()]);
        let sessions = card.sessions_of("20010102").unwrap();
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0].id, 7);
        assert!(sessions[0].signal.is_some() && sessions[0].event.is_some());
        assert_eq!(sessions[1].id, 8);
        assert!(sessions[1].signal.is_none());
    }
}
