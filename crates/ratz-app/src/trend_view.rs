// Ratz, GPL-3.0-only. See LICENSE.
//! "Verlauf": every night on one date axis.
//!
//! One dot per night for the events per hour, a line through the middle value of each night and
//! the thirteen before it, a hairline at five, the hours with the mask under it, and a vertical
//! marker wherever the machine's settings changed. The figures come from
//! [`ratz_core::trend`]; this file only draws them.

use std::cell::RefCell;
use std::rc::Rc;

use chrono::{Datelike as _, NaiveDate};
use gpui_kit::{
    App, Bounds, FontWeight, IntoElement, PathBuilder, Pixels, Point, SharedString,
    Styled as _, TextAlign, Window, canvas, fill, point, px, size,
};
use ratz_core::Trend;

use crate::chart::draw_text;
use crate::theme::{self, Palette};
/// The labelled lines of the rate scale: multiples of five, at most five of them.
fn rate_ticks(top: f64) -> Vec<f64> {
    let mut step = 5.0;
    while top / step > 5.0 {
        step += 5.0;
    }
    let mut ticks = Vec::new();
    let mut value = 0.0;
    while value <= top {
        ticks.push(value);
        value += step;
    }
    ticks
}

/// Room on the left for the scale and the two lanes' names.
const GUTTER: f32 = 118.0;
const RIGHT: f32 = 16.0;
/// The strip at the bottom carrying the dates.
const AXIS: f32 = 18.0;
/// Room at the top for the settings markers' labels, on two staggered rows.
const TOP: f32 = 36.0;
/// How tall the hours-with-the-mask lane is: enough for a name and two ticks, no more.
const HOURS_LANE: f32 = 70.0;
/// Between the two lanes, with room for the ring and mat marks.
const LANE_GAP: f32 = 24.0;
/// A hairline at this many events per hour, labelled, as a fixed place to read against.
const REFERENCE_RATE: f64 = 5.0;

/// Where the trend ended up after a paint, so the pointer can be mapped back onto a night.
#[derive(Debug, Clone)]
pub struct TrendGeometry {
    pub plot: Bounds<Pixels>,
    /// First and last night on the axis.
    pub span: (NaiveDate, NaiveDate),
}

impl TrendGeometry {
    /// The night under a screen position, when the pointer is over the plot at all.
    pub fn night_at(&self, position: Point<Pixels>) -> Option<NaiveDate> {
        if position.x < self.plot.left()
            || position.x > self.plot.right()
            || position.y < self.plot.top()
            || position.y > self.plot.bottom()
        {
            return None;
        }
        let days = (self.span.1 - self.span.0).num_days().max(1) as f32;
        let fraction = (f32::from(position.x - self.plot.left())
            / f32::from(self.plot.size.width).max(1.0))
        .clamp(0.0, 1.0);
        self.span
            .0
            .checked_add_days(chrono::Days::new((fraction * days).round() as u64))
    }
}

/// Everything one paint of the trend needs.
#[derive(Clone)]
pub struct TrendScene {
    pub trend: Rc<Trend>,
    /// The night the pointer is over.
    pub hover: Option<NaiveDate>,
    /// The night the list has marked.
    pub selected: Option<NaiveDate>,
}

/// The trend element. `geometry` receives the layout so the mouse handlers can use it.
pub fn chart(
    scene: TrendScene,
    geometry: Rc<RefCell<Option<TrendGeometry>>>,
) -> impl IntoElement {
    let span: Option<(NaiveDate, NaiveDate)> = scene
        .trend
        .nights
        .first()
        .zip(scene.trend.nights.last())
        .map(|(first, last)| (first.date, last.date));
    canvas(
        move |bounds, _, _| {
            let found = span.map(|span| TrendGeometry {
                plot: Bounds::new(
                    point(
                        bounds.origin.x + px(GUTTER),
                        bounds.origin.y + px(TOP),
                    ),
                    size(
                        px((f32::from(bounds.size.width) - GUTTER - RIGHT).max(1.0)),
                        px((f32::from(bounds.size.height) - TOP - AXIS).max(1.0)),
                    ),
                ),
                span,
            });
            *geometry.borrow_mut() = found.clone();
            found
        },
        move |_, found, window, cx| {
            if let Some(found) = found {
                paint(&scene, &found, window, cx);
            }
        },
    )
    .size_full()
}

fn paint(scene: &TrendScene, g: &TrendGeometry, window: &mut Window, cx: &mut App) {
    let palette = Palette::of(cx);
    let family: SharedString = {
        use gpui_kit::component::ActiveTheme as _;
        cx.theme().font_family.clone()
    };
    let hairline = (1.0 / window.scale_factor()).max(0.5);
    let left = f32::from(g.plot.origin.x);
    let width = f32::from(g.plot.size.width);
    let top = f32::from(g.plot.origin.y);
    let height = f32::from(g.plot.size.height);
    let hours_height = HOURS_LANE.min(height * 0.4);
    let rate_height = (height - hours_height - LANE_GAP).max(40.0);
    let days = (g.span.1 - g.span.0).num_days().max(1) as f32;
    let x_of = |date: NaiveDate| left + (date - g.span.0).num_days() as f32 / days * width;

    let highest = scene
        .trend
        .nights
        .iter()
        .map(|night| night.events_per_hour)
        .fold(REFERENCE_RATE * 2.0, f64::max);
    let top_rate = (highest * 1.08).ceil();
    let y_of_rate = |rate: f64| top + rate_height * (1.0 - (rate / top_rate).clamp(0.0, 1.0)) as f32;
    let longest_hours = scene
        .trend
        .nights
        .iter()
        .map(|night| night.hours)
        .fold(8.0, f64::max);
    // Two fixed rows between the lanes for the nights the ring and the mat have something for,
    // so they read as rows rather than as specks on top of the hours.
    let ring_row = top + rate_height + 7.0;
    let mat_row = ring_row + 6.0;
    let hours_top = top + rate_height + LANE_GAP;

    // The scale of the rates, and the hairline at five. The steps are multiples of five, so
    // the labelled lines and the hairline at five never fall out of step with one another.
    for tick in rate_ticks(top_rate) {
        let y = y_of_rate(tick).round();
        window.paint_quad(fill(
            Bounds::new(point(px(left), px(y)), size(px(width), px(hairline))),
            palette.grid,
        ));
        draw_text(
            window,
            cx,
            &crate::fmt::number(tick, 0),
            10.0,
            left - 8.0,
            (y - 7.0).min(top + rate_height - 11.0),
            palette.faint,
            TextAlign::Right,
            &family,
            FontWeight::NORMAL,
        );
    }
    // Both lanes carry their name and their unit in the gutter, as the night chart's do.
    draw_text(window, cx, crate::tr!("Events an hour", "Ereignisse"), 11.5,
        left - 10.0, top - 2.0, palette.text, TextAlign::Right, &family, FontWeight::MEDIUM);
    draw_text(window, cx, crate::tr!("an hour", "je Stunde"), 9.5,
        left - 10.0, top + 12.0, palette.faint, TextAlign::Right, &family, FontWeight::NORMAL);
    // The name sits in the gap above the lane, clear of the lane's own ticks.
    draw_text(window, cx, crate::tr!("Hours with the mask", "Stunden mit Maske"), 11.5,
        left - 10.0, hours_top - 16.0, palette.text, TextAlign::Right, &family,
        FontWeight::MEDIUM);
    let reference = y_of_rate(REFERENCE_RATE).round();
    let mut x = left;
    while x < left + width {
        window.paint_quad(fill(
            Bounds::new(point(px(x), px(reference)), size(px(4.0f32.min(left + width - x)), px(1.0))),
            palette.hairline,
        ));
        x += 9.0;
    }
    draw_text(
        window,
        cx,
        &crate::fmt::number(REFERENCE_RATE, 0),
        9.5,
        left + width + 4.0,
        reference - 7.0,
        palette.faint,
        TextAlign::Left,
        &family,
        FontWeight::NORMAL,
    );

    // The hours lane's own scale: four and eight hours, which is what a night is read against.
    let y_of_hours =
        |hours: f64| hours_top + hours_height * (1.0 - (hours / longest_hours).clamp(0.0, 1.0) as f32);
    for tick in [4.0, 8.0] {
        if tick > longest_hours {
            continue;
        }
        let y = y_of_hours(tick).round();
        window.paint_quad(fill(
            Bounds::new(point(px(left), px(y)), size(px(width), px(hairline))),
            palette.grid,
        ));
        draw_text(
            window, cx, &crate::fmt::number(tick, 0), 10.0, left - 8.0,
            (y - 7.0).clamp(hours_top + 13.0, hours_top + hours_height - 11.0),
            palette.faint, TextAlign::Right, &family, FontWeight::NORMAL,
        );
    }

    // The months along the bottom.
    let mut month: Option<u32> = None;
    for night in &scene.trend.nights {
        if month == Some(night.date.month()) {
            continue;
        }
        month = Some(night.date.month());
        let x = x_of(night.date).round();
        window.paint_quad(fill(
            Bounds::new(point(px(x), g.plot.origin.y), size(px(hairline), px(height))),
            palette.grid,
        ));
        draw_text(
            window,
            cx,
            &crate::fmt::month_short(night.date),
            10.0,
            x + 3.0,
            top + height + 3.0,
            palette.muted,
            TextAlign::Left,
            &family,
            FontWeight::NORMAL,
        );
    }

    // Every change of the settings: a line across the plot, its label on a small plate above
    // so it stays readable over the dots, and a second row when two markers sit close together.
    let mut label_taken = f32::NEG_INFINITY;
    let mut high_row = false;
    for change in &scene.trend.changes {
        let x = x_of(change.date).round();
        window.paint_quad(fill(
            Bounds::new(
                point(px(x), px(top - 26.0)),
                size(px(hairline.max(1.0)), px(height + 26.0)),
            ),
            palette.grid_major,
        ));
        high_row = x - label_taken < 90.0 && !high_row;
        label_taken = x;
        let plate_y = if high_row { top - 34.0 } else { top - 18.0 };
        let plate_width = change.label.chars().count() as f32 * 5.3 + 10.0;
        window.paint_quad(
            fill(
                Bounds::new(
                    point(px(x + 2.0), px(plate_y)),
                    size(px(plate_width), px(14.0)),
                ),
                palette.surface,
            )
            .corner_radii(gpui_kit::Corners::all(px(3.0)))
            .border_widths(gpui_kit::Edges::all(px(hairline)))
            .border_color(palette.grid_major),
        );
        draw_text(window, cx, &change.label, 9.5, x + 7.0, plate_y + 2.0, palette.muted,
            TextAlign::Left, &family, FontWeight::MEDIUM);
    }
    // Stretches nothing says the settings of, each saying so.
    for stretch in &scene.trend.unknown {
        let from = x_of(stretch.from);
        let to = x_of(stretch.to).max(from + 1.0);
        window.paint_quad(fill(
            Bounds::new(point(px(from), g.plot.origin.y), size(px(to - from), px(height))),
            palette.mask_off,
        ));
        if to - from > 70.0 {
            draw_text(
                window, cx,
                crate::tr!("settings unknown", "Einstellungen unbekannt"),
                9.0, (from + to) / 2.0, top + 4.0, palette.faint, TextAlign::Center, &family,
                FontWeight::NORMAL,
            );
        }
    }

    // One dot per night, paler for a night the card holds no curves for.
    for night in &scene.trend.nights {
        let x = x_of(night.date).round();
        let y = y_of_rate(night.events_per_hour).round();
        let strong = !night.statistics_only;
        let chosen = scene.selected == Some(night.date) || scene.hover == Some(night.date);
        let size_px = if chosen { 7.0 } else { 5.0 };
        // A night the card holds no curves for is drawn hollow: it is a night, and it is a
        // different kind of night, and neither fact should need a key to read.
        let dot = Bounds::new(
            point(px(x - size_px / 2.0), px(y - size_px / 2.0)),
            size(px(size_px), px(size_px)),
        );
        if strong {
            window.paint_quad(
                fill(dot, palette.signal).corner_radii(gpui_kit::Corners::all(px(size_px / 2.0))),
            );
        } else {
            window.paint_quad(
                fill(dot, palette.surface)
                    .corner_radii(gpui_kit::Corners::all(px(size_px / 2.0)))
                    .border_widths(gpui_kit::Edges::all(px(1.2)))
                    .border_color(theme::with_alpha(palette.signal, 0.55)),
            );
        }
        // The hours with the mask, in a lane of its own.
        let bar = (night.hours / longest_hours).clamp(0.0, 1.0) as f32 * hours_height;
        window.paint_quad(fill(
            Bounds::new(
                point(px(x - 1.0), px(hours_top + hours_height - bar)),
                size(px(2.0), px(bar)),
            ),
            theme::with_alpha(palette.muted_series, if strong { 0.6 } else { 0.28 }),
        ));
        // Small marks for the nights the ring and the mat have something for.
        if night.ring {
            window.paint_quad(fill(
                Bounds::new(point(px(x - 1.0), px(ring_row)), size(px(2.5), px(2.5))),
                palette.oxygen,
            ));
        }
        if night.mat {
            window.paint_quad(fill(
                Bounds::new(point(px(x - 1.0), px(mat_row)), size(px(2.5), px(2.5))),
                palette.stages[3],
            ));
        }
    }

    // The rolling middle value, as one line over the dots.
    let mut path = PathBuilder::stroke(px(1.1));
    let mut started = false;
    for night in &scene.trend.nights {
        let Some(rolling) = night.rolling else { continue };
        let at = point(px(x_of(night.date)), px(y_of_rate(rolling)));
        if started {
            path.line_to(at);
        } else {
            path.move_to(at);
            started = true;
        }
    }
    if started && let Ok(path) = path.build() {
        window.paint_path(path, theme::with_alpha(palette.text, 0.85));
    }

    // The night the pointer is over, as a vertical line.
    if let Some(hover) = scene.hover {
        let x = x_of(hover).round();
        window.paint_quad(fill(
            Bounds::new(point(px(x), g.plot.origin.y), size(px(hairline.max(1.0)), px(height))),
            palette.crosshair,
        ));
    }
}

/// The outcome of a comparison, one line per thing said. Never a verdict: `niedriger` says
/// which way the figure went, not whether that is good.
pub fn comparison_lines(
    comparison: &ratz_core::RxComparison,
    before: (NaiveDate, NaiveDate),
    after: (NaiveDate, NaiveDate),
) -> Vec<String> {
    use ratz_core::ChangeLabel;
    let german = crate::i18n::german();
    let number = |value: f64| crate::fmt::number(value, 1);
    let needed = ratz_core::insights::RX_MIN_NIGHTS;
    let (before_nights, after_nights) = (comparison.nights_before, comparison.nights_after);

    if !comparison.valid {
        let missing = |have: usize| needed.saturating_sub(have);
        let mut short = Vec::new();
        if missing(before_nights) > 0 {
            short.push(if german {
                format!("davor fehlen noch {}", missing(before_nights))
            } else {
                format!("{} more are needed before", missing(before_nights))
            });
        }
        if missing(after_nights) > 0 {
            short.push(if german {
                format!("danach fehlen noch {}", missing(after_nights))
            } else {
                format!("{} more after", missing(after_nights))
            });
        }
        return vec![if german {
            format!(
                "Noch kein Vergleich: davor {}, danach {}; gerechnet wird ab {} je Zeitraum \
                 — {}.",
                crate::fmt::nights(before_nights),
                crate::fmt::nights(after_nights),
                crate::fmt::nights(needed),
                short.join(", ")
            )
        } else {
            format!(
                "No comparison yet: {} before and {} after; it takes {} in each period — {}.",
                crate::fmt::nights(before_nights),
                crate::fmt::nights(after_nights),
                crate::fmt::nights(needed),
                short.join(", ")
            )
        }];
    }

    let period = |label: &str, range: (NaiveDate, NaiveDate), nights: usize, rate: f64,
                  with_unit: bool| {
        let unit = match (german, with_unit) {
            (true, true) => " Ereignisse je Stunde",
            (true, false) => " je Stunde",
            (false, true) => " breathing events an hour",
            (false, false) => " an hour",
        };
        if german {
            format!(
                "{label} ({} bis {}, {}): {}{unit}.",
                fmt_date(range.0),
                fmt_date(range.1),
                crate::fmt::nights(nights),
                number(rate)
            )
        } else {
            format!(
                "{label} ({} to {}, {}): {}{unit}.",
                fmt_date(range.0),
                fmt_date(range.1),
                crate::fmt::nights(nights),
                number(rate)
            )
        }
    };

    // When the direction is said in words, the interval reads as a size rather than as two
    // negative numbers; when it straddles zero the signs are what carry the meaning.
    let straddles = comparison.ci_low <= 0.0 && comparison.ci_high >= 0.0;
    let (low, high) = if straddles {
        (comparison.ci_low, comparison.ci_high)
    } else {
        let (a, b) = (comparison.ci_low.abs(), comparison.ci_high.abs());
        (a.min(b), a.max(b))
    };
    let outcome = match comparison.label {
        ChangeLabel::NoComparison => return Vec::new(),
        ChangeLabel::Within if german => "Der Unterschied liegt innerhalb der Streuung",
        ChangeLabel::Within => "The difference sits inside the spread",
        ChangeLabel::Lower if german => "Danach war die Zahl niedriger",
        ChangeLabel::Lower => "The figure was lower afterwards",
        ChangeLabel::Higher if german => "Danach war die Zahl höher",
        ChangeLabel::Higher => "The figure was higher afterwards",
        ChangeLabel::Unclear if german => "Die Richtung ist nicht eindeutig",
        ChangeLabel::Unclear => "The direction is unclear",
    };
    vec![
        period(
            if german { "Davor" } else { "Before" },
            before,
            before_nights,
            comparison.ahi_before,
            true,
        ),
        period(
            if german { "Danach" } else { "After" },
            after,
            after_nights,
            comparison.ahi_after,
            false,
        ),
        if german {
            format!(
                "{outcome}; der Unterschied liegt mit 95 % Sicherheit zwischen {} und {} je \
                 Stunde.",
                number(low),
                number(high)
            )
        } else {
            format!(
                "{outcome}; with 95 % certainty the difference lies between {} and {} an hour.",
                number(low),
                number(high)
            )
        },
    ]
}

fn fmt_date(date: NaiveDate) -> String {
    if crate::i18n::german() {
        format!("{}.{}.{}", date.day(), date.month(), date.year())
    } else {
        format!("{date}")
    }
}

/// What the hover reads out about one night.
pub fn night_line(trend: &Trend, date: NaiveDate) -> Option<String> {
    let night = trend.nights.iter().find(|night| night.date == date)?;
    let german = crate::i18n::german();
    let mut parts = vec![
        crate::fmt::night_title(night.date),
        if german {
            format!("{} je Stunde", crate::fmt::number(night.events_per_hour, 1))
        } else {
            format!("{} an hour", crate::fmt::number(night.events_per_hour, 1))
        },
        crate::fmt::hours(night.hours),
    ];
    if night.statistics_only {
        parts.push(
            crate::tr!("device statistics only", "nur Gerätestatistik").to_string(),
        );
    }
    if night.ring {
        parts.push(crate::tr!("ring", "Ring").to_string());
    }
    if night.mat {
        parts.push(crate::tr!("mat", "Matte").to_string());
    }
    Some(parts.join("  ·  "))
}

