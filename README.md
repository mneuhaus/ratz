<p align="center">
  <img src="site/img/icon.png" width="96" height="96" alt="">
</p>

<h1 align="center">Ratz</h1>

<p align="center">
  <strong>One night of sleep data on one real-time axis</strong>: a CPAP machine, an oximeter
  ring and an under-mattress sleep mat, read from their own files and lined up on the same
  clock.<br>
  It reads files only. No account, no cloud, nothing uploaded anywhere.
</p>

<p align="center">
  <a href="https://github.com/mneuhaus/ratz/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/mneuhaus/ratz?color=257de0&labelColor=16171a"></a>
  <a href="https://github.com/mneuhaus/ratz/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/mneuhaus/ratz/ci.yml?branch=main&label=CI&labelColor=16171a"></a>
  <img alt="Platform" src="https://img.shields.io/badge/macOS%2011%2B-9498a0?labelColor=16171a">
  <a href="LICENSE"><img alt="License: GPL-3.0-only" src="https://img.shields.io/badge/license-GPL--3.0--only-00b894?labelColor=16171a"></a>
</p>

<p align="center">
  <a href="https://mneuhaus.github.io/ratz/">Website</a> ·
  <a href="https://github.com/mneuhaus/ratz/releases/latest">Download</a> ·
  <a href="#the-two-views">The two views</a> ·
  <a href="#mcp-server-for-agents">MCP server</a> ·
  <a href="#how-the-device-files-are-read">How the files are read</a>
</p>

![The Ratz night view: the night in brief as plain sentences, six figures above the chart, and stacked lanes for sleep stages, breathing events, events an hour, pressure, leak and oxygen on one shared time axis](site/img/night-light.png)

## What it does

- **Puts three devices on one clock.** The machine keeps its own time, the ring exports from a
  phone app, the mat writes one file a night. Ratz corrects the machine's clock, takes ring and
  mat times as the real time they already are, and draws everything on one axis, so an event and
  the oxygen drop that went with it sit one above the other.
- **Says it in plain words first.** The window opens with the night written out in four to six
  sentences — the same ones `ratz brief` prints — before any curve has to be read. Nothing
  anywhere is called good or bad.
- **Six figures with your own context.** Hours with the mask, events an hour, pressure, leak,
  oxygen and the mat's sleep estimate, each with a quiet third line giving the middle value of
  the fortnight before, so a figure is read against your own nights rather than a threshold.
- **Zoom from a night to a breath.** The wheel or trackpad goes from the whole night down to
  about two minutes, where the breathing lane swaps from the night's minute volume to the flow
  waveform.
- **A trend across every night** with every change of the machine's settings marked, and a
  before/after comparison of the pooled events per hour with its 95 % interval, written out in
  words.
- **Readable by an agent.** `ratz mcp` is a read-only Model Context Protocol server over the
  same engine, and every CLI command takes `--json`.

## Download

| Platform | Download |
| --- | --- |
| macOS 11+ (Apple Silicon and Intel) | [Ratz-1.0.0-macos-universal.dmg](https://github.com/mneuhaus/ratz/releases/latest) · CLI only: [tar.gz](https://github.com/mneuhaus/ratz/releases/latest) |

Checksums are attached to the [release](https://github.com/mneuhaus/ratz/releases/latest).

Drag Ratz to Applications. The build is ad-hoc signed but **not notarized**, so macOS blocks the
first start: double-click Ratz, then open *System Settings → Privacy & Security*, scroll to the
message about Ratz and choose *Open Anyway* (on older versions of macOS, right-click the app →
*Open*). The command line tool is inside the app:
`/Applications/Ratz.app/Contents/MacOS/ratz`.

No data at hand? `RATZ_DEMO=1` starts the app on sixty invented nights.

## Setup

No path to anyone's data is in this repository or in the app. Every source is named in a
configuration file outside it, by default
`~/Library/Application Support/Ratz/config.toml`:

```toml
cpap_card = "~/cpap-card"                        # the folder holding config.pscfg
ring_csv  = ["~/ring-exports", "~/old-ring.csv"] # folders or single .csv files
mat_json  = "~/mat-nights"                       # one JSON per night
```

Every key is optional; a source that is not configured is reported as absent. `RATZ_CONFIG`
points at another configuration file, `RATZ_HOME` at another configuration directory. A leading
`~/` is expanded.

### The clock file

`clock.toml` sits next to it and holds everything about the CPAP's clock:

```toml
timezone = "Europe/Berlin"          # optional, the default
device_utc_offset_minutes = 60      # optional, the default
nap_detection_from = "2001-01-02"   # optional, see "The night rule"

[[anchor]]
date = "2001-01-02"                 # night key: the evening the night starts
seconds = 600                       # real time minus device time
note = "how it was measured"
```

Each `[[anchor]]` is one measurement of how far the machine's clock runs behind, for one night.
Between two anchors the lag is interpolated linearly; before the first and after the last the
nearest one is held. Every night reports its lag and whether it was `measured`, `interpolated`,
`extrapolated`, or `none` when there are no anchors at all.

## The two views

The night list is on the left, newest first. A switch in the title bar picks one of the two
views.

### Night

The night's title, then **the night in brief** — four to six plain sentences from `ratz-core`,
the same ones `ratz brief` prints. Then the six figures. Then the chart, on one shared axis in
real local time, with six lanes always present (sleep stages, the scored events, events an hour,
pressure, leak, oxygen) and **More tracks** switching breathing, pulse or movement on one at a
time. Time without the mask on is shaded, so a gap is not read as a flat line.

- The **event lane** names its colours beside it and carries a quiet bracket over the densest
  hour of the night with its count; clicking the bracket zooms to that hour.
- The **pressure lane** draws the pressure the machine regulated to as a clean line, the relief
  level it drops to while breathing out as a thinner one when the two differ, and what was
  measured at the mask as a pale band behind both. The configured range is two hairlines with
  their values.
- The **pulse lane** tells the ring and the mat apart by tone and line weight, and names both.
- A **crosshair** follows the pointer and the strip over the chart reads every lane at that
  moment; clicking an event mark names it with its start and duration.
- **Wheel or trackpad** zooms around the pointer, **dragging, a sideways scroll or ← →** pans,
  **a double-click or esc** shows the whole night again, **↑ ↓** walk through the nights.
- A night the card holds no curves for shows the few figures the machine's own daily summary has
  and one sentence saying why there is nothing to draw, instead of an empty chart box.

### Trend

Every night on one date axis: events an hour as one dot a night (hollow for a night the card
holds no curves for), the middle value of each night and the thirteen before it as a line, a
hairline at five, the hours with the mask underneath, and small marks for the nights the ring
and the mat have something for. Every
change of the machine's settings is a vertical marker with its range; for nights with no raw
files the settings come from the machine's own daily statistics, so the history does not break
where the raw files stop.

Under the chart, **Before and after**: pick a settings change and the comparison is put into
words — the pooled events per hour on either side, over how many nights, and the 95 % interval
of the difference, with the outcome said plainly (lower, higher, within the spread, not clear, or
not enough nights yet). Two free date ranges are a job for `ratz compare` on the command line.

## Command line

```sh
ratz sources                      # what was found where
ratz nights [--json]              # every night: hours, AHI, sources, clock lag
ratz night <YYYY-MM-DD> [--json]  # one night in full
ratz brief <date> [--english]     # the night in four to six plain sentences
ratz trend [--english] [--json]   # every night on one date axis, with the settings changes
ratz timeline <date> [--step 300] [--json]
ratz events <date> [--include-naps] [--json]
ratz compare --before A..B --after C..D
ratz mcp                          # Model Context Protocol server on stdio, read-only
```

Dates are night keys. `brief` and `trend` write German unless `--english` is given; every
command takes `--json`.

The nights below are invented, with round numbers, to show the shape of the output:

```
$ ratz nights | tail -6
2001-02-08   7.00  5.00  raw      CDRM          600 s Interpolated
2001-02-09   6.50  4.00  raw      CDRM          600 s Interpolated
2001-02-10   7.50  6.00  device   -D--          600 s Interpolated

60 nights. Sources: C raw CPAP files, D device statistics, R ring, M mat.
The night key is the date of the evening the night starts.

$ ratz brief 2001-02-08 --english
The mask ran for 7:00 h in two sessions, from 22:30 to 06:00.
The machine counted 35 breathing events, 5.0 an hour, of which 3.0 an hour were
obstructive and 2.0 central; the middle value of the 14 nights before was 6.0.
They sat closest together between 02:00 and 03:00: 12 of 35.
The pressure was regulated between 6.0 and 12.0 hPa and averaged 9.0 hPa.
Oxygen sat at 95 % on average and reached down to 88 %; it was under 90 % for 4 min,
and 20 dips were counted.
The mat estimates 6 h 20 min of sleep, 1 h 30 min of it REM and 1 h 00 min deep.

$ ratz compare --before 2001-01-02..2001-01-21 --after 2001-01-22..2001-02-10
Pooled AHI before 7.00 /h over 20 nights, after 5.00 /h over 20 nights.
Change -2.00 /h, 95 % interval -3.00 to -1.00.
Label: lower after the change
```

## MCP server for agents

`ratz mcp` is a read-only Model Context Protocol server on stdio. Register it once:

```sh
# Claude Code
claude mcp add --scope user ratz -- /Applications/Ratz.app/Contents/MacOS/ratz mcp

# Codex (~/.codex/config.toml)
[mcp_servers.ratz]
command = "/Applications/Ratz.app/Contents/MacOS/ratz"
args = ["mcp"]
```

| Tool | What it returns |
| --- | --- |
| `list_nights` | every night with hours, AHI, which sources have something, and the clock lag |
| `get_night` | one night in full: figures, events by kind, sessions, ring, mat, events per sleep stage |
| `get_timeline` | the night step by step across all sources, one row per step |
| `get_events` | every event the device scored, in device time and in real time |
| `compare_periods` | the pooled events per hour of two periods with the 95 % interval of the difference |
| `list_sources` | what was found where |

The server tells the agent that the times are real local time, what the night key means, that
mat stages are the mat's estimate, and to report numbers without drawing medical conclusions.

Things to ask an agent: *"Read last week's nights and tell me which one stands out and why"*,
*"Compare the three weeks before the pressure change with the three weeks after"*, *"List the
events of that night with the oxygen reading at each one"*.

## How the device files are read

| Source | Device | Files |
| --- | --- | --- |
| CPAP | Löwenstein prisma SMART | the SD card: `config.pscfg`, `statistic.psstat`, `<serial folder>/<YYYYMMDD>/<n>/signal_<id>.wmedf` and `event_<id>.xml` |
| Oximeter ring | Wellue O2Ring | CSV exported by the ViHealth phone app, one row every four seconds |
| Sleep mat | Withings Sleep Analyzer | a folder of JSON files, one night each: the `summary` the Withings sleep API returns, plus that night's `segments` with their stage and per-minute series |

- The folder named after the device serial number is **discovered**, not configured: the serial
  in `config.pscfg` read as hexadecimal and printed as ten decimal digits, which is what the
  machine does (and what OSCAR does to find it).
- The ring CSV is UTF-8 with a byte order mark, and its header is localised, so the columns are
  found by keyword rather than by position. `--` means the ring had no reading. Ring timestamps
  are real local time already.
- The mat files have to be on disk already, saved by whatever fetches them; Ratz never contacts
  the Withings API. Every `.json` in the folder is tried and anything that is not a mat night is
  skipped; the night's date comes from `summary.date`, not from the file name. Mat stages are
  the device's estimate from movement, heart rate and breathing, not a scored polysomnogram.
- Other CPAP machines, rings and mats are **not supported**. Ratz is a personal tool for one
  person's own three devices; for a reader that covers many machines, see
  [OSCAR](https://www.sleepfiles.com/OSCAR/).

### The device clock

Two corrections stand between a device timestamp and real local time:

1. The machine's clock is **fixed at UTC+1** and does not follow daylight saving time. A reading
   is taken as UTC+1 and expressed in the configured zone — never with a hard-coded offset.
2. On top of that the clock **runs slow**. Each anchor in `clock.toml` is a measurement of how
   slow, for one night; between two anchors the lag is interpolated linearly, outside them the
   nearest anchor is held. Every night reports its lag and how it was arrived at.

Ring and mat timestamps need neither correction.

### The night rule

**A night is keyed by the date of the evening it starts.** The machine names its day folders that
way: its day turns over around noon, so a night that runs from the evening of the 2nd to the
morning of the 3rd is `2001-01-02`, and so is every figure Ratz reports for it.

- Every session in one device day folder makes the night, except short daytime sessions: under
  three hours and started between 11:00 and 21:00 local time. Start times only mean something
  once the machine's clock has been set, so `nap_detection_from` says from which night that test
  is applied.
- A session with an event file but no signal file still has its events counted; it just
  contributes no hours.
- A night with no raw files at all, or one whose raw files cover only a remnant, is reported
  from the **device's own daily statistics**. The device day runs noon to noon and includes
  naps, and such nights have no curves.

Every night says which sources have something for it and where its figures came from.

## Building

Rust (stable) and Xcode's command line tools, because GPUI compiles Metal shaders.

```sh
cargo run --release -p ratz-app         # the window
cargo run -p ratz-cli -- nights         # the CLI
RATZ_DEMO=1 cargo run --release -p ratz-app
scripts/bundle-macos.sh                 # dist/Ratz.app, ad-hoc signed, generated icon
scripts/release-macos.sh                # universal DMG, CLI tarball and SHA256SUMS into dist/
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

| Crate | Contents |
| --- | --- |
| `ratz-core` | the readers, the clock model, the night rule, the figures, the timeline, the sentences, the trend across every night, and the algorithms ported from OSCAR |
| `ratz-cli` | the `ratz` binary: the command line and the MCP server |
| `ratz-app` | the window, built on [GPUI](https://www.gpui.rs) via gpui-kit |

Environment switches for the app:

| Variable | What it does |
| --- | --- |
| `RATZ_DEMO=1` | sixty synthetic nights generated in code, for showing the window without any data |
| `RATZ_THEME=light\|dark` | overrides the system appearance |
| `RATZ_LANG=en\|de` | overrides the interface language (German when the locale starts with `de`) |
| `RATZ_WINDOW=1440x900` | the window size when no place is remembered yet |
| `RATZ_WINDOW_POS=x,y` | opens the window at a place in global screen points |
| `RATZ_BACKGROUND=1` | opens the window without focus and without activating the app, and leaves the remembered window place alone — for scripted screenshots |
| `RATZ_SCREEN=night\|trend` | which of the two views it opens on |
| `RATZ_NIGHT=<YYYY-MM-DD>` | opens that night instead of the newest |
| `RATZ_VIEW=<HH:MM>+<minutes>` | opens the chart on that part of the night |
| `RATZ_CURSOR=<HH:MM[:SS]>` | puts the crosshair there |
| `RATZ_LANES=flow,pulse,movement` | switches those extra tracks on without remembering it |
| `RATZ_DETAILS=1` | opens the details section without remembering it |
| `RATZ_TRACE=1` | reports what the reader sends, what each frame had to draw with, and how long a paint takes |

`RATZ_CONFIG` and `RATZ_HOME` move the configuration file and the configuration directory, for
the window and the command line alike.

Everything from `RATZ_SCREEN` down exists so the window can be shown in a given state without
anybody touching the mouse; they drive the same state the mouse and the keyboard do, and
`RATZ_LANES`, `RATZ_DETAILS` and a background launch deliberately write nothing.

The tests run on synthetic fixtures built in code — a hand-assembled WMEDF file, a prisma event
XML, a few CSV rows, a made-up mat night, nights of figures invented for the purpose. The
sentences are checked word for word in both languages. The window itself is tested headless, with
real wheel, drag, click and key events going into a real window opened on the generated nights.

## Privacy

Ratz opens the paths named in the configuration file and reads them. There is no account and
nothing to sign in to, and nothing about anybody's nights is uploaded anywhere. No source file
is ever written to. The one file Ratz writes is
`~/Library/Application Support/Ratz/state.toml`, which remembers which extra tracks are switched
on and whether the details section is open — nothing about anybody's nights.

No recording of anybody's sleep and no path to anybody's data is in this repository, and the
commit hooks refuse to let one in:

```sh
git config core.hooksPath .githooks
brew install gitleaks
```

## Not a medical device

Ratz draws and describes what three devices recorded, and nothing more. It gives no advice,
makes no diagnosis, calls no figure good or bad, and is not a medical device. The figures are
the machine's own scoring and two consumer sensors' estimates, not a sleep study. Anything that
matters belongs with the people treating you.

## Credits

Parts of `ratz-core` are **ported from OSCAR**, release 2.2.0 (commit `60c553ba`), by **The
OSCAR Team**, which itself grew out of **SleepyHead** by **Mark Watkins**. Every file holding
ported logic names the OSCAR file and functions it came from, in its header comment:

| File | Ported from |
| --- | --- |
| `wmedf.rs` | `edfparser.cpp` (`EDFInfo::getStartDT`, `parseHeader`, `Parse`), `prisma_loader.cpp` (`WMEDFInfo::ParseSignalData`, `Read8S`, `Read8U`, `PrismaImport::AddWaveform`) |
| `prisma_events.rs` | `prisma_loader.cpp` (`PrismaEventFile`, `PrismaImport::AddEvents`, the prisma SMART settings block of `PrismaImport::run`), `prisma_loader.h` (the parameter, mode and event enums) |
| `card.rs` | `prisma_loader.cpp` (`Detect`, `PeekInfoFromConfig`, `Open`, `ScanFiles`, `ImportDataDir`) |
| `calcs.rs` | `calcs.cpp` (`oximetryReadings`, `spo2Percentile`, `calcSPO2Drop`, `calcPulseChange`, `calcAHIGraph`), `csvoximetry.cpp` (`reading`, `addChannel`, the gap split in `parse`), `profiles.h` (the defaults), `schema.cpp` (`ahiChannels`) |
| `insights.rs` | `insights.cpp` (`pooledAhi`, `pooledAhiError`, `tCritical95`, `compareRxPeriods`), `insights.h` |

See [OSCAR](https://www.sleepfiles.com/OSCAR/). Ratz is not affiliated with Löwenstein Medical,
Wellue or Withings.

## License

Because of the ported code, Ratz as a whole is under the **GNU General Public License, version 3
only** — see [LICENSE](LICENSE).
