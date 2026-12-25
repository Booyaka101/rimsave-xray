//! Tick-normalized autosave-series leak slope and owning-mod attribution.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde::Serialize;

use crate::discover::Game;
use crate::errors::{AppError, Result};
use crate::fmt::{
    display_path, is_ascii_digits, mb, round_opt, round_ties_even_digits, signed_commas,
    signed_rate,
};
use crate::mods::{attribute, Attribution};
use crate::scan::{stream_scan, ScanResult};

pub const TICKS_PER_DAY: u64 = 60_000;

pub fn parse_ticks(raw: &str) -> Option<u64> {
    let cleaned = raw.trim();
    if is_ascii_digits(cleaned) {
        cleaned.parse::<u64>().ok()
    } else {
        None
    }
}

/// Ordinary least squares slope (`dy/dx`) and `R^2`.
/// Returns `(None, None)` when fewer than 2 points or all `x` values are identical.
pub fn ols_slope(xs: &[f64], ys: &[f64]) -> (Option<f64>, Option<f64>) {
    let n = xs.len();
    if n < 2 || n != ys.len() {
        return (None, None);
    }
    let x0 = xs[0];
    let dx: Vec<f64> = xs.iter().map(|x| x - x0).collect();
    let mean_x = dx.iter().sum::<f64>() / n as f64;
    let mean_y = ys.iter().sum::<f64>() / n as f64;
    let s_xx: f64 = dx.iter().map(|x| (x - mean_x) * (x - mean_x)).sum();
    if s_xx == 0.0 {
        return (None, None);
    }
    let s_xy: f64 = dx
        .iter()
        .zip(ys.iter())
        .map(|(x, y)| (x - mean_x) * (y - mean_y))
        .sum();
    let slope = s_xy / s_xx;
    let s_yy: f64 = ys.iter().map(|y| (y - mean_y) * (y - mean_y)).sum();
    let r_squared = if s_yy == 0.0 {
        None
    } else {
        Some(((s_xy * s_xy) / (s_xx * s_yy)).clamp(0.0, 1.0))
    };
    (Some(slope), r_squared)
}

#[derive(Debug, Clone)]
pub struct SavePoint {
    pub path: PathBuf,
    pub ticks_game: Option<u64>,
    pub days: Option<f64>,
    pub game_version: String,
    pub xml_bytes: u64,
    pub file_size: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavePointJson {
    pub path: String,
    pub ticks_game: Option<u64>,
    pub days: Option<f64>,
    pub game_version: String,
    pub xml_bytes: u64,
    pub file_size: u64,
}

#[derive(Debug, Clone)]
pub struct MetricSlope {
    pub name: String,
    pub first: u64,
    pub last: u64,
    pub delta: i64,
    pub per_day: Option<f64>,
    pub r_squared: Option<f64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricSlopeJson {
    pub name: String,
    pub first: u64,
    pub last: u64,
    pub delta: i64,
    pub per_day: Option<f64>,
    pub r_squared: Option<f64>,
}

impl MetricSlope {
    fn to_json(&self) -> MetricSlopeJson {
        MetricSlopeJson {
            name: self.name.clone(),
            first: self.first,
            last: self.last,
            delta: self.delta,
            per_day: round_opt(self.per_day, 2),
            r_squared: round_opt(self.r_squared, 4),
        }
    }
}

#[derive(Debug, Clone)]
pub struct EntitySlope {
    pub name: String,
    pub bytes_first: u64,
    pub bytes_last: u64,
    pub bytes_delta: i64,
    pub bytes_per_day: Option<f64>,
    pub bytes_r_squared: Option<f64>,
    pub count_first: u64,
    pub count_last: u64,
    pub count_delta: i64,
    pub count_per_day: Option<f64>,
    pub owner_package_id: Option<String>,
    pub owner_label: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntitySlopeJson {
    pub name: String,
    pub bytes_first: u64,
    pub bytes_last: u64,
    pub bytes_delta: i64,
    pub bytes_per_day: Option<f64>,
    pub bytes_r_squared: Option<f64>,
    pub count_first: u64,
    pub count_last: u64,
    pub count_delta: i64,
    pub count_per_day: Option<f64>,
    pub owner_package_id: Option<String>,
    pub owner_label: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ModLeakSlope {
    pub package_id: String,
    pub label: String,
    pub installed: bool,
    pub bytes_first: u64,
    pub bytes_last: u64,
    pub bytes_delta: i64,
    pub bytes_per_day: Option<f64>,
    pub bytes_r_squared: Option<f64>,
    pub things_first: u64,
    pub things_last: u64,
    pub things_delta: i64,
    pub things_per_day: Option<f64>,
    pub top_defs: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModLeakSlopeJson {
    pub package_id: String,
    pub label: String,
    pub installed: bool,
    pub bytes_first: u64,
    pub bytes_last: u64,
    pub bytes_delta: i64,
    pub bytes_per_day: Option<f64>,
    pub bytes_r_squared: Option<f64>,
    pub things_first: u64,
    pub things_last: u64,
    pub things_delta: i64,
    pub things_per_day: Option<f64>,
    pub top_defs: Vec<String>,
}

#[derive(Serialize)]
pub struct VersionChangeJson {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone)]
pub struct DriftSeries {
    pub saves: Vec<SavePoint>,
    pub input_reordered: bool,
    pub method: &'static str,
    pub span_ticks: Option<u64>,
    pub span_days: Option<f64>,
    pub xml_bytes: MetricSlope,
    pub growth_pct: f64,
    pub sections: Vec<MetricSlope>,
    pub counters: Vec<MetricSlope>,
    pub defs: Vec<EntitySlope>,
    pub components: Vec<EntitySlope>,
    pub mods: Vec<ModLeakSlope>,
    pub unattributed_bytes: Option<MetricSlope>,
    pub version_changes: Vec<(String, String)>,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriftSeriesJson {
    pub ticks_per_day: u64,
    pub method: &'static str,
    pub input_reordered: bool,
    pub span_ticks: Option<u64>,
    pub span_days: Option<f64>,
    pub growth_pct: f64,
    pub saves: Vec<SavePointJson>,
    pub xml_bytes: MetricSlopeJson,
    pub sections: Vec<MetricSlopeJson>,
    pub counters: Vec<MetricSlopeJson>,
    pub defs: Vec<EntitySlopeJson>,
    pub components: Vec<EntitySlopeJson>,
    pub mods: Vec<ModLeakSlopeJson>,
    pub unattributed_bytes: Option<MetricSlopeJson>,
    pub version_changes: Vec<VersionChangeJson>,
    pub warnings: Vec<String>,
}

impl DriftSeries {
    pub fn to_json(&self) -> DriftSeriesJson {
        DriftSeriesJson {
            ticks_per_day: TICKS_PER_DAY,
            method: self.method,
            input_reordered: self.input_reordered,
            span_ticks: self.span_ticks,
            span_days: round_opt(self.span_days, 4),
            growth_pct: round_ties_even_digits(self.growth_pct, 4),
            saves: self
                .saves
                .iter()
                .map(|s| SavePointJson {
                    path: display_path(&s.path),
                    ticks_game: s.ticks_game,
                    days: round_opt(s.days, 4),
                    game_version: s.game_version.clone(),
                    xml_bytes: s.xml_bytes,
                    file_size: s.file_size,
                })
                .collect(),
            xml_bytes: self.xml_bytes.to_json(),
            sections: self.sections.iter().map(MetricSlope::to_json).collect(),
            counters: self.counters.iter().map(MetricSlope::to_json).collect(),
            defs: self
                .defs
                .iter()
                .map(|d| EntitySlopeJson {
                    name: d.name.clone(),
                    bytes_first: d.bytes_first,
                    bytes_last: d.bytes_last,
                    bytes_delta: d.bytes_delta,
                    bytes_per_day: round_opt(d.bytes_per_day, 2),
                    bytes_r_squared: round_opt(d.bytes_r_squared, 4),
                    count_first: d.count_first,
                    count_last: d.count_last,
                    count_delta: d.count_delta,
                    count_per_day: round_opt(d.count_per_day, 2),
                    owner_package_id: d.owner_package_id.clone(),
                    owner_label: d.owner_label.clone(),
                })
                .collect(),
            components: self
                .components
                .iter()
                .map(|c| EntitySlopeJson {
                    name: c.name.clone(),
                    bytes_first: c.bytes_first,
                    bytes_last: c.bytes_last,
                    bytes_delta: c.bytes_delta,
                    bytes_per_day: round_opt(c.bytes_per_day, 2),
                    bytes_r_squared: round_opt(c.bytes_r_squared, 4),
                    count_first: c.count_first,
                    count_last: c.count_last,
                    count_delta: c.count_delta,
                    count_per_day: round_opt(c.count_per_day, 2),
                    owner_package_id: c.owner_package_id.clone(),
                    owner_label: c.owner_label.clone(),
                })
                .collect(),
            mods: self
                .mods
                .iter()
                .map(|m| ModLeakSlopeJson {
                    package_id: m.package_id.clone(),
                    label: m.label.clone(),
                    installed: m.installed,
                    bytes_first: m.bytes_first,
                    bytes_last: m.bytes_last,
                    bytes_delta: m.bytes_delta,
                    bytes_per_day: round_opt(m.bytes_per_day, 2),
                    bytes_r_squared: round_opt(m.bytes_r_squared, 4),
                    things_first: m.things_first,
                    things_last: m.things_last,
                    things_delta: m.things_delta,
                    things_per_day: round_opt(m.things_per_day, 2),
                    top_defs: m.top_defs.clone(),
                })
                .collect(),
            unattributed_bytes: self.unattributed_bytes.as_ref().map(MetricSlope::to_json),
            version_changes: self
                .version_changes
                .iter()
                .map(|(from, to)| VersionChangeJson {
                    from: from.clone(),
                    to: to.clone(),
                })
                .collect(),
            warnings: self.warnings.clone(),
        }
    }
}

fn metric_slope(name: &str, days: Option<&[f64]>, values: &[u64]) -> MetricSlope {
    let first = values[0];
    let last = *values.last().expect("at least 2 values");
    let delta = last as i64 - first as i64;
    let (per_day, r_squared) = match days {
        Some(xs) => {
            let ys: Vec<f64> = values.iter().map(|&v| v as f64).collect();
            ols_slope(xs, &ys)
        }
        None => (None, None),
    };
    MetricSlope {
        name: name.to_string(),
        first,
        last,
        delta,
        per_day,
        r_squared,
    }
}

fn cmp_rank_desc(
    a_rate: Option<f64>,
    a_delta: i64,
    a_name: &str,
    b_rate: Option<f64>,
    b_delta: i64,
    b_name: &str,
) -> std::cmp::Ordering {
    let ak = a_rate.unwrap_or(a_delta as f64);
    let bk = b_rate.unwrap_or(b_delta as f64);
    bk.total_cmp(&ak)
        .then_with(|| b_delta.cmp(&a_delta))
        .then_with(|| a_name.cmp(b_name))
}

fn entity_slopes<FB, FC>(
    ordered_scans: &[&ScanResult],
    days: Option<&[f64]>,
    bytes_map: FB,
    counts_map: FC,
    def_owner: Option<&HashMap<String, (String, String)>>,
) -> Vec<EntitySlope>
where
    FB: Fn(&ScanResult) -> &IndexMap<String, u64>,
    FC: Fn(&ScanResult) -> &IndexMap<String, u64>,
{
    let mut all_names = BTreeSet::new();
    for s in ordered_scans {
        for k in bytes_map(s).keys() {
            all_names.insert(k.clone());
        }
        for k in counts_map(s).keys() {
            all_names.insert(k.clone());
        }
    }
    let mut entries = Vec::with_capacity(all_names.len());
    for name in all_names {
        let b_vals: Vec<u64> = ordered_scans
            .iter()
            .map(|s| bytes_map(s).get(&name).copied().unwrap_or(0))
            .collect();
        let c_vals: Vec<u64> = ordered_scans
            .iter()
            .map(|s| counts_map(s).get(&name).copied().unwrap_or(0))
            .collect();
        let (b_slope, b_r2) = match days {
            Some(xs) => {
                let ys: Vec<f64> = b_vals.iter().map(|&v| v as f64).collect();
                ols_slope(xs, &ys)
            }
            None => (None, None),
        };
        let (c_slope, _) = match days {
            Some(xs) => {
                let ys: Vec<f64> = c_vals.iter().map(|&v| v as f64).collect();
                ols_slope(xs, &ys)
            }
            None => (None, None),
        };
        let (owner_package_id, owner_label) = def_owner
            .and_then(|m| m.get(&name))
            .map(|(p, l)| (Some(p.clone()), Some(l.clone())))
            .unwrap_or((None, None));
        let b_first = b_vals[0];
        let b_last = *b_vals.last().expect("non-empty");
        let c_first = c_vals[0];
        let c_last = *c_vals.last().expect("non-empty");
        entries.push(EntitySlope {
            name,
            bytes_first: b_first,
            bytes_last: b_last,
            bytes_delta: b_last as i64 - b_first as i64,
            bytes_per_day: b_slope,
            bytes_r_squared: b_r2,
            count_first: c_first,
            count_last: c_last,
            count_delta: c_last as i64 - c_first as i64,
            count_per_day: c_slope,
            owner_package_id,
            owner_label,
        });
    }
    entries.sort_by(|a, b| {
        cmp_rank_desc(
            a.bytes_per_day,
            a.bytes_delta,
            &a.name,
            b.bytes_per_day,
            b.bytes_delta,
            &b.name,
        )
    });
    entries
}

pub fn analyze_scans(
    scans: &[ScanResult],
    game: Option<&Game>,
    attributions: Option<&[Attribution]>,
) -> Result<DriftSeries> {
    if scans.len() < 2 {
        return Err(AppError::user(
            "series drift analysis requires at least 2 saves.",
        ));
    }
    if let Some(atts) = attributions {
        if atts.len() != scans.len() {
            return Err(AppError::internal(
                "attributions length must match scans length",
            ));
        }
    }

    let mut warnings = Vec::new();
    let indexed: Vec<(usize, Option<u64>)> = scans
        .iter()
        .enumerate()
        .map(|(i, s)| (i, parse_ticks(&s.ticks_game)))
        .collect();
    let all_have_ticks = indexed.iter().all(|(_, t)| t.is_some());

    let (ordered_indices, input_reordered) = if all_have_ticks {
        let mut sorted = indexed.clone();
        sorted.sort_by_key(|&(i, t)| (t.unwrap_or(0), i));
        let reordered = sorted
            .iter()
            .enumerate()
            .any(|(pos, &(orig, _))| pos != orig);
        (sorted, reordered)
    } else {
        warnings.push(
            "one or more saves lack numeric ticksGame; keeping input order and skipping per-day slopes."
                .to_string(),
        );
        (indexed, false)
    };

    let ordered_scans: Vec<&ScanResult> = ordered_indices.iter().map(|&(i, _)| &scans[i]).collect();
    let computed_atts: Option<Vec<Attribution>> = match (attributions, game) {
        (None, Some(g)) => Some(
            ordered_scans
                .iter()
                .map(|s| attribute(s, Some(g)))
                .collect(),
        ),
        _ => None,
    };
    let ordered_atts: Option<Vec<&Attribution>> = if let Some(atts) = attributions {
        Some(ordered_indices.iter().map(|&(i, _)| &atts[i]).collect())
    } else {
        computed_atts.as_ref().map(|v| v.iter().collect())
    };

    let (days_vec, span_ticks, span_days) = if all_have_ticks {
        let ticks_vals: Vec<u64> = ordered_indices.iter().map(|&(_, t)| t.unwrap()).collect();
        let d: Vec<f64> = ticks_vals
            .iter()
            .map(|&t| t as f64 / TICKS_PER_DAY as f64)
            .collect();
        let span = ticks_vals.last().unwrap().saturating_sub(ticks_vals[0]);
        if span == 0 {
            warnings.push(
                "all saves share the exact same ticksGame; per-day slopes are undefined."
                    .to_string(),
            );
        }
        (
            Some(d),
            Some(span),
            Some(span as f64 / TICKS_PER_DAY as f64),
        )
    } else {
        (None, None, None)
    };
    let days = days_vec.as_deref();

    let save_points: Vec<SavePoint> = ordered_indices
        .iter()
        .map(|&(i, ticks)| {
            let s = &scans[i];
            SavePoint {
                path: s.path.clone(),
                ticks_game: ticks,
                days: ticks.map(|t| t as f64 / TICKS_PER_DAY as f64),
                game_version: s.game_version.clone(),
                xml_bytes: s.xml_bytes,
                file_size: s.file_size,
            }
        })
        .collect();

    let mut version_changes = Vec::new();
    for pair in ordered_scans.windows(2) {
        if pair[0].game_version != pair[1].game_version {
            version_changes.push((pair[0].game_version.clone(), pair[1].game_version.clone()));
        }
    }

    let xml_vals: Vec<u64> = ordered_scans.iter().map(|s| s.xml_bytes).collect();
    let xml_bytes = metric_slope("xml_bytes", days, &xml_vals);
    let first_xml = ordered_scans[0].xml_bytes;
    let last_xml = ordered_scans.last().unwrap().xml_bytes;
    let growth_pct = if first_xml > 0 {
        (last_xml as f64 - first_xml as f64) / first_xml as f64 * 100.0
    } else {
        0.0
    };

    let mut all_sections = BTreeSet::new();
    for s in &ordered_scans {
        for k in s.sections.keys() {
            all_sections.insert(k.clone());
        }
    }
    let sections: Vec<MetricSlope> = all_sections
        .into_iter()
        .filter_map(|name| {
            let vals: Vec<u64> = ordered_scans
                .iter()
                .map(|s| s.sections.get(&name).copied().unwrap_or(0))
                .collect();
            vals.iter()
                .any(|&v| v > 0)
                .then(|| metric_slope(&name, days, &vals))
        })
        .collect();

    let counters = vec![
        metric_slope(
            "world pawns alive",
            days,
            &ordered_scans
                .iter()
                .map(|s| s.world_pawns_alive)
                .collect::<Vec<_>>(),
        ),
        metric_slope(
            "world pawns dead",
            days,
            &ordered_scans
                .iter()
                .map(|s| s.world_pawns_dead)
                .collect::<Vec<_>>(),
        ),
        metric_slope(
            "world pawns total",
            days,
            &ordered_scans
                .iter()
                .map(|s| s.world_pawns_total())
                .collect::<Vec<_>>(),
        ),
        metric_slope(
            "world pawns forced",
            days,
            &ordered_scans
                .iter()
                .map(|s| s.world_pawns_forced)
                .collect::<Vec<_>>(),
        ),
        metric_slope(
            "map things",
            days,
            &ordered_scans
                .iter()
                .map(|s| s.map_things())
                .collect::<Vec<_>>(),
        ),
        metric_slope(
            "floor items",
            days,
            &ordered_scans
                .iter()
                .map(|s| s.floor_items())
                .collect::<Vec<_>>(),
        ),
        metric_slope(
            "filth",
            days,
            &ordered_scans.iter().map(|s| s.filth()).collect::<Vec<_>>(),
        ),
        metric_slope(
            "corpses",
            days,
            &ordered_scans
                .iter()
                .map(|s| s.corpses())
                .collect::<Vec<_>>(),
        ),
        metric_slope(
            "designations",
            days,
            &ordered_scans
                .iter()
                .map(|s| s.designations.values().sum::<u64>())
                .collect::<Vec<_>>(),
        ),
    ];

    let mut def_owner: HashMap<String, (String, String)> = HashMap::new();
    if let Some(atts) = &ordered_atts {
        for att in atts {
            for (def_name, &idx) in &att.by_def {
                let m = &att.mods[idx];
                def_owner.insert(def_name.clone(), (m.package_id.clone(), m.label()));
            }
        }
    }

    let defs = entity_slopes(
        &ordered_scans,
        days,
        |s| &s.def_bytes,
        |s| &s.def_counts,
        Some(&def_owner),
    );
    let components = entity_slopes(
        &ordered_scans,
        days,
        |s| &s.component_bytes,
        |s| &s.components_by_class,
        None,
    );

    let mut mods = Vec::new();
    let mut unattributed_bytes = None;
    if let Some(atts) = &ordered_atts {
        let per_save_mods: Vec<BTreeMap<&str, &crate::mods::ModAttribution>> = atts
            .iter()
            .map(|att| {
                att.mods
                    .iter()
                    .map(|m| (m.package_id.as_str(), m))
                    .collect()
            })
            .collect();
        let mut all_pids = BTreeSet::new();
        for mapping in &per_save_mods {
            for &pid in mapping.keys() {
                all_pids.insert(pid.to_string());
            }
        }
        let mut defs_by_pid: HashMap<&str, Vec<&EntitySlope>> = HashMap::new();
        for d in &defs {
            if let Some(pid) = d.owner_package_id.as_deref() {
                defs_by_pid.entry(pid).or_default().push(d);
            }
        }
        for pid in all_pids {
            let b_vals: Vec<u64> = per_save_mods
                .iter()
                .map(|m| m.get(pid.as_str()).map(|x| x.bytes).unwrap_or(0))
                .collect();
            let t_vals: Vec<u64> = per_save_mods
                .iter()
                .map(|m| m.get(pid.as_str()).map(|x| x.thing_count).unwrap_or(0))
                .collect();
            let (b_slope, b_r2) = match days {
                Some(xs) => {
                    let ys: Vec<f64> = b_vals.iter().map(|&v| v as f64).collect();
                    ols_slope(xs, &ys)
                }
                None => (None, None),
            };
            let (t_slope, _) = match days {
                Some(xs) => {
                    let ys: Vec<f64> = t_vals.iter().map(|&v| v as f64).collect();
                    ols_slope(xs, &ys)
                }
                None => (None, None),
            };
            let latest_meta = per_save_mods
                .iter()
                .rev()
                .find_map(|m| m.get(pid.as_str()).copied());
            let top_defs: Vec<String> = defs_by_pid
                .get(pid.as_str())
                .map(|list| {
                    list.iter()
                        .filter(|d| d.bytes_per_day.is_some_and(|r| r > 0.0) || d.bytes_delta > 0)
                        .take(3)
                        .map(|d| d.name.clone())
                        .collect()
                })
                .unwrap_or_default();
            mods.push(ModLeakSlope {
                label: latest_meta
                    .map(|m| m.label())
                    .unwrap_or_else(|| pid.clone()),
                installed: latest_meta.is_some_and(|m| m.installed),
                package_id: pid,
                bytes_first: b_vals[0],
                bytes_last: *b_vals.last().unwrap(),
                bytes_delta: *b_vals.last().unwrap() as i64 - b_vals[0] as i64,
                bytes_per_day: b_slope,
                bytes_r_squared: b_r2,
                things_first: t_vals[0],
                things_last: *t_vals.last().unwrap(),
                things_delta: *t_vals.last().unwrap() as i64 - t_vals[0] as i64,
                things_per_day: t_slope,
                top_defs,
            });
        }
        mods.sort_by(|a, b| {
            cmp_rank_desc(
                a.bytes_per_day,
                a.bytes_delta,
                &a.package_id,
                b.bytes_per_day,
                b.bytes_delta,
                &b.package_id,
            )
        });
        let unattr_vals: Vec<u64> = atts.iter().map(|a| a.unattributed_bytes).collect();
        unattributed_bytes = Some(metric_slope("unattributed_bytes", days, &unattr_vals));
    }

    let method = if ordered_scans.len() == 2 {
        "delta"
    } else {
        "ols"
    };
    Ok(DriftSeries {
        saves: save_points,
        input_reordered,
        method,
        span_ticks,
        span_days,
        xml_bytes,
        growth_pct,
        sections,
        counters,
        defs,
        components,
        mods,
        unattributed_bytes,
        version_changes,
        warnings,
    })
}

pub fn analyze_series(paths: &[PathBuf], game: Option<&Game>) -> Result<DriftSeries> {
    if paths.len() < 2 {
        return Err(AppError::user(
            "series drift analysis requires at least 2 saves.",
        ));
    }
    let scans: Vec<ScanResult> = paths
        .iter()
        .map(|p| stream_scan(Path::new(p)))
        .collect::<Result<Vec<_>>>()?;
    analyze_scans(&scans, game, None)
}

pub fn format_drift_lines(series: &DriftSeries, top_n: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for (old_v, new_v) in &series.version_changes {
        lines.push(format!("note: gameVersion changed: {old_v} -> {new_v}"));
    }
    if series.input_reordered {
        if series.saves.len() == 2 {
            lines.push(
                "warning: the 'new' save is older in game time than the 'old' one; sorted chronologically by ticksGame."
                    .to_string(),
            );
        } else {
            lines.push("note: saves were sorted chronologically by ticksGame.".to_string());
        }
    }
    for w in &series.warnings {
        lines.push(format!("note: {w}"));
    }

    let first = &series.saves[0];
    let last = series.saves.last().unwrap();
    if series.saves.len() > 2 {
        lines.push(format!(
            "series ({} saves, slope method: {})",
            series.saves.len(),
            series.method.to_ascii_uppercase()
        ));
        for (i, sp) in series.saves.iter().enumerate() {
            let t_label = match (sp.ticks_game, sp.days) {
                (Some(t), Some(d)) => {
                    format!("{} ticks (day {d:.2})", crate::fmt::commas_u64(t))
                }
                _ => "no ticks".to_string(),
            };
            let fname = sp
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| display_path(&sp.path));
            lines.push(format!(
                "  {}. {:<30} {:>9}  {t_label}",
                i + 1,
                fname,
                mb(sp.xml_bytes as f64)
            ));
        }
    }

    if let (Some(ft), Some(lt), Some(span), Some(sdays)) = (
        first.ticks_game,
        last.ticks_game,
        series.span_ticks,
        series.span_days,
    ) {
        if span > 0 {
            lines.push(format!(
                "colony time: {} -> {} ticks ({}, {sdays:.2} in-game days)",
                crate::fmt::commas_u64(ft),
                crate::fmt::commas_u64(lt),
                signed_commas(span as i64)
            ));
        }
    }

    lines.push(format!(
        "\ntotal XML   {} -> {}  ({} bytes, {:+.2}%, {})",
        mb(series.xml_bytes.first as f64),
        mb(series.xml_bytes.last as f64),
        signed_commas(series.xml_bytes.delta),
        series.growth_pct,
        signed_rate(series.xml_bytes.per_day, " B/day")
    ));

    lines.push("\nsections (bytes)".to_string());
    for sec in &series.sections {
        lines.push(format!(
            "  {:<20} {:>12} -> {:>12}  {:>12}  {:>16}",
            sec.name,
            crate::fmt::commas_u64(sec.first),
            crate::fmt::commas_u64(sec.last),
            signed_commas(sec.delta),
            signed_rate(sec.per_day, " B/day")
        ));
    }

    lines.push("\ncounters".to_string());
    for ctr in &series.counters {
        lines.push(format!(
            "  {:<20} {:>12} -> {:>12}  {:>12}  {:>14}",
            ctr.name,
            crate::fmt::commas_u64(ctr.first),
            crate::fmt::commas_u64(ctr.last),
            signed_commas(ctr.delta),
            signed_rate(ctr.per_day, "/day")
        ));
    }

    let grown: Vec<_> = series
        .defs
        .iter()
        .filter(|d| {
            d.bytes_per_day.is_some_and(|r| r > 0.0)
                || (d.bytes_per_day.is_none() && d.bytes_delta > 0)
        })
        .take(top_n)
        .collect();
    let mut shrunk_all: Vec<_> = series
        .defs
        .iter()
        .filter(|d| {
            d.bytes_per_day.is_some_and(|r| r < 0.0)
                || (d.bytes_per_day.is_none() && d.bytes_delta < 0)
        })
        .collect();
    shrunk_all.sort_by(|a, b| {
        let ak = a.bytes_per_day.unwrap_or(a.bytes_delta as f64);
        let bk = b.bytes_per_day.unwrap_or(b.bytes_delta as f64);
        ak.total_cmp(&bk)
            .then_with(|| a.bytes_delta.cmp(&b.bytes_delta))
    });
    let shrunk: Vec<_> = shrunk_all.into_iter().take(top_n).collect();

    if !grown.is_empty() {
        lines.push("\nbiggest growers (defs)".to_string());
        for d in grown {
            let owner = d
                .owner_label
                .as_deref()
                .map(|l| format!("  [{l}]"))
                .unwrap_or_default();
            lines.push(format!(
                "  {:<28} {:>12} B  {:>16}  {:>12}{owner}",
                d.name,
                signed_commas(d.bytes_delta),
                signed_rate(d.bytes_per_day, " B/day"),
                signed_rate(d.count_per_day, "/day")
            ));
        }
    }
    if !shrunk.is_empty() {
        lines.push("biggest shrinkers (defs)".to_string());
        for d in shrunk {
            let owner = d
                .owner_label
                .as_deref()
                .map(|l| format!("  [{l}]"))
                .unwrap_or_default();
            lines.push(format!(
                "  {:<28} {:>12} B  {:>16}{owner}",
                d.name,
                signed_commas(d.bytes_delta),
                signed_rate(d.bytes_per_day, " B/day")
            ));
        }
    }

    let mut comp_movers: Vec<_> = series
        .components
        .iter()
        .filter(|c| c.bytes_delta != 0 || c.bytes_per_day.unwrap_or(0.0) != 0.0)
        .collect();
    comp_movers.sort_by(|a, b| {
        let ak = a.bytes_per_day.unwrap_or(a.bytes_delta as f64).abs();
        let bk = b.bytes_per_day.unwrap_or(b.bytes_delta as f64).abs();
        bk.total_cmp(&ak)
    });
    comp_movers.truncate(top_n);
    if !comp_movers.is_empty() {
        lines.push("\ncomponents (biggest movers)".to_string());
        for c in comp_movers {
            lines.push(format!(
                "  {:<36} {:>12} B  {:>16}",
                c.name,
                signed_commas(c.bytes_delta),
                signed_rate(c.bytes_per_day, " B/day")
            ));
        }
    }

    if !series.mods.is_empty() {
        let moving: Vec<_> = series
            .mods
            .iter()
            .filter(|m| m.bytes_delta != 0 || m.bytes_per_day.is_some_and(|r| r.abs() > 1e-9))
            .collect();
        if !moving.is_empty() {
            lines.push("\nmods by leaked bytes/day (only movers)".to_string());
            for m in moving {
                lines.push(format!(
                    "  {:<44} {:>12} -> {:>12}  {:>12}  {:>16}",
                    m.label,
                    crate::fmt::commas_u64(m.bytes_first),
                    crate::fmt::commas_u64(m.bytes_last),
                    signed_commas(m.bytes_delta),
                    signed_rate(m.bytes_per_day, " B/day")
                ));
            }
        }
        if let Some(u) = &series.unattributed_bytes {
            if u.delta != 0 || u.per_day.unwrap_or(0.0) != 0.0 {
                lines.push(format!(
                    "  {:<44} {:>12} -> {:>12}  {:>12}  {:>16}",
                    "(unattributed)",
                    crate::fmt::commas_u64(u.first),
                    crate::fmt::commas_u64(u.last),
                    signed_commas(u.delta),
                    signed_rate(u.per_day, " B/day")
                ));
            }
        }
    }

    lines
}
