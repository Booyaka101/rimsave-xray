//! Conservative streaming mark-and-sweep pruner for RimWorld `.rws` saves.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use flate2::write::GzEncoder;
use flate2::Compression;
use indexmap::IndexMap;
use quick_xml::events::BytesStart;
use serde::Serialize;

use crate::errors::{AppError, Result};
use crate::fmt::{
    commas_u64, display_path, expand_user, is_ascii_digits, resolve_clean, round_ties_even_digits,
};
use crate::scan::{
    attr_value, feed_xml_pass, open_save_stream, sha256_of, stream_scan, ScanJson, ScanResult,
    XmlSink, CAPTURE_CAP, CHUNK,
};

pub const MAX_PROOF_REFS_PER_CANDIDATE: usize = 8;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RetentionReason {
    pub reason: String,
    pub path: String,
    pub token: String,
    pub byte_offset: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CandKind {
    Filth,
    DeadPawn,
}

#[derive(Debug)]
struct Candidate {
    index: usize,
    kind: CandKind,
    start: u64,
    end: u64,
    def_name: String,
    primary_id: String,
    faction: String,
    all_ids: Vec<String>,
    extra_tokens: HashSet<String>,
    tokens: Vec<String>,
    reasons: Vec<RetentionReason>,
}

impl Candidate {
    fn label_id(&self) -> String {
        if self.primary_id.is_empty() {
            format!("(no-id@{})", self.start)
        } else {
            self.primary_id.clone()
        }
    }

    fn add_reason(&mut self, reason: RetentionReason) {
        if self.reasons.len() < MAX_PROOF_REFS_PER_CANDIDATE {
            self.reasons.push(reason);
        }
    }
}

#[derive(Debug)]
pub struct PruneResult {
    pub source_path: PathBuf,
    pub output_path: Option<PathBuf>,
    pub dry_run: bool,
    pub source_sha256_before: String,
    pub source_sha256_after: String,
    pub output_sha256: String,
    pub xml_bytes_before: u64,
    pub xml_bytes_after: u64,
    pub bytes_saved: u64,
    pub filth_candidates: u64,
    pub filth_pruned: u64,
    pub filth_retained: u64,
    pub dead_pawn_candidates: u64,
    pub dead_pawns_pruned: u64,
    pub dead_pawns_retained: u64,
    pub pruned_ids: Vec<String>,
    pub pruned_filth_ids: Vec<String>,
    pub pruned_dead_pawn_ids: Vec<String>,
    pub retained_by_ref: IndexMap<String, Vec<RetentionReason>>,
    pub post_scan: Option<ScanResult>,
    pub elapsed_seconds: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PruneResultJson {
    pub source_path: String,
    pub output_path: Option<String>,
    pub dry_run: bool,
    pub source_sha256_before: String,
    pub source_sha256_after: String,
    pub source_untouched: bool,
    pub output_sha256: Option<String>,
    pub xml_bytes_before: u64,
    pub xml_bytes_after: u64,
    pub bytes_saved: u64,
    pub filth_candidates: u64,
    pub filth_pruned: u64,
    pub filth_retained: u64,
    pub dead_pawn_candidates: u64,
    pub dead_pawns_pruned: u64,
    pub dead_pawns_retained: u64,
    pub pruned_ids: Vec<String>,
    pub pruned_filth_ids: Vec<String>,
    pub pruned_dead_pawn_ids: Vec<String>,
    pub retained_by_ref: IndexMap<String, Vec<RetentionReason>>,
    pub post_scan: Option<ScanJson>,
    pub elapsed_seconds: f64,
}

impl PruneResult {
    pub fn source_untouched(&self) -> bool {
        self.source_sha256_before == self.source_sha256_after
    }

    pub fn to_json(&self) -> PruneResultJson {
        PruneResultJson {
            source_path: display_path(&self.source_path),
            output_path: self.output_path.as_deref().map(display_path),
            dry_run: self.dry_run,
            source_sha256_before: self.source_sha256_before.clone(),
            source_sha256_after: self.source_sha256_after.clone(),
            source_untouched: self.source_untouched(),
            output_sha256: (!self.output_sha256.is_empty()).then(|| self.output_sha256.clone()),
            xml_bytes_before: self.xml_bytes_before,
            xml_bytes_after: self.xml_bytes_after,
            bytes_saved: self.bytes_saved,
            filth_candidates: self.filth_candidates,
            filth_pruned: self.filth_pruned,
            filth_retained: self.filth_retained,
            dead_pawn_candidates: self.dead_pawn_candidates,
            dead_pawns_pruned: self.dead_pawns_pruned,
            dead_pawns_retained: self.dead_pawns_retained,
            pruned_ids: self.pruned_ids.clone(),
            pruned_filth_ids: self.pruned_filth_ids.clone(),
            pruned_dead_pawn_ids: self.pruned_dead_pawn_ids.clone(),
            retained_by_ref: self.retained_by_ref.clone(),
            post_scan: self.post_scan.as_ref().map(ScanResult::to_json),
            elapsed_seconds: round_ties_even_digits(self.elapsed_seconds, 3),
        }
    }
}

pub fn default_pruned_path(source: &Path) -> PathBuf {
    let name = source
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let lower = name.to_ascii_lowercase();
    let stem = if lower.ends_with(".rws.gz") {
        &name[..name.len() - ".rws.gz".len()]
    } else if lower.ends_with(".rws") {
        &name[..name.len() - ".rws".len()]
    } else {
        source.file_stem().and_then(|s| s.to_str()).unwrap_or(&name)
    };
    source.with_file_name(format!("{stem}.pruned.rws"))
}

fn expand_id_tokens(raw_id: &str) -> Vec<String> {
    let cleaned = raw_id.trim();
    if cleaned.is_empty() {
        return Vec::new();
    }
    let mut out = vec![cleaned.to_string()];
    if let Some(bare) = cleaned.strip_prefix("Thing_") {
        if !bare.is_empty() {
            out.push(bare.to_string());
        }
    } else {
        out.push(format!("Thing_{cleaned}"));
    }
    out
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_ident_only(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(is_ident_char)
}

enum CollectCapture {
    PlayerFactionDef,
    FactionLoadId,
    FactionDef,
    ForcedKept(u64),
    CandDef,
    CandId(bool),
    CandFaction,
    CandLoadId(bool),
}

struct Collector {
    names: Vec<String>,
    candidates: Vec<Candidate>,
    player_faction_def: String,
    faction_defs: HashMap<String, String>,
    forced_kept: Vec<(String, u64)>,

    map_depth: usize,
    in_world_pawns_depth: usize,
    in_hediffs_depth: usize,
    active_cand: Option<Candidate>,
    active_cand_depth: usize,
    active_faction: Option<(String, String)>,
    active_faction_depth: usize,

    capture: Option<(CollectCapture, usize, String)>,
}

impl Collector {
    fn new() -> Self {
        Self {
            names: Vec::with_capacity(32),
            candidates: Vec::new(),
            player_faction_def: String::new(),
            faction_defs: HashMap::new(),
            forced_kept: Vec::new(),
            map_depth: 0,
            in_world_pawns_depth: 0,
            in_hediffs_depth: 0,
            active_cand: None,
            active_cand_depth: 0,
            active_faction: None,
            active_faction_depth: 0,
            capture: None,
        }
    }

    fn arm(&mut self, kind: CollectCapture) {
        self.capture = Some((kind, self.names.len(), String::new()));
    }

    fn on_start(
        &mut self,
        name: String,
        elem: &BytesStart<'_>,
        start_idx: u64,
        path: &Path,
    ) -> Result<()> {
        self.names.push(name);
        let depth = self.names.len();
        if depth == 1 {
            if self.names[0] != "savegame" {
                return Err(AppError::user(format!(
                    "{} does not look like a RimWorld save (no <savegame> root element).",
                    display_path(path)
                )));
            }
            return Ok(());
        }
        let tag = self.names[depth - 1].as_str();
        let parent = self.names[depth - 2].as_str();

        if tag == "worldPawns" && parent == "world" {
            self.in_world_pawns_depth = depth;
        } else if tag == "li" && parent == "maps" && self.map_depth == 0 {
            self.map_depth = depth;
        }

        if tag == "factionDef" && parent == "playerFaction" {
            self.arm(CollectCapture::PlayerFactionDef);
            return Ok(());
        }
        if tag == "li" && parent == "allFactions" && self.active_faction.is_none() {
            self.active_faction = Some((String::new(), String::new()));
            self.active_faction_depth = depth;
            return Ok(());
        }
        if self.active_faction.is_some() && depth == self.active_faction_depth + 1 {
            if tag == "loadID" {
                self.arm(CollectCapture::FactionLoadId);
            } else if tag == "def" {
                self.arm(CollectCapture::FactionDef);
            }
            return Ok(());
        }
        if tag == "li" && parent == "pawnsForcefullyKeptAsWorldPawns" {
            self.arm(CollectCapture::ForcedKept(start_idx));
            return Ok(());
        }

        if self.active_cand.is_none() {
            if self.map_depth > 0
                && depth == self.map_depth + 2
                && tag == "thing"
                && parent == "things"
                && attr_value(elem, b"Class").as_deref() == Some("Filth")
            {
                self.active_cand = Some(Candidate {
                    index: self.candidates.len(),
                    kind: CandKind::Filth,
                    start: start_idx,
                    end: start_idx,
                    def_name: String::new(),
                    primary_id: String::new(),
                    faction: String::new(),
                    all_ids: Vec::new(),
                    extra_tokens: HashSet::new(),
                    tokens: Vec::new(),
                    reasons: Vec::new(),
                });
                self.active_cand_depth = depth;
                return Ok(());
            }
            if self.in_world_pawns_depth > 0
                && depth == self.in_world_pawns_depth + 2
                && tag == "li"
                && parent == "pawnsDead"
            {
                self.active_cand = Some(Candidate {
                    index: self.candidates.len(),
                    kind: CandKind::DeadPawn,
                    start: start_idx,
                    end: start_idx,
                    def_name: String::new(),
                    primary_id: String::new(),
                    faction: String::new(),
                    all_ids: Vec::new(),
                    extra_tokens: HashSet::new(),
                    tokens: Vec::new(),
                    reasons: Vec::new(),
                });
                self.active_cand_depth = depth;
                return Ok(());
            }
            return Ok(());
        }

        let cand_kind = self.active_cand.as_ref().unwrap().kind;
        let rel = depth - self.active_cand_depth;
        if tag == "hediffs" && self.in_hediffs_depth == 0 {
            self.in_hediffs_depth = depth;
        }
        let in_hediffs = self.in_hediffs_depth > 0;
        if rel == 1 {
            match tag {
                "def" => self.arm(CollectCapture::CandDef),
                "id" => self.arm(CollectCapture::CandId(true)),
                "faction" if cand_kind == CandKind::DeadPawn => {
                    self.arm(CollectCapture::CandFaction)
                }
                "loadID" => self.arm(CollectCapture::CandLoadId(in_hediffs)),
                _ => {}
            }
        } else {
            match tag {
                "id" => self.arm(CollectCapture::CandId(false)),
                "loadID" => self.arm(CollectCapture::CandLoadId(in_hediffs)),
                _ => {}
            }
        }
        Ok(())
    }

    fn on_text(&mut self, text: &str) {
        if let Some((_, _, buf)) = self.capture.as_mut() {
            if buf.len() + text.len() <= CAPTURE_CAP {
                buf.push_str(text);
            }
        }
    }

    fn on_end(&mut self, end_idx: u64) {
        let depth = self.names.len();
        let finish_cap = self.capture.as_ref().is_some_and(|(_, d, _)| *d == depth);
        if finish_cap {
            if let Some((target, _, raw)) = self.capture.take() {
                let cleaned = raw.trim();
                match target {
                    CollectCapture::PlayerFactionDef => {
                        self.player_faction_def = cleaned.to_string();
                    }
                    CollectCapture::FactionLoadId => {
                        if let Some((lid, _)) = self.active_faction.as_mut() {
                            *lid = cleaned.to_string();
                        }
                    }
                    CollectCapture::FactionDef => {
                        if let Some((_, fd)) = self.active_faction.as_mut() {
                            *fd = cleaned.to_string();
                        }
                    }
                    CollectCapture::ForcedKept(off) => {
                        if !cleaned.is_empty() {
                            self.forced_kept.push((cleaned.to_string(), off));
                        }
                    }
                    CollectCapture::CandDef => {
                        if let Some(c) = self.active_cand.as_mut() {
                            c.def_name = cleaned.to_string();
                        }
                    }
                    CollectCapture::CandId(primary) => {
                        if !cleaned.is_empty() {
                            if let Some(c) = self.active_cand.as_mut() {
                                if primary && c.primary_id.is_empty() {
                                    c.primary_id = cleaned.to_string();
                                }
                                c.all_ids.push(cleaned.to_string());
                            }
                        }
                    }
                    CollectCapture::CandFaction => {
                        if let Some(c) = self.active_cand.as_mut() {
                            c.faction = cleaned.to_string();
                        }
                    }
                    CollectCapture::CandLoadId(in_hediffs) => {
                        if !cleaned.is_empty() {
                            if let Some(c) = self.active_cand.as_mut() {
                                if is_ascii_digits(cleaned) {
                                    if in_hediffs {
                                        c.extra_tokens.insert(format!("Hediff_{cleaned}"));
                                    }
                                } else {
                                    c.extra_tokens.insert(cleaned.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }

        if self.active_cand.is_some() && depth == self.active_cand_depth {
            let mut cand = self.active_cand.take().unwrap();
            cand.end = end_idx;
            self.active_cand_depth = 0;
            self.in_hediffs_depth = 0;

            let keep = cand.kind == CandKind::DeadPawn
                || (cand.kind == CandKind::Filth && cand.def_name.starts_with("Filth_"));
            if keep {
                cand.index = self.candidates.len();
                let mut seen = HashSet::new();
                for ident in &cand.all_ids {
                    for tok in expand_id_tokens(ident) {
                        if seen.insert(tok.clone()) {
                            cand.tokens.push(tok);
                        }
                    }
                }
                for tok in &cand.extra_tokens {
                    if seen.insert(tok.clone()) {
                        cand.tokens.push(tok.clone());
                    }
                }
                self.candidates.push(cand);
            }
        } else if self.in_hediffs_depth == depth {
            self.in_hediffs_depth = 0;
        }

        if self.active_faction.is_some() && depth == self.active_faction_depth {
            let (lid, fd) = self.active_faction.take().unwrap();
            if !lid.is_empty() {
                self.faction_defs.insert(format!("Faction_{lid}"), fd);
            }
            self.active_faction_depth = 0;
        }

        if depth == self.map_depth {
            self.map_depth = 0;
        }
        if depth == self.in_world_pawns_depth {
            self.in_world_pawns_depth = 0;
        }
        self.names.pop();
    }
}

struct RefScanner<'a> {
    candidates: &'a mut [Candidate],
    token_to_candidates: &'a HashMap<String, Vec<usize>>,
    forced_offsets: &'a HashMap<usize, HashSet<u64>>,
    max_token_len: usize,
    names: Vec<String>,
    elem_starts: Vec<u64>,
    text_buf: String,
}

impl<'a> RefScanner<'a> {
    fn new(
        candidates: &'a mut [Candidate],
        token_to_candidates: &'a HashMap<String, Vec<usize>>,
        forced_offsets: &'a HashMap<usize, HashSet<u64>>,
    ) -> Self {
        let max_token_len = token_to_candidates
            .keys()
            .map(String::len)
            .max()
            .unwrap_or(0);
        Self {
            candidates,
            token_to_candidates,
            forced_offsets,
            max_token_len,
            names: Vec::with_capacity(32),
            elem_starts: Vec::with_capacity(32),
            text_buf: String::new(),
        }
    }

    fn record_token_hit(&mut self, token: &str, byte_offset: u64, attr_name: Option<&str>) {
        let Some(cand_indices) = self.token_to_candidates.get(token) else {
            return;
        };
        let mut path = self.names.join("/");
        if let Some(attr) = attr_name {
            path.push('@');
            path.push_str(attr);
        }
        for &idx in cand_indices {
            let cand = &mut self.candidates[idx];
            if cand.start <= byte_offset && byte_offset < cand.end {
                continue;
            }
            if self
                .forced_offsets
                .get(&idx)
                .is_some_and(|set| set.contains(&byte_offset))
            {
                continue;
            }
            cand.add_reason(RetentionReason {
                reason: "external_ref".to_string(),
                path: path.clone(),
                token: token.to_string(),
                byte_offset,
            });
        }
    }

    fn check_single_token(&mut self, tok: &str, byte_offset: u64, attr_name: Option<&str>) {
        if self.token_to_candidates.contains_key(tok) {
            self.record_token_hit(tok, byte_offset, attr_name);
        }
        let bytes = tok.as_bytes();
        let mut pos = 0usize;
        while let Some(rel) = memchr::memchr(b'_', &bytes[pos..]) {
            let abs = pos + rel;
            let prefix = &tok[..abs];
            if self.token_to_candidates.contains_key(prefix) {
                self.record_token_hit(prefix, byte_offset, attr_name);
            }
            pos = abs + 1;
        }
    }

    fn check_text(&mut self, text: &str, byte_offset: u64, attr_name: Option<&str>) {
        let stripped = text.trim();
        if stripped.is_empty() {
            return;
        }
        if is_ident_only(stripped) {
            self.check_single_token(stripped, byte_offset, attr_name);
            return;
        }
        if self.token_to_candidates.contains_key(stripped) {
            self.record_token_hit(stripped, byte_offset, attr_name);
        }
        let bytes = stripped.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if is_ident_char(bytes[i]) {
                let start = i;
                while i < bytes.len() && is_ident_char(bytes[i]) {
                    i += 1;
                }
                let tok = &stripped[start..i];
                self.check_single_token(tok, byte_offset, attr_name);
            } else {
                i += 1;
            }
        }
    }

    fn flush_text(&mut self, keep_overlap: bool) {
        if self.text_buf.is_empty() {
            return;
        }
        let combined = std::mem::take(&mut self.text_buf);
        let byte_offset = self.elem_starts.last().copied().unwrap_or(0);
        self.check_text(&combined, byte_offset, None);
        if keep_overlap && self.max_token_len > 0 && combined.len() > self.max_token_len {
            let mut cut = combined.len() - self.max_token_len;
            while !combined.is_char_boundary(cut) {
                cut += 1;
            }
            self.text_buf.push_str(&combined[cut..]);
        }
    }

    fn on_start(&mut self, name: String, elem: &BytesStart<'_>, start_idx: u64) {
        if !self.text_buf.is_empty() {
            self.flush_text(false);
        }
        self.names.push(name);
        self.elem_starts.push(start_idx);
        let attrs: Vec<(String, String)> = elem
            .attributes()
            .flatten()
            .filter_map(|a| {
                let key = String::from_utf8_lossy(a.key.as_ref()).into_owned();
                let val = a
                    .unescape_value()
                    .map(|v| v.into_owned())
                    .unwrap_or_else(|_| String::from_utf8_lossy(&a.value).into_owned());
                (!val.is_empty()).then_some((key, val))
            })
            .collect();
        for (k, v) in attrs {
            self.check_text(&v, start_idx, Some(&k));
        }
    }

    fn on_text(&mut self, data: &str) {
        if data.is_empty() {
            return;
        }
        self.text_buf.push_str(data);
        if self.text_buf.len() >= CAPTURE_CAP {
            self.flush_text(true);
        }
    }

    fn on_end(&mut self) {
        if !self.text_buf.is_empty() {
            self.flush_text(false);
        }
        self.names.pop();
        self.elem_starts.pop();
    }
}

fn apply_upfront_guards(
    collector: &mut Collector,
    prune_player_faction: bool,
) -> (HashMap<String, Vec<usize>>, HashMap<usize, HashSet<u64>>) {
    let player_faction_ids: HashSet<String> = collector
        .faction_defs
        .iter()
        .filter(|(_, fdef)| {
            !fdef.is_empty()
                && (**fdef == collector.player_faction_def || fdef.starts_with("Player"))
        })
        .map(|(k, _)| k.clone())
        .collect();

    let mut forced_lookup: HashMap<String, Vec<(String, u64)>> = HashMap::new();
    for (forced_val, forced_off) in &collector.forced_kept {
        for tok in expand_id_tokens(forced_val) {
            forced_lookup
                .entry(tok)
                .or_default()
                .push((forced_val.clone(), *forced_off));
        }
    }

    let mut token_to_candidates: HashMap<String, Vec<usize>> = HashMap::new();
    let mut forced_offsets: HashMap<usize, HashSet<u64>> = HashMap::new();

    for cand in &mut collector.candidates {
        if cand.primary_id.is_empty() {
            cand.add_reason(RetentionReason {
                reason: "missing_id".to_string(),
                path: match cand.kind {
                    CandKind::DeadPawn => "savegame/game/world/worldPawns/pawnsDead/li".to_string(),
                    CandKind::Filth => "savegame/game/maps/li/things/thing".to_string(),
                },
                token: String::new(),
                byte_offset: cand.start,
            });
        }
        if cand.kind == CandKind::DeadPawn
            && !prune_player_faction
            && !cand.faction.is_empty()
            && player_faction_ids.contains(&cand.faction)
        {
            cand.add_reason(RetentionReason {
                reason: "player_faction".to_string(),
                path: "savegame/game/world/worldPawns/pawnsDead/li".to_string(),
                token: cand.faction.clone(),
                byte_offset: cand.start,
            });
        }
        let mut seen_forced = HashSet::new();
        let mut forced_reasons = Vec::new();
        for tok in &cand.tokens {
            if let Some(entries) = forced_lookup.get(tok) {
                for (forced_val, forced_off) in entries {
                    if seen_forced.insert(*forced_off) {
                        forced_reasons.push(RetentionReason {
                            reason: "forced_kept".to_string(),
                            path:
                                "savegame/game/world/worldPawns/pawnsForcefullyKeptAsWorldPawns/li"
                                    .to_string(),
                            token: forced_val.clone(),
                            byte_offset: *forced_off,
                        });
                    }
                }
            }
        }
        for r in forced_reasons {
            cand.add_reason(r);
        }
        if !seen_forced.is_empty() {
            forced_offsets.insert(cand.index, seen_forced);
        }
        for tok in &cand.tokens {
            token_to_candidates
                .entry(tok.clone())
                .or_default()
                .push(cand.index);
        }
    }
    (token_to_candidates, forced_offsets)
}

struct CollectorWithPath<'a> {
    inner: &'a mut Collector,
    path: &'a Path,
}

impl XmlSink for CollectorWithPath<'_> {
    fn on_start(&mut self, name: String, elem: &BytesStart<'_>, start_idx: u64) -> Result<()> {
        self.inner.on_start(name, elem, start_idx, self.path)
    }
    fn on_text(&mut self, text: &str) {
        self.inner.on_text(text);
    }
    fn on_end(&mut self, _name: &str, end_idx: u64) {
        self.inner.on_end(end_idx);
    }
}

impl XmlSink for RefScanner<'_> {
    fn on_start(&mut self, name: String, elem: &BytesStart<'_>, start_idx: u64) -> Result<()> {
        RefScanner::on_start(self, name, elem, start_idx);
        Ok(())
    }
    fn on_text(&mut self, text: &str) {
        RefScanner::on_text(self, text);
    }
    fn on_end(&mut self, _name: &str, _end_idx: u64) {
        RefScanner::on_end(self);
    }
}

fn create_temp_sibling(out_path: &Path) -> Result<(PathBuf, File)> {
    let parent = out_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let pid = std::process::id();
    for _ in 0..64 {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_path = parent.join(format!(".rimsavexray-prune-{pid}-{seq}.tmp"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
        {
            Ok(file) => return Ok((tmp_path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(AppError::internal(
        "could not allocate a temporary file for pruned output",
    ))
}

enum OutWriter {
    Plain(BufWriter<File>),
    Gzip(GzEncoder<BufWriter<File>>),
}

impl Write for OutWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(w) => w.write(buf),
            Self::Gzip(e) => e.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Self::Plain(w) => w.flush(),
            Self::Gzip(e) => e.flush(),
        }
    }
}

impl OutWriter {
    fn finish(self) -> std::io::Result<()> {
        match self {
            Self::Plain(mut w) => w.flush(),
            Self::Gzip(e) => {
                let mut w = e.finish()?;
                w.flush()
            }
        }
    }
}

fn write_excised_copy(
    source_path: &Path,
    out_path: &Path,
    mut spans: Vec<(u64, u64)>,
) -> Result<u64> {
    spans.sort_unstable();
    for pair in spans.windows(2) {
        if pair[0].1 > pair[1].0 {
            return Err(AppError::internal(format!(
                "overlapping removal spans: ({}, {}) and ({}, ...)",
                pair[0].0, pair[0].1, pair[1].0
            )));
        }
    }

    let (tmp_path, tmp_file) = create_temp_sibling(out_path)?;
    let compress_out = out_path
        .file_name()
        .is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().ends_with(".gz"));

    let write_res: Result<u64> = (|| {
        let (mut in_stream, _) = open_save_stream(source_path)?;
        let buf_writer = BufWriter::with_capacity(CHUNK, tmp_file);
        let mut out_writer = if compress_out {
            OutWriter::Gzip(GzEncoder::new(buf_writer, Compression::default()))
        } else {
            OutWriter::Plain(buf_writer)
        };

        let mut block = vec![0u8; CHUNK];
        let mut pos = 0u64;
        let mut span_idx = 0usize;
        let mut written = 0u64;
        loop {
            let n = in_stream.read(&mut block)?;
            if n == 0 {
                break;
            }
            let slice = &block[..n];
            let block_end = pos + n as u64;
            let mut cursor = pos;
            while span_idx < spans.len() && spans[span_idx].0 < block_end {
                let (s_start, s_end) = spans[span_idx];
                if s_end <= cursor {
                    span_idx += 1;
                    continue;
                }
                if s_start > cursor {
                    let piece = &slice[(cursor - pos) as usize..(s_start - pos) as usize];
                    out_writer.write_all(piece)?;
                    written += piece.len() as u64;
                }
                cursor = s_end.min(block_end);
                if s_end <= block_end {
                    span_idx += 1;
                } else {
                    break;
                }
            }
            if cursor < block_end {
                let tail = &slice[(cursor - pos) as usize..];
                out_writer.write_all(tail)?;
                written += tail.len() as u64;
            }
            pos = block_end;
        }
        // Explicitly finalize gzip trailer so CRC/EOF write errors never get swallowed in Drop.
        out_writer.finish()?;
        fs::rename(&tmp_path, out_path)?;
        Ok(written)
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res
}

pub fn prune_save(
    source_path: &Path,
    output_path: Option<&Path>,
    dry_run: bool,
    prune_player_faction: bool,
) -> Result<PruneResult> {
    if !source_path.is_file() {
        return Err(AppError::user(format!(
            "{}: no such file.",
            display_path(source_path)
        )));
    }
    let target = if dry_run {
        None
    } else {
        let t = match output_path {
            Some(p) => p.to_path_buf(),
            None => default_pruned_path(source_path),
        };
        let t_res = resolve_clean(&expand_user(&t.to_string_lossy()));
        let s_res = resolve_clean(&expand_user(&source_path.to_string_lossy()));
        if t_res == s_res {
            return Err(AppError::user(format!(
                "refusing to modify source save in place ({}). Pass a different --prune-out path.",
                display_path(source_path)
            )));
        }
        Some(t)
    };

    let started = Instant::now();
    let sha_before = sha256_of(source_path)?;

    let mut collector = Collector::new();
    let (xml_bytes_before, _) = feed_xml_pass(
        source_path,
        &mut CollectorWithPath {
            inner: &mut collector,
            path: source_path,
        },
    )?;

    let (token_to_candidates, forced_offsets) =
        apply_upfront_guards(&mut collector, prune_player_faction);

    if !token_to_candidates.is_empty() {
        let mut ref_scanner = RefScanner::new(
            &mut collector.candidates,
            &token_to_candidates,
            &forced_offsets,
        );
        let _ = feed_xml_pass(source_path, &mut ref_scanner)?;
    }

    let mut removal_spans = Vec::new();
    let mut retained_by_ref = IndexMap::new();
    let mut pruned_filth_ids = Vec::new();
    let mut pruned_dead_pawn_ids = Vec::new();
    let mut filth_candidates = 0u64;
    let mut dead_pawn_candidates = 0u64;
    let mut filth_retained = 0u64;
    let mut dead_pawns_retained = 0u64;

    for cand in &collector.candidates {
        match cand.kind {
            CandKind::Filth => filth_candidates += 1,
            CandKind::DeadPawn => dead_pawn_candidates += 1,
        }
        if !cand.reasons.is_empty() {
            match cand.kind {
                CandKind::Filth => filth_retained += 1,
                CandKind::DeadPawn => dead_pawns_retained += 1,
            }
            retained_by_ref.insert(cand.label_id(), cand.reasons.clone());
        } else {
            removal_spans.push((cand.start, cand.end));
            match cand.kind {
                CandKind::Filth => pruned_filth_ids.push(cand.primary_id.clone()),
                CandKind::DeadPawn => pruned_dead_pawn_ids.push(cand.primary_id.clone()),
            }
        }
    }

    let bytes_saved: u64 = removal_spans.iter().map(|(s, e)| e - s).sum();
    let xml_bytes_after = xml_bytes_before.saturating_sub(bytes_saved);
    let mut pruned_ids = pruned_filth_ids.clone();
    pruned_ids.extend(pruned_dead_pawn_ids.iter().cloned());

    let mut output_sha256 = String::new();
    let mut post_scan = None;
    if let Some(ref t) = target {
        let written = write_excised_copy(source_path, t, removal_spans)?;
        if written != xml_bytes_after {
            return Err(AppError::internal(format!(
                "pruned XML byte count mismatch: wrote {written}, expected {xml_bytes_after}"
            )));
        }
        let scanned = stream_scan(t)?;
        if scanned.xml_bytes != xml_bytes_after {
            return Err(AppError::internal(format!(
                "post-prune scan byte count mismatch: scanned {}, expected {xml_bytes_after}",
                scanned.xml_bytes
            )));
        }
        output_sha256 = sha256_of(t)?;
        post_scan = Some(scanned);
    }

    let sha_after = sha256_of(source_path)?;
    if sha_after != sha_before {
        return Err(AppError::internal(format!(
            "source save SHA-256 changed during prune ({sha_before} != {sha_after})"
        )));
    }

    Ok(PruneResult {
        source_path: source_path.to_path_buf(),
        output_path: target,
        dry_run,
        source_sha256_before: sha_before,
        source_sha256_after: sha_after,
        output_sha256,
        xml_bytes_before,
        xml_bytes_after,
        bytes_saved,
        filth_candidates,
        filth_pruned: pruned_filth_ids.len() as u64,
        filth_retained,
        dead_pawn_candidates,
        dead_pawns_pruned: pruned_dead_pawn_ids.len() as u64,
        dead_pawns_retained,
        pruned_ids,
        pruned_filth_ids,
        pruned_dead_pawn_ids,
        retained_by_ref,
        post_scan,
        elapsed_seconds: started.elapsed().as_secs_f64(),
    })
}

pub fn format_prune_lines(result: &PruneResult) -> Vec<String> {
    let mode = if result.dry_run {
        "dry-run (no file written)".to_string()
    } else {
        format!(
            "wrote {}",
            result
                .output_path
                .as_deref()
                .map(display_path)
                .unwrap_or_default()
        )
    };
    let pct = if result.xml_bytes_before > 0 {
        result.bytes_saved as f64 / result.xml_bytes_before as f64 * 100.0
    } else {
        0.0
    };
    let mut lines = vec![
        format!("prune ({mode})"),
        format!("  source          {}", display_path(&result.source_path)),
        format!(
            "  source sha256   {}... ({})",
            &result.source_sha256_before[..16.min(result.source_sha256_before.len())],
            if result.source_untouched() {
                "untouched"
            } else {
                "MODIFIED!"
            }
        ),
        format!(
            "  xml bytes       {} -> {} (-{} B, -{pct:.2}%)",
            commas_u64(result.xml_bytes_before),
            commas_u64(result.xml_bytes_after),
            commas_u64(result.bytes_saved)
        ),
        format!(
            "  filth           pruned {} / {} (retained {})",
            commas_u64(result.filth_pruned),
            commas_u64(result.filth_candidates),
            commas_u64(result.filth_retained)
        ),
        format!(
            "  dead worldpawns pruned {} / {} (retained {})",
            commas_u64(result.dead_pawns_pruned),
            commas_u64(result.dead_pawn_candidates),
            commas_u64(result.dead_pawns_retained)
        ),
    ];
    if !result.retained_by_ref.is_empty() {
        let mut counts: BTreeMap<&str, u64> = BTreeMap::new();
        for entries in result.retained_by_ref.values() {
            let key = entries
                .first()
                .map(|e| e.reason.as_str())
                .unwrap_or("unknown");
            *counts.entry(key).or_insert(0) += 1;
        }
        let breakdown: Vec<String> = counts
            .into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        lines.push(format!(
            "  retained proof  {} items ({})",
            commas_u64(result.retained_by_ref.len() as u64),
            breakdown.join(", ")
        ));
    }
    if let Some(post) = &result.post_scan {
        lines.push(format!(
            "  verified copy   valid XML ({} B, filth={}, dead pawns={})",
            commas_u64(post.xml_bytes),
            commas_u64(post.filth()),
            commas_u64(post.world_pawns_dead)
        ));
    }
    lines
}
