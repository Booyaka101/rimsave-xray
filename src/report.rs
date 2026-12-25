//! Self-contained HTML report and terminal summary formatter.

use std::collections::BTreeSet;
use std::path::Path;

use indexmap::IndexMap;

use crate::discover::vanilla_pack_name;
use crate::fmt::{commas_u64, display_path, html_escape, is_ascii_digits, mb, pct, size};
use crate::mods::{Attribution, VANILLA_LABEL};
use crate::rules::Finding;
use crate::scan::{sort_map_desc, ScanResult};
use crate::VERSION;

pub const TOP_DEFS: usize = 25;
pub const MAX_BAR: f64 = 100.0;

const STYLE: &str = r#"
:root { color-scheme: dark; }
* { box-sizing: border-box; }
body { font: 14px/1.45 "Segoe UI", system-ui, sans-serif; margin: 0;
       background: #14161a; color: #d7dce3; padding: 24px; }
h1 { font-size: 20px; margin: 0 0 4px; }
h2 { font-size: 15px; margin: 28px 0 8px; color: #9fb4d8;
     border-bottom: 1px solid #2a2f37; padding-bottom: 4px; }
.sub { color: #7d8694; margin: 0 0 16px; }
.grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(170px, 1fr));
        gap: 10px; margin: 14px 0; }
.card { background: #1c2027; border: 1px solid #2a2f37; border-radius: 8px; padding: 10px 12px; }
.card .k { color: #7d8694; font-size: 12px; }
.card .v { font-size: 17px; font-weight: 600; margin-top: 2px; }
.bar { background: #2a2f37; border-radius: 4px; height: 12px; overflow: hidden; }
.bar > i { display: block; height: 100%; background: #4d82c4; }
.bar.warn > i { background: #c46a4d; }
table { border-collapse: collapse; width: 100%; font-size: 13px; }
th, td { text-align: left; padding: 5px 8px; border-bottom: 1px solid #23272f; }
th { color: #9fb4d8; font-weight: 600; white-space: nowrap; }
td.n, th.n { text-align: right; white-space: nowrap; }
tr:hover td { background: #1c2027; }
.muted { color: #7d8694; }
.mono { font-family: Consolas, monospace; font-size: 12px; }
.sha { word-break: break-all; }
.ok { color: #7dba6a; }
.rule { background: #1c2027; border: 1px solid #2a2f37; border-left: 4px solid #4d82c4;
        border-radius: 6px; padding: 8px 12px; margin: 8px 0; }
.rule.high { border-left-color: #c4574d; }
.rule.medium { border-left-color: #c49a4d; }
.rule.info { border-left-color: #4d82c4; }
.rule .sev { font-size: 11px; text-transform: uppercase; letter-spacing: 0.6px; }
.rule.high .sev { color: #e07b6d; }
.rule.medium .sev { color: #d8b46a; }
.rule.info .sev { color: #7fa8dd; }
footer { margin-top: 30px; color: #59626e; font-size: 12px; }
"#;

fn mod_label(attribution: &Attribution, def_name: &str) -> String {
    let Some(&idx) = attribution.by_def.get(def_name) else {
        return "unattributed (def not in any installed mod)".to_string();
    };
    let m = &attribution.mods[idx];
    if vanilla_pack_name(&m.package_id).is_some() {
        return VANILLA_LABEL.to_string();
    }
    if m.name.is_empty() {
        m.package_id.clone()
    } else {
        m.name.clone()
    }
}

pub fn top_section(result: &ScanResult) -> (String, u64) {
    let mut ranked: Vec<(&String, &u64)> = result.sections.iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(a.1));
    ranked
        .first()
        .map(|(k, v)| ((*k).clone(), **v))
        .unwrap_or_else(|| ("(none)".to_string(), 0))
}

pub fn top_mod(attribution: &Attribution) -> (String, u64) {
    let mut ranked = attribution.mods.iter().collect::<Vec<_>>();
    ranked.sort_by_key(|a| std::cmp::Reverse(a.bytes));
    if let Some(m) = ranked.first() {
        if m.bytes > 0 {
            return (m.label(), m.bytes);
        }
    }
    ("(none attributed)".to_string(), 0)
}

pub fn summary_lines(
    result: &ScanResult,
    attribution: &Attribution,
    findings: &[Finding],
    report_path: Option<&Path>,
) -> Vec<String> {
    let (section_name, section_bytes) = top_section(result);
    let (mod_name, mod_bytes) = top_mod(attribution);
    let gz_note = if result.compressed {
        format!(" (gzip; {} of XML inside)", mb(result.xml_bytes as f64))
    } else {
        String::new()
    };
    let gv = if result.game_version.is_empty() {
        "(not found)"
    } else {
        &result.game_version
    };
    let ticks = if result.ticks_game.is_empty() {
        "?"
    } else {
        &result.ticks_game
    };

    let mut lines = vec![
        format!("save        {}", display_path(&result.path)),
        format!("file size   {}{gz_note}", mb(result.file_size as f64)),
        format!("gameVersion {gv}   ticks {ticks}"),
        format!("mods        {} in the save's load order", result.mods.len()),
        format!(
            "sections    {section_name} is the biggest at {} ({} of the save)",
            mb(section_bytes as f64),
            pct(section_bytes as f64, result.xml_bytes as f64)
        ),
        format!(
            "top mod     {mod_name} - {} ({})",
            mb(mod_bytes as f64),
            pct(mod_bytes as f64, result.xml_bytes as f64)
        ),
        format!(
            "world pawns {} tracked ({} alive, {} dead)",
            result.world_pawns_total(),
            result.world_pawns_alive,
            result.world_pawns_dead
        ),
        format!(
            "map things  {} on {} map(s): {} floor items, {} filth, {} corpses",
            result.map_things(),
            result.maps.len(),
            result.floor_items(),
            result.filth(),
            result.corpses()
        ),
    ];

    let mut ranked: Vec<_> = attribution.mods.iter().filter(|m| m.bytes > 0).collect();
    ranked.sort_by_key(|a| std::cmp::Reverse(a.bytes));
    if ranked.len() > 1 {
        let joined: Vec<String> = ranked
            .iter()
            .take(3)
            .map(|m| {
                format!(
                    "{} {} ({})",
                    m.label(),
                    size(m.bytes as f64),
                    pct(m.bytes as f64, result.xml_bytes as f64)
                )
            })
            .collect();
        lines.push(format!("mods by bytes {}", joined.join(", ")));
    }
    if attribution.unattributed_defs > 0 {
        lines.push(format!(
            "unattributed {} defs ({}) no installed mod defines",
            attribution.unattributed_defs,
            size(attribution.unattributed_bytes as f64)
        ));
    }

    let mut unmapped: Vec<_> = result.unmapped_blocks.iter().collect();
    unmapped.sort_by(|a, b| b.1[1].cmp(&a.1[1]));
    for (name, [count, byte_count]) in unmapped {
        lines.push(format!(
            "new in 1.7  {name} - {count} block(s), {} - not yet mapped; its bytes still count in the sections above",
            size(*byte_count as f64)
        ));
    }

    if !findings.is_empty() {
        lines.push(String::new());
        lines.push("fix list:".to_string());
        for f in findings {
            let mark = match f.severity {
                "high" => "!",
                "medium" => "-",
                _ => " ",
            };
            lines.push(format!(" [{mark}] {}", f.message));
        }
    }

    lines.push(String::new());
    lines.push(format!(
        "read-only   SHA-256 before {}",
        result.sha256_before
    ));
    let changed = if result.read_only_ok() {
        ""
    } else {
        "  CHANGED - the save was modified!"
    };
    lines.push(format!(
        "            SHA-256 after  {}{changed}",
        result.sha256_after
    ));
    if let Some(rp) = report_path {
        lines.push(format!("report      {}", display_path(rp)));
    }
    lines
}

fn bar(value: u64, total: u64, warn: bool) -> String {
    let width = if total > 0 {
        MAX_BAR.min((value as f64 / total as f64) * 100.0)
    } else {
        0.0
    };
    let cls = if warn { " warn" } else { "" };
    format!(r#"<div class="bar{cls}"><i style="width:{width:.1}%"></i></div>"#)
}

fn section_rows(result: &ScanResult) -> String {
    let total = result.xml_bytes;
    let mut ranked: Vec<_> = result.sections.iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(a.1));
    let mut out = String::new();
    for (name, &byte_count) in ranked {
        let warn = name == "maps" && (byte_count as f64) > (total as f64) * 0.6;
        out.push_str(&format!(
            r#"<tr><td>{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td>{}</td></tr>"#,
            html_escape(name),
            commas_u64(byte_count),
            mb(byte_count as f64),
            pct(byte_count as f64, total as f64),
            bar(byte_count, total, warn)
        ));
    }
    out
}

fn unmapped_html(result: &ScanResult) -> String {
    if result.unmapped_blocks.is_empty() {
        return String::new();
    }
    let total = result.xml_bytes;
    let mut ranked: Vec<_> = result.unmapped_blocks.iter().collect();
    ranked.sort_by(|a, b| b.1[1].cmp(&a.1[1]));
    let mut rows = String::new();
    for (name, [count, byte_count]) in ranked {
        rows.push_str(&format!(
            r#"<tr><td class='mono'>{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td>{}</td></tr>"#,
            html_escape(name),
            commas_u64(*count),
            commas_u64(*byte_count),
            mb(*byte_count as f64),
            pct(*byte_count as f64, total as f64),
            bar(*byte_count, total, false)
        ));
    }
    format!(
        "\n<h2>New in 1.7 - not yet mapped</h2>\n<table><tr><th>block</th><th class=\"n\">count</th><th class=\"n\">bytes</th><th class=\"n\"></th><th class=\"n\">share</th><th style=\"width:22%\"></th></tr>\n{rows}</table>\n<p class=\"muted\">Structural blocks this scanner's vocabulary (measured on saves back to 1.3) does not contain. Their bytes are counted in the sections above; mappings may extend as 1.7 stabilizes.</p>"
    )
}

fn maps_rows(result: &ScanResult) -> String {
    let mut out = String::new();
    for m in &result.maps {
        out.push_str(&format!(
            r#"<tr><td>map #{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td></tr>"#,
            m.index + 1,
            mb(m.bytes() as f64),
            commas_u64(m.things),
            commas_u64(m.pawns),
            commas_u64(m.items),
            commas_u64(m.filth),
            commas_u64(m.corpses)
        ));
    }
    out
}

fn defs_rows(result: &ScanResult, attribution: &Attribution) -> String {
    let total = result.xml_bytes;
    let mut ranked: Vec<_> = result.def_bytes.iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(a.1));
    let mut out = String::new();
    for (def_name, &byte_count) in ranked.into_iter().take(TOP_DEFS) {
        let count = result.def_counts.get(def_name).copied().unwrap_or(0);
        out.push_str(&format!(
            r#"<tr><td class='mono'>{}</td><td>{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td>{}</td></tr>"#,
            html_escape(def_name),
            html_escape(&mod_label(attribution, def_name)),
            commas_u64(count),
            commas_u64(byte_count),
            mb(byte_count as f64),
            pct(byte_count as f64, total as f64),
            bar(byte_count, total, false)
        ));
    }
    out
}

fn mods_rows(result: &ScanResult, attribution: &Attribution) -> String {
    let total = result.xml_bytes;
    let mut ranked: Vec<_> = attribution.mods.iter().collect();
    ranked.sort_by(|a, b| {
        b.bytes
            .cmp(&a.bytes)
            .then_with(|| a.label().cmp(&b.label()))
    });
    let mut out = String::new();
    let mut missing = 0u64;
    for m in ranked {
        if !m.installed {
            missing += 1;
            continue;
        }
        out.push_str(&format!(
            r#"<tr><td>{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td>{}</td></tr>"#,
            html_escape(&m.label()),
            commas_u64(m.def_count),
            commas_u64(m.thing_count),
            mb(m.bytes as f64),
            pct(m.bytes as f64, total as f64),
            bar(m.bytes, total, false)
        ));
    }
    if missing > 0 {
        out.push_str(&format!(
            "<tr><td class='muted'>{missing} mods in the save are not installed (unattributed: mod folder not found)</td><td class='n muted'>-</td><td class='n muted'>-</td><td class='n muted'>-</td><td class='n muted'>-</td><td></td></tr>"
        ));
    }
    if attribution.unattributed_bytes > 0 {
        out.push_str(&format!(
            "<tr><td class='muted'>defs no installed mod defines ({} defs)</td><td class='n muted'>-</td><td class='n muted'>-</td><td class=\"n\">{}</td><td class=\"n\">{}</td><td>{}</td></tr>",
            attribution.unattributed_defs,
            mb(attribution.unattributed_bytes as f64),
            pct(attribution.unattributed_bytes as f64, total as f64),
            bar(attribution.unattributed_bytes, total, false)
        ));
    }
    out
}

fn components_rows(result: &ScanResult) -> String {
    let total = result.xml_bytes;
    let mut ranked: Vec<_> = result.component_bytes.iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(a.1));
    let mut out = String::new();
    for (cls, &byte_count) in ranked.iter().take(15) {
        let count = result.components_by_class.get(*cls).copied().unwrap_or(0);
        out.push_str(&format!(
            r#"<tr><td class='mono'>{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td>{}</td></tr>"#,
            html_escape(cls),
            commas_u64(count),
            mb(byte_count as f64),
            pct(byte_count as f64, total as f64),
            bar(byte_count, total, false)
        ));
    }
    if result.component_bytes.len() > 15 {
        let total_count: u64 = result.components_by_class.values().sum();
        out.push_str(&format!(
            "<tr><td class='muted'>... {} more</td><td class='n muted'>{} total</td><td class='n muted'>-</td><td class='n muted'>-</td><td></td></tr>",
            result.component_bytes.len() - 15,
            commas_u64(total_count)
        ));
    }
    out
}

fn counter_rows(counter: &IndexMap<String, u64>, limit: usize) -> String {
    let mut out = String::new();
    for (name, &count) in counter.iter().take(limit) {
        out.push_str(&format!(
            r#"<tr><td class='mono'>{}</td><td class="n">{}</td></tr>"#,
            html_escape(name),
            commas_u64(count)
        ));
    }
    if counter.len() > limit {
        let total: u64 = counter.values().sum();
        out.push_str(&format!(
            "<tr><td class='muted'>... {} more</td><td class=\"n muted\">{} total</td></tr>",
            counter.len() - limit,
            commas_u64(total)
        ));
    }
    out
}

pub fn build_html(result: &ScanResult, attribution: &Attribution, findings: &[Finding]) -> String {
    let file_name = result
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| display_path(&result.path));
    let mods_installed = attribution.mods.iter().filter(|m| m.installed).count();
    let (section_name, section_bytes) = top_section(result);
    let (mod_name, mod_bytes) = top_mod(attribution);
    let sha_note = if result.read_only_ok() {
        "unchanged - the save was only read"
    } else {
        "CHANGED - the save was modified during the scan!"
    };
    let sha_class = if result.read_only_ok() { "ok" } else { "" };
    let rules_html = if findings.is_empty() {
        r#"<div class="rule info"><span class="sev">clear</span> - no rule fired; nothing above a threshold.</div>"#.to_string()
    } else {
        let mut s = String::new();
        for f in findings {
            s.push_str(&format!(
                r#"<div class="rule {}"><span class="sev">{}</span> - {}"#,
                f.severity,
                f.severity,
                html_escape(&f.message)
            ));
            if !f.detail.is_empty() {
                s.push_str(&format!(
                    r#"<div class="muted">{}</div>"#,
                    html_escape(&f.detail)
                ));
            }
            s.push_str("</div>");
        }
        s
    };

    let (ticks, year_text) = if is_ascii_digits(&result.ticks_game) {
        let t = result.ticks_game.parse::<u64>().unwrap_or(0);
        (commas_u64(t), format!("~year {}", 5500 + t / 3_600_000))
    } else if result.ticks_game.is_empty() {
        ("?".to_string(), String::new())
    } else {
        (result.ticks_game.clone(), String::new())
    };

    let mut factions: BTreeSet<&str> = BTreeSet::new();
    for k in result.world_pawns_by_faction.keys() {
        factions.insert(k.as_str());
    }
    for k in result.dead_pawns_by_faction.keys() {
        factions.insert(k.as_str());
    }
    let mut faction_rows = String::new();
    for f in factions {
        let label = if f.is_empty() { "(none)" } else { f };
        let you = if f == result.player_faction_id {
            " <span class='muted'>(you)</span>"
        } else {
            ""
        };
        let alive = result.world_pawns_by_faction.get(f).copied().unwrap_or(0);
        let dead = result.dead_pawns_by_faction.get(f).copied().unwrap_or(0);
        let app = result
            .world_pawn_apparel_by_faction
            .get(f)
            .copied()
            .unwrap_or(0);
        faction_rows.push_str(&format!(
            "<tr><td class='mono'>{}{you}</td><td class='n'>{}</td><td class='n'>{}</td><td class='n'>{}</td></tr>",
            html_escape(label),
            commas_u64(alive),
            commas_u64(dead),
            commas_u64(app)
        ));
    }

    let gv = if result.game_version.is_empty() {
        "?"
    } else {
        &result.game_version
    };
    let pf_id = if result.player_faction_id.is_empty() {
        "not identified"
    } else {
        &result.player_faction_id
    };
    let pf_def = if result.player_faction_def.is_empty() {
        "?"
    } else {
        &result.player_faction_def
    };

    let things_sorted = sort_map_desc(&result.things_by_class);
    let comps_sorted = sort_map_desc(&result.thing_comps);
    let desigs_sorted = sort_map_desc(&result.designations);

    format!(
        "<!DOCTYPE html>\n\
<html lang=\"en\"><head><meta charset=\"utf-8\">\n\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
<title>rimsave-xray &middot; {esc_name}</title>\n\
<style>{STYLE}</style></head><body>\n\
<h1>rimsave-xray - {esc_name}</h1>\n\
<p class=\"sub\">every byte and every lag-driving count in this save, by section and by mod.\n\
Scan took {scan_s:.1} s; attribution of mods took {attr_s:.1} s.</p>\n\
\n\
<div class=\"grid\">\n\
<div class=\"card\"><div class=\"k\">file size</div><div class=\"v\">{fsize}</div></div>\n\
<div class=\"card\"><div class=\"k\">XML inside</div><div class=\"v\">{xml_mb}</div></div>\n\
<div class=\"card\"><div class=\"k\">gameVersion</div><div class=\"v\">{esc_gv}</div></div>\n\
<div class=\"card\"><div class=\"k\">mods in save</div><div class=\"v\">{mod_cnt}\n\
\x20<span class=\"muted\" style=\"font-size:12px\">({mods_installed} found installed)</span></div></div>\n\
<div class=\"card\"><div class=\"k\">ticks played</div><div class=\"v\">{ticks}</div>\n\
\x20<div class=\"k\">{year_text}</div></div>\n\
<div class=\"card\"><div class=\"k\">biggest section</div><div class=\"v\">{esc_sec}</div>\n\
\x20<div class=\"k\">{sec_mb} &middot; {sec_pct}</div></div>\n\
<div class=\"card\"><div class=\"k\">top byte-owning mod</div><div class=\"v\">{esc_top_mod}</div>\n\
\x20<div class=\"k\">{top_mod_mb} &middot; {top_mod_pct}</div></div>\n\
</div>\n\
\n\
<h2>Read-only proof</h2>\n\
<p class=\"mono sha\">SHA-256 before scan: {sha_before}<br>\n\
SHA-256 after scan:&nbsp; {sha_after}\n\
<span class=\"{sha_class}\">- {sha_note}</span></p>\n\
\n\
<h2>Where the bytes are, by section</h2>\n\
<table><tr><th>section</th><th class=\"n\">bytes</th><th class=\"n\"></th><th class=\"n\">share</th><th style=\"width:34%\"></th></tr>\n\
{sec_rows}</table>\n\
<p class=\"muted\">\"game\" is the part before &lt;world&gt;; the world and every map are counted separately.</p>\n\
{unmapped}\n\
<h2>Maps</h2>\n\
<table><tr><th>map</th><th class=\"n\">bytes</th><th class=\"n\">things</th><th class=\"n\">pawns</th>\n\
<th class=\"n\">floor items</th><th class=\"n\">filth</th><th class=\"n\">corpses</th></tr>\n\
{map_rows}</table>\n\
\n\
<h2>Top {TOP_DEFS} defs by bytes</h2>\n\
<table><tr><th>def</th><th>mod</th><th class=\"n\">count</th><th class=\"n\">bytes</th>\n\
<th class=\"n\"></th><th class=\"n\">share</th><th style=\"width:22%\"></th></tr>\n\
{def_rows}</table>\n\
<p class=\"muted\">Bytes of a thing include everything nested inside it; world pawns are counted\n\
under their own def (e.g. Human). {unattr_defs} defs\n\
({unattr_mb}) could not be attributed.</p>\n\
\n\
<h2>Mods by bytes owned</h2>\n\
<table><tr><th>mod (load order as saved)</th><th class=\"n\">defs</th><th class=\"n\">things in save</th>\n\
<th class=\"n\">bytes</th><th class=\"n\">share</th><th style=\"width:22%\"></th></tr>\n\
{mod_rows}</table>\n\
\n\
<h2>Fix list (ranked)</h2>\n\
{rules_html}\n\
\n\
<h2>World pawns</h2>\n\
<table><tr><th>faction</th><th class=\"n\">alive</th><th class=\"n\">dead</th><th class=\"n\">apparel worn</th></tr>\n\
{faction_rows}\n\
</table>\n\
<p class=\"muted\">Player faction: <span class=\"mono\">{esc_pf_id}</span>\n\
(def {esc_pf_def}); {wp_forced} pawn references are\n\
forcefully kept as world pawns; dead world pawns wear {dead_app} apparel items;\n\
their inventories hold {wp_inv} items.</p>\n\
\n\
<h2>Things by Class</h2>\n\
<table><tr><th>Class</th><th class=\"n\">count</th></tr>{things_rows}</table>\n\
\n\
<h2>Thing comps by Class</h2>\n\
<table><tr><th>comp Class</th><th class=\"n\">count</th></tr>{thing_comps_rows}</table>\n\
\n\
<h2>Components by Class (game, world and map)</h2>\n\
<table><tr><th>component Class</th><th class=\"n\">count</th><th class=\"n\">bytes</th>\n\
<th class=\"n\">share</th><th style=\"width:22%\"></th></tr>\n\
{comp_rows}</table>\n\
<p class=\"muted\">Components hold a mod's save data that is not things: the Class\n\
namespace usually names the mod (PipeSystem.*, Convergence.*).</p>\n\
\n\
<h2>Designations</h2>\n\
<table><tr><th>designation</th><th class=\"n\">count</th></tr>{desig_rows}</table>\n\
\n\
<footer>rimsave-xray {VERSION} &middot; read-only &middot; {esc_full_path} &middot;\n\
scanned {scan_s:.1} s</footer>\n\
</body></html>",
        esc_name = html_escape(&file_name),
        scan_s = result.parse_seconds,
        attr_s = attribution.scan_seconds,
        fsize = mb(result.file_size as f64),
        xml_mb = mb(result.xml_bytes as f64),
        esc_gv = html_escape(gv),
        mod_cnt = result.mods.len(),
        sec_mb = mb(section_bytes as f64),
        sec_pct = pct(section_bytes as f64, result.xml_bytes as f64),
        esc_sec = html_escape(&section_name),
        esc_top_mod = html_escape(&mod_name),
        top_mod_mb = mb(mod_bytes as f64),
        top_mod_pct = pct(mod_bytes as f64, result.xml_bytes as f64),
        sha_before = result.sha256_before,
        sha_after = result.sha256_after,
        sec_rows = section_rows(result),
        unmapped = unmapped_html(result),
        map_rows = maps_rows(result),
        def_rows = defs_rows(result, attribution),
        unattr_defs = attribution.unattributed_defs,
        unattr_mb = mb(attribution.unattributed_bytes as f64),
        mod_rows = mods_rows(result, attribution),
        esc_pf_id = html_escape(pf_id),
        esc_pf_def = html_escape(pf_def),
        wp_forced = result.world_pawns_forced,
        dead_app = result.dead_pawn_apparel,
        wp_inv = result.world_pawn_inventory_items,
        things_rows = counter_rows(&things_sorted, 15),
        thing_comps_rows = counter_rows(&comps_sorted, 15),
        comp_rows = components_rows(result),
        desig_rows = counter_rows(&desigs_sorted, 15),
        esc_full_path = html_escape(&display_path(&result.path)),
    )
}
