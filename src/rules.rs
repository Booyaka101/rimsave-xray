//! The seed diagnostic rules; every message prints the counted numbers it fired on.

use serde::Serialize;

use crate::discover::vanilla_pack_name;
use crate::fmt::mb;
use crate::mods::Attribution;
use crate::scan::ScanResult;

pub const WORLD_PAWN_LIMIT: u64 = 800;
pub const FLOOR_ITEM_LIMIT: u64 = 20_000;
pub const FILTH_LIMIT: u64 = 5_000;
pub const DEAD_APPAREL_LIMIT: u64 = 2_000;
pub const MOD_SHARE_LIMIT: f64 = 0.15;
pub const COMPONENT_SHARE_LIMIT: f64 = 0.03;
pub const FILE_SIZE_LIMIT: u64 = 150 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub rule: &'static str,
    pub severity: &'static str,
    pub message: String,
    pub detail: String,
}

pub fn world_pawns_rule(result: &ScanResult) -> Option<Finding> {
    let player = result.player_faction_id.as_str();
    let non_player: u64 = result
        .world_pawns_by_faction
        .iter()
        .filter(|(faction, _)| faction.as_str() != player)
        .map(|(_, &count)| count)
        .sum();
    let non_player_dead: u64 = result
        .dead_pawns_by_faction
        .iter()
        .filter(|(faction, _)| faction.as_str() != player)
        .map(|(_, &count)| count)
        .sum();
    let player_apparel = result
        .world_pawn_apparel_by_faction
        .get(player)
        .copied()
        .unwrap_or(0);
    let non_player_apparel = result.world_pawn_apparel.saturating_sub(player_apparel);
    let player_count = result
        .world_pawns_by_faction
        .get(player)
        .copied()
        .unwrap_or(0);

    if non_player > WORLD_PAWN_LIMIT {
        let pf_label = if player.is_empty() {
            "not identified"
        } else {
            player
        };
        return Some(Finding {
            rule: "world-pawns",
            severity: "high",
            message: format!(
                "{non_player} world pawns still tracked ({non_player_dead} dead, {non_player_apparel} apparel items in their inventories); every one costs ticks. Fix: dev mode Clean up world pawns, or enable your culling mod's option."
            ),
            detail: format!(
                "{player_count} of the tracked pawns are yours (faction {pf_label}); dead pawns wear {} apparel items in total.",
                result.dead_pawn_apparel
            ),
        });
    }
    if non_player == 0 && result.world_pawns_total() == 0 {
        return None;
    }
    Some(Finding {
        rule: "world-pawns",
        severity: "info",
        message: format!(
            "{non_player} world pawns still tracked ({non_player_dead} dead, {non_player_apparel} apparel items in their inventories) - within the {WORLD_PAWN_LIMIT} rule threshold."
        ),
        detail: String::new(),
    })
}

pub fn floor_items_rule(result: &ScanResult) -> Option<Finding> {
    let items = result.floor_items();
    if items <= FLOOR_ITEM_LIMIT {
        return None;
    }
    Some(Finding {
        rule: "floor-items",
        severity: "high",
        message: format!(
            "{items} items lie on your maps (over {FLOOR_ITEM_LIMIT}); every one is checked by hauling jobs and save size. Fix: consolidate into stockpiles or sell them."
        ),
        detail: String::new(),
    })
}

pub fn filth_rule(result: &ScanResult) -> Option<Finding> {
    let filth = result.filth();
    if filth <= FILTH_LIMIT {
        return None;
    }
    Some(Finding {
        rule: "filth",
        severity: "medium",
        message: format!(
            "{filth} filth things on your maps (over {FILTH_LIMIT}); filth re-checks on weather and time ticks. Fix: clean it, or use a filth-clearing mod."
        ),
        detail: String::new(),
    })
}

pub fn apparel_on_corpses_rule(result: &ScanResult) -> Option<Finding> {
    let apparel = result.dead_pawn_apparel;
    if apparel <= DEAD_APPAREL_LIMIT {
        return None;
    }
    Some(Finding {
        rule: "apparel-on-corpses",
        severity: "medium",
        message: format!(
            "{apparel} apparel items on dead pawns (over {DEAD_APPAREL_LIMIT}); stripping or destroying corpses frees save bytes and world-pawn tracking. Fix: dev mode Strip world pawns / Clean up world pawns."
        ),
        detail: String::new(),
    })
}

pub fn mod_bytes_rule(result: &ScanResult, attribution: &Attribution) -> Vec<Finding> {
    let total = result.xml_bytes;
    let mut findings = Vec::new();
    if total == 0 {
        return findings;
    }
    for m in &attribution.mods {
        if m.bytes == 0 {
            continue;
        }
        let share = m.bytes as f64 / total as f64;
        if share > MOD_SHARE_LIMIT {
            let (display, vanilla_suffix) = if let Some(pack) = vanilla_pack_name(&m.package_id) {
                (format!("Vanilla ({pack})"), " (vanilla content)")
            } else {
                let d = if m.name.is_empty() {
                    m.package_id.clone()
                } else {
                    m.name.clone()
                };
                (d, "")
            };
            findings.push(Finding {
                rule: "save-bytes-by-mod",
                severity: "high",
                message: format!(
                    "Mod {display} owns {} ({:.1}% of the save){vanilla_suffix}.",
                    mb(m.bytes as f64),
                    share * 100.0
                ),
                detail: format!(
                    "{} things of {} defs defined by it.",
                    m.thing_count, m.def_count
                ),
            });
        }
    }
    findings
}

pub fn component_share_rule(result: &ScanResult) -> Option<Finding> {
    let total = result.xml_bytes;
    if total == 0 {
        return None;
    }
    let (cls, &byte_count) = result.component_bytes.iter().max_by_key(|(_, &b)| b)?;
    if (byte_count as f64 / total as f64) <= COMPONENT_SHARE_LIMIT {
        return None;
    }
    let count = result.components_by_class.get(cls).copied().unwrap_or(0);
    let detail = if count == 1 {
        format!("one {cls} instance")
    } else {
        format!("{count} instances of {cls}.")
    };
    Some(Finding {
        rule: "component-bytes",
        severity: "medium",
        message: format!(
            "Component {cls} holds {} ({:.1}% of the save), outside every thing counter. Fix: check that mod's settings for logs or histories it keeps forever.",
            mb(byte_count as f64),
            byte_count as f64 / total as f64 * 100.0
        ),
        detail,
    })
}

pub fn autosave_size_rule(result: &ScanResult) -> Option<Finding> {
    let size = result.file_size;
    if size <= FILE_SIZE_LIMIT {
        return None;
    }
    Some(Finding {
        rule: "autosave-size",
        severity: "medium",
        message: format!(
            "{} save file (over 150 MB); loading takes longer and every autosave hitches the game for the whole write. The counters above show where the bytes are.",
            mb(size as f64)
        ),
        detail: String::new(),
    })
}

fn severity_order(sev: &str) -> u8 {
    match sev {
        "high" => 0,
        "medium" => 1,
        _ => 2,
    }
}

pub fn evaluate(result: &ScanResult, attribution: &Attribution) -> Vec<Finding> {
    let mut findings = Vec::new();
    for f in [
        world_pawns_rule(result),
        floor_items_rule(result),
        filth_rule(result),
        apparel_on_corpses_rule(result),
        component_share_rule(result),
        autosave_size_rule(result),
    ]
    .into_iter()
    .flatten()
    {
        findings.push(f);
    }
    findings.extend(mod_bytes_rule(result, attribution));
    findings.sort_by(|a, b| {
        severity_order(a.severity)
            .cmp(&severity_order(b.severity))
            .then_with(|| b.message.chars().count().cmp(&a.message.chars().count()))
    });
    findings
}
