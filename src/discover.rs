//! Locate the RimWorld install, the player's Saves folder, and save files.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::errors::{AppError, Result};
use crate::fmt::{display_path, expand_user, home_dir, py_repr_str, resolve_clean};

pub const APP_ID: &str = "294100";
// 1.6 and older ship RimWorldWin64.exe (Unity); 1.7 on Waylith ships RimWorld.exe.
pub const EXE_NAMES: &[&str] = &["RimWorld.exe", "RimWorldWin64.exe"];

pub const VANILLA_PACKAGE_IDS: &[(&str, &str)] = &[
    ("ludeon.rimworld", "Core"),
    ("ludeon.rimworld.royalty", "Royalty"),
    ("ludeon.rimworld.ideology", "Ideology"),
    ("ludeon.rimworld.biotech", "Biotech"),
    ("ludeon.rimworld.odyssey", "Odyssey"),
    ("ludeon.rimworld.anomaly", "Anomaly"),
];

pub fn vanilla_pack_name(package_id: &str) -> Option<&'static str> {
    VANILLA_PACKAGE_IDS
        .iter()
        .find(|(id, _)| *id == package_id)
        .map(|(_, name)| *name)
}

#[derive(Debug, Clone)]
pub struct Game {
    pub root: PathBuf,
    pub version: String,
}

impl Game {
    pub fn mods_dir(&self) -> PathBuf {
        self.root.join("Mods")
    }

    pub fn data_dir(&self) -> PathBuf {
        self.root.join("Data")
    }

    /// `<library>/steamapps/workshop/content/294100`, when inside a Steam library.
    pub fn workshop_dir(&self) -> Option<PathBuf> {
        let parent = self.root.parent()?;
        let grandparent = parent.parent()?;
        let parent_name = parent.file_name()?.to_string_lossy().to_ascii_lowercase();
        let gp_name = grandparent
            .file_name()?
            .to_string_lossy()
            .to_ascii_lowercase();
        if parent_name == "common" && gp_name == "steamapps" {
            Some(grandparent.join("workshop").join("content").join(APP_ID))
        } else {
            None
        }
    }
}

#[derive(Debug, Default)]
pub enum VdfValue {
    #[default]
    Empty,
    Str(String),
    Map(HashMap<String, VdfValue>),
}

impl VdfValue {
    pub fn as_map(&self) -> Option<&HashMap<String, VdfValue>> {
        match self {
            Self::Map(m) => Some(m),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

/// Parse Valve's KeyValues VDF format: quoted keys, quoted values, or nested `{ }` blocks.
pub fn parse_vdf(text: &str) -> HashMap<String, VdfValue> {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut stack: Vec<(Option<String>, HashMap<String, VdfValue>)> = vec![(None, HashMap::new())];
    let mut pending_key: Option<String> = None;

    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i += 1;
                let start = i;
                while i < bytes.len() && bytes[i] != b'"' {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                let raw = std::str::from_utf8(&bytes[start..i]).unwrap_or("");
                if i < bytes.len() && bytes[i] == b'"' {
                    i += 1;
                }
                if let Some(k) = pending_key.take() {
                    if let Some((_, top)) = stack.last_mut() {
                        top.insert(k, VdfValue::Str(raw.replace("\\\\", "\\")));
                    }
                } else {
                    pending_key = Some(raw.to_string());
                }
            }
            b'{' => {
                i += 1;
                let k = pending_key.take().unwrap_or_default();
                stack.push((Some(k), HashMap::new()));
            }
            b'}' => {
                i += 1;
                if stack.len() > 1 {
                    if let Some((Some(k), child)) = stack.pop() {
                        if let Some((_, parent)) = stack.last_mut() {
                            parent.insert(k, VdfValue::Map(child));
                        }
                    }
                }
                pending_key = None;
            }
            _ => {
                i += 1;
            }
        }
    }

    while stack.len() > 1 {
        if let Some((Some(k), child)) = stack.pop() {
            if let Some((_, parent)) = stack.last_mut() {
                parent.insert(k, VdfValue::Map(child));
            }
        }
    }
    stack.pop().map(|(_, m)| m).unwrap_or_default()
}

pub fn steam_root() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        use winreg::RegKey;
        for (hive, sub) in [
            (HKEY_CURRENT_USER, r"Software\Valve\Steam"),
            (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Valve\Steam"),
        ] {
            let root = RegKey::predef(hive);
            if let Ok(key) = root.open_subkey(sub) {
                for name in ["SteamPath", "InstallPath"] {
                    if let Ok(val) = key.get_value::<String, _>(name) {
                        let p = PathBuf::from(&val);
                        if !val.is_empty() && p.is_dir() {
                            return Some(p);
                        }
                    }
                }
            }
        }
    }
    let pf86 = std::env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)"));
    let default = pf86.join("Steam");
    default.is_dir().then_some(default)
}

fn libraries(vdf_text: &str) -> Vec<PathBuf> {
    let parsed = parse_vdf(vdf_text);
    let Some(folders) = parsed.get("libraryfolders").and_then(VdfValue::as_map) else {
        return Vec::new();
    };
    let mut having = Vec::new();
    let mut rest = Vec::new();
    for entry in folders.values() {
        let Some(map) = entry.as_map() else {
            continue;
        };
        let Some(path_str) = map.get("path").and_then(VdfValue::as_str) else {
            continue;
        };
        let path = PathBuf::from(path_str);
        let has_app = map
            .get("apps")
            .and_then(VdfValue::as_map)
            .is_some_and(|apps| apps.contains_key(APP_ID));
        if has_app {
            having.push(path);
        } else {
            rest.push(path);
        }
    }
    having.extend(rest);
    having
}

fn read_version(root: &Path) -> String {
    match fs::read(root.join("Version.txt")) {
        Ok(bytes) => {
            let trimmed = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
            String::from_utf8_lossy(trimmed).trim().to_string()
        }
        Err(_) => "unknown".to_string(),
    }
}

pub fn find_game(explicit: Option<&Path>) -> Result<Game> {
    if let Some(exp) = explicit {
        let expanded = expand_user(&exp.to_string_lossy());
        let root = resolve_clean(&expanded);
        if !root.is_dir() {
            return Err(AppError::user(format!(
                "--game {}: no such folder.",
                display_path(&root)
            )));
        }
        let has_exe = EXE_NAMES.iter().any(|exe| root.join(exe).is_file());
        if !has_exe && !root.join("Data").is_dir() {
            return Err(AppError::user(format!(
                "{} does not look like a RimWorld install (no RimWorld.exe, no Data folder). Pass the RimWorld install folder with --game.",
                display_path(&root)
            )));
        }
        let version = read_version(&root);
        return Ok(Game { root, version });
    }

    let Some(steam) = steam_root() else {
        return Err(AppError::user(
            "could not find Steam. Pass the RimWorld install folder with --game.",
        ));
    };
    let vdf = steam.join("steamapps").join("libraryfolders.vdf");
    let libs = match fs::read(&vdf) {
        Ok(bytes) => libraries(&String::from_utf8_lossy(&bytes)),
        Err(_) => vec![steam],
    };
    for lib in libs {
        let root = lib.join("steamapps").join("common").join("RimWorld");
        if EXE_NAMES.iter().any(|exe| root.join(exe).is_file()) {
            let version = read_version(&root);
            return Ok(Game { root, version });
        }
    }
    Err(AppError::user(format!(
        "RimWorld (Steam app {APP_ID}) is not in any Steam library listed in {}. Pass the install folder with --game.",
        display_path(&vdf)
    )))
}

pub fn saves_dir() -> PathBuf {
    let base = home_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("AppData")
        .join("LocalLow")
        .join("Ludeon Studios")
        .join("RimWorld by Ludeon Studios")
        .join("Saves")
}

/// Every `.rws` / `.rws.gz` in `folder` (or the default Saves folder), newest first.
pub fn list_saves(folder: Option<&Path>) -> Vec<PathBuf> {
    let owned_default;
    let dir = match folder {
        Some(f) => f,
        None => {
            owned_default = saves_dir();
            owned_default.as_path()
        }
    };
    if !dir.is_dir() {
        return Vec::new();
    }
    let Ok(read_dir) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(SystemTime, String, PathBuf)> = read_dir
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            if !p.is_file() {
                return false;
            }
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            name.ends_with(".rws") || name.ends_with(".rws.gz")
        })
        .map(|p| {
            let mtime = p
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            let name = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            (mtime, name, p)
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    found.into_iter().map(|(_, _, p)| p).collect()
}

pub fn resolve_save(argument: Option<&str>) -> Result<PathBuf> {
    let default_saves = saves_dir();
    resolve_save_in(argument, &default_saves)
}

pub fn resolve_save_in(argument: Option<&str>, default_saves: &Path) -> Result<PathBuf> {
    let Some(arg) = argument else {
        let saves = list_saves(Some(default_saves));
        if saves.is_empty() {
            return Err(AppError::user(format!(
                "no saves found in {}. Save the game once, or pass a .rws file path.",
                display_path(default_saves)
            )));
        }
        return Ok(saves[0].clone());
    };
    let candidate = expand_user(arg);
    if candidate.is_dir() {
        let saves = list_saves(Some(&candidate));
        if saves.is_empty() {
            return Err(AppError::user(format!(
                "no saves found in {}.",
                display_path(&candidate)
            )));
        }
        return Ok(saves[0].clone());
    }
    if candidate.is_file() {
        return Ok(resolve_clean(&candidate));
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    for base in [cwd.as_path(), default_saves] {
        for suffix in [".rws", ".rws.gz"] {
            let hit = base.join(format!("{arg}{suffix}"));
            if hit.is_file() {
                return Ok(hit);
            }
        }
    }
    let p = Path::new(arg);
    if p.extension().is_some() && p.has_root() {
        return Err(AppError::user(format!(
            "{}: no such file.",
            display_path(&candidate)
        )));
    }
    let saves = list_saves(Some(default_saves));
    if saves.is_empty() {
        return Err(AppError::user(format!(
            "no save named {} and no saves at all in {}.",
            py_repr_str(arg),
            display_path(default_saves)
        )));
    }
    let near: Vec<String> = saves
        .iter()
        .take(10)
        .map(|s| {
            s.file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let ellipsis = if saves.len() > 10 { "..." } else { "" };
    Err(AppError::user(format!(
        "no save named {} in {} (or the current folder). Saves present: {}{ellipsis}",
        py_repr_str(arg),
        display_path(default_saves),
        near.join(", ")
    )))
}
