mod common;

use std::fs;

use common::{
    build_save, faction_block, fixture_path, map_block, meta_block, pawn_block, thing_block,
    write_file, write_mod, TempDir,
};
use flate2::write::GzEncoder;
use flate2::Compression;
use rimsavexray::discover::Game;
use rimsavexray::drift::{analyze_series, ols_slope, TICKS_PER_DAY};
use rimsavexray::errors::AppError;
use rimsavexray::prune::{default_pruned_path, prune_save};
use rimsavexray::scan::{sha256_of, stream_scan};
use std::io::Write;

fn dead_pawn(
    pawn_id: &str,
    faction: &str,
    apparel: &[&str],
    inv: &[&str],
    hediffs: &[&str],
    extra: &str,
) -> String {
    let worn: String = apparel
        .iter()
        .map(|a| format!("<li><def>Apparel_Shirt</def><id>{a}</id><health>100</health></li>"))
        .collect();
    let inv_x: String = inv
        .iter()
        .map(|i| format!("<li Class=\"ThingWithComps\"><def>MealSimple</def><id>{i}</id><stackCount>2</stackCount></li>"))
        .collect();
    let hd: String = hediffs
        .iter()
        .map(|h| format!("<li><loadID>{h}</loadID><def>Scratch</def></li>"))
        .collect();
    format!(
        "<li><def>Human</def><id>{pawn_id}</id><faction>{faction}</faction><verbs><li Class=\"Verb_MeleeAttackDamage\"><loadID>Thing_{pawn_id}_0_Smash</loadID></li></verbs><healthTracker><hediffSet><hediffs>{hd}</hediffs></hediffSet></healthTracker><apparel><wornApparel><InnerList>{worn}</InnerList></wornApparel></apparel><inventory><innerContainer><innerList>{inv_x}</innerList></innerContainer></inventory>{extra}</li>"
    )
}

fn world_save(
    factions: &str,
    forced: &[&str],
    alive: &str,
    dead: &str,
    game_extra: &str,
    maps_xml: &str,
) -> String {
    let forced_xml = if forced.is_empty() {
        "<pawnsForcefullyKeptAsWorldPawns />".to_string()
    } else {
        let items: String = forced.iter().map(|s| format!("<li>{s}</li>")).collect();
        format!("<pawnsForcefullyKeptAsWorldPawns>{items}</pawnsForcefullyKeptAsWorldPawns>")
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<savegame>{}<game><tickManager><ticksGame>120000</ticksGame></tickManager><scenario><playerFaction><def>PlayerFaction</def><factionDef>PlayerColony</factionDef></playerFaction></scenario>{game_extra}<world><info><name>PruneTest</name></info><factionManager><allFactions>{factions}</allFactions></factionManager><worldPawns>{forced_xml}<pawnsAlive>{alive}</pawnsAlive><pawnsDead>{dead}</pawnsDead></worldPawns><components /></world><maps>{maps_xml}</maps></game></savegame>",
        meta_block("1.6.4850 rev646", common::MODS)
    )
}

#[test]
fn ols_slope_exact_and_zero_span() {
    let (s, r2) = ols_slope(&[10.0, 12.5], &[100.0, 350.0]);
    assert!((s.unwrap() - 100.0).abs() < 1e-9);
    assert!((r2.unwrap() - 1.0).abs() < 1e-9);

    let (s2, r2_2) = ols_slope(&[100.0, 101.0, 104.0], &[10.0, 25.0, 50.0]);
    assert!((s2.unwrap() - 250.0 / 26.0).abs() < 1e-9);
    assert!(r2_2.unwrap() > 0.9 && r2_2.unwrap() < 1.0);

    assert_eq!(ols_slope(&[5.0, 5.0], &[10.0, 20.0]), (None, None));
}

#[test]
fn drift_three_plus_saves_out_of_order_ols_and_attribution() {
    let td = TempDir::new("drift");
    let root = td.path.join("RimWorld");
    fs::create_dir_all(&root).unwrap();
    let game = Game {
        root,
        version: "1.6.4850".into(),
    };
    write_mod(
        &game.data_dir().join("Core"),
        "ludeon.rimworld",
        "Core",
        &["Wall"],
    );
    write_mod(
        &game.mods_dir().join("Fast"),
        "fast.leaker",
        "Fast Leaker",
        &["FastBlob"],
    );
    write_mod(
        &game.mods_dir().join("Slow"),
        "slow.leaker",
        "Slow Leaker",
        &["SlowBlob"],
    );

    let mods = ["ludeon.rimworld", "fast.leaker", "slow.leaker"];
    let schedule = [
        ("day0.rws", 0u64, 10u32, 2u32, 100usize),
        ("day1.rws", TICKS_PER_DAY, 20, 4, 200),
        ("day4.rws", 4 * TICKS_PER_DAY, 50, 10, 500),
        ("day10.rws", 10 * TICKS_PER_DAY, 110, 22, 1100),
    ];
    let mut paths = Vec::new();
    for (fname, ticks, nf, ns, cl) in schedule {
        let mut things = String::new();
        for i in 0..nf {
            things.push_str(&thing_block("FastBlob", Some("Building"), false, i));
        }
        for i in 0..ns {
            things.push_str(&thing_block("SlowBlob", Some("Building"), false, i));
        }
        let comp = format!(
            "<components><li Class=\"FastLeaker.Comp\">{}</li></components>",
            "X".repeat(cl)
        );
        let xml = build_save(
            &meta_block("1.6.4850 rev646", &mods),
            &comp,
            &format!(
                "{}{}",
                faction_block(0, "PlayerColony"),
                faction_block(1, "Pirate")
            ),
            "",
            &pawn_block("Human", 1, "Faction_1", 0, 0),
            &map_block(0, &things, ""),
        )
        .replace(
            "<ticksGame>41164371</ticksGame>",
            &format!("<ticksGame>{ticks}</ticksGame>"),
        );
        paths.push(write_file(&td.path, fname, &xml));
    }

    let scrambled = vec![
        paths[2].clone(),
        paths[0].clone(),
        paths[3].clone(),
        paths[1].clone(),
    ];
    let series = analyze_series(&scrambled, Some(&game)).unwrap();
    assert_eq!(series.method, "ols");
    assert!(series.input_reordered);
    assert_eq!(series.span_ticks, Some(600_000));
    assert_eq!(series.mods[0].package_id, "fast.leaker");
    assert_eq!(series.mods[1].package_id, "slow.leaker");
    assert!((series.mods[0].things_per_day.unwrap() - 10.0).abs() < 1e-6);
    assert!((series.mods[1].things_per_day.unwrap() - 2.0).abs() < 1e-6);
    let comp = series
        .components
        .iter()
        .find(|c| c.name == "FastLeaker.Comp")
        .unwrap();
    assert!((comp.bytes_per_day.unwrap() - 100.0).abs() < 1e-6);
}

#[test]
fn prune_preserves_all_refs_and_source_sha() {
    let td = TempDir::new("prune");
    let factions = format!(
        "{}{}",
        faction_block(0, "PlayerColony"),
        faction_block(1, "Pirate")
    );
    let dead = format!(
        "{}{}{}{}{}",
        dead_pawn(
            "Pawn_Free",
            "Faction_1",
            &["App1"],
            &["Inv1"],
            &["9001"],
            ""
        ),
        dead_pawn("Pawn_Player", "Faction_0", &[], &[], &[], ""),
        dead_pawn("Pawn_Forced", "Faction_1", &[], &[], &[], ""),
        dead_pawn("Pawn_Hediff", "Faction_1", &[], &[], &["7777"], ""),
        dead_pawn("Pawn_Attr", "Faction_1", &[], &[], &[], ""),
    );
    let game_extra = "<components><li Class=\"Mod.Tracker\"><tracked>Thing_Filth_Slime3</tracked><hd>Hediff_7777</hd><holder ref=\"Thing_Pawn_Attr\" /></li></components>";
    let things = format!(
        "{}{}{}{}",
        thing_block("Filth_Dirt", Some("Filth"), false, 1),
        thing_block("Filth_Slime", Some("Filth"), false, 3),
        thing_block("CustomPuddle", Some("Filth"), false, 4),
        thing_block("Filth_Wall", Some("Building"), false, 5),
    );
    let xml = world_save(
        &factions,
        &["Thing_Pawn_Forced"],
        "",
        &dead,
        game_extra,
        &map_block(0, &things, ""),
    );
    let src = write_file(&td.path, "colony.rws", &xml);
    let sha_before = sha256_of(&src).unwrap();

    let dry = prune_save(&src, None, true, false).unwrap();
    assert!(!default_pruned_path(&src).exists());
    assert_eq!(dry.filth_pruned, 1);
    assert_eq!(dry.dead_pawns_pruned, 1);

    let res = prune_save(&src, None, false, false).unwrap();
    assert!(res.source_untouched());
    assert_eq!(sha256_of(&src).unwrap(), sha_before);
    assert_eq!(res.bytes_saved, dry.bytes_saved);
    assert_eq!(res.pruned_ids, dry.pruned_ids);
    assert_eq!(res.post_scan.as_ref().unwrap().world_pawns_dead, 4);
    assert_eq!(
        res.retained_by_ref["Pawn_Player"][0].reason,
        "player_faction"
    );
    assert_eq!(res.retained_by_ref["Pawn_Forced"][0].reason, "forced_kept");
    assert_eq!(res.retained_by_ref["Pawn_Hediff"][0].reason, "external_ref");
    assert!(res.retained_by_ref["Pawn_Attr"][0].path.contains("@ref"));

    assert!(matches!(
        prune_save(&src, Some(&src), false, false),
        Err(AppError::User(m)) if m.contains("in place")
    ));

    let gz_src = td.path.join("colony.rws.gz");
    let mut enc = GzEncoder::new(fs::File::create(&gz_src).unwrap(), Compression::fast());
    enc.write_all(xml.as_bytes()).unwrap();
    enc.finish().unwrap();
    let gz_out = td.path.join("out.pruned.rws.gz");
    let gr = prune_save(&gz_src, Some(&gz_out), false, false).unwrap();
    assert_eq!(&fs::read(&gz_out).unwrap()[..2], &[0x1f, 0x8b]);
    assert!(gr.post_scan.unwrap().compressed);
}

#[test]
fn prune_real_demosave1_fixture() {
    let td = TempDir::new("prune_d1");
    let src = fixture_path("demosave 1.rws.gz");
    let out = td.path.join("d1.pruned.rws");
    let res = prune_save(&src, Some(&out), false, false).unwrap();
    assert!(res.source_untouched());
    assert_eq!(res.filth_pruned, 62);
    assert_eq!(res.dead_pawns_pruned, 0);
    assert_eq!(res.dead_pawns_retained, 97);
    let post = stream_scan(&out).unwrap();
    assert_eq!(post.filth(), 0);
    assert_eq!(post.world_pawns_dead, 97);
    assert_eq!(post.xml_bytes, res.xml_bytes_before - res.bytes_saved);
}
