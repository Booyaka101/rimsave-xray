//! Map `defName` values to the mod that owns them using the save's load order.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use indexmap::IndexMap;
use memchr::memmem;
use quick_xml::events::Event;
use quick_xml::Reader;

use crate::discover::{vanilla_pack_name, Game};
use crate::scan::ScanResult;

pub const VANILLA_LABEL: &str = "Vanilla";

#[derive(Debug, Clone)]
pub struct ModAttribution {
    pub package_id: String,
    pub name: String,
    pub steam_id: String,
    pub installed: bool,
    pub folder: Option<PathBuf>,
    pub def_count: u64,
    pub bytes: u64,
    pub thing_count: u64,
}

impl ModAttribution {
    pub fn label(&self) -> String {
        if !self.installed {
            let base = if self.name.is_empty() {
                &self.package_id
            } else {
                &self.name
            };
            return format!("{base} (unattributed: mod folder not found)");
        }
        if let Some(pack) = vanilla_pack_name(&self.package_id) {
            return format!("Vanilla ({pack})");
        }
        if self.name.is_empty() {
            self.package_id.clone()
        } else {
            self.name.clone()
        }
    }
}

fn decode_about_bytes(raw: &[u8]) -> Vec<u8> {
    if let Some(rest) = raw.strip_prefix(&[0xFF, 0xFE, 0x00, 0x00]) {
        return decode_utf32(rest, true);
    }
    if let Some(rest) = raw.strip_prefix(&[0x00, 0x00, 0xFE, 0xFF]) {
        return decode_utf32(rest, false);
    }
    if let Some(rest) = raw.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16(rest, true);
    }
    if let Some(rest) = raw.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16(rest, false);
    }
    if let Some(rest) = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return rest.to_vec();
    }
    raw.to_vec()
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> Vec<u8> {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| {
            if little_endian {
                u16::from_le_bytes([c[0], c[1]])
            } else {
                u16::from_be_bytes([c[0], c[1]])
            }
        })
        .collect();
    String::from_utf16_lossy(&units).into_bytes()
}

fn decode_utf32(bytes: &[u8], little_endian: bool) -> Vec<u8> {
    let mut out = String::new();
    for c in bytes.chunks_exact(4) {
        let code = if little_endian {
            u32::from_le_bytes([c[0], c[1], c[2], c[3]])
        } else {
            u32::from_be_bytes([c[0], c[1], c[2], c[3]])
        };
        out.push(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER));
    }
    out.into_bytes()
}

fn read_about(folder: &Path) -> (String, String) {
    let fallback_name = folder
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let path = folder.join("About").join("About.xml");
    let Ok(raw) = fs::read(&path) else {
        return (String::new(), fallback_name);
    };
    let utf8 = decode_about_bytes(&raw);
    let mut reader = Reader::from_reader(utf8.as_slice());
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut package_id = String::new();
    let mut name = String::new();
    let mut pid_depth: Option<usize> = None;
    let mut name_depth: Option<usize> = None;
    let mut depth = 0usize;
    let mut pid_buf = String::new();
    let mut name_buf = String::new();

    loop {
        buf.clear();
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                depth += 1;
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_ascii_lowercase();
                if tag == "packageid" && package_id.is_empty() && pid_depth.is_none() {
                    pid_depth = Some(depth);
                } else if tag == "name" && name.is_empty() && name_depth.is_none() {
                    name_depth = Some(depth);
                }
            }
            Ok(Event::Text(e)) => {
                if let Ok(t) = e.unescape() {
                    if pid_depth.is_some() {
                        pid_buf.push_str(&t);
                    }
                    if name_depth.is_some() {
                        name_buf.push_str(&t);
                    }
                }
            }
            Ok(Event::End(_)) => {
                if pid_depth == Some(depth) {
                    package_id = pid_buf.trim().to_ascii_lowercase();
                    pid_depth = None;
                }
                if name_depth == Some(depth) {
                    name = name_buf.trim().to_string();
                    name_depth = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Err(_) => return (String::new(), fallback_name),
            Ok(_) => {}
        }
    }
    (package_id, name)
}

fn subfolders(path: Option<&Path>) -> Vec<PathBuf> {
    let Some(dir) = path.filter(|p| p.is_dir()) else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect()
}

/// `packageId` (lowercase) -> mod folder across `Data/`, `Mods/`, and Workshop dir.
pub fn scan_installed_mods(game: &Game) -> HashMap<String, PathBuf> {
    let mut index = HashMap::new();
    for folder in subfolders(Some(&game.data_dir())) {
        let (pid, _) = read_about(&folder);
        if !pid.is_empty() {
            index.entry(pid).or_insert(folder);
        }
    }
    for folder in subfolders(Some(&game.mods_dir())) {
        let (pid, _) = read_about(&folder);
        if !pid.is_empty() {
            index.entry(pid).or_insert(folder);
        }
    }
    if let Some(ws) = game.workshop_dir() {
        for folder in subfolders(Some(&ws)) {
            let (pid, _) = read_about(&folder);
            if !pid.is_empty() {
                index.entry(pid).or_insert(folder);
            }
        }
    }
    index
}

fn collect_xml_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_xml_files(&p, out);
        } else if p.is_file() {
            let is_xml = p
                .file_name()
                .is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().ends_with(".xml"));
            if is_xml {
                out.push(p);
            }
        }
    }
}

fn iter_def_files(folder: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for sub in ["Defs", "Patches"] {
        let base = folder.join(sub);
        if base.is_dir() {
            collect_xml_files(&base, &mut files);
        }
    }
    files
}

fn def_names_in_file(path: &Path) -> Vec<String> {
    const OPEN: &[u8] = b"<defName>";
    const CLOSE: &[u8] = b"</defName>";
    let Ok(raw) = fs::read(path) else {
        return Vec::new();
    };
    let finder = memmem::Finder::new(OPEN);
    let mut names = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = finder.find(&raw[pos..]) {
        let inner_start = pos + rel + OPEN.len();
        let tail = &raw[inner_start..];
        let Some(lt) = memchr::memchr(b'<', tail) else {
            break;
        };
        if tail[lt..].starts_with(CLOSE) && lt > 0 {
            let s = String::from_utf8_lossy(&tail[..lt]);
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                names.push(trimmed.to_string());
            }
            pos = inner_start + lt + CLOSE.len();
        } else {
            pos = inner_start + lt;
        }
    }
    names
}

fn scan_defs_parallel(folder: &Path) -> Vec<Vec<String>> {
    let files = iter_def_files(folder);
    if files.len() < 8 {
        return files.iter().map(|f| def_names_in_file(f)).collect();
    }
    let workers = 8usize.min(files.len());
    let chunk_size = files.len().div_ceil(workers);
    let mut out = Vec::with_capacity(files.len());
    std::thread::scope(|s| {
        let handles: Vec<_> = files
            .chunks(chunk_size)
            .map(|slice| {
                s.spawn(move || {
                    slice
                        .iter()
                        .map(|f| def_names_in_file(f))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for h in handles {
            if let Ok(part) = h.join() {
                out.extend(part);
            }
        }
    });
    out
}

fn folder_by_steam_id(game: Option<&Game>, steam_id: &str) -> Option<PathBuf> {
    let g = game?;
    if steam_id.is_empty() || steam_id == "0" {
        return None;
    }
    let mods_dir = g.mods_dir();
    let ws = g.workshop_dir();
    for base in [Some(mods_dir.as_path()), ws.as_deref()]
        .into_iter()
        .flatten()
    {
        let folder = base.join(steam_id);
        if folder.join("About").is_dir() || folder.join("Defs").is_dir() {
            return Some(folder);
        }
    }
    None
}

#[derive(Debug, Default)]
pub struct Attribution {
    pub mods: Vec<ModAttribution>,
    pub by_def: IndexMap<String, usize>, // defName -> index into `mods`
    pub unattributed_bytes: u64,
    pub unattributed_defs: u64,
    pub scan_seconds: f64,
    pub warnings: Vec<String>,
}

/// Attribute every def measured by `result` to the last mod in load order that defines it.
pub fn attribute(result: &ScanResult, game: Option<&Game>) -> Attribution {
    let started = Instant::now();
    let mut attribution = Attribution::default();
    let installed = game.map(scan_installed_mods).unwrap_or_default();

    let mut seen_pids = HashSet::new();
    let mut load_order = Vec::new();
    let mut pid_to_idx: HashMap<String, usize> = HashMap::new();

    for entry in &result.mods {
        let pid = entry.package_id.to_ascii_lowercase();
        if seen_pids.insert(pid.clone()) {
            load_order.push(pid.clone());
            let folder = installed
                .get(&pid)
                .cloned()
                .or_else(|| folder_by_steam_id(game, &entry.steam_id));
            let idx = attribution.mods.len();
            attribution.mods.push(ModAttribution {
                package_id: pid.clone(),
                name: entry.name.clone(),
                steam_id: entry.steam_id.clone(),
                installed: folder.is_some(),
                folder,
                def_count: 0,
                bytes: 0,
                thing_count: 0,
            });
            pid_to_idx.insert(pid, idx);
        }
    }

    let mut owner: HashMap<String, String> = HashMap::new();
    for pid in &load_order {
        let Some(&idx) = pid_to_idx.get(pid) else {
            continue;
        };
        let Some(folder) = attribution.mods[idx].folder.clone() else {
            continue;
        };
        for names in scan_defs_parallel(&folder) {
            for def_name in names {
                owner.insert(def_name, pid.clone());
            }
        }
    }

    for (def_name, &byte_count) in &result.def_bytes {
        let found_pid = owner.get(def_name).or_else(|| {
            def_name
                .strip_prefix("Corpse_")
                .and_then(|bare| owner.get(bare))
        });
        let Some(pid) = found_pid else {
            attribution.unattributed_bytes += byte_count;
            attribution.unattributed_defs += 1;
            continue;
        };
        let Some(&idx) = pid_to_idx.get(pid) else {
            attribution.unattributed_bytes += byte_count;
            attribution.unattributed_defs += 1;
            continue;
        };
        let mod_att = &mut attribution.mods[idx];
        mod_att.bytes += byte_count;
        mod_att.thing_count += result.def_counts.get(def_name).copied().unwrap_or(0);
        attribution.by_def.insert(def_name.clone(), idx);
    }

    attribution.scan_seconds = started.elapsed().as_secs_f64();
    attribution
}
