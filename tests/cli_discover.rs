mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use common::{
    build_save, fixture_path, map_block, meta_block, thing_block, write_file, write_mod, TempDir,
};
use rimsavexray::cli::main_with_args;
use rimsavexray::discover::{
    find_game, find_game_in_libraries, list_saves, looks_like_game, normalize_windows_slashes,
    parse_vdf, read_version, resolve_save_in, saves_candidates_for, saves_dir, select_saves_dir,
    steam_libraries_from, steam_roots_for, Game, Platform, VdfValue, GAME_ENV, SAVES_ENV,
};
use rimsavexray::errors::AppError;
use rimsavexray::mods::{attribute, scan_installed_mods};
use rimsavexray::scan::stream_scan;
use rimsavexray::VERSION;

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct EnvGuard {
    key: &'static str,
    prev: Option<std::ffi::OsString>,
}

impl EnvGuard {
    fn set(key: &'static str, val: impl AsRef<std::ffi::OsStr>) -> Self {
        let prev = std::env::var_os(key);
        std::env::set_var(key, val);
        Self { key, prev }
    }

    fn unset(key: &'static str) -> Self {
        let prev = std::env::var_os(key);
        std::env::remove_var(key);
        Self { key, prev }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match &self.prev {
            Some(v) => std::env::set_var(self.key, v),
            None => std::env::remove_var(self.key),
        }
    }
}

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
    let _lock = ENV_LOCK.lock().unwrap();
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

#[test]
fn linux_native_flatpak_and_proton_steam_deck_discovery() {
    let td = TempDir::new("linux_disc");
    let home = td.path.join("home");
    let steam_local = home.join(".local").join("share").join("Steam");
    let sd_lib = td
        .path
        .join("run")
        .join("media")
        .join("mmcblk0p1")
        .join("SteamLibrary");
    fs::create_dir_all(steam_local.join("config")).unwrap();
    fs::create_dir_all(sd_lib.join("steamapps").join("common").join("RimWorld")).unwrap();
    fs::write(
        sd_lib
            .join("steamapps")
            .join("common")
            .join("RimWorld")
            .join("RimWorldLinux"),
        b"elf",
    )
    .unwrap();
    fs::write(
        sd_lib
            .join("steamapps")
            .join("common")
            .join("RimWorld")
            .join("Version.txt"),
        "1.6.4850\n",
    )
    .unwrap();

    // VDF in config/libraryfolders.vdf with 294100 on the SD card library.
    let vdf = format!(
        "\"libraryfolders\"\n{{\n\"0\"\n{{\n\"path\" \"{}\"\n\"apps\"\n{{\n\"100\" \"1\"\n}}\n}}\n\"1\"\n{{\n\"path\" \"{}\"\n\"apps\"\n{{\n\"294100\" \"999\"\n}}\n}}\n}}\n",
        steam_local.to_string_lossy().replace('\\', "\\\\"),
        sd_lib.to_string_lossy().replace('\\', "\\\\")
    );
    fs::write(steam_local.join("config").join("libraryfolders.vdf"), vdf).unwrap();

    let roots = steam_roots_for(Platform::Linux, &home);
    assert_eq!(roots.len(), 4);
    assert!(roots.contains(&home.join(".steam").join("steam")));
    assert!(roots.contains(&home.join(".steam").join("root")));
    assert!(roots.contains(&steam_local));
    assert!(roots.contains(
        &home
            .join(".var")
            .join("app")
            .join("com.valvesoftware.Steam")
            .join(".local")
            .join("share")
            .join("Steam")
    ));

    let libs = steam_libraries_from(&roots);
    assert_eq!(libs.len(), 2);
    // Library containing app 294100 (SD card) is prioritized first.
    assert_eq!(libs[0], sd_lib);
    assert_eq!(libs[1], steam_local);

    let game = find_game_in_libraries(&libs).expect("find Linux RimWorld");
    assert_eq!(game.version, "1.6.4850");
    assert_eq!(
        game.workshop_dir(),
        Some(
            sd_lib
                .join("steamapps")
                .join("workshop")
                .join("content")
                .join("294100")
        )
    );

    // Worked example: Proton save under compatdata/294100 + Workshop mod attribution.
    let proton_saves = steam_local
        .join("steamapps")
        .join("compatdata")
        .join("294100")
        .join("pfx")
        .join("drive_c")
        .join("users")
        .join("steamuser")
        .join("AppData")
        .join("LocalLow")
        .join("Ludeon Studios")
        .join("RimWorld by Ludeon Studios")
        .join("Saves");
    fs::create_dir_all(&proton_saves).unwrap();
    let ws_mod = game.workshop_dir().unwrap().join("123456789");
    write_mod(&ws_mod, "test.mod.one", "Test Mod", &["DeckTurret"]);
    let meta = meta_block("1.6.4850 rev646", &["test.mod.one"]);
    let xml = build_save(
        &meta,
        "",
        "",
        "",
        "",
        &map_block(0, &thing_block("DeckTurret", None, false, 1), ""),
    );
    let save_path = write_file(&proton_saves, "Colony.rws", &xml);

    let candidates = saves_candidates_for(Platform::Linux, &home, &libs);
    assert_eq!(select_saves_dir(&candidates), proton_saves);
    assert_eq!(list_saves(Some(&proton_saves)), vec![save_path.clone()]);

    let scan = stream_scan(&save_path).unwrap();
    let att = attribute(&scan, Some(&game));
    assert_eq!(
        att.mods[att.by_def["DeckTurret"]].package_id,
        "test.mod.one"
    );
}

#[test]
fn linux_flatpak_and_empty_native_vs_proton_precedence() {
    let td = TempDir::new("linux_prec");
    let home = td.path.join("home");
    let flatpak_steam = home
        .join(".var")
        .join("app")
        .join("com.valvesoftware.Steam")
        .join(".local")
        .join("share")
        .join("Steam");
    fs::create_dir_all(&flatpak_steam).unwrap();

    let native_saves = home
        .join(".config")
        .join("unity3d")
        .join("Ludeon Studios")
        .join("RimWorld by Ludeon Studios")
        .join("Saves");
    let proton_short_saves = flatpak_steam
        .join("steamapps")
        .join("compatdata")
        .join("294100")
        .join("pfx")
        .join("drive_c")
        .join("users")
        .join("steamuser")
        .join("AppData")
        .join("LocalLow")
        .join("Ludeon Studios")
        .join("RimWorld")
        .join("Saves");

    let libs = steam_libraries_from(&steam_roots_for(Platform::Linux, &home));
    assert_eq!(libs, vec![flatpak_steam.clone()]);
    let candidates = saves_candidates_for(Platform::Linux, &home, &libs);

    // Neither exists -> primary OS default.
    assert_eq!(select_saves_dir(&candidates), native_saves);

    // Empty native dir exists alongside empty Proton dir -> first existing dir (native).
    fs::create_dir_all(&native_saves).unwrap();
    fs::create_dir_all(&proton_short_saves).unwrap();
    assert_eq!(select_saves_dir(&candidates), native_saves);

    // Populated Proton dir beats empty native dir (no shadowing).
    write_file(&proton_short_saves, "SteamDeck.rws.gz", "dummy");
    assert_eq!(select_saves_dir(&candidates), proton_short_saves);

    // Once native dir also holds a save, native takes priority in candidate order.
    write_file(&native_saves, "Native.rws", "dummy");
    assert_eq!(select_saves_dir(&candidates), native_saves);
}

#[test]
fn macos_bundle_discovery_data_mods_version_and_workshop() {
    let td = TempDir::new("mac_bundle");
    let home = td.path.join("home");
    let steam = home
        .join("Library")
        .join("Application Support")
        .join("Steam");
    let common_rw = steam.join("steamapps").join("common").join("RimWorld");
    let app = common_rw.join("RimWorldMac.app");
    let res_data = app.join("Contents").join("Resources").join("Data");
    fs::create_dir_all(res_data.join("Core")).unwrap();
    fs::write(
        app.join("Contents").join("Resources").join("Version.txt"),
        "\u{feff}1.6.4850 rev646\n",
    )
    .unwrap();
    // Empty Mods inside .app (with only a placeholder file), populated sibling Mods next to .app.
    fs::create_dir_all(app.join("Mods")).unwrap();
    fs::write(app.join("Mods").join("Place mods here.txt"), "").unwrap();
    let sibling_mods = common_rw.join("Mods");
    write_mod(&res_data.join("Core"), "ludeon.rimworld", "Core", &["Wall"]);
    write_mod(
        &sibling_mods.join("LocalMacMod"),
        "mac.local.mod",
        "Local Mac Mod",
        &["MacBench"],
    );
    let ws_dir = steam
        .join("steamapps")
        .join("workshop")
        .join("content")
        .join("294100");
    write_mod(
        &ws_dir.join("987654321"),
        "mac.ws.mod",
        "Mac WS Mod",
        &["MacTurret"],
    );

    assert!(looks_like_game(&common_rw));
    assert!(looks_like_game(&app));

    let roots = steam_roots_for(Platform::MacOs, &home);
    assert_eq!(roots, vec![steam.clone()]);
    let libs = steam_libraries_from(&roots);
    let game = find_game_in_libraries(&libs).expect("find macOS RimWorld");
    assert_eq!(game.root, app);
    assert_eq!(game.version, "1.6.4850 rev646");
    assert_eq!(game.data_dir(), res_data);
    assert_eq!(game.mods_dir(), sibling_mods);
    assert_eq!(game.workshop_dir(), Some(ws_dir));

    let installed = scan_installed_mods(&game);
    assert!(installed.contains_key("ludeon.rimworld"));
    assert!(installed.contains_key("mac.local.mod"));
    assert!(installed.contains_key("mac.ws.mod"));

    // Also verify Contents/Data/Core layout and macOS saves precedence.
    let td2 = TempDir::new("mac_alt");
    let app2 = td2.path.join("RimWorldMac.app");
    fs::create_dir_all(app2.join("Contents").join("Data").join("Core")).unwrap();
    fs::write(app2.join("Contents").join("Version.txt"), "1.7.4976").unwrap();
    assert!(looks_like_game(&app2));
    assert_eq!(read_version(&app2), "1.7.4976");
    let g2 = Game {
        root: app2.clone(),
        version: read_version(&app2),
    };
    assert_eq!(g2.data_dir(), app2.join("Contents").join("Data"));

    let mac_saves = saves_candidates_for(Platform::MacOs, &home, &[]);
    assert_eq!(mac_saves.len(), 3);
    assert_eq!(
        mac_saves[0],
        home.join("Library")
            .join("Application Support")
            .join("RimWorld")
            .join("Saves")
    );
    fs::create_dir_all(&mac_saves[2]).unwrap();
    write_file(&mac_saves[2], "UnityMac.rws", "save");
    assert_eq!(select_saves_dir(&mac_saves), mac_saves[2]);
}

#[test]
fn windows_defaults_and_vdf_slash_normalization() {
    let home = PathBuf::from(r"C:\Users\Player");
    let win_saves = saves_candidates_for(Platform::Windows, &home, &[]);
    assert_eq!(
        win_saves,
        vec![home
            .join("AppData")
            .join("LocalLow")
            .join("Ludeon Studios")
            .join("RimWorld by Ludeon Studios")
            .join("Saves")]
    );

    assert_eq!(
        normalize_windows_slashes("C:/Program Files (x86)/Steam/"),
        PathBuf::from(r"C:\Program Files (x86)\Steam")
    );
    assert_eq!(normalize_windows_slashes("C:/"), PathBuf::from(r"C:\"));

    // Real VDF deduplication with forward slashes and mixed-case duplicates on Windows.
    let td = TempDir::new("vdf_norm");
    let steam_a = td.path.join("SteamMain");
    let steam_b = td.path.join("SteamLibB");
    fs::create_dir_all(steam_a.join("steamapps")).unwrap();
    fs::create_dir_all(&steam_b).unwrap();
    let a_fwd = steam_a.to_string_lossy().replace('\\', "/");
    #[cfg(windows)]
    let a_dup = a_fwd.to_ascii_uppercase();
    #[cfg(not(windows))]
    let a_dup = a_fwd.clone();
    let a_esc = steam_a.to_string_lossy().replace('\\', "\\\\");
    let b_fwd = steam_b.to_string_lossy().replace('\\', "/");
    let vdf = format!(
        "\"libraryfolders\"\n{{\n\"0\"\n{{\n\"path\" \"{a_dup}/\"\n}}\n\"1\"\n{{\n\"path\" \"{a_esc}\"\n}}\n\"2\"\n{{\n\"path\" \"{b_fwd}\"\n\"apps\"\n{{\n\"294100\" \"42\"\n}}\n}}\n}}\n"
    );
    fs::write(steam_a.join("steamapps").join("libraryfolders.vdf"), vdf).unwrap();

    let libs = steam_libraries_from(std::slice::from_ref(&steam_a));
    assert_eq!(libs.len(), 2);
    assert_eq!(
        fs::canonicalize(&libs[0]).unwrap(),
        fs::canonicalize(&steam_b).unwrap()
    );
    assert_eq!(
        fs::canonicalize(&libs[1]).unwrap(),
        fs::canonicalize(&steam_a).unwrap()
    );
}

#[test]
fn env_overrides_rimworld_dir_and_saves_dir() {
    let _lock = ENV_LOCK.lock().unwrap();
    let td = TempDir::new("env_ovr");
    let game_a = td.path.join("GameEnv");
    let game_b = td.path.join("GameFlag");
    let saves_custom = td.path.join("MySaves");
    fs::create_dir_all(game_a.join("Data").join("Core")).unwrap();
    fs::write(game_a.join("Version.txt"), "1.6.1000").unwrap();
    fs::create_dir_all(&game_b).unwrap();
    fs::write(game_b.join("RimWorldLinux.x86_64"), b"elf").unwrap();
    fs::write(game_b.join("Version.txt"), "1.7.4976").unwrap();
    fs::create_dir_all(&saves_custom).unwrap();
    write_file(
        &saves_custom,
        "EnvColony.rws",
        &build_save("", "", "", "", "", ""),
    );

    let _g_env = EnvGuard::set(GAME_ENV, &game_a);
    let _s_env = EnvGuard::set(SAVES_ENV, &saves_custom);

    // RIMWORLD_DIR used when --game is omitted.
    let found_env = find_game(None).expect("find game from RIMWORLD_DIR");
    assert_eq!(found_env.version, "1.6.1000");

    // Explicit --game overrides RIMWORLD_DIR.
    let found_explicit = find_game(Some(&game_b)).expect("find game from explicit --game");
    assert_eq!(found_explicit.version, "1.7.4976");

    // RIMWORLD_SAVES_DIR wins in saves_dir() and list_saves(None).
    assert_eq!(saves_dir(), saves_custom);
    let listed = list_saves(None);
    assert_eq!(listed.len(), 1);
    assert_eq!(
        listed[0].file_name().unwrap().to_string_lossy(),
        "EnvColony.rws"
    );

    // Unsetting restores normal lookup.
    drop(_g_env);
    let _g_unset = EnvGuard::unset(GAME_ENV);
    assert!(looks_like_game(&game_a));
    assert!(looks_like_game(&game_b));
}
