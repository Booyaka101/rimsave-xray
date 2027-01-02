<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/assets/banner-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset=".github/assets/banner-light.svg" />
  <img alt="rimsave-xray: Read-only RimWorld save profiler" src=".github/assets/banner-light.svg" width="100%" />
</picture>

<p align="center">
  <a href="#quick-start"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/btn-1-dark.svg" /><source media="(prefers-color-scheme: light)" srcset=".github/assets/btn-1-light.svg" /><img alt="Install Exe" src=".github/assets/btn-1-light.svg" height="34" /></picture></a>&nbsp;&nbsp;<a href="https://github.com/Booyaka101/rimsave-xray/releases/latest"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/btn-2-dark.svg" /><source media="(prefers-color-scheme: light)" srcset=".github/assets/btn-2-light.svg" /><img alt="Release v2.3.0" src=".github/assets/btn-2-light.svg" height="34" /></picture></a>&nbsp;&nbsp;<a href="#quick-start"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/btn-3-dark.svg" /><source media="(prefers-color-scheme: light)" srcset=".github/assets/btn-3-light.svg" /><img alt="Cargo Install" src=".github/assets/btn-3-light.svg" height="34" /></picture></a>
</p>

<p align="center">
  <a href="https://github.com/Booyaka101/rimsave-xray/releases/latest"><img alt="Latest Release" src="https://img.shields.io/github/v/release/Booyaka101/rimsave-xray?style=flat-square&amp;label=release&amp;labelColor=181816&amp;color=c24d2c" /></a>
  <a href="https://github.com/Booyaka101/rimsave-xray/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/Booyaka101/rimsave-xray/ci.yml?branch=main&amp;style=flat-square&amp;label=ci&amp;labelColor=181816&amp;color=1f6f4a" /></a>
  <a href="https://pypi.org/project/rimsavexray/"><img alt="PyPI" src="https://img.shields.io/pypi/v/rimsavexray?style=flat-square&amp;label=pypi&amp;labelColor=181816&amp;color=5c5a54" /></a>
  <a href="LICENSE"><img alt="License MIT" src="https://img.shields.io/badge/license-MIT-5c5a54?style=flat-square&amp;labelColor=181816" /></a>
</p>

<p align="center">
  <a href="#quick-start">Quick Start</a>&nbsp;&middot;&nbsp;<a href="#pipeline">Pipeline</a>&nbsp;&middot;&nbsp;<a href="#rules">Rules</a>&nbsp;&middot;&nbsp;<a href="#telemetry">Telemetry</a>&nbsp;&middot;&nbsp;<a href="#reference">Reference</a>
</p>

See inside your RimWorld save. **rimsave-xray** takes one `.rws` (or `.rws.gz`) save file and tells you where every byte went and what is eating your ticks: a terminal summary plus a self-contained HTML report attributing bytes per section, per mod, and per component, with a ranked fix list.

It never writes to the save or the game folder during scans, and it prints the save's SHA-256 before and after the scan so you can verify it yourself. Your autosave is 200 MB and hitches when it writes; runtime profilers like Dubs Performance Analyzer show what code is slow while the game runs, but nothing tells you which mod's things, world pawns, or filth own the bytes inside the file itself.

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/report-top.png" alt="HTML report overview showing read-only SHA-256 proof, section byte bars, and map counts" width="100%" /><br />
      <sub>Read-only SHA-256 proof, byte bars per section, and map breakdown</sub>
    </td>
    <td width="50%" valign="top">
      <img src="docs/report-defs.png" alt="HTML report Top 25 defs by bytes table attributed to owning mods" width="100%" /><br />
      <sub>Top 25 defs by bytes with load-order mod attribution</sub>
    </td>
  </tr>
</table>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/assets/demo-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset=".github/assets/demo-light.svg" />
  <img alt="Terminal replay scanning Tribe of Estian.rws" src=".github/assets/demo-light.svg" width="100%" />
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/assets/divider-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset=".github/assets/divider-light.svg" />
  <img alt="" src=".github/assets/divider-light.svg" width="100%" />
</picture>

## Quick Start

Works on Windows, Linux, Steam Deck (Proton), and macOS with RimWorld 1.5+ (1.6 and the 1.7 unstable beta included). Steam libraries (including Flatpak Steam, SD cards, and Proton `compatdata/294100` saves) and macOS `RimWorldMac.app` bundles are discovered automatically, or you can override paths with `RIMWORLD_DIR` and `RIMWORLD_SAVES_DIR`. The scanner itself works on any RimWorld save back to 1.3; the 1.7 test fixtures are from build `1.7.4976`, and anything not yet mapped in a future 1.7 build is reported explicitly rather than guessed at.

**Option 1: Standalone binary (recommended, no runtime needed)**

Download `rimsavexray.exe` (Windows), `rimsavexray-linux-x86_64` (Linux / Steam Deck), or `rimsavexray-macos-aarch64` (macOS Apple Silicon) from the [latest release](https://github.com/Booyaka101/rimsave-xray/releases/latest). On Windows, double-click it: it lists your saves with sizes and dates, asks which one to scan, prints the summary, and waits for Enter before closing. The exe is unsigned, so Windows SmartScreen may prompt the first time ("More info", then "Run anyway").

**Option 2: Build from source with Cargo (Rust 1.77+)**

```powershell
cargo install --git https://github.com/Booyaka101/rimsave-xray
```

Legacy Python `1.5.0` remains archived on PyPI (`py -m pip install rimsavexray==1.5.0`), but `2.0.0+` ships as native Rust binaries.

Then scan a save by in-game name, full path, folder, or `.rws.gz` archive (no argument picks the newest save):

```powershell
rimsavexray "Tribe of Estian"
rimsavexray "C:\Users\me\...\Saves\Autosave-1.rws"
rimsavexray "demosave 1.rws.gz"
```

As of `v1.5.0`, you can also preview conservative copy-only pruning (`--dry-run` / `--prune`) or compute tick-normalized leak slopes across 2+ saves (`--series`):

```powershell
rimsavexray "Autosave-1.rws" --dry-run
rimsavexray --series Autosave-1.rws Autosave-2.rws Autosave-3.rws
```

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/assets/divider-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset=".github/assets/divider-light.svg" />
  <img alt="" src=".github/assets/divider-light.svg" width="100%" />
</picture>

## Pipeline

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/assets/pipeline-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset=".github/assets/pipeline-light.svg" />
  <img alt="Five-stage architecture: Stream, Attribute, Evaluate, Report, and Prune/Drift" src=".github/assets/pipeline-light.svg" width="100%" />
</picture>

The scanner walks the save once with `quick-xml` streaming events and never builds a DOM tree, so a 400 MB save parses in ~10 seconds using under 10 MB of memory (gated in CI by `tests/perf.rs`). Every byte lands in exactly one section (`meta`, `game`, `world`, `maps`).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/assets/divider-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset=".github/assets/divider-light.svg" />
  <img alt="" src=".github/assets/divider-light.svg" width="100%" />
</picture>

## Rules

Every finding prints the exact counted number it fired on.

| rule | fires when | says |
| --- | --- | --- |
| `world-pawns` | over 800 world pawns outside your faction | how many are tracked, dead, and holding apparel; dev-mode "Clean up world pawns" |
| `floor-items` | over 20000 items on maps | consolidate or sell |
| `filth` | over 5000 filth | clean it or use a filth-clearing mod |
| `apparel-on-corpses` | over 2000 apparel items on dead pawns | strip or destroy corpses |
| `save-bytes-by-mod` | one mod over 15% of save bytes | which mod owns how many MB |
| `component-bytes` | one component Class over 3% of save bytes | which mod component quietly holds the bytes |
| `autosave-size` | file over 150 MB | load time and autosave hitch |

Example drift measured on real RimWorld saves (`examples/save-drift-check.py`):

```diff
# RimWorld autosave rotation & 1.6 -> 1.7 migration examples
- BurnedTree    -39 KB   (cleared after fire)
+ Filth_Ash     +43 KB   (fire aftermath)
+ Quail         +39 KB   (wildlife arriving)
- Seasonal grass -260 KB (winter die-back)
- 1.6 -> 1.7    -2.7 MB  (mostly plants and filth on our real test save)
```

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/assets/divider-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset=".github/assets/divider-light.svg" />
  <img alt="" src=".github/assets/divider-light.svg" width="100%" />
</picture>

## Telemetry

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/assets/metrics-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset=".github/assets/metrics-light.svg" />
  <img alt="Measured byte distribution from Tribe of Estian.rws" src=".github/assets/metrics-light.svg" width="100%" />
</picture>

Bars above reflect the real `Tribe of Estian.rws` scan (`42.6 MB`, RimWorld `1.5.4297 rev1079`, `815` mods, `18,303,663` ticks, `37,032` map things, `27` world pawns). In CI, `tests/perf.rs` enforces a 400 MB synthetic-save gate of `< 60 s` and `< 500 MB` RSS (measured at `9.86 s` and `9.0 MB` peak RSS on Windows vs `53.20 s` and `58.8 MB` in Python `1.5.0`).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/assets/divider-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset=".github/assets/divider-light.svg" />
  <img alt="" src=".github/assets/divider-light.svg" width="100%" />
</picture>

## Reference

<details><summary><strong>CLI options &amp; flags</strong></summary>

```text
--json            print the full result as JSON (same numbers as the HTML)
--out FILE        where to write the report (default: rimsavexray-report.html; --out none skips it)
--game PATH       the RimWorld install folder, if Steam isn't findable (or set RIMWORLD_DIR)
--list            list the saves in the game's Saves folder (override folder with RIMWORLD_SAVES_DIR)
--open            open the report in the browser when done
--prune           conservatively prune unreferenced Filth_* and zero-referenced dead world pawns
                  to a verified copy (never modifies source in place)
--prune-out FILE  output path for pruned save copy (default: <stem>.pruned.rws; .gz writes gzip)
--dry-run         preview pruning without writing any file and print reference-graph proof
--series SAVE...  compare 2+ saves sorted by ticksGame and report tick-normalized leak slopes
--version         show installed rimsavexray version and exit
```

`--prune` and `--series` cannot be combined. `--prune` rejects overwriting the source path, verifies the source SHA-256 before and after, checks nested apparel/inventory/hediff IDs across the full save XML (excluding `<pawnsForcefullyKeptAsWorldPawns>` and player faction pawns by default), validates the copy with `stream_scan()`, and emits `retainedByRef`, `prunedIds`, `filthPruned`, `deadPawnsPruned`, and `bytesSaved`.

</details>

<details><summary><strong>Full terminal output (Tribe of Estian.rws, 42.6 MB, 815 mods)</strong></summary>

```text
save        C:\Users\...\Saves\Tribe of Estian.rws
file size   42.6 MB
gameVersion 1.5.4297 rev1079   ticks 18303663
mods        815 in the save's load order
sections    maps is the biggest at 18.8 MB (44.1% of the save)
top mod     Vanilla (Core) - 14.3 MB (33.6%)
world pawns 27 tracked (6 alive, 21 dead)
map things  37032 on 1 map(s): 466 floor items, 550 filth, 15 corpses
mods by bytes Vanilla (Core) 14.3 MB (33.6%), Vanilla (Ideology) 19.5 KB (0.0%), Vanilla (Biotech) 2.0 KB (0.0%)
unattributed 117 defs (3.5 MB) no installed mod defines

fix list:
 [!] Mod Vanilla (Core) owns 14.3 MB (33.6% of the save) (vanilla content).
 [ ] 6 world pawns still tracked (18 dead, 18 apparel items in their inventories) - within the 800 rule threshold.

read-only   SHA-256 before 9a6479a92635d9817621bd65e3ad28bbb1309ae683ee649202ae4143bc49cb22
            SHA-256 after  9a6479a92635d9817621bd65e3ad28bbb1309ae683ee649202ae4143bc49cb22
report      rimsavexray-report.html
```

The HTML report (`--out` to place it elsewhere) includes byte bars per section, per map, the Top 25 defs by bytes with owning mods, every mod by bytes owned, the ranked fix list, and the world pawn breakdown by faction.

</details>

<details><summary><strong>How attribution works</strong></summary>

Every map thing and every world pawn is measured to the byte and attributed to its def. Def-to-mod mapping comes from the save itself: `meta/modIds` gives the load order and `meta/gameVersion` gives the `major.minor` version (falling back to the install's `Version.txt`). For every installed mod, content folders are resolved through `LoadFolders.xml` (`<vM.m>`, highest matching `<=` version, or `<default>`, honoring `IfModActive`, `IfModNotActive`, `IfModActiveAll`, and `IfModNotActiveAll` conditionals), or default to root, `Common/`, and `<major.minor>/` when `LoadFolders.xml` is absent, malformed (reported as a warning), or has no matching block. Inside each resolved folder, `Defs/**/*.xml` and any defs inserted or replaced by `Patches/*.xml` are read in priority order. When two mods define the same `defName`, the last one in load order owns it, matching how RimWorld resolves it. Each mod's `defs` column in the HTML report and `--json` output counts the distinct defs owned by that mod in the save.

Core, Royalty, Ideology, Biotech, Odyssey, and Anomaly are grouped as Vanilla. Mods that are not installed are reported as `unattributed: mod folder not found`, and byte totals and counts remain exact either way.

Gzipped saves (`.rws.gz`, the format some backup and analysis tools write) open transparently. Byte attribution is measured on the XML inside, while the file size on disk is shown separately.

</details>

<details><summary><strong>Mod development, drift checks &amp; Rust library</strong></summary>

Compare two saves of the same colony before and after a mod build or game update:

```powershell
py examples\save-drift-check.py old.rws new.rws --game "D:\...\RimWorld"
```

It calls `rimsavexray --series`, prints byte drift per section and per mod, the biggest growing and shrinking defs, and exits `2` when the save grew past `--max-growth-pct` (default `5`), making it usable as a CI gate after a playtest. For 3+ saves, `rimsavexray --series` computes OLS regression slopes and `R^2` normalized to RimWorld's 60,000-tick in-game day (bytes/day and counts/day) ranked by owning mod.

As a Rust library crate:

```rust
let result = rimsavexray::scan::stream_scan(std::path::Path::new("Autosave-1.rws"))?;
```

Use `--json` for the same payload from any language.

One boundary to note: mod attribution covers things and world pawns, where save bloat lives. Data a mod keeps in game, world, or map components is measured separately in the report's "Components by Class" table, with the Class namespace naming the mod (`PipeSystem.*`, `Convergence.*`), and does not roll into the mod's byte total.

</details>

<details><summary><strong>Limitations</strong></summary>

- Runtime-generated defs such as `Corpse_Human` are attributed to the def they wrap (`Human`'s owner).
- Thing comps are counted where saves record them; saves rarely record any.
- Scanning is strictly read-only. This tool is not a mod manager or a mod; it shows where the weight is so you can decide what to do about it. Pruning (`--prune`) is conservative, copy-only, and never touches the source file.

</details>

<details><summary><strong>Development, fixtures &amp; license</strong></summary>

```powershell
cargo test --locked                                         # unit + integration tests
cargo test --release --locked --test perf -- --ignored --nocapture  # 400 MB scale gate
cargo build --release --locked                              # builds target/release/rimsavexray.exe
```

The three saves under `tests/fixtures/` are the MIT-licensed demosaves from [dagpunk/rimhistory](https://github.com/dagpunk/rimhistory/tree/main/test_data). The two `waylith *.rws.gz` fixtures were created from a real RimWorld 1.7 unstable install (`1.7.4976`): one new colony saved in 1.7, and one real 1.6 save loaded into 1.7 and re-saved there. Save-format paths (`meta`, `modIds`, `tickManager`, `thing[@Class]/def`, `worldPawns`) were cross-checked against those fixtures and real 1.5 and 1.6 saves.

Released under the [MIT License](LICENSE). Author: Christo Bosch (`Booyaka101`). If a save of yours doesn't scan, that's a bug: please open an [issue](https://github.com/Booyaka101/rimsave-xray/issues) with the save's name, size, and `gameVersion`.

</details>
