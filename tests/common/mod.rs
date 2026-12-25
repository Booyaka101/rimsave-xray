#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use flate2::read::MultiGzDecoder;

pub const MODS: &[&str] = &[
    "ludeon.rimworld",
    "ludeon.rimworld.royalty",
    "brrainz.harmony",
    "test.mod.one",
];

fn mod_name(id: &str) -> &str {
    match id {
        "ludeon.rimworld" => "Core",
        "ludeon.rimworld.royalty" => "Royalty",
        "brrainz.harmony" => "Harmony",
        "test.mod.one" => "Test Mod",
        "leaky.mod" => "Leaky Mod",
        "stable.mod" => "Stable Mod",
        "fast.leaker" => "Fast Leaker",
        "slow.leaker" => "Slow Leaker",
        other => other,
    }
}

pub struct TempDir {
    pub path: PathBuf,
}

static DIR_SEQ: AtomicU64 = AtomicU64::new(0);

impl TempDir {
    pub fn new(prefix: &str) -> Self {
        let pid = std::process::id();
        let seq = DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("rimsavexray-test-{prefix}-{pid}-{seq}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

pub fn gunzip_to(src: &Path, dst: &Path) -> PathBuf {
    let input = fs::File::open(src).expect("open gz");
    let mut dec = MultiGzDecoder::new(input);
    let mut out = fs::File::create(dst).expect("create dst");
    std::io::copy(&mut dec, &mut out).expect("gunzip");
    dst.to_path_buf()
}

pub fn write_file(dir: &Path, name: &str, contents: &str) -> PathBuf {
    let p = dir.join(name);
    fs::write(&p, contents.as_bytes()).expect("write file");
    p
}

pub fn meta_block(version: &str, mods: &[&str]) -> String {
    let mod_ids: String = mods.iter().map(|m| format!("<li>{m}</li>")).collect();
    let steam_ids: String = mods.iter().map(|_| "<li>0</li>").collect();
    let names: String = mods
        .iter()
        .map(|m| format!("<li>{}</li>", mod_name(m)))
        .collect();
    format!(
        "<meta><gameVersion>{version}</gameVersion><modIds>{mod_ids}</modIds><modSteamIds>{steam_ids}</modSteamIds><modNames>{names}</modNames></meta>"
    )
}

pub fn faction_block(load_id: u32, fdef: &str) -> String {
    format!("<li><def>{fdef}</def><name>F{load_id}</name><loadID>{load_id}</loadID></li>")
}

pub fn pawn_block(def_name: &str, pid: u32, faction: &str, apparel: u32, inventory: u32) -> String {
    let worn: String = (0..apparel)
        .map(|i| format!("<li><def>Apparel_Shirt{i}</def><id>A{i}</id><health>100</health><stackCount>1</stackCount></li>"))
        .collect();
    let inv: String = (0..inventory)
        .map(|i| format!("<li Class=\"ThingWithComps\"><def>MealSimple{i}</def><id>M{i}</id><health>1</health><stackCount>3</stackCount></li>"))
        .collect();
    format!(
        "<li><def>{def_name}</def><id>{def_name}{pid}</id><faction>{faction}</faction><apparel><wornApparel><InnerList>{worn}</InnerList></wornApparel></apparel><inventory><innerContainer><innerList>{inv}</innerList></innerContainer></inventory></li>"
    )
}

pub fn thing_block(def_name: &str, cls: Option<&str>, stack: bool, ident: u32) -> String {
    let attr = cls.map(|c| format!(" Class=\"{c}\"")).unwrap_or_default();
    let stack_xml = if stack {
        "<stackCount>5</stackCount>"
    } else {
        ""
    };
    format!("<thing{attr}><def>{def_name}</def><id>{def_name}{ident}</id><health>100</health>{stack_xml}</thing>")
}

pub fn map_block(index: usize, things: &str, designations: &str) -> String {
    format!(
        "<li><uniqueID>{index}</uniqueID><mapInfo><size>(50, 1, 50)</size></mapInfo><things>{things}</things><designationManager><allDesignations>{designations}</allDesignations></designationManager></li>"
    )
}

pub fn designation_block(def_name: &str, ident: u32) -> String {
    format!("<li><def>{def_name}</def><target>Thing_X{ident}</target></li>")
}

pub fn build_save(
    meta: &str,
    game_scalars: &str,
    factions: &str,
    world_pawns_alive: &str,
    world_pawns_dead: &str,
    maps_xml: &str,
) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<savegame>{meta}<game><tickManager><ticksGame>41164371</ticksGame></tickManager><scenario><playerFaction><def>PlayerFaction</def><factionDef>PlayerColony</factionDef></playerFaction></scenario>{game_scalars}<components /><world><info><name>Test</name></info><factionManager><allFactions>{factions}</allFactions></factionManager><worldPawns><pawnsForcefullyKeptAsWorldPawns /><pawnsAlive>{world_pawns_alive}</pawnsAlive><pawnsDead>{world_pawns_dead}</pawnsDead></worldPawns><components /></world><maps>{maps_xml}</maps></game></savegame>"
    )
}

pub fn write_mod(folder: &Path, package_id: &str, name: &str, def_names: &[&str]) {
    let about = folder.join("About");
    fs::create_dir_all(&about).expect("about dir");
    fs::write(
        about.join("About.xml"),
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ModMetaData><packageId>{package_id}</packageId><name>{name}</name><supportedVersions><li>1.6</li></supportedVersions></ModMetaData>"
        ),
    )
    .expect("write about");
    let defs = folder.join("Defs").join("ThingDefs");
    fs::create_dir_all(&defs).expect("defs dir");
    let body: String = def_names
        .iter()
        .map(|d| format!("<ThingDef><defName>{d}</defName></ThingDef>"))
        .collect();
    fs::write(
        defs.join("ThingDefs.xml"),
        format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<Defs>{body}</Defs>"),
    )
    .expect("write defs");
}
