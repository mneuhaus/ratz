// Ratz, GPL-3.0-only. See LICENSE.
//! The look: a calm instrument. Neutral greys carry the structure; colour carries meaning and
//! means the same thing everywhere.
//!
//! Five hues are used, one for each measurement that needs its own identity: obstructive
//! events, central events, leak, oxygen, pulse. Everything else — pressure, breathing flow,
//! movement, grids, text — is grey, and the sleep stages are one tone ramp rather than four
//! more hues.
//!
//! The hues are the validated categorical steps of the house data-visualisation palette, put in
//! an order whose neighbouring lanes stay apart for colour-blind readers too. Every lane also
//! carries its own name and its own strip of the readout, so colour is never the only thing
//! telling two curves apart.

use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeConfig};
use gpui_kit::{App, Hsla, rgb, rgba};

/// One semantic ink: the same meaning in every lane, tile and readout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    /// Obstructive apneas and hypopneas.
    Obstructive,
    /// Central apneas and hypopneas.
    Central,
    /// Apneas the device could not classify: counted in the AHI, in neither column.
    Unclassified,
    /// Flow limitation and RERA: scored, but a quieter row.
    Quiet,
    Leak,
    Oxygen,
    Pulse,
    /// The mat's pulse, drawn next to the ring's.
    PulseMat,
    /// Pressure and breathing flow: the instrument's own ink.
    Signal,
    /// The same instrument, one step quieter: the relief level under the set pressure. A tone
    /// of the pressure ink rather than a hue of its own, because it is the same measurement.
    SignalSoft,
    /// Movement and other supporting series.
    Muted,
}

/// Every colour one paint of the window needs, for the appearance in force.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    /// The chart surface the lanes are drawn on.
    pub surface: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub faint: Hsla,
    pub grid: Hsla,
    pub grid_major: Hsla,
    pub hairline: Hsla,
    /// Time without the mask on, shaded across the CPAP lanes.
    pub mask_off: Hsla,
    pub crosshair: Hsla,
    pub obstructive: Hsla,
    pub central: Hsla,
    pub unclassified: Hsla,
    pub quiet: Hsla,
    pub leak: Hsla,
    pub oxygen: Hsla,
    pub pulse: Hsla,
    pub pulse_mat: Hsla,
    pub signal: Hsla,
    pub signal_soft: Hsla,
    pub muted_series: Hsla,
    /// Awake, REM, light, deep: one tone ramp, the deepest sleep the strongest tone.
    pub stages: [Hsla; 4],
}

impl Palette {
    /// The palette for the appearance in force.
    pub fn of(cx: &App) -> Palette {
        palette(cx.theme().mode.is_dark())
    }

    pub fn ink(&self, ink: Ink) -> Hsla {
        match ink {
            Ink::Obstructive => self.obstructive,
            Ink::Central => self.central,
            Ink::Unclassified => self.unclassified,
            Ink::Quiet => self.quiet,
            Ink::Leak => self.leak,
            Ink::Oxygen => self.oxygen,
            Ink::Pulse => self.pulse,
            Ink::PulseMat => self.pulse_mat,
            Ink::Signal => self.signal,
            Ink::SignalSoft => self.signal_soft,
            Ink::Muted => self.muted_series,
        }
    }
}

/// The palette of one appearance.
pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            surface: rgb(0x16171a).into(),
            text: rgb(0xe8e9ec).into(),
            muted: rgb(0x9498a0).into(),
            faint: rgb(0x6b6f77).into(),
            grid: rgba(0xffffff14).into(),
            grid_major: rgba(0xffffff26).into(),
            hairline: rgba(0xffffff1f).into(),
            mask_off: rgba(0xffffff0a).into(),
            crosshair: rgba(0xffffff8c).into(),
            obstructive: rgb(0xe76624).into(),
            central: rgb(0x9887ef).into(),
            unclassified: rgb(0x9aa0ab).into(),
            quiet: rgb(0x767c86).into(),
            leak: rgb(0x00a888).into(),
            oxygen: rgb(0x338ced).into(),
            pulse: rgb(0xe24d8b).into(),
            pulse_mat: rgba(0xe24d8b8c).into(),
            signal: rgb(0xc9ced6).into(),
            signal_soft: rgb(0x8d95a4).into(),
            muted_series: rgb(0x868c96).into(),
            stages: [
                rgb(0x3b404b).into(),
                rgb(0x5a6584).into(),
                rgb(0x7c89b4).into(),
                rgb(0xa3b0dc).into(),
            ],
        }
    } else {
        Palette {
            surface: rgb(0xffffff).into(),
            text: rgb(0x17181a).into(),
            muted: rgb(0x66696f).into(),
            faint: rgb(0x8e9299).into(),
            grid: rgba(0x00000014).into(),
            grid_major: rgba(0x00000026).into(),
            hairline: rgba(0x0000001f).into(),
            mask_off: rgba(0x0000000d).into(),
            crosshair: rgba(0x00000080).into(),
            obstructive: rgb(0xf47230).into(),
            central: rgb(0x6a4ce2).into(),
            unclassified: rgb(0x6c727d).into(),
            quiet: rgb(0x9499a1).into(),
            leak: rgb(0x00b894).into(),
            oxygen: rgb(0x257de0).into(),
            pulse: rgb(0xee7fac).into(),
            pulse_mat: rgba(0xee7fac99).into(),
            signal: rgb(0x3b4049).into(),
            signal_soft: rgb(0x7d8492).into(),
            muted_series: rgb(0x8a909b).into(),
            stages: [
                rgb(0xd8dbe3).into(),
                rgb(0xa9b0c6).into(),
                rgb(0x7883a6).into(),
                rgb(0x4c577c).into(),
            ],
        }
    }
}

/// Only the alpha changes.
pub fn with_alpha(color: Hsla, alpha: f32) -> Hsla {
    Hsla {
        a: color.a * alpha,
        ..color
    }
}

/// (field, light, dark) — a neutral shell, so the data is the only colour on screen.
const COLORS: &[(&str, &str, &str)] = &[
    ("background", "#f4f5f7", "#111214"),
    ("foreground", "#17181a", "#e8e9ec"),
    ("border", "#dfe1e5", "#26282d"),
    ("muted", "#eceef1", "#1a1c20"),
    ("muted_foreground", "#66696f", "#9498a0"),
    ("sidebar", "#fafbfc", "#15161a"),
    ("sidebar_border", "#dfe1e5", "#26282d"),
    ("sidebar_foreground", "#17181a", "#e8e9ec"),
    ("secondary", "#eceef1", "#1f2126"),
    ("secondary_foreground", "#17181a", "#e8e9ec"),
    ("accent", "#e8eaee", "#202228"),
    ("accent_foreground", "#17181a", "#e8e9ec"),
    ("popover", "#ffffff", "#17191d"),
    ("popover_foreground", "#17181a", "#e8e9ec"),
    ("list_hover", "#eceef1", "#1f2126"),
    ("selection", "#dde0e6", "#2a2d33"),
    ("title_bar", "#fafbfc", "#15161a"),
    ("title_bar_border", "#dfe1e5", "#26282d"),
];

/// Puts the shell palette into gpui-kit's light and dark themes. Call before `Theme::change`.
pub fn register(cx: &mut App) {
    let theme = Theme::global_mut(cx);
    theme.light_theme = apply(&theme.light_theme, false);
    theme.dark_theme = apply(&theme.dark_theme, true);
}

fn apply(config: &Rc<ThemeConfig>, dark: bool) -> Rc<ThemeConfig> {
    let mut config = (**config).clone();
    let value = |name: &str| {
        COLORS
            .iter()
            .find(|(key, _, _)| *key == name)
            .map(|(_, light, night)| if dark { *night } else { *light })
    };
    macro_rules! set {
        ($($field:ident),*) => {
            $(if let Some(found) = value(stringify!($field)) {
                config.colors.$field = Some(found.to_string().into());
            })*
        };
    }
    set!(
        background,
        foreground,
        border,
        muted,
        muted_foreground,
        sidebar,
        sidebar_border,
        sidebar_foreground,
        secondary,
        secondary_foreground,
        accent,
        accent_foreground,
        popover,
        popover_foreground,
        list_hover,
        selection,
        title_bar,
        title_bar_border
    );
    config.radius = Some(4);
    config.radius_lg = Some(6);
    Rc::new(config)
}
