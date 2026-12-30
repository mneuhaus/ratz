// Ratz, GPL-3.0-only. See LICENSE.
//! `state.toml`: the only file Ratz ever writes.
//!
//! It holds what the person switched on last time — the extra lanes and whether the details
//! section is open — and nothing else. It sits next to the configuration, in
//! `~/Library/Application Support/Ratz/state.toml`, and a missing or broken file simply means
//! the defaults. Nothing about anybody's nights is in it.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// A lane that is off by default and switched on under "Weitere Spuren".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extra {
    /// Breathing: the relative minute volume over the night, the flow waveform zoomed in.
    Flow,
    /// Pulse from the ring and from the mat.
    Pulse,
    /// The ring's movement score.
    Movement,
}

impl Extra {
    /// In the order the switches and the lanes appear.
    pub const ALL: [Extra; 3] = [Extra::Flow, Extra::Pulse, Extra::Movement];

    /// The name in `state.toml`, which never changes with the interface language.
    pub fn key(self) -> &'static str {
        match self {
            Extra::Flow => "flow",
            Extra::Pulse => "pulse",
            Extra::Movement => "movement",
        }
    }

    fn from_key(key: &str) -> Option<Extra> {
        Extra::ALL.into_iter().find(|extra| extra.key() == key)
    }

    /// What the switch is called.
    pub fn title(self) -> &'static str {
        match self {
            Extra::Flow => crate::tr!("Breathing", "Atemfluss"),
            Extra::Pulse => crate::tr!("Pulse", "Puls"),
            Extra::Movement => crate::tr!("Movement", "Bewegung"),
        }
    }
}

/// Which of the two views the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    /// One night on the shared time axis.
    Night,
    /// Every night on one date axis.
    Trend,
}

/// The file's own shape. Every field has a default, so an older or a hand-edited file still
/// opens.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    /// The keys of [`Extra`] that are switched on.
    extra_lanes: Vec<String>,
    /// Whether the details section under the chart is open.
    details_open: bool,
    /// Where the window was last left, in global screen points.
    window: Option<[f32; 4]>,
}

/// What the window remembers between runs.
#[derive(Debug, Clone)]
pub struct State {
    /// `None` for a state that is never written: the tests and the demo use one of those.
    path: Option<PathBuf>,
    extra: Vec<Extra>,
    details_open: bool,
    /// `[x, y, width, height]` in global screen points, as the window was last left.
    window: Option<[f32; 4]>,
    /// `true` for a window opened for a screenshot: it must never move the place the person
    /// left their own window in.
    read_only_bounds: bool,
}

impl State {
    /// Reads `state.toml` from the configuration directory. A missing or unreadable file gives
    /// the defaults and is not an error worth telling anybody about.
    pub fn load() -> State {
        let path = ratz_core::config::home_dir().join("state.toml");
        let stored = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| toml::from_str::<Stored>(&text).ok())
            .unwrap_or_default();
        State {
            extra: stored
                .extra_lanes
                .iter()
                .filter_map(|key| Extra::from_key(key))
                .collect(),
            details_open: stored.details_open,
            window: stored.window,
            read_only_bounds: false,
            path: Some(path),
        }
    }

    /// Where the window was last left, when anything was remembered.
    pub fn window_bounds(&self) -> Option<[f32; 4]> {
        self.window
    }

    /// Remembers where the window is now, unless this run must not touch that.
    pub fn remember_window(&mut self, bounds: [f32; 4]) {
        if self.read_only_bounds || self.window == Some(bounds) {
            return;
        }
        self.window = Some(bounds);
        self.save();
    }

    /// Stops this run writing the window position: a scripted screenshot opens the window
    /// wherever it was told to, and that is not where the person put theirs.
    pub fn keep_window_place(&mut self) {
        self.read_only_bounds = true;
    }

    /// A state that is not backed by a file: nothing is ever written.
    #[cfg(test)]
    pub fn in_memory() -> State {
        State {
            path: None,
            extra: Vec::new(),
            details_open: false,
            window: None,
            read_only_bounds: false,
        }
    }

    pub fn shows(&self, extra: Extra) -> bool {
        self.extra.contains(&extra)
    }

    pub fn details_open(&self) -> bool {
        self.details_open
    }

    /// Switches one extra lane on or off and writes the file.
    pub fn toggle(&mut self, extra: Extra) {
        if let Some(index) = self.extra.iter().position(|found| *found == extra) {
            self.extra.remove(index);
        } else {
            self.extra.push(extra);
        }
        self.save();
    }

    /// Opens or closes the details section and writes the file.
    pub fn toggle_details(&mut self) {
        self.details_open = !self.details_open;
        self.save();
    }

    /// Switches lanes on without writing: what the screenshot environment variable does.
    pub fn show_only(&mut self, extra: &[Extra]) {
        self.extra = extra.to_vec();
    }

    /// Opens the details without writing: what the screenshot environment variable does.
    pub fn set_details_open(&mut self, open: bool) {
        self.details_open = open;
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        let stored = Stored {
            extra_lanes: self.extra.iter().map(|e| e.key().to_string()).collect(),
            details_open: self.details_open,
            window: self.window,
        };
        let Ok(text) = toml::to_string_pretty(&stored) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        // Losing the remembered switches is not worth an error message.
        let _ = std::fs::write(path, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_in_memory_state_toggles_but_writes_nothing() {
        let mut state = State::in_memory();
        assert!(!state.shows(Extra::Pulse));
        state.toggle(Extra::Pulse);
        assert!(state.shows(Extra::Pulse));
        state.toggle(Extra::Pulse);
        assert!(!state.shows(Extra::Pulse));
        assert!(!state.details_open());
        state.toggle_details();
        assert!(state.details_open());
        assert!(state.path.is_none(), "a test state must have no file");
    }

    #[test]
    fn a_screenshot_run_never_moves_the_remembered_window() {
        let mut state = State::in_memory();
        state.remember_window([1.0, 2.0, 3.0, 4.0]);
        assert_eq!(state.window_bounds(), Some([1.0, 2.0, 3.0, 4.0]));
        state.keep_window_place();
        state.remember_window([9.0, 9.0, 9.0, 9.0]);
        assert_eq!(
            state.window_bounds(),
            Some([1.0, 2.0, 3.0, 4.0]),
            "a scripted window must not move the person's own"
        );
    }

    #[test]
    fn the_file_round_trips_through_the_lane_keys() {
        let text = toml::to_string_pretty(&Stored {
            extra_lanes: vec!["flow".into(), "movement".into(), "nonsense".into()],
            details_open: true,
            window: Some([10.0, 20.0, 1440.0, 900.0]),
        })
        .unwrap();
        let stored: Stored = toml::from_str(&text).unwrap();
        let known: Vec<Extra> = stored
            .extra_lanes
            .iter()
            .filter_map(|key| Extra::from_key(key))
            .collect();
        assert_eq!(known, vec![Extra::Flow, Extra::Movement]);
        assert!(stored.details_open);
        assert_eq!(stored.window, Some([10.0, 20.0, 1440.0, 900.0]));
        // An empty file is the defaults rather than an error.
        let empty: Stored = toml::from_str("").unwrap();
        assert!(empty.extra_lanes.is_empty() && !empty.details_open && empty.window.is_none());
    }
}
