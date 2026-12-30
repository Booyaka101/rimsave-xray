//! Command-line entry point matching the v1.5.0 CLI flags, output, and exit codes.

use std::fs::{self, OpenOptions};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};
use clap::Parser;
use serde::Serialize;

use crate::discover::{find_game, list_saves, resolve_save, saves_dir, Game};
use crate::drift::{analyze_series, format_drift_lines, DriftSeriesJson};
use crate::errors::{AppError, Result};
use crate::fmt::{display_path, expand_user, mb, path_to_file_uri, resolve_clean, to_pretty_json};
use crate::mods;
use crate::prune::{format_prune_lines, prune_save, PruneResultJson};
use crate::report::{build_html, summary_lines};
use crate::rules::{evaluate, Finding};
use crate::scan::{stream_scan, ScanJson};
use crate::VERSION;

pub const DEFAULT_REPORT: &str = "rimsavexray-report.html";

#[derive(Debug, Parser)]
#[command(
    name = "rimsavexray",
    version = VERSION,
    about = "See inside your RimWorld save: a read-only report of every byte and every lag-driving count, per section and per mod, with a ranked fix list."
)]
pub struct Args {
    /// A .rws / .rws.gz file path, a folder of saves, or an in-game save name;
    /// with no argument the newest save is used (or you are asked, in the double-clicked exe).
    pub save: Option<String>,

    /// The RimWorld install folder, if Steam cannot be found (or set RIMWORLD_DIR).
    #[arg(long, value_name = "PATH")]
    pub game: Option<String>,

    /// Print the full result as JSON instead of the text summary.
    #[arg(long)]
    pub json: bool,

    /// Where to write the HTML report (default: rimsavexray-report.html in the current folder; use 'none' to skip it).
    #[arg(long, value_name = "FILE", default_value = DEFAULT_REPORT)]
    pub out: String,

    /// List the saves in the Saves folder and exit.
    #[arg(long)]
    pub list: bool,

    /// Open the HTML report in your browser when done.
    #[arg(long)]
    pub open: bool,

    /// Conservatively prune unreferenced Filth_* and zero-referenced dead world pawns to a verified copy.
    #[arg(long)]
    pub prune: bool,

    /// Output path for pruned save copy (default: <stem>.pruned.rws; ending in .gz writes gzipped XML; implies --prune).
    #[arg(long = "prune-out", value_name = "FILE")]
    pub prune_out: Option<String>,

    /// Preview pruning without writing any file and report reference-graph proof (implies --prune).
    #[arg(long = "dry-run")]
    pub dry_run: bool,

    /// Compare 2+ saves sorted by ticksGame and report tick-normalized leak slopes (bytes/day, counts/day) and mod attribution.
    #[arg(long, value_name = "SAVE", num_args = 1..)]
    pub series: Option<Vec<String>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ModAttrJson {
    package_id: String,
    name: String,
    steam_id: String,
    installed: bool,
    label: String,
    defs: u64,
    things_in_save: u64,
    bytes: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AttributionJson {
    mods: Vec<ModAttrJson>,
    unattributed_bytes: u64,
    unattributed_defs: u64,
    warnings: Vec<String>,
}

#[derive(Serialize)]
struct ScanPayload {
    rimsavexray: &'static str,
    scan: ScanJson,
    attribution: AttributionJson,
    findings: Vec<Finding>,
}

#[derive(Serialize)]
struct PrunePayload {
    rimsavexray: &'static str,
    prune: PruneResultJson,
}

#[derive(Serialize)]
struct SeriesPayload {
    rimsavexray: &'static str,
    series: DriftSeriesJson,
    warnings: Vec<String>,
}

fn find_game_optional(
    explicit: Option<&str>,
    strict_explicit: bool,
) -> Result<(Option<Game>, Vec<String>)> {
    let path = explicit.map(PathBuf::from);
    match find_game(path.as_deref()) {
        Ok(g) => Ok((Some(g), Vec::new())),
        Err(err) => {
            if explicit.is_some() && strict_explicit {
                return Err(err);
            }
            Ok((
                None,
                vec![format!(
                    "mods could not be attributed by owner: {err} Counts and bytes are still exact."
                )],
            ))
        }
    }
}

fn writable_report_path(path: &str) -> PathBuf {
    let out = expand_user(path);
    if out.is_absolute() {
        return out;
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let target = resolve_clean(&cwd.join(&out));
    if OpenOptions::new()
        .create(true)
        .append(true)
        .open(&target)
        .is_ok()
    {
        return target;
    }
    let fallback_base = std::env::var_os("TEMP")
        .map(PathBuf::from)
        .or_else(crate::fmt::home_dir)
        .unwrap_or_else(std::env::temp_dir);
    let fallback = fallback_base.join(&out);
    println!(
        "{} is not writable; writing the report to {} instead.",
        display_path(&target),
        display_path(&fallback)
    );
    fallback
}

fn prompt_save() -> Result<PathBuf> {
    let folder = saves_dir();
    let saves = list_saves(Some(&folder));
    if saves.is_empty() {
        return Err(AppError::user(format!(
            "no saves found in {}. Save the game once, or drop a .rws file next to this program and drag it in.",
            display_path(&folder)
        )));
    }
    println!("Saves in {}:", display_path(&folder));
    for (i, p) in saves.iter().enumerate() {
        let meta = fs::metadata(p).ok();
        let sz = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let when = meta
            .and_then(|m| m.modified().ok())
            .map(|t| {
                let dt: DateTime<Local> = DateTime::from(t);
                dt.format("%Y-%m-%d %H:%M").to_string()
            })
            .unwrap_or_else(|| "unknown".to_string());
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        println!("  {:2}. {}  ({}, {when})", i + 1, name, mb(sz as f64));
    }
    let stdin = io::stdin();
    let mut line = String::new();
    loop {
        print!(
            "Scan which save? [1-{}, Enter = 1, or a file path] ",
            saves.len()
        );
        let _ = io::stdout().flush();
        line.clear();
        let n = stdin.read_line(&mut line)?;
        if n == 0 {
            return Err(AppError::user("no save chosen; nothing was scanned."));
        }
        let answer = line.trim().trim_matches('"');
        if answer.is_empty() {
            return Ok(saves[0].clone());
        }
        if crate::fmt::is_ascii_digits(answer) {
            if let Ok(idx) = answer.parse::<usize>() {
                if (1..=saves.len()).contains(&idx) {
                    return Ok(saves[idx - 1].clone());
                }
            }
        }
        let cand = expand_user(answer);
        if cand.is_file() {
            return Ok(resolve_clean(&cand));
        }
        match resolve_save(Some(answer)) {
            Ok(p) => return Ok(p),
            Err(_) => {
                println!(
                    "  {answer}: not a number from the list, nor an existing .rws file. Try again."
                );
            }
        }
    }
}

fn run_prune(args: &Args, interactive: bool) -> Result<()> {
    let save_path = if interactive {
        prompt_save()?
    } else {
        resolve_save(args.save.as_deref())?
    };
    let out_path = args.prune_out.as_deref().map(Path::new);
    let result = prune_save(&save_path, out_path, args.dry_run, false)?;
    if args.json {
        let payload = PrunePayload {
            rimsavexray: VERSION,
            prune: result.to_json(),
        };
        let encoded = to_pretty_json(&payload)
            .map_err(|e| AppError::internal(format!("json encode failed: {e}")))?;
        println!("{encoded}");
        return Ok(());
    }
    for line in format_prune_lines(&result) {
        println!("{line}");
    }
    Ok(())
}

fn run_series(args: &Args) -> Result<()> {
    let mut raw_saves = Vec::new();
    if let Some(first) = &args.save {
        raw_saves.push(first.as_str());
    }
    if let Some(rest) = &args.series {
        for s in rest {
            raw_saves.push(s.as_str());
        }
    }
    if raw_saves.len() < 2 {
        return Err(AppError::user("--series requires at least 2 saves."));
    }
    let resolved: Vec<PathBuf> = raw_saves
        .into_iter()
        .map(|s| resolve_save(Some(s)))
        .collect::<Result<Vec<_>>>()?;
    let (game, mut warnings) = find_game_optional(args.game.as_deref(), true)?;
    let series = analyze_series(&resolved, game.as_ref())?;
    if args.json {
        warnings.extend(series.warnings.iter().cloned());
        let payload = SeriesPayload {
            rimsavexray: VERSION,
            series: series.to_json(),
            warnings,
        };
        let encoded = to_pretty_json(&payload)
            .map_err(|e| AppError::internal(format!("json encode failed: {e}")))?;
        println!("{encoded}");
        return Ok(());
    }
    for line in format_drift_lines(&series, 5) {
        println!("{line}");
    }
    for w in warnings {
        eprintln!("note: {w}");
    }
    Ok(())
}

pub fn run_args(args: &Args) -> Result<()> {
    let interactive = args.save.is_none() && io::stdin().is_terminal();
    if args.list {
        for p in list_saves(None) {
            let sz = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            println!("{name}  ({})", mb(sz as f64));
        }
        return Ok(());
    }

    let want_prune = args.prune || args.prune_out.is_some() || args.dry_run;
    let want_series = args.series.is_some();
    if want_prune && want_series {
        return Err(AppError::user("--prune and --series cannot be combined."));
    }
    if want_prune {
        return run_prune(args, interactive);
    }
    if want_series {
        return run_series(args);
    }

    let save_path = if interactive {
        prompt_save()?
    } else {
        resolve_save(args.save.as_deref())?
    };
    let (game, mut attr_warnings) = find_game_optional(args.game.as_deref(), false)?;

    let result = stream_scan(&save_path)?;
    let mut attribution = mods::attribute(&result, game.as_ref());
    attr_warnings.extend(attribution.warnings);
    attribution.warnings = attr_warnings;
    let findings = evaluate(&result, &attribution);

    let report_path = if !args.out.eq_ignore_ascii_case("none") {
        let rp = writable_report_path(&args.out);
        let html = build_html(&result, &attribution, &findings);
        fs::write(&rp, html.as_bytes())?;
        Some(rp)
    } else {
        None
    };

    if args.json {
        let payload = ScanPayload {
            rimsavexray: VERSION,
            scan: result.to_json(),
            attribution: AttributionJson {
                mods: attribution
                    .mods
                    .iter()
                    .map(|m| ModAttrJson {
                        package_id: m.package_id.clone(),
                        name: m.name.clone(),
                        steam_id: m.steam_id.clone(),
                        installed: m.installed,
                        label: m.label(),
                        defs: m.def_count,
                        things_in_save: m.thing_count,
                        bytes: m.bytes,
                    })
                    .collect(),
                unattributed_bytes: attribution.unattributed_bytes,
                unattributed_defs: attribution.unattributed_defs,
                warnings: attribution.warnings.clone(),
            },
            findings,
        };
        let encoded = to_pretty_json(&payload)
            .map_err(|e| AppError::internal(format!("json encode failed: {e}")))?;
        println!("{encoded}");
        return Ok(());
    }

    for line in summary_lines(&result, &attribution, &findings, report_path.as_deref()) {
        println!("{line}");
    }
    for w in &attribution.warnings {
        eprintln!("note: {w}");
    }
    if args.open {
        if let Some(rp) = report_path {
            let _ = webbrowser::open(&path_to_file_uri(&rp));
        }
    }
    Ok(())
}

fn pause_if_double_clicked(has_argv: bool) {
    if has_argv || !io::stdin().is_terminal() {
        return;
    }
    print!("\nPress Enter to close this window.");
    let _ = io::stdout().flush();
    let mut discard = String::new();
    let _ = io::stdin().read_line(&mut discard);
}

pub fn main_with_args(raw_argv: &[String]) -> i32 {
    let has_argv = !raw_argv.is_empty();
    let args = match Args::try_parse_from(
        std::iter::once("rimsavexray".to_string()).chain(raw_argv.iter().cloned()),
    ) {
        Ok(a) => a,
        Err(err) => {
            let _ = err.print();
            let code = err.exit_code();
            pause_if_double_clicked(has_argv);
            return code;
        }
    };
    let code = match run_args(&args) {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("rimsavexray: {err}");
            err.exit_code()
        }
    };
    pause_if_double_clicked(has_argv);
    code
}
