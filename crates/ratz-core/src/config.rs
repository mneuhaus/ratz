//! Where the data lives. The repository holds no paths to real data: every source is named
//! in a configuration file outside it.
//!
//! Default location: `~/Library/Application Support/Ratz/config.toml`.
//! `RATZ_HOME` moves the whole configuration directory, `RATZ_CONFIG` points at a
//! single config file (its directory is then the configuration directory).
//!
//! ```toml
//! # every key is optional; a missing source is simply reported as absent
//! cpap_card = "/path/to/the/sd-card/mirror"   # holds config.pscfg and <serial>/<day>/...
//! ring_csv  = ["/path/to/O2Ring/exports", "/another/folder/or/file.csv"]
//! mat_json  = "/path/to/withings_api"         # one JSON per night, named by wake date
//! ```

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::Error;

/// The resolved configuration: absolute paths to the three sources.
#[derive(Debug, Clone, Default)]
pub struct Config {
    /// Root of the SD card mirror: the folder holding `config.pscfg` and `statistic.psstat`.
    pub cpap_card: Option<PathBuf>,
    /// Folders and single files holding O2Ring CSV exports. Subfolders are not searched.
    pub ring_csv: Vec<PathBuf>,
    /// Folder holding one Withings sleep JSON per night.
    pub mat_json: Option<PathBuf>,
    /// The configuration directory the files were read from.
    pub home: PathBuf,
    /// The config file that was read, if one existed.
    pub source: Option<PathBuf>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    cpap_card: Option<String>,
    #[serde(default)]
    ring_csv: Vec<String>,
    mat_json: Option<String>,
}

/// The configuration directory: `$RATZ_HOME`, else the directory of
/// `$RATZ_CONFIG`, else `~/Library/Application Support/Ratz`.
pub fn home_dir() -> PathBuf {
    if let Some(home) = std::env::var_os("RATZ_HOME") {
        return PathBuf::from(home);
    }
    if let Some(file) = std::env::var_os("RATZ_CONFIG")
        && let Some(parent) = Path::new(&file).parent()
    {
        return parent.to_path_buf();
    }
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Ratz")
}

/// The config file that `load()` reads.
pub fn config_path() -> PathBuf {
    if let Some(file) = std::env::var_os("RATZ_CONFIG") {
        return PathBuf::from(file);
    }
    home_dir().join("config.toml")
}

impl Config {
    /// Reads the configuration. A missing file is not an error: every source is then absent.
    pub fn load() -> Result<Self, Error> {
        let path = config_path();
        let home = home_dir();
        if !path.exists() {
            return Ok(Config {
                home,
                ..Config::default()
            });
        }
        let text = std::fs::read_to_string(&path).map_err(|e| Error::io(&path, e))?;
        let raw: RawConfig = toml::from_str(&text).map_err(|e| Error::Config {
            path: path.clone(),
            message: e.to_string(),
        })?;
        Ok(Config {
            cpap_card: raw.cpap_card.map(expand),
            ring_csv: raw.ring_csv.into_iter().map(expand).collect(),
            mat_json: raw.mat_json.map(expand),
            home,
            source: Some(path),
        })
    }

    /// The per-night CPAP clock anchors file that goes with this configuration.
    pub fn clock_path(&self) -> PathBuf {
        self.home.join("clock.toml")
    }
}

/// Expands a leading `~` so a config file may be written with it.
fn expand(value: String) -> PathBuf {
    if let Some(rest) = value.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_a_leading_tilde() {
        let expanded = expand("~/somewhere".to_string());
        assert!(expanded.is_absolute());
        assert!(expanded.ends_with("somewhere"));
        assert_eq!(expand("/absolute".to_string()), PathBuf::from("/absolute"));
    }
}
