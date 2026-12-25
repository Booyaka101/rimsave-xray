//! Streaming single-pass RimWorld save scanner with exact byte attribution.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::Instant;

use flate2::read::MultiGzDecoder;
use indexmap::IndexMap;
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::errors::{AppError, Result};
use crate::fmt::{display_path, round_ties_even_digits};

pub const CHUNK: usize = 1 << 20;
pub const CAPTURE_CAP: usize = 1 << 16;
pub const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];

// Structural vocabulary measured across RimWorld 1.3-1.6 saves.
// Blocks outside it in a 1.7+ save are surfaced rather than silently dropped.
pub const KNOWN_DEPTH2: &[&str] = &["meta", "game"];
pub const KNOWN_GAME_CHILDREN: &[&str] = &[
    "analysisManager",
    "battleLog",
    "cameraMap",
    "components",
    "currentMapIndex",
    "customXenogermDatabase",
    "customXenotypeDatabase",
    "dateNotifier",
    "drugPolicyDatabase",
    "entityCodex",
    "foodRestrictionDatabase",
    "gameEnder",
    "hiddenItemsManager",
    "history",
    "info",
    "letterStack",
    "maps",
    "outfitDatabase",
    "playLog",
    "playSettings",
    "questManager",
    "readingPolicyDatabase",
    "relationshipRecords",
    "researchManager",
    "rules",
    "scenario",
    "storyWatcher",
    "storyteller",
    "studyManager",
    "taleManager",
    "tickManager",
    "transportShipManager",
    "tutor",
    "uniqueIDsManager",
    "world",
];

fn is_known_structural_name(name: &str) -> bool {
    KNOWN_DEPTH2.contains(&name) || KNOWN_GAME_CHILDREN.contains(&name)
}

/// `'1.7.4976 rev1043' -> vec![1, 7, 4976]`; unparseable -> `vec![0]`.
pub fn version_tuple(version: &str) -> Vec<u32> {
    let s = version.trim();
    let mut parts = s.split('.');
    let Some(major_s) = parts.next() else {
        return vec![0];
    };
    let major_digits: String = major_s.chars().take_while(|c| c.is_ascii_digit()).collect();
    if major_digits.is_empty() || major_digits.len() != major_s.len() {
        return vec![0];
    }
    let Some(minor_s) = parts.next() else {
        return vec![0];
    };
    let minor_digits: String = minor_s.chars().take_while(|c| c.is_ascii_digit()).collect();
    if minor_digits.is_empty() {
        return vec![0];
    }
    let patch = if minor_digits.len() == minor_s.len() {
        if let Some(patch_s) = parts.next() {
            let p_digits: String = patch_s.chars().take_while(|c| c.is_ascii_digit()).collect();
            if p_digits.is_empty() {
                0
            } else {
                p_digits.parse::<u32>().unwrap_or(0)
            }
        } else {
            0
        }
    } else {
        0
    };
    vec![
        major_digits.parse::<u32>().unwrap_or(0),
        minor_digits.parse::<u32>().unwrap_or(0),
        patch,
    ]
}

#[derive(Debug, Clone, Default)]
pub struct MapInfo {
    pub index: usize,
    pub start: u64,
    pub end: u64,
    pub things: u64,
    pub filth: u64,
    pub items: u64,
    pub pawns: u64,
    pub corpses: u64,
}

impl MapInfo {
    pub fn bytes(&self) -> u64 {
        self.end.saturating_sub(self.start)
    }
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModEntry {
    pub package_id: String,
    pub steam_id: String,
    pub name: String,
}

#[derive(Debug, Clone, Default)]
pub struct ScanResult {
    pub path: PathBuf,
    pub file_size: u64,
    pub xml_bytes: u64,
    pub compressed: bool,
    pub sha256_before: String,
    pub sha256_after: String,
    pub game_version: String,
    pub ticks_game: String,
    pub mods: Vec<ModEntry>,
    pub sections: IndexMap<String, u64>,
    pub maps: Vec<MapInfo>,
    pub def_counts: IndexMap<String, u64>,
    pub def_bytes: IndexMap<String, u64>,
    pub things_by_class: IndexMap<String, u64>,
    pub thing_comps: IndexMap<String, u64>,
    pub components_by_class: IndexMap<String, u64>,
    pub component_bytes: IndexMap<String, u64>,
    pub designations: IndexMap<String, u64>,
    pub world_pawns_alive: u64,
    pub world_pawns_dead: u64,
    pub world_pawns_forced: u64,
    pub world_pawns_by_faction: IndexMap<String, u64>,
    pub dead_pawns_by_faction: IndexMap<String, u64>,
    pub world_pawn_apparel: u64,
    pub world_pawn_apparel_by_faction: IndexMap<String, u64>,
    pub world_pawn_inventory_items: u64,
    pub dead_pawn_apparel: u64,
    pub player_faction_id: String,
    pub player_faction_def: String,
    pub faction_defs: HashMap<String, String>,
    pub unmapped_blocks: IndexMap<String, [u64; 2]>,
    pub parse_seconds: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanJson {
    pub path: String,
    pub file_size: u64,
    pub xml_bytes: u64,
    pub compressed: bool,
    pub sha256_before: String,
    pub sha256_after: String,
    pub read_only_ok: bool,
    pub game_version: String,
    pub ticks_game: String,
    pub mods: Vec<ModEntry>,
    pub sections: IndexMap<String, u64>,
    pub maps: Vec<MapJson>,
    pub def_counts: IndexMap<String, u64>,
    pub def_bytes: IndexMap<String, u64>,
    pub things_by_class: IndexMap<String, u64>,
    pub thing_comps: IndexMap<String, u64>,
    pub components_by_class: IndexMap<String, u64>,
    pub component_bytes: IndexMap<String, u64>,
    pub designations: IndexMap<String, u64>,
    pub unmapped_blocks: IndexMap<String, UnmappedJson>,
    pub world_pawns: WorldPawnsJson,
    pub parse_seconds: f64,
}

#[derive(Serialize)]
pub struct MapJson {
    pub index: usize,
    pub bytes: u64,
    pub things: u64,
    pub filth: u64,
    pub items: u64,
    pub pawns: u64,
    pub corpses: u64,
}

#[derive(Serialize)]
pub struct UnmappedJson {
    pub count: u64,
    pub bytes: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldPawnsJson {
    pub alive: u64,
    pub dead: u64,
    pub forced_kept: u64,
    pub by_faction: IndexMap<String, u64>,
    pub dead_by_faction: IndexMap<String, u64>,
    pub apparel: u64,
    pub apparel_by_faction: IndexMap<String, u64>,
    pub inventory_items: u64,
    pub dead_pawn_apparel: u64,
    pub player_faction_id: String,
    pub player_faction_def: String,
}

pub fn sort_map_desc(map: &IndexMap<String, u64>) -> IndexMap<String, u64> {
    let mut pairs: Vec<(String, u64)> = map.iter().map(|(k, v)| (k.clone(), *v)).collect();
    pairs.sort_by_key(|a| std::cmp::Reverse(a.1));
    pairs.into_iter().collect()
}

impl ScanResult {
    pub fn is_waylith_save(&self) -> bool {
        version_tuple(&self.game_version) >= vec![1, 7, 0]
    }

    pub fn read_only_ok(&self) -> bool {
        self.sha256_before == self.sha256_after
    }

    pub fn world_pawns_total(&self) -> u64 {
        self.world_pawns_alive + self.world_pawns_dead
    }

    pub fn map_things(&self) -> u64 {
        self.maps.iter().map(|m| m.things).sum()
    }

    pub fn filth(&self) -> u64 {
        self.maps.iter().map(|m| m.filth).sum()
    }

    pub fn floor_items(&self) -> u64 {
        self.maps.iter().map(|m| m.items).sum()
    }

    pub fn corpses(&self) -> u64 {
        self.maps.iter().map(|m| m.corpses).sum()
    }

    pub fn to_json(&self) -> ScanJson {
        let mut unmapped_sorted: Vec<(&String, &[u64; 2])> = self.unmapped_blocks.iter().collect();
        unmapped_sorted.sort_by(|a, b| a.0.cmp(b.0));
        let unmapped_blocks = unmapped_sorted
            .into_iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    UnmappedJson {
                        count: v[0],
                        bytes: v[1],
                    },
                )
            })
            .collect();
        ScanJson {
            path: display_path(&self.path),
            file_size: self.file_size,
            xml_bytes: self.xml_bytes,
            compressed: self.compressed,
            sha256_before: self.sha256_before.clone(),
            sha256_after: self.sha256_after.clone(),
            read_only_ok: self.read_only_ok(),
            game_version: self.game_version.clone(),
            ticks_game: self.ticks_game.clone(),
            mods: self.mods.clone(),
            sections: self.sections.clone(),
            maps: self
                .maps
                .iter()
                .map(|m| MapJson {
                    index: m.index,
                    bytes: m.bytes(),
                    things: m.things,
                    filth: m.filth,
                    items: m.items,
                    pawns: m.pawns,
                    corpses: m.corpses,
                })
                .collect(),
            def_counts: sort_map_desc(&self.def_counts),
            def_bytes: sort_map_desc(&self.def_bytes),
            things_by_class: sort_map_desc(&self.things_by_class),
            thing_comps: sort_map_desc(&self.thing_comps),
            components_by_class: sort_map_desc(&self.components_by_class),
            component_bytes: sort_map_desc(&self.component_bytes),
            designations: sort_map_desc(&self.designations),
            unmapped_blocks,
            world_pawns: WorldPawnsJson {
                alive: self.world_pawns_alive,
                dead: self.world_pawns_dead,
                forced_kept: self.world_pawns_forced,
                by_faction: sort_map_desc(&self.world_pawns_by_faction),
                dead_by_faction: sort_map_desc(&self.dead_pawns_by_faction),
                apparel: self.world_pawn_apparel,
                apparel_by_faction: sort_map_desc(&self.world_pawn_apparel_by_faction),
                inventory_items: self.world_pawn_inventory_items,
                dead_pawn_apparel: self.dead_pawn_apparel,
                player_faction_id: self.player_faction_id.clone(),
                player_faction_def: self.player_faction_def.clone(),
            },
            parse_seconds: round_ties_even_digits(self.parse_seconds, 3),
        }
    }
}

pub fn sha256_of(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok(hex)
}

/// Counts total raw bytes yielded by the underlying stream (gunzipped XML bytes).
pub struct CountingReader<R> {
    inner: R,
    pub count: u64,
}

impl<R> CountingReader<R> {
    pub fn new(inner: R) -> Self {
        Self { inner, count: 0 }
    }
}

impl<R: Read> Read for CountingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.count += n as u64;
        Ok(n)
    }
}

/// Open a save file as a plain or multi-member gzip byte stream.
pub fn open_save_stream(path: &Path) -> Result<(Box<dyn Read>, bool)> {
    let mut probe = File::open(path)?;
    let mut magic = [0u8; 2];
    let n = probe.read(&mut magic)?;
    let has_gz_ext = path
        .file_name()
        .is_some_and(|name| name.to_string_lossy().ends_with(".gz"));
    let is_gz = has_gz_ext || (n == 2 && magic == GZIP_MAGIC);
    let file = File::open(path)?;
    if is_gz {
        Ok((
            Box::new(BufReader::with_capacity(CHUNK, MultiGzDecoder::new(file))),
            true,
        ))
    } else {
        Ok((Box::new(BufReader::with_capacity(CHUNK, file)), false))
    }
}

pub fn attr_value(e: &BytesStart<'_>, target: &[u8]) -> Option<String> {
    for attr in e.attributes().flatten() {
        if attr.key.as_ref() == target {
            if let Ok(val) = attr.unescape_value() {
                return Some(val.into_owned());
            }
            return Some(String::from_utf8_lossy(&attr.value).into_owned());
        }
    }
    None
}

enum Ctx {
    Map {
        depth: usize,
        map_idx: usize,
    },
    Thing {
        depth: usize,
        start: u64,
        nested: bool,
        def_name: Option<String>,
        class_name: Option<String>,
        item: bool,
    },
    Designation {
        depth: usize,
        def_name: Option<String>,
    },
    Component {
        depth: usize,
        start: u64,
        class_name: String,
    },
    Pawn {
        depth: usize,
        start: u64,
        def_name: Option<String>,
        faction: Option<String>,
        alive: bool,
        apparel: u64,
        inv_items: u64,
        in_apparel: u32,
        in_inventory: u32,
    },
    Faction {
        depth: usize,
        load_id: Option<String>,
        fdef: Option<String>,
    },
}

impl Ctx {
    fn depth(&self) -> usize {
        match self {
            Self::Map { depth, .. }
            | Self::Thing { depth, .. }
            | Self::Designation { depth, .. }
            | Self::Component { depth, .. }
            | Self::Pawn { depth, .. }
            | Self::Faction { depth, .. } => *depth,
        }
    }
}

enum CaptureTarget {
    GameVersion,
    TicksGame,
    PlayerFactionDef,
    ModId,
    ModSteamId,
    ModName,
    ThingDef,
    DesignationDef,
    PawnDef,
    PawnFaction,
    PawnApparel,
    PawnInventory,
    FactionLoadId,
    FactionDef,
}

struct Capture {
    tag: String,
    target: CaptureTarget,
    text: String,
}

impl Capture {
    fn push(&mut self, s: &str) {
        if self.text.len() + s.len() <= CAPTURE_CAP {
            self.text.push_str(s);
        }
    }
}

struct Scanner {
    names: Vec<String>,
    ctx: Vec<Ctx>,
    section_start: HashMap<String, u64>,
    maps_end: u64,
    map_starts: Vec<u64>,
    capture: Option<Capture>,
    steam_idx: usize,
    name_idx: usize,
    struct_spans: IndexMap<String, [u64; 2]>,
    struct_open: HashMap<usize, (String, u64)>,
    result: ScanResult,
}

impl Scanner {
    fn new(result: ScanResult) -> Self {
        Self {
            names: Vec::with_capacity(32),
            ctx: Vec::with_capacity(16),
            section_start: HashMap::new(),
            maps_end: 0,
            map_starts: Vec::new(),
            capture: None,
            steam_idx: 0,
            name_idx: 0,
            struct_spans: IndexMap::new(),
            struct_open: HashMap::new(),
            result,
        }
    }

    fn arm(&mut self, tag: &str, target: CaptureTarget) {
        self.capture = Some(Capture {
            tag: tag.to_string(),
            target,
            text: String::new(),
        });
    }

    fn flush_capture_to_sink(&mut self, tag: &str) {
        let should_finish = self.capture.as_ref().is_some_and(|c| c.tag == tag);
        if !should_finish {
            return;
        }
        let Some(cap) = self.capture.take() else {
            return;
        };
        let val = cap.text.trim();
        match cap.target {
            CaptureTarget::GameVersion => self.result.game_version = val.to_string(),
            CaptureTarget::TicksGame => self.result.ticks_game = val.to_string(),
            CaptureTarget::PlayerFactionDef => self.result.player_faction_def = val.to_string(),
            CaptureTarget::ModId => self.result.mods.push(ModEntry {
                package_id: val.to_string(),
                steam_id: String::new(),
                name: String::new(),
            }),
            CaptureTarget::ModSteamId => {
                let i = self.steam_idx;
                self.steam_idx += 1;
                if let Some(m) = self.result.mods.get_mut(i) {
                    m.steam_id = val.to_string();
                }
            }
            CaptureTarget::ModName => {
                let i = self.name_idx;
                self.name_idx += 1;
                if let Some(m) = self.result.mods.get_mut(i) {
                    m.name = val.to_string();
                }
            }
            CaptureTarget::ThingDef => {
                if let Some(Ctx::Thing { def_name, .. }) = self.ctx.last_mut() {
                    *def_name = Some(val.to_string());
                }
            }
            CaptureTarget::DesignationDef => {
                if let Some(Ctx::Designation { def_name, .. }) = self.ctx.last_mut() {
                    *def_name = Some(val.to_string());
                }
            }
            CaptureTarget::PawnDef => {
                if let Some(Ctx::Pawn { def_name, .. }) = self.ctx.last_mut() {
                    *def_name = Some(val.to_string());
                }
            }
            CaptureTarget::PawnFaction => {
                if let Some(Ctx::Pawn { faction, .. }) = self.ctx.last_mut() {
                    *faction = Some(val.to_string());
                }
            }
            CaptureTarget::PawnApparel => {
                if let Some(Ctx::Pawn { apparel, .. }) = self.ctx.last_mut() {
                    *apparel += 1;
                }
            }
            CaptureTarget::PawnInventory => {
                if let Some(Ctx::Pawn { inv_items, .. }) = self.ctx.last_mut() {
                    *inv_items += 1;
                }
            }
            CaptureTarget::FactionLoadId => {
                if let Some(Ctx::Faction { load_id, .. }) = self.ctx.last_mut() {
                    *load_id = Some(val.to_string());
                }
            }
            CaptureTarget::FactionDef => {
                if let Some(Ctx::Faction { fdef, .. }) = self.ctx.last_mut() {
                    *fdef = Some(val.to_string());
                }
            }
        }
    }

    fn on_start_inner(
        &mut self,
        name: String,
        elem: &BytesStart<'_>,
        start_idx: u64,
    ) -> Result<()> {
        self.names.push(name);
        let n = self.names.len();
        if n == 1 {
            if self.names[0] != "savegame" {
                return Err(AppError::user(format!(
                    "{} does not look like a RimWorld save (no <savegame> root element). Pass a .rws or .rws.gz file.",
                    display_path(&self.result.path)
                )));
            }
            return Ok(());
        }
        let tag = self.names[n - 1].clone();
        let parent = self.names[n - 2].clone();

        if n == 2 || (n == 3 && parent == "game") {
            self.struct_open.insert(n, (tag.clone(), start_idx));
        }
        let is_section = (n == 2 && (tag == "meta" || tag == "game"))
            || (n == 3 && parent == "game" && (tag == "world" || tag == "maps"));
        if is_section {
            self.section_start.insert(tag.clone(), start_idx);
        }

        if tag == "gameVersion" && parent == "meta" {
            self.arm(&tag, CaptureTarget::GameVersion);
        } else if tag == "li"
            && (parent == "modIds" || parent == "modSteamIds" || parent == "modNames")
        {
            match parent.as_str() {
                "modIds" => self.arm(&tag, CaptureTarget::ModId),
                "modSteamIds" => self.arm(&tag, CaptureTarget::ModSteamId),
                _ => self.arm(&tag, CaptureTarget::ModName),
            }
        } else if tag == "li" && parent == "pawnsForcefullyKeptAsWorldPawns" {
            self.result.world_pawns_forced += 1;
        } else if tag == "ticksGame" && parent == "tickManager" {
            self.arm(&tag, CaptureTarget::TicksGame);
        } else if tag == "factionDef" && parent == "playerFaction" {
            self.arm(&tag, CaptureTarget::PlayerFactionDef);
        } else if tag == "li" && parent == "maps" {
            self.map_starts.push(start_idx);
            let map_idx = self.result.maps.len();
            self.result.maps.push(MapInfo {
                index: map_idx,
                start: start_idx,
                ..Default::default()
            });
            self.ctx.push(Ctx::Map { depth: n, map_idx });
        } else if tag == "thing"
            && parent == "things"
            && matches!(self.ctx.last(), Some(Ctx::Map { .. }))
        {
            let class_name = attr_value(elem, b"Class");
            self.ctx.push(Ctx::Thing {
                depth: n,
                start: start_idx,
                nested: false,
                def_name: None,
                class_name,
                item: false,
            });
        } else if tag == "thing" && matches!(self.ctx.last(), Some(Ctx::Thing { .. })) {
            let class_name = attr_value(elem, b"Class");
            self.ctx.push(Ctx::Thing {
                depth: n,
                start: start_idx,
                nested: true,
                def_name: None,
                class_name,
                item: false,
            });
        } else if matches!(self.ctx.last(), Some(Ctx::Thing { .. })) {
            let (top_depth, top_nested) = match self.ctx.last() {
                Some(Ctx::Thing { depth, nested, .. }) => (*depth, *nested),
                _ => unreachable!(),
            };
            if tag == "def" && parent == "thing" && !top_nested && n == top_depth + 1 {
                self.arm(&tag, CaptureTarget::ThingDef);
            } else if tag == "stackCount" && n == top_depth + 1 {
                if let Some(Ctx::Thing { item, .. }) = self.ctx.last_mut() {
                    *item = true;
                }
            } else if tag == "li" && parent == "comps" {
                if let Some(cls) = attr_value(elem, b"Class") {
                    *self.result.thing_comps.entry(cls).or_insert(0) += 1;
                }
            }
        } else if tag == "li" && parent == "allDesignations" {
            self.ctx.push(Ctx::Designation {
                depth: n,
                def_name: None,
            });
        } else if tag == "li" && parent == "components" {
            if let Some(cls) = attr_value(elem, b"Class") {
                self.ctx.push(Ctx::Component {
                    depth: n,
                    start: start_idx,
                    class_name: cls,
                });
            }
        } else if matches!(self.ctx.last(), Some(Ctx::Designation { .. })) {
            let top_depth = self.ctx.last().map(Ctx::depth).unwrap_or(0);
            if tag == "def" && parent == "li" && n == top_depth + 1 {
                self.arm(&tag, CaptureTarget::DesignationDef);
            }
        } else if tag == "li" && (parent == "pawnsAlive" || parent == "pawnsDead") {
            self.ctx.push(Ctx::Pawn {
                depth: n,
                start: start_idx,
                def_name: None,
                faction: None,
                alive: parent == "pawnsAlive",
                apparel: 0,
                inv_items: 0,
                in_apparel: 0,
                in_inventory: 0,
            });
        } else if matches!(self.ctx.last(), Some(Ctx::Pawn { .. })) {
            let (top_depth, in_app, in_inv) = match self.ctx.last() {
                Some(Ctx::Pawn {
                    depth,
                    in_apparel,
                    in_inventory,
                    ..
                }) => (*depth, *in_apparel, *in_inventory),
                _ => unreachable!(),
            };
            if tag == "wornApparel" {
                if let Some(Ctx::Pawn { in_apparel, .. }) = self.ctx.last_mut() {
                    *in_apparel += 1;
                }
            } else if tag == "inventory" {
                if let Some(Ctx::Pawn { in_inventory, .. }) = self.ctx.last_mut() {
                    *in_inventory += 1;
                }
            } else if tag == "def" {
                if in_app > 0 {
                    self.arm(&tag, CaptureTarget::PawnApparel);
                } else if in_inv > 0 {
                    self.arm(&tag, CaptureTarget::PawnInventory);
                } else if parent == "li" && n == top_depth + 1 {
                    self.arm(&tag, CaptureTarget::PawnDef);
                }
            } else if tag == "faction" && parent == "li" && n == top_depth + 1 {
                self.arm(&tag, CaptureTarget::PawnFaction);
            } else if tag == "li" && parent == "comps" {
                if let Some(cls) = attr_value(elem, b"Class") {
                    *self.result.thing_comps.entry(cls).or_insert(0) += 1;
                }
            }
        } else if tag == "li" && parent == "allFactions" {
            self.ctx.push(Ctx::Faction {
                depth: n,
                load_id: None,
                fdef: None,
            });
        } else if matches!(self.ctx.last(), Some(Ctx::Faction { .. })) {
            let top_depth = self.ctx.last().map(Ctx::depth).unwrap_or(0);
            if tag == "loadID" && parent == "li" && n == top_depth + 1 {
                self.arm(&tag, CaptureTarget::FactionLoadId);
            } else if tag == "def" && parent == "li" && n == top_depth + 1 {
                self.arm(&tag, CaptureTarget::FactionDef);
            }
        }
        Ok(())
    }

    fn on_end_inner(&mut self, name: &str, end_idx: u64) {
        let depth = self.names.len();
        if let Some((open_name, start)) = self.struct_open.remove(&depth) {
            if open_name == name {
                let entry = self.struct_spans.entry(open_name).or_insert([0, 0]);
                entry[0] += 1;
                entry[1] += end_idx.saturating_sub(start);
            }
        }
        if name == "maps" && depth == 3 {
            self.maps_end = end_idx;
        }
        let pop_ctx = self.ctx.last().is_some_and(|c| c.depth() == depth);
        if pop_ctx {
            let entry = self.ctx.pop().expect("checked non-empty");
            match entry {
                Ctx::Thing {
                    start,
                    nested,
                    def_name,
                    class_name,
                    item,
                    ..
                } if !nested => {
                    let def_key = def_name.unwrap_or_else(|| "(no def)".to_string());
                    *self.result.def_counts.entry(def_key.clone()).or_insert(0) += 1;
                    *self.result.def_bytes.entry(def_key).or_insert(0) +=
                        end_idx.saturating_sub(start);
                    if let Some(cls) = &class_name {
                        *self.result.things_by_class.entry(cls.clone()).or_insert(0) += 1;
                    }
                    if let Some(mp) = self.result.maps.last_mut() {
                        mp.things += 1;
                        match class_name.as_deref() {
                            Some("Filth") => mp.filth += 1,
                            Some("Pawn") => mp.pawns += 1,
                            Some("Corpse") => mp.corpses += 1,
                            _ => {}
                        }
                        if item {
                            mp.items += 1;
                        }
                    }
                }
                Ctx::Pawn {
                    start,
                    def_name,
                    faction,
                    alive,
                    apparel,
                    inv_items,
                    ..
                } => {
                    let def_key = def_name.unwrap_or_else(|| "(no def)".to_string());
                    *self.result.def_counts.entry(def_key.clone()).or_insert(0) += 1;
                    *self.result.def_bytes.entry(def_key).or_insert(0) +=
                        end_idx.saturating_sub(start);
                    let fac_key = faction
                        .filter(|f| !f.is_empty())
                        .unwrap_or_else(|| "(none)".to_string());
                    if alive {
                        self.result.world_pawns_alive += 1;
                        *self
                            .result
                            .world_pawns_by_faction
                            .entry(fac_key.clone())
                            .or_insert(0) += 1;
                    } else {
                        self.result.world_pawns_dead += 1;
                        *self
                            .result
                            .dead_pawns_by_faction
                            .entry(fac_key.clone())
                            .or_insert(0) += 1;
                        self.result.dead_pawn_apparel += apparel;
                    }
                    self.result.world_pawn_apparel += apparel;
                    *self
                        .result
                        .world_pawn_apparel_by_faction
                        .entry(fac_key)
                        .or_insert(0) += apparel;
                    self.result.world_pawn_inventory_items += inv_items;
                }
                Ctx::Designation { def_name, .. } => {
                    if let Some(d) = def_name.filter(|d| !d.is_empty()) {
                        *self.result.designations.entry(d).or_insert(0) += 1;
                    }
                }
                Ctx::Component {
                    start, class_name, ..
                } => {
                    *self
                        .result
                        .components_by_class
                        .entry(class_name.clone())
                        .or_insert(0) += 1;
                    *self.result.component_bytes.entry(class_name).or_insert(0) +=
                        end_idx.saturating_sub(start);
                }
                Ctx::Faction { load_id, fdef, .. } => {
                    if let Some(lid) = load_id.filter(|l| !l.is_empty()) {
                        let faction_ref = format!("Faction_{lid}");
                        let fd = fdef.unwrap_or_default();
                        let is_player = !fd.is_empty()
                            && (fd == self.result.player_faction_def || fd.starts_with("Player"));
                        self.result.faction_defs.insert(faction_ref.clone(), fd);
                        if is_player {
                            self.result.player_faction_id = faction_ref;
                        }
                    }
                }
                Ctx::Map { map_idx, .. } => {
                    if let Some(mp) = self.result.maps.get_mut(map_idx) {
                        mp.end = end_idx;
                    }
                }
                Ctx::Thing { .. } => {}
            }
        } else if let Some(Ctx::Pawn {
            in_apparel,
            in_inventory,
            ..
        }) = self.ctx.last_mut()
        {
            if name == "wornApparel" {
                *in_apparel = in_apparel.saturating_sub(1);
            } else if name == "inventory" {
                *in_inventory = in_inventory.saturating_sub(1);
            }
        }
        self.flush_capture_to_sink(name);
        self.names.pop();
    }
}

/// Convert XML reader I/O or syntax errors into friendly `AppError::User` messages.
pub fn map_xml_error(path: &Path, err: quick_xml::Error) -> AppError {
    let p = display_path(path);
    match err {
        quick_xml::Error::Io(io_err) => AppError::user(format!(
            "{p} ends mid-stream ({io_err}); the save is truncated or corrupt. RimWorld autosaves rotate, try the previous one."
        )),
        other => AppError::user(format!(
            "{p} is not XML the scanner can read ({other}). If RimWorld can load this save, please open an issue."
        )),
    }
}

/// Streaming XML event consumer shared between the save scanner and pruner.
pub trait XmlSink {
    fn on_start(&mut self, name: String, elem: &BytesStart<'_>, start_idx: u64) -> Result<()>;
    fn on_text(&mut self, text: &str);
    fn on_end(&mut self, name: &str, end_idx: u64);
}

/// Stream a plain or gzipped `.rws` save through `quick-xml`, returning total XML bytes read.
pub fn feed_xml_pass<S: XmlSink>(path: &Path, sink: &mut S) -> Result<(u64, bool)> {
    let (mut stream, compressed) = open_save_stream(path)?;
    // quick-xml skips a leading UTF-8 BOM without advancing buffer_position(),
    // while expat counts those 3 bytes in every element offset.
    let mut head = [0u8; 3];
    let mut head_len = 0usize;
    while head_len < 3 {
        match stream.read(&mut head[head_len..]) {
            Ok(0) => break,
            Ok(n) => head_len += n,
            Err(io_err) => {
                return Err(map_xml_error(
                    path,
                    quick_xml::Error::Io(std::sync::Arc::new(io_err)),
                ))
            }
        }
    }
    let bom_offset = if head_len == 3 && head == [0xEF, 0xBB, 0xBF] {
        3u64
    } else {
        0u64
    };
    let chained = io::Cursor::new(head[..head_len].to_vec()).chain(stream);
    let counting = CountingReader::new(chained);
    let mut reader = Reader::from_reader(BufReader::with_capacity(CHUNK, counting));
    reader.config_mut().trim_text(false);
    let mut buf = Vec::with_capacity(4096);
    let mut depth = 0usize;
    let mut open_tags: Vec<String> = Vec::with_capacity(32);

    loop {
        let pos_before = reader.buffer_position() + bom_offset;
        buf.clear();
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                depth += 1;
                open_tags.push(name.clone());
                sink.on_start(name, &e, pos_before)?;
            }
            Ok(Event::Empty(e)) => {
                let pos_after = reader.buffer_position() + bom_offset;
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                sink.on_start(name.clone(), &e, pos_before)?;
                sink.on_end(&name, pos_after);
            }
            Ok(Event::End(e)) => {
                let pos_after = reader.buffer_position() + bom_offset;
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                open_tags.pop();
                depth = depth.saturating_sub(1);
                sink.on_end(&name, pos_after);
            }
            Ok(Event::Text(e)) => {
                if let Ok(unescaped) = e.unescape() {
                    sink.on_text(&unescaped);
                }
            }
            Ok(Event::CData(e)) => {
                let text = String::from_utf8_lossy(e.as_ref());
                sink.on_text(&text);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(err) => return Err(map_xml_error(path, err)),
        }
    }

    if depth > 0 {
        return Err(AppError::user(format!(
            "{} ends mid-element (unclosed <{}>); the save is truncated or corrupt. RimWorld autosaves rotate, try the previous one.",
            display_path(path),
            open_tags.last().map(String::as_str).unwrap_or("?")
        )));
    }
    let xml_bytes = reader.into_inner().into_inner().count;
    if xml_bytes == 0 {
        return Err(AppError::user(format!("{} is empty.", display_path(path))));
    }
    Ok((xml_bytes, compressed))
}

impl XmlSink for Scanner {
    fn on_start(&mut self, name: String, elem: &BytesStart<'_>, start_idx: u64) -> Result<()> {
        self.on_start_inner(name, elem, start_idx)
    }

    fn on_text(&mut self, text: &str) {
        if let Some(cap) = self.capture.as_mut() {
            cap.push(text);
        }
    }

    fn on_end(&mut self, name: &str, end_idx: u64) {
        self.on_end_inner(name, end_idx);
    }
}

/// Scan one RimWorld save file read-only, verifying SHA-256 before and after.
pub fn stream_scan(path: &Path) -> Result<ScanResult> {
    if !path.is_file() {
        return Err(AppError::user(format!(
            "{}: no such file.",
            display_path(path)
        )));
    }
    let sha_before = sha256_of(path)?;
    let file_size = fs::metadata(path)?.len();

    let result = ScanResult {
        path: path.to_path_buf(),
        file_size,
        xml_bytes: 0,
        compressed: false,
        sha256_before: sha_before,
        sha256_after: String::new(),
        ..Default::default()
    };
    let mut scanner = Scanner::new(result);
    let started = Instant::now();
    let (xml_bytes, compressed) = feed_xml_pass(path, &mut scanner)?;

    scanner.result.parse_seconds = started.elapsed().as_secs_f64();
    scanner.result.xml_bytes = xml_bytes;
    scanner.result.compressed = compressed;

    // Partition the file contiguously across observed section markers.
    let markers: Vec<(&str, u64)> = ["meta", "game", "world", "maps"]
        .into_iter()
        .filter_map(|name| scanner.section_start.get(name).map(|&at| (name, at)))
        .collect();
    let mut sections = IndexMap::new();
    if let Some(&(_, first_at)) = markers.first() {
        sections.insert("(xml header)".to_string(), first_at);
        let last_end = if scanner.maps_end > 0 {
            scanner.maps_end
        } else {
            xml_bytes
        };
        for (i, &(name, at)) in markers.iter().enumerate() {
            let end = if i + 1 < markers.len() {
                markers[i + 1].1
            } else {
                last_end
            };
            sections.insert(name.to_string(), end.saturating_sub(at));
        }
        if last_end < xml_bytes {
            sections.insert("(after sections)".to_string(), xml_bytes - last_end);
        }
    } else {
        sections.insert("(whole file)".to_string(), xml_bytes);
    }
    scanner.result.sections = sections;

    if scanner.result.is_waylith_save() {
        for (name, [count, byte_count]) in scanner.struct_spans {
            if !is_known_structural_name(&name) && byte_count > 0 {
                scanner
                    .result
                    .unmapped_blocks
                    .insert(name, [count, byte_count]);
            }
        }
    }

    let final_map_end = if scanner.maps_end > 0 {
        scanner.maps_end
    } else {
        xml_bytes
    };
    for (i, mp) in scanner.result.maps.iter_mut().enumerate() {
        let end = if i + 1 < scanner.map_starts.len() {
            scanner.map_starts[i + 1]
        } else {
            final_map_end
        };
        if end > mp.start {
            mp.end = end;
        }
    }

    scanner.result.sha256_after = sha256_of(path)?;
    Ok(scanner.result)
}
