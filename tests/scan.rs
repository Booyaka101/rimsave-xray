mod common;

use std::fs;

use common::{
    build_save, designation_block, faction_block, fixture_path, gunzip_to, map_block, meta_block,
    pawn_block, thing_block, write_file, TempDir, MODS,
};
use flate2::write::GzEncoder;
use flate2::Compression;
use rimsavexray::errors::AppError;
use rimsavexray::scan::{sha256_of, stream_scan, version_tuple, CAPTURE_CAP};
use std::io::Write;

#[test]
fn demosave1_counts_and_sections() {
    let path = fixture_path("demosave 1.rws.gz");
    let r = stream_scan(&path).expect("scan demosave 1");
    assert_eq!(r.game_version, "1.3.3200 rev726");
    assert_eq!(r.ticks_game, "41164371");
    assert_eq!(r.mods.len(), 135);
    assert_eq!(r.mods[0].package_id, "brrainz.harmony");
    assert_eq!(r.mods[0].name, "Harmony");
    assert_eq!(r.world_pawns_alive, 29);
    assert_eq!(r.world_pawns_dead, 97);
    assert_eq!(r.world_pawns_forced, 64);
    assert_eq!(r.world_pawn_apparel, 114);
    assert_eq!(r.dead_pawn_apparel, 18);
    assert_eq!(r.player_faction_id, "Faction_17");
    assert_eq!(r.maps.len(), 1);
    assert_eq!(r.map_things(), 15535);
    assert_eq!(r.filth(), 62);
    assert_eq!(r.floor_items(), 101);
    assert_eq!(r.corpses(), 29);
    assert_eq!(r.things_by_class.get("Plant").copied(), Some(11169));
    assert_eq!(r.designations.values().sum::<u64>(), 232);
    assert_eq!(r.sections.values().sum::<u64>(), r.xml_bytes);
    assert_eq!(r.xml_bytes, 20_831_455);
    assert_eq!(r.sections.get("(xml header)").copied(), Some(56));
    assert_eq!(r.sections.get("world").copied(), Some(10_630_036));
    assert_eq!(r.sections.get("maps").copied(), Some(6_235_236));
    assert_eq!(r.def_bytes.get("Human").copied(), Some(1_589_091));
    assert!(r.read_only_ok());
    assert_eq!(r.sha256_before, sha256_of(&path).unwrap());
}

#[test]
fn plain_rws_and_gzip_magic_without_suffix() {
    let td = TempDir::new("gz");
    let src = fixture_path("demosave 1.rws.gz");
    let plain = gunzip_to(&src, &td.path.join("demosave1.rws"));
    let r = stream_scan(&plain).unwrap();
    assert!(!r.compressed);
    assert_eq!(r.xml_bytes, fs::metadata(&plain).unwrap().len());
    assert_eq!(r.map_things(), 15535);
    assert_eq!(r.world_pawns_dead, 97);

    let weird = td.path.join("weird-name");
    fs::copy(&src, &weird).unwrap();
    let r2 = stream_scan(&weird).unwrap();
    assert!(r2.compressed);
    assert_eq!(r2.map_things(), 15535);
}

#[test]
fn section_and_thing_attribution_exact() {
    let td = TempDir::new("exact");
    let wall = thing_block("Wall", Some("Building"), false, 1);
    let steel = thing_block("Steel", None, true, 2);
    let xml = build_save(
        &meta_block("1.6.4850 rev646", MODS),
        "",
        "",
        "",
        "",
        &map_block(0, &format!("{wall}{steel}"), ""),
    );
    let p = write_file(&td.path, "test.rws", &xml);
    let r = stream_scan(&p).unwrap();
    assert_eq!(r.sections.values().sum::<u64>(), r.xml_bytes);
    assert_eq!(r.xml_bytes, fs::metadata(&p).unwrap().len());
    assert_eq!(r.def_bytes.get("Wall").copied(), Some(wall.len() as u64));
    assert_eq!(r.def_bytes.get("Steel").copied(), Some(steel.len() as u64));
}

#[test]
fn floor_items_filth_corpses_and_nested_stack_count() {
    let td = TempDir::new("counters");
    let things = format!(
        "{}{}{}{}{}",
        thing_block("Steel", None, true, 1),
        thing_block("Filth_Dirt", Some("Filth"), false, 2),
        thing_block("Corpse_Human", Some("Corpse"), false, 3),
        thing_block("Wall", Some("Building"), false, 4),
        thing_block("Apparel_Hat", None, true, 5),
    );
    let xml = build_save("", "", "", "", "", &map_block(0, &things, ""));
    let r = stream_scan(&write_file(&td.path, "t.rws", &xml)).unwrap();
    assert_eq!(r.floor_items(), 2);
    assert_eq!(r.filth(), 1);
    assert_eq!(r.corpses(), 1);

    let container = "<thing Class=\"Building_Crate\"><def>Crate</def><id>C1</id><innerContainer><innerList><li Class=\"ThingWithComps\"><def>Steel</def><id>S1</id><stackCount>50</stackCount></li></innerList></innerContainer></thing>";
    let xml2 = build_save("", "", "", "", "", &map_block(0, container, ""));
    let r2 = stream_scan(&write_file(&td.path, "c.rws", &xml2)).unwrap();
    assert_eq!(r2.floor_items(), 0);
    assert_eq!(r2.things_by_class.get("Building_Crate").copied(), Some(1));
}

#[test]
fn world_pawns_designations_and_components() {
    let td = TempDir::new("wp");
    let alive = format!(
        "{}{}",
        pawn_block("Human", 1, "Faction_0", 2, 3),
        pawn_block("Human", 2, "Faction_1", 1, 0)
    );
    let dead = pawn_block("Android", 3, "Faction_1", 4, 0);
    let factions = format!(
        "{}{}",
        faction_block(0, "PlayerColony"),
        faction_block(1, "Pirate")
    );
    let desigs = format!(
        "{}{}{}",
        designation_block("Hunt", 1),
        designation_block("Hunt", 2),
        designation_block("CutPlant", 3)
    );
    let game_comp = "<components><li Class=\"GameComponent_DebugTools\" /><li Class=\"Convergence.GameComponent_Sync\"><state>abc</state></li></components>";
    let thing_comp = "<thing Class=\"ThingWithComps\"><def>Gun</def><id>G1</id><comps><li Class=\"CompQuality\"><quality>Good</quality></li></comps></thing>";
    let map_comp =
        "<components><li Class=\"PipeSystem.AdvancedProcessorsManager\"><keys /></li></components>";
    let xml = build_save(
        "",
        game_comp,
        &factions,
        &alive,
        &dead,
        &map_block(0, &format!("{thing_comp}{map_comp}"), &desigs),
    );
    let r = stream_scan(&write_file(&td.path, "w.rws", &xml)).unwrap();
    assert_eq!(r.world_pawns_alive, 2);
    assert_eq!(r.world_pawns_dead, 1);
    assert_eq!(r.world_pawn_apparel, 7);
    assert_eq!(r.dead_pawn_apparel, 4);
    assert_eq!(r.world_pawn_inventory_items, 3);
    assert_eq!(r.player_faction_id, "Faction_0");
    assert_eq!(
        r.faction_defs.get("Faction_1").map(String::as_str),
        Some("Pirate")
    );
    assert_eq!(r.designations.get("Hunt").copied(), Some(2));
    assert_eq!(r.designations.get("CutPlant").copied(), Some(1));
    assert_eq!(r.thing_comps.get("CompQuality").copied(), Some(1));
    assert_eq!(
        r.component_bytes.get("GameComponent_DebugTools").copied(),
        Some(b"<li Class=\"GameComponent_DebugTools\" />".len() as u64)
    );
    assert_eq!(
        r.component_bytes
            .get("Convergence.GameComponent_Sync")
            .copied(),
        Some(b"<li Class=\"Convergence.GameComponent_Sync\"><state>abc</state></li>".len() as u64)
    );
}

#[test]
fn self_closing_maps_and_waylith_17_fixtures() {
    let td = TempDir::new("w17");
    let empty_maps = build_save("", "", "", "", "", "").replace("<maps></maps>", "<maps/>");
    let r = stream_scan(&write_file(&td.path, "empty_maps.rws", &empty_maps)).unwrap();
    assert!(r.maps.is_empty());
    assert_eq!(r.sections.values().sum::<u64>(), r.xml_bytes);

    assert_eq!(version_tuple("1.7.4976 rev1043"), vec![1, 7, 4976]);
    assert_eq!(version_tuple("1.6.4850 rev590"), vec![1, 6, 4850]);
    assert_eq!(version_tuple("nope"), vec![0]);

    let block = "<waylithMagic><deep>abc</deep></waylithMagic>";
    let xml17 = build_save(
        "<meta><gameVersion>1.7.4976 rev1043</gameVersion></meta>",
        block,
        "",
        "",
        "",
        &map_block(0, &thing_block("Wall", None, false, 1), ""),
    );
    let r17 = stream_scan(&write_file(&td.path, "v17.rws", &xml17)).unwrap();
    assert_eq!(
        r17.unmapped_blocks.get("waylithMagic").copied(),
        Some([1, block.len() as u64])
    );

    let xml16 = xml17.replace("1.7.4976 rev1043", "1.6.4850 rev590");
    let r16 = stream_scan(&write_file(&td.path, "v16.rws", &xml16)).unwrap();
    assert!(r16.unmapped_blocks.is_empty());

    let new_fx = fixture_path("waylith new colony.rws.gz");
    let rn = stream_scan(&new_fx).unwrap();
    assert_eq!(rn.game_version, "1.7.4976 rev1043");
    assert_eq!(rn.map_things(), 41267);
    assert_eq!(rn.world_pawns_total(), 19);
    assert_eq!(rn.xml_bytes, 19_599_794);
    assert!(rn.unmapped_blocks.is_empty());

    let mig_fx = fixture_path("waylith migrated save.rws.gz");
    let rm = stream_scan(&mig_fx).unwrap();
    assert_eq!(rm.ticks_game, "660013");
    assert_eq!(rm.mods.len(), 9);
    assert_eq!(rm.map_things(), 21328);
    assert_eq!(rm.xml_bytes, 11_440_957);
    assert!(rm.unmapped_blocks.is_empty());
}

#[test]
fn bom_capture_cap_and_bad_inputs() {
    let td = TempDir::new("edge");
    let big = "B".repeat(CAPTURE_CAP + 200_000);
    let xml = build_save(
        "",
        &format!("<giant>{big}</giant>"),
        "",
        "",
        "",
        &map_block(0, &thing_block("Wall", None, false, 1), ""),
    );
    let bom_path = td.path.join("bom.rws");
    let mut raw = vec![0xEF, 0xBB, 0xBF];
    raw.extend_from_slice(xml.as_bytes());
    fs::write(&bom_path, &raw).unwrap();
    let r = stream_scan(&bom_path).unwrap();
    assert_eq!(r.def_counts.get("Wall").copied(), Some(1));
    assert_eq!(r.sections.values().sum::<u64>(), r.xml_bytes);
    assert_eq!(
        r.sections.get("(xml header)").copied(),
        Some(3 + xml.find("<game>").unwrap() as u64)
    );

    let empty = td.path.join("empty.rws");
    fs::write(&empty, b"").unwrap();
    assert!(matches!(stream_scan(&empty), Err(AppError::User(m)) if m.contains("empty")));

    let bad = write_file(&td.path, "bad.rws", "<?xml version=\"1.0\"?><other/>");
    assert!(
        matches!(stream_scan(&bad), Err(AppError::User(m)) if m.contains("does not look like a RimWorld save"))
    );

    let trunc = td.path.join("trunc.rws");
    fs::write(&trunc, &xml[..xml.len() - 15]).unwrap();
    assert!(matches!(stream_scan(&trunc), Err(AppError::User(_))));

    let double_gz = td.path.join("double.gz");
    let mut inner = Vec::new();
    {
        let mut enc = GzEncoder::new(&mut inner, Compression::fast());
        enc.write_all(xml.as_bytes()).unwrap();
        enc.finish().unwrap();
    }
    let f = fs::File::create(&double_gz).unwrap();
    let mut outer = GzEncoder::new(f, Compression::fast());
    outer.write_all(&inner).unwrap();
    outer.finish().unwrap();
    assert!(matches!(stream_scan(&double_gz), Err(AppError::User(_))));

    let raw_fx = fs::read(fixture_path("demosave 1.rws.gz")).unwrap();
    let cut_gz = td.path.join("cut.rws.gz");
    fs::write(&cut_gz, &raw_fx[..raw_fx.len() / 2]).unwrap();
    assert!(matches!(stream_scan(&cut_gz), Err(AppError::User(_))));
}
