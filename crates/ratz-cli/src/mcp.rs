//! `ratz mcp`: a Model Context Protocol server on stdio, read-only.
//!
//! The server is hand written, like Scopewerk's: one JSON-RPC message per line on stdin, one
//! answer per line on stdout.

use std::io::{BufRead, Write};

use anyhow::{anyhow, Result};
use chrono::NaiveDate;
use ratz_core::{timeline::DEFAULT_STEP_SECONDS, Library};
use serde_json::{json, Value};

use crate::report;

const INSTRUCTIONS: &str = "Ratz reads one person's CPAP machine (Löwenstein prisma), \
oximeter ring (Wellue O2Ring) and under-mattress sleep mat (Withings Sleep Analyzer) and puts \
one night on a single real-time axis. Read-only: nothing here changes any data. \
Every time you see is REAL LOCAL TIME. The CPAP's own clock is fixed at UTC+1 and runs slow; \
each night's correction is reported as its lag in seconds, together with whether that lag was \
measured for that night, interpolated between measurements, extrapolated from the nearest one, \
or absent. get_night and get_timeline both report it. \
A NIGHT IS KEYED BY THE DATE OF THE EVENING IT STARTS, not by the morning: the night that runs \
from the evening of the 2nd to the morning of the 3rd is '...-02'. Short daytime sessions are \
left out of a night. A night whose raw files are missing is reported from the device's own \
daily statistics instead, which cover noon to noon and include naps; get_night says which \
source its figures came from. \
SLEEP STAGES COME FROM THE MAT AND ARE ESTIMATES from movement, heart rate and breathing, not \
a scored sleep study; treat them as a rough guide, and say so when you use them. \
Report the numbers and what they are, and leave medical conclusions alone: do not diagnose, do \
not judge whether the therapy is working, and do not suggest changing any setting. If the \
person asks what a figure means for their health, say that is for their doctor and offer the \
numbers they could take along.";

pub(crate) fn serve() -> Result<()> {
    let mut library: Option<Library> = None;
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(&line) {
            Ok(message) => message,
            Err(err) => {
                write(
                    &mut stdout,
                    &json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": err.to_string()}}),
                )?;
                continue;
            }
        };
        // Notifications carry no id and get no answer.
        let Some(id) = message.get("id").cloned() else {
            continue;
        };
        let method = message
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        let response = match method {
            "initialize" => json!({"jsonrpc": "2.0", "id": id, "result": initialize(&params)}),
            "ping" => json!({"jsonrpc": "2.0", "id": id, "result": {}}),
            "tools/list" => json!({"jsonrpc": "2.0", "id": id, "result": {"tools": tools()}}),
            "tools/call" => {
                json!({"jsonrpc": "2.0", "id": id, "result": call(&mut library, &params)})
            }
            other => {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("unknown method {other}")}})
            }
        };
        write(&mut stdout, &response)?;
    }
    Ok(())
}

fn write(out: &mut impl Write, message: &Value) -> Result<()> {
    let mut text = serde_json::to_string(message)?;
    text.push('\n');
    out.write_all(text.as_bytes())?;
    out.flush()?;
    Ok(())
}

fn initialize(params: &Value) -> Value {
    const SUPPORTED: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
    let requested = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let version = SUPPORTED
        .iter()
        .find(|v| **v == requested)
        .unwrap_or(&SUPPORTED[0]);
    json!({
        "protocolVersion": version,
        "capabilities": {"tools": {}},
        "serverInfo": {
            "name": "ratz",
            "title": "Ratz (CPAP, oximeter ring, sleep mat)",
            "version": env!("CARGO_PKG_VERSION"),
        },
        "instructions": INSTRUCTIONS,
    })
}

fn date_schema() -> Value {
    json!({
        "type": "string",
        "description": "Night key as YYYY-MM-DD: the date of the EVENING the night starts.",
    })
}

fn tools() -> Value {
    let read_only = json!({"readOnlyHint": true, "openWorldHint": false});
    json!([
        {
            "name": "list_nights",
            "title": "List nights",
            "description": "Every night that was found, with hours with the mask on, AHI, where \
                            the figures come from, which sources have data for it, and the CPAP \
                            clock lag applied. Night keys are evening dates.",
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false},
            "annotations": read_only,
        },
        {
            "name": "get_night",
            "title": "Night figures",
            "description": "One night in full: hours, AHI, the obstructive and central index, \
                            every event kind by name, pressure and leak percentiles, the share \
                            of time at the maximum pressure, the settings in force, the ring's \
                            oxygen and pulse figures with OSCAR's SpO2 drops and pulse changes, \
                            the mat's time per stage, and events per sleep stage.",
            "inputSchema": {
                "type": "object",
                "properties": {"date": date_schema()},
                "required": ["date"],
                "additionalProperties": false,
            },
            "annotations": read_only,
        },
        {
            "name": "get_timeline",
            "title": "Night timeline",
            "description": "One night step by step on one real-time axis: leak percentiles, \
                            obstruction level, pressure, obstructive and central events, the \
                            mat's stage and heart rate, and the ring's oxygen, pulse and \
                            movement.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "date": date_schema(),
                    "step_seconds": {
                        "type": "integer",
                        "minimum": 1,
                        "description": format!("Seconds per step; {DEFAULT_STEP_SECONDS} by default."),
                    },
                },
                "required": ["date"],
                "additionalProperties": false,
            },
            "annotations": read_only,
        },
        {
            "name": "get_events",
            "title": "Night events",
            "description": "Every event the device scored during a night, with its start, end \
                            and duration in both the device clock and real local time, its \
                            strength, and the OSCAR channel it belongs to.",
            "inputSchema": {
                "type": "object",
                "properties": {"date": date_schema()},
                "required": ["date"],
                "additionalProperties": false,
            },
            "annotations": read_only,
        },
        {
            "name": "compare_periods",
            "title": "Compare two periods",
            "description": "Pooled AHI of two periods of nights with a 95 % interval of the \
                            difference, and a plain label for it. At least five nights per \
                            period are needed.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "before_from": date_schema(),
                    "before_to": date_schema(),
                    "after_from": date_schema(),
                    "after_to": date_schema(),
                },
                "required": ["before_from", "before_to", "after_from", "after_to"],
                "additionalProperties": false,
            },
            "annotations": read_only,
        },
        {
            "name": "list_sources",
            "title": "List sources",
            "description": "Which of the three sources were found, where, and what they hold.",
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false},
            "annotations": read_only,
        },
    ])
}

fn call(library: &mut Option<Library>, params: &Value) -> Value {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let arguments = params.get("arguments").cloned().unwrap_or(Value::Null);
    match run(library, &name, &arguments) {
        Ok((text, structured)) => json!({
            "content": [{"type": "text", "text": text}],
            "structuredContent": structured,
        }),
        Err(err) => json!({
            "content": [{"type": "text", "text": err.to_string()}],
            "isError": true,
        }),
    }
}

fn run(library: &mut Option<Library>, name: &str, arguments: &Value) -> Result<(String, Value)> {
    if library.is_none() {
        *library = Some(Library::open()?);
    }
    let library = library.as_ref().expect("library");
    let date = || -> Result<NaiveDate> {
        arguments
            .get("date")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("date is required"))?
            .parse::<NaiveDate>()
            .map_err(|e| anyhow!("date: {e}"))
    };
    match name {
        "list_nights" => {
            let text = report::nights_table(library)?;
            Ok((text, json!({"nights": library.nights()?})))
        }
        "get_night" => {
            let night = library.night(date()?)?;
            let structured = serde_json::to_value(&night)?;
            Ok((report::night_text(&night), structured))
        }
        "get_timeline" => {
            let step = arguments
                .get("step_seconds")
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_STEP_SECONDS as u64) as usize;
            let timeline = library.timeline(date()?, step)?;
            let structured = serde_json::to_value(&timeline)?;
            Ok((report::timeline_table(&timeline), structured))
        }
        "get_events" => {
            let date = date()?;
            let events = library.events(date)?;
            let structured = serde_json::to_value(&events)?;
            Ok((report::events_table(date, &events), json!({"events": structured})))
        }
        "compare_periods" => {
            let pick = |key: &str| -> Result<NaiveDate> {
                arguments
                    .get(key)
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("{key} is required"))?
                    .parse::<NaiveDate>()
                    .map_err(|e| anyhow!("{key}: {e}"))
            };
            let comparison = library.compare(
                (pick("before_from")?, pick("before_to")?),
                (pick("after_from")?, pick("after_to")?),
            )?;
            Ok((
                report::comparison_text(&comparison),
                report::comparison_json(&comparison),
            ))
        }
        "list_sources" => {
            let sources = library.sources();
            let structured = serde_json::to_value(&sources)?;
            Ok((
                report::sources_table(&sources),
                json!({"sources": structured}),
            ))
        }
        other => Err(anyhow!("unknown tool {other}")),
    }
}
