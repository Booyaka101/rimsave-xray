//! Locate the RimWorld install, the player's Saves folder, and save files.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::errors::{AppError, Result};
use crate::fmt::{display_path, expand_user, home_dir, py_repr_str, resolve_clean, strip_verbatim};

pub const APP_ID: &str = "294100";
pub const GAME_ENV: &str = "RIMWORLD_DIR";
pub const SAVES_ENV: &str = "RIMWORLD_SAVES_DIR";
// 1.6 and older ship RimWorldWin64.exe (Unity); 1.7 on Waylith ships RimWorld.exe;
// native Linux builds ship RimWorldLinux or RimWorldLinux.x86_64.
pub const EXE_NAMES: &[&str] = &[
    "RimWorld.exe",
    "RimWorldWin64.exe",
    "RimWorldLinux",
    "RimWorldLinux.x86_64",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows,
    MacOs,
    Linux,
}

impl Platform {
    pub const fn current() -> Self {
        #[cfg(windows)]
        {
            Self::Windows
        }
        #[cfg(target_os = "macos")]
        {
            Self::MacOs
        }
        #[cfg(all(not(windows), not(target_os = "macos")))]
        {
            Self::Linux
        }
    }
}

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

fn is_app_bundle(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
}

fn dir_has_subdir(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|e| e.path().is_dir())
}

fn data_dir_candidates(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![
        root.join("Data"),
        root.join("Contents").join("Resources").join("Data"),
        root.join("Contents").join("Data"),
    ];
    let mac_app = root.join("RimWorldMac.app");
    if mac_app.is_dir() {
        out.push(mac_app.join("Data"));
        out.push(mac_app.join("Contents").join("Resources").join("Data"));
        out.push(mac_app.join("Contents").join("Data"));
    }
    out
}

/// True when `root` looks like a RimWorld install directory or macOS `.app` bundle.
pub fn looks_like_game(root: &Path) -> bool {
    if !root.is_dir() {
        return false;
    }
    if EXE_NAMES.iter().any(|exe| root.join(exe).is_file()) {
        return true;
    }
    if root.join("RimWorldMac.app").is_dir() {
        return true;
    }
    [
        root.join("Data").join("Core"),
        root.join("Contents")
            .join("Resources")
            .join("Data")
            .join("Core"),
        root.join("Contents").join("Data").join("Core"),
    ]
    .iter()
    .any(|p| p.is_dir())
}

fn resolve_game_root(root: &Path) -> PathBuf {
    let has_direct_exe = EXE_NAMES.iter().any(|exe| root.join(exe).is_file());
    let has_direct_data = root.join("Data").is_dir();
    if !has_direct_exe && !has_direct_data {
        let mac_app = root.join("RimWorldMac.app");
        if mac_app.is_dir() {
            return mac_app;
        }
    }
    root.to_path_buf()
}

#[derive(Debug, Clone)]
pub struct Game {
    pub root: PathBuf,
    pub version: String,
}

impl Game {
    pub fn mods_dir(&self) -> PathBuf {
        let direct = self.root.join("Mods");
        if is_app_bundle(&self.root) {
            let sibling = self.root.parent().map(|p| p.join("Mods"));
            if direct.is_dir() && dir_has_subdir(&direct) {
                return direct;
            }
            if let Some(ref sib) = sibling {
                if sib.is_dir() && dir_has_subdir(sib) {
                    return sib.clone();
                }
            }
            if direct.is_dir() {
                return direct;
            }
            if let Some(sib) = sibling.filter(|p| p.is_dir()) {
                return sib;
            }
            return direct;
        }
        if direct.is_dir() {
            return direct;
        }
        let nested = self.root.join("RimWorldMac.app").join("Mods");
        if nested.is_dir() {
            return nested;
        }
        direct
    }

    pub fn data_dir(&self) -> PathBuf {
        data_dir_candidates(&self.root)
            .into_iter()
            .find(|p| p.is_dir())
            .unwrap_or_else(|| self.root.join("Data"))
    }

    /// `<library>/steamapps/workshop/content/294100`, when inside a Steam library.
    pub fn workshop_dir(&self) -> Option<PathBuf> {
        let mut cur = self.root.as_path();
        let max_hops = if is_app_bundle(cur) { 2 } else { 1 };
        for _ in 0..max_hops {
            let parent = cur.parent()?;
            let grandparent = parent.parent()?;
            let parent_name = parent.file_name()?.to_string_lossy().to_ascii_lowercase();
            let gp_name = grandparent
                .file_name()?
                .to_string_lossy()
                .to_ascii_lowercase();
            if parent_name == "common" && gp_name == "steamapps" {
                return Some(grandparent.join("workshop").join("content").join(APP_ID));
            }
            cur = parent;
        }
        None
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

fn trim_trailing_sep(s: &str, sep: char) -> &str {
    let mut cur = s;
    while cur.len() > 1 && cur.ends_with(sep) {
        if sep == '\\' && cur.len() == 3 && cur.as_bytes()[1] == b':' {
            break;
        }
        cur = &cur[..cur.len() - 1];
    }
    cur
}

/// Normalize forward slashes to backslashes for Windows registry and VDF paths.
pub fn normalize_windows_slashes(raw: &str) -> PathBuf {
    let replaced = raw.replace('/', "\\");
    PathBuf::from(trim_trailing_sep(&replaced, '\\'))
}

fn normalize_path(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        normalize_windows_slashes(&path.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        let s = path.to_string_lossy();
        PathBuf::from(trim_trailing_sep(&s, '/'))
    }
}

fn path_dedup_key(path: &Path, case_insensitive: bool) -> String {
    let s = path.to_string_lossy();
    let trimmed = if case_insensitive {
        trim_trailing_sep(&s, '\\')
    } else {
        trim_trailing_sep(&s, '/')
    };
    if case_insensitive {
        trimmed.to_ascii_lowercase()
    } else {
        trimmed.to_string()
    }
}

#[cfg(windows)]
fn steam_roots_from_registry() -> Vec<PathBuf> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;

    let mut out = Vec::new();
    for (hive, sub) in [
        (HKEY_CURRENT_USER, r"Software\Valve\Steam"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Valve\Steam"),
    ] {
        let root = RegKey::predef(hive);
        let Ok(key) = root.open_subkey(sub) else {
            continue;
        };
        for name in ["SteamPath", "InstallPath"] {
            if let Ok(val) = key.get_value::<String, _>(name) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    // Registry SteamPath uses forward slashes; normalize before dedup.
                    out.push(normalize_windows_slashes(trimmed));
                }
            }
        }
    }
    out
}

pub fn steam_roots_for(platform: Platform, home: &Path) -> Vec<PathBuf> {
    match platform {
        Platform::Windows => {
            let mut roots = Vec::new();
            #[cfg(windows)]
            roots.extend(steam_roots_from_registry());
            let pf86 = std::env::var_os("ProgramFiles(x86)")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)"));
            let pf = std::env::var_os("ProgramFiles")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
            roots.push(pf86.join("Steam"));
            roots.push(pf.join("Steam"));
            roots
        }
        Platform::MacOs => {
            vec![home
                .join("Library")
                .join("Application Support")
                .join("Steam")]
        }
        Platform::Linux => {
            vec![
                home.join(".steam").join("steam"),
                home.join(".steam").join("root"),
                home.join(".local").join("share").join("Steam"),
                home.join(".var")
                    .join("app")
                    .join("com.valvesoftware.Steam")
                    .join(".local")
                    .join("share")
                    .join("Steam"),
            ]
        }
    }
}

pub fn steam_roots_with(home: &Path) -> Vec<PathBuf> {
    steam_roots_for(Platform::current(), home)
}

pub fn steam_roots() -> Vec<PathBuf> {
    let home = home_dir().unwrap_or_else(|| PathBuf::from("."));
    steam_roots_with(&home)
}

pub fn steam_root() -> Option<PathBuf> {
    steam_roots().into_iter().find(|p| p.is_dir())
}

fn vdf_libraries_split(vdf_text: &str) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let parsed = parse_vdf(vdf_text);
    let Some(folders) = parsed.get("libraryfolders").and_then(VdfValue::as_map) else {
        return (Vec::new(), Vec::new());
    };
    let mut keys: Vec<&String> = folders.keys().collect();
    keys.sort_by(|a, b| match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(x), Ok(y)) => x.cmp(&y),
        _ => a.cmp(b),
    });
    let mut having = Vec::new();
    let mut rest = Vec::new();
    for key in keys {
        let Some(map) = folders.get(key).and_then(VdfValue::as_map) else {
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
    (having, rest)
}

/// Discover existing Steam library roots from candidate Steam install folders,
/// prioritizing libraries whose `apps` map contains RimWorld (`294100`).
pub fn steam_libraries_from(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut having = Vec::new();
    let mut rest = Vec::new();

    for root in roots {
        for manifest in [
            root.join("steamapps").join("libraryfolders.vdf"),
            root.join("config").join("libraryfolders.vdf"),
        ] {
            if !manifest.is_file() {
                continue;
            }
            let Ok(bytes) = fs::read(&manifest) else {
                continue;
            };
            let (h, r) = vdf_libraries_split(&String::from_utf8_lossy(&bytes));
            having.extend(h);
            rest.extend(r);
        }
        rest.push(root.clone());
    }

    let mut libraries = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for raw in having.into_iter().chain(rest) {
        let path = normalize_path(raw);
        if !path.is_dir() {
            continue;
        }
        let canon = fs::canonicalize(&path)
            .map(|p| strip_verbatim(&p))
            .unwrap_or_else(|_| path.clone());
        let key = path_dedup_key(&canon, cfg!(windows));
        if seen.insert(key) {
            libraries.push(path);
        }
    }
    libraries
}

pub fn steam_libraries() -> Vec<PathBuf> {
    steam_libraries_from(&steam_roots())
}

fn version_candidates(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![
        root.join("Version.txt"),
        root.join("Contents").join("Resources").join("Version.txt"),
        root.join("Contents").join("Version.txt"),
    ];
    if is_app_bundle(root) {
        if let Some(parent) = root.parent() {
            out.push(parent.join("Version.txt"));
        }
    } else {
        let mac_app = root.join("RimWorldMac.app");
        if mac_app.is_dir() {
            out.push(mac_app.join("Version.txt"));
            out.push(
                mac_app
                    .join("Contents")
                    .join("Resources")
                    .join("Version.txt"),
            );
            out.push(mac_app.join("Contents").join("Version.txt"));
        }
    }
    out
}

pub fn read_version(root: &Path) -> String {
    for path in version_candidates(root) {
        if let Ok(bytes) = fs::read(&path) {
            let trimmed = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
            let s = String::from_utf8_lossy(trimmed).trim().to_string();
            if !s.is_empty() {
                return s;
            }
        }
    }
    "unknown".to_string()
}

fn validate_explicit_game(raw: &Path, label: &str) -> Result<Game> {
    let expanded = expand_user(&raw.to_string_lossy());
    let root = resolve_clean(&expanded);
    if !root.is_dir() {
        return Err(AppError::user(format!(
            "{label} {}: no such folder.",
            display_path(&root)
        )));
    }
    if !looks_like_game(&root) {
        return Err(AppError::user(format!(
            "{} does not look like a RimWorld install (no RimWorld executable or Data/Core folder). Pass the RimWorld install folder with --game.",
            display_path(&root)
        )));
    }
    let resolved = resolve_game_root(&root);
    let version = read_version(&resolved);
    Ok(Game {
        root: resolved,
        version,
    })
}

pub fn find_game_in_libraries(libraries: &[PathBuf]) -> Option<Game> {
    for lib in libraries {
        let common = lib.join("steamapps").join("common");
        for candidate in [
            common.join("RimWorld"),
            common.join("RimWorld").join("RimWorldMac.app"),
        ] {
            if looks_like_game(&candidate) {
                let resolved = resolve_game_root(&candidate);
                let version = read_version(&resolved);
                return Some(Game {
                    root: resolved,
                    version,
                });
            }
        }
    }
    None
}

fn non_steam_game_candidates(platform: Platform, home: &Path) -> Vec<PathBuf> {
    match platform {
        Platform::Windows => Vec::new(),
        Platform::MacOs => vec![
            PathBuf::from("/Applications/RimWorldMac.app"),
            PathBuf::from("/Applications/RimWorld.app"),
            home.join("Applications").join("RimWorldMac.app"),
            home.join("Applications").join("RimWorld.app"),
        ],
        Platform::Linux => vec![
            home.join("GOG Games").join("RimWorld"),
            home.join("games").join("rimworld"),
            PathBuf::from("/opt/RimWorld"),
        ],
    }
}

pub fn find_game(explicit: Option<&Path>) -> Result<Game> {
    if let Some(exp) = explicit {
        return validate_explicit_game(exp, "--game");
    }
    if let Ok(env_dir) = std::env::var(GAME_ENV) {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            return validate_explicit_game(Path::new(trimmed), GAME_ENV);
        }
    }

    let home = home_dir().unwrap_or_else(|| PathBuf::from("."));
    let existing_roots: Vec<PathBuf> = steam_roots_with(&home)
        .into_iter()
        .filter(|p| p.is_dir())
        .collect();
    let libs = steam_libraries_from(&existing_roots);
    if let Some(game) = find_game_in_libraries(&libs) {
        return Ok(game);
    }
    for candidate in non_steam_game_candidates(Platform::current(), &home) {
        if looks_like_game(&candidate) {
            let resolved = resolve_game_root(&candidate);
            let version = read_version(&resolved);
            return Ok(Game {
                root: resolved,
                version,
            });
        }
    }
    if existing_roots.is_empty() {
        return Err(AppError::user(
            "could not find Steam. Pass the RimWorld install folder with --game.",
        ));
    }
    Err(AppError::user(format!(
        "RimWorld (Steam app {APP_ID}) is not in any Steam library. Pass the install folder with --game."
    )))
}

fn is_save_file(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    name.ends_with(".rws") || name.ends_with(".rws.gz")
}

fn dir_has_saves(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|e| is_save_file(&e.path()))
}

pub fn saves_candidates_for(
    platform: Platform,
    home: &Path,
    steam_libs: &[PathBuf],
) -> Vec<PathBuf> {
    match platform {
        Platform::Windows => vec![home
            .join("AppData")
            .join("LocalLow")
            .join("Ludeon Studios")
            .join("RimWorld by Ludeon Studios")
            .join("Saves")],
        Platform::MacOs => {
            let support = home.join("Library").join("Application Support");
            vec![
                support.join("RimWorld").join("Saves"),
                support
                    .join("Ludeon Studios")
                    .join("RimWorld by Ludeon Studios")
                    .join("Saves"),
                support
                    .join("unity.Ludeon Studios.RimWorld by Ludeon Studios")
                    .join("Saves"),
            ]
        }
        Platform::Linux => {
            let mut candidates = vec![
                home.join(".config")
                    .join("unity3d")
                    .join("Ludeon Studios")
                    .join("RimWorld by Ludeon Studios")
                    .join("Saves"),
                home.join(".config").join("RimWorld").join("Saves"),
            ];
            for lib in steam_libs {
                let ludeon = lib
                    .join("steamapps")
                    .join("compatdata")
                    .join(APP_ID)
                    .join("pfx")
                    .join("drive_c")
                    .join("users")
                    .join("steamuser")
                    .join("AppData")
                    .join("LocalLow")
                    .join("Ludeon Studios");
                candidates.push(ludeon.join("RimWorld by Ludeon Studios").join("Saves"));
                candidates.push(ludeon.join("RimWorld").join("Saves"));
            }
            candidates
        }
    }
}

pub fn saves_candidates_with(home: &Path, steam_libs: &[PathBuf]) -> Vec<PathBuf> {
    saves_candidates_for(Platform::current(), home, steam_libs)
}

/// Prefer the first existing candidate containing `.rws`/`.rws.gz` files,
/// else the first existing directory, else the primary OS default.
pub fn select_saves_dir(candidates: &[PathBuf]) -> PathBuf {
    if let Some(populated) = candidates.iter().find(|p| dir_has_saves(p)) {
        return populated.clone();
    }
    if let Some(existing) = candidates.iter().find(|p| p.is_dir()) {
        return existing.clone();
    }
    candidates
        .first()
        .cloned()
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn saves_dir() -> PathBuf {
    if let Ok(override_dir) = std::env::var(SAVES_ENV) {
        let trimmed = override_dir.trim();
        if !trimmed.is_empty() {
            return expand_user(trimmed);
        }
    }
    let home = home_dir().unwrap_or_else(|| PathBuf::from("."));
    let steam_libs = if Platform::current() == Platform::Linux {
        steam_libraries_from(&steam_roots_with(&home))
    } else {
        Vec::new()
    };
    let candidates = saves_candidates_with(&home, &steam_libs);
    select_saves_dir(&candidates)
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
        .filter(|p| is_save_file(p))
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
