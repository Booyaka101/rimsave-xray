"""Tick-normalized autosave-series leak slope and owning-mod attribution tests."""

from __future__ import annotations

import importlib.util
import json
from pathlib import Path

import pytest

from rimsavexray.cli import main as cli_main
from rimsavexray.discover import Game
from rimsavexray.drift import TICKS_PER_DAY, analyze_series, ols_slope
from rimsavexray.errors import UserError

from builders import (
    MOD_NAMES,
    build_save,
    faction_block,
    map_block,
    pawn_block,
    thing_block,
    write_mod,
)


def _make_game(tmp_path: Path) -> Game:
    root = tmp_path / "RimWorld"
    root.mkdir()
    return Game(root=root, version="1.6.4850")


def _write_timed_save(
    tmp_path: Path,
    name: str,
    ticks: int,
    *,
    mods: list[str] | None = None,
    things: str = "",
    dead_pawns: str = "",
    components_xml: str = "",
) -> Path:
    mod_list = mods or ["ludeon.rimworld", "leaky.mod", "stable.mod"]
    custom_names = {
        **MOD_NAMES,
        "leaky.mod": "Leaky Mod",
        "stable.mod": "Stable Mod",
        "fast.leaker": "Fast Leaker",
        "slow.leaker": "Slow Leaker",
    }
    mod_ids = "".join(f"<li>{m}</li>" for m in mod_list)
    steam_ids = "".join("<li>0</li>" for _ in mod_list)
    names = "".join(f"<li>{custom_names.get(m, m)}</li>" for m in mod_list)
    meta = (
        f"<meta><gameVersion>1.6.4850 rev646</gameVersion>"
        f"<modIds>{mod_ids}</modIds>"
        f"<modSteamIds>{steam_ids}</modSteamIds>"
        f"<modNames>{names}</modNames></meta>"
    )
    xml = build_save(
        meta=meta,
        factions=faction_block(0, "PlayerColony") + faction_block(1, "Pirate"),
        world_pawns_dead=dead_pawns,
        maps_xml=map_block(0, things),
        game_scalars=components_xml,
    )
    xml = xml.replace("<ticksGame>41164371</ticksGame>", f"<ticksGame>{ticks}</ticksGame>")
    path = tmp_path / name
    path.write_bytes(xml.encode("utf-8"))
    return path


def test_ols_slope_math_two_and_three_irregular_points():
    # 2 points: exact delta/dx
    slope, r2 = ols_slope([10.0, 12.5], [100.0, 350.0])
    assert slope == pytest.approx(100.0)
    assert r2 == pytest.approx(1.0)

    # 3+ irregular points on an exact line y = 500 + 250 * x
    slope, r2 = ols_slope([1.0, 2.0, 6.0], [750.0, 1000.0, 2000.0])
    assert slope == pytest.approx(250.0)
    assert r2 == pytest.approx(1.0)

    # 3 irregular points with noise: verify against hand-computed OLS
    # xs = [0, 1, 4], mean_x = 5/3; dx = [-5/3, -2/3, 7/3], Sxx = 78/9 = 26/3
    # ys = [10, 25, 50], mean_y = 85/3; dy = [-55/3, -10/3, 65/3]
    # Sxy = (275 + 20 + 455)/9 = 750/9 = 250/3 -> slope = 250/26
    slope, r2 = ols_slope([100.0, 101.0, 104.0], [10.0, 25.0, 50.0])
    assert slope == pytest.approx(250.0 / 26.0)
    assert r2 is not None and 0.9 < r2 < 1.0

    # Zero elapsed time -> (None, None)
    assert ols_slope([5.0, 5.0], [10.0, 20.0]) == (None, None)


def test_two_save_exact_delta_per_day_and_mod_attribution(tmp_path):
    game = _make_game(tmp_path)
    write_mod(game.data_dir / "Core", "ludeon.rimworld", "Core", ["Wall", "Filth_Dirt", "Human"])
    write_mod(game.mods_dir / "LeakyMod", "leaky.mod", "Leaky Mod", ["LeakBeacon"])
    write_mod(game.mods_dir / "StableMod", "stable.mod", "Stable Mod", ["StableRock"])

    leak_item = thing_block("LeakBeacon", cls="Building", ident=0)
    stable_item = thing_block("StableRock", cls="Building", ident=0)
    filth_item = thing_block("Filth_Dirt", cls="Filth", ident=0)

    # Day 0 -> Day 2.5 (150,000 ticks = 2.5 in-game days)
    s1 = _write_timed_save(
        tmp_path,
        "auto1.rws",
        ticks=60_000,
        things=stable_item + "".join(thing_block("LeakBeacon", cls="Building", ident=i) for i in range(2)),
        dead_pawns=pawn_block("Human", 1, "Faction_1"),
    )
    s2 = _write_timed_save(
        tmp_path,
        "auto2.rws",
        ticks=210_000,
        things=(
            stable_item
            + "".join(thing_block("LeakBeacon", cls="Building", ident=i) for i in range(12))
            + "".join(thing_block("Filth_Dirt", cls="Filth", ident=i) for i in range(5))
        ),
        dead_pawns=pawn_block("Human", 1, "Faction_1") + pawn_block("Human", 2, "Faction_1"),
    )

    series = analyze_series([s1, s2], game=game)
    assert series.method == "delta"
    assert series.input_reordered is False
    assert series.span_ticks == 150_000
    assert series.span_days == pytest.approx(2.5)

    # Exact delta/day for XML bytes
    assert series.xml_bytes.per_day == pytest.approx(series.xml_bytes.delta / 2.5)

    # Exact counts/day for filth (+5 over 2.5 days = +2.0/day) and dead pawns (+1 over 2.5 days = +0.4/day)
    ctrs = {c.name: c for c in series.counters}
    assert ctrs["filth"].delta == 5
    assert ctrs["filth"].per_day == pytest.approx(2.0)
    assert ctrs["world pawns dead"].delta == 1
    assert ctrs["world pawns dead"].per_day == pytest.approx(0.4)

    # Owning-mod attribution ranks mods by leaked bytes/day
    by_mod = {m.package_id: m for m in series.mods}
    assert by_mod["leaky.mod"].bytes_delta > 0
    assert by_mod["leaky.mod"].bytes_per_day == pytest.approx(by_mod["leaky.mod"].bytes_delta / 2.5)
    assert by_mod["leaky.mod"].things_per_day == pytest.approx(10.0 / 2.5)
    assert by_mod["leaky.mod"].top_defs == ["LeakBeacon"]
    assert by_mod["stable.mod"].bytes_delta == 0
    assert by_mod["stable.mod"].bytes_per_day == pytest.approx(0.0)


def test_three_plus_saves_irregular_ticks_sorted_and_ols_mod_ranking(tmp_path):
    """3+ saves passed out of order with irregular tick spacing use OLS and rank mods by bytes/day."""
    game = _make_game(tmp_path)
    write_mod(game.data_dir / "Core", "ludeon.rimworld", "Core", ["Wall", "Filth_Dirt"])
    write_mod(game.mods_dir / "FastLeaker", "fast.leaker", "Fast Leaker", ["FastBlob"])
    write_mod(game.mods_dir / "SlowLeaker", "slow.leaker", "Slow Leaker", ["SlowBlob"])

    mods = ["ludeon.rimworld", "fast.leaker", "slow.leaker"]
    # Irregular days: day 0 (0 ticks), day 1 (60,000), day 4 (240,000), day 10 (600,000)
    # FastBlob adds 10 items per day (exact linear growth: 10, 20, 50, 110)
    # SlowBlob adds 2 items per day (exact linear growth: 2, 4, 10, 22)
    # Component grows by 100 bytes/day
    schedule = [
        ("day0.rws", 0, 10, 2, 100),
        ("day1.rws", 1 * TICKS_PER_DAY, 20, 4, 200),
        ("day4.rws", 4 * TICKS_PER_DAY, 50, 10, 500),
        ("day10.rws", 10 * TICKS_PER_DAY, 110, 22, 1100),
    ]
    paths = []
    for fname, ticks, n_fast, n_slow, comp_len in schedule:
        things = (
            "".join(thing_block("FastBlob", cls="Building", ident=i) for i in range(n_fast))
            + "".join(thing_block("SlowBlob", cls="Building", ident=i) for i in range(n_slow))
        )
        comp = f'<components><li Class="FastLeaker.Comp">{"X" * comp_len}</li></components>'
        paths.append(_write_timed_save(tmp_path, fname, ticks=ticks, mods=mods, things=things, components_xml=comp))

    # Pass intentionally OUT OF ORDER to verify sorting by ticksGame
    scrambled = [paths[2], paths[0], paths[3], paths[1]]
    series = analyze_series(scrambled, game=game)

    assert series.method == "ols"
    assert series.input_reordered is True
    assert [sp.ticks_game for sp in series.saves] == [0, 60_000, 240_000, 600_000]
    assert series.span_days == pytest.approx(10.0)

    # Fast Leaker ranks #1 by leaked bytes/day, Slow Leaker #2
    assert series.mods[0].package_id == "fast.leaker"
    assert series.mods[1].package_id == "slow.leaker"
    assert series.mods[0].things_per_day == pytest.approx(10.0)
    assert series.mods[1].things_per_day == pytest.approx(2.0)
    assert series.mods[0].bytes_per_day > series.mods[1].bytes_per_day > 0
    assert series.mods[0].bytes_r_squared == pytest.approx(1.0, abs=1e-3)

    # Component leak slope: +100 B/day exactly
    comp_map = {c.name: c for c in series.components}
    assert comp_map["FastLeaker.Comp"].bytes_per_day == pytest.approx(100.0)
    assert comp_map["FastLeaker.Comp"].bytes_r_squared == pytest.approx(1.0)


def test_equal_ticks_handled_without_division_by_zero(tmp_path):
    s1 = _write_timed_save(tmp_path, "a.rws", ticks=60_000, things=thing_block("Wall", ident=1))
    s2 = _write_timed_save(tmp_path, "b.rws", ticks=60_000, things=thing_block("Wall", ident=1) * 2)
    series = analyze_series([s1, s2])
    assert series.span_ticks == 0
    assert series.xml_bytes.per_day is None
    assert any("same ticksGame" in w for w in series.warnings)


def test_series_requires_two_saves(tmp_path):
    s1 = _write_timed_save(tmp_path, "only.rws", ticks=60_000)
    with pytest.raises(UserError, match="at least 2"):
        analyze_series([s1])


def test_cli_series_json_and_text(tmp_path, capsys):
    game = _make_game(tmp_path)
    write_mod(game.data_dir / "Core", "ludeon.rimworld", "Core", ["Wall"])
    write_mod(game.mods_dir / "LeakyMod", "leaky.mod", "Leaky Mod", ["LeakThing"])
    s1 = _write_timed_save(tmp_path, "s1.rws", ticks=0, things=thing_block("LeakThing", ident=1))
    s2 = _write_timed_save(
        tmp_path, "s2.rws", ticks=60_000,
        things="".join(thing_block("LeakThing", ident=i) for i in range(5)),
    )
    s3 = _write_timed_save(
        tmp_path, "s3.rws", ticks=180_000,
        things="".join(thing_block("LeakThing", ident=i) for i in range(13)),
    )

    code = cli_main(["--series", str(s3), str(s1), str(s2), "--game", str(game.root), "--json"])
    assert code == 0
    payload = json.loads(capsys.readouterr().out)
    ser = payload["series"]
    assert ser["method"] == "ols"
    assert ser["ticksPerDay"] == TICKS_PER_DAY
    assert ser["mods"][0]["packageId"] == "leaky.mod"
    assert ser["mods"][0]["thingsPerDay"] == pytest.approx(4.0)

    # Also works with positional first save + --series
    code = cli_main([str(s1), "--series", str(s2), "--game", str(game.root)])
    assert code == 0
    out = capsys.readouterr().out
    assert "B/day" in out
    assert "Leaky Mod" in out


def test_example_save_drift_check_preserves_2save_and_supports_3save(tmp_path, capsys):
    script = Path(__file__).resolve().parents[1] / "examples" / "save-drift-check.py"
    spec = importlib.util.spec_from_file_location("save_drift_check", script)
    mod = importlib.util.module_from_spec(spec)
    assert spec and spec.loader
    spec.loader.exec_module(mod)

    game = _make_game(tmp_path)
    write_mod(game.data_dir / "Core", "ludeon.rimworld", "Core", ["Wall"])
    write_mod(game.mods_dir / "LeakyMod", "leaky.mod", "Leaky Mod", ["LeakThing"])

    s1 = _write_timed_save(tmp_path, "old.rws", ticks=60_000, things=thing_block("Wall", ident=1))
    s2 = _write_timed_save(
        tmp_path,
        "mid.rws",
        ticks=120_000,
        things=thing_block("Wall", ident=1) + "".join(thing_block("LeakThing", ident=i) for i in range(10)),
    )
    s3 = _write_timed_save(
        tmp_path,
        "new.rws",
        ticks=240_000,
        things=thing_block("Wall", ident=1) + "".join(thing_block("LeakThing", ident=i) for i in range(30)),
    )

    # Preserved 2-save CLI invocation: over budget -> exit code 2
    code = mod.main([str(s1), str(s2), "--game", str(game.root), "--max-growth-pct", "1"])
    out = capsys.readouterr().out
    assert code == 2
    assert "OVER BUDGET" in out
    assert "B/day" in out
    assert "Leaky Mod" in out

    # Preserved 2-save CLI invocation: within budget -> exit code 0
    code = mod.main([str(s1), str(s2), "--game", str(game.root), "--max-growth-pct", "500"])
    out = capsys.readouterr().out
    assert code == 0
    assert "within budget" in out

    # 3-save series invocation with --json
    code = mod.main([str(s1), str(s2), str(s3), "--game", str(game.root), "--max-growth-pct", "500", "--json"])
    payload = json.loads(capsys.readouterr().out)
    assert code == 0
    assert payload["method"] == "ols"
    assert payload["overBudget"] is False
    assert payload["mods"][0]["packageId"] == "leaky.mod"
