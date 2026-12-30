// Ratz, GPL-3.0-only. See LICENSE.
//! Ratz: one night of CPAP, oximeter ring and sleep mat on one real-time axis.
//!
//! Environment:
//! * `RATZ_BACKGROUND=1` opens a floating window without taking focus (scripted
//!   screenshots: typing elsewhere never reaches it, and the window keeps rendering).
//! * `RATZ_DEMO=1` shows a synthetic night instead of the real data.
//! * `RATZ_THEME=light|dark` overrides the system appearance.
//! * `RATZ_WINDOW=1440x900` overrides the initial window size.
//! * `RATZ_LANG=en|de` overrides the interface language.
//! * `RATZ_NIGHT=<YYYY-MM-DD>` selects a night at start instead of the newest.
//! * `RATZ_VIEW=<HH:MM>+<minutes>` opens the chart on that window of the night.
//! * `RATZ_CURSOR=<HH:MM[:SS]>` puts the crosshair there.
//!
//! The last three exist because the window has to be shown in a given state without anybody
//! touching the mouse; they drive the same state the mouse and the keyboard do.

mod chart;
mod demo;
mod fmt;
mod i18n;
mod library;
mod model;
mod state;
mod theme;
mod trend_view;
mod view;
mod viewport;

#[cfg(test)]
mod ui_tests;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    App, AppContext as _, KeyBinding, Menu, MenuItem, WindowBounds, WindowOptions, point, px, size,
};

gpui_kit::actions!(ratz_app, [Quit, Hide]);

/// `RATZ_WINDOW=1600x1000` overrides the initial window size.
fn window_size() -> (f32, f32) {
    std::env::var("RATZ_WINDOW")
        .ok()
        .and_then(|value| {
            let (width, height) = value.split_once('x')?;
            Some((width.trim().parse().ok()?, height.trim().parse().ok()?))
        })
        .unwrap_or((1440.0, 900.0))
}

/// `RATZ_WINDOW_POS=x,y` puts the window at a given place in global screen points. A scripted
/// screenshot uses it so it does not depend on — and does not disturb — where the person left
/// their own window.
fn window_position() -> Option<(f32, f32)> {
    std::env::var("RATZ_WINDOW_POS").ok().and_then(|value| {
        let (x, y) = value.split_once(',')?;
        Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
    })
}

/// Where the window opens: the place the environment asked for, else the place it was last
/// left, else the middle of the main display.
///
/// A remembered place is only used when it still lands on a display that is connected; a window
/// restored onto a monitor that has since been unplugged would open where nobody can reach it.
fn opening_bounds(
    asked: Option<(f32, f32)>,
    remembered: Option<[f32; 4]>,
    cx: &mut App,
) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    let (width, height) = window_size();
    let wanted = size(px(width), px(height));
    let visible = |at: gpui_kit::Point<gpui_kit::Pixels>| {
        cx.displays()
            .iter()
            .any(|display| display.bounds().contains(&at))
    };
    if let Some((x, y)) = asked {
        return gpui_kit::Bounds::new(point(px(x), px(y)), wanted);
    }
    if let Some([x, y, w, h]) = remembered {
        let origin = point(px(x), px(y));
        if visible(origin) {
            return gpui_kit::Bounds::new(origin, size(px(w), px(h)));
        }
    }
    gpui_kit::Bounds::centered(None, wanted, cx)
}

fn apply_theme(window: Option<&mut gpui_kit::Window>, cx: &mut App) {
    match std::env::var("RATZ_THEME").as_deref() {
        Ok("dark") => Theme::change(ThemeMode::Dark, window, cx),
        Ok("light") => Theme::change(ThemeMode::Light, window, cx),
        _ => Theme::sync_system_appearance(window, cx),
    }
}

fn main() {
    let background = std::env::var_os("RATZ_BACKGROUND").is_some_and(|v| !v.is_empty());
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            theme::register(cx);
            apply_theme(None, cx);
            cx.bind_keys([
                KeyBinding::new("cmd-q", Quit, None),
                KeyBinding::new("cmd-h", Hide, None),
                KeyBinding::new("ctrl-q", Quit, None),
                KeyBinding::new("alt-f4", Quit, None),
            ]);
            view::bind_keys(cx);
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.on_action(|_: &Hide, cx| cx.hide());
            cx.set_menus(vec![Menu {
                name: "Ratz".into(),
                items: vec![
                    MenuItem::action(tr!("Hide Ratz", "Ratz ausblenden"), Hide),
                    MenuItem::separator(),
                    MenuItem::action(tr!("Quit Ratz", "Ratz beenden"), Quit),
                ],
                disabled: false,
            }]);

            let mut state = view::state_from_env();
            if background {
                // A window opened for a screenshot never moves the one the person placed.
                state.keep_window_place();
            }
            let bounds = opening_bounds(window_position(), state.window_bounds(), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui_kit::TitlebarOptions {
                    title: Some("Ratz".into()),
                    // macOS: the header runs under the traffic lights.
                    appears_transparent: cfg!(target_os = "macos"),
                    traffic_light_position: Some(point(px(14.0), px(17.0))),
                }),
                window_min_size: Some(size(px(1100.0), px(680.0))),
                // Background mode opens an ordinary window that simply never takes focus and
                // never activates the app, so it sits behind or beside whatever the person is
                // working in and can be covered like any other window. It must not float.
                focus: !background,
                kind: gpui_kit::WindowKind::Normal,
                app_id: Some("com.neuhaus.ratz".into()),
                ..Default::default()
            };
            let opened = gpui_kit::open_window(options, cx, move |window, cx| {
                window
                    .observe_window_appearance(|window, cx| apply_theme(Some(window), cx))
                    .detach();
                window.on_window_should_close(cx, |_, cx| {
                    cx.defer(|cx| cx.quit());
                    true
                });
                let source = view::Source::from_env();
                let view = cx.new(|cx| view::NightView::new(source, state, window, cx));
                if !background {
                    view.read(cx).focus_handle().focus(window, cx);
                }
                view
            });
            if let Err(err) = opened {
                eprintln!("ratz: could not open the window: {err:#}");
                cx.quit();
            }
            if !background {
                cx.activate(true);
            }
        });
}
