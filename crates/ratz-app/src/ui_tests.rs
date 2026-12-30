// Ratz, GPL-3.0-only. See LICENSE.
//! Headless window tests: the things that can only be checked by operating the window.
//!
//! Every test opens the real [`NightView`] on the nights [`crate::demo`] generates, so none of
//! them reads anybody's files, writes `state.toml` or touches the environment. They drive the
//! same mouse, wheel and key events the window gets from macOS and then assert on the view's
//! own state rather than on rendered text, which depends on the interface language.
//!
//! See gpui-kit's `TESTING.md`; the window is opened through the production entry point.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Bounds, Entity, InputEvent as _, Pixels, Point, ScrollDelta, ScrollWheelEvent,
    TestAppContext, Window, WindowBounds, WindowOptions, base::Root, point, px, size,
};

use crate::model::LaneKey;
use crate::state::{Extra, Screen, State};
use crate::view::{NightView, Source};

/// A window the size the real one opens at, on the generated nights.
fn open(cx: &mut TestAppContext) -> (gpui_kit::WindowHandle<Root>, Entity<NightView>) {
    open_sized(cx, size(px(1440.0), px(900.0)))
}

/// The same, at a chosen size.
fn open_sized(
    cx: &mut TestAppContext,
    window_size: gpui_kit::Size<Pixels>,
) -> (gpui_kit::WindowHandle<Root>, Entity<NightView>) {
    open_with(cx, window_size, |_| {})
}

/// The same, with the remembered state set up first.
fn open_with(
    cx: &mut TestAppContext,
    window_size: gpui_kit::Size<Pixels>,
    prepare: impl FnOnce(&mut State),
) -> (gpui_kit::WindowHandle<Root>, Entity<NightView>) {
    let mut state = State::in_memory();
    prepare(&mut state);
    let state = std::cell::RefCell::new(Some(state));
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::register(cx);
        crate::view::bind_keys(cx);
        let bounds = Bounds {
            origin: Point::default(),
            size: window_size,
        };
        let (window, view) = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            cx,
            |window, cx| {
                let state = state.borrow_mut().take().expect("one window per call");
                let view = cx.new(|cx| NightView::new(Source::Demo, state, window, cx));
                // The real window focuses the view as it opens; the key bindings go nowhere
                // without it.
                view.read(cx).focus_handle().focus(window, cx);
                view
            },
        )
        .expect("open the test window");
        (
            window.downcast::<Root>().expect("gpui-kit Root"),
            view.clone(),
        )
    })
}

/// A wheel event at a chosen place in the window, which `scroll` cannot do: it always aims at
/// the middle of an element, and zooming around the pointer is exactly what has to be checked.
fn wheel_at(window: &mut Window, at: Point<Pixels>, dy: f32, cx: &mut gpui_kit::App) {
    window.dispatch_event(
        ScrollWheelEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.0), px(dy))),
            modifiers: Default::default(),
            touch_phase: Default::default(),
        }
        .to_platform_input(),
        cx,
    );
    window.render_frame(cx);
}

#[gpui_kit::test]
fn the_wheel_zooms_around_the_pointer(cx: &mut TestAppContext) {
    let (handle, view) = open(cx);
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let chart = window.find("chart").bounds();
        // A quarter of the way across the plot, well inside it.
        let at = point(
            chart.origin.x + chart.size.width * 0.3,
            chart.origin.y + chart.size.height * 0.5,
        );
        let (before, under) = view.read_with(cx, |view, _| {
            let under = view.geometry_for_test().expect("a painted chart").time_of(at.x, view.viewport_for_test());
            (*view.viewport_for_test(), under)
        });
        assert!(before.whole_night(), "a night opens whole");
        for _ in 0..4 {
            wheel_at(window, at, 30.0, cx);
        }
        let after = view.read_with(cx, |view, _| *view.viewport_for_test());
        assert!(
            after.window() < before.window() * 0.9,
            "the wheel did not zoom in: {} to {}",
            before.window(),
            after.window()
        );
        // The time under the pointer stayed put.
        let still = view.read_with(cx, |view, _| {
            view.geometry_for_test().expect("a painted chart").time_of(at.x, view.viewport_for_test())
        });
        assert!(
            (still - under).abs() < after.window() * 0.02,
            "the time under the pointer moved by {} s",
            (still - under).abs()
        );
    })
    .unwrap();
}

/// A point inside the chart, at a fraction across its width and down its height.
fn in_chart(window: &Window, across: f32, down: f32) -> Point<Pixels> {
    let chart = window.find("chart").bounds();
    point(
        chart.origin.x + chart.size.width * across,
        chart.origin.y + chart.size.height * down,
    )
}

#[gpui_kit::test]
fn dragging_pans_and_a_double_click_shows_the_whole_night_again(cx: &mut TestAppContext) {
    let (handle, view) = open(cx);
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let at = in_chart(window, 0.5, 0.5);
        for _ in 0..5 {
            wheel_at(window, at, 30.0, cx);
        }
        let zoomed = view.read_with(cx, |view, _| *view.viewport_for_test());
        assert!(!zoomed.whole_night(), "the wheel zoomed in");

        // Drag to the left: the window moves later in the night.
        let from = in_chart(window, 0.7, 0.5);
        let to = in_chart(window, 0.3, 0.5);
        window.drag(from, to, cx);
        let panned = view.read_with(cx, |view, _| *view.viewport_for_test());
        assert!(
            panned.from > zoomed.from,
            "dragging left did not pan forward: {} to {}",
            zoomed.from,
            panned.from
        );
        assert!(
            (panned.window() - zoomed.window()).abs() < 1.0,
            "panning changed the width"
        );

        // A double-click anywhere on the chart puts the whole night back.
        window.double_click("chart", cx);
        let reset = view.read_with(cx, |view, _| *view.viewport_for_test());
        assert!(reset.whole_night(), "the double-click did not reset the zoom");
    })
    .unwrap();
}

#[gpui_kit::test]
fn clicking_an_event_mark_names_it(cx: &mut TestAppContext) {
    let (handle, view) = open(cx);
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        // Where the event lane sits, and where its first mark is in time.
        let (lane_top, lane_height, mark) = view.read_with(cx, |view, _| {
            let model = view.model_for_test().expect("a night");
            let index = model
                .lanes
                .iter()
                .position(|lane| lane.kind == crate::model::LaneKind::Events)
                .expect("an event lane");
            let area = view.geometry_for_test().expect("a painted chart").lanes[index];
            let mark = model.lanes[index].marks[3].from;
            (area.top, area.height, mark)
        });
        let (x, chart_left) = view.read_with(cx, |view, _| {
            let g = view.geometry_for_test().expect("a painted chart");
            (g.x_of(mark, view.viewport_for_test()), g.left())
        });
        assert!(x > chart_left, "the mark is on screen");
        // Click in the middle of the event lane, on that mark.
        let chart = window.find("chart").bounds();
        window.click_at(
            "chart",
            point(
                px(x) - chart.origin.x,
                px(lane_top + lane_height * 0.5) - chart.origin.y,
            ),
            cx,
        );
        let picked = view.read_with(cx, |view, _| view.picked_for_test());
        assert!(picked.is_some(), "clicking a mark did not name it");
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_densest_hour_bracket_zooms_to_that_hour(cx: &mut TestAppContext) {
    let (handle, view) = open(cx);
    cx.update_window(handle.into(), |_, window, cx| {
        // The night whose events crowd into one hour is not the one the window opens on.
        let crowded = view.read_with(cx, |view, _| view.crowded_night_for_test());
        view.update(cx, |view, cx| view.select_for_test(crowded, cx));
        window.render_frame(cx);

        let (lane_top, bracket) = view.read_with(cx, |view, _| {
            let model = view.model_for_test().expect("a night");
            let index = model
                .lanes
                .iter()
                .position(|lane| lane.bracket.is_some())
                .expect("the crowded night has a bracket");
            let area = view.geometry_for_test().expect("a painted chart").lanes[index];
            (area.top, model.lanes[index].bracket.clone().expect("a bracket"))
        });
        let before = view.read_with(cx, |view, _| *view.viewport_for_test());
        assert!(before.whole_night());
        let middle = (bracket.from + bracket.to) / 2.0;
        let x = view.read_with(cx, |view, _| {
            view.geometry_for_test()
                .expect("a painted chart")
                .x_of(middle, view.viewport_for_test())
        });
        let chart = window.find("chart").bounds();
        // The bracket is drawn in the strip just above the lane.
        window.click_at(
            "chart",
            point(
                px(x) - chart.origin.x,
                px(lane_top + crate::chart::BRACKET_HEIGHT / 2.0) - chart.origin.y,
            ),
            cx,
        );
        let after = view.read_with(cx, |view, _| *view.viewport_for_test());
        assert!(!after.whole_night(), "the bracket did not zoom anywhere");
        assert!(
            (after.window() - (bracket.to - bracket.from)).abs() < 60.0,
            "the bracket zoomed to {} s rather than the hour",
            after.window()
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn up_and_down_walk_through_the_nights(cx: &mut TestAppContext) {
    let (handle, view) = open(cx);
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let first = view.read_with(cx, |view, _| view.selected_for_test()).expect("a night");
        window.press("down", cx);
        let second = view.read_with(cx, |view, _| view.selected_for_test()).expect("a night");
        assert!(second < first, "down went to an older night: {first} to {second}");
        // The night really changed, not just the mark in the list.
        let shown = view.read_with(cx, |view, _| view.model_for_test().map(|m| m.date));
        assert_eq!(shown, Some(second));
        window.press("up", cx);
        let back = view.read_with(cx, |view, _| view.selected_for_test());
        assert_eq!(back, Some(first), "up came back to the newest night");
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_title_bar_switches_between_the_night_and_the_trend(cx: &mut TestAppContext) {
    let (handle, view) = open(cx);
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(view.read_with(cx, |view, _| view.screen_for_test()), Screen::Night);
        assert!(window.try_find("chart").is_some(), "the night view has a chart");

        window.click("screen-trend", cx);
        assert_eq!(view.read_with(cx, |view, _| view.screen_for_test()), Screen::Trend);
        assert!(window.try_find("trend").is_some(), "the trend view is showing");
        assert!(window.try_find("chart").is_none(), "the night chart is gone");

        window.click("screen-night", cx);
        assert_eq!(view.read_with(cx, |view, _| view.screen_for_test()), Screen::Night);
        assert!(window.try_find("chart").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_lane_switch_adds_and_removes_its_lane(cx: &mut TestAppContext) {
    let (handle, view) = open(cx);
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let has_pulse = |view: &Entity<NightView>, cx: &mut gpui_kit::App| {
            view.read_with(cx, |view, _| {
                view.model_for_test()
                    .is_some_and(|model| model.lanes.iter().any(|lane| lane.key == LaneKey::Pulse))
            })
        };
        assert!(!has_pulse(&view, cx), "the pulse lane is off to begin with");
        assert!(!view.read_with(cx, |view, _| view.shows_for_test(Extra::Pulse)));

        window.click("lane-pulse", cx);
        assert!(view.read_with(cx, |view, _| view.shows_for_test(Extra::Pulse)));
        assert!(has_pulse(&view, cx), "switching it on added the lane");

        window.click("lane-pulse", cx);
        assert!(!view.read_with(cx, |view, _| view.shows_for_test(Extra::Pulse)));
        assert!(!has_pulse(&view, cx), "switching it off took the lane away");
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_details_section_opens_and_closes(cx: &mut TestAppContext) {
    let (handle, view) = open(cx);
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(!view.read_with(cx, |view, _| view.details_open_for_test()));
        window.click("details", cx);
        assert!(view.read_with(cx, |view, _| view.details_open_for_test()));
        window.click("details", cx);
        assert!(!view.read_with(cx, |view, _| view.details_open_for_test()));
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_night_without_curves_shows_its_figures_instead_of_an_empty_chart(cx: &mut TestAppContext) {
    let (handle, view) = open(cx);
    cx.update_window(handle.into(), |_, window, cx| {
        let write_protected = view.read_with(cx, |view, _| view.write_protected_night_for_test());
        view.update(cx, |view, cx| view.select_for_test(write_protected, cx));
        window.render_frame(cx);
        assert!(window.try_find("chart").is_none(), "no empty chart box");
        let model = view.read_with(cx, |view, _| view.model_for_test()).expect("a night");
        assert!(!model.curves);
        assert!(!model.device_rows.is_empty(), "the figures it does have");
        assert!(
            model.brief.iter().any(|s| s.contains("Karte") || s.contains("card")),
            "the brief says why there are no curves: {:#?}",
            model.brief
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn clicking_a_night_in_the_trend_opens_it(cx: &mut TestAppContext) {
    let (handle, view) = open(cx);
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("screen-trend", cx);
        let trend = window.find("trend").bounds();
        // A third of the way along the date axis.
        window.click_at(
            "trend",
            point(trend.size.width * 0.33, trend.size.height * 0.5),
            cx,
        );
        assert_eq!(
            view.read_with(cx, |view, _| view.screen_for_test()),
            Screen::Night,
            "clicking a night went back to the night view"
        );
        let shown = view.read_with(cx, |view, _| view.model_for_test().map(|m| m.date));
        let selected = view.read_with(cx, |view, _| view.selected_for_test());
        assert!(shown.is_some() && shown == selected, "it opened that night");
    })
    .unwrap();
}

#[gpui_kit::test]
fn switching_a_lane_on_keeps_the_place_in_the_night(cx: &mut TestAppContext) {
    let (handle, view) = open(cx);
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let at = in_chart(window, 0.4, 0.5);
        for _ in 0..5 {
            wheel_at(window, at, 30.0, cx);
        }
        let zoomed = view.read_with(cx, |view, _| *view.viewport_for_test());
        assert!(!zoomed.whole_night());

        window.click("lane-pulse", cx);
        let after = view.read_with(cx, |view, _| *view.viewport_for_test());
        assert_eq!(
            (after.from, after.to),
            (zoomed.from, zoomed.to),
            "switching a lane on threw away the zoom"
        );
        assert!(
            view.read_with(cx, |view, _| view
                .model_for_test()
                .is_some_and(|model| model.lanes.iter().any(|l| l.key == LaneKey::Pulse))),
            "and it did add the lane"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_wheel_over_the_chart_does_not_also_scroll_the_page(cx: &mut TestAppContext) {
    // A window at the smallest size the real one allows, with everything open, so the pane
    // behind the chart really does have somewhere to scroll to.
    let (handle, view) = open_sized(cx, size(px(1100.0), px(680.0)));
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        // Three more lanes: the chart then asks for more height than the window has, so the
        // pane behind it really does have somewhere to scroll to.
        window.click("lane-flow", cx);
        window.click("lane-pulse", cx);
        window.click("lane-movement", cx);
        window.render_frame(cx);

        let top_before = window.find("chart").bounds().origin.y;
        let at = in_chart(window, 0.5, 0.5);
        for _ in 0..6 {
            wheel_at(window, at, 30.0, cx);
        }
        let zoomed = view.read_with(cx, |view, _| *view.viewport_for_test());
        assert!(!zoomed.whole_night(), "the wheel still zoomed");
        assert_eq!(
            window.find("chart").bounds().origin.y,
            top_before,
            "the pane behind the chart scrolled as well"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_window_remembers_where_it_was_left(cx: &mut TestAppContext) {
    let (handle, view) = open(cx);
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let remembered = view
            .read_with(cx, |view, _| view.state_for_test().window_bounds())
            .expect("a frame remembers where the window stands");
        let bounds = match window.window_bounds() {
            gpui_kit::WindowBounds::Windowed(bounds) => bounds,
            other => panic!("expected a windowed window, got {other:?}"),
        };
        assert_eq!(remembered[0], f32::from(bounds.origin.x));
        assert_eq!(remembered[1], f32::from(bounds.origin.y));
        assert_eq!(remembered[2], f32::from(bounds.size.width));
        assert_eq!(remembered[3], f32::from(bounds.size.height));
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_screenshot_window_never_moves_the_remembered_one(cx: &mut TestAppContext) {
    let (handle, view) = open_with(cx, size(px(1440.0), px(900.0)), |state| {
        state.remember_window([100.0, 200.0, 1200.0, 700.0]);
        // What `RATZ_BACKGROUND=1` does: open where it was told, leave the place alone.
        state.keep_window_place();
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            view.read_with(cx, |view, _| view.state_for_test().window_bounds()),
            Some([100.0, 200.0, 1200.0, 700.0]),
            "a scripted window wrote its own place over the person's"
        );
    })
    .unwrap();
}
