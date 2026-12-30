// Ratz, GPL-3.0-only. See LICENSE.
//! The reading thread: it owns the library and hands the window finished [`NightModel`]s.
//!
//! Opening the library and decoding a night both read files, so neither happens on the thread
//! that paints. The window asks for a night by date; the thread answers with everything that
//! night needs, and drops requests that a newer one has overtaken.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use chrono_tz::Tz;
use ratz_core::clock::LagKind;
use ratz_core::mat::Stage;
use ratz_core::prisma_events::{Mode, SessionSettings, SoftPap};
use ratz_core::ring::local_timestamp;
use ratz_core::{Baselines, Library, NightDetail, calcs, nights};

use crate::fmt;
use crate::state::Extra;
use crate::model::figures;
use crate::model::{
    Bracket, EventMark, LaneInput, NightModel, NightRow, Samples, Shade, StageRow, StageSpan,
    Tile, event_ink, event_name, kind_counts, lanes, stage_name,
};
use crate::tr;
use crate::viewport::Seconds;

/// What the window hears from the reading thread.
pub enum Message {
    /// The night list, newest first.
    Nights(Vec<NightRow>),
    Night(Box<NightModel>),
    /// Every night on one date axis.
    Trend(Box<ratz_core::Trend>),
    /// Something went wrong that the person should see instead of an empty window.
    Failed(String),
}

/// What the window asks the reading thread for.
pub enum Request {
    /// One night, with the extra lanes that are switched on at the moment.
    Night(NaiveDate, Vec<Extra>),
    /// Every night on one date axis.
    Trend,
}

/// The handle the window keeps.
pub struct Reader {
    requests: Sender<Request>,
}

impl Reader {
    /// Asks for a night. The answer arrives as a [`Message::Night`].
    pub fn request(&self, date: NaiveDate, extra: &[Extra]) {
        let _ = self.requests.send(Request::Night(date, extra.to_vec()));
    }

    /// Asks for the trend across every night. The answer arrives as a [`Message::Trend`].
    pub fn request_trend(&self) {
        let _ = self.requests.send(Request::Trend);
    }
}

/// Starts the reading thread. The first night it decodes is `first` when that is set,
/// otherwise the newest one.
pub fn start(
    first: Option<NaiveDate>,
    extra: Vec<Extra>,
) -> (Reader, async_channel::Receiver<Message>) {
    let (requests, incoming) = mpsc::channel::<Request>();
    let (sender, receiver) = async_channel::unbounded();
    thread::Builder::new()
        .name("ratz-reader".into())
        .spawn(move || run(&incoming, &sender, first, &extra))
        .expect("starting the reading thread");
    (Reader { requests }, receiver)
}

fn run(
    requests: &Receiver<Request>,
    sender: &async_channel::Sender<Message>,
    first: Option<NaiveDate>,
    extra: &[Extra],
) {
    let library = match Library::open() {
        Ok(library) => library,
        Err(err) => {
            let _ = sender.send_blocking(Message::Failed(format!("{err}")));
            return;
        }
    };
    let rows = match night_rows(&library) {
        Ok(rows) => rows,
        Err(err) => {
            let _ = sender.send_blocking(Message::Failed(format!("{err}")));
            return;
        }
    };
    let opening = first
        .filter(|date| rows.iter().any(|row| row.date == *date))
        .or_else(|| rows.first().map(|row| row.date));
    if sender.send_blocking(Message::Nights(rows)).is_err() {
        return;
    }
    if let Some(date) = opening {
        send_night(&library, date, extra, sender);
    }
    while let Ok(mut request) = requests.recv() {
        // Skip every night request a newer one has overtaken; a trend request is kept, because
        // it answers a different question and is asked for only once.
        let mut trend_wanted = matches!(request, Request::Trend);
        while let Ok(newer) = requests.try_recv() {
            match newer {
                Request::Trend => trend_wanted = true,
                night => request = night,
            }
        }
        if sender.is_closed() {
            return;
        }
        if trend_wanted {
            let message = match library.trend(language()) {
                Ok(trend) => Message::Trend(Box::new(trend)),
                Err(err) => Message::Failed(format!("{err}")),
            };
            if sender.send_blocking(message).is_err() {
                return;
            }
        }
        if let Request::Night(date, extra) = request {
            send_night(&library, date, &extra, sender);
        }
    }
}

/// The language finished text is written in, decided once per process.
pub fn language() -> ratz_core::Lang {
    if crate::i18n::german() {
        ratz_core::Lang::De
    } else {
        ratz_core::Lang::En
    }
}

fn send_night(
    library: &Library,
    date: NaiveDate,
    extra: &[Extra],
    sender: &async_channel::Sender<Message>,
) {
    let message = match night_model(library, date, extra) {
        Ok(model) => Message::Night(Box::new(model)),
        Err(err) => Message::Failed(format!("{date}: {err}")),
    };
    let _ = sender.send_blocking(message);
}

/// The night list, newest first.
pub fn night_rows(library: &Library) -> Result<Vec<NightRow>, ratz_core::Error> {
    let mut rows: Vec<NightRow> = library
        .nights()?
        .into_iter()
        .map(|night| NightRow {
            date: night.date,
            label: fmt::night_label(night.date),
            month: fmt::month_label(night.date),
            hours: night.hours,
            events_per_hour: night.ahi,
            cpap: night.sources.cpap_raw || night.sources.cpap_device,
            ring: night.sources.ring,
            mat: night.sources.mat,
            raw: night.source == nights::NightSource::Raw,
        })
        .collect();
    rows.sort_by_key(|row| std::cmp::Reverse(row.date));
    Ok(rows)
}

/// Everything one night needs on screen.
pub fn night_model(
    library: &Library,
    date: NaiveDate,
    extra: &[Extra],
) -> Result<NightModel, ratz_core::Error> {
    let tz = library.timezone();
    let detail = library.night(date)?;
    let decoded = library.decoded_night(date)?;
    // The facts carry the fortnight of context and the densest hour, and the sentences above
    // the chart are written from exactly the same numbers as the figures beside them.
    let facts = library.night_facts(date)?;
    let seconds = |at: NaiveDateTime| local_timestamp(at, tz) as Seconds;

    // Every stretch with the mask on, and the extent of the whole night.
    let mask_on: Vec<(Seconds, Seconds)> = decoded
        .sessions
        .iter()
        .map(|session| (seconds(session.start_real), seconds(session.end_real())))
        .collect();
    let mut input = LaneInput::empty();

    input.stages = library
        .stage_spans(date)?
        .into_iter()
        .map(|(from, to, stage)| StageSpan {
            from: seconds(from),
            to: seconds(to),
            stage,
        })
        .collect();

    input.marks = library
        .events(date)?
        .into_iter()
        .filter_map(|event| {
            let (ink, row) = event_ink(event.kind)?;
            Some(EventMark {
                from: seconds(event.start_real),
                to: seconds(event.end_real),
                ink,
                row,
                name: event_name(event.kind),
            })
        })
        .collect();
    input.ahi = library
        .ahi_graph(date, calcs::AhiGraphOptions::default())?
        .into_iter()
        .map(|point| (point.time as f64 / 1000.0, point.ahi))
        .collect();

    for session in &decoded.sessions {
        let start = seconds(session.start_real);
        let channel = |label: &str| -> Option<Samples> {
            let values = session.channel(label)?;
            if values.is_empty() || session.seconds == 0 {
                return None;
            }
            Some(Samples::Uniform {
                t0: start,
                dt: session.seconds as f64 / values.len() as f64,
                values: Arc::new(values),
            })
        };
        // `CPAPPressure` is the level the automatic regulated to, `EPAP` the relief level it
        // drops to while breathing out, `PressureMeasured` what arrived at the mask. The
        // `Pressure` channel is the delivered pressure, which swings with every breath and is
        // what made the old lane unreadable; it is not drawn.
        input.set_pressure.extend(channel("CPAPPressure"));
        input.exhale_pressure.extend(channel("EPAP"));
        input.measured_pressure.extend(channel("PressureMeasured"));
        input.leak.extend(channel("LeakFlowBreath"));
        // `rRMV` is the machine's own relative respiratory minute volume, in per cent of the
        // value it takes as usual; `RespFlow` is the flow waveform itself.
        input.minute_volume.extend(channel("rRMV"));
        input.flow.extend(channel("RespFlow"));
    }
    input.pressure_limits = detail
        .settings
        .as_ref()
        .map_or((None, None), |s| (s.pressure_min, s.pressure_max));
    input.relief_apart = match (detail.set_pressure, detail.exhale_pressure) {
        (Some(set), Some(exhale)) => set.median - exhale.median > 0.3,
        _ => false,
    };
    input.dense_hour = facts
        .dense_hour
        .filter(ratz_core::DenseHour::notable)
        .map(|dense| Bracket {
            from: seconds(dense.from),
            to: seconds(dense.to),
            label: if crate::i18n::german() {
                format!("{} von {}", dense.events, dense.total)
            } else {
                format!("{} of {}", dense.events, dense.total)
            },
        });

    let ring = library.ring_samples(date)?;
    let points = |pick: fn(&ratz_core::ring::RingSample) -> Option<f64>| {
        let values: Vec<(Seconds, f64)> = ring
            .iter()
            .filter_map(|sample| Some((seconds(sample.at), pick(sample)?)))
            .collect();
        (!values.is_empty()).then(|| Samples::points(values))
    };
    input.spo2 = points(|s| s.spo2.map(f64::from));
    input.ring_pulse = points(|s| s.pulse.map(f64::from));
    input.movement = points(|s| s.motion.map(f64::from));
    input.spo2_drops = library
        .spo2_drops(date)?
        .0
        .into_iter()
        .map(|drop| Shade {
            from: seconds(drop.from),
            to: seconds(drop.to),
        })
        .collect();

    let mat = library.mat_night(date)?;
    if let Some(mat) = &mat {
        let mut values: Vec<(Seconds, f64)> = mat
            .segments
            .iter()
            .flat_map(|segment| segment.heart_rate.iter())
            .map(|(at, value)| (*at as f64, *value))
            .collect();
        values.sort_by(|a, b| a.0.total_cmp(&b.0));
        if !values.is_empty() {
            input.mat_pulse = Some(Samples::points(values));
        }
    }

    let span = span_of(&mask_on, &input, date, tz);
    let lanes = lanes(input, extra);
    let stage_rows = detail
        .events_per_stage
        .iter()
        .map(|row| StageRow {
            stage: stage_name(row.stage),
            minutes: row.minutes,
            events: row.events,
            per_hour: row.per_hour,
        })
        .collect();

    Ok(NightModel {
        date,
        tz,
        title: fmt::night_title(date),
        settings: settings_line(detail.settings.as_ref()),
        clock_note: clock_note(detail.lag.seconds, detail.lag.kind),
        brief: ratz_core::brief::compose(&facts, language()),
        tiles: tiles(&detail, &facts.baselines),
        curves: detail.source != ratz_core::nights::NightSource::DeviceStatistics,
        span,
        mask_on,
        lanes,
        stage_rows,
        kind_counts: kind_counts(&detail.event_counts),
        device_rows: device_rows(&detail),
    })
}

/// The few figures a night with no curves at all still has, as label and value pairs. The chart
/// is left out entirely for such a night, so these are all there is to show.
fn device_rows(detail: &NightDetail) -> Vec<(String, String)> {
    if detail.source != ratz_core::nights::NightSource::DeviceStatistics {
        return Vec::new();
    }
    // Only what the six figures above do not already carry, so the block adds something.
    let mut rows = Vec::new();
    if let Some(settings) = &detail.settings {
        rows.push((
            tr!("Settings that night", "Einstellungen in dieser Nacht").to_string(),
            settings_line(Some(settings)),
        ));
    }
    rows.push((
        tr!("Where the figures come from", "Woher die Zahlen kommen").to_string(),
        tr!(
            "the machine's own daily summary",
            "aus der Tageszusammenfassung des Geräts"
        )
        .to_string(),
    ));
    rows.push((
        tr!("Breathing events", "Atmungsereignisse").to_string(),
        match (detail.device_ahi, detail.device_hours) {
            (Some(ahi), Some(hours)) => format!("{}", (ahi * hours).round() as i64),
            _ => "–".to_string(),
        },
    ));
    rows
}

/// The extent of the night: every source that has something, with a little room either side.
fn span_of(
    mask_on: &[(Seconds, Seconds)],
    input: &LaneInput,
    date: NaiveDate,
    tz: Tz,
) -> (Seconds, Seconds) {
    let mut span: Option<(Seconds, Seconds)> = None;
    let mut widen = |from: Seconds, to: Seconds| {
        span = Some(match span {
            Some((a, b)) => (a.min(from), b.max(to)),
            None => (from, to),
        });
    };
    for (from, to) in mask_on {
        widen(*from, *to);
    }
    for stage in &input.stages {
        widen(stage.from, stage.to);
    }
    for samples in [&input.spo2, &input.ring_pulse, &input.mat_pulse]
        .into_iter()
        .flatten()
    {
        if let Some((from, to)) = samples.span() {
            widen(from, to);
        }
    }
    match span {
        Some((from, to)) if to > from => (from - 120.0, to + 120.0),
        // Nothing to draw: an evening-to-morning axis, so the chart still means something.
        _ => {
            let evening = date.and_time(NaiveTime::from_hms_opt(21, 0, 0).unwrap_or_default());
            let morning = date
                .succ_opt()
                .unwrap_or(date)
                .and_time(NaiveTime::from_hms_opt(9, 0, 0).unwrap_or_default());
            (
                local_timestamp(evening, tz) as Seconds,
                local_timestamp(morning, tz) as Seconds,
            )
        }
    }
}

/// The settings in force, as one line.
fn settings_line(settings: Option<&SessionSettings>) -> String {
    let Some(settings) = settings else {
        return tr!(
            "settings not recorded for this night",
            "Einstellungen für diese Nacht nicht aufgezeichnet"
        )
        .into();
    };
    let mode = match settings.mode {
        Mode::Cpap => "CPAP",
        Mode::ApapStandard => tr!("APAP (standard)", "APAP (Standard)"),
        Mode::ApapDynamic => tr!("APAP (dynamic)", "APAP (dynamisch)"),
        Mode::Unknown => tr!("mode unknown", "Modus unbekannt"),
    };
    let mut parts = vec![mode.to_string()];
    if let (Some(min), Some(max)) = (settings.pressure_min, settings.pressure_max) {
        parts.push(format!(
            "{}–{} hPa",
            fmt::number(min, 1),
            fmt::number(max, 1)
        ));
    }
    if let Some(relief) = settings.soft_pap {
        parts.push(match relief {
            SoftPap::Off => tr!("softPAP off", "softPAP aus").into(),
            SoftPap::Slight => tr!("softPAP slight", "softPAP leicht").into(),
            SoftPap::Standard => tr!("softPAP standard", "softPAP Standard").into(),
            SoftPap::Unknown(value) => format!("softPAP {value}"),
        });
    }
    parts.join(" · ")
}

/// How far the device clock was corrected, quietly.
fn clock_note(lag_seconds: f64, kind: LagKind) -> Option<String> {
    if kind == LagKind::None || lag_seconds.abs() < 1.0 {
        return None;
    }
    let how = match kind {
        LagKind::Measured => tr!("measured", "gemessen"),
        LagKind::Interpolated => tr!("interpolated", "interpoliert"),
        LagKind::Extrapolated => tr!("carried over", "fortgeschrieben"),
        LagKind::None => return None,
    };
    Some(if crate::i18n::german() {
        format!(
            "CPAP-Uhr um {} min korrigiert ({how})",
            fmt::number(lag_seconds / 60.0, 1)
        )
    } else {
        format!(
            "CPAP clock corrected by {} min ({how})",
            fmt::number(lag_seconds / 60.0, 1)
        )
    })
}

/// The six figures above the chart.
///
/// Each one carries its unit inside the number line, a second line that splits it up, and a
/// third that says quietly what the fortnight before this night looked like. A source that said
/// nothing gets a quiet tile, never a zero.
fn tiles(detail: &NightDetail, baselines: &Baselines) -> Vec<Tile> {
    let german = crate::i18n::german();
    let mut tiles = Vec::new();

    // Maske.
    let sessions = detail.sessions.iter().filter(|s| !s.nap).count();
    let where_from = if detail.source == nights::NightSource::DeviceStatistics {
        tr!("the device's own count", "aus der Gerätezählung").to_string()
    } else {
        crate::fmt::sessions(sessions)
    };
    tiles.push(
        Tile::new(tr!("Mask on", "Maske auf"), fmt::hours(detail.hours))
            .with(where_from)
            .context(baselines.hours, fmt::hours),
    );

    // Ereignisse: the rate in the number line, the split under it.
    let per_hour = figures::rate(detail.ahi);
    let split = match (detail.obstructive_index, detail.central_index) {
        (Some(obstructive), Some(central)) if german => format!(
            "obstruktiv {} · zentral {}",
            fmt::number(obstructive, 1),
            fmt::number(central, 1)
        ),
        (Some(obstructive), Some(central)) => format!(
            "obstructive {} · central {}",
            fmt::number(obstructive, 1),
            fmt::number(central, 1)
        ),
        _ => tr!("the device's own count", "aus der Gerätezählung").to_string(),
    };
    tiles.push(
        Tile::new(tr!("Events", "Ereignisse"), per_hour)
            .with(split)
            .context(baselines.events_per_hour, figures::rate),
    );

    // Druck: the level the machine regulated to, and how long it sat at the top of its range.
    tiles.push(match &detail.set_pressure {
        Some(pressure) => {
            // The unit belongs in the big line; "im Mittel" is what the figure is, so it
            // belongs in the label under it, where it cannot make the number wrap.
            let mut tile = Tile::new(
                tr!("Pressure, typical", "Druck, typisch"),
                figures::pressure(pressure.median),
            );
            let ceiling = detail.settings.as_ref().and_then(|s| s.pressure_max);
            if let (Some(share), Some(max)) = (detail.share_at_pressure_max, ceiling) {
                tile = tile.with(if german {
                    format!(
                        "{} % der Zeit an der Obergrenze {}",
                        fmt::number(share * 100.0, 0),
                        fmt::number(max, 1)
                    )
                } else {
                    format!(
                        "{} % of the time at the upper limit of {}",
                        fmt::number(share * 100.0, 0),
                        fmt::number(max, 1)
                    )
                });
            } else if let Some((min, max)) = detail
                .settings
                .as_ref()
                .and_then(|s| Some((s.pressure_min?, s.pressure_max?)))
            {
                tile = tile.with(format!(
                    "{}–{} hPa {}",
                    fmt::number(min, 1),
                    fmt::number(max, 1),
                    tr!("set", "eingestellt")
                ));
            }
            tile.context(baselines.set_pressure, figures::pressure)
        }
        None => Tile::missing(tr!("Pressure, typical", "Druck, typisch")),
    });

    // Leckage.
    tiles.push(match &detail.leak {
        Some(leak) => Tile::new(
            tr!("Leak, typical", "Leckage, typisch"),
            figures::leak(leak.median),
        )
        .with(if german {
            format!(
                "95 % der Zeit unter {} l/min",
                fmt::number(leak.p95, 0)
            )
        } else {
            format!("under {} l/min for 95 % of it", fmt::number(leak.p95, 0))
        })
        .context(baselines.leak, figures::leak),
        None => Tile::missing(tr!("Leak, typical", "Leckage, typisch")),
    });

    // Sauerstoff.
    tiles.push(match &detail.ring {
        Some(ring) => {
            let value = match ring.spo2_median {
                Some(median) => figures::percent(f64::from(median)),
                None => "–".into(),
            };
            let lowest = ring.spo2_min.map_or("–".into(), |v| v.to_string());
            Tile::new(tr!("Oxygen, typical", "Sauerstoff, typisch"), value)
                .with(if german {
                    format!(
                        "tiefster Wert {lowest} % · {} Abfälle",
                        ring.spo2_drops
                    )
                } else {
                    format!("lowest {lowest} % · {} dips", ring.spo2_drops)
                })
                .context(baselines.oxygen, figures::percent)
        }
        None => Tile::missing(tr!("Oxygen, typical", "Sauerstoff, typisch")),
    });

    // Schlaf (Matte).
    tiles.push(match &detail.mat {
        Some(mat) => {
            let minutes = |stage: Stage| mat.minutes_per_stage.get(&stage).copied().unwrap_or(0.0);
            let asleep = minutes(Stage::Light) + minutes(Stage::Deep) + minutes(Stage::Rem);
            Tile::new(tr!("Sleep (mat)", "Schlaf (Matte)"), fmt::minutes(asleep))
                .with(if german {
                    format!(
                        "REM {} · tief {}",
                        fmt::minutes(minutes(Stage::Rem)),
                        fmt::minutes(minutes(Stage::Deep))
                    )
                } else {
                    format!(
                        "REM {} · deep {}",
                        fmt::minutes(minutes(Stage::Rem)),
                        fmt::minutes(minutes(Stage::Deep))
                    )
                })
                .context(baselines.sleep_minutes, fmt::minutes)
        }
        None => Tile::missing(tr!("Sleep (mat)", "Schlaf (Matte)")),
    });

    tiles
}
