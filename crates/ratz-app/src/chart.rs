// Ratz, GPL-3.0-only. See LICENSE.
//! The chart: stacked lanes on one shared time axis in real local time.
//!
//! Every lane is drawn from a min/max envelope of exactly the visible range at the width of the
//! plot, so a whole night and two minutes of breathing cost the same to draw. Lanes with no
//! data collapse to one line of text and give their room to the others.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use chrono::NaiveDateTime;
use chrono_tz::Tz;
use gpui_kit::{
    App, Bounds, ContentMask, FontFeatures, FontWeight, Hsla, IntoElement, PathBuilder, Pixels,
    Point, SharedString, Styled as _, TextAlign, TextRun, Window, canvas, fill, font, point, px,
    size,
};
use ratz_core::timeline::Bucket;

use crate::fmt;
use crate::model::{Lane, LaneKind, NightModel, Shape, stage_depth};
use crate::theme::{self, Palette};
use crate::tr;
use crate::viewport::{Seconds, Viewport, time_step};

/// Room on the left for the lane names and their scale values, in two columns so a name and a
/// number can never land on top of each other.
const GUTTER: f32 = 152.0;
/// Where the names end, measured back from the plot.
const NAME_COLUMN: f32 = 46.0;
/// Room on the right, so the last clock label and the guide labels are not cut off.
const RIGHT: f32 = 46.0;
/// The strip under the lanes that carries the clock.
const AXIS: f32 = 20.0;
const TOP: f32 = 8.0;
/// Between two lanes.
const GAP: f32 = 9.0;
/// A lane with no data is one line of text this tall.
const COLLAPSED: f32 = 17.0;
/// From this row height on, a stage row can carry its name.
const STAGE_LABEL_FROM: f32 = 11.0;
/// How tall the bracket over the densest hour is, which is also how far from the top of the
/// event lane a click still counts as a click on it.
pub const BRACKET_HEIGHT: f32 = 10.0;
/// From this lane height on, the colour chips fit under the lane's name.
const LEGEND_FROM: f32 = 40.0;

/// The height the chart needs for these lanes to stay readable: every open lane at the height
/// it asks for — enough for its name, its scale and its colour chips — plus the gaps, the
/// clock strip and the room the brackets sit in.
///
/// The window gives the chart this much and lets everything to the right of the night list
/// scroll instead of squeezing the lanes into something nobody can read.
pub fn wanted_height(lanes: &[Lane]) -> f32 {
    let open: f32 = lanes
        .iter()
        .filter(|lane| lane.empty.is_none())
        .map(|lane| lane.min_height.max(22.0))
        .sum();
    let collapsed = lanes.iter().filter(|lane| lane.empty.is_some()).count() as f32 * COLLAPSED;
    let gaps = (lanes.len() as f32 - 1.0).max(0.0) * GAP;
    (open + collapsed + gaps + TOP + AXIS + BRACKET_HEIGHT).max(230.0)
}

/// Where every lane sits after the layout, so the mouse can be mapped back onto the data.
#[derive(Debug, Clone)]
pub struct Geometry {
    /// The drawing area of the lanes: right of the gutter, above the clock.
    pub plot: Bounds<Pixels>,
    /// One box per lane of the model, in the same order.
    pub lanes: Vec<LaneBox>,
}

#[derive(Debug, Clone, Copy)]
pub struct LaneBox {
    pub top: f32,
    pub height: f32,
    pub collapsed: bool,
}

impl LaneBox {
    /// Where a value of a lane sits inside this box.
    fn y_of(&self, value: f64, y: (f64, f64)) -> f32 {
        let fraction = if y.1 > y.0 {
            ((value - y.0) / (y.1 - y.0)) as f32
        } else {
            0.5
        };
        self.top + self.height * (1.0 - fraction.clamp(0.0, 1.0))
    }
}

impl Geometry {
    fn new(bounds: Bounds<Pixels>, lanes: &[Lane]) -> Geometry {
        let left = f32::from(bounds.origin.x) + GUTTER;
        let top = f32::from(bounds.origin.y) + TOP;
        let width = (f32::from(bounds.size.width) - GUTTER - RIGHT).max(1.0);
        let height = (f32::from(bounds.size.height) - TOP - AXIS).max(1.0);

        let collapsed =
            lanes.iter().filter(|lane| lane.empty.is_some()).count() as f32 * (COLLAPSED + GAP);
        let weights: f32 = lanes
            .iter()
            .filter(|lane| lane.empty.is_none())
            .map(|lane| lane.weight)
            .sum();
        let open = lanes.iter().filter(|lane| lane.empty.is_none()).count() as f32;
        let room = height - collapsed - (open - 1.0).max(0.0) * GAP;
        let even = room / weights.max(1e-6);
        // Lanes that would fall under the height they need to stay readable take that height
        // first; the rest share what is left, by weight.
        let short: f32 = lanes
            .iter()
            .filter(|lane| lane.empty.is_none() && lane.weight * even < lane.min_height)
            .map(|lane| lane.min_height)
            .sum();
        let elastic: f32 = lanes
            .iter()
            .filter(|lane| lane.empty.is_none() && lane.weight * even >= lane.min_height)
            .map(|lane| lane.weight)
            .sum();
        // In a window too short for all of that, every lane simply shrinks: a cramped chart is
        // better than one drawn over the tables under it.
        let cramped = room <= short || elastic <= 0.0;
        let per_weight = if cramped { even } else { (room - short) / elastic };

        let mut boxes = Vec::with_capacity(lanes.len());
        let mut y = top;
        for lane in lanes {
            let wanted = lane.weight * per_weight;
            let lane_height = match lane.empty {
                Some(_) => COLLAPSED,
                None if cramped => wanted.max(6.0),
                None => wanted.max(lane.min_height).max(18.0),
            };
            boxes.push(LaneBox {
                top: y,
                height: lane_height,
                collapsed: lane.empty.is_some(),
            });
            y += lane_height + GAP;
        }
        Geometry {
            plot: Bounds::new(point(px(left), px(top)), size(px(width), px(height))),
            lanes: boxes,
        }
    }

    pub fn left(&self) -> f32 {
        f32::from(self.plot.origin.x)
    }

    pub fn width(&self) -> f32 {
        f32::from(self.plot.size.width)
    }

    /// Where a time sits on screen.
    pub fn x_of(&self, at: Seconds, view: &Viewport) -> f32 {
        self.left() + (view.fraction_of(at) as f32) * self.width()
    }

    /// The time under a screen position.
    pub fn time_of(&self, x: Pixels, view: &Viewport) -> Seconds {
        view.time_at(f64::from((f32::from(x) - self.left()) / self.width()))
    }

    /// Whether a position is over the plot.
    pub fn holds(&self, position: Point<Pixels>) -> bool {
        position.x >= self.plot.left()
            && position.x <= self.plot.right()
            && position.y >= self.plot.top()
            && position.y <= self.plot.bottom()
    }

    /// How far into the window a position sits, 0 to 1.
    pub fn fraction_of(&self, x: Pixels) -> f64 {
        f64::from(((f32::from(x) - self.left()) / self.width()).clamp(0.0, 1.0))
    }

    /// How many seconds one pixel covers.
    pub fn seconds_per_pixel(&self, view: &Viewport) -> f64 {
        view.window() / f64::from(self.width().max(1.0))
    }
}

/// Everything one paint of the chart needs.
#[derive(Clone)]
pub struct Scene {
    pub model: Rc<NightModel>,
    pub view: Viewport,
    /// Where the crosshair stands, in unix seconds.
    pub cursor: Option<Seconds>,
}

/// The chart element. `geometry` receives the layout so the mouse handlers can use it.
pub fn chart(scene: Scene, geometry: Rc<RefCell<Option<Geometry>>>) -> impl IntoElement {
    let lanes: Arc<Vec<Lane>> = Arc::new(scene.model.lanes.clone());
    canvas(
        move |bounds, _, _| {
            let found = Geometry::new(bounds, &lanes);
            *geometry.borrow_mut() = Some(found.clone());
            found
        },
        move |_, found, window, cx| paint(&scene, &found, window, cx),
    )
    .size_full()
}

/// A unix second as the wall clock of the night's time zone.
pub fn local(at: Seconds, tz: Tz) -> Option<NaiveDateTime> {
    chrono::DateTime::from_timestamp(at as i64, 0).map(|utc| utc.with_timezone(&tz).naive_local())
}

fn paint(scene: &Scene, g: &Geometry, window: &mut Window, cx: &mut App) {
    let started = std::time::Instant::now();
    paint_lanes(scene, g, window, cx);
    if crate::view::trace() {
        eprintln!(
            "ratz: paint {:?} ({} s wide)",
            started.elapsed(),
            scene.view.window() as i64
        );
    }
}

fn paint_lanes(scene: &Scene, g: &Geometry, window: &mut Window, cx: &mut App) {
    let palette = Palette::of(cx);
    let family: SharedString = {
        use gpui_kit::component::ActiveTheme as _;
        cx.theme().font_family.clone()
    };
    let hairline = (1.0 / window.scale_factor()).max(0.5);

    // A night with no curves at all has no real times to put on an axis; a clock drawn over a
    // made-up span would claim the night ran from one hour to another.
    if scene.model.lanes.iter().any(|lane| lane.empty.is_none()) {
        paint_time_grid(scene, g, &palette, hairline, window, cx, &family);
    }
    for (index, lane) in scene.model.lanes.iter().enumerate() {
        let Some(area) = g.lanes.get(index).copied() else {
            continue;
        };
        if lane.empty.is_some() {
            paint_collapsed(lane, g, area, &palette, window, cx, &family);
        } else {
            paint_lane(scene, lane, g, area, &palette, hairline, window, cx, &family);
        }
    }
    paint_cursor(scene, g, &palette, hairline, window);
}

/// The clock under the lanes and the vertical grid behind them.
fn paint_time_grid(
    scene: &Scene,
    g: &Geometry,
    palette: &Palette,
    hairline: f32,
    window: &mut Window,
    cx: &mut App,
    family: &SharedString,
) {
    let target = f64::from(g.width() / 120.0).max(3.0);
    let step = time_step(scene.view.window(), target);
    let mut at = (scene.view.from / step).ceil() * step;
    let bottom = f32::from(g.plot.bottom());
    while at <= scene.view.to {
        let x = g.x_of(at, &scene.view).round();
        // A full hour gets the stronger line, so the eye finds its place at any zoom.
        let full_hour = at.rem_euclid(3600.0) < 1.0;
        window.paint_quad(fill(
            Bounds::new(
                point(px(x), g.plot.top()),
                size(px(hairline), px(bottom - f32::from(g.plot.top()))),
            ),
            if full_hour && step < 3600.0 {
                palette.grid_major
            } else {
                palette.grid
            },
        ));
        if let Some(stamp) = local(at, scene.model.tz) {
            draw_text(
                window,
                cx,
                &fmt::axis_time(stamp, scene.view.window()),
                10.5,
                x,
                bottom + 3.0,
                palette.muted,
                TextAlign::Center,
                family,
                FontWeight::NORMAL,
            );
        }
        at += step;
    }
}

fn paint_collapsed(
    lane: &Lane,
    g: &Geometry,
    area: LaneBox,
    palette: &Palette,
    window: &mut Window,
    cx: &mut App,
    family: &SharedString,
) {
    let baseline = area.top + area.height / 2.0 - 7.0;
    draw_text(
        window,
        cx,
        lane.title,
        11.0,
        g.left() - NAME_COLUMN,
        baseline,
        palette.faint,
        TextAlign::Right,
        family,
        FontWeight::MEDIUM,
    );
    if let Some(reason) = &lane.empty {
        draw_text(
            window,
            cx,
            reason,
            11.0,
            g.left() + 2.0,
            baseline,
            palette.faint,
            TextAlign::Left,
            family,
            FontWeight::NORMAL,
        );
    }
}

#[expect(clippy::too_many_arguments, reason = "one paint pass, one argument list")]
fn paint_lane(
    scene: &Scene,
    lane: &Lane,
    g: &Geometry,
    area: LaneBox,
    palette: &Palette,
    hairline: f32,
    window: &mut Window,
    cx: &mut App,
    family: &SharedString,
) {
    let bounds = Bounds::new(
        point(g.plot.origin.x, px(area.top)),
        size(g.plot.size.width, px(area.height)),
    );

    // Time without the mask on, so a gap is not read as a flat line.
    if lane.follows_mask {
        for (from, to) in mask_gaps(&scene.model.mask_on, scene.view.from, scene.view.to) {
            let left = g.x_of(from, &scene.view).max(g.left());
            let right = g.x_of(to, &scene.view).min(g.left() + g.width());
            if right > left {
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(left), px(area.top)),
                        size(px(right - left), px(area.height)),
                    ),
                    palette.mask_off,
                ));
            }
        }
    }

    // What the lane shows at this zoom: the breathing lane swaps its minute volume for the flow
    // waveform once single breaths are wide enough to see.
    let face = lane.face(scene.view.window());

    // The lane's own scale: two or three quiet values. A short lane keeps the grid lines but
    // drops the numbers that would sit on top of each other.
    let mut last_label = f32::INFINITY;
    for tick in face.ticks {
        let y = area.y_of(*tick, face.y).round();
        window.paint_quad(fill(
            Bounds::new(
                point(g.plot.origin.x, px(y)),
                size(g.plot.size.width, px(hairline)),
            ),
            palette.grid,
        ));
        // A lane too short to carry a number keeps its grid lines and drops the labels.
        if area.height < 22.0 || last_label - y < 13.0 {
            continue;
        }
        last_label = y;
        // The label stays inside its own lane, whatever the scale says: otherwise the lowest
        // one of a cramped lane lands on the clock under the chart or on the lane below.
        let label_y = (y - 7.0).clamp(area.top - 1.0, area.top + area.height - 11.0);
        draw_text(
            window,
            cx,
            &fmt::number(*tick, face.decimals),
            10.0,
            g.left() - 8.0,
            label_y,
            palette.faint,
            TextAlign::Right,
            family,
            FontWeight::NORMAL,
        );
    }

    paint_lane_name(lane, &face, g, area, palette, window, cx, family);

    let mask = ContentMask { bounds };
    window.with_content_mask(Some(mask), |window| {
        // Shaded stretches: the oxygen drops.
        for shade in &lane.shades {
            let left = g.x_of(shade.from, &scene.view);
            let right = g.x_of(shade.to, &scene.view).max(left + 1.5);
            if right < g.left() || left > g.left() + g.width() {
                continue;
            }
            window.paint_quad(fill(
                Bounds::new(
                    point(px(left), px(area.top)),
                    size(px(right - left), px(area.height)),
                ),
                theme::with_alpha(palette.oxygen, 0.17),
            ));
        }

        if lane.kind == LaneKind::Stages {
            paint_stages(lane, g, area, scene, palette, window);
        }

        for guide in lane
            .guides
            .iter()
            .filter(|_| !lane.showing_detail(scene.view.window()))
        {
            paint_dashes(
                area.y_of(guide.value, face.y).round(),
                g,
                palette.hairline,
                window,
            );
        }

        // The pale band first: what was measured at the mask, behind what the machine set. It
        // is filled rather than stroked — a stroked envelope of a signal that swings with every
        // breath reads as a hatch, which is exactly the noise this lane was meant to lose.
        let width = g.width().max(1.0) as usize;
        for series in &lane.band {
            let buckets = series
                .samples
                .envelope(scene.view.from, scene.view.to, width);
            paint_band(
                &buckets,
                g,
                scene,
                area,
                face.y,
                theme::with_alpha(palette.ink(series.ink), 0.1),
                window,
            );
        }

        for series in face.series {
            let buckets = series
                .samples
                .envelope(scene.view.from, scene.view.to, width);
            let colour = palette.ink(series.ink);
            match series.shape {
                Shape::Bars => paint_bars(&buckets, g, scene, area, face.y, colour, window),
                Shape::Line => paint_line(&buckets, g, scene, area, face.y, colour, 1.3, window),
                Shape::Thin => paint_line(&buckets, g, scene, area, face.y, colour, 0.9, window),
            }
        }

        if lane.kind == LaneKind::Events {
            paint_marks(lane, g, area, scene, palette, window);
        }
    });

    // The bracket over the densest hour, with its count. Outside the mask, because its label
    // sits above the lane.
    if let Some(bracket) = &lane.bracket {
        paint_bracket(bracket, g, area, scene, palette, window, cx, family);
    }

    // The guide labels sit outside the mask, in the margin on the right. Two guides can be
    // close together — a narrow pressure range puts its minimum and maximum a few pixels
    // apart — so each label is pushed down until it clears the one above it.
    let mut rows: Vec<(f32, &str)> = lane
        .guides
        .iter()
        .filter(|_| !lane.showing_detail(scene.view.window()))
        .map(|guide| (area.y_of(guide.value, face.y) - 7.0, guide.label.as_str()))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut taken = f32::NEG_INFINITY;
    for (y, label) in rows {
        let y = y.max(taken + 11.0);
        taken = y;
        draw_text(
            window,
            cx,
            label,
            9.5,
            g.left() + g.width() + 4.0,
            y,
            palette.faint,
            TextAlign::Left,
            family,
            FontWeight::NORMAL,
        );
    }
}

/// The lane's name, its unit, its note and its colour chips, right-aligned in the gutter.
#[expect(clippy::too_many_arguments, reason = "one paint pass, one argument list")]
fn paint_lane_name(
    lane: &Lane,
    face: &crate::model::LaneFace<'_>,
    g: &Geometry,
    area: LaneBox,
    palette: &Palette,
    window: &mut Window,
    cx: &mut App,
    family: &SharedString,
) {
    // The stage lane names its four rows instead of printing a scale.
    if lane.kind == LaneKind::Stages {
        let row = area.height / 4.0;
        if row >= STAGE_LABEL_FROM {
            let names = [
                tr!("awake", "wach"),
                "REM",
                tr!("light", "leicht"),
                tr!("deep", "tief"),
            ];
            for (depth, name) in names.iter().enumerate() {
                draw_text(
                    window,
                    cx,
                    name,
                    9.0,
                    g.left() - 8.0,
                    area.top + depth as f32 * row + row / 2.0 - 6.0,
                    palette.faint,
                    TextAlign::Right,
                    family,
                    FontWeight::NORMAL,
                );
            }
        }
    }
    let name_x = g.left() - NAME_COLUMN;
    let mut y = area.top - 2.0;
    draw_text(
        window,
        cx,
        face.title,
        11.5,
        name_x,
        y,
        palette.text,
        TextAlign::Right,
        family,
        FontWeight::MEDIUM,
    );
    y += 14.0;
    if !face.unit.is_empty() {
        draw_text(
            window,
            cx,
            face.unit,
            9.5,
            name_x,
            y,
            palette.faint,
            TextAlign::Right,
            family,
            FontWeight::NORMAL,
        );
        y += 12.0;
    }
    if let Some(note) = lane.note
        && area.height > 52.0
    {
        draw_text(
            window,
            cx,
            note,
            9.0,
            name_x,
            y,
            palette.faint,
            TextAlign::Right,
            family,
            FontWeight::NORMAL,
        );
        y += 11.0;
    }
    // The colour chips: a dot and a word per colour the lane uses, so nothing has to be
    // guessed from the colour alone. They only go in when the lane is tall enough for them.
    if !lane.legend.is_empty() && area.height >= LEGEND_FROM {
        let room = ((area.top + area.height - y) / 11.0).floor().max(0.0) as usize;
        for (ink, name) in lane.legend.iter().take(room) {
            draw_text(
                window,
                cx,
                name,
                9.0,
                name_x,
                y,
                palette.faint,
                TextAlign::Right,
                family,
                FontWeight::NORMAL,
            );
            window.paint_quad(
                fill(
                    Bounds::new(point(px(name_x + 3.0), px(y + 3.0)), size(px(5.0), px(5.0))),
                    palette.ink(*ink),
                )
                .corner_radii(gpui_kit::Corners::all(px(2.5))),
            );
            y += 11.0;
        }
    }
}

/// The quiet bracket over the densest hour, with how many of the night's events it holds.
#[expect(clippy::too_many_arguments, reason = "one paint pass, one argument list")]
fn paint_bracket(
    bracket: &crate::model::Bracket,
    g: &Geometry,
    area: LaneBox,
    scene: &Scene,
    palette: &Palette,
    window: &mut Window,
    cx: &mut App,
    family: &SharedString,
) {
    let left = g.x_of(bracket.from, &scene.view).max(g.left());
    let right = g
        .x_of(bracket.to, &scene.view)
        .min(g.left() + g.width());
    if right - left < 6.0 {
        return;
    }
    // Inside the lane, not above it: the lane above must not be painted over.
    let top = area.top + 1.0;
    let colour = theme::with_alpha(palette.muted, 0.55);
    // A flat bracket: one line across the hour with a short tick down at either end.
    window.paint_quad(fill(
        Bounds::new(point(px(left), px(top)), size(px(right - left), px(1.0))),
        colour,
    ));
    for x in [left, right - 1.0] {
        window.paint_quad(fill(
            Bounds::new(point(px(x), px(top)), size(px(1.0), px(5.0))),
            colour,
        ));
    }
    // The label sits on a small plate in the lane's own background, so it stays readable over
    // the marks under it in either theme.
    let middle = (left + right) / 2.0;
    let plate_width = bracket.label.chars().count() as f32 * 5.0 + 10.0;
    window.paint_quad(
        fill(
            Bounds::new(
                point(px(middle - plate_width / 2.0), px(top + 1.0)),
                size(px(plate_width), px(12.0)),
            ),
            palette.surface,
        )
        .corner_radii(gpui_kit::Corners::all(px(2.5))),
    );
    draw_text(
        window,
        cx,
        &bracket.label,
        9.0,
        middle,
        top + 2.0,
        palette.muted,
        TextAlign::Center,
        family,
        FontWeight::NORMAL,
    );
}

/// The hypnogram band: awake at the top, deep sleep at the bottom, one tone ramp.
fn paint_stages(
    lane: &Lane,
    g: &Geometry,
    area: LaneBox,
    scene: &Scene,
    palette: &Palette,
    window: &mut Window,
) {
    let row = area.height / 4.0;
    for span in &lane.stages {
        let Some(depth) = stage_depth(span.stage) else {
            continue;
        };
        let left = g.x_of(span.from, &scene.view).max(g.left());
        let right = g.x_of(span.to, &scene.view).min(g.left() + g.width());
        if right <= left {
            continue;
        }
        window.paint_quad(fill(
            Bounds::new(
                point(px(left), px(area.top + depth as f32 * row + 1.0)),
                size(px(right - left), px((row - 2.0).max(2.0))),
            ),
            palette.stages[depth],
        ));
    }
}

/// Event marks: the apneas and hypopneas on the upper row, the quieter kinds under them.
fn paint_marks(
    lane: &Lane,
    g: &Geometry,
    area: LaneBox,
    scene: &Scene,
    palette: &Palette,
    window: &mut Window,
) {
    let per_pixel = g.seconds_per_pixel(&scene.view);
    for mark in &lane.marks {
        let left = g.x_of(mark.from, &scene.view);
        let right = g.x_of(mark.to, &scene.view);
        if right < g.left() - 2.0 || left > g.left() + g.width() + 2.0 {
            continue;
        }
        // Zoomed out a mark is a tick; zoomed in it is as wide as the event lasted.
        let width = if per_pixel > 2.0 {
            2.0
        } else {
            (right - left).max(2.0)
        };
        // The strip across the top of the lane belongs to the bracket; the marks start under
        // it, so a click on one can never be a click on the other.
        let marks_top = area.top + BRACKET_HEIGHT;
        let marks_height = (area.height - BRACKET_HEIGHT).max(6.0);
        let (top, height) = match mark.row {
            0 => (marks_top, (marks_height * 0.58).max(4.0)),
            _ => (
                marks_top + marks_height * 0.66,
                (marks_height * 0.22).max(3.0),
            ),
        };
        window.paint_quad(fill(
            Bounds::new(point(px(left), px(top)), size(px(width), px(height))),
            theme::with_alpha(palette.ink(mark.ink), if mark.row == 0 { 0.92 } else { 0.6 }),
        ));
    }
}

/// A curve: one vertical min/max segment per pixel column, joined into one path, so a spike
/// survives however far the night is zoomed out and the samples themselves show when zoomed in.
#[expect(clippy::too_many_arguments, reason = "one paint pass, one argument list")]
fn paint_line(
    buckets: &[Bucket],
    g: &Geometry,
    scene: &Scene,
    area: LaneBox,
    y: (f64, f64),
    colour: Hsla,
    weight: f32,
    window: &mut Window,
) {
    if buckets.len() < 2 {
        return;
    }
    let mut path = PathBuilder::stroke(px(weight));
    let mut started = false;
    for bucket in buckets {
        let x = g.x_of(bucket.at, &scene.view);
        let low = area.y_of(bucket.min, y);
        let high = area.y_of(bucket.max, y);
        if started {
            path.line_to(point(px(x), px(low)));
        } else {
            path.move_to(point(px(x), px(low)));
            started = true;
        }
        if (high - low).abs() > 0.5 {
            path.line_to(point(px(x), px(high)));
        }
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, colour);
    }
}

/// A filled area between the lowest and the highest value of each pixel column: the pressure
/// measured at the mask, behind the line of the pressure the machine set.
fn paint_band(
    buckets: &[Bucket],
    g: &Geometry,
    scene: &Scene,
    area: LaneBox,
    y: (f64, f64),
    colour: Hsla,
    window: &mut Window,
) {
    for bucket in buckets {
        let x = g.x_of(bucket.at, &scene.view).round();
        let top = area.y_of(bucket.max, y);
        let bottom = area.y_of(bucket.min, y);
        window.paint_quad(fill(
            Bounds::new(
                point(px(x), px(top)),
                size(px(1.0), px((bottom - top).max(1.0))),
            ),
            colour,
        ));
    }
}

/// Small bars from the lane's floor: the ring's movement score.
fn paint_bars(
    buckets: &[Bucket],
    g: &Geometry,
    scene: &Scene,
    area: LaneBox,
    y: (f64, f64),
    colour: Hsla,
    window: &mut Window,
) {
    let floor = area.top + area.height;
    for bucket in buckets {
        if bucket.max <= y.0 {
            continue;
        }
        let x = g.x_of(bucket.at, &scene.view).round();
        let top = area.y_of(bucket.max, y);
        window.paint_quad(fill(
            Bounds::new(
                point(px(x), px(top)),
                size(px(1.5), px((floor - top).max(1.0))),
            ),
            theme::with_alpha(colour, 0.8),
        ));
    }
}

fn paint_dashes(y: f32, g: &Geometry, colour: Hsla, window: &mut Window) {
    let mut x = g.left();
    let end = g.left() + g.width();
    while x < end {
        let width = 4.0f32.min(end - x);
        window.paint_quad(fill(
            Bounds::new(point(px(x), px(y)), size(px(width), px(1.0))),
            colour,
        ));
        x += 9.0;
    }
}

fn paint_cursor(scene: &Scene, g: &Geometry, palette: &Palette, hairline: f32, window: &mut Window) {
    let Some(at) = scene.cursor else { return };
    if at < scene.view.from || at > scene.view.to {
        return;
    }
    let x = g.x_of(at, &scene.view).round();
    window.paint_quad(fill(
        Bounds::new(
            point(px(x), g.plot.top()),
            size(px(hairline.max(1.0)), g.plot.size.height),
        ),
        palette.crosshair,
    ));
}

#[expect(clippy::too_many_arguments, reason = "one paint pass, one argument list")]
pub fn draw_text(
    window: &mut Window,
    cx: &mut App,
    text: &str,
    size: f32,
    x: f32,
    top: f32,
    color: Hsla,
    align: TextAlign,
    family: &SharedString,
    weight: FontWeight,
) {
    if text.is_empty() {
        return;
    }
    let text = SharedString::from(text.to_owned());
    let run = TextRun {
        len: text.len(),
        font: gpui_kit::Font {
            weight,
            // Tabular figures, so a column of numbers lines up.
            features: FontFeatures(Arc::new(vec![("tnum".into(), 1)])),
            ..font(family.clone())
        },
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(text, px(size), &[run], None);
    let width = f32::from(line.width);
    let origin_x = match align {
        TextAlign::Center => x - width / 2.0,
        TextAlign::Right => x - width,
        TextAlign::Left => x,
    };
    let _ = line.paint(
        point(px(origin_x), px(top)),
        px(size * 1.35),
        TextAlign::Left,
        None,
        window,
        cx,
    );
}

/// The stretches inside a window that have no mask on them.
pub fn mask_gaps(
    mask_on: &[(Seconds, Seconds)],
    from: Seconds,
    to: Seconds,
) -> Vec<(Seconds, Seconds)> {
    let mut gaps = Vec::new();
    let mut at = from;
    for (start, end) in mask_on {
        if *end <= from {
            continue;
        }
        if *start >= to {
            break;
        }
        if *start > at {
            gaps.push((at, start.min(to)));
        }
        at = at.max(*end);
    }
    if at < to {
        gaps.push((at, to));
    }
    gaps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gaps_are_the_time_without_a_mask() {
        let mask = [(100.0, 200.0), (300.0, 400.0)];
        assert_eq!(
            mask_gaps(&mask, 0.0, 500.0),
            vec![(0.0, 100.0), (200.0, 300.0), (400.0, 500.0)]
        );
        // A window inside one session has no gap at all.
        assert!(mask_gaps(&mask, 120.0, 180.0).is_empty());
        // A night with no sessions is one long gap.
        assert_eq!(mask_gaps(&[], 0.0, 10.0), vec![(0.0, 10.0)]);
    }
}
