mod common;

use std::fs;
use std::path::Path;

use common::{build_save, fixture_path, map_block, thing_block, write_file, TempDir};
use rimsavexray::cli::main_with_args;
use rimsavexray::discover::{list_saves, parse_vdf, resolve_save_in, Game, VdfValue};
use rimsavexray::errors::AppError;
use rimsavexray::VERSION;

#[test]
fn vdf_parsing_and_game_paths() {
    let vdf = "\"libraryfolders\"\n{\n\"0\"\n{\n\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\"apps\"\n{\n\"294100\"\t\t\"123\"\n}\n}\n\"1\"\n{\n\"path\"\t\t\"D:\\\\SteamLibrary\"\n}\n}\n";
    let parsed = parse_vdf(vdf);
    let folders = parsed["libraryfolders"].as_map().unwrap();
    assert_eq!(
        folders["0"]
            .as_map()
            .unwrap()
            .get("path")
            .and_then(VdfValue::as_str),
        Some("C:\\Program Files (x86)\\Steam")
    );
    assert!(folders["0"]
        .as_map()
        .unwrap()
        .get("apps")
        .and_then(VdfValue::as_map)
        .unwrap()
        .contains_key("294100"));

    let td = TempDir::new("gpath");
    let lib_root = td.path.join("steamapps").join("common").join("RimWorld");
    fs::create_dir_all(&lib_root).unwrap();
    let g = Game {
        root: lib_root,
        version: "1.6".into(),
    };
    assert_eq!(
        g.workshop_dir(),
        Some(
            td.path
                .join("steamapps")
                .join("workshop")
                .join("content")
                .join("294100")
        )
    );
}

#[test]
fn resolve_and_list_saves_in_folder() {
    let td = TempDir::new("res");
    let a = write_file(&td.path, "Older.rws", &build_save("", "", "", "", "", ""));
    let b = write_file(&td.path, "Newer.rws", &build_save("", "", "", "", "", ""));
    write_file(&td.path, "notes.txt", "ignore");
    assert_eq!(list_saves(Some(&td.path)).len(), 2);
    assert!(a.exists() && b.exists());

    assert_eq!(resolve_save_in(Some("Older"), &td.path).unwrap(), a);
    assert!(matches!(
        resolve_save_in(Some("Nope"), &td.path),
        Err(AppError::User(m)) if m.contains("no save named 'Nope'") && m.contains("Older")
    ));

    let empty = TempDir::new("res_empty");
    assert!(matches!(
        resolve_save_in(None, &empty.path),
        Err(AppError::User(m)) if m.contains("no saves found")
    ));
}

#[test]
fn cli_end_to_end_exit_codes() {
    let td = TempDir::new("cli");
    let fx = fixture_path("demosave 1.rws.gz");
    let report = td.path.join("report.html");
    let code = main_with_args(&[
        fx.to_string_lossy().into_owned(),
        "--out".to_string(),
        report.to_string_lossy().into_owned(),
    ]);
    assert_eq!(code, 0);
    let html = fs::read_to_string(&report).unwrap();
    assert!(html.contains("1,589,091"));
    assert!(html.contains("Top 25 defs by bytes"));

    assert_eq!(
        main_with_args(&[td.path.join("missing.rws").to_string_lossy().into_owned()]),
        2
    );

    let save = write_file(
        &td.path,
        "x.rws",
        &build_save(
            "",
            "",
            "",
            "",
            "",
            &map_block(0, &thing_block("Wall", None, false, 1), ""),
        ),
    );
    assert_eq!(
        main_with_args(&[
            save.to_string_lossy().into_owned(),
            "--prune-out".to_string(),
            save.to_string_lossy().into_owned(),
        ]),
        2
    );
    assert_eq!(
        main_with_args(&[
            save.to_string_lossy().into_owned(),
            "--prune".to_string(),
            "--series".to_string(),
            save.to_string_lossy().into_owned(),
        ]),
        2
    );
    assert!(!VERSION.is_empty());
    assert!(Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("demosave 1.rws.gz")
        .exists());
}
