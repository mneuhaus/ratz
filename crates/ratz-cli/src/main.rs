//! `ratz`: one night from the CPAP, the oximeter ring and the sleep mat on one axis.
//!
//! Every source is named in `~/Library/Application Support/Ratz/config.toml`;
//! `RATZ_CONFIG` points at another file, `RATZ_HOME` at another directory.
//! The CPAP clock correction lives next to it in `clock.toml`.

mod mcp;
mod report;

use anyhow::{bail, Context, Result};
use chrono::NaiveDate;
use clap::{Parser, Subcommand};
use ratz_core::{timeline::DEFAULT_STEP_SECONDS, Library};

#[derive(Parser)]
#[command(
    name = "ratz",
    version,
    about = "One night of sleep data on one real-time axis",
    long_about = "Reads a Löwenstein prisma CPAP card, a Wellue O2Ring CSV export and Withings \
                  sleep mat nights, and puts them on one real-time axis.\n\n\
                  A night is keyed by the date of the evening it starts. CPAP times are \
                  corrected for the device's fixed UTC+1 clock and for the measured per-night \
                  lag in clock.toml; ring and mat times are real time already."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List every night that was found.
    Nights {
        /// Print JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// The figures of one night.
    Night {
        /// Night key, the evening the night starts, as YYYY-MM-DD.
        date: String,
        #[arg(long)]
        json: bool,
    },
    /// "Die Nacht in Kürze": one night as a handful of plain sentences, exactly as the window
    /// shows them above the chart.
    Brief {
        /// Night key, the evening the night starts, as YYYY-MM-DD.
        date: String,
        /// Write the sentences in English instead of German.
        #[arg(long)]
        english: bool,
        #[arg(long)]
        json: bool,
    },
    /// Every night on one date axis: events per hour, the rolling middle value over a
    /// fortnight, and every change of the device settings.
    Trend {
        #[arg(long)]
        english: bool,
        #[arg(long)]
        json: bool,
    },
    /// One night step by step across all sources.
    Timeline {
        date: String,
        /// Seconds per step.
        #[arg(long, default_value_t = DEFAULT_STEP_SECONDS)]
        step: usize,
        #[arg(long)]
        json: bool,
    },
    /// Every event the device scored during one night.
    Events {
        date: String,
        /// Include the short daytime sessions the night rule leaves out.
        #[arg(long)]
        include_naps: bool,
        #[arg(long)]
        json: bool,
    },
    /// Compare the pooled AHI of two periods of nights.
    Compare {
        /// First period, as YYYY-MM-DD..YYYY-MM-DD.
        #[arg(long)]
        before: String,
        /// Second period, as YYYY-MM-DD..YYYY-MM-DD.
        #[arg(long)]
        after: String,
        #[arg(long)]
        json: bool,
    },
    /// What was found where.
    Sources {
        #[arg(long)]
        json: bool,
    },
    /// Serve the Model Context Protocol on stdin and stdout.
    Mcp,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    // The server opens the library on its first call, so it starts even with nothing configured.
    if matches!(cli.command, Command::Mcp) {
        return mcp::serve();
    }
    let library = Library::open().context("opening the Ratz library")?;
    match cli.command {
        Command::Nights { json } => {
            if json {
                print(&report::nights_json(&library)?);
            } else {
                print!("{}", report::nights_table(&library)?);
            }
        }
        Command::Night { date, json } => {
            let night = library.night(parse_date(&date)?)?;
            if json {
                print(&serde_json::to_value(&night)?);
            } else {
                print!("{}", report::night_text(&night));
            }
        }
        Command::Brief {
            date,
            english,
            json,
        } => {
            let date = parse_date(&date)?;
            let lang = language(english);
            if json {
                print(&serde_json::json!({
                    "date": date,
                    "sentences": library.brief(date, lang)?,
                    "facts": library.night_facts(date)?,
                }));
            } else {
                print!("{}", report::brief_text(&library.brief(date, lang)?));
            }
        }
        Command::Trend { english, json } => {
            let trend = library.trend(language(english))?;
            if json {
                print(&serde_json::to_value(&trend)?);
            } else {
                print!("{}", report::trend_table(&trend));
            }
        }
        Command::Timeline { date, step, json } => {
            let timeline = library.timeline(parse_date(&date)?, step)?;
            if json {
                print(&serde_json::to_value(&timeline)?);
            } else {
                print!("{}", report::timeline_table(&timeline));
            }
        }
        Command::Events {
            date,
            include_naps,
            json,
        } => {
            let date = parse_date(&date)?;
            let events = if include_naps {
                library.all_events(date)?
            } else {
                library.events(date)?
            };
            if json {
                print(&serde_json::to_value(&events)?);
            } else {
                print!("{}", report::events_table(date, &events));
            }
        }
        Command::Compare {
            before,
            after,
            json,
        } => {
            let comparison = library.compare(parse_range(&before)?, parse_range(&after)?)?;
            if json {
                print(&report::comparison_json(&comparison));
            } else {
                print!("{}", report::comparison_text(&comparison));
            }
        }
        Command::Sources { json } => {
            let sources = library.sources();
            if json {
                print(&serde_json::to_value(&sources)?);
            } else {
                print!("{}", report::sources_table(&sources));
            }
        }
        Command::Mcp => unreachable!("handled above"),
    }
    Ok(())
}

fn print(value: &serde_json::Value) {
    println!("{}", serde_json::to_string_pretty(value).unwrap_or_default());
}

/// German unless `--english` was given: the sentences are written for the owner, who reads
/// German, and the English wording exists so the two can be compared.
fn language(english: bool) -> ratz_core::Lang {
    if english {
        ratz_core::Lang::En
    } else {
        ratz_core::Lang::De
    }
}

fn parse_date(text: &str) -> Result<NaiveDate> {
    text.parse::<NaiveDate>()
        .with_context(|| format!("{text} is not a date of the form YYYY-MM-DD"))
}

fn parse_range(text: &str) -> Result<(NaiveDate, NaiveDate)> {
    let Some((from, to)) = text.split_once("..") else {
        bail!("{text} is not a range of the form YYYY-MM-DD..YYYY-MM-DD");
    };
    Ok((parse_date(from)?, parse_date(to)?))
}
