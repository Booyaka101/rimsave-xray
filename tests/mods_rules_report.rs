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
    assert_eq!(by_id("mod.b").def_count, 1);
    assert_eq!(by_id("mod.a").bytes, 0);
    assert_eq!(by_id("mod.a").def_count, 0);
    assert_eq!(by_id("patcher.mod").bytes, result.def_bytes["GR_Tab"]);
    assert_eq!(by_id("patcher.mod").def_count, 1);
    assert_eq!(by_id("ludeon.rimworld").def_count, 2);
    assert_eq!(att.mods[att.by_def["Wall"]].package_id, "ludeon.rimworld");
    assert_eq!(
        att.mods[att.by_def["Corpse_Human"]].package_id,
        "ludeon.rimworld"
    );
    assert!(by_id("dubwise.pa").installed);
    assert_eq!(by_id("dubwise.pa").def_count, 1);
    assert_eq!(att.mods[att.by_def["Gun"]].package_id, "dubwise.pa");
    assert!(!by_id("local.mod").installed);
    assert_eq!(att.unattributed_bytes, result.def_bytes["LocalOnly"]);
    assert_eq!(att.unattributed_defs, 1);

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
    assert!(!html.contains("<script src"));
    assert_eq!(html.matches("<script>").count(), 1);
    let body_before_script = html.split("<script>").next().unwrap();
    assert!(!body_before_script.contains("<script"));
    assert!(!html.contains("http://") && !html.contains("https://"));
    assert!(!html.contains('\u{2014}'));
    assert!(html.contains("#f8f8f9") && html.contains("#0c0c0d"));
    assert!(html.contains("#d94e2a") && html.contains("#f06a43"));
    assert!(html.contains("booyaka:theme") && html.contains("embed"));
    for banned in [
        "#14161a", "#4d82c4", "#9fb4d8", "#0f172a", "#1e293b", "#334155", "#6366f1", "#7c3aed",
        "#8b5cf6",
    ] {
        assert!(!html.contains(banned), "unexpected color {banned}");
    }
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
    assert!(!html2.split("<script>").next().unwrap().contains("<script"));
    assert!(html2.contains("New in 1.7 - not yet mapped"));
    let summary = summary_lines(&evil, &Attribution::default(), &[], None).join("\n");
    assert!(summary.find("zzz").unwrap() < summary.find("aaa").unwrap());
}

fn write_xml_defs(dir: &std::path::Path, file_name: &str, def_names: &[&str]) {
    fs::create_dir_all(dir).unwrap();
    let body: String = def_names
        .iter()
        .map(|d| format!("<ThingDef><defName>{d}</defName></ThingDef>"))
        .collect();
    fs::write(
        dir.join(file_name),
        format!("<?xml version=\"1.0\" encoding=\"utf-8\"?><Defs>{body}</Defs>"),
    )
    .unwrap();
}

#[test]
fn loadfolders_versioned_subfolders_and_nonzero_defs_in_html_and_json() {
    let td = TempDir::new("loadfolders_e2e");
    let root = td.path.join("RimWorld");
    fs::create_dir_all(root.join("Data").join("Core")).unwrap();
    fs::write(root.join("Version.txt"), "1.6.4871 rev590\n").unwrap();
    let game = Game {
        root: root.clone(),
        version: "1.6.4871 rev590".to_string(),
    };

    // Mod using LoadFolders.xml with conditional Biotech folder and Windows backslash path.
    let vfe = game.mods_dir().join("VFE");
    fs::create_dir_all(vfe.join("About")).unwrap();
    fs::write(
        vfe.join("About").join("About.xml"),
        "<ModMetaData><packageId>vfe.mechanoids</packageId><name>VFE Mechanoids</name></ModMetaData>",
    )
    .unwrap();
    fs::write(
        vfe.join("LoadFolders.xml"),
        "<loadFolders><v1.6><li>1.6</li><li IfModActive=\"ludeon.rimworld.biotech\">1.6\\Biotech</li><li IfModActive=\"missing.dlc\">1.6/Missing</li></v1.6></loadFolders>",
    )
    .unwrap();
    write_xml_defs(
        &vfe.join("1.6").join("Defs"),
        "Buildings.xml",
        &["VFE_AutoMiner"],
    );
    write_xml_defs(
        &vfe.join("1.6").join("Biotech").join("Defs"),
        "Bio.xml",
        &["VFE_BioPod"],
    );
    write_xml_defs(
        &vfe.join("1.6").join("Missing").join("Defs"),
        "No.xml",
        &["VFE_ShouldSkip"],
    );
    fs::create_dir_all(vfe.join("1.6").join("Patches")).unwrap();
    fs::write(
        vfe.join("1.6").join("Patches").join("P.xml"),
        "<Patch><Operation Class=\"PatchOperationAdd\"><xpath>/Defs</xpath><value><ThingDef><defName>VFE_Patched</defName></ThingDef></value></Operation></Patch>",
    )
    .unwrap();

    // Implicit Common/ + 1.6/ mod with no LoadFolders.xml and no root Defs/.
    let implicit = game.mods_dir().join("Implicit");
    fs::create_dir_all(implicit.join("About")).unwrap();
    fs::write(
        implicit.join("About").join("About.xml"),
        "<ModMetaData><packageId>implicit.mod</packageId><name>Implicit Mod</name></ModMetaData>",
    )
    .unwrap();
    write_xml_defs(
        &implicit.join("Common").join("Defs"),
        "C.xml",
        &["Imp_Common"],
    );
    write_xml_defs(&implicit.join("1.6").join("Defs"), "V.xml", &["Imp_16"]);
    write_xml_defs(&implicit.join("1.5").join("Defs"), "Old.xml", &["Imp_15"]);

    // Steam-ID fallback folder with only 1.6/Defs (no About/ and no root Defs/).
    let steam_only = game.mods_dir().join("555555555");
    write_xml_defs(
        &steam_only.join("1.6").join("Defs"),
        "S.xml",
        &["Steam_Only"],
    );

    // Mod with malformed LoadFolders.xml must warn and still attribute via default folders.
    let broken = game.mods_dir().join("Broken");
    fs::create_dir_all(broken.join("About")).unwrap();
    fs::write(
        broken.join("About").join("About.xml"),
        "<ModMetaData><packageId>broken.lf</packageId><name>Broken LF</name></ModMetaData>",
    )
    .unwrap();
    fs::write(broken.join("LoadFolders.xml"), "<loadFolders><unclosed>").unwrap();
    write_xml_defs(
        &broken.join("1.6").join("Defs"),
        "B.xml",
        &["Broken_Recovered"],
    );

    let mods = [
        "ludeon.rimworld.biotech",
        "vfe.mechanoids",
        "implicit.mod",
        "renamed.steam",
        "broken.lf",
    ];
    let defs = [
        "VFE_AutoMiner",
        "VFE_BioPod",
        "VFE_ShouldSkip",
        "VFE_Patched",
        "Imp_Common",
        "Imp_16",
        "Imp_15",
        "Steam_Only",
        "Broken_Recovered",
    ];
    let meta = common::meta_block("1.6.4871 rev590", &mods);
    let things: String = defs
        .iter()
        .enumerate()
        .map(|(i, d)| thing_block(d, None, false, i as u32))
        .collect();
    let save_path = write_file(
        &td.path,
        "multi.rws",
        &build_save(&meta, "", "", "", "", &map_block(0, &things, "")),
    );
    let mut scan = stream_scan(&save_path).unwrap();
    scan.mods[3].steam_id = "555555555".to_string();

    let att = attribute(&scan, Some(&game));
    let by_id = |id: &str| att.mods.iter().find(|m| m.package_id == id).unwrap();
    assert_eq!(by_id("vfe.mechanoids").def_count, 3);
    assert_eq!(
        by_id("vfe.mechanoids").bytes,
        scan.def_bytes["VFE_AutoMiner"]
            + scan.def_bytes["VFE_BioPod"]
            + scan.def_bytes["VFE_Patched"]
    );
    assert_eq!(by_id("implicit.mod").def_count, 2);
    assert!(by_id("renamed.steam").installed);
    assert_eq!(by_id("renamed.steam").def_count, 1);
    assert_eq!(by_id("broken.lf").def_count, 1);
    assert_eq!(att.unattributed_defs, 2); // VFE_ShouldSkip + Imp_15
    assert!(att
        .warnings
        .iter()
        .any(|w| w.contains("malformed LoadFolders.xml")));

    let html = build_html(&scan, &att, &evaluate(&scan, &att));
    assert!(html.contains(r#"<tr><td>vfe.mechanoids</td><td class="n">3</td><td class="n">3</td>"#));
    assert!(html.contains(r#"<tr><td>implicit.mod</td><td class="n">2</td><td class="n">2</td>"#));

    // Also verify --json emits non-zero defs via the compiled binary CLI.
    let bin = env!("CARGO_BIN_EXE_rimsavexray");
    let out = std::process::Command::new(bin)
        .args([
            save_path.to_str().unwrap(),
            "--game",
            root.to_str().unwrap(),
            "--out",
            "none",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let jmods = json["attribution"]["mods"].as_array().unwrap();
    let vfe_json = jmods
        .iter()
        .find(|m| m["packageId"] == "vfe.mechanoids")
        .unwrap();
    assert_eq!(vfe_json["defs"], 3);
    let imp_json = jmods
        .iter()
        .find(|m| m["packageId"] == "implicit.mod")
        .unwrap();
    assert_eq!(imp_json["defs"], 2);
    assert_eq!(json["attribution"]["unattributedDefs"], 3); // Steam_Only has steam_id=0 in raw file
    assert!(!json["attribution"]["warnings"]
        .as_array()
        .unwrap()
        .is_empty());

    // Verify --series mod attribution picks up versioned 1.6/Defs/.
    let save2_xml = build_save(
        &meta,
        "",
        "",
        "",
        "",
        &map_block(
            0,
            &format!(
                "{}{}",
                thing_block("VFE_AutoMiner", None, false, 1),
                thing_block("VFE_AutoMiner", None, false, 2),
            ),
            "",
        ),
    )
    .replace(
        "<ticksGame>41164371</ticksGame>",
        "<ticksGame>41224371</ticksGame>",
    );
    let save2_path = write_file(&td.path, "multi2.rws", &save2_xml);
    let series = rimsavexray::drift::analyze_series(&[save_path, save2_path], Some(&game)).unwrap();
    assert!(series
        .mods
        .iter()
        .any(|m| m.package_id == "vfe.mechanoids" && m.bytes_first > 0));
}
