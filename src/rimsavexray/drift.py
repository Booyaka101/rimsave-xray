"""Tick-normalized autosave-series leak slope and owning-mod attribution.

Compares 2 or more RimWorld saves sorted chronologically by ticksGame,
normalizing growth by RimWorld's 60,000-tick in-game day:
- For 2 saves: exact delta per in-game day.
- For 3+ saves: ordinary least squares (OLS) linear regression slope per
  in-game day (which reduces algebraically to exact delta/day at n=2) plus R^2.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from pathlib import Path
from typing import Sequence

from .discover import Game
from .errors import UserError
from .mods import Attribution, attribute
from .scan import ScanResult, stream_scan

TICKS_PER_DAY = 60_000


def parse_ticks(raw: str) -> int | None:
    """Parse RimWorld's ticksGame string to int, or None when missing/non-numeric."""
    cleaned = (raw or "").strip()
    if cleaned.isdigit():
        return int(cleaned)
    return None


def ols_slope(xs: Sequence[float], ys: Sequence[float]) -> tuple[float | None, float | None]:
    """Ordinary least squares slope (dy/dx) and R^2.

    For 2 points this is algebraically identical to (y2 - y1) / (x2 - x1).
    Returns (None, None) when all x values are equal (zero elapsed time).
    """
    n = len(xs)
    if n < 2 or n != len(ys):
        return None, None
    x0 = float(xs[0])
    dx = [float(x) - x0 for x in xs]
    fy = [float(y) for y in ys]
    mean_x = sum(dx) / n
    mean_y = sum(fy) / n
    s_xx = sum((x - mean_x) ** 2 for x in dx)
    if s_xx == 0.0:
        return None, None
    s_xy = sum((x - mean_x) * (y - mean_y) for x, y in zip(dx, fy))
    slope = s_xy / s_xx
    s_yy = sum((y - mean_y) ** 2 for y in fy)
    if s_yy == 0.0:
        r_squared = None
    else:
        r2 = (s_xy * s_xy) / (s_xx * s_yy)
        r_squared = max(0.0, min(1.0, r2))
    return slope, r_squared


def _round_opt(val: float | None, digits: int = 2) -> float | None:
    return round(val, digits) if val is not None else None


@dataclass
class SavePoint:
    path: Path
    ticks_game: int | None
    days: float | None
    game_version: str
    xml_bytes: int
    file_size: int

    def to_dict(self) -> dict:
        return {
            "path": str(self.path),
            "ticksGame": self.ticks_game,
            "days": _round_opt(self.days, 4),
            "gameVersion": self.game_version,
            "xmlBytes": self.xml_bytes,
            "fileSize": self.file_size,
        }


@dataclass
class MetricSlope:
    name: str
    first: int
    last: int
    delta: int
    per_day: float | None
    r_squared: float | None = None

    def to_dict(self) -> dict:
        return {
            "name": self.name,
            "first": self.first,
            "last": self.last,
            "delta": self.delta,
            "perDay": _round_opt(self.per_day, 2),
            "rSquared": _round_opt(self.r_squared, 4),
        }


@dataclass
class EntitySlope:
    """Tick-normalized byte and count slope for a def or component class."""

    name: str
    bytes_first: int
    bytes_last: int
    bytes_delta: int
    bytes_per_day: float | None
    bytes_r_squared: float | None
    count_first: int
    count_last: int
    count_delta: int
    count_per_day: float | None
    owner_package_id: str | None = None
    owner_label: str | None = None

    def to_dict(self) -> dict:
        return {
            "name": self.name,
            "bytesFirst": self.bytes_first,
            "bytesLast": self.bytes_last,
            "bytesDelta": self.bytes_delta,
            "bytesPerDay": _round_opt(self.bytes_per_day, 2),
            "bytesRSquared": _round_opt(self.bytes_r_squared, 4),
            "countFirst": self.count_first,
            "countLast": self.count_last,
            "countDelta": self.count_delta,
            "countPerDay": _round_opt(self.count_per_day, 2),
            "ownerPackageId": self.owner_package_id,
            "ownerLabel": self.owner_label,
        }


@dataclass
class ModLeakSlope:
    """Tick-normalized leak rate attributed to one owning mod."""

    package_id: str
    label: str
    installed: bool
    bytes_first: int
    bytes_last: int
    bytes_delta: int
    bytes_per_day: float | None
    bytes_r_squared: float | None
    things_first: int
    things_last: int
    things_delta: int
    things_per_day: float | None
    top_defs: list[str] = field(default_factory=list)

    def to_dict(self) -> dict:
        return {
            "packageId": self.package_id,
            "label": self.label,
            "installed": self.installed,
            "bytesFirst": self.bytes_first,
            "bytesLast": self.bytes_last,
            "bytesDelta": self.bytes_delta,
            "bytesPerDay": _round_opt(self.bytes_per_day, 2),
            "bytesRSquared": _round_opt(self.bytes_r_squared, 4),
            "thingsFirst": self.things_first,
            "thingsLast": self.things_last,
            "thingsDelta": self.things_delta,
            "thingsPerDay": _round_opt(self.things_per_day, 2),
            "topDefs": list(self.top_defs),
        }


@dataclass
class DriftSeries:
    """Full tick-normalized drift analysis across 2+ saves."""

    saves: list[SavePoint]
    input_reordered: bool
    method: str  # "delta" for 2 saves, "ols" for 3+ saves
    span_ticks: int | None
    span_days: float | None
    xml_bytes: MetricSlope
    growth_pct: float
    sections: list[MetricSlope]
    counters: list[MetricSlope]
    defs: list[EntitySlope]
    components: list[EntitySlope]
    mods: list[ModLeakSlope]
    unattributed_bytes: MetricSlope | None = None
    version_changes: list[tuple[str, str]] = field(default_factory=list)
    warnings: list[str] = field(default_factory=list)

    def to_dict(self) -> dict:
        return {
            "ticksPerDay": TICKS_PER_DAY,
            "method": self.method,
            "inputReordered": self.input_reordered,
            "spanTicks": self.span_ticks,
            "spanDays": _round_opt(self.span_days, 4),
            "growthPct": round(self.growth_pct, 4),
            "saves": [s.to_dict() for s in self.saves],
            "xmlBytes": self.xml_bytes.to_dict(),
            "sections": [s.to_dict() for s in self.sections],
            "counters": [c.to_dict() for c in self.counters],
            "defs": [d.to_dict() for d in self.defs],
            "components": [c.to_dict() for c in self.components],
            "mods": [m.to_dict() for m in self.mods],
            "unattributedBytes": (
                self.unattributed_bytes.to_dict() if self.unattributed_bytes is not None else None
            ),
            "versionChanges": [{"from": a, "to": b} for a, b in self.version_changes],
            "warnings": list(self.warnings),
        }


def _metric_slope(name: str, days: list[float] | None, values: Sequence[int]) -> MetricSlope:
    first = int(values[0])
    last = int(values[-1])
    delta = last - first
    if days is not None:
        per_day, r2 = ols_slope(days, values)
    else:
        per_day, r2 = None, None
    return MetricSlope(name=name, first=first, last=last, delta=delta, per_day=per_day, r_squared=r2)


def _rank_key(per_day: float | None, delta: int) -> tuple[float, int]:
    return (per_day if per_day is not None else float(delta), delta)


def _entity_slopes(
    ordered_scans: Sequence[ScanResult],
    days: list[float] | None,
    bytes_attr: str,
    counts_attr: str,
    def_owner: dict[str, tuple[str, str]] | None = None,
) -> list[EntitySlope]:
    """Build sorted EntitySlope entries for defs or components without duplicating logic."""
    all_names = set().union(
        *(getattr(s, bytes_attr).keys() for s in ordered_scans),
        *(getattr(s, counts_attr).keys() for s in ordered_scans),
    )
    entries: list[EntitySlope] = []
    for name in all_names:
        b_vals = [getattr(s, bytes_attr).get(name, 0) for s in ordered_scans]
        c_vals = [getattr(s, counts_attr).get(name, 0) for s in ordered_scans]
        b_slope, b_r2 = ols_slope(days, b_vals) if days is not None else (None, None)
        c_slope, _c_r2 = ols_slope(days, c_vals) if days is not None else (None, None)
        owner_pid, owner_label = def_owner.get(name, (None, None)) if def_owner else (None, None)
        entries.append(
            EntitySlope(
                name=name,
                bytes_first=b_vals[0],
                bytes_last=b_vals[-1],
                bytes_delta=b_vals[-1] - b_vals[0],
                bytes_per_day=b_slope,
                bytes_r_squared=b_r2,
                count_first=c_vals[0],
                count_last=c_vals[-1],
                count_delta=c_vals[-1] - c_vals[0],
                count_per_day=c_slope,
                owner_package_id=owner_pid,
                owner_label=owner_label,
            )
        )
    entries.sort(key=lambda e: (-_rank_key(e.bytes_per_day, e.bytes_delta)[0], -e.bytes_delta, e.name))
    return entries


def _counter_extractors() -> list[tuple[str, callable]]:
    return [
        ("world pawns alive", lambda s: s.world_pawns_alive),
        ("world pawns dead", lambda s: s.world_pawns_dead),
        ("world pawns total", lambda s: s.world_pawns_total),
        ("world pawns forced", lambda s: s.world_pawns_forced),
        ("map things", lambda s: s.map_things),
        ("floor items", lambda s: s.floor_items),
        ("filth", lambda s: s.filth),
        ("corpses", lambda s: s.corpses),
        ("designations", lambda s: sum(s.designations.values())),
    ]


def analyze_scans(
    scans: Sequence[ScanResult],
    *,
    game: Game | None = None,
    attributions: Sequence[Attribution] | None = None,
) -> DriftSeries:
    """Compute tick-normalized leak slopes across 2+ already-scanned saves."""
    if len(scans) < 2:
        raise UserError("series drift analysis requires at least 2 saves.")
    if attributions is not None and len(attributions) != len(scans):
        raise ValueError("attributions length must match scans length")

    warnings: list[str] = []
    indexed = []
    for idx, scan in enumerate(scans):
        ticks = parse_ticks(scan.ticks_game)
        att = attributions[idx] if attributions is not None else None
        indexed.append((idx, ticks, scan, att))

    all_have_ticks = all(item[1] is not None for item in indexed)
    if all_have_ticks:
        sorted_items = sorted(indexed, key=lambda item: (item[1], item[0]))
        input_reordered = [item[0] for item in sorted_items] != list(range(len(indexed)))
    else:
        sorted_items = indexed
        input_reordered = False
        warnings.append(
            "one or more saves lack numeric ticksGame; keeping input order and skipping per-day slopes."
        )

    ordered_scans = [item[2] for item in sorted_items]
    ordered_ticks = [item[1] for item in sorted_items]
    ordered_atts: list[Attribution] | None
    if attributions is not None:
        ordered_atts = [item[3] for item in sorted_items]
    elif game is not None:
        ordered_atts = [attribute(s, game) for s in ordered_scans]
    else:
        ordered_atts = None

    days: list[float] | None = None
    span_ticks: int | None = None
    span_days: float | None = None
    if all_have_ticks:
        ticks_ints = [int(t) for t in ordered_ticks]
        days = [t / TICKS_PER_DAY for t in ticks_ints]
        span_ticks = ticks_ints[-1] - ticks_ints[0]
        span_days = span_ticks / TICKS_PER_DAY
        if span_ticks == 0:
            warnings.append("all saves share the exact same ticksGame; per-day slopes are undefined.")

    save_points = [
        SavePoint(
            path=scan.path,
            ticks_game=ticks,
            days=(ticks / TICKS_PER_DAY if ticks is not None else None),
            game_version=scan.game_version,
            xml_bytes=scan.xml_bytes,
            file_size=scan.file_size,
        )
        for (_idx, ticks, scan, _att) in sorted_items
    ]

    version_changes: list[tuple[str, str]] = []
    for a, b in zip(ordered_scans, ordered_scans[1:]):
        if a.game_version != b.game_version:
            version_changes.append((a.game_version, b.game_version))

    xml_slope = _metric_slope("xml_bytes", days, [s.xml_bytes for s in ordered_scans])
    first_xml = ordered_scans[0].xml_bytes
    last_xml = ordered_scans[-1].xml_bytes
    growth_pct = ((last_xml - first_xml) / first_xml * 100.0) if first_xml else 0.0

    # Sections
    all_sections = sorted({name for s in ordered_scans for name in s.sections})
    sections = [
        _metric_slope(name, days, [s.sections.get(name, 0) for s in ordered_scans])
        for name in all_sections
        if any(s.sections.get(name, 0) for s in ordered_scans)
    ]

    # Counters
    counters = [
        _metric_slope(label, days, [fn(s) for s in ordered_scans])
        for label, fn in _counter_extractors()
    ]

    # Latest def -> owning mod map (if attribution available)
    def_owner: dict[str, tuple[str, str]] = {}
    if ordered_atts is not None:
        for att in ordered_atts:
            for def_name, mod_att in att.by_def.items():
                def_owner[def_name] = (mod_att.package_id, mod_att.label)

    # Defs and components (bytes/day and count/day)
    defs = _entity_slopes(ordered_scans, days, "def_bytes", "def_counts", def_owner=def_owner)
    components = _entity_slopes(ordered_scans, days, "component_bytes", "components_by_class")

    # Owning-mod leak attribution ranked by leaked bytes/day
    mods: list[ModLeakSlope] = []
    unattributed_slope: MetricSlope | None = None
    if ordered_atts is not None:
        per_save_mods = [{m.package_id: m for m in att.mods} for att in ordered_atts]
        all_pids = sorted({pid for mapping in per_save_mods for pid in mapping})
        defs_by_pid: dict[str, list[EntitySlope]] = {}
        for d in defs:
            if d.owner_package_id:
                defs_by_pid.setdefault(d.owner_package_id, []).append(d)

        for pid in all_pids:
            b_vals = [m[pid].bytes if pid in m else 0 for m in per_save_mods]
            t_vals = [m[pid].thing_count if pid in m else 0 for m in per_save_mods]
            b_slope, b_r2 = ols_slope(days, b_vals) if days is not None else (None, None)
            t_slope, _t_r2 = ols_slope(days, t_vals) if days is not None else (None, None)
            latest_meta = next((m[pid] for m in reversed(per_save_mods) if pid in m), None)
            top_defs = [
                d.name
                for d in defs_by_pid.get(pid, ())
                if (d.bytes_per_day is not None and d.bytes_per_day > 0) or d.bytes_delta > 0
            ][:3]
            mods.append(
                ModLeakSlope(
                    package_id=pid,
                    label=latest_meta.label if latest_meta else pid,
                    installed=latest_meta.installed if latest_meta else False,
                    bytes_first=b_vals[0],
                    bytes_last=b_vals[-1],
                    bytes_delta=b_vals[-1] - b_vals[0],
                    bytes_per_day=b_slope,
                    bytes_r_squared=b_r2,
                    things_first=t_vals[0],
                    things_last=t_vals[-1],
                    things_delta=t_vals[-1] - t_vals[0],
                    things_per_day=t_slope,
                    top_defs=top_defs,
                )
            )
        mods.sort(key=lambda m: (-_rank_key(m.bytes_per_day, m.bytes_delta)[0], -m.bytes_delta, m.package_id))
        unattributed_slope = _metric_slope(
            "unattributed_bytes",
            days,
            [att.unattributed_bytes for att in ordered_atts],
        )

    method = "delta" if len(ordered_scans) == 2 else "ols"
    return DriftSeries(
        saves=save_points,
        input_reordered=input_reordered,
        method=method,
        span_ticks=span_ticks,
        span_days=span_days,
        xml_bytes=xml_slope,
        growth_pct=growth_pct,
        sections=sections,
        counters=counters,
        defs=defs,
        components=components,
        mods=mods,
        unattributed_bytes=unattributed_slope,
        version_changes=version_changes,
        warnings=warnings,
    )


def analyze_series(paths: Sequence[Path | str], *, game: Game | None = None) -> DriftSeries:
    """Scan 2+ save paths and return tick-normalized leak slopes + mod attribution."""
    if len(paths) < 2:
        raise UserError("series drift analysis requires at least 2 saves.")
    scans = [stream_scan(Path(p)) for p in paths]
    return analyze_scans(scans, game=game)


def _mb(n: float) -> str:
    return f"{n / (1 << 20):.1f} MB"


def _signed(n: int) -> str:
    return f"+{n:,}" if n >= 0 else f"{n:,}"


def _signed_rate(val: float | None, unit: str = "/day") -> str:
    if val is None:
        return "n/a"
    return f"{val:+,.1f}{unit}"


def format_drift_lines(series: DriftSeries, *, top_n: int = 5) -> list[str]:
    """Format a DriftSeries into human-readable lines."""
    lines: list[str] = []
    for old_v, new_v in series.version_changes:
        lines.append(f"note: gameVersion changed: {old_v} -> {new_v}")
    if series.input_reordered:
        if len(series.saves) == 2:
            lines.append(
                "warning: the 'new' save is older in game time than the 'old' one; "
                "sorted chronologically by ticksGame."
            )
        else:
            lines.append("note: saves were sorted chronologically by ticksGame.")
    for warning in series.warnings:
        lines.append(f"note: {warning}")

    first = series.saves[0]
    last = series.saves[-1]
    if len(series.saves) > 2:
        lines.append(f"series ({len(series.saves)} saves, slope method: {series.method.upper()})")
        for idx, sp in enumerate(series.saves, 1):
            t_label = f"{sp.ticks_game:,} ticks (day {sp.days:.2f})" if sp.ticks_game is not None else "no ticks"
            lines.append(f"  {idx}. {sp.path.name:30s} {_mb(sp.xml_bytes):>9s}  {t_label}")

    if first.ticks_game is not None and last.ticks_game is not None and series.span_ticks:
        lines.append(
            f"colony time: {first.ticks_game:,} -> {last.ticks_game:,} ticks "
            f"({_signed(series.span_ticks)}, {series.span_days:.2f} in-game days)"
        )

    lines.append(
        f"\ntotal XML   {_mb(series.xml_bytes.first)} -> {_mb(series.xml_bytes.last)}  "
        f"({_signed(series.xml_bytes.delta)} bytes, {series.growth_pct:+.2f}%, "
        f"{_signed_rate(series.xml_bytes.per_day, ' B/day')})"
    )

    lines.append("\nsections (bytes)")
    for sec in series.sections:
        lines.append(
            f"  {sec.name:20s} {sec.first:>12,} -> {sec.last:>12,}  "
            f"{_signed(sec.delta):>12s}  {_signed_rate(sec.per_day, ' B/day'):>16s}"
        )

    lines.append("\ncounters")
    for ctr in series.counters:
        lines.append(
            f"  {ctr.name:20s} {ctr.first:>12,} -> {ctr.last:>12,}  "
            f"{_signed(ctr.delta):>12s}  {_signed_rate(ctr.per_day, '/day'):>14s}"
        )

    grown = [
        d for d in series.defs
        if (d.bytes_per_day is not None and d.bytes_per_day > 0) or (d.bytes_per_day is None and d.bytes_delta > 0)
    ][:top_n]
    shrunk = sorted(
        (
            d for d in series.defs
            if (d.bytes_per_day is not None and d.bytes_per_day < 0) or (d.bytes_per_day is None and d.bytes_delta < 0)
        ),
        key=lambda d: (d.bytes_per_day if d.bytes_per_day is not None else float(d.bytes_delta), d.bytes_delta),
    )[:top_n]
    if grown:
        lines.append("\nbiggest growers (defs)")
        for d in grown:
            owner = f"  [{d.owner_label}]" if d.owner_label else ""
            lines.append(
                f"  {d.name:28s} {_signed(d.bytes_delta):>12s} B  "
                f"{_signed_rate(d.bytes_per_day, ' B/day'):>16s}  "
                f"{_signed_rate(d.count_per_day, '/day'):>12s}{owner}"
            )
    if shrunk:
        lines.append("biggest shrinkers (defs)")
        for d in shrunk:
            owner = f"  [{d.owner_label}]" if d.owner_label else ""
            lines.append(
                f"  {d.name:28s} {_signed(d.bytes_delta):>12s} B  "
                f"{_signed_rate(d.bytes_per_day, ' B/day'):>16s}{owner}"
            )

    comp_movers = sorted(
        (c for c in series.components if c.bytes_delta != 0 or (c.bytes_per_day or 0.0) != 0.0),
        key=lambda c: -abs(c.bytes_per_day if c.bytes_per_day is not None else float(c.bytes_delta)),
    )[:top_n]
    if comp_movers:
        lines.append("\ncomponents (biggest movers)")
        for c in comp_movers:
            lines.append(
                f"  {c.name:36s} {_signed(c.bytes_delta):>12s} B  "
                f"{_signed_rate(c.bytes_per_day, ' B/day'):>16s}"
            )

    if series.mods:
        moving_mods = [
            m for m in series.mods
            if m.bytes_delta != 0 or (m.bytes_per_day is not None and abs(m.bytes_per_day) > 1e-9)
        ]
        if moving_mods:
            lines.append("\nmods by leaked bytes/day (only movers)")
            for m in moving_mods:
                lines.append(
                    f"  {m.label:44s} {m.bytes_first:>12,} -> {m.bytes_last:>12,}  "
                    f"{_signed(m.bytes_delta):>12s}  {_signed_rate(m.bytes_per_day, ' B/day'):>16s}"
                )
        if series.unattributed_bytes and (
            series.unattributed_bytes.delta != 0 or (series.unattributed_bytes.per_day or 0.0) != 0.0
        ):
            u = series.unattributed_bytes
            lines.append(
                f"  {'(unattributed)':44s} {u.first:>12,} -> {u.last:>12,}  "
                f"{_signed(u.delta):>12s}  {_signed_rate(u.per_day, ' B/day'):>16s}"
            )

    return lines
