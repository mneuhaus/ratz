//! Turning the core's figures into something a person reads and into JSON.

use chrono::NaiveDate;
use ratz_core::mat::Stage;
use ratz_core::{Library, NightDetail, NightEventRow, SourceReport, Timeline};
use serde_json::{json, Value};

/// One decimal place, or a dash when there is nothing.
pub fn number(value: Option<f64>, places: usize) -> String {
    match value {
        Some(value) => format!("{value:.places$}"),
        None => "-".to_string(),
    }
}

/// The night list as a table.
pub fn nights_table(library: &Library) -> anyhow::Result<String> {
    let nights = library.nights()?;
    let mut out = String::from("date        hours   AHI  source   sources     lag\n");
    for night in &nights {
        let mut present = String::new();
        present.push(if night.sources.cpap_raw { 'C' } else { '-' });
        present.push(if night.sources.cpap_device { 'D' } else { '-' });
        present.push(if night.sources.ring { 'R' } else { '-' });
        present.push(if night.sources.mat { 'M' } else { '-' });
        out.push_str(&format!(
            "{}  {:>5.2}  {:>4.2}  {:<7}  {:<10}  {:>5.0} s {:?}\n",
            night.date,
            night.hours,
            night.ahi,
            match night.source {
                ratz_core::NightSource::Raw => "raw",
                ratz_core::NightSource::DeviceStatistics => "device",
            },
            present,
            night.lag.seconds,
            night.lag.kind
        ));
    }
    out.push_str(&format!(
        "\n{} nights. Sources: C raw CPAP files, D device statistics, R ring, M mat.\n\
         The night key is the date of the evening the night starts.\n",
        nights.len()
    ));
    Ok(out)
}

/// The night list as JSON.
pub fn nights_json(library: &Library) -> anyhow::Result<Value> {
    Ok(serde_json::to_value(library.nights()?)?)
}

/// "Die Nacht in Kürze" as the window shows it, so the two can be held side by side.
pub fn brief_text(sentences: &[String]) -> String {
    let mut out = String::new();
    for sentence in sentences {
        out.push_str(sentence);
        out.push('\n');
    }
    if sentences.is_empty() {
        out.push_str("nothing is known about this night\n");
    }
    out
}

/// Every night on one date axis, as a table.
pub fn trend_table(trend: &ratz_core::Trend) -> String {
    let changes: std::collections::BTreeMap<NaiveDate, &str> = trend
        .changes
        .iter()
        .map(|change| (change.date, change.label.as_str()))
        .collect();
    let mut out = String::from("date         /h  rolling  hours  src  R M  settings change\n");
    for night in &trend.nights {
        out.push_str(&format!(
            "{}  {:>5.2}  {:>7}  {:>5.2}  {:<3}  {} {}  {}\n",
            night.date,
            night.events_per_hour,
            number(night.rolling, 2),
            night.hours,
            if night.statistics_only { "dev" } else { "raw" },
            if night.ring { 'R' } else { '-' },
            if night.mat { 'M' } else { '-' },
            changes.get(&night.date).copied().unwrap_or("")
        ));
    }
    out.push_str(&format!(
        "\n{} nights, {} settings changes.\n",
        trend.nights.len(),
        trend.changes.len()
    ));
    for stretch in &trend.unknown {
        out.push_str(&format!(
            "settings unknown from {} to {}\n",
            stretch.from, stretch.to
        ));
    }
    out
}

/// One night as a report.
pub fn night_text(night: &NightDetail) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "Night of {} ({}), figures from {}\n",
        night.date,
        night
            .day_folder
            .clone()
            .unwrap_or_else(|| "no day folder".into()),
        match night.source {
            ratz_core::NightSource::Raw => "the raw files",
            ratz_core::NightSource::DeviceStatistics => "the device's own statistics",
        }
    ));
    out.push_str(&format!(
        "CPAP clock lag applied: {:.0} s ({:?}). Times below are real local time.\n\n",
        night.lag.seconds, night.lag.kind
    ));
    out.push_str(&format!(
        "Mask on     {:.2} h\nAHI         {:.2} /h  (OSCAR's count, leak hypopnea left out: {})\n\
         Obstructive {} /h\nCentral     {} /h\nFlow limit  {} events\n",
        night.hours,
        night.ahi,
        number(night.ahi_oscar, 2),
        number(night.obstructive_index, 2),
        number(night.central_index, 2),
        option(night.flow_limitation_count)
    ));
    if let Some(pressure) = &night.set_pressure {
        out.push_str(&format!(
            "Set press.  typical {:.1}  95 % {:.1}  max {:.1} hPa",
            pressure.median, pressure.p95, pressure.max
        ));
        if let Some(share) = night.share_at_pressure_max {
            out.push_str(&format!(
                "  ({:.1} % of the time within {:.1} of the maximum setting)",
                share * 100.0,
                night.pressure_max_tolerance
            ));
        }
        out.push('\n');
    }
    if let Some(pressure) = &night.pressure {
        out.push_str(&format!(
            "Delivered   median {:.1}  95 % {:.1}  max {:.1} hPa  (swings with every breath \
             when pressure relief is on)\n",
            pressure.median, pressure.p95, pressure.max
        ));
    }
    if let Some(pressure) = &night.exhale_pressure {
        out.push_str(&format!(
            "Exhale      median {:.1}  max {:.1} hPa  (the relief level)\n",
            pressure.median, pressure.max
        ));
    }
    if let Some(pressure) = &night.measured_pressure {
        out.push_str(&format!(
            "At the mask median {:.1}  95 % {:.1}  max {:.1} hPa\n",
            pressure.median, pressure.p95, pressure.max
        ));
    }
    if let Some(leak) = &night.leak {
        out.push_str(&format!(
            "Leak        median {:.1}  95 % {:.1}  max {:.1} l/min\n",
            leak.median, leak.p95, leak.max
        ));
    }
    if let Some(settings) = &night.settings {
        out.push_str(&format!("Settings    {}\n", settings.summary()));
    }

    out.push_str("\nEvents the device scored:\n");
    for (kind, count) in &night.event_counts {
        out.push_str(&format!(
            "  {:<26} {:>4}  {}\n",
            format!("{kind:?}"),
            count,
            kind.oscar_channel().unwrap_or("(OSCAR does not import it)")
        ));
    }

    out.push_str("\nSessions:\n");
    for session in &night.sessions {
        out.push_str(&format!(
            "  {:>4}  {} to {}  {:.2} h  {} events{}\n",
            session.id,
            session.start_real.format("%d.%m. %H:%M"),
            session.end_real.format("%H:%M"),
            session.hours,
            session.events,
            if session.nap { "  (nap, not counted)" } else { "" }
        ));
    }

    if let Some(ring) = &night.ring {
        out.push_str(&format!(
            "\nRing ({} samples every {} s over {:.1} h, {} gaps):\n  \
             SpO2 median {}  min {}  under 90 % {:.1} min  at or under 92 % {:.1} min\n  \
             Pulse median {}  min {}  max {}\n  \
             SpO2 drops {} ({:.1} /h, baseline {:.1})  pulse changes {} ({:.1} /h)\n",
            ring.samples,
            ring.period_seconds,
            ring.hours,
            ring.gaps,
            option(ring.spo2_median),
            option(ring.spo2_min),
            ring.minutes_below_90,
            ring.minutes_at_or_below_92,
            option(ring.pulse_median),
            option(ring.pulse_min),
            option(ring.pulse_max),
            ring.spo2_drops,
            ring.spo2_drops_per_hour,
            ring.spo2_baseline,
            ring.pulse_changes,
            ring.pulse_changes_per_hour
        ));
    }
    if let Some(mat) = &night.mat {
        out.push_str(&format!("\nMat (night {}, stages are the device's estimate):\n", mat.date));
        for (stage, minutes) in &mat.minutes_per_stage {
            out.push_str(&format!("  {:<8} {:>6.0} min\n", stage_name(*stage), minutes));
        }
        for key in [
            "total_sleep_time",
            "sleep_efficiency",
            "sleep_score",
            "apnea_hypopnea_index",
            "snoring",
            "hr_average",
            "rr_average",
        ] {
            if let Some(value) = mat.summary.get(key) {
                out.push_str(&format!("  {key:<28} {value}\n"));
            }
        }
    }
    if !night.events_per_stage.is_empty() {
        out.push_str("\nEvents per sleep stage (time with the mask on):\n");
        for row in &night.events_per_stage {
            out.push_str(&format!(
                "  {:<10} {:>4} min  {:>3} events  {:>5.1} per hour\n",
                row.stage.map(stage_name).unwrap_or("no mat"),
                row.minutes,
                row.events,
                row.per_hour
            ));
        }
    }
    out
}

fn option<T: std::fmt::Display>(value: Option<T>) -> String {
    value.map(|v| v.to_string()).unwrap_or_else(|| "-".into())
}

/// The English name of a stage.
pub fn stage_name(stage: Stage) -> &'static str {
    match stage {
        Stage::Awake => "awake",
        Stage::Light => "light",
        Stage::Deep => "deep",
        Stage::Rem => "REM",
        Stage::Unknown => "unknown",
    }
}

/// The timeline as a table.
pub fn timeline_table(timeline: &Timeline) -> String {
    let mut out = format!(
        "Night of {}, steps of {} s, CPAP clock lag {:.0} s ({:?}). Times are real local time.\n",
        timeline.date, timeline.step_seconds, timeline.lag.seconds, timeline.lag.kind
    );
    out.push_str(
        "\ntime   session  leak 5/50/95   obstr  press  obs/cen  stage  matHR  SpO2 med/min  \
         ringHR  move\n",
    );
    let mut session = None;
    for row in &timeline.rows {
        if session != Some(row.session_id) {
            session = Some(row.session_id);
            out.push_str(&format!(
                "-- session {} from {}\n",
                row.session_id,
                row.at_real.format("%d.%m. %H:%M")
            ));
        }
        out.push_str(&format!(
            "{}  {:>7}  {:>3}/{:>3}/{:>3}  {:>5}  {:>5}  {:>3}/{:<3}  {:^5}  {:>5}  {:>4}/{:<4}  {:>6}  {:>4}\n",
            row.at_real.format("%H:%M"),
            row.session_id,
            number(row.leak_p5, 0),
            number(row.leak_median, 0),
            number(row.leak_p95, 0),
            number(row.obstruction_level, 0),
            number(row.pressure, 1),
            row.events_obstructive,
            row.events_central,
            row.stage.map(|s| s.letter()).unwrap_or('-'),
            number(row.mat_pulse, 0),
            option(row.spo2_median),
            option(row.spo2_min),
            number(row.ring_pulse, 0),
            number(row.movement, 0),
        ));
    }
    if !timeline.stage_events.is_empty() {
        out.push_str("\nEvents per sleep stage (time with the mask on):\n");
        for stage in &timeline.stage_events {
            out.push_str(&format!(
                "  {:<10} {:>4} min  {:>3} events  {:>5.1} per hour\n",
                stage.stage.map(stage_name).unwrap_or("no mat"),
                stage.minutes,
                stage.events,
                stage.per_hour
            ));
        }
    }
    out
}

/// The event list as a table.
pub fn events_table(date: NaiveDate, events: &[NightEventRow]) -> String {
    let mut out = format!(
        "Night of {}: {} events. Device time is the machine's own clock, real time has the \
         night's lag in it.\n\n",
        date,
        events.len()
    );
    out.push_str(
        "real start        real end          device start      kind                        \
         dur  str  OSCAR channel\n",
    );
    for event in events {
        out.push_str(&format!(
            "{}  {}  {}  {:<26} {:>4} {:>4}  {}\n",
            event.start_real.format("%d.%m. %H:%M:%S"),
            event.end_real.format("%d.%m. %H:%M:%S"),
            event.start_device.format("%d.%m. %H:%M:%S"),
            format!("{:?} ({})", event.kind, event.id),
            event.duration_seconds,
            event.strength,
            event.oscar_channel.as_deref().unwrap_or("-")
        ));
    }
    out
}

/// What was found where.
pub fn sources_table(sources: &[SourceReport]) -> String {
    let mut out = String::new();
    for source in sources {
        out.push_str(&format!(
            "{:<6} {}  {}\n       {}\n",
            source.kind,
            if source.found { "found  " } else { "missing" },
            source
                .path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "(not configured)".into()),
            source.detail
        ));
    }
    out
}

/// A comparison as JSON, with the label spelled out.
pub fn comparison_json(comparison: &ratz_core::RxComparison) -> Value {
    json!({
        "valid": comparison.valid,
        "ahi_before": comparison.ahi_before,
        "ahi_after": comparison.ahi_after,
        "ci_low": comparison.ci_low,
        "ci_high": comparison.ci_high,
        "label": comparison.label,
        "nights_before": comparison.nights_before,
        "nights_after": comparison.nights_after,
    })
}

/// A comparison as text.
pub fn comparison_text(comparison: &ratz_core::RxComparison) -> String {
    if !comparison.valid {
        return format!(
            "Not enough nights to compare: {} before, {} after; at least {} each are needed.\n",
            comparison.nights_before, comparison.nights_after, ratz_core::insights::RX_MIN_NIGHTS
        );
    }
    format!(
        "Pooled AHI before {:.2} /h over {} nights, after {:.2} /h over {} nights.\n\
         Change {:+.2} /h, 95 % interval {:+.2} to {:+.2}.\nLabel: {}\n",
        comparison.ahi_before,
        comparison.nights_before,
        comparison.ahi_after,
        comparison.nights_after,
        comparison.ahi_after - comparison.ahi_before,
        comparison.ci_low,
        comparison.ci_high,
        match comparison.label {
            ratz_core::ChangeLabel::Within => "little or no change",
            ratz_core::ChangeLabel::Lower => "lower after the change",
            ratz_core::ChangeLabel::Higher => "higher after the change",
            ratz_core::ChangeLabel::Unclear => "unclear",
            ratz_core::ChangeLabel::NoComparison => "no comparison",
        }
    )
}
