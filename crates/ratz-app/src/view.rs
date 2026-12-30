// Ratz, GPL-3.0-only. See LICENSE.
//! The window: the night list on the left, the night's figures above the chart, the chart, and
//! the two small tables under it.

use std::cell::RefCell;
use std::rc::Rc;

use chrono::NaiveDate;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Div, FocusHandle, Focusable, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent,
    ParentElement as _, Pixels, Render, ScrollHandle, ScrollWheelEvent, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled, WeakEntity, Window, div, px,
};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::TestSupportExt as _;

use crate::chart::{self, Geometry, Scene};
use crate::library::{Message, Reader};
use crate::model::{LaneKey, LaneKind, NightModel, NightRow, Shape, stage_name};
use crate::state::{Extra, Screen, State};
use crate::theme::{self, Palette};
use crate::tr;
use crate::viewport::{Seconds, Viewport};
use crate::{demo, fmt, trend_view};

gpui_kit::actions!(
    ratz,
    [PreviousNight, NextNight, ResetZoom, ZoomIn, ZoomOut, PanLeft, PanRight]
);

const CONTEXT: &str = "NightView";

/// `RATZ_TRACE=1` reports what arrives and how long a paint takes.
pub fn trace() -> bool {
    std::env::var_os("RATZ_TRACE").is_some_and(|value| !value.is_empty())
}
/// How much one notch of the wheel zooms.
const ZOOM_PER_NOTCH: f64 = 1.35;

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", PreviousNight, Some(CONTEXT)),
        KeyBinding::new("down", NextNight, Some(CONTEXT)),
        KeyBinding::new("escape", ResetZoom, Some(CONTEXT)),
        KeyBinding::new("cmd-0", ResetZoom, Some(CONTEXT)),
        KeyBinding::new("+", ZoomIn, Some(CONTEXT)),
        KeyBinding::new("-", ZoomOut, Some(CONTEXT)),
        KeyBinding::new("left", PanLeft, Some(CONTEXT)),
        KeyBinding::new("right", PanRight, Some(CONTEXT)),
    ]);
}

/// What the screenshot environment variables asked for, applied once the night is there.
#[derive(Debug, Clone, Copy)]
struct Opening {
    /// `RATZ_VIEW=HH:MM+<minutes>`
    window: Option<(chrono::NaiveTime, f64)>,
    /// `RATZ_CURSOR=HH:MM[:SS]`
    cursor: Option<chrono::NaiveTime>,
    /// `RATZ_SCREEN=night|trend` — which of the two views the window opens on.
    screen: Screen,
}

impl Default for Opening {
    fn default() -> Opening {
        Opening {
            window: None,
            cursor: None,
            screen: Screen::Night,
        }
    }
}

impl Opening {
    fn from_env() -> Opening {
        let window = std::env::var("RATZ_VIEW").ok().and_then(|value| {
            let (at, minutes) = value.split_once('+')?;
            Some((fmt::parse_clock(at)?, minutes.trim().parse::<f64>().ok()?))
        });
        let cursor = std::env::var("RATZ_CURSOR")
            .ok()
            .and_then(|value| fmt::parse_clock(&value));
        let screen = match std::env::var("RATZ_SCREEN").as_deref() {
            Ok("trend" | "verlauf") => Screen::Trend,
            _ => Screen::Night,
        };
        Opening {
            window,
            cursor,
            screen,
        }
    }

    fn wanted(&self) -> bool {
        self.window.is_some() || self.cursor.is_some()
    }
}

/// `RATZ_LANES=flow,pulse,movement` and `RATZ_DETAILS=1` put the window into a given state for
/// a screenshot without anybody clicking, and without writing `state.toml`.
pub fn state_from_env() -> State {
    let mut state = State::load();
    if let Ok(value) = std::env::var("RATZ_LANES") {
        let wanted: Vec<Extra> = value
            .split(',')
            .filter_map(|key| Extra::ALL.into_iter().find(|e| e.key() == key.trim()))
            .collect();
        state.show_only(&wanted);
    }
    if let Ok(value) = std::env::var("RATZ_DETAILS") {
        state.set_details_open(!value.is_empty() && value != "0");
    }
    state
}

pub struct NightView {
    focus: FocusHandle,
    reader: Option<Reader>,
    rows: Vec<NightRow>,
    selected: Option<NaiveDate>,
    model: Option<Rc<NightModel>>,
    view: Viewport,
    cursor: Option<Seconds>,
    /// The event mark the person clicked, if any.
    picked: Option<(String, Seconds, f64)>,
    geometry: Rc<RefCell<Option<Geometry>>>,
    /// Where the left button went down, while a drag pans the chart.
    dragging: Option<Pixels>,
    scroll: ScrollHandle,
    /// Leftover wheel movement, so a trackpad does not jump.
    wheel: f32,
    failed: Option<String>,
    opening: Opening,
    opened: bool,
    demo: bool,
    /// Set from the window size on every paint: a small window shows tighter chrome.
    compact: bool,
    /// Whether the crosshair was placed by RATZ_CURSOR and nobody has pointed yet.
    cursor_from_env: bool,
    /// What the window remembers between runs: the extra lanes and the details section.
    state: State,
    /// Which of the two views is showing.
    screen: Screen,
    /// Every night on one date axis, once it has been read.
    trend: Option<Rc<ratz_core::Trend>>,
    /// Where the trend's plot ended up, for the hover and the click on a night.
    trend_geometry: Rc<RefCell<Option<trend_view::TrendGeometry>>>,
    /// The night the pointer is over in the trend view.
    trend_hover: Option<NaiveDate>,
    /// Which settings change the before-and-after panel is comparing across.
    compare_pick: Option<usize>,
    /// The comparison itself, with the two periods it was taken over.
    comparison: Option<Comparison>,
}

/// A before-and-after comparison, with the two stretches of nights it was taken over.
type Comparison = (
    ratz_core::RxComparison,
    (NaiveDate, NaiveDate),
    (NaiveDate, NaiveDate),
);

impl NightView {
    /// The part of the night the chart shows. For the headless window tests.
    #[cfg(test)]
    pub fn viewport_for_test(&self) -> &Viewport {
        &self.view
    }

    /// Where the lanes ended up in the last paint. For the headless window tests.
    #[cfg(test)]
    pub fn geometry_for_test(&self) -> Option<Geometry> {
        self.layout()
    }

    /// The night the list has marked. For the headless window tests.
    #[cfg(test)]
    pub fn selected_for_test(&self) -> Option<NaiveDate> {
        self.selected
    }

    /// The event mark the last click named. For the headless window tests.
    #[cfg(test)]
    pub fn picked_for_test(&self) -> Option<String> {
        self.picked.as_ref().map(|(name, _, _)| name.clone())
    }

    /// Which view is showing. For the headless window tests.
    #[cfg(test)]
    pub fn screen_for_test(&self) -> Screen {
        self.screen
    }

    /// Whether an extra lane is switched on. For the headless window tests.
    #[cfg(test)]
    pub fn shows_for_test(&self, extra: Extra) -> bool {
        self.state.shows(extra)
    }

    /// What the window remembers. For the headless window tests.
    #[cfg(test)]
    pub fn state_for_test(&self) -> &State {
        &self.state
    }

    /// Whether the details section is open. For the headless window tests.
    #[cfg(test)]
    pub fn details_open_for_test(&self) -> bool {
        self.state.details_open()
    }

    /// The night on screen. For the headless window tests.
    #[cfg(test)]
    pub fn model_for_test(&self) -> Option<Rc<NightModel>> {
        self.model.clone()
    }

    /// Chooses a night the way a click on the list does. For the headless window tests.
    #[cfg(test)]
    pub fn select_for_test(&mut self, date: NaiveDate, cx: &mut Context<'_, Self>) {
        self.select(date, cx);
    }

    /// The generated night whose events crowd into one hour. For the headless window tests.
    #[cfg(test)]
    pub fn crowded_night_for_test(&self) -> NaiveDate {
        demo::crowded_night()
    }

    /// The generated night the card was write-protected on. For the headless window tests.
    #[cfg(test)]
    pub fn write_protected_night_for_test(&self) -> NaiveDate {
        demo::write_protected_night()
    }
}

/// Where the window gets its nights from. The window never decides this itself, so a test can
/// open it on generated nights without touching anybody's files or the environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The real reader thread, on the configured data.
    Live,
    /// The nights [`crate::demo`] generates in code.
    Demo,
}

impl Source {
    /// `RATZ_DEMO=1` picks the generated nights.
    pub fn from_env() -> Source {
        if std::env::var_os("RATZ_DEMO").is_some_and(|value| !value.is_empty()) {
            Source::Demo
        } else {
            Source::Live
        }
    }
}

impl NightView {
    pub fn new(
        source: Source,
        state: State,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let demo = source == Source::Demo;
        let mut view = NightView {
            state,
            screen: Screen::Night,
            focus: cx.focus_handle(),
            reader: None,
            rows: Vec::new(),
            selected: None,
            model: None,
            view: Viewport::whole((0.0, 1.0)),
            cursor: None,
            picked: None,
            geometry: Rc::new(RefCell::new(None)),
            dragging: None,
            scroll: ScrollHandle::new(),
            wheel: 0.0,
            failed: None,
            opening: Opening::from_env(),
            opened: false,
            demo,
            compact: false,
            cursor_from_env: false,
            trend: None,
            trend_geometry: Rc::new(RefCell::new(None)),
            trend_hover: None,
            compare_pick: None,
            comparison: None,
        };
        view.screen = view.opening.screen;
        let wanted = std::env::var("RATZ_NIGHT")
            .ok()
            .and_then(|value| value.trim().parse::<NaiveDate>().ok());
        if demo {
            view.rows = demo::rows();
            view.trend = Some(Rc::new(demo::trend(crate::library::language())));
            let date = wanted
                .filter(|date| view.rows.iter().any(|row| row.date == *date))
                .unwrap_or_else(demo::newest);
            let model = demo::night(date, &view.extra());
            view.show(Rc::new(model), cx);
            view.pick_change(0, cx);
            return view;
        }
        let (reader, events) = crate::library::start(wanted, view.extra());
        if view.screen == Screen::Trend {
            reader.request_trend();
        }
        view.reader = Some(reader);
        // `update_in` rather than `update`: a window that is not on a visible screen stops
        // drawing of its own accord, and `refresh` is what gets the new night onto it.
        cx.spawn_in(window, async move |this: WeakEntity<Self>, cx| {
            while let Ok(message) = events.recv().await {
                if this
                    .update_in(cx, |view, window, cx| {
                        view.on_message(message, cx);
                        window.refresh();
                    })
                    .is_err()
                {
                    return;
                }
            }
        })
        .detach();
        view
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// Where the lanes ended up in the last paint, for mapping the mouse onto the data.
    fn layout(&self) -> Option<Geometry> {
        self.geometry.borrow().clone()
    }

    /// The extra lanes that are switched on at the moment.
    fn extra(&self) -> Vec<Extra> {
        Extra::ALL
            .into_iter()
            .filter(|extra| self.state.shows(*extra))
            .collect()
    }

    fn on_message(&mut self, message: Message, cx: &mut Context<'_, Self>) {
        if trace() {
            eprintln!(
                "ratz: {}",
                match &message {
                    Message::Nights(rows) => format!("{} nights", rows.len()),
                    Message::Night(model) => format!("night {}", model.date),
                    Message::Trend(trend) => format!("trend of {} nights", trend.nights.len()),
                    Message::Failed(reason) => format!("failed: {reason}"),
                }
            );
        }
        match message {
            Message::Nights(rows) => {
                self.rows = rows;
                if self.selected.is_none() {
                    self.selected = self.rows.first().map(|row| row.date);
                }
            }
            Message::Night(model) => self.show(Rc::from(*model), cx),
            Message::Trend(trend) => {
                self.trend = Some(Rc::from(*trend));
                self.pick_change(0, cx);
            }
            Message::Failed(reason) => self.failed = Some(reason),
        }
        cx.notify();
    }

    /// Switches between the night and the trend, reading the trend the first time it is asked
    /// for.
    fn go_to(&mut self, screen: Screen, cx: &mut Context<'_, Self>) {
        if self.screen == screen {
            return;
        }
        self.screen = screen;
        if screen == Screen::Trend
            && self.trend.is_none()
            && let Some(reader) = &self.reader
        {
            reader.request_trend();
        }
        cx.notify();
    }

    /// Switches one extra lane on or off and builds the night again with it.
    fn toggle_extra(&mut self, extra: Extra, cx: &mut Context<'_, Self>) {
        self.state.toggle(extra);
        self.rebuild(cx);
    }

    /// Asks for the selected night again, after something changed about how it is drawn.
    fn rebuild(&mut self, cx: &mut Context<'_, Self>) {
        let Some(date) = self.selected else {
            cx.notify();
            return;
        };
        if self.demo {
            self.show(Rc::new(demo::night(date, &self.extra())), cx);
        } else if let Some(reader) = &self.reader {
            reader.request(date, &self.extra());
        }
        cx.notify();
    }

    /// Chooses a settings change for the before-and-after panel and works the comparison out.
    ///
    /// The two periods are the stretches the machine ran on either side of the change: from the
    /// change before it up to the night before, and from the change itself up to the next one.
    fn pick_change(&mut self, index: usize, cx: &mut Context<'_, Self>) {
        let Some(trend) = self.trend.clone() else {
            return;
        };
        let Some(change) = trend.changes.get(index) else {
            self.compare_pick = None;
            self.comparison = None;
            return;
        };
        self.compare_pick = Some(index);
        let first = trend.nights.first().map(|n| n.date);
        let last = trend.nights.last().map(|n| n.date);
        let (Some(first), Some(last)) = (first, last) else {
            return;
        };
        let before_from = index
            .checked_sub(1)
            .and_then(|earlier| trend.changes.get(earlier))
            .map_or(first, |earlier| earlier.date);
        let before_to = change.date.pred_opt().unwrap_or(change.date);
        let after_to = trend
            .changes
            .get(index + 1)
            .and_then(|next| next.date.pred_opt())
            .unwrap_or(last);
        let before = (before_from, before_to);
        let after = (change.date, after_to);
        let pick = |range: (NaiveDate, NaiveDate)| -> Vec<ratz_core::NightCount> {
            trend
                .nights
                .iter()
                .filter(|night| {
                    night.date >= range.0 && night.date <= range.1 && night.exact_hours > 0.0
                })
                .map(|night| ratz_core::NightCount {
                    events: night.events,
                    hours: night.exact_hours,
                })
                .collect()
        };
        let comparison = ratz_core::insights::compare_rx_periods(
            &pick(before),
            &pick(after),
            ratz_core::insights::RX_MIN_NIGHTS,
        );
        self.comparison = Some((comparison, before, after));
        cx.notify();
    }

    /// Shows a night: the whole night at first, or the window the environment asked for.
    ///
    /// The same night arriving again — because a lane was switched on — keeps the zoom, the
    /// crosshair and the named event: switching a track on is not a reason to lose your place.
    fn show(&mut self, model: Rc<NightModel>, cx: &mut Context<'_, Self>) {
        let same_night = self
            .model
            .as_ref()
            .is_some_and(|shown| shown.date == model.date && shown.span == model.span);
        self.selected = Some(model.date);
        if same_night {
            self.model = Some(model);
            cx.notify();
            return;
        }
        self.view = Viewport::whole(model.span);
        self.cursor = None;
        self.picked = None;
        if !self.opened && self.opening.wanted() {
            self.opened = true;
            let tz = model.tz;
            let at_clock = |time: chrono::NaiveTime| -> Option<Seconds> {
                // The clock reading inside the night: the day the night's own axis covers.
                let start = chart::local(model.span.0, tz)?;
                let same_day = start.date().and_time(time);
                let next_day = start.date().succ_opt()?.and_time(time);
                let seconds = |at: chrono::NaiveDateTime| {
                    ratz_core::ring::local_timestamp(at, tz) as Seconds
                };
                let candidates = [seconds(same_day), seconds(next_day)];
                candidates
                    .into_iter()
                    .find(|at| *at >= model.span.0 && *at <= model.span.1)
                    .or(Some(candidates[0]))
            };
            if let Some((at, minutes)) = self.opening.window
                && let Some(from) = at_clock(at)
            {
                self.view.show(from, minutes * 60.0);
            }
            if let Some(at) = self.opening.cursor
                && let Some(found) = at_clock(at)
            {
                self.cursor = Some(found);
                self.cursor_from_env = true;
                self.picked = self.event_at(found, None, &model);
            }
        }
        self.model = Some(model);
        cx.notify();
    }

    fn select(&mut self, date: NaiveDate, cx: &mut Context<'_, Self>) {
        if self.selected == Some(date) {
            return;
        }
        self.selected = Some(date);
        self.cursor = None;
        self.picked = None;
        if self.demo {
            self.show(Rc::new(demo::night(date, &self.extra())), cx);
        } else {
            self.model = None;
            if let Some(reader) = &self.reader {
                reader.request(date, &self.extra());
            }
        }
        if let Some(index) = self.rows.iter().position(|row| row.date == date) {
            self.scroll.scroll_to_item(self.child_of(index));
        }
        cx.notify();
    }

    /// Which child of the scrolling list a night is: the month headings count too.
    fn child_of(&self, index: usize) -> usize {
        let mut headings = 0;
        let mut month: Option<&str> = None;
        for row in self.rows.iter().take(index + 1) {
            if month != Some(row.month.as_str()) {
                month = Some(row.month.as_str());
                headings += 1;
            }
        }
        index + headings
    }

    fn step(&mut self, by: isize, cx: &mut Context<'_, Self>) {
        let Some(current) = self
            .selected
            .and_then(|date| self.rows.iter().position(|row| row.date == date))
        else {
            if let Some(first) = self.rows.first().map(|row| row.date) {
                self.select(first, cx);
            }
            return;
        };
        let next = current.saturating_add_signed(by).min(self.rows.len().saturating_sub(1));
        if let Some(date) = self.rows.get(next).map(|row| row.date) {
            self.select(date, cx);
        }
    }

    /// The event mark at a moment, if the chart has one there. `y` narrows it to a click inside
    /// the event lane; without one, the whole lane counts.
    fn event_at(
        &self,
        at: Seconds,
        y: Option<Pixels>,
        model: &NightModel,
    ) -> Option<(String, Seconds, f64)> {
        let geometry = self.layout();
        let per_pixel = geometry
            .as_ref()
            .map_or(1.0, |g| g.seconds_per_pixel(&self.view));
        let reach = (per_pixel * 3.0).max(1.0);
        let index = model
            .lanes
            .iter()
            .position(|lane| lane.kind == LaneKind::Events && lane.empty.is_none())?;
        // A click has to land in the lane itself; the cursor keys do not point anywhere.
        if let (Some(y), Some(area)) = (y, geometry.and_then(|g| g.lanes.get(index).copied())) {
            let inside = !area.collapsed
                && f32::from(y) >= area.top - 2.0
                && f32::from(y) <= area.top + area.height + 2.0;
            if !inside {
                return None;
            }
        }
        model.lanes[index]
            .marks
            .iter()
            .find(|mark| at >= mark.from - reach && at <= mark.to + reach)
            .map(|mark| {
                (
                    mark.name.to_string(),
                    mark.from,
                    (mark.to - mark.from).max(0.0),
                )
            })
    }

    fn on_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(geometry) = self.layout() else {
            return;
        };
        if let (Some(from), Some(MouseButton::Left)) = (self.dragging, event.pressed_button) {
            let moved = f32::from(from - event.position.x);
            if moved.abs() >= 1.0 {
                self.view
                    .pan(f64::from(moved) * geometry.seconds_per_pixel(&self.view));
                self.dragging = Some(event.position.x);
                cx.notify();
            }
            return;
        }
        let over = geometry
            .holds(event.position)
            .then(|| geometry.time_of(event.position.x, &self.view));
        // A crosshair the environment placed stays until the pointer really comes over the
        // chart: the window opens wherever the pointer happens to be, and a stray move event
        // must not wipe the state a screenshot was asked for.
        if over.is_none() && self.cursor_from_env {
            return;
        }
        self.cursor_from_env = false;
        if over != self.cursor {
            self.cursor = over;
            cx.notify();
        }
    }

    fn on_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.focus.focus(window, cx);
        self.cursor_from_env = false;
        let Some(geometry) = self.layout() else {
            return;
        };
        if !geometry.holds(event.position) {
            return;
        }
        if event.click_count >= 2 {
            self.view.reset();
            self.picked = None;
            cx.notify();
            return;
        }
        let at = geometry.time_of(event.position.x, &self.view);
        // The bracket over the densest hour: clicking it zooms the chart to that hour.
        if let Some(model) = self.model.clone()
            && let Some((from, to)) = self.bracket_at(at, event.position.y, &model)
        {
            self.view.show(from, to - from);
            self.cursor = Some(at);
            self.picked = None;
            cx.notify();
            return;
        }
        self.dragging = Some(event.position.x);
        self.cursor = Some(at);
        if let Some(model) = self.model.clone() {
            self.picked = self.event_at(at, Some(event.position.y), &model);
        }
        cx.notify();
    }

    /// The densest-hour bracket under a click, if the click landed on it. The bracket is drawn
    /// in the strip across the top of the event lane, which is what `y` is checked against.
    fn bracket_at(
        &self,
        at: Seconds,
        y: Pixels,
        model: &NightModel,
    ) -> Option<(Seconds, Seconds)> {
        let geometry = self.layout()?;
        let index = model
            .lanes
            .iter()
            .position(|lane| lane.kind == LaneKind::Events && lane.bracket.is_some())?;
        let area = geometry.lanes.get(index).copied()?;
        if area.collapsed {
            return None;
        }
        // Only the strip across the top of the lane, which is where it is drawn and which the
        // marks deliberately keep clear of.
        let y = f32::from(y);
        if y < area.top || y > area.top + chart::BRACKET_HEIGHT {
            return None;
        }
        let bracket = model.lanes[index].bracket.as_ref()?;
        let reach = geometry.seconds_per_pixel(&self.view) * 4.0;
        (at >= bracket.from - reach && at <= bracket.to + reach)
            .then_some((bracket.from, bracket.to))
    }

    fn on_up(&mut self, _: &gpui_kit::MouseUpEvent, _: &mut Window, cx: &mut Context<'_, Self>) {
        if self.dragging.take().is_some() {
            cx.notify();
        }
    }

    fn on_scroll(&mut self, event: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(geometry) = self.layout() else {
            return;
        };
        let delta = event.delta.pixel_delta(px(22.0));
        let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
        // Sideways movement, or shift held, pans; everything else zooms around the cursor.
        if event.modifiers.shift || dx.abs() > dy.abs() * 1.5 {
            if dx.abs() >= 0.5 {
                self.view
                    .pan(f64::from(-dx) * geometry.seconds_per_pixel(&self.view));
                cx.notify();
            }
            return;
        }
        self.wheel += dy;
        let mut changed = false;
        while self.wheel.abs() >= 18.0 {
            let up = self.wheel > 0.0;
            self.wheel -= if up { 18.0 } else { -18.0 };
            let anchor = geometry.fraction_of(event.position.x);
            self.view
                .zoom(if up { ZOOM_PER_NOTCH } else { 1.0 / ZOOM_PER_NOTCH }, anchor);
            changed = true;
        }
        if changed {
            self.cursor = Some(geometry.time_of(event.position.x, &self.view));
            cx.notify();
        }
    }

    fn zoom_by(&mut self, factor: f64, cx: &mut Context<'_, Self>) {
        let anchor = self.cursor.map_or(0.5, |at| self.view.fraction_of(at));
        self.view.zoom(factor, anchor);
        cx.notify();
    }
}

impl Focusable for NightView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for NightView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        // Where the window stands now, so the next start opens it in the same place. A frame
        // is drawn after a move or a resize, which is when this differs; a run that must not
        // touch the remembered place says so itself.
        if let gpui_kit::WindowBounds::Windowed(bounds) = window.window_bounds() {
            self.state.remember_window([
                f32::from(bounds.origin.x),
                f32::from(bounds.origin.y),
                f32::from(bounds.size.width),
                f32::from(bounds.size.height),
            ]);
        }
        // Under `RATZ_TRACE` every frame says what it had to draw with. A scripted screenshot
        // that comes out empty is almost always a window that stopped drawing — a locked screen
        // or an occluded one — rather than a reader that never answered, and these two lines
        // next to each other are what tells the two apart.
        if trace() {
            eprintln!(
                "ratz: render screen={:?} night={} rows={}",
                self.screen,
                self.model.is_some(),
                self.rows.len()
            );
        }
        // A small window gives the chart its room back by setting everything around it tighter.
        self.compact = window.viewport_size().width < px(1280.0)
            || window.viewport_size().height < px(820.0);
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .font_family(cx.theme().font_family.clone())
            .on_action(cx.listener(|this, _: &PreviousNight, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &NextNight, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &ResetZoom, _, cx| {
                this.view.reset();
                this.picked = None;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| this.zoom_by(2.0, cx)))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| this.zoom_by(0.5, cx)))
            .on_action(cx.listener(|this, _: &PanLeft, _, cx| {
                this.view.pan_fraction(-0.25);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &PanRight, _, cx| {
                this.view.pan_fraction(0.25);
                cx.notify();
            }))
            .child(self.title_bar(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.nights(cx))
                    .map(|row| match self.screen {
                        Screen::Night => row.child(self.night(cx)),
                        Screen::Trend => row.child(self.trend_screen(cx)),
                    }),
            )
    }
}

impl NightView {
    /// The two-way switch in the title bar: one night, or every night at once.
    fn screen_switch(&self, cx: &mut Context<'_, Self>) -> Div {
        let button = |screen: Screen, label: &'static str, cx: &mut Context<'_, Self>| {
            let chosen = self.screen == screen;
            div()
                .id(SharedString::from(match screen {
                    Screen::Night => "screen-night",
                    Screen::Trend => "screen-trend",
                }))
                .test_support()
                .px(px(10.0))
                .py(px(3.0))
                .rounded(px(3.0))
                .cursor_pointer()
                .text_size(px(11.5))
                .when(chosen, |item| {
                    item.bg(cx.theme().popover)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(cx.theme().foreground)
                })
                .when(!chosen, |item| {
                    item.text_color(cx.theme().muted_foreground)
                        .hover(|item| item.text_color(cx.theme().foreground))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.go_to(screen, cx)))
                .child(label)
        };
        div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .p(px(2.0))
            .rounded(px(5.0))
            .bg(cx.theme().secondary)
            .child(button(Screen::Night, tr!("Night", "Nacht"), cx))
            .child(button(Screen::Trend, tr!("Trend", "Verlauf"), cx))
    }

    fn title_bar(&self, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let hint = match self.screen {
            Screen::Night => tr!(
                "scroll zooms · drag pans · double-click shows the whole night",
                "Scrollen zoomt · Ziehen verschiebt · Doppelklick zeigt die ganze Nacht"
            ),
            Screen::Trend => tr!(
                "point at a night to read it · click one to open it",
                "Auf eine Nacht zeigen, um sie zu lesen · anklicken, um sie zu öffnen"
            ),
        };
        div()
            .h(px(44.0))
            .flex_none()
            .pl(px(if cfg!(target_os = "macos") { 84.0 } else { 16.0 }))
            .pr(px(16.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .border_b_1()
            .border_color(cx.theme().title_bar_border)
            .bg(cx.theme().title_bar)
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Ratz"),
            )
            .when(self.demo, |row| {
                row.child(
                    div()
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(3.0))
                        .bg(cx.theme().secondary)
                        .text_size(px(10.5))
                        .text_color(cx.theme().muted_foreground)
                        .child(tr!("demonstration data", "Beispieldaten")),
                )
            })
            .child(self.screen_switch(cx))
            .child(div().flex_1())
            .when(
                self.screen == Screen::Night && self.model.is_some() && !self.view.whole_night(),
                |row| {
                    row.child(
                        div()
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded(px(3.0))
                            .bg(cx.theme().secondary)
                            .text_size(px(10.5))
                            .child(if crate::i18n::german() {
                                format!("Ausschnitt {}", fmt::minutes(self.view.window() / 60.0))
                            } else {
                                format!("showing {}", fmt::minutes(self.view.window() / 60.0))
                            }),
                    )
                },
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(cx.theme().muted_foreground)
                    .child(hint),
            )
    }

    /// The night list, newest first, grouped by month.
    fn nights(&self, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let mut children: Vec<AnyElement> = Vec::new();
        let mut month: Option<String> = None;
        for row in &self.rows {
            if month.as_deref() != Some(row.month.as_str()) {
                month = Some(row.month.clone());
                children.push(
                    div()
                        .px(px(14.0))
                        .pt(px(14.0))
                        .pb(px(5.0))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(cx.theme().muted_foreground)
                        .child(row.month.clone())
                        .into_any_element(),
                );
            }
            children.push(self.night_row(row, &palette, cx).into_any_element());
        }
        div()
            .w(px(230.0))
            .flex_none()
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .bg(cx.theme().sidebar)
            .child(
                div()
                    .id("nights")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .pb(px(12.0))
                    .children(children),
            )
    }

    fn night_row(
        &self,
        row: &NightRow,
        palette: &Palette,
        cx: &mut Context<'_, Self>,
    ) -> Stateful<Div> {
        let selected = self.selected == Some(row.date);
        let date = row.date;
        // A night that exists only as device statistics stays selectable, but quieter.
        let strength = if row.raw { 1.0 } else { 0.48 };
        let bar = (row.events_per_hour / 30.0).clamp(0.0, 1.0) as f32;
        div()
            .id(SharedString::from(row.date.to_string()))
            .px(px(14.0))
            .py(px(6.0))
            .cursor_pointer()
            .when(selected, |item| item.bg(cx.theme().selection))
            .when(!selected, |item| item.hover(|item| item.bg(cx.theme().list_hover)))
            .on_click(cx.listener(move |this, _, _, cx| this.select(date, cx)))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.5))
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(theme::with_alpha(cx.theme().foreground, strength))
                            .child(row.label.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(theme::with_alpha(cx.theme().muted_foreground, strength))
                            .child(fmt::hours(row.hours)),
                    ),
            )
            .child(
                div()
                    .mt(px(3.0))
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .child(
                        div()
                            .w(px(30.0))
                            .text_size(px(11.0))
                            .text_color(theme::with_alpha(cx.theme().foreground, strength * 0.9))
                            .child(fmt::number(row.events_per_hour, 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h(px(3.0))
                            .rounded(px(1.0))
                            .bg(theme::with_alpha(cx.theme().muted_foreground, 0.18))
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui_kit::relative(bar))
                                    .rounded(px(1.0))
                                    // Grey: this bar counts every event, not one of the columns.
                                    .bg(theme::with_alpha(cx.theme().muted_foreground, strength * 0.7)),
                            ),
                    )
                    .child(source_dots(row, palette, strength)),
            )
    }

    /// Everything to the right of the list.
    fn night(&self, cx: &mut Context<'_, Self>) -> AnyElement {
        let palette = Palette::of(cx);
        let Some(model) = self.model.clone() else {
            return div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(cx.theme().muted_foreground)
                        .child(match &self.failed {
                            Some(reason) => reason.clone(),
                            None => tr!("Reading the night…", "Nacht wird gelesen …").into(),
                        }),
                )
                .into_any_element();
        };
        div()
            .id("night")
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .child(self.header(&model, cx))
            .child(self.brief(&model, cx))
            .child(self.tiles(&model, cx))
            .map(|column| {
                if model.curves {
                    column
                        .child(self.lane_switches(&model, cx))
                        .child(self.readout(&model, &palette, cx))
                        .child(
                            div()
                                .id("chart")
                                .test_support()
                                // The chart owns the wheel over it: without this the pane
                                // behind it scrolls at the same time and zooming walks the
                                // whole page up and down.
                                .occlude()
                                .flex_1()
                                // The chart is the point of the window: it keeps this much even
                                // when the window is at its smallest, and what is under it
                                // scrolls instead.
                                .min_h(px(chart::wanted_height(&model.lanes)))
                                .mx(px(18.0))
                                .bg(palette.surface)
                                .border_1()
                                .border_color(cx.theme().border)
                                .cursor_crosshair()
                                .on_mouse_move(cx.listener(Self::on_move))
                                .on_mouse_down(MouseButton::Left, cx.listener(Self::on_down))
                                .on_mouse_up(MouseButton::Left, cx.listener(Self::on_up))
                                .on_scroll_wheel(cx.listener(Self::on_scroll))
                                .child(chart::chart(
                                    Scene {
                                        model: model.clone(),
                                        view: self.view,
                                        cursor: self.cursor,
                                    },
                                    Rc::clone(&self.geometry),
                                )),
                        )
                } else {
                    // No curves on the card for this night: the few figures it does have, and
                    // no empty chart box pretending there is more.
                    column.child(self.device_only(&model, cx))
                }
            })
            .child(self.details(&model, cx))
            .into_any_element()
    }

    /// "Verlauf": every night on one date axis, with a before-and-after panel under it.
    fn trend_screen(&self, cx: &mut Context<'_, Self>) -> Div {
        let palette = Palette::of(cx);
        let Some(trend) = self.trend.clone() else {
            return div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(cx.theme().muted_foreground)
                        .child(match &self.failed {
                            Some(reason) => reason.clone(),
                            None => {
                                tr!("Reading every night…", "Alle Nächte werden gelesen …").into()
                            }
                        }),
                );
        };
        let hover_line = self
            .trend_hover
            .and_then(|date| trend_view::night_line(&trend, date));
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .px(px(18.0))
                    .pt(px(14.0))
                    .pb(px(6.0))
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(
                        div()
                            .text_size(px(19.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if crate::i18n::german() {
                                format!("{} im Verlauf", fmt::nights(trend.nights.len()))
                            } else {
                                format!("{} over time", fmt::nights(trend.nights.len()))
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(cx.theme().muted_foreground)
                            .child(tr!(
                                "one dot per night: events an hour, with the middle value of \
                                 each night and the thirteen before it",
                                "ein Punkt je Nacht: Ereignisse je Stunde, dazu der mittlere \
                                 Wert aus je vierzehn Nächten"
                            )),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .h(px(22.0))
                    .px(px(18.0))
                    .flex()
                    .items_center()
                    .text_size(px(11.0))
                    .child(match hover_line {
                        Some(line) => div().child(line),
                        None => div()
                            .text_color(cx.theme().muted_foreground)
                            .child(trend_legend(&palette, cx)),
                    }),
            )
            .child(
                div()
                    .id("trend")
                    .test_support()
                    .flex_1()
                    .min_h(px(180.0))
                    .mx(px(18.0))
                    .bg(palette.surface)
                    .border_1()
                    .border_color(cx.theme().border)
                    .cursor_pointer()
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                        let over = this
                            .trend_geometry
                            .borrow()
                            .as_ref()
                            .and_then(|g| g.night_at(event.position));
                        if over != this.trend_hover {
                            this.trend_hover = over;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            this.focus.focus(window, cx);
                            let over = this
                                .trend_geometry
                                .borrow()
                                .as_ref()
                                .and_then(|g| g.night_at(event.position));
                            // The axis has one step per day, and a night may be missing from it;
                            // the nearest night that exists is what the click meant.
                            if let Some(date) = over.and_then(|date| this.nearest_night(date)) {
                                this.go_to(Screen::Night, cx);
                                this.select(date, cx);
                            }
                        }),
                    )
                    .child(trend_view::chart(
                        trend_view::TrendScene {
                            trend: trend.clone(),
                            hover: self.trend_hover,
                            selected: self.selected,
                        },
                        Rc::clone(&self.trend_geometry),
                    )),
            )
            .child(self.compare_panel(&trend, cx))
    }

    /// The night nearest a date that is actually in the list.
    fn nearest_night(&self, date: NaiveDate) -> Option<NaiveDate> {
        self.rows
            .iter()
            .min_by_key(|row| (row.date - date).num_days().abs())
            .map(|row| row.date)
    }

    /// Before and after: pick a settings change and read what the core makes of it.
    fn compare_panel(&self, trend: &ratz_core::Trend, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let lines = self.comparison.as_ref().map(|(comparison, before, after)| {
            trend_view::comparison_lines(comparison, *before, *after)
        });
        div()
            .id("compare")
            .flex_none()
            .max_h(px(if self.compact { 120.0 } else { 150.0 }))
            .overflow_y_scroll()
            .px(px(18.0))
            .pt(px(12.0))
            .pb(px(14.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(cx.theme().muted_foreground)
                    .child(tr!("BEFORE AND AFTER", "DAVOR UND DANACH")),
            )
            .when(trend.changes.is_empty(), |panel| {
                panel.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(cx.theme().muted_foreground)
                        .child(tr!(
                            "The settings did not change over these nights, so there is nothing \
                             to compare across.",
                            "Über diese Nächte hinweg wurden die Einstellungen nicht geändert; \
                             es gibt also nichts zu vergleichen."
                        )),
                )
            })
            .when(!trend.changes.is_empty(), |panel| {
                panel
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(5.0))
                            .children(trend.changes.iter().enumerate().map(|(index, change)| {
                                let chosen = self.compare_pick == Some(index);
                                div()
                                    .id(SharedString::from(format!("change-{index}")))
                                    .test_support()
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(3.0))
                                    .cursor_pointer()
                                    .border_1()
                                    .text_size(px(10.5))
                                    .when(chosen, |item| {
                                        item.bg(cx.theme().secondary)
                                            .border_color(cx.theme().border)
                                    })
                                    .when(!chosen, |item| {
                                        item.border_color(theme::with_alpha(
                                            cx.theme().border,
                                            0.6,
                                        ))
                                        .text_color(cx.theme().muted_foreground)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.pick_change(index, cx)
                                    }))
                                    .child(format!(
                                        "{} · {}",
                                        fmt::night_label(change.date),
                                        change.label
                                    ))
                            })),
                    )
                    .when_some(lines, |panel, lines| {
                        panel.child(
                            div()
                                .max_w(px(860.0))
                                .flex()
                                .flex_col()
                                .gap(px(1.0))
                                .text_size(px(12.0))
                                .line_height(px(17.0))
                                .children(lines.into_iter().map(|line| div().child(line))),
                        )
                    })
            })
    }

    /// "Die Nacht in Kürze": the sentences the core wrote, directly under the title.
    fn brief(&self, model: &NightModel, cx: &mut Context<'_, Self>) -> Div {
        let sentences = model.brief.clone();
        div()
            .flex_none()
            .when(!sentences.is_empty(), |block| {
                block
                    .px(px(18.0))
                    .pb(px(if self.compact { 7.0 } else { 14.0 }))
                    .flex()
                    .flex_col()
                    .gap(px(if self.compact { 1.0 } else { 3.0 }))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().muted_foreground)
                            .child(tr!("THE NIGHT IN BRIEF", "DIE NACHT IN KÜRZE")),
                    )
                    .children(sentences.into_iter().map(|sentence| {
                        div()
                            .max_w(px(900.0))
                            .text_size(px(if self.compact { 11.5 } else { 13.0 }))
                            .line_height(px(if self.compact { 15.0 } else { 20.0 }))
                            .child(sentence)
                    }))
            })
    }

    /// The switches for the three lanes that are off by default. A switch whose lane this night
    /// has nothing for says so, rather than quietly adding an empty lane.
    fn lane_switches(&self, model: &NightModel, cx: &mut Context<'_, Self>) -> Div {
        let switch = |extra: Extra, cx: &mut Context<'_, Self>| {
            let on = self.state.shows(extra);
            let nothing_there = model
                .lanes
                .iter()
                .find(|lane| lane.key == LaneKey::of(extra))
                .is_some_and(|lane| lane.empty.is_some());
            div()
                .id(SharedString::from(format!("lane-{}", extra.key())))
                .test_support()
                .px(px(8.0))
                .py(px(2.0))
                .rounded(px(3.0))
                .cursor_pointer()
                .border_1()
                .text_size(px(10.5))
                .when(on, |item| {
                    item.bg(cx.theme().secondary)
                        .border_color(cx.theme().border)
                        .text_color(cx.theme().foreground)
                })
                .when(!on, |item| {
                    item.border_color(theme::with_alpha(cx.theme().border, 0.6))
                        .text_color(cx.theme().muted_foreground)
                        .hover(|item| item.text_color(cx.theme().foreground))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_extra(extra, cx)))
                .child(if nothing_there && crate::i18n::german() {
                    format!("{} (nichts dazu)", extra.title())
                } else if nothing_there {
                    format!("{} (nothing for it)", extra.title())
                } else {
                    extra.title().to_string()
                })
        };
        div()
            .flex_none()
            .px(px(18.0))
            .pb(px(if self.compact { 5.0 } else { 8.0 }))
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(cx.theme().muted_foreground)
                    .child(tr!("More tracks", "Weitere Spuren")),
            )
            .children(Extra::ALL.map(|extra| switch(extra, cx)))
    }

    /// A night the card holds no curves for: the few figures there are, and nothing else.
    fn device_only(&self, model: &NightModel, cx: &mut Context<'_, Self>) -> Div {
        div()
            .flex_none()
            .mx(px(18.0))
            .mb(px(14.0))
            .p(px(14.0))
            .rounded(px(5.0))
            .bg(cx.theme().sidebar)
            .border_1()
            .border_color(cx.theme().border)
            .flex()
            .flex_col()
            .gap(px(6.0))
            .children(model.device_rows.iter().map(|(label, value)| {
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(
                        div()
                            .w(px(150.0))
                            .text_size(px(11.5))
                            .text_color(cx.theme().muted_foreground)
                            .child(label.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .child(value.clone()),
                    )
            }))
    }

    /// The two tables of device jargon, folded away until somebody asks for them.
    fn details(&self, model: &NightModel, cx: &mut Context<'_, Self>) -> Div {
        if model.stage_rows.is_empty() && model.kind_counts.is_empty() {
            return div().flex_none();
        }
        let open = self.state.details_open();
        div()
            .flex_none()
            .px(px(18.0))
            .pb(px(14.0))
            .flex()
            .flex_col()
            .child(
                div()
                    .id("details")
                    .test_support()
                    .py(px(6.0))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(11.0))
                    .text_color(cx.theme().muted_foreground)
                    .hover(|item| item.text_color(cx.theme().foreground))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.toggle_details();
                        cx.notify();
                    }))
                    .child(if open { "▾" } else { "▸" })
                    .child(tr!("Details", "Details")),
            )
            .when(open, |section| section.child(self.tables(model, cx)))
    }

    fn header(&self, model: &NightModel, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let mut line = vec![model.settings.clone()];
        if let Some(note) = &model.clock_note {
            line.push(note.clone());
        }
        div()
            .flex_none()
            .px(px(18.0))
            .pt(px(if self.compact { 9.0 } else { 14.0 }))
            .pb(px(if self.compact { 5.0 } else { 10.0 }))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .text_size(px(if self.compact { 16.0 } else { 19.0 }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(model.title.clone()),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(cx.theme().muted_foreground)
                    .child(line.join("  ·  ")),
            )

    }

    fn tiles(&self, model: &NightModel, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let compact = self.compact;
        let (big, label, second, pad) = if compact {
            (14.0, 9.0, 8.5, 7.0)
        } else {
            (19.0, 10.5, 10.0, 12.0)
        };
        let tiles = model.tiles.iter().map(|tile| {
            div()
                .flex_1()
                .min_w_0()
                .px(px(pad))
                .py(px(if compact { 5.0 } else { 9.0 }))
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().sidebar)
                .flex()
                .flex_col()
                .gap(px(1.0))
                .child(
                    div()
                        .text_size(px(if tile.missing { big - 6.0 } else { big }))
                        .font_weight(if tile.missing {
                            FontWeight::NORMAL
                        } else {
                            FontWeight::SEMIBOLD
                        })
                        .text_color(if tile.missing {
                            cx.theme().muted_foreground
                        } else {
                            cx.theme().foreground
                        })
                        .child(tile.value.clone()),
                )
                .child(
                    div()
                        .text_size(px(label))
                        .text_color(cx.theme().muted_foreground)
                        .child(tile.label.clone()),
                )
                .when_some(tile.second.clone(), |column, text| {
                    column.child(
                        div()
                            .text_size(px(second))
                            .line_height(px(second + 3.0))
                            .text_color(theme::with_alpha(cx.theme().muted_foreground, 0.8))
                            .child(text),
                    )
                })
                .when_some(tile.third.clone(), |column, text| {
                    column.child(
                        div()
                            .mt(px(2.0))
                            .text_size(px(second - 0.5))
                            .text_color(theme::with_alpha(cx.theme().muted_foreground, 0.62))
                            .child(text),
                    )
                })
        });
        div()
            .flex_none()
            // No fixed height: a second line that has to wrap must be allowed to, and the
            // longest of them — the share of the night at the upper pressure limit — does at
            // the smallest window size. A minimum keeps the row from jumping between nights.
            .min_h(px(if compact { 76.0 } else { 112.0 }))
            .px(px(18.0))
            .pb(px(if compact { 6.0 } else { 10.0 }))
            .flex()
            .items_stretch()
            .gap(px(if compact { 6.0 } else { 8.0 }))
            .children(tiles)
    }

    /// The strip over the chart: where the crosshair stands and what every lane reads there.
    fn readout(&self, model: &NightModel, palette: &Palette, cx: &mut Context<'_, Self>) -> Div {
        let mut items: Vec<AnyElement> = Vec::new();
        let tolerance = self
            .layout()
            .map_or(30.0, |g| (g.seconds_per_pixel(&self.view) * 2.0).max(2.0));
        if let Some(at) = self.cursor
            && let Some(stamp) = chart::local(at, model.tz)
        {
            items.push(
                div()
                    .w(px(76.0))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .child(fmt::clock_seconds(stamp))
                    .into_any_element(),
            );
            for lane in &model.lanes {
                if lane.empty.is_some() {
                    continue;
                }
                match lane.kind {
                    LaneKind::Stages => {
                        let stage = lane
                            .stages
                            .iter()
                            .find(|span| at >= span.from && at < span.to)
                            .map(|span| span.stage);
                        if let Some(stage) = stage {
                            let name = if self.compact { "" } else { lane.title };
                            items.push(
                                chip(name, &stage_name(Some(stage)), palette.stages[3], cx)
                                    .into_any_element(),
                            );
                        }
                    }
                    _ => {
                        for series in &lane.series {
                            let Some(value) = series.samples.value_at(at, tolerance) else {
                                continue;
                            };
                            let name = match series.name {
                                Some(name) if lane.series.len() > 1 => {
                                    format!("{} {name}", lane.title)
                                }
                                _ => lane.title.to_string(),
                            };
                            let text = if lane.unit.is_empty() {
                                fmt::number(value, lane.decimals)
                            } else {
                                format!("{} {}", fmt::number(value, lane.decimals), lane.unit)
                            };
                            // In a small window there is no room for nine names as well as
                            // nine values; the dot and the lane's own legend say which is
                            // which, so the name goes and nothing runs off the edge.
                            let name = if self.compact { String::new() } else { name };
                            items.push(
                                chip(&name, &text, palette.ink(series.ink), cx).into_any_element(),
                            );
                            if series.shape == Shape::Bars {
                                break;
                            }
                        }
                    }
                }
            }
        }
        let picked = self.picked.clone().and_then(|(name, from, length)| {
            let stamp = chart::local(from, model.tz)?;
            Some(format!(
                "{name} · {} · {}",
                fmt::clock_seconds(stamp),
                fmt::duration(length)
            ))
        });
        div()
            .flex_none()
            .h(px(if self.compact { 20.0 } else { 26.0 }))
            .mx(px(18.0))
            .flex()
            .items_center()
            .gap(px(if self.compact { 7.0 } else { 10.0 }))
            .overflow_hidden()
            .text_size(px(11.0))
            .when(items.is_empty() && picked.is_none(), |strip| {
                strip.child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr!(
                            "Point at the chart to read the values at that moment.",
                            "Mit dem Zeiger über das Diagramm fahren, um die Werte zu lesen."
                        )),
                )
            })
            .children(items)
            .when_some(picked, |strip, text| {
                strip.child(
                    div()
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(3.0))
                        .bg(cx.theme().secondary)
                        .text_size(px(10.5))
                        .child(text),
                )
            })
    }

    /// The two small tables under the chart.
    fn tables(&self, model: &NightModel, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let head = |text: &str| {
            div()
                .text_size(px(10.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(cx.theme().muted_foreground)
                .child(text.to_owned())
        };
        let cell = |text: String, width: f32, muted: bool| {
            div()
                .w(px(width))
                .text_size(px(11.0))
                .text_color(if muted {
                    cx.theme().muted_foreground
                } else {
                    cx.theme().foreground
                })
                .child(text)
        };
        let stage_rows = model.stage_rows.iter().map(|row| {
            div()
                .flex()
                .gap(px(10.0))
                .child(cell(row.stage.clone(), 70.0, false))
                .child(cell(fmt::minutes(row.minutes as f64), 74.0, true))
                .child(cell(row.events.to_string(), 44.0, true))
                .child(cell(fmt::number(row.per_hour, 1), 44.0, true))
        });
        let kinds = model.kind_counts.iter().take(9).map(|(name, count)| {
            div()
                .flex()
                .gap(px(10.0))
                .child(cell(name.clone(), 190.0, false))
                .child(cell(count.to_string(), 44.0, true))
        });
        div()
            .id("tables")
            .flex_none()
            // In a short window the chart keeps its height and these two scroll instead.
            .max_h(px(if self.compact { 132.0 } else { 220.0 }))
            .overflow_y_scroll()
            .px(px(18.0))
            .pt(px(12.0))
            .pb(px(14.0))
            .flex()
            .gap(px(40.0))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(head(tr!(
                        "Events per sleep stage",
                        "Ereignisse je Schlafphase"
                    )))
                    .child(
                        div()
                            .flex()
                            .gap(px(10.0))
                            .child(head_cell(tr!("stage", "Phase"), 70.0, cx))
                            .child(head_cell(tr!("minutes", "Minuten"), 74.0, cx))
                            .child(head_cell(tr!("events", "Anzahl"), 44.0, cx))
                            .child(head_cell(tr!("per hour", "pro h"), 44.0, cx)),
                    )
                    .children(stage_rows),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(head(tr!("Event kinds", "Ereignisarten")))
                    .child(
                        div()
                            .flex()
                            .gap(px(10.0))
                            .child(head_cell(tr!("kind", "Art"), 190.0, cx))
                            .child(head_cell(tr!("count", "Anzahl"), 44.0, cx)),
                    )
                    .children(kinds),
            )
    }
}

fn head_cell(text: &str, width: f32, cx: &App) -> Div {
    div()
        .w(px(width))
        .text_size(px(10.0))
        .text_color(theme::with_alpha(cx.theme().muted_foreground, 0.8))
        .child(text.to_owned())
}

/// One reading in the strip over the chart: a coloured dot, the lane's name and the value. An
/// empty name leaves the dot and the value, for a window with no room for both.
fn chip(name: &str, value: &str, colour: Hsla, cx: &App) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(5.0))
        .child(div().size(px(6.0)).rounded(px(3.0)).bg(colour))
        .when(!name.is_empty(), |chip| {
            chip.child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child(name.to_owned()),
            )
        })
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .child(value.to_owned()),
        )
}

/// What the dots and the line in the trend mean, in words.
fn trend_legend(palette: &Palette, cx: &App) -> String {
    let _ = (palette, cx);
    tr!(
        "hollow dots are nights the card holds no curves for · the line is the middle value of \
         fourteen nights · the hairline marks 5 · blue marks the nights with the ring, violet \
         those with the mat",
        "hohle Punkte sind Nächte ohne Kurven auf der Karte · die Linie ist der mittlere Wert \
         aus vierzehn Nächten · die feine Linie markiert 5 · blau sind Nächte mit Ring, \
         violett mit Matte"
    )
    .to_string()
}

/// Three dots for the three sources, filled when that source has something for the night.
fn source_dots(row: &NightRow, palette: &Palette, strength: f32) -> Div {
    let dot = |on: bool, colour: Hsla| {
        div().size(px(5.0)).rounded(px(2.5)).bg(if on {
            theme::with_alpha(colour, strength)
        } else {
            theme::with_alpha(palette.faint, 0.3)
        })
    };
    div()
        .flex()
        .gap(px(3.0))
        .child(dot(row.cpap, palette.signal))
        .child(dot(row.ring, palette.oxygen))
        .child(dot(row.mat, palette.stages[3]))
}
