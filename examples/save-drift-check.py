"""Compare two or more saves of the same colony using the rimsavexray binary.

    py examples/save-drift-check.py Saves/Autosave-5.rws Saves/Autosave-4.rws
    py examples/save-drift-check.py old.rws new.rws --max-growth-pct 2
    py examples/save-drift-check.py auto1.rws auto2.rws auto3.rws --json

Exit codes: 0 within budget, 2 over budget or unreadable.
"""

from __future__ import annotations

import argparse
import json
import shutil
import subprocess
import sys
from pathlib import Path


def _find_binary() -> str:
    on_path = shutil.which("rimsavexray")
    if on_path:
        return on_path
    root = Path(__file__).resolve().parents[1]
    for candidate in (
        root / "target" / "release" / "rimsavexray.exe",
        root / "target" / "release" / "rimsavexray",
    ):
        if candidate.is_file():
            return str(candidate)
    raise FileNotFoundError(
        "could not find rimsavexray binary on PATH or in target/release; "
        "build it with `cargo build --release`."
    )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("old", help="first/older save (.rws or .rws.gz)")
    parser.add_argument("new", help="second/newer save (.rws or .rws.gz)")
    parser.add_argument("more", nargs="*", help="additional saves in the autosave series (3+ uses OLS slope)")
    parser.add_argument("--game", metavar="PATH", default=None, help="RimWorld install folder, for mod attribution")
    parser.add_argument("--max-growth-pct", type=float, default=5.0,
                        help="fail when the latest save's XML grew more than this (default 5)")
    parser.add_argument("--json", action="store_true", help="print the full series drift result as JSON")
    args = parser.parse_args(argv)

    try:
        binary = _find_binary()
    except FileNotFoundError as exc:
        print(f"drift-check: {exc}")
        return 2

    cmd = [binary, "--series", args.old, args.new, *args.more, "--json"]
    if args.game:
        cmd.extend(["--game", args.game])

    proc = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace")
    if proc.returncode != 0:
        sys.stdout.write(proc.stderr or proc.stdout)
        return 2

    payload = json.loads(proc.stdout)
    series = payload["series"]
    over_budget = series["growthPct"] > args.max_growth_pct
    if args.json:
        series["maxGrowthPct"] = args.max_growth_pct
        series["overBudget"] = over_budget
        print(json.dumps(series, ensure_ascii=False, indent=2))
        return 2 if over_budget else 0

    text_cmd = [binary, "--series", args.old, args.new, *args.more]
    if args.game:
        text_cmd.extend(["--game", args.game])
    text_proc = subprocess.run(text_cmd, capture_output=True, text=True, encoding="utf-8", errors="replace")
    sys.stdout.write(text_proc.stdout)
    if over_budget:
        print(f"\nOVER BUDGET: XML grew {series['growthPct']:.2f}% across these saves "
              f"(budget {args.max_growth_pct}%).")
        return 2
    print(f"\nwithin budget (XML {series['growthPct']:+.2f}% vs a {args.max_growth_pct}% growth budget).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
