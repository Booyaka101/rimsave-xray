"""Compare two or more saves of the same colony: what grew, what shrank, and leak slopes.

Built for mod development loops: play a few in-game days (or re-test your
mod), then check whether your build made the save heavier and which mod owns
the leaked bytes per in-game day (60,000 ticks).

    py examples/save-drift-check.py Saves/Autosave-5.rws Saves/Autosave-4.rws
    py examples/save-drift-check.py old.rws new.rws --max-growth-pct 2
    py examples/save-drift-check.py auto1.rws auto2.rws auto3.rws --json

Exit codes: 0 within budget, 2 over budget or unreadable.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))

from rimsavexray.drift import analyze_series, format_drift_lines
from rimsavexray.errors import UserError


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("old", help="first/older save (.rws or .rws.gz)")
    parser.add_argument("new", help="second/newer save (.rws or .rws.gz)")
    parser.add_argument("more", nargs="*", help="additional saves in the autosave series (3+ uses OLS slope)")
    parser.add_argument("--game", metavar="PATH", default=None,
                        help="RimWorld install folder, for mod attribution")
    parser.add_argument("--max-growth-pct", type=float, default=5.0,
                        help="fail when the latest save's XML grew more than this (default 5)")
    parser.add_argument("--json", action="store_true",
                        help="print the full series drift result as JSON")
    args = parser.parse_args(argv)

    game = None
    try:
        from rimsavexray.discover import find_game
        game = find_game(Path(args.game) if args.game else None)
    except UserError as exc:
        if args.game:
            print(f"drift-check: {exc}")
            return 2
        if not args.json:
            print(f"note: mods not attributed ({exc})")

    save_paths = [Path(args.old), Path(args.new), *(Path(p) for p in args.more)]
    try:
        series = analyze_series(save_paths, game=game)
    except UserError as exc:
        print(f"drift-check: {exc}")
        return 2

    over_budget = series.growth_pct > args.max_growth_pct
    if args.json:
        payload = series.to_dict()
        payload["maxGrowthPct"] = args.max_growth_pct
        payload["overBudget"] = over_budget
        print(json.dumps(payload, ensure_ascii=False, indent=2))
        return 2 if over_budget else 0

    for line in format_drift_lines(series):
        print(line)

    if over_budget:
        print(f"\nOVER BUDGET: XML grew {series.growth_pct:.2f}% across these saves "
              f"(budget {args.max_growth_pct}%).")
        return 2
    print(f"\nwithin budget (XML {series.growth_pct:+.2f}% vs a {args.max_growth_pct}% growth budget).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
