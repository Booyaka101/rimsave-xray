# Changelog

## 2.3.0 - 2027-01-02

Apply the Booyaka v3 light/dark design system to the self-contained HTML report with offline-first interactive filtering.

- Redesigned `src/report.rs` HTML output with Pure Paper light (`#f8f8f9`) and Crisp Obsidian dark (`#0c0c0d`) palettes, Signal Terracotta accents (`#d94e2a` / `#f06a43`), sticky 46px topbar navigation, inline hairline metric ledger, numbered sections (`01 /` through `11 /`), proportional bar meters, and 3px left semantic row bars.
- Added minimal inline JS with zero external requests or CDN dependencies for persistent light/dark theme toggling (`booyaka:theme` in `localStorage`), same-origin `postMessage` theme sync, `?embed=1` mode, live row search (`/` to focus, `Escape` to clear), and severity filtering for the ranked fix list.
- Collapsed `.topbar` to a two-column grid in embed mode, kept `scroll-padding-top: 96px` for the sticky metric ledger, hid native browser search cancel buttons so they do not overlap `#filter-clear`, and extracted `semantic_row_attr()` across row builders.
- Expanded `tests/mods_rules_report.rs` to assert a single inline `<script>`, zero external URLs, zero em dashes, core v3 tokens, and no banned slate/purple or legacy dark hexes.

## 2.2.0 - 2027-01-01

Resolve `LoadFolders.xml` and versioned mod subfolders during attribution, and fix permanently-zero mod `defs` counts.

- Replaced root-only `Defs/` and `Patches/` scanning in `src/mods.rs` with RimWorld content-folder resolution using the save's `gameVersion` (`major.minor`, falling back to `Game::version`) and active `packageId` list.
- Added `quick-xml` `LoadFolders.xml` parsing (case-insensitive filename and segment lookup, UTF-8/16/32 BOM decoding via `decode_about_bytes`) selecting `<vM.m>`, the highest `<vM.m>` `<=` target version, or `<default>`, and evaluating `IfModActive`, `IfModNotActive`, `IfModActiveAll`, and `IfModNotActiveAll` with `_steam` suffix normalization.
- Normalizes Windows backslash paths inside `LoadFolders.xml`, maps `/`, `.`, `\`, and empty entries to the mod root, and ignores `..`, rooted paths, and Windows drive prefixes.
- Falls back to `[root, Common, <major.minor>]` only when `LoadFolders.xml` is absent, malformed (including unclosed elements at EOF, logged to `attribution.warnings`), or lacks a matching version/`<default>` block. An explicit matching block whose conditional entries all evaluate false returns empty without falling back.
- Updated `folder_by_steam_id()` to recognize `Common/`, `LoadFolders.xml`, and versioned `M.m` directories alongside `About/` and `Defs/`.
- Fixed `ModAttribution::def_count` in `attribute()` so each distinct attributed `def_name` increments the owning mod's count, fixing the `defs` column in HTML reports, `--json` output, and `mod_bytes_rule` details.

## 2.1.0 - 2026-12-30

Linux, Steam Deck (Proton), and macOS Steam, game-install, and Saves auto-discovery plus macOS arm64 CI packaging.

- Added `RIMWORLD_DIR` and `RIMWORLD_SAVES_DIR` environment overrides (`--game` still takes precedence over `RIMWORLD_DIR`).
- Replaced Windows-only Steam lookup with multi-root discovery across Windows Registry (normalizing forward slashes before case-insensitive deduplication), `%ProgramFiles(x86)%`, `%ProgramFiles%`, macOS `~/Library/Application Support/Steam`, and Linux/Steam Deck (`~/.steam/steam`, `~/.steam/root`, `~/.local/share/Steam`, and Flatpak Steam). Reads both `steamapps/libraryfolders.vdf` and `config/libraryfolders.vdf` and prioritizes libraries listing app `294100` (including SD card libraries).
- Added `looks_like_game()` and macOS `.app` bundle resolution so `Game::data_dir()`, `Game::mods_dir()`, `Game::workshop_dir()`, and `read_version()` handle `RimWorldLinux`, `RimWorldLinux.x86_64`, `RimWorldMac.app` (`Contents/Resources/Data`, `Contents/Data`, sibling `Mods`), and nested `common/RimWorld/RimWorldMac.app` Workshop directories.
- Made `saves_dir()` OS-aware across Windows (byte-identical default), macOS (`~/Library/Application Support/{RimWorld,Ludeon Studios/RimWorld by Ludeon Studios,unity.Ludeon Studios.RimWorld by Ludeon Studios}/Saves`), and Linux/Steam Deck (native `~/.config/unity3d/...`, `~/.config/RimWorld/Saves`, and Proton `compatdata/294100` paths for every Steam library), preferring the first populated folder so an empty native directory never shadows a populated Proton folder.
- Added `macos-latest` to the CI test and release binary (`rimsavexray-macos-aarch64`) matrices alongside Windows and Linux.

## 2.0.0 - 2026-12-25

Native Rust rewrite with byte-for-byte CLI, JSON, HTML, and pruned `.rws` parity with 1.5.0.

- Ported all scanning, mod attribution, rules, reporting, drift slope, and conservative streaming pruning logic to native Rust (`Cargo.toml`, `src/*.rs`).
- Standalone Windows executable drops from 9.20 MB (v1.5.0 PyInstaller) to 2.00 MB with no Python runtime needed; Linux release binary is now built in CI alongside Windows.
- Measured on the same Windows machine: 400 MB synthetic save (5,268,000 things) dropped from 53.20 s / 58.8 MB peak RSS to 9.86 s / 9.0 MB peak RSS (5.4x faster, 6.5x less RAM). Real `demosave 1.rws.gz` scan dropped from 0.88 s to 0.25 s; `--prune --dry-run` dropped from 2.11 s to 0.47 s.
- Verified 26/26 byte-for-byte parity checks against Python 1.5.0 across all 5 real fixtures, 2-save delta and 3-save OLS `--series`, `--prune --dry-run`, actual `--prune` (identical pruned `.rws` SHA-256 `905cf728c36c3ade083f8d110aa2ce35e653f4fc05311c63ef4789778b357501`), and error exit codes.
- `examples/save-drift-check.py` now delegates to the `rimsavexray --series` binary instead of shipping a duplicate Python parser.
- Breaking packaging change: removes the Python package (`src/rimsavexray/`, `pyproject.toml`). PyPI `1.5.0` remains published as archived; install `2.0.0` from GitHub Releases binaries or `cargo install --git https://github.com/Booyaka101/rimsave-xray`.

## 1.5.0 - 2026-12-20

Conservative streaming `.rws` pruner and tick-normalized autosave-series leak slope.

- Added conservative streaming mark-and-sweep pruner (`src/rimsavexray/prune.py`, wired
  into `rimsavexray --prune`, `--prune-out`, `--dry-run`):
  - Never modifies the source save in place; rejects overwriting the source path and
    verifies the source SHA-256 is identical before and after pruning.
  - Writes a verified copy (`<stem>.pruned.rws` by default, or `--prune-out`, preserving
    gzip when the output ends in `.gz`) and validates it with `stream_scan()`.
  - Strictly targets unreferenced top-level map `Filth_*` things and provably
    zero-referenced dead world pawns (checking all nested apparel/inventory/hediff IDs
    across the full save XML, excluding `<pawnsForcefullyKeptAsWorldPawns>` and player
    faction pawns by default), emitting an explicit reference-graph proof (`retainedByRef`,
    `prunedIds`, `filthPruned`, `deadPawnsPruned`, `bytesSaved`).
- Added tick-normalized autosave-series leak slope analysis (`src/rimsavexray/drift.py`,
  wired into `examples/save-drift-check.py` and `rimsavexray --series`), computing
  bytes/day and counts/day normalized to RimWorld's 60,000-tick in-game day (exact
  delta/day for 2 saves, OLS regression slope and R^2 for 3+ saves) plus owning-mod
  attribution ranked by leaked bytes/day.

## 1.4.1 - 2026-10-13

Review loop over 1.4.0.

- Byte-identity proof: the HTML report and terminal summary for a 1.6-and-
  older save are now verified byte-for-byte identical to the 1.3.0 output
  (the report template restructure had left one stray blank line; fixed).
- The structural record now covers every depth, not just the section level:
  across the 1.3-1.6 corpus (seven real saves) versus the two 1.7 fixtures,
  the only genuinely new serialized field anywhere is wakeUpIfColonistClose
  (a CompCanBeDormant field, absent from the 1.6 assembly); the four other
  new-to-the-corpus names are transient pawn state the 1.6 engine already
  had. Nothing structural changed at any depth.
- The 1.7 structural vocabulary is re-measured against all seven pre-1.7
  saves (three 1.3 demosaves, three real 1.6 autosaves, one real 1.5 save
  with 815 mods): the union is exactly the shipped known-set, both ways.
- New tests: the unmapped-block report surfaces (summary line, HTML table,
  biggest-first ordering, absence for clean saves) and scan determinism on
  both 1.7 fixtures.
- save-drift-check.py states its budget line as a growth budget, so a save
  that shrank reads "within budget (XML -18.85% vs a 5% growth budget)"
  instead of the ambiguous old wording.

## 1.4.0 - 2026-10-13

RimWorld 1.7 (Waylith) save support.

- 1.7 saves scan natively. Two real fixtures from the 1.7 unstable install
  (build 1.7.4976) now pin this in the test suite: a brand-new colony saved
  in 1.7, and the owner's actual 1.6 save loaded into 1.7 and re-saved there
  (with two of its mods failing on 1.7, the migration path players hit).
  Both parse with exact byte partitioning and no version errors.
- The structural record, measured on those fixtures: 1.7 writes the same XML
  shape as 1.6 - same root, same meta fields, the same 35 game sections,
  same line-ending and layout conventions. No save-format changes to map.
- Any structural block a future 1.7 build adds outside the vocabulary
  measured on real saves back to 1.3 is now surfaced in the summary, report
  and --json as "new in 1.7 - not yet mapped" with its element name and byte
  weight, instead of being silently dropped. Saves from 1.6 and older are
  reported exactly as before; nothing about their output changes.
- Install discovery accepts the Waylith exe name (RimWorld.exe) alongside
  RimWorldWin64.exe, so mod attribution keeps working on 1.7 installs.

## 1.3.0 - 2026-10-12

Third review loop.

- New rule: one component Class holding over 3% of the save bytes names the
  component and its share ("Component VanillaTradingExpanded.TradingManager
  holds 1.6 MB (3.8% of the save)"). On the first real modded save it ran
  against, this caught a trading manager nobody could see in the thing
  counters.
- Scans are now pinned deterministic by a test: two passes over one file
  produce identical results.
- Verified RimWorld 1.6 planet layers live in a layers dict under game, not
  as extra <world> elements, so section attribution stays exact on Odyssey
  saves.
- examples/save-drift-check.py finds the install through Steam like the main
  CLI when --game is not given, and attributes mod drift without being
  asked twice.

## 1.2.0 - 2026-10-12

Second review loop.

- Game, world and map components are now measured: count and exact bytes per
  Class, in the report and in --json. This is where a mod's save data hides
  when it is not things (on a real 815-mod save it surfaced a 1.69 MB
  trading manager nobody could see before).
- Mods whose About.xml packageId no longer matches the save's modId (renamed
  or forked mods) attribute again when their folder is named for the
  Workshop id, which is how Steam lays them out.
- The report's mod table shows one collapsed row for the save's not-installed
  mods instead of hiding them, with the "(unattributed: mod folder not
  found)" wording.
- examples/save-drift-check.py gained a components-movers section (it caught
  a co-op mod's overseer component growing 732 bytes a day on a real save)
  and lost a dead variable and a docstring lie about an exit code.

## 1.1.0 - 2026-10-12

Review pass over 1.0.0.

- Defs a mod inserts or rewrites through Patches/*.xml now attribute to that
  mod (a PatchOperationAdd's `<value>` holding a `<defName>` defines it);
  xpath selectors quoting `defName="X"` were and stay references, not defs.
- The terminal summary names the top three mods by bytes and the count of
  defs no installed mod defines.
- The double-clicked exe now holds its window open ("Press Enter to close")
  after scanning or failing; launches with arguments exit as before.
- examples/save-drift-check.py: compare two saves of one colony (sections,
  counters, biggest def movers, per-mod drift) with a growth budget for
  use as a playtest/CI gate while building mods.
- A gzip save cut off mid-stream is now a message ("truncated or corrupt,
  try the previous autosave") instead of an EOFError traceback.
- Text capture inside one leaf is capped by total length, not by callback
  count, so a pathological value cannot balloon memory past the cap.

## 1.0.0 - 2026-10-12

First release.

- One streaming pass over a `.rws` / `.rws.gz` save (stdlib expat, no tree):
  exact byte attribution per section (meta / game / world / maps), per map and
  per def, with every byte landing in exactly one section.
- Counters: things by def and by `Class`, thing comps by `Class`, floor items,
  filth, corpses, designations by def, world pawns split alive/dead and by
  faction, apparel and inventory items on world pawns.
- Mod attribution: the save's own load order drives a Defs scan of every
  installed mod it lists (Steam library discovery as the game does it);
  redefined defs go to the last writer; the six official content packs group
  as Vanilla.
- Six seed rules with counted numbers: world pawns over 800, floor items over
  20000, filth over 5000, apparel on dead pawns over 2000, any mod over 15% of
  save bytes, file over 150 MB.
- Terminal summary plus a self-contained HTML report (no scripts, no external
  assets) with the Top 25 defs by bytes, per-mod byte bars and the ranked fix
  list.
- Read-only proof: SHA-256 of the input printed before and after every run.
- `--json` emitting the same numbers as the HTML, `--out` to place the report,
  `--game` to point at the install, `--list` to list saves, and a
  double-click mode that asks which save to scan.
- A 400 MB synthetic save parses in ~17 s with peak RSS around 40 MB.
