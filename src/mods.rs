//! Map `defName` values to the mod that owns them using the save's load order.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use indexmap::IndexMap;
use memchr::memmem;
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Decoder, Reader};

use crate::discover::{vanilla_pack_name, Game};
use crate::fmt::is_ascii_digits;
use crate::scan::{version_tuple, ScanResult};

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

fn normalize_package_id(package_id: &str) -> String {
    let lower = package_id.trim().to_ascii_lowercase();
    lower.strip_suffix("_steam").unwrap_or(&lower).to_string()
}

fn parse_id_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(normalize_package_id)
        .collect()
}

fn parse_exact_major_minor(raw: &str) -> Option<(u32, u32)> {
    let mut parts = raw.split('.');
    let major_s = parts.next()?;
    let minor_s = parts.next()?;
    if parts.next().is_some() || !is_ascii_digits(major_s) || !is_ascii_digits(minor_s) {
        return None;
    }
    Some((major_s.parse().ok()?, minor_s.parse().ok()?))
}

fn parse_short_version(raw: &str) -> Option<(u32, u32)> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let tuple = version_tuple(stripped);
    if tuple.len() >= 2 {
        Some((tuple[0], tuple[1]))
    } else {
        None
    }
}

fn find_child_ci(parent: &Path, name: &str) -> Option<PathBuf> {
    let direct = parent.join(name);
    if direct.exists() {
        return Some(direct);
    }
    if !parent.is_dir() {
        return None;
    }
    let lowered = name.to_ascii_lowercase();
    let entries = fs::read_dir(parent).ok()?;
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().to_ascii_lowercase() == lowered {
            return Some(entry.path());
        }
    }
    None
}

fn resolve_relative_ci(root: &Path, raw_rel: &str) -> Option<PathBuf> {
    let trimmed = raw_rel.trim();
    if matches!(trimmed, "" | "/" | "\\" | ".") {
        return root.is_dir().then(|| root.to_path_buf());
    }
    let norm = trimmed.replace('\\', "/");
    // Reject rooted paths (/etc/passwd, //server/share) so XML cannot escape the mod folder.
    if norm.starts_with('/') {
        return None;
    }
    let mut cur = root.to_path_buf();
    let mut first_segment = true;
    for seg in norm.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return None;
        }
        if first_segment
            && seg.len() >= 2
            && seg.as_bytes()[0].is_ascii_alphabetic()
            && seg.as_bytes()[1] == b':'
        {
            return None;
        }
        first_segment = false;
        cur = find_child_ci(&cur, seg)?;
    }
    cur.is_dir().then_some(cur)
}

#[derive(Debug, Default, PartialEq, Eq)]
struct LoadFolder {
    folder: String,
    if_mod_active: Vec<String>,
    if_mod_not_active: Vec<String>,
    if_mod_active_all: Vec<String>,
    if_mod_not_active_all: Vec<String>,
}

impl LoadFolder {
    fn should_load(&self, active: &HashSet<String>) -> bool {
        (self.if_mod_active.is_empty() || self.if_mod_active.iter().any(|pid| active.contains(pid)))
            && (self.if_mod_not_active.is_empty()
                || !self
                    .if_mod_not_active
                    .iter()
                    .any(|pid| active.contains(pid)))
            && (self.if_mod_active_all.is_empty()
                || self
                    .if_mod_active_all
                    .iter()
                    .all(|pid| active.contains(pid)))
            && (self.if_mod_not_active_all.is_empty()
                || !self
                    .if_mod_not_active_all
                    .iter()
                    .all(|pid| active.contains(pid)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoadFolderKey {
    Version((u32, u32)),
    Default,
}

fn parse_load_folder_key(tag: &str) -> Option<LoadFolderKey> {
    if tag.eq_ignore_ascii_case("default") {
        return Some(LoadFolderKey::Default);
    }
    let rest = tag.strip_prefix('v').or_else(|| tag.strip_prefix('V'))?;
    parse_exact_major_minor(rest).map(LoadFolderKey::Version)
}

#[derive(Debug, Default)]
struct LoadFoldersSpec {
    by_version: BTreeMap<(u32, u32), Vec<LoadFolder>>,
    default: Option<Vec<LoadFolder>>,
}

impl LoadFoldersSpec {
    fn ensure_slot(&mut self, key: LoadFolderKey) -> &mut Vec<LoadFolder> {
        match key {
            LoadFolderKey::Version(v) => self.by_version.entry(v).or_default(),
            LoadFolderKey::Default => self.default.get_or_insert_with(Vec::new),
        }
    }

    fn select_for(&self, target: Option<(u32, u32)>) -> Option<&[LoadFolder]> {
        if let Some(ver) = target {
            if let Some(exact) = self.by_version.get(&ver) {
                return Some(exact.as_slice());
            }
            if let Some((_, best)) = self.by_version.range(..=ver).next_back() {
                return Some(best.as_slice());
            }
        }
        self.default.as_deref()
    }
}

fn parse_load_folder_entry(e: &BytesStart<'_>, decoder: Decoder) -> Result<LoadFolder, String> {
    let mut entry = LoadFolder::default();
    for attr_res in e.attributes() {
        let attr = attr_res.map_err(|err| err.to_string())?;
        let key = String::from_utf8_lossy(attr.key.as_ref()).to_ascii_lowercase();
        let val = attr
            .decode_and_unescape_value(decoder)
            .map_err(|err| err.to_string())?;
        match key.as_str() {
            "ifmodactive" => entry.if_mod_active = parse_id_list(&val),
            "ifmodnotactive" => entry.if_mod_not_active = parse_id_list(&val),
            "ifmodactiveall" => entry.if_mod_active_all = parse_id_list(&val),
            "ifmodnotactiveall" => entry.if_mod_not_active_all = parse_id_list(&val),
            _ => {}
        }
    }
    Ok(entry)
}

fn parse_load_folders_xml(path: &Path) -> Result<LoadFoldersSpec, String> {
    let raw = fs::read(path).map_err(|e| e.to_string())?;
    let utf8 = decode_about_bytes(&raw);
    let mut reader = Reader::from_reader(utf8.as_slice());
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut spec = LoadFoldersSpec::default();
    let mut seen_root = false;
    let mut depth = 0usize;
    let mut current_key: Option<LoadFolderKey> = None;
    let mut pending_li: Option<LoadFolder> = None;
    let mut li_text = String::new();

    loop {
        buf.clear();
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                depth += 1;
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_ascii_lowercase();
                if depth == 1 {
                    if tag != "loadfolders" {
                        return Err(format!("unexpected root element <{tag}>"));
                    }
                    seen_root = true;
                } else if depth == 2 {
                    current_key = parse_load_folder_key(&tag);
                    if let Some(key) = current_key {
                        spec.ensure_slot(key);
                    }
                } else if depth == 3 && tag == "li" && current_key.is_some() {
                    pending_li = Some(parse_load_folder_entry(&e, reader.decoder())?);
                    li_text.clear();
                }
            }
            Ok(Event::Empty(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_ascii_lowercase();
                if depth == 0 {
                    if tag != "loadfolders" {
                        return Err(format!("unexpected root element <{tag}>"));
                    }
                    seen_root = true;
                } else if depth == 1 {
                    if let Some(key) = parse_load_folder_key(&tag) {
                        spec.ensure_slot(key);
                    }
                } else if depth == 2 && tag == "li" {
                    if let Some(key) = current_key {
                        let entry = parse_load_folder_entry(&e, reader.decoder())?;
                        spec.ensure_slot(key).push(entry);
                    }
                }
            }
            Ok(Event::Text(e)) => {
                if depth == 3 && pending_li.is_some() {
                    let text = e.unescape().map_err(|err| err.to_string())?;
                    li_text.push_str(&text);
                }
            }
            Ok(Event::CData(e)) => {
                if depth == 3 && pending_li.is_some() {
                    li_text.push_str(&String::from_utf8_lossy(&e));
                }
            }
            Ok(Event::End(_)) => {
                if depth == 3 {
                    if let (Some(key), Some(mut entry)) = (current_key, pending_li.take()) {
                        entry.folder = li_text.trim().to_string();
                        spec.ensure_slot(key).push(entry);
                    }
                } else if depth == 2 {
                    current_key = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(err.to_string()),
            Ok(_) => {}
        }
    }

    if !seen_root {
        return Err("empty LoadFolders.xml".to_string());
    }
    if depth != 0 {
        return Err("unclosed element before EOF".to_string());
    }
    Ok(spec)
}

fn push_unique_dir(out: &mut Vec<PathBuf>, seen: &mut HashSet<PathBuf>, dir: PathBuf) {
    let key = fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
    if seen.insert(key) {
        out.push(dir);
    }
}

fn default_content_folders(folder: &Path, short_version: Option<(u32, u32)>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if folder.is_dir() {
        push_unique_dir(&mut out, &mut seen, folder.to_path_buf());
    }
    if let Some(common) = find_child_ci(folder, "Common").filter(|p| p.is_dir()) {
        push_unique_dir(&mut out, &mut seen, common);
    }
    if let Some((maj, min)) = short_version {
        let ver_name = format!("{maj}.{min}");
        if let Some(ver_dir) = find_child_ci(folder, &ver_name).filter(|p| p.is_dir()) {
            push_unique_dir(&mut out, &mut seen, ver_dir);
        }
    }
    out
}

fn resolve_content_folders(
    folder: &Path,
    active_ids: &HashSet<String>,
    short_version: Option<(u32, u32)>,
    warnings: &mut Vec<String>,
) -> Vec<PathBuf> {
    if let Some(lf_path) = find_child_ci(folder, "LoadFolders.xml").filter(|p| p.is_file()) {
        match parse_load_folders_xml(&lf_path) {
            Ok(spec) => {
                // Only fall back when no matching version/<default> block exists;
                // an explicit block whose entries all evaluate false loads nothing.
                if let Some(entries) = spec.select_for(short_version) {
                    let mut out = Vec::new();
                    let mut seen = HashSet::new();
                    for entry in entries {
                        if !entry.should_load(active_ids) {
                            continue;
                        }
                        if let Some(resolved) = resolve_relative_ci(folder, &entry.folder) {
                            push_unique_dir(&mut out, &mut seen, resolved);
                        }
                    }
                    return out;
                }
            }
            Err(err) => {
                warnings.push(format!(
                    "ignoring malformed LoadFolders.xml at {}: {err}; falling back to default folders.",
                    lf_path.display()
                ));
            }
        }
    }
    default_content_folders(folder, short_version)
}

fn collect_xml_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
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

fn iter_def_files(
    folder: &Path,
    active_ids: &HashSet<String>,
    short_version: Option<(u32, u32)>,
    warnings: &mut Vec<String>,
) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for content_dir in resolve_content_folders(folder, active_ids, short_version, warnings) {
        for sub in ["Defs", "Patches"] {
            if let Some(base) = find_child_ci(&content_dir, sub).filter(|p| p.is_dir()) {
                collect_xml_files(&base, &mut files);
            }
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

fn scan_defs_parallel(
    folder: &Path,
    active_ids: &HashSet<String>,
    short_version: Option<(u32, u32)>,
    warnings: &mut Vec<String>,
) -> Vec<Vec<String>> {
    let files = iter_def_files(folder, active_ids, short_version, warnings);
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

fn looks_like_mod_folder(folder: &Path) -> bool {
    if !folder.is_dir() {
        return false;
    }
    if ["About", "Defs", "Common"]
        .iter()
        .any(|sub| find_child_ci(folder, sub).is_some_and(|p| p.is_dir()))
    {
        return true;
    }
    if find_child_ci(folder, "LoadFolders.xml").is_some_and(|p| p.is_file()) {
        return true;
    }
    let Ok(entries) = fs::read_dir(folder) else {
        return false;
    };
    entries.flatten().any(|e| {
        let p = e.path();
        p.is_dir()
            && p.file_name()
                .and_then(|n| n.to_str())
                .and_then(parse_exact_major_minor)
                .is_some()
    })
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
        if looks_like_mod_folder(&folder) {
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

    let short_version = parse_short_version(&result.game_version)
        .or_else(|| game.and_then(|g| parse_short_version(&g.version)));
    let active_ids: HashSet<String> = load_order
        .iter()
        .map(|pid| normalize_package_id(pid))
        .collect();

    let mut owner: HashMap<String, String> = HashMap::new();
    for pid in &load_order {
        let Some(&idx) = pid_to_idx.get(pid) else {
            continue;
        };
        let Some(folder) = attribution.mods[idx].folder.clone() else {
            continue;
        };
        for names in scan_defs_parallel(
            &folder,
            &active_ids,
            short_version,
            &mut attribution.warnings,
        ) {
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
        mod_att.def_count += 1;
        mod_att.bytes += byte_count;
        mod_att.thing_count += result.def_counts.get(def_name).copied().unwrap_or(0);
        attribution.by_def.insert(def_name.clone(), idx);
    }

    attribution.scan_seconds = started.elapsed().as_secs_f64();
    attribution
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TestDir(PathBuf);
    static SEQ: AtomicU64 = AtomicU64::new(0);

    impl TestDir {
        fn new(label: &str) -> Self {
            let p = std::env::temp_dir().join(format!(
                "rimsavexray-mods-unit-{label}-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn active(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| normalize_package_id(s)).collect()
    }

    #[test]
    fn short_version_and_load_folder_key_parsing() {
        assert_eq!(parse_short_version("1.6.4871 rev590"), Some((1, 6)));
        assert_eq!(parse_short_version("1.7.4976 rev1043"), Some((1, 7)));
        assert_eq!(parse_short_version("v1.5"), Some((1, 5)));
        assert_eq!(parse_short_version("unknown"), None);
        assert_eq!(parse_short_version(""), None);
        assert_eq!(
            parse_load_folder_key("v1.6"),
            Some(LoadFolderKey::Version((1, 6)))
        );
        assert_eq!(
            parse_load_folder_key("V1.7"),
            Some(LoadFolderKey::Version((1, 7)))
        );
        assert_eq!(
            parse_load_folder_key("default"),
            Some(LoadFolderKey::Default)
        );
        assert_eq!(parse_load_folder_key("v1.6extra"), None);
        assert_eq!(parse_load_folder_key("v1.6.1"), None);
        assert_eq!(parse_load_folder_key("notes"), None);
    }

    #[test]
    fn load_folders_conditionals_steam_suffix_and_traversal() {
        let td = TestDir::new("cond");
        let root = &td.0;
        for rel in [
            "1.6",
            "1.6/Biotech",
            "1.6/NoCe",
            "1.6/All",
            "1.6/NotAll",
            "1.6/WinSlash",
            "Common",
        ] {
            fs::create_dir_all(root.join(rel)).unwrap();
        }
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<loadFolders>
  <v1.6>
    <li>/</li>
    <li>.</li>
    <li>1.6</li>
    <li IfModActive="ludeon.rimworld.biotech_steam, other.mod">1.6/Biotech</li>
    <li IfModNotActive="ce.team.ce">1.6/NoCe</li>
    <li IfModActiveAll="mod.a, mod.b_steam">1.6/All</li>
    <li IfModNotActiveAll="mod.a, mod.c">1.6/NotAll</li>
    <li>1.6\WinSlash\</li>
    <li>../escape</li>
    <li>/abs/path</li>
    <li>C:\Windows\System32</li>
    <li>missing/dir</li>
  </v1.6>
</loadFolders>"#;
        fs::write(root.join("loadfolders.xml"), xml).unwrap();

        let mut warnings = Vec::new();
        let got = resolve_content_folders(
            root,
            &active(&["ludeon.rimworld.biotech", "mod.a_steam", "mod.b"]),
            Some((1, 6)),
            &mut warnings,
        );
        assert!(warnings.is_empty());
        assert_eq!(
            got,
            vec![
                root.clone(),
                root.join("1.6"),
                root.join("1.6").join("Biotech"),
                root.join("1.6").join("NoCe"),
                root.join("1.6").join("All"),
                root.join("1.6").join("NotAll"),
                root.join("1.6").join("WinSlash"),
            ]
        );

        // When mod.c is also active, IfModNotActiveAll excludes NotAll.
        // When ce.team.ce is active, IfModNotActive excludes NoCe.
        let got2 = resolve_content_folders(
            root,
            &active(&["ce.team.ce", "mod.a", "mod.c"]),
            Some((1, 6)),
            &mut warnings,
        );
        assert_eq!(
            got2,
            vec![
                root.clone(),
                root.join("1.6"),
                root.join("1.6").join("WinSlash"),
            ]
        );
    }

    #[test]
    fn load_folders_version_fallback_default_and_all_false_no_fallback() {
        let td = TestDir::new("fallback");
        let root = &td.0;
        for rel in ["Common", "1.4", "1.5", "1.6", "1.7", "DefDir"] {
            fs::create_dir_all(root.join(rel)).unwrap();
        }
        let xml = r#"<loadFolders>
  <v1.5><li>1.5</li></v1.5>
  <v1.6><li IfModActive="never.active">1.6</li></v1.6>
  <default><li>DefDir</li></default>
</loadFolders>"#;
        fs::write(root.join("LoadFolders.xml"), xml).unwrap();
        let mut warnings = Vec::new();

        // 1.7 has no exact block -> picks highest <= version (v1.6), whose entry is false -> empty, NO fallback!
        assert!(
            resolve_content_folders(root, &active(&[]), Some((1, 7)), &mut warnings).is_empty()
        );
        // 1.6 matches exactly, all conditional entries false -> empty, NO fallback!
        assert!(
            resolve_content_folders(root, &active(&[]), Some((1, 6)), &mut warnings).is_empty()
        );
        // 1.4 has no <= version block -> uses <default>.
        assert_eq!(
            resolve_content_folders(root, &active(&[]), Some((1, 4)), &mut warnings),
            vec![root.join("DefDir")]
        );
        // 1.5 matches <v1.5>.
        assert_eq!(
            resolve_content_folders(root, &active(&[]), Some((1, 5)), &mut warnings),
            vec![root.join("1.5")]
        );
        assert!(warnings.is_empty());

        // Without <default> or matching <= version, falls back to [root, Common, 1.4].
        fs::write(
            root.join("LoadFolders.xml"),
            "<loadFolders><v1.6><li>1.6</li></v1.6></loadFolders>",
        )
        .unwrap();
        assert_eq!(
            resolve_content_folders(root, &active(&[]), Some((1, 4)), &mut warnings),
            vec![root.clone(), root.join("Common"), root.join("1.4")]
        );
        assert!(warnings.is_empty());
    }

    #[test]
    fn load_folders_utf16_bom_and_malformed_warning_fallback() {
        let td = TestDir::new("bom");
        let root = &td.0;
        for rel in ["Common", "1.6"] {
            fs::create_dir_all(root.join(rel)).unwrap();
        }
        let text = "<loadFolders><v1.6><li>1.6</li></v1.6></loadFolders>";
        let mut bytes = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        fs::write(root.join("LoadFolders.xml"), bytes).unwrap();
        let mut warnings = Vec::new();
        assert_eq!(
            resolve_content_folders(root, &active(&[]), Some((1, 6)), &mut warnings),
            vec![root.join("1.6")]
        );
        assert!(warnings.is_empty());

        // Malformed XML warns and falls back to [root, Common, 1.6].
        fs::write(
            root.join("LoadFolders.xml"),
            "<loadFolders><v1.6><li>1.6</loadFolders>",
        )
        .unwrap();
        let got = resolve_content_folders(root, &active(&[]), Some((1, 6)), &mut warnings);
        assert_eq!(
            got,
            vec![root.clone(), root.join("Common"), root.join("1.6")]
        );
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("malformed LoadFolders.xml"));
    }

    #[test]
    fn looks_like_mod_folder_accepts_modern_layouts() {
        let td = TestDir::new("layout");
        let only_common = td.0.join("c");
        let only_lf = td.0.join("lf");
        let only_ver = td.0.join("v");
        let empty = td.0.join("e");
        fs::create_dir_all(only_common.join("Common")).unwrap();
        fs::create_dir_all(&only_lf).unwrap();
        fs::write(only_lf.join("LoadFolders.xml"), "<loadFolders />").unwrap();
        fs::create_dir_all(only_ver.join("1.6")).unwrap();
        fs::create_dir_all(&empty).unwrap();

        assert!(looks_like_mod_folder(&only_common));
        assert!(looks_like_mod_folder(&only_lf));
        assert!(looks_like_mod_folder(&only_ver));
        assert!(!looks_like_mod_folder(&empty));
    }
}
