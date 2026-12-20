"""Conservative streaming mark-and-sweep .rws pruner tests."""

from __future__ import annotations

import gzip
import json
import xml.etree.ElementTree as ET
from pathlib import Path

import pytest

from rimsavexray.cli import main
from rimsavexray.errors import UserError
from rimsavexray.prune import default_pruned_path, prune_save
from rimsavexray.scan import sha256_of, stream_scan

from builders import build_save, faction_block, map_block, meta_block, thing_block


def _dead_pawn(
    pawn_id: str,
    *,
    def_name: str = "Human",
    faction: str = "Faction_1",
    apparel_ids: list[str] | None = None,
    inventory_ids: list[str] | None = None,
    hediff_load_ids: list[str] | None = None,
    extra_xml: str = "",
) -> str:
    worn = "".join(
        f"<li><def>Apparel_Shirt</def><id>{aid}</id><health>100</health></li>"
        for aid in (apparel_ids or [])
    )
    inv = "".join(
        f'<li Class="ThingWithComps"><def>MealSimple</def><id>{iid}</id><stackCount>2</stackCount></li>'
        for iid in (inventory_ids or [])
    )
    hediffs = "".join(
        f"<li><loadID>{hid}</loadID><def>Scratch</def></li>"
        for hid in (hediff_load_ids or [])
    )
    # Include an internal verb loadID that self-references this pawn inside its own span
    self_verb = f"<verbs><li Class=\"Verb_MeleeAttackDamage\"><loadID>Thing_{pawn_id}_0_Smash</loadID></li></verbs>"
    return (
        f"<li><def>{def_name}</def><id>{pawn_id}</id><faction>{faction}</faction>"
        f"{self_verb}"
        f"<healthTracker><hediffSet><hediffs>{hediffs}</hediffs></hediffSet></healthTracker>"
        f"<apparel><wornApparel><InnerList>{worn}</InnerList></wornApparel></apparel>"
        f"<inventory><innerContainer><innerList>{inv}</innerList></innerContainer></inventory>"
        f"{extra_xml}</li>"
    )


def _save_with_world_details(
    *,
    factions: str = "",
    forced_kept: list[str] | None = None,
    alive_pawns: str = "",
    dead_pawns: str = "",
    game_extra: str = "",
    world_extra: str = "",
    maps_xml: str = "",
) -> str:
    forced_xml = (
        "<pawnsForcefullyKeptAsWorldPawns>"
        + "".join(f"<li>{item}</li>" for item in forced_kept)
        + "</pawnsForcefullyKeptAsWorldPawns>"
        if forced_kept
        else "<pawnsForcefullyKeptAsWorldPawns />"
    )
    return (
        '<?xml version="1.0" encoding="utf-8"?>\n<savegame>'
        f"{meta_block()}"
        "<game>"
        "<tickManager><ticksGame>120000</ticksGame></tickManager>"
        "<scenario><playerFaction><def>PlayerFaction</def>"
        "<factionDef>PlayerColony</factionDef></playerFaction></scenario>"
        f"{game_extra}"
        "<world><info><name>PruneTest</name></info>"
        f"<factionManager><allFactions>{factions}</allFactions></factionManager>"
        f"<worldPawns>{forced_xml}"
        f"<pawnsAlive>{alive_pawns}</pawnsAlive>"
        f"<pawnsDead>{dead_pawns}</pawnsDead></worldPawns>"
        f"{world_extra}"
        "<components /></world>"
        f"<maps>{maps_xml}</maps>"
        "</game></savegame>"
    )


def _write_rws(tmp_path: Path, xml: str, name: str = "colony.rws") -> Path:
    path = tmp_path / name
    path.write_bytes(xml.encode("utf-8"))
    return path


def test_prunes_unreferenced_filth_and_zero_ref_dead_pawns_only(tmp_path):
    factions = faction_block(0, "PlayerColony") + faction_block(1, "Pirate")

    unreferenced_dead_1 = _dead_pawn(
        "Pawn_Free1",
        faction="Faction_1",
        apparel_ids=["Apparel_Free1"],
        inventory_ids=["Inv_Free1"],
        hediff_load_ids=["9001"],
    )
    unreferenced_dead_2 = _dead_pawn("Pawn_Free2", faction="Faction_1")
    player_dead = _dead_pawn("Pawn_ColonistDead", faction="Faction_0")
    forced_dead = _dead_pawn("Pawn_Forced", faction="Faction_1")

    filth_free_1 = thing_block("Filth_Dirt", cls="Filth", ident=1)
    filth_free_2 = thing_block("Filth_Blood", cls="Filth", ident=2)
    filth_referenced = thing_block("Filth_Slime", cls="Filth", ident=3)
    # Conservative guard: wrong def prefix or wrong Class must NEVER be pruned
    non_filth_def = thing_block("CustomPuddle", cls="Filth", ident=4)
    wrong_class_filth = thing_block("Filth_Wall", cls="Building", ident=5)
    wall = thing_block("Wall", cls="Building", ident=6)

    game_extra = (
        "<components><li Class=\"Mod.Tracker\">"
        "<trackedThing>Thing_Filth_Slime3</trackedThing>"
        "</li></components>"
    )

    xml = _save_with_world_details(
        factions=factions,
        forced_kept=["Thing_Pawn_Forced"],
        dead_pawns=unreferenced_dead_1 + unreferenced_dead_2 + player_dead + forced_dead,
        game_extra=game_extra,
        maps_xml=map_block(
            0,
            filth_free_1 + filth_free_2 + filth_referenced + non_filth_def + wrong_class_filth + wall,
        ),
    )
    src = _write_rws(tmp_path, xml, "colony.rws")
    sha_before = sha256_of(src)

    result = prune_save(src)

    # Source file is strictly untouched
    assert result.source_untouched is True
    assert result.source_sha256_before == sha_before
    assert result.source_sha256_after == sha_before
    assert sha256_of(src) == sha_before

    # Default output path is <stem>.pruned.rws
    expected_out = tmp_path / "colony.pruned.rws"
    assert result.output_path == expected_out
    assert expected_out.is_file()

    # Exact counts and IDs
    assert result.filth_candidates == 3  # CustomPuddle & Filth_Wall excluded as non-targets
    assert result.filth_pruned == 2
    assert result.filth_retained == 1
    assert set(result.pruned_filth_ids) == {"Filth_Dirt1", "Filth_Blood2"}

    assert result.dead_pawn_candidates == 4
    assert result.dead_pawns_pruned == 2
    assert result.dead_pawns_retained == 2
    assert set(result.pruned_dead_pawn_ids) == {"Pawn_Free1", "Pawn_Free2"}
    assert set(result.pruned_ids) == {"Filth_Dirt1", "Filth_Blood2", "Pawn_Free1", "Pawn_Free2"}

    expected_saved = (
        len(filth_free_1.encode("utf-8"))
        + len(filth_free_2.encode("utf-8"))
        + len(unreferenced_dead_1.encode("utf-8"))
        + len(unreferenced_dead_2.encode("utf-8"))
    )
    assert result.bytes_saved == expected_saved
    assert result.xml_bytes_after == result.xml_bytes_before - expected_saved

    # Explicit retention proofs
    assert result.retained_by_ref["Filth_Slime3"][0]["reason"] == "external_ref"
    assert "components" in result.retained_by_ref["Filth_Slime3"][0]["path"]
    assert result.retained_by_ref["Pawn_ColonistDead"][0]["reason"] == "player_faction"
    assert result.retained_by_ref["Pawn_Forced"][0]["reason"] == "forced_kept"

    # Output XML is valid and verified by stream_scan()
    assert result.post_scan is not None
    assert result.post_scan.xml_bytes == result.xml_bytes_after
    assert result.post_scan.world_pawns_dead == 2
    assert result.post_scan.filth == 2  # Filth_Slime3 + CustomPuddle
    assert result.post_scan.map_things == 4  # Filth_Slime3 + CustomPuddle + Filth_Wall5 + Wall6

    out_text = expected_out.read_text(encoding="utf-8")
    ET.fromstring(out_text)  # stdlib XML tree parse succeeds
    assert "Filth_Dirt1" not in out_text
    assert "Filth_Blood2" not in out_text
    assert "Pawn_Free1" not in out_text
    assert "Pawn_Free2" not in out_text
    assert "Filth_Slime3" in out_text
    assert "CustomPuddle4" in out_text
    assert "Filth_Wall5" in out_text
    assert "Pawn_ColonistDead" in out_text
    assert "Pawn_Forced" in out_text


def test_referenced_dead_pawns_never_pruned_across_all_save_sections(tmp_path):
    """Every reference location in a RimWorld save retains its dead pawn with proof."""
    factions = faction_block(0, "PlayerColony") + faction_block(1, "Pirate")
    dead_pawns = "".join([
        _dead_pawn("Pawn_Tale", faction="Faction_1"),
        _dead_pawn("Pawn_Rel", faction="Faction_1"),
        _dead_pawn("Pawn_Battle", faction="Faction_1"),
        _dead_pawn("Pawn_Play", faction="Faction_1"),
        _dead_pawn("Pawn_Quest", faction="Faction_1"),
        _dead_pawn("Pawn_Letter", faction="Faction_1"),
        _dead_pawn("Pawn_Corpse", faction="Faction_1"),
        _dead_pawn("Pawn_Comp", faction="Faction_1"),
        _dead_pawn("Pawn_Forced", faction="Faction_1"),
        _dead_pawn("Pawn_Player", faction="Faction_0"),
        _dead_pawn("Pawn_ApparelRef", faction="Faction_1", apparel_ids=["Shirt_Ref77"]),
        _dead_pawn("Pawn_InvRef", faction="Faction_1", inventory_ids=["Meal_Ref88"]),
        _dead_pawn("Pawn_HediffRef", faction="Faction_1", hediff_load_ids=["7777"]),
        _dead_pawn("Pawn_AttrRef", faction="Faction_1"),
        _dead_pawn("Pawn_RawIdRef", faction="Faction_1"),
        _dead_pawn("Pawn_DeadRefTarget", faction="Faction_1"),
        _dead_pawn(
            "Pawn_DeadRefSource",
            faction="Faction_1",
            extra_xml="<social><otherPawn>Thing_Pawn_DeadRefTarget</otherPawn></social>",
        ),
        _dead_pawn("Pawn_TrulyUnreferenced", faction="Faction_1"),
    ])

    alive_pawns = (
        "<li><def>Human</def><id>Pawn_Alive1</id><faction>Faction_0</faction>"
        "<social><directRelations><li><otherPawn>Thing_Pawn_Rel</otherPawn></li></directRelations></social></li>"
    )
    game_extra = (
        "<taleManager><tales><li><pawnData><pawn>Thing_Pawn_Tale</pawn></pawnData></li></tales></taleManager>"
        "<battleLog><battles><li><entries><li><initiator>Thing_Pawn_Battle</initiator></li></entries></li></battles></battleLog>"
        "<playLog><entries><li><recipient>Thing_Pawn_Play</recipient></li></entries></playLog>"
        "<questManager><quests><li><parts><li>"
        "<pawn>Thing_Pawn_Quest</pawn><gear>Thing_Shirt_Ref77</gear><raw>Pawn_RawIdRef</raw>"
        "</li></parts></li></quests></questManager>"
        "<letterStack><letters><li><lookTargets><li>Thing_Pawn_Letter</li></lookTargets></li></letters></letterStack>"
        "<components><li Class=\"Mod.Comp\">"
        "<entry>Thing_Pawn_Comp</entry>"
        "<item>Thing_Meal_Ref88</item>"
        "<injury>Hediff_7777</injury>"
        '<attrHolder ref="Thing_Pawn_AttrRef" />'
        "</li></components>"
    )
    corpse_on_map = (
        '<thing Class="Corpse"><def>Corpse_Human</def><id>Corpse_Human1</id>'
        "<innerContainer><innerList><li><innerPawn>Thing_Pawn_Corpse</innerPawn></li></innerList></innerContainer>"
        "</thing>"
    )
    xml = _save_with_world_details(
        factions=factions,
        forced_kept=["Thing_Pawn_Forced"],
        alive_pawns=alive_pawns,
        dead_pawns=dead_pawns,
        game_extra=game_extra,
        maps_xml=map_block(0, corpse_on_map),
    )
    src = _write_rws(tmp_path, xml, "refs.rws")
    result = prune_save(src)

    # Pawn_DeadRefSource itself has zero incoming refs so it can be pruned, while
    # Pawn_DeadRefTarget WAS referenced from outside its own span so it is retained!
    assert set(result.pruned_dead_pawn_ids) == {"Pawn_TrulyUnreferenced", "Pawn_DeadRefSource"}
    assert result.dead_pawns_retained == 16

    # Check explicit proof for every retained dead pawn
    expected_path_fragments = {
        "Pawn_Tale": ("external_ref", "taleManager"),
        "Pawn_Rel": ("external_ref", "pawnsAlive"),
        "Pawn_Battle": ("external_ref", "battleLog"),
        "Pawn_Play": ("external_ref", "playLog"),
        "Pawn_Quest": ("external_ref", "questManager"),
        "Pawn_Letter": ("external_ref", "letterStack"),
        "Pawn_Corpse": ("external_ref", "maps"),
        "Pawn_Comp": ("external_ref", "components"),
        "Pawn_Forced": ("forced_kept", "pawnsForcefullyKeptAsWorldPawns"),
        "Pawn_Player": ("player_faction", "pawnsDead"),
        "Pawn_ApparelRef": ("external_ref", "questManager"),
        "Pawn_InvRef": ("external_ref", "components"),
        "Pawn_HediffRef": ("external_ref", "components"),
        "Pawn_AttrRef": ("external_ref", "@ref"),
        "Pawn_RawIdRef": ("external_ref", "questManager"),
        "Pawn_DeadRefTarget": ("external_ref", "pawnsDead"),
    }
    for pawn_id, (reason, path_frag) in expected_path_fragments.items():
        assert pawn_id in result.retained_by_ref, f"{pawn_id} missing from retained_by_ref"
        proofs = result.retained_by_ref[pawn_id]
        assert any(p["reason"] == reason and path_frag in p["path"] for p in proofs), (
            f"{pawn_id}: expected ({reason}, {path_frag}), got {proofs}"
        )


def test_dry_run_writes_nothing_and_matches_actual_prune(tmp_path):
    factions = faction_block(0, "PlayerColony") + faction_block(1, "Pirate")
    xml = _save_with_world_details(
        factions=factions,
        dead_pawns=_dead_pawn("Pawn_Free", faction="Faction_1") + _dead_pawn("Pawn_Kept", faction="Faction_0"),
        maps_xml=map_block(0, thing_block("Filth_Dirt", cls="Filth", ident=1)),
    )
    src = _write_rws(tmp_path, xml, "dry.rws")
    sha_before = sha256_of(src)
    default_out = default_pruned_path(src)

    dry = prune_save(src, dry_run=True)
    assert dry.dry_run is True
    assert dry.output_path is None
    assert dry.post_scan is None
    assert not default_out.exists()
    assert dry.source_untouched is True
    assert sha256_of(src) == sha_before
    assert dry.filth_pruned == 1
    assert dry.dead_pawns_pruned == 1
    assert dry.bytes_saved > 0
    assert "Pawn_Kept" in dry.retained_by_ref

    # Actual prune matches dry-run numbers byte for byte
    actual = prune_save(src)
    assert actual.bytes_saved == dry.bytes_saved
    assert actual.pruned_ids == dry.pruned_ids
    assert actual.retained_by_ref == dry.retained_by_ref
    assert actual.output_path == default_out
    assert default_out.is_file()


def test_gzip_input_and_gzip_output_preserved(tmp_path):
    xml = _save_with_world_details(
        factions=faction_block(0, "PlayerColony") + faction_block(1, "Pirate"),
        dead_pawns=_dead_pawn("Pawn_Free", faction="Faction_1"),
        maps_xml=map_block(0, thing_block("Filth_Dirt", cls="Filth", ident=1)),
    )
    src_gz = tmp_path / "colony.rws.gz"
    src_gz.write_bytes(gzip.compress(xml.encode("utf-8")))
    sha_before = sha256_of(src_gz)

    # Default output path for .rws.gz is <stem>.pruned.rws (plain XML)
    assert default_pruned_path(src_gz) == tmp_path / "colony.pruned.rws"

    # Explicit .gz output path writes valid gzip
    out_gz = tmp_path / "custom.pruned.rws.gz"
    res = prune_save(src_gz, output_path=out_gz)
    assert res.source_untouched is True
    assert sha256_of(src_gz) == sha_before
    assert out_gz.read_bytes()[:2] == b"\x1f\x8b"
    assert res.post_scan is not None
    assert res.post_scan.compressed is True
    assert res.post_scan.filth == 0
    assert res.post_scan.world_pawns_dead == 0


def test_refuses_in_place_overwrite(tmp_path):
    src = _write_rws(tmp_path, build_save(maps_xml=map_block(0, thing_block("Filth_Dirt", cls="Filth", ident=1))))
    with pytest.raises(UserError, match="in place"):
        prune_save(src, output_path=src)


def test_cli_prune_and_dry_run_json(tmp_path, capsys):
    xml = _save_with_world_details(
        factions=faction_block(0, "PlayerColony") + faction_block(1, "Pirate"),
        dead_pawns=_dead_pawn("Pawn_Free", faction="Faction_1") + _dead_pawn("Pawn_Col", faction="Faction_0"),
        maps_xml=map_block(0, thing_block("Filth_Dirt", cls="Filth", ident=1)),
    )
    src = _write_rws(tmp_path, xml, "cli.rws")
    sha_before = sha256_of(src)

    # Dry-run with --json
    code = main([str(src), "--prune", "--dry-run", "--json"])
    assert code == 0
    payload = json.loads(capsys.readouterr().out)
    pr = payload["prune"]
    assert pr["dryRun"] is True
    assert pr["sourceUntouched"] is True
    assert pr["filthPruned"] == 1
    assert pr["deadPawnsPruned"] == 1
    assert "Pawn_Col" in pr["retainedByRef"]
    assert not (tmp_path / "cli.pruned.rws").exists()

    # Actual prune with --prune-out
    out = tmp_path / "written.pruned.rws"
    code = main([str(src), "--prune-out", str(out)])
    assert code == 0
    text = capsys.readouterr().out
    assert "untouched" in text
    assert "verified copy" in text
    assert out.is_file()
    assert sha256_of(src) == sha_before
    assert stream_scan(out).filth == 0

    # Refusing in-place overwrite via CLI returns exit code 2
    code = main([str(src), "--prune-out", str(src)])
    assert code == 2
    assert "in place" in capsys.readouterr().err


def test_prune_real_demosave_fixture(demosave1, tmp_path):
    """Real 1.3 fixture: prunes all 62 unreferenced Filth_* and conservatively retains all 97 dead pawns."""
    sha_before = sha256_of(demosave1)
    out = tmp_path / "demosave1.pruned.rws"
    res = prune_save(demosave1, output_path=out)
    assert res.source_untouched is True
    assert sha256_of(demosave1) == sha_before
    assert res.filth_pruned == 62
    assert res.dead_pawns_pruned == 0
    assert res.dead_pawns_retained == 97
    assert len(res.retained_by_ref) == 97
    assert res.post_scan is not None
    assert res.post_scan.filth == 0
    assert res.post_scan.world_pawns_dead == 97
    assert res.post_scan.xml_bytes == res.xml_bytes_before - res.bytes_saved
