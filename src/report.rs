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
:root {
  color-scheme: light;

  --bg: #f8f8f9;
  --surface: #ffffff;
  --surface-2: #ffffff;
  --surface-subtle: #f1f1f3;
  --surface-hover: #e8e8ec;
  --border: rgba(15, 15, 20, 0.08);
  --border-strong: rgba(15, 15, 20, 0.16);
  --ink: #111113;
  --ink-2: #52525b;
  --ink-3: #71717a;

  --accent: #d94e2a;
  --accent-hover: #c2411f;
  --accent-soft: rgba(217, 78, 42, 0.10);
  --accent-ink: #9f3216;
  --on-accent: #ffffff;

  --forest: #15803d;
  --forest-soft: rgba(21, 128, 61, 0.10);
  --forest-ink: #14532d;

  --ochre: #b45309;
  --ochre-soft: rgba(180, 83, 9, 0.11);
  --ochre-ink: #78350f;

  --crimson: #dc2626;
  --crimson-soft: rgba(220, 38, 38, 0.10);
  --crimson-ink: #991b1b;

  --steel: #0369a1;
  --steel-soft: rgba(3, 105, 161, 0.10);
  --steel-ink: #0c4a6e;

  --pause: #52525b;
  --pause-soft: #f1f1f3;
  --pause-ink: #27272a;

  --shadow-sm: 0 1px 2px rgba(15, 15, 20, 0.05);
  --shadow-md: 0 10px 28px rgba(15, 15, 20, 0.10);
  --radius-sm: 6px;
  --radius: 10px;
  --topbar-h: 46px;
  --font-ui: system-ui, -apple-system, "Segoe UI", Roboto, sans-serif;
  --font-prose: ui-serif, Georgia, "Iowan Old Style", Cambria, serif;
  --font-mono: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;

  accent-color: var(--accent);
}

@media (prefers-color-scheme: dark) {
  :root:not([data-theme="light"]) {
    color-scheme: dark;

    --bg: #0c0c0d;
    --surface: #131315;
    --surface-2: #1a1a1d;
    --surface-subtle: #1f1f23;
    --surface-hover: #27272c;
    --border: rgba(255, 255, 255, 0.08);
    --border-strong: rgba(255, 255, 255, 0.15);
    --ink: #f4f4f6;
    --ink-2: #a1a1aa;
    --ink-3: #7c7c86;

    --accent: #f06a43;
    --accent-hover: #f5805d;
    --accent-soft: rgba(240, 106, 67, 0.14);
    --accent-ink: #ffb39b;
    --on-accent: #0c0c0d;

    --forest: #34d399;
    --forest-soft: rgba(52, 211, 153, 0.13);
    --forest-ink: #a7f3d0;

    --ochre: #fbbf24;
    --ochre-soft: rgba(251, 191, 36, 0.14);
    --ochre-ink: #fde68a;

    --crimson: #f87171;
    --crimson-soft: rgba(248, 113, 113, 0.14);
    --crimson-ink: #fecaca;

    --steel: #60a5fa;
    --steel-soft: rgba(96, 165, 250, 0.14);
    --steel-ink: #bfdbfe;

    --pause: #a1a1aa;
    --pause-soft: #1f1f23;
    --pause-ink: #d4d4d8;

    --shadow-sm: 0 1px 2px rgba(0, 0, 0, 0.35), 0 1px 0 rgba(255, 255, 255, 0.04) inset;
    --shadow-md: 0 12px 32px rgba(0, 0, 0, 0.50);
  }
}

html[data-theme="dark"] {
  color-scheme: dark;

  --bg: #0c0c0d;
  --surface: #131315;
  --surface-2: #1a1a1d;
  --surface-subtle: #1f1f23;
  --surface-hover: #27272c;
  --border: rgba(255, 255, 255, 0.08);
  --border-strong: rgba(255, 255, 255, 0.15);
  --ink: #f4f4f6;
  --ink-2: #a1a1aa;
  --ink-3: #7c7c86;

  --accent: #f06a43;
  --accent-hover: #f5805d;
  --accent-soft: rgba(240, 106, 67, 0.14);
  --accent-ink: #ffb39b;
  --on-accent: #0c0c0d;

  --forest: #34d399;
  --forest-soft: rgba(52, 211, 153, 0.13);
  --forest-ink: #a7f3d0;

  --ochre: #fbbf24;
  --ochre-soft: rgba(251, 191, 36, 0.14);
  --ochre-ink: #fde68a;

  --crimson: #f87171;
  --crimson-soft: rgba(248, 113, 113, 0.14);
  --crimson-ink: #fecaca;

  --steel: #60a5fa;
  --steel-soft: rgba(96, 165, 250, 0.14);
  --steel-ink: #bfdbfe;

  --pause: #a1a1aa;
  --pause-soft: #1f1f23;
  --pause-ink: #d4d4d8;

  --shadow-sm: 0 1px 2px rgba(0, 0, 0, 0.35), 0 1px 0 rgba(255, 255, 255, 0.04) inset;
  --shadow-md: 0 12px 32px rgba(0, 0, 0, 0.50);
}

* { box-sizing: border-box; }
html, body { margin: 0; padding: 0; }
html { scroll-padding-top: 96px; }
body {
  font: 13.5px/1.45 var(--font-ui);
  background: var(--bg);
  color: var(--ink);
  -webkit-font-smoothing: antialiased;
}
button, input { font: inherit; color: inherit; }
:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
.hidden { display: none !important; }
.mono { font-family: var(--font-mono); font-variant-numeric: tabular-nums; font-size: 12px; }
.muted { color: var(--ink-3); }
.ok { color: var(--forest-ink); }
.err { color: var(--crimson-ink); }
.sha { word-break: break-all; }

/* Sticky Shell A Header */
.radar-header {
  position: sticky;
  top: 0;
  z-index: 30;
  background: var(--surface);
  border-bottom: 1px solid var(--border);
}
.topbar {
  height: var(--topbar-h);
  display: grid;
  grid-template-columns: 1fr auto 1fr;
  align-items: center;
  padding: 0 16px;
  gap: 10px;
}
.topbar-left {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}
.brand-mark { display: block; width: 16px; height: 16px; color: var(--ink); flex-shrink: 0; }
.brand-name {
  font-size: 14.5px;
  font-weight: 650;
  letter-spacing: -0.025em;
  color: var(--ink);
  line-height: 1;
  white-space: nowrap;
}
.brand-sep { color: var(--border-strong); font-family: var(--font-mono); font-size: 11px; }
.brand-sub {
  font-family: var(--font-mono);
  font-size: 10.5px;
  font-weight: 600;
  letter-spacing: 0.1em;
  text-transform: uppercase;
  color: var(--ink-3);
  white-space: nowrap;
}
.brand-ver {
  font-family: var(--font-mono);
  font-variant-numeric: tabular-nums;
  font-size: 10.5px;
  color: var(--ink-3);
  padding: 1px 6px;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--surface-subtle);
  white-space: nowrap;
}
.topbar-tabs {
  display: flex;
  align-items: stretch;
  height: var(--topbar-h);
  gap: 2px;
  overflow-x: auto;
}
.mode-tab {
  position: relative;
  border: 0;
  background: transparent;
  color: var(--ink-2);
  padding: 0 12px;
  height: 100%;
  display: inline-flex;
  align-items: center;
  font-size: 12.5px;
  font-weight: 600;
  letter-spacing: -0.01em;
  text-decoration: none;
  white-space: nowrap;
  transition: color 0.12s ease, background 0.12s ease;
}
.mode-tab:hover { color: var(--ink); background: var(--surface-subtle); }
.mode-tab.active { color: var(--ink); box-shadow: inset 0 -2px 0 var(--accent); }
.topbar-right {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 8px;
}
.telem-pill {
  display: inline-flex;
  align-items: center;
  height: 28px;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--surface-subtle);
  overflow: hidden;
}
.telem-seg {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 0 9px;
  height: 100%;
  font-family: var(--font-mono);
  font-variant-numeric: tabular-nums;
  font-size: 11px;
  font-weight: 600;
  letter-spacing: 0.03em;
  color: var(--ink-2);
  white-space: nowrap;
}
.telem-seg + .telem-seg { border-left: 1px solid var(--border); }
.telem-dot { width: 6px; height: 6px; border-radius: 50%; background: var(--ink-3); flex-shrink: 0; }
.telem-ok { color: var(--forest-ink); }
.telem-ok .telem-dot { background: var(--forest); }
.telem-err { color: var(--crimson-ink); }
.telem-err .telem-dot { background: var(--crimson); }
.icon-btn {
  width: 28px;
  height: 28px;
  padding: 0;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--surface);
  color: var(--ink-2);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
  transition: color 0.12s ease, border-color 0.12s ease, background 0.12s ease;
}
.icon-btn:hover { color: var(--ink); border-color: var(--border-strong); background: var(--surface-subtle); }

/* Inline Hairline Metric Ledger */
.metric-bar {
  display: flex;
  align-items: center;
  flex-wrap: nowrap;
  padding: 8px 16px;
  background: var(--surface);
  border-top: 1px solid var(--border);
  font-family: var(--font-mono);
  font-variant-numeric: tabular-nums;
  font-size: 12px;
  color: var(--ink-2);
  overflow-x: auto;
}
.metric-seg {
  display: inline-flex;
  align-items: baseline;
  gap: 6px;
  white-space: nowrap;
  padding-right: 16px;
}
.metric-seg + .metric-seg {
  padding-left: 16px;
  border-left: 1px solid var(--border);
}
.metric-seg:last-child { padding-right: 0; }
.metric-k {
  font-size: 10px;
  letter-spacing: 0.08em;
  text-transform: uppercase;
  color: var(--ink-3);
  font-weight: 600;
}
.metric-v { font-weight: 700; color: var(--ink); }
.metric-sub { font-size: 11px; color: var(--ink-3); }

/* Workspace */
.radar-main {
  max-width: 1180px;
  margin: 0 auto;
  padding: 20px 20px 44px;
}
.report-intro {
  display: flex;
  align-items: flex-end;
  justify-content: space-between;
  gap: 16px;
  flex-wrap: wrap;
  margin-bottom: 18px;
}
.report-title {
  font-size: 20px;
  font-weight: 650;
  letter-spacing: -0.025em;
  margin: 0 0 3px;
  color: var(--ink);
  word-break: break-word;
}
.report-sub { color: var(--ink-2); margin: 0; font-size: 13px; }
.toolbar {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
  min-width: 0;
}
.search-wrap {
  position: relative;
  display: flex;
  align-items: center;
}
.search-input {
  width: 280px;
  max-width: 100%;
  border: 1px solid var(--border-strong);
  background: var(--surface);
  color: var(--ink);
  border-radius: var(--radius-sm);
  padding: 6px 28px 6px 10px;
  font-size: 12.5px;
  box-shadow: var(--shadow-sm);
}
.search-input::placeholder { color: var(--ink-3); }
.search-input:focus { outline: 2px solid var(--accent); outline-offset: -1px; }
.search-clear {
  position: absolute;
  right: 6px;
  width: 18px;
  height: 18px;
  border: 0;
  border-radius: 4px;
  background: transparent;
  color: var(--ink-3);
  cursor: pointer;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  font-size: 13px;
  line-height: 1;
}
.search-clear:hover { background: var(--surface-subtle); color: var(--ink); }
.filter-hint {
  font-family: var(--font-mono);
  font-variant-numeric: tabular-nums;
  font-size: 11px;
  color: var(--ink-3);
  white-space: nowrap;
}

/* Sections & Panels */
.sec { margin-top: 22px; }
.sec-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  flex-wrap: wrap;
  margin-bottom: 8px;
}
.sec-title {
  margin: 0;
  font-family: var(--font-mono);
  font-size: 10.5px;
  font-weight: 700;
  letter-spacing: 0.09em;
  text-transform: uppercase;
  color: var(--ink-3);
}
.panel {
  background: var(--surface-2);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  box-shadow: var(--shadow-sm);
  overflow: hidden;
}
.table-wrap { width: 100%; overflow-x: auto; }
.sec-note {
  margin: 8px 2px 0;
  font-size: 12px;
  color: var(--ink-3);
}

/* Proof Banner */
.proof-banner {
  padding: 12px 14px;
  border: 1px solid var(--border);
  border-left: 3px solid var(--forest);
  border-radius: var(--radius);
  background: var(--forest-soft);
  box-shadow: var(--shadow-sm);
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}
.proof-banner.changed {
  border-left-color: var(--crimson);
  background: var(--crimson-soft);
}
.proof-hashes {
  font-family: var(--font-mono);
  font-variant-numeric: tabular-nums;
  font-size: 12px;
  line-height: 1.6;
  color: var(--ink);
  min-width: 0;
}
.proof-label { color: var(--ink-2); display: inline-block; min-width: 58px; }

/* Tables */
table { border-collapse: collapse; width: 100%; font-size: 12.5px; }
th, td {
  text-align: left;
  padding: 8px 12px;
  border-bottom: 1px solid var(--border);
  vertical-align: middle;
}
tbody tr:last-child td { border-bottom: 0; }
th {
  font-family: var(--font-mono);
  font-size: 10.5px;
  font-weight: 600;
  letter-spacing: 0.06em;
  text-transform: uppercase;
  color: var(--ink-3);
  background: var(--surface-subtle);
  white-space: nowrap;
}
td.n, th.n {
  text-align: right;
  white-space: nowrap;
  font-family: var(--font-mono);
  font-variant-numeric: tabular-nums;
}
tbody tr:hover td { background: var(--surface-subtle); }
tr.semantic-row td:first-child { border-left: 3px solid transparent; }
tr.semantic-row[data-tone="crimson"] td:first-child { border-left-color: var(--crimson); }
tr.semantic-row[data-tone="ochre"] td:first-child { border-left-color: var(--ochre); }
tr.semantic-row[data-tone="accent"] td:first-child { border-left-color: var(--accent); }

/* Proportional Bar Meters */
.bar {
  background: var(--surface-subtle);
  border: 1px solid var(--border);
  border-radius: 3px;
  height: 7px;
  min-width: 84px;
  overflow: hidden;
}
.bar > i { display: block; height: 100%; background: var(--steel); border-radius: 2px; }
.bar.accent > i { background: var(--accent); }
.bar.ochre > i { background: var(--ochre); }
.bar.crimson > i { background: var(--crimson); }
.bar.muted > i { background: var(--pause); }

/* Status Pills */
.status-pill {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 2px 8px;
  border-radius: var(--radius-sm);
  font-family: var(--font-ui);
  font-variant-numeric: tabular-nums;
  font-size: 11px;
  font-weight: 600;
  letter-spacing: 0.01em;
  background: var(--surface-subtle);
  color: var(--ink-2);
  white-space: nowrap;
}
.status-ok { background: var(--forest-soft); color: var(--forest-ink); }
.status-warn { background: var(--ochre-soft); color: var(--ochre-ink); }
.status-err { background: var(--crimson-soft); color: var(--crimson-ink); }
.status-info { background: var(--steel-soft); color: var(--steel-ink); }
.pill-dot { width: 6px; height: 6px; border-radius: 50%; background: currentColor; flex-shrink: 0; }

/* Segmented Filter */
.seg-bar {
  display: inline-flex;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--surface-subtle);
  padding: 2px;
  gap: 2px;
}
.seg-opt {
  border: 1px solid transparent;
  background: transparent;
  color: var(--ink-2);
  padding: 3px 9px;
  border-radius: 4px;
  font-size: 11.5px;
  font-weight: 600;
  cursor: pointer;
  white-space: nowrap;
  transition: background 0.1s ease, color 0.1s ease, border-color 0.1s ease;
}
.seg-opt:hover { color: var(--ink); }
.seg-opt.active {
  background: var(--surface);
  color: var(--ink);
  border-color: var(--border-strong);
  box-shadow: var(--shadow-sm);
}

/* Fix List Rows (3px left semantic bars) */
.rule-list { display: flex; flex-direction: column; }
.rule {
  display: flex;
  flex-direction: column;
  gap: 4px;
  padding: 11px 14px;
  border-left: 3px solid var(--steel);
  border-bottom: 1px solid var(--border);
  background: var(--surface-2);
}
.rule:last-child { border-bottom: 0; }
.rule.high { border-left-color: var(--crimson); }
.rule.medium { border-left-color: var(--ochre); }
.rule.info { border-left-color: var(--steel); }
.rule.clear { border-left-color: var(--forest); }
.rule-top {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}
.rule-msg { font-size: 13px; color: var(--ink); }
.rule-detail { font-size: 12px; color: var(--ink-2); padding-left: 2px; }
.empty-row {
  padding: 16px 14px;
  text-align: center;
  font-family: var(--font-mono);
  font-size: 12px;
  color: var(--ink-3);
}

/* Compact 3-column grid for counter tables */
.compact-grid {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 14px;
  margin-top: 22px;
}
.compact-grid .sec { margin-top: 0; min-width: 0; }

/* Footer */
.radar-footer {
  margin-top: 28px;
  padding-top: 12px;
  border-top: 1px solid var(--border);
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
  font-family: var(--font-mono);
  font-variant-numeric: tabular-nums;
  font-size: 11px;
  color: var(--ink-3);
}

html[data-embed="1"] [data-hide-embed] { display: none !important; }
html[data-embed="1"] { scroll-padding-top: 52px; }

@media (max-width: 960px) {
  .compact-grid { grid-template-columns: 1fr; }
}
@media (max-width: 720px) {
  .topbar { grid-template-columns: 1fr auto; height: auto; padding: 8px 12px 0; }
  .topbar-tabs { grid-column: 1 / -1; order: 3; height: 38px; margin-top: 6px; border-top: 1px solid var(--border); }
  .radar-main { padding: 14px 12px 32px; }
  .search-input { width: 100%; }
  .toolbar { width: 100%; }
  .search-wrap { flex: 1 1 200px; }
}
@media print {
  .radar-header { position: static; box-shadow: none; }
  .toolbar, #theme-toggle, .seg-bar { display: none !important; }
  .panel, .proof-banner { box-shadow: none; break-inside: avoid; }
}
"#;

const SCRIPT: &str = r#"
(function () {
  "use strict";

  try {
    if (new URLSearchParams(window.location.search).get("embed") === "1") {
      document.documentElement.dataset.embed = "1";
    }
  } catch (e) {}

  var themeBtn = document.getElementById("theme-toggle");
  var iconSun = document.getElementById("icon-sun");
  var iconMoon = document.getElementById("icon-moon");

  function readStorage(k) { try { return window.localStorage.getItem(k); } catch (e) { return null; } }
  function writeStorage(k, v) { try { window.localStorage.setItem(k, v); } catch (e) {} }
  function currentTheme() {
    var t = document.documentElement.dataset.theme;
    if (t === "dark" || t === "light") { return t; }
    return window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  }
  function syncThemeUI() {
    var dark = currentTheme() === "dark";
    if (iconSun) { iconSun.classList.toggle("hidden", !dark); }
    if (iconMoon) { iconMoon.classList.toggle("hidden", dark); }
    if (themeBtn) { themeBtn.title = dark ? "Switch to Pure Paper (light)" : "Switch to Crisp Obsidian (dark)"; }
  }
  var saved = readStorage("booyaka:theme");
  if (saved === "dark" || saved === "light") { document.documentElement.dataset.theme = saved; }
  syncThemeUI();

  if (themeBtn) {
    themeBtn.addEventListener("click", function () {
      var next = currentTheme() === "dark" ? "light" : "dark";
      document.documentElement.dataset.theme = next;
      writeStorage("booyaka:theme", next);
      syncThemeUI();
    });
  }
  window.addEventListener("message", function (ev) {
    if (ev.origin !== window.location.origin) { return; }
    var msg = ev.data;
    if (msg && msg.type === "booyaka:theme" && (msg.theme === "dark" || msg.theme === "light")) {
      document.documentElement.dataset.theme = msg.theme;
      syncThemeUI();
    }
  });

  var tabs = Array.prototype.slice.call(document.querySelectorAll(".mode-tab"));
  tabs.forEach(function (tab) {
    tab.addEventListener("click", function () {
      tabs.forEach(function (t) { t.classList.toggle("active", t === tab); });
    });
  });

  var filterInput = document.getElementById("filter-input");
  var filterClear = document.getElementById("filter-clear");
  var filterCount = document.getElementById("filter-count");
  var filterRows = Array.prototype.slice.call(document.querySelectorAll("table[data-filterable] tbody tr"));
  var ruleRows = Array.prototype.slice.call(document.querySelectorAll(".rule[data-sev]"));
  var ruleEmpty = document.getElementById("rule-empty");
  var activeSev = "all";

  function applyFilters() {
    var q = filterInput ? (filterInput.value || "").trim().toLowerCase() : "";
    if (filterClear) { filterClear.classList.toggle("hidden", !q); }

    var matched = 0;
    filterRows.forEach(function (row) {
      var ok = !q || row.textContent.toLowerCase().indexOf(q) !== -1;
      row.classList.toggle("hidden", !ok);
      if (ok) { matched += 1; }
    });

    var rulesVisible = 0;
    ruleRows.forEach(function (row) {
      var sev = row.dataset.sev || "info";
      var okSev = activeSev === "all" || sev === activeSev;
      var okText = !q || row.textContent.toLowerCase().indexOf(q) !== -1;
      var show = okSev && okText;
      row.classList.toggle("hidden", !show);
      if (show) { rulesVisible += 1; matched += 1; }
    });
    if (ruleEmpty) { ruleEmpty.classList.toggle("hidden", rulesVisible > 0 || ruleRows.length === 0); }

    if (filterCount) {
      var total = filterRows.length + ruleRows.length;
      filterCount.textContent = q || activeSev !== "all" ? (matched + " of " + total + " visible") : (total + " rows");
    }
  }

  document.querySelectorAll("[data-sev-btn]").forEach(function (btn) {
    btn.addEventListener("click", function () {
      activeSev = btn.dataset.sevBtn || "all";
      document.querySelectorAll("[data-sev-btn]").forEach(function (b) {
        var on = b === btn;
        b.classList.toggle("active", on);
        b.setAttribute("aria-pressed", String(on));
      });
      applyFilters();
    });
  });

  if (filterInput) { filterInput.addEventListener("input", applyFilters); }
  if (filterClear && filterInput) {
    filterClear.addEventListener("click", function () {
      filterInput.value = "";
      applyFilters();
      filterInput.focus();
    });
  }
  applyFilters();

  document.addEventListener("keydown", function (ev) {
    var tag = (ev.target && ev.target.tagName) || "";
    var editing = tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT";
    if (ev.key === "Escape" && filterInput && document.activeElement === filterInput) {
      if (filterInput.value) {
        filterInput.value = "";
        applyFilters();
      }
      filterInput.blur();
      return;
    }
    if (!editing && ev.key === "/" && filterInput) {
      ev.preventDefault();
      filterInput.focus();
    }
  });
})();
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

fn bar(value: u64, total: u64, tone: &str) -> String {
    let width = if total > 0 {
        MAX_BAR.min((value as f64 / total as f64) * 100.0)
    } else {
        0.0
    };
    let cls = if tone.is_empty() {
        String::new()
    } else {
        format!(" {tone}")
    };
    format!(r#"<div class="bar{cls}"><i style="width:{width:.1}%"></i></div>"#)
}

fn share_tone(value: u64, total: u64, high: f64, med: f64) -> &'static str {
    if total == 0 {
        return "";
    }
    let ratio = value as f64 / total as f64;
    if ratio > high {
        "crimson"
    } else if ratio > med {
        "ochre"
    } else {
        ""
    }
}

fn section_rows(result: &ScanResult) -> String {
    let total = result.xml_bytes;
    let mut ranked: Vec<_> = result.sections.iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(a.1));
    let mut out = String::new();
    for (idx, (name, &byte_count)) in ranked.into_iter().enumerate() {
        let warn = name == "maps" && (byte_count as f64) > (total as f64) * 0.6;
        let tone = if warn {
            "crimson"
        } else if idx == 0 {
            "accent"
        } else {
            ""
        };
        let row_attr = if tone.is_empty() {
            String::new()
        } else {
            format!(r#" class="semantic-row" data-tone="{tone}""#)
        };
        out.push_str(&format!(
            r#"<tr{row_attr}><td>{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td>{}</td></tr>"#,
            html_escape(name),
            commas_u64(byte_count),
            mb(byte_count as f64),
            pct(byte_count as f64, total as f64),
            bar(byte_count, total, tone)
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
            r#"<tr class="semantic-row" data-tone="ochre"><td class="mono">{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td>{}</td></tr>"#,
            html_escape(name),
            commas_u64(*count),
            commas_u64(*byte_count),
            mb(*byte_count as f64),
            pct(*byte_count as f64, total as f64),
            bar(*byte_count, total, "ochre")
        ));
    }
    format!(
        "\n<section class=\"sec\" id=\"sec-unmapped\">\n\
<div class=\"sec-head\"><h2 class=\"sec-title\">New in 1.7 - not yet mapped</h2></div>\n\
<div class=\"panel\"><div class=\"table-wrap\"><table data-filterable><thead><tr><th>block</th><th class=\"n\">count</th><th class=\"n\">bytes</th><th class=\"n\">size</th><th class=\"n\">share</th><th style=\"width:22%\">weight</th></tr></thead><tbody>\n\
{rows}</tbody></table></div></div>\n\
<p class=\"sec-note\">Structural blocks this scanner's vocabulary (measured on saves back to 1.3) does not contain. Their bytes are counted in the sections above; mappings may extend as 1.7 stabilizes.</p>\n\
</section>"
    )
}

fn maps_rows(result: &ScanResult) -> String {
    let mut out = String::new();
    for m in &result.maps {
        out.push_str(&format!(
            r#"<tr><td class="mono">map #{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td></tr>"#,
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
    for (idx, (def_name, &byte_count)) in ranked.into_iter().take(TOP_DEFS).enumerate() {
        let count = result.def_counts.get(def_name).copied().unwrap_or(0);
        let mut tone = share_tone(byte_count, total, 0.15, 0.05);
        if tone.is_empty() && idx == 0 && byte_count > 0 {
            tone = "accent";
        }
        let row_attr = if tone.is_empty() {
            String::new()
        } else {
            format!(r#" class="semantic-row" data-tone="{tone}""#)
        };
        out.push_str(&format!(
            r#"<tr{row_attr}><td class="mono">{}</td><td>{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td>{}</td></tr>"#,
            html_escape(def_name),
            html_escape(&mod_label(attribution, def_name)),
            commas_u64(count),
            commas_u64(byte_count),
            mb(byte_count as f64),
            pct(byte_count as f64, total as f64),
            bar(byte_count, total, tone)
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
        let tone = share_tone(m.bytes, total, 0.15, 0.05);
        out.push_str(&format!(
            r#"<tr><td>{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td>{}</td></tr>"#,
            html_escape(&m.label()),
            commas_u64(m.def_count),
            commas_u64(m.thing_count),
            mb(m.bytes as f64),
            pct(m.bytes as f64, total as f64),
            bar(m.bytes, total, tone)
        ));
    }
    if missing > 0 {
        out.push_str(&format!(
            "<tr><td class=\"muted\">{missing} mods in the save are not installed (unattributed: mod folder not found)</td><td class=\"n muted\">-</td><td class=\"n muted\">-</td><td class=\"n muted\">-</td><td class=\"n muted\">-</td><td></td></tr>"
        ));
    }
    if attribution.unattributed_bytes > 0 {
        out.push_str(&format!(
            "<tr><td class=\"muted\">defs no installed mod defines ({} defs)</td><td class=\"n muted\">-</td><td class=\"n muted\">-</td><td class=\"n\">{}</td><td class=\"n\">{}</td><td>{}</td></tr>",
            attribution.unattributed_defs,
            mb(attribution.unattributed_bytes as f64),
            pct(attribution.unattributed_bytes as f64, total as f64),
            bar(attribution.unattributed_bytes, total, "muted")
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
        let tone = share_tone(byte_count, total, 0.03, 0.01);
        let row_attr = if tone.is_empty() {
            String::new()
        } else {
            format!(r#" class="semantic-row" data-tone="{tone}""#)
        };
        out.push_str(&format!(
            r#"<tr{row_attr}><td class="mono">{}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td><td>{}</td></tr>"#,
            html_escape(cls),
            commas_u64(count),
            mb(byte_count as f64),
            pct(byte_count as f64, total as f64),
            bar(byte_count, total, tone)
        ));
    }
    if result.component_bytes.len() > 15 {
        let total_count: u64 = result.components_by_class.values().sum();
        out.push_str(&format!(
            "<tr><td class=\"muted\">... {} more</td><td class=\"n muted\">{} total</td><td class=\"n muted\">-</td><td class=\"n muted\">-</td><td></td></tr>",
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
            r#"<tr><td class="mono">{}</td><td class="n">{}</td></tr>"#,
            html_escape(name),
            commas_u64(count)
        ));
    }
    if counter.len() > limit {
        let total: u64 = counter.values().sum();
        out.push_str(&format!(
            "<tr><td class=\"muted\">... {} more</td><td class=\"n muted\">{} total</td></tr>",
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
    let read_only_ok = result.read_only_ok();
    let sha_note = if read_only_ok { "Verified" } else { "Changed" };
    let sha_desc = if read_only_ok {
        "unchanged, the save was only read"
    } else {
        "CHANGED, the save was modified during the scan!"
    };
    let sha_pill_cls = if read_only_ok {
        "status-ok"
    } else {
        "status-err"
    };
    let sha_banner_cls = if read_only_ok { "" } else { " changed" };
    let telem_cls = if read_only_ok {
        "telem-ok"
    } else {
        "telem-err"
    };
    let telem_label = if read_only_ok {
        "READ-ONLY"
    } else {
        "MODIFIED"
    };

    let (rules_filter_html, rules_html) = if findings.is_empty() {
        (
            String::new(),
            r#"<div class="rule clear"><div class="rule-top"><span class="status-pill status-ok"><span class="pill-dot"></span>Clear</span><span class="rule-msg">No rule fired; nothing above a threshold.</span></div></div>"#.to_string(),
        )
    } else {
        let mut s = String::new();
        for f in findings {
            let (sev_cls, pill_cls, sev_label) = match f.severity {
                "high" => ("high", "status-err", "High"),
                "medium" => ("medium", "status-warn", "Medium"),
                _ => ("info", "status-info", "Info"),
            };
            s.push_str(&format!(
                r#"<div class="rule {sev_cls}" data-sev="{sev_cls}"><div class="rule-top"><span class="status-pill {pill_cls}"><span class="pill-dot"></span>{sev_label}</span><span class="mono muted">{}</span></div><div class="rule-msg">{}</div>"#,
                html_escape(f.rule),
                html_escape(&f.message)
            ));
            if !f.detail.is_empty() {
                s.push_str(&format!(
                    r#"<div class="rule-detail">{}</div>"#,
                    html_escape(&f.detail)
                ));
            }
            s.push_str("</div>");
        }
        s.push_str(
            r#"<div class="empty-row hidden" id="rule-empty">No findings match the active filter.</div>"#,
        );
        let filter = r#"<div class="seg-bar" role="group" aria-label="Severity filter">
<button type="button" class="seg-opt active" data-sev-btn="all" aria-pressed="true">All</button>
<button type="button" class="seg-opt" data-sev-btn="high" aria-pressed="false">High</button>
<button type="button" class="seg-opt" data-sev-btn="medium" aria-pressed="false">Medium</button>
<button type="button" class="seg-opt" data-sev-btn="info" aria-pressed="false">Info</button>
</div>"#
            .to_string();
        (filter, s)
    };

    let (ticks, year_html) = if is_ascii_digits(&result.ticks_game) {
        let t = result.ticks_game.parse::<u64>().unwrap_or(0);
        (
            commas_u64(t),
            format!(
                r#" <span class="metric-sub">~year {}</span>"#,
                5500 + t / 3_600_000
            ),
        )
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
            r#" <span class="status-pill status-info">you</span>"#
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
            r#"<tr><td class="mono">{}{you}</td><td class="n">{}</td><td class="n">{}</td><td class="n">{}</td></tr>"#,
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
<div class=\"radar-header\">\n\
<header class=\"topbar\">\n\
<div class=\"topbar-left\" data-hide-embed>\n\
<svg class=\"brand-mark\" width=\"16\" height=\"16\" viewBox=\"0 0 16 16\" fill=\"none\" aria-hidden=\"true\">\n\
<rect x=\"0.75\" y=\"0.75\" width=\"14.5\" height=\"14.5\" rx=\"2\" stroke=\"currentColor\" stroke-width=\"1.25\"/>\n\
<rect x=\"3\" y=\"3\" width=\"5.5\" height=\"5.5\" rx=\"0.75\" fill=\"var(--accent)\"/>\n\
<line x1=\"10.25\" y1=\"3.5\" x2=\"13\" y2=\"3.5\" stroke=\"currentColor\" stroke-width=\"1.25\" stroke-linecap=\"square\"/>\n\
<line x1=\"10.25\" y1=\"6.5\" x2=\"13\" y2=\"6.5\" stroke=\"currentColor\" stroke-width=\"1.25\" stroke-linecap=\"square\"/>\n\
<line x1=\"3\" y1=\"11.5\" x2=\"13\" y2=\"11.5\" stroke=\"currentColor\" stroke-width=\"1.25\" stroke-linecap=\"square\"/>\n\
</svg>\n\
<span class=\"brand-name\">rimsave-xray</span>\n\
<span class=\"brand-sep\" aria-hidden=\"true\">/</span>\n\
<span class=\"brand-sub\">SAVE AUDIT</span>\n\
<span class=\"brand-ver\">v{VERSION}</span>\n\
</div>\n\
<nav class=\"topbar-tabs\" aria-label=\"Report sections\">\n\
<a class=\"mode-tab active\" href=\"#sec-sections\">Sections</a>\n\
<a class=\"mode-tab\" href=\"#sec-defs\">Defs</a>\n\
<a class=\"mode-tab\" href=\"#sec-mods\">Mods</a>\n\
<a class=\"mode-tab\" href=\"#sec-rules\">Fix list</a>\n\
<a class=\"mode-tab\" href=\"#sec-pawns\">Pawns</a>\n\
<a class=\"mode-tab\" href=\"#sec-components\">Components</a>\n\
</nav>\n\
<div class=\"topbar-right\">\n\
<div class=\"telem-pill\" title=\"Scan integrity and duration\">\n\
<span class=\"telem-seg {telem_cls}\"><span class=\"telem-dot\"></span>{telem_label}</span>\n\
<span class=\"telem-seg\">{scan_s:.1}s</span>\n\
</div>\n\
<button type=\"button\" class=\"icon-btn\" id=\"theme-toggle\" data-hide-embed aria-label=\"Switch light/dark theme\" title=\"Switch light/dark theme\">\n\
<svg id=\"icon-sun\" class=\"hidden\" width=\"15\" height=\"15\" viewBox=\"0 0 16 16\" fill=\"none\" aria-hidden=\"true\">\n\
<circle cx=\"8\" cy=\"8\" r=\"3\" stroke=\"currentColor\" stroke-width=\"1.35\"/>\n\
<path d=\"M8 1.75v1.5M8 12.75v1.5M1.75 8h1.5M12.75 8h1.5M3.6 3.6l1.05 1.05M11.35 11.35l1.05 1.05M12.4 3.6l-1.05 1.05M4.65 11.35L3.6 12.4\" stroke=\"currentColor\" stroke-width=\"1.3\" stroke-linecap=\"round\"/>\n\
</svg>\n\
<svg id=\"icon-moon\" width=\"15\" height=\"15\" viewBox=\"0 0 16 16\" fill=\"none\" aria-hidden=\"true\">\n\
<path d=\"M12.75 9.9A5.25 5.25 0 0 1 6.1 3.25a5.5 5.5 0 1 0 6.65 6.65z\" stroke=\"currentColor\" stroke-width=\"1.35\" stroke-linejoin=\"round\"/>\n\
</svg>\n\
</button>\n\
</div>\n\
</header>\n\
<div class=\"metric-bar\" aria-label=\"Save summary metrics\">\n\
<span class=\"metric-seg\"><span class=\"metric-k\">FILE</span><span class=\"metric-v\">{fsize}</span></span>\n\
<span class=\"metric-seg\"><span class=\"metric-k\">XML</span><span class=\"metric-v\">{xml_mb}</span></span>\n\
<span class=\"metric-seg\"><span class=\"metric-k\">GAME</span><span class=\"metric-v\">{esc_gv}</span></span>\n\
<span class=\"metric-seg\"><span class=\"metric-k\">MODS</span><span class=\"metric-v\">{mod_cnt}</span><span class=\"metric-sub\">({mods_installed} installed)</span></span>\n\
<span class=\"metric-seg\"><span class=\"metric-k\">TICKS</span><span class=\"metric-v\">{esc_ticks}</span>{year_html}</span>\n\
<span class=\"metric-seg\"><span class=\"metric-k\">TOP SECTION</span><span class=\"metric-v\">{esc_sec}</span><span class=\"metric-sub\">{sec_mb} &middot; {sec_pct}</span></span>\n\
<span class=\"metric-seg\"><span class=\"metric-k\">TOP MOD</span><span class=\"metric-v\">{esc_top_mod}</span><span class=\"metric-sub\">{top_mod_mb} &middot; {top_mod_pct}</span></span>\n\
</div>\n\
</div>\n\
\n\
<main class=\"radar-main\">\n\
<div class=\"report-intro\">\n\
<div>\n\
<h1 class=\"report-title\">{esc_name}</h1>\n\
<p class=\"report-sub\">Every byte and every lag-driving count in this save, by section and by mod. Scan took <span class=\"mono\">{scan_s:.1} s</span>; attribution took <span class=\"mono\">{attr_s:.1} s</span>.</p>\n\
</div>\n\
<div class=\"toolbar\">\n\
<div class=\"search-wrap\">\n\
<input type=\"search\" id=\"filter-input\" class=\"search-input\" placeholder=\"Filter defs, mods, classes, rules (/)\" aria-label=\"Filter report rows\">\n\
<button type=\"button\" id=\"filter-clear\" class=\"search-clear hidden\" aria-label=\"Clear filter\">&times;</button>\n\
</div>\n\
<span class=\"filter-hint\" id=\"filter-count\"></span>\n\
</div>\n\
</div>\n\
\n\
<section class=\"sec\" id=\"sec-proof\">\n\
<div class=\"sec-head\"><h2 class=\"sec-title\">01 / Read-only proof</h2></div>\n\
<div class=\"proof-banner{sha_banner_cls}\">\n\
<div class=\"proof-hashes\">\n\
<div><span class=\"proof-label\">BEFORE</span><span class=\"sha\">{sha_before}</span></div>\n\
<div><span class=\"proof-label\">AFTER</span><span class=\"sha\">{sha_after}</span></div>\n\
</div>\n\
<span class=\"status-pill {sha_pill_cls}\" title=\"{sha_desc}\"><span class=\"pill-dot\"></span>{sha_note}: {sha_desc}</span>\n\
</div>\n\
</section>\n\
\n\
<section class=\"sec\" id=\"sec-sections\">\n\
<div class=\"sec-head\"><h2 class=\"sec-title\">02 / Where the bytes are, by section</h2></div>\n\
<div class=\"panel\"><div class=\"table-wrap\">\n\
<table><thead><tr><th>section</th><th class=\"n\">bytes</th><th class=\"n\">size</th><th class=\"n\">share</th><th style=\"width:34%\">weight</th></tr></thead><tbody>\n\
{sec_rows}</tbody></table>\n\
</div></div>\n\
<p class=\"sec-note\">\"game\" is the part before &lt;world&gt;; the world and every map are counted separately.</p>\n\
</section>\n\
{unmapped}\n\
<section class=\"sec\" id=\"sec-maps\">\n\
<div class=\"sec-head\"><h2 class=\"sec-title\">03 / Maps</h2></div>\n\
<div class=\"panel\"><div class=\"table-wrap\">\n\
<table><thead><tr><th>map</th><th class=\"n\">bytes</th><th class=\"n\">things</th><th class=\"n\">pawns</th><th class=\"n\">floor items</th><th class=\"n\">filth</th><th class=\"n\">corpses</th></tr></thead><tbody>\n\
{map_rows}</tbody></table>\n\
</div></div>\n\
</section>\n\
\n\
<section class=\"sec\" id=\"sec-defs\">\n\
<div class=\"sec-head\"><h2 class=\"sec-title\">04 / Top {TOP_DEFS} defs by bytes</h2></div>\n\
<div class=\"panel\"><div class=\"table-wrap\">\n\
<table data-filterable><thead><tr><th>def</th><th>mod</th><th class=\"n\">count</th><th class=\"n\">bytes</th><th class=\"n\">size</th><th class=\"n\">share</th><th style=\"width:22%\">weight</th></tr></thead><tbody>\n\
{def_rows}</tbody></table>\n\
</div></div>\n\
<p class=\"sec-note\">Bytes of a thing include everything nested inside it; world pawns are counted under their own def (e.g. Human). {unattr_defs} defs ({unattr_mb}) could not be attributed.</p>\n\
</section>\n\
\n\
<section class=\"sec\" id=\"sec-mods\">\n\
<div class=\"sec-head\"><h2 class=\"sec-title\">05 / Mods by bytes owned</h2></div>\n\
<div class=\"panel\"><div class=\"table-wrap\">\n\
<table data-filterable><thead><tr><th>mod (load order as saved)</th><th class=\"n\">defs</th><th class=\"n\">things in save</th><th class=\"n\">bytes</th><th class=\"n\">share</th><th style=\"width:22%\">weight</th></tr></thead><tbody>\n\
{mod_rows}</tbody></table>\n\
</div></div>\n\
</section>\n\
\n\
<section class=\"sec\" id=\"sec-rules\">\n\
<div class=\"sec-head\"><h2 class=\"sec-title\">06 / Fix list (ranked)</h2>{rules_filter_html}</div>\n\
<div class=\"panel\"><div class=\"rule-list\">{rules_html}</div></div>\n\
</section>\n\
\n\
<section class=\"sec\" id=\"sec-pawns\">\n\
<div class=\"sec-head\"><h2 class=\"sec-title\">07 / World pawns</h2></div>\n\
<div class=\"panel\"><div class=\"table-wrap\">\n\
<table><thead><tr><th>faction</th><th class=\"n\">alive</th><th class=\"n\">dead</th><th class=\"n\">apparel worn</th></tr></thead><tbody>\n\
{faction_rows}</tbody></table>\n\
</div></div>\n\
<p class=\"sec-note\">Player faction: <span class=\"mono\">{esc_pf_id}</span> (def {esc_pf_def}); <span class=\"mono\">{wp_forced}</span> pawn references are forcefully kept as world pawns; dead world pawns wear <span class=\"mono\">{dead_app}</span> apparel items; their inventories hold <span class=\"mono\">{wp_inv}</span> items.</p>\n\
</section>\n\
\n\
<div class=\"compact-grid\">\n\
<section class=\"sec\" id=\"sec-things\">\n\
<div class=\"sec-head\"><h2 class=\"sec-title\">08 / Things by Class</h2></div>\n\
<div class=\"panel\"><div class=\"table-wrap\"><table data-filterable><thead><tr><th>Class</th><th class=\"n\">count</th></tr></thead><tbody>{things_rows}</tbody></table></div></div>\n\
</section>\n\
<section class=\"sec\" id=\"sec-thing-comps\">\n\
<div class=\"sec-head\"><h2 class=\"sec-title\">09 / Thing comps by Class</h2></div>\n\
<div class=\"panel\"><div class=\"table-wrap\"><table data-filterable><thead><tr><th>comp Class</th><th class=\"n\">count</th></tr></thead><tbody>{thing_comps_rows}</tbody></table></div></div>\n\
</section>\n\
<section class=\"sec\" id=\"sec-designations\">\n\
<div class=\"sec-head\"><h2 class=\"sec-title\">10 / Designations</h2></div>\n\
<div class=\"panel\"><div class=\"table-wrap\"><table data-filterable><thead><tr><th>designation</th><th class=\"n\">count</th></tr></thead><tbody>{desig_rows}</tbody></table></div></div>\n\
</section>\n\
</div>\n\
\n\
<section class=\"sec\" id=\"sec-components\">\n\
<div class=\"sec-head\"><h2 class=\"sec-title\">11 / Components by Class (game, world and map)</h2></div>\n\
<div class=\"panel\"><div class=\"table-wrap\">\n\
<table data-filterable><thead><tr><th>component Class</th><th class=\"n\">count</th><th class=\"n\">bytes</th><th class=\"n\">share</th><th style=\"width:22%\">weight</th></tr></thead><tbody>\n\
{comp_rows}</tbody></table>\n\
</div></div>\n\
<p class=\"sec-note\">Components hold a mod's save data that is not things: the Class namespace usually names the mod (PipeSystem.*, Convergence.*).</p>\n\
</section>\n\
\n\
<footer class=\"radar-footer\" data-hide-embed>\n\
<span>rimsave-xray {VERSION} &middot; read-only &middot; {esc_full_path} &middot; scanned {scan_s:.1} s</span>\n\
<span>Christo Bosch / Booyaka101 &middot; Zero CDN &middot; Offline-first HTML</span>\n\
</footer>\n\
</main>\n\
<script>{SCRIPT}</script>\n\
</body></html>",
        esc_name = html_escape(&file_name),
        scan_s = result.parse_seconds,
        attr_s = attribution.scan_seconds,
        fsize = mb(result.file_size as f64),
        xml_mb = mb(result.xml_bytes as f64),
        esc_gv = html_escape(gv),
        mod_cnt = result.mods.len(),
        esc_ticks = html_escape(&ticks),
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
