"""Command line entry point.

Run with a save path or an in-game save name; with no argument it lists the
saves in the game's Saves folder and asks which one to scan (this is what the
double-clicked exe does).
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
import webbrowser
from pathlib import Path

from . import __version__, drift as drift_mod, mods as mods_mod, prune as prune_mod, report as report_mod, rules as rules_mod
from .discover import find_game, list_saves, resolve_save, saves_dir
from .errors import UserError
from .scan import stream_scan

DEFAULT_REPORT = "rimsavexray-report.html"


def _utf8_stdout() -> None:
    if hasattr(sys.stdout, "reconfigure"):
        try:
            sys.stdout.reconfigure(encoding="utf-8", errors="replace")
            sys.stderr.reconfigure(encoding="utf-8", errors="replace")
        except (ValueError, OSError):
            pass


def _prompt_save() -> Path:
    folder = saves_dir()
    saves = list_saves(folder)
    if not saves:
        raise UserError(f"no saves found in {folder}. Save the game once, "
                        "or drop a .rws file next to this program and drag it in.")
    print(f"Saves in {folder}:")
    for i, p in enumerate(saves, 1):
        size = p.stat().st_size / (1 << 20)
        when = time.strftime("%Y-%m-%d %H:%M", time.localtime(p.stat().st_mtime))
        print(f"  {i:2d}. {p.name}  ({size:.1f} MB, {when})")
    try:
        while True:
            answer = input(f"Scan which save? [1-{len(saves)}, Enter = 1, or a file path] ").strip().strip('"')
            if not answer:
                return saves[0]
            if answer.isdigit() and 1 <= int(answer) <= len(saves):
                return saves[int(answer) - 1]
            candidate = Path(answer).expanduser()
            if candidate.is_file():
                return candidate.resolve()
            try:
                return resolve_save(answer)
            except UserError:
                print(f"  {answer}: not a number from the list, nor an existing .rws file. Try again.")
    except EOFError:
        raise UserError("no save chosen; nothing was scanned.") from None


def _writable_report_path(path: str) -> Path:
    out = Path(path).expanduser()
    if out.is_absolute():
        return out
    # relative: next to the program when double-clicked (cwd), else temp if read-only
    target = (Path.cwd() / out).resolve()
    try:
        with target.open("a"):
            pass
        return target
    except OSError:
        fallback = Path(os.environ.get("TEMP", str(Path.home()))) / out
        print(f"{target} is not writable; writing the report to {fallback} instead.")
        return fallback


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="rimsavexray",
        description="See inside your RimWorld save: a read-only report of every byte and "
                    "every lag-driving count, per section and per mod, with a ranked fix list.")
    parser.add_argument("save", nargs="?", default=None,
                        help="a .rws / .rws.gz file path, a folder of saves, or an in-game "
                             "save name; with no argument the newest save is used "
                             "(or you are asked, in the double-clicked exe)")
    parser.add_argument("--game", metavar="PATH", default=None,
                        help="the RimWorld install folder, if Steam cannot be found")
    parser.add_argument("--json", action="store_true",
                        help="print the full result as JSON instead of the text summary")
    parser.add_argument("--out", metavar="FILE", default=DEFAULT_REPORT,
                        help=f"where to write the HTML report (default: {DEFAULT_REPORT} "
                             "in the current folder; use 'none' to skip it)")
    parser.add_argument("--list", action="store_true", help="list the saves in the Saves folder and exit")
    parser.add_argument("--open", action="store_true",
                        help="open the HTML report in your browser when done")
    parser.add_argument("--prune", action="store_true",
                        help="conservatively prune unreferenced Filth_* and zero-referenced dead "
                             "world pawns to a verified copy (never modifies source in place)")
    parser.add_argument("--prune-out", metavar="FILE", default=None,
                        help="output path for pruned save copy (default: <stem>.pruned.rws; "
                             "ending in .gz writes gzipped XML; implies --prune)")
    parser.add_argument("--dry-run", action="store_true",
                        help="preview pruning without writing any file and report reference-graph "
                             "proof (implies --prune)")
    parser.add_argument("--series", metavar="SAVE", nargs="+", default=None,
                        help="compare 2+ saves sorted by ticksGame and report tick-normalized "
                             "leak slopes (bytes/day, counts/day) and mod attribution")
    parser.add_argument("--version", action="version", version=f"rimsavexray {__version__}")
    return parser


def _find_game_optional(explicit: str | None, *, strict_explicit: bool = True) -> tuple[object | None, list[str]]:
    warnings: list[str] = []
    try:
        return find_game(Path(explicit) if explicit else None), warnings
    except UserError as exc:
        if explicit and strict_explicit:
            raise
        warnings.append(
            f"mods could not be attributed by owner: {exc} Counts and bytes are still exact.")
        return None, warnings


def _run_prune(args: argparse.Namespace, interactive: bool) -> int:
    save_path = _prompt_save() if interactive else resolve_save(args.save)
    result = prune_mod.prune_save(
        save_path,
        output_path=args.prune_out,
        dry_run=args.dry_run,
    )
    if args.json:
        payload = {
            "rimsavexray": __version__,
            "prune": result.to_dict(),
        }
        print(json.dumps(payload, ensure_ascii=False, indent=2))
        return 0
    for line in prune_mod.format_prune_lines(result):
        print(line)
    return 0


def _run_series(args: argparse.Namespace) -> int:
    raw_saves = ([args.save] if args.save is not None else []) + list(args.series)
    if len(raw_saves) < 2:
        raise UserError("--series requires at least 2 saves.")
    resolved = [resolve_save(item) for item in raw_saves]
    game, warnings = _find_game_optional(args.game)
    series = drift_mod.analyze_series(resolved, game=game)
    if args.json:
        payload = {
            "rimsavexray": __version__,
            "series": series.to_dict(),
            "warnings": warnings + series.warnings,
        }
        print(json.dumps(payload, ensure_ascii=False, indent=2))
        return 0
    for line in drift_mod.format_drift_lines(series):
        print(line)
    for warning in warnings:
        print(f"note: {warning}", file=sys.stderr)
    return 0


def run(args: argparse.Namespace) -> int:
    interactive = args.save is None and sys.stdin is not None and sys.stdin.isatty()
    if args.list:
        for p in list_saves():
            print(f"{p.name}  ({p.stat().st_size / (1 << 20):.1f} MB)")
        return 0

    want_prune = bool(args.prune or args.prune_out is not None or args.dry_run)
    want_series = args.series is not None
    if want_prune and want_series:
        raise UserError("--prune and --series cannot be combined.")
    if want_prune:
        return _run_prune(args, interactive)
    if want_series:
        return _run_series(args)

    save_path = _prompt_save() if interactive else resolve_save(args.save)
    game, attribution_warnings = _find_game_optional(args.game, strict_explicit=False)

    result = stream_scan(save_path)
    attribution = mods_mod.attribute(result, game)
    attribution.warnings = attribution_warnings + attribution.warnings
    findings = rules_mod.evaluate(result, attribution)

    report_path = None
    if args.out.lower() != "none":
        report_path = _writable_report_path(args.out)
        report_path.write_text(
            report_mod.build_html(result, attribution, findings), encoding="utf-8")

    if args.json:
        payload = {
            "rimsavexray": __version__,
            "scan": result.to_dict(),
            "attribution": {
                "mods": [{"packageId": m.package_id, "name": m.name, "steamId": m.steam_id,
                          "installed": m.installed,
                          "label": m.label, "defs": m.def_count,
                          "thingsInSave": m.thing_count, "bytes": m.bytes}
                         for m in attribution.mods],
                "unattributedBytes": attribution.unattributed_bytes,
                "unattributedDefs": attribution.unattributed_defs,
                "warnings": attribution.warnings,
            },
            "findings": [{"rule": f.rule, "severity": f.severity,
                          "message": f.message, "detail": f.detail} for f in findings],
        }
        print(json.dumps(payload, ensure_ascii=False, indent=2))
        return 0

    for line in report_mod.summary_lines(result, attribution, findings, report_path):
        print(line)
    for warning in attribution.warnings:
        print(f"note: {warning}", file=sys.stderr)

    if args.open and report_path is not None:
        webbrowser.open(report_path.as_uri())
    return 0


def _pause_if_double_clicked(raw_argv: list[str]) -> None:
    """Keep the console window open when the exe was started without
    arguments (a double-click); anything with a real argv exits at once."""
    if raw_argv:
        return
    try:
        if sys.stdin is not None and sys.stdin.isatty():
            input("\nPress Enter to close this window.")
    except (EOFError, OSError):
        pass


def main(argv: list[str] | None = None) -> int:
    _utf8_stdout()
    raw_argv = sys.argv[1:] if argv is None else list(argv)
    parser = build_parser()
    args = parser.parse_args(raw_argv)
    try:
        return run(args)
    except UserError as exc:
        print(f"rimsavexray: {exc}", file=sys.stderr)
        return 2
    except KeyboardInterrupt:
        print("rimsavexray: stopped.", file=sys.stderr)
        return 130
    except OSError as exc:
        print(f"rimsavexray: {exc}", file=sys.stderr)
        return 1
    finally:
        _pause_if_double_clicked(raw_argv)


if __name__ == "__main__":
    sys.exit(main())
