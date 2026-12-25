mod common;

use std::fs;
use std::path::PathBuf;

use common::{build_save, fixture_path, map_block, thing_block, write_file, write_mod, TempDir};
use rimsavexray::discover::Game;
use rimsavexray::mods::{attribute, scan_installed_mods, Attribution, ModAttribution};
use rimsavexray::report::{build_html, summary_lines};
use rimsavexray::rules::{
    apparel_on_corpses_rule, autosave_size_rule, component_share_rule, evaluate, filth_rule,
    floor_items_rule, mod_bytes_rule, world_pawns_rule,
};
use rimsavexray::scan::{stream_scan, MapInfo, ScanResult};

fn save_with_defs(td: &TempDir, mods: &[&str], def_names: &[&str]) -> ScanResult {
    let meta = common::meta_block("1.6.4850 rev646", mods);
    let things: String = def_names
        .iter()
        .enumerate()
        .map(|(i, d)| thing_block(d, None, false, i as u32))
        .collect();
    let xml = build_save(&meta, "", "", "", "", &map_block(0, &things, ""));
    stream_scan(&write_file(&td.path, "s.rws", &xml)).unwrap()
}

#[test]
fn mod_attribution_last_writer_corpse_patches_and_steam_id() {
    let td = TempDir::new("mods");
    let root = td.path.join("RimWorld");
    fs::create_dir_all(&root).unwrap();
    let game = Game {
        root: root.clone(),
        version: "1.6.4850".to_string(),
    };

    write_mod(
        &game.data_dir().join("Core"),
        "ludeon.rimworld",
        "Core",
        &["Wall", "Human"],
    );
    write_mod(&game.mods_dir().join("A"), "mod.a", "A", &["Contested"]);
    write_mod(&game.mods_dir().join("B"), "mod.b", "B", &["Contested"]);
    let patcher = game.mods_dir().join("Patcher");
    write_mod(&patcher, "patcher.mod", "Patcher", &[]);
    fs::create_dir_all(patcher.join("Patches")).unwrap();
    fs::write(
        patcher.join("Patches").join("P.xml"),
        "<?xml version=\"1.0\"?><PatchOperations><li Class=\"PatchOperationAdd\"><xpath>/Defs</xpath><value><ThingDef><defName>GR_Tab</defName></ThingDef></value></li><li Class=\"PatchOperationReplace\"><xpath>/Defs/ThingDef[defName=\"Wall\"]/label</xpath><value><label>x</label></value></li></PatchOperations>",
    )
    .unwrap();
    write_mod(
        &game.mods_dir().join("2038874626"),
        "renamed.id",
        "Renamed",
        &["Gun"],
    );
    write_mod(
        &game.mods_dir().join("0"),
        "zero.folder",
        "Zero",
        &["LocalOnly"],
    );

    let mut result = save_with_defs(
        &td,
        &[
            "ludeon.rimworld",
            "mod.a",
            "mod.b",
            "patcher.mod",
            "dubwise.pa",
            "local.mod",
        ],
        &[
            "Wall",
            "Corpse_Human",
            "Contested",
            "GR_Tab",
            "Gun",
            "LocalOnly",
        ],
    );
    result.mods[4].steam_id = "2038874626".to_string();
    result.mods[5].steam_id = "0".to_string();

    let att = attribute(&result, Some(&game));
    let by_id = |id: &str| att.mods.iter().find(|m| m.package_id == id).unwrap();
    assert_eq!(by_id("mod.b").bytes, result.def_bytes["Contested"]);
    assert_eq!(by_id("mod.a").bytes, 0);
    assert_eq!(by_id("patcher.mod").bytes, result.def_bytes["GR_Tab"]);
    assert_eq!(att.mods[att.by_def["Wall"]].package_id, "ludeon.rimworld");
    assert_eq!(
        att.mods[att.by_def["Corpse_Human"]].package_id,
        "ludeon.rimworld"
    );
    assert!(by_id("dubwise.pa").installed);
    assert_eq!(att.mods[att.by_def["Gun"]].package_id, "dubwise.pa");
    assert!(!by_id("local.mod").installed);
    assert_eq!(att.unattributed_bytes, result.def_bytes["LocalOnly"]);

    let idx = scan_installed_mods(&game);
    assert!(idx.contains_key("mod.a"));
}

#[test]
fn rules_fire_with_counted_numbers_and_rank_high_first() {
    let mut r = ScanResult {
        path: PathBuf::from("x.rws"),
        file_size: 151 * 1024 * 1024,
        xml_bytes: 1000,
        world_pawns_alive: 900,
        world_pawns_dead: 100,
        world_pawn_apparel: 1500,
        dead_pawn_apparel: 2001,
        player_faction_id: "Faction_0".to_string(),
        maps: vec![MapInfo {
            items: 20001,
            filth: 5001,
            ..Default::default()
        }],
        ..Default::default()
    };
    r.world_pawns_by_faction.insert("Faction_1".into(), 900);
    r.world_pawns_by_faction.insert("Faction_0".into(), 100);
    r.dead_pawns_by_faction.insert("Faction_1".into(), 100);
    r.world_pawn_apparel_by_faction
        .insert("Faction_1".into(), 1500);
    r.component_bytes.insert("VTE.TradingManager".into(), 40);
    r.components_by_class.insert("VTE.TradingManager".into(), 1);

    let wp = world_pawns_rule(&r).unwrap();
    assert_eq!(wp.severity, "high");
    assert!(wp.message.contains("900 world pawns still tracked"));
    assert!(floor_items_rule(&r)
        .unwrap()
        .message
        .contains("20001 items"));
    assert!(filth_rule(&r).unwrap().message.contains("5001 filth"));
    assert!(apparel_on_corpses_rule(&r)
        .unwrap()
        .message
        .contains("2001 apparel items"));
    assert!(component_share_rule(&r)
        .unwrap()
        .message
        .contains("4.0% of the save"));
    assert!(autosave_size_rule(&r)
        .unwrap()
        .message
        .contains("151.0 MB save file"));

    let att = Attribution {
        mods: vec![ModAttribution {
            package_id: "big.mod".into(),
            name: "Big Mod".into(),
            steam_id: "0".into(),
            installed: true,
            folder: None,
            def_count: 0,
            bytes: 200,
            thing_count: 0,
        }],
        ..Default::default()
    };
    assert_eq!(mod_bytes_rule(&r, &att).len(), 1);

    let findings = evaluate(&r, &att);
    let rank = |s: &str| match s {
        "high" => 0,
        "medium" => 1,
        _ => 2,
    };
    for pair in findings.windows(2) {
        assert!(rank(pair[0].severity) <= rank(pair[1].severity));
    }
}

#[test]
fn report_is_self_contained_escapes_and_surfaces_unmapped() {
    let scan = stream_scan(&fixture_path("demosave 1.rws.gz")).unwrap();
    let att = attribute(&scan, None);
    let findings = evaluate(&scan, &att);
    let html = build_html(&scan, &att, &findings);
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(!html.contains("<script"));
    assert!(!html.contains("http://") && !html.contains("https://"));
    assert!(html.contains("1,589,091"));
    assert!(html.contains("(unattributed: mod folder not found)"));

    let mut evil = ScanResult {
        path: PathBuf::from("<script>&.rws"),
        file_size: 1000,
        xml_bytes: 1000,
        sha256_before: "a".into(),
        sha256_after: "a".into(),
        game_version: "1.7.4976 rev1043".into(),
        ..Default::default()
    };
    evil.sections.insert("maps".into(), 1000);
    evil.unmapped_blocks.insert("aaa".into(), [1, 100]);
    evil.unmapped_blocks.insert("zzz".into(), [2, 900]);
    let html2 = build_html(&evil, &Attribution::default(), &[]);
    assert!(html2.contains("&lt;script&gt;&amp;.rws"));
    assert!(html2.contains("New in 1.7 - not yet mapped"));
    let summary = summary_lines(&evil, &Attribution::default(), &[], None).join("\n");
    assert!(summary.find("zzz").unwrap() < summary.find("aaa").unwrap());
}
