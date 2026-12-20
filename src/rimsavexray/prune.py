"""Conservative streaming mark-and-sweep pruner for RimWorld .rws saves.

Design invariants:
- Never modifies the source save in place. Source SHA-256 is verified before
  and after pruning, and writing to the source path is rejected.
- Strictly conservative targets only:
    1. Top-level map Filth_* things (<thing Class="Filth"> with <def>Filth_*</def>)
       proven to have zero external references.
    2. Dead world pawns (<li> under <pawnsDead>) proven to have zero external
       references across the entire save XML (including nested apparel/inventory
       IDs and non-numeric loadIDs), not listed in
       <pawnsForcefullyKeptAsWorldPawns>, and not belonging to the player faction
       by default.
- Streaming expat byte-span discovery + streaming reference-graph scan +
  streaming byte-span excision keep memory bounded even on large saves.
- Every written copy is verified with stream_scan() before returning.
"""

from __future__ import annotations

import gzip
import os
import re
import tempfile
import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable
from xml.parsers import expat

from .errors import UserError
from .scan import (
    CAPTURE_CAP,
    CHUNK,
    WINDOW,
    ScanResult,
    _NotASave,
    _open_stream,
    is_self_closing_tag,
    sha256_of,
    stream_scan,
)

MAX_PROOF_REFS_PER_CANDIDATE = 8
_TOKEN_RE = re.compile(r"[A-Za-z0-9_]+")
_IDENT_ONLY_RE = re.compile(r"^[A-Za-z0-9_]+$")


@dataclass
class RetentionReason:
    """One piece of reference-graph evidence proving why a candidate was kept."""

    reason: str
    path: str
    token: str
    byte_offset: int

    def to_dict(self) -> dict:
        return {
            "reason": self.reason,
            "path": self.path,
            "token": self.token,
            "byteOffset": self.byte_offset,
        }


@dataclass
class _Candidate:
    index: int
    kind: str  # "filth" | "dead_pawn"
    start: int
    end: int
    def_name: str = ""
    primary_id: str = ""
    faction: str = ""
    all_ids: list[str] = field(default_factory=list)
    extra_tokens: set[str] = field(default_factory=set)
    tokens: set[str] = field(default_factory=set)
    reasons: list[RetentionReason] = field(default_factory=list)
    total_refs: int = 0

    @property
    def label_id(self) -> str:
        return self.primary_id or f"(no-id@{self.start})"

    def add_reason(self, reason: RetentionReason) -> None:
        self.total_refs += 1
        if len(self.reasons) < MAX_PROOF_REFS_PER_CANDIDATE:
            self.reasons.append(reason)


@dataclass
class PruneResult:
    """Full audit record and reference-graph proof of a prune or dry-run."""

    source_path: Path
    output_path: Path | None
    dry_run: bool
    source_sha256_before: str
    source_sha256_after: str
    output_sha256: str
    xml_bytes_before: int
    xml_bytes_after: int
    bytes_saved: int
    filth_candidates: int
    filth_pruned: int
    filth_retained: int
    dead_pawn_candidates: int
    dead_pawns_pruned: int
    dead_pawns_retained: int
    pruned_ids: list[str] = field(default_factory=list)
    pruned_filth_ids: list[str] = field(default_factory=list)
    pruned_dead_pawn_ids: list[str] = field(default_factory=list)
    retained_by_ref: dict[str, list[dict]] = field(default_factory=dict)
    post_scan: ScanResult | None = None
    elapsed_seconds: float = 0.0

    @property
    def source_untouched(self) -> bool:
        return self.source_sha256_before == self.source_sha256_after

    def to_dict(self) -> dict:
        payload = {
            "sourcePath": str(self.source_path),
            "outputPath": str(self.output_path) if self.output_path is not None else None,
            "dryRun": self.dry_run,
            "sourceSha256Before": self.source_sha256_before,
            "sourceSha256After": self.source_sha256_after,
            "sourceUntouched": self.source_untouched,
            "outputSha256": self.output_sha256 or None,
            "xmlBytesBefore": self.xml_bytes_before,
            "xmlBytesAfter": self.xml_bytes_after,
            "bytesSaved": self.bytes_saved,
            "filthCandidates": self.filth_candidates,
            "filthPruned": self.filth_pruned,
            "filthRetained": self.filth_retained,
            "deadPawnCandidates": self.dead_pawn_candidates,
            "deadPawnsPruned": self.dead_pawns_pruned,
            "deadPawnsRetained": self.dead_pawns_retained,
            "prunedIds": list(self.pruned_ids),
            "prunedFilthIds": list(self.pruned_filth_ids),
            "prunedDeadPawnIds": list(self.pruned_dead_pawn_ids),
            "retainedByRef": self.retained_by_ref,
            "postScan": self.post_scan.to_dict() if self.post_scan is not None else None,
            "elapsedSeconds": round(self.elapsed_seconds, 3),
        }
        return payload


def default_pruned_path(source: Path) -> Path:
    """Default output copy path: <stem>.pruned.rws next to the source save."""
    source = Path(source)
    name = source.name
    lower = name.lower()
    if lower.endswith(".rws.gz"):
        stem = name[:-len(".rws.gz")]
    elif lower.endswith(".rws"):
        stem = name[:-len(".rws")]
    else:
        stem = source.stem
    return source.with_name(f"{stem}.pruned.rws")


def _expand_id_tokens(raw_id: str) -> set[str]:
    """Expand a Thing/Pawn <id> into the reference tokens RimWorld uses."""
    cleaned = raw_id.strip()
    if not cleaned:
        return set()
    tokens = {cleaned}
    if cleaned.startswith("Thing_"):
        bare = cleaned[len("Thing_"):]
        if bare:
            tokens.add(bare)
    else:
        tokens.add(f"Thing_{cleaned}")
    return tokens


class _StreamWindow:
    """Sliding tail buffer for exact start/end tag boundary peeks."""

    def __init__(self) -> None:
        self.buf = bytearray()
        self.buf_start = 0

    def feed(self, block: bytes) -> None:
        self.buf += block
        if len(self.buf) > 2 * WINDOW:
            drop = len(self.buf) - WINDOW
            del self.buf[:drop]
            self.buf_start += drop

    def is_self_closing(self, start_idx: int) -> bool:
        return is_self_closing_tag(self.buf, self.buf_start, start_idx)

    def close_tag_end(self, end_idx: int, tag_name: str) -> int:
        """Byte offset immediately after '</tag_name>'."""
        off = end_idx - self.buf_start
        if off >= 0:
            gt = self.buf.find(b">", off, off + len(tag_name) + 64)
            if gt != -1:
                return self.buf_start + gt + 1
        return end_idx + len(tag_name) + 3


def _feed_expat_stream(
    path: Path,
    parser: expat.XMLParserType,
    on_block: Callable[[bytes], None] | None = None,
) -> int:
    """Stream a plain or gzipped .rws file into an expat parser."""
    stream, _compressed = _open_stream(path)
    fed = 0
    try:
        while True:
            try:
                block = stream.read(CHUNK)
            except (OSError, EOFError, gzip.BadGzipFile) as exc:
                raise UserError(
                    f"{path} ends mid-stream ({exc}); the save is truncated or corrupt."
                ) from exc
            if not block:
                break
            fed += len(block)
            if on_block is not None:
                on_block(block)
            try:
                parser.Parse(block, False)
            except expat.ExpatError as exc:
                raise UserError(
                    f"{path} is not valid XML (expat: {exc})."
                ) from exc
        try:
            parser.Parse(b"", True)
        except expat.ExpatError as exc:
            raise UserError(
                f"{path} ends mid-element ({exc}); the save is truncated or corrupt."
            ) from exc
    except _NotASave:
        raise UserError(
            f"{path} does not look like a RimWorld save (no <savegame> root element)."
        ) from None
    finally:
        stream.close()
    if fed == 0:
        raise UserError(f"{path} is empty.")
    return fed


class _CandidateCollector:
    """Pass 1: discover Filth_* and dead world pawn candidates + faction/forced metadata."""

    def __init__(self, window: _StreamWindow) -> None:
        self.window = window
        self.parser: expat.XMLParserType | None = None
        self.names: list[str] = []
        self.candidates: list[_Candidate] = []
        self.player_faction_def: str = ""
        self.faction_defs: dict[str, str] = {}
        self.forced_kept: list[tuple[str, int]] = []

        self._map_depth: int = 0
        self._in_world_pawns_depth: int = 0
        self._in_hediffs_depth: int = 0
        self._active_cand: _Candidate | None = None
        self._active_cand_depth: int = 0
        self._active_cand_paired: bool = True
        self._active_faction: dict | None = None
        self._active_faction_depth: int = 0

        self._capture: list | None = None  # [sink, parts, depth]
        self._capture_len: int = 0

    def _arm_text(self, sink: Callable[[str], None]) -> None:
        self._capture = [sink, [], len(self.names)]
        self._capture_len = 0
        self.parser.CharacterDataHandler = self._chars

    def _chars(self, data: str) -> None:
        if self._capture is not None and self._capture_len + len(data) <= CAPTURE_CAP:
            self._capture[1].append(data)
            self._capture_len += len(data)

    def _start(self, name: str, attrs: dict[str, str]) -> None:
        names = self.names
        names.append(name)
        depth = len(names)
        if depth == 1:
            if name != "savegame":
                raise _NotASave()
            return
        parent = names[depth - 2]

        # Structural context tracking
        if name == "worldPawns" and parent == "world":
            self._in_world_pawns_depth = depth
        elif name == "li" and parent == "maps" and self._map_depth == 0:
            self._map_depth = depth

        # Scenario player faction def
        if name == "factionDef" and parent == "playerFaction":
            self._arm_text(lambda v: setattr(self, "player_faction_def", v.strip()))
            return

        # Faction table (loadID -> def)
        if name == "li" and parent == "allFactions" and self._active_faction is None:
            self._active_faction = {"load_id": "", "fdef": ""}
            self._active_faction_depth = depth
            return
        if self._active_faction is not None and depth == self._active_faction_depth + 1:
            if name == "loadID":
                self._arm_text(lambda v, f=self._active_faction: f.__setitem__("load_id", v.strip()))
            elif name == "def":
                self._arm_text(lambda v, f=self._active_faction: f.__setitem__("fdef", v.strip()))
            return

        # Forcefully kept world pawns
        if name == "li" and parent == "pawnsForcefullyKeptAsWorldPawns":
            offset = self.parser.CurrentByteIndex
            self._arm_text(lambda v, off=offset: self._record_forced(v, off))
            return

        # Candidate entry detection (strictly top-level map Filth_* things
        # and direct <li> children of <worldPawns><pawnsDead>)
        if self._active_cand is None:
            if (
                self._map_depth > 0
                and depth == self._map_depth + 2
                and name == "thing"
                and parent == "things"
                and attrs.get("Class") == "Filth"
            ):
                start = self.parser.CurrentByteIndex
                self._active_cand = _Candidate(index=len(self.candidates), kind="filth", start=start, end=start)
                self._active_cand_depth = depth
                self._active_cand_paired = not self.window.is_self_closing(start)
                return
            if (
                self._in_world_pawns_depth > 0
                and depth == self._in_world_pawns_depth + 2
                and name == "li"
                and parent == "pawnsDead"
            ):
                start = self.parser.CurrentByteIndex
                self._active_cand = _Candidate(index=len(self.candidates), kind="dead_pawn", start=start, end=start)
                self._active_cand_depth = depth
                self._active_cand_paired = not self.window.is_self_closing(start)
                return
            return

        # Inside an active candidate: collect def, faction, primary <id>,
        # nested <id>s (apparel, inventory, equipment), and loadIDs.
        cand = self._active_cand
        rel = depth - self._active_cand_depth
        if name == "hediffs" and self._in_hediffs_depth == 0:
            self._in_hediffs_depth = depth
        if rel == 1:
            if name == "def":
                self._arm_text(lambda v, c=cand: setattr(c, "def_name", v.strip()))
            elif name == "id":
                self._arm_text(lambda v, c=cand: self._record_cand_id(c, v, primary=True))
            elif name == "faction" and cand.kind == "dead_pawn":
                self._arm_text(lambda v, c=cand: setattr(c, "faction", v.strip()))
            elif name == "loadID":
                self._arm_text(lambda v, c=cand, h=self._in_hediffs_depth > 0: self._record_load_id(c, v, h))
        else:
            if name == "id":
                self._arm_text(lambda v, c=cand: self._record_cand_id(c, v, primary=False))
            elif name == "loadID":
                self._arm_text(lambda v, c=cand, h=self._in_hediffs_depth > 0: self._record_load_id(c, v, h))

    def _record_forced(self, value: str, offset: int) -> None:
        cleaned = value.strip()
        if cleaned:
            self.forced_kept.append((cleaned, offset))

    @staticmethod
    def _record_cand_id(cand: _Candidate, value: str, *, primary: bool) -> None:
        cleaned = value.strip()
        if not cleaned:
            return
        if primary and not cand.primary_id:
            cand.primary_id = cleaned
        cand.all_ids.append(cleaned)

    @staticmethod
    def _record_load_id(cand: _Candidate, value: str, in_hediffs: bool) -> None:
        cleaned = value.strip()
        if not cleaned:
            return
        if cleaned.isdigit():
            if in_hediffs:
                cand.extra_tokens.add(f"Hediff_{cleaned}")
        else:
            cand.extra_tokens.add(cleaned)

    def _end(self, name: str) -> None:
        depth = len(self.names)
        if self._capture is not None and self._capture[2] == depth:
            sink, parts, _d = self._capture
            sink("".join(parts))
            self._capture = None
            self._capture_len = 0
            self.parser.CharacterDataHandler = None

        if self._active_cand is not None and depth == self._active_cand_depth:
            cand = self._active_cand
            end_idx = self.parser.CurrentByteIndex
            cand.end = (
                self.window.close_tag_end(end_idx, name)
                if self._active_cand_paired
                else end_idx
            )
            self._active_cand = None
            self._active_cand_depth = 0
            self._in_hediffs_depth = 0

            # Strictly conservative: filth must have <def>Filth_*</def>.
            if cand.kind == "dead_pawn" or (cand.kind == "filth" and cand.def_name.startswith("Filth_")):
                cand.index = len(self.candidates)
                for ident in cand.all_ids:
                    cand.tokens.update(_expand_id_tokens(ident))
                cand.tokens.update(cand.extra_tokens)
                self.candidates.append(cand)
        elif self._in_hediffs_depth == depth:
            self._in_hediffs_depth = 0

        if self._active_faction is not None and depth == self._active_faction_depth:
            fac = self._active_faction
            if fac["load_id"]:
                self.faction_defs[f"Faction_{fac['load_id']}"] = fac["fdef"]
            self._active_faction = None
            self._active_faction_depth = 0

        if depth == self._map_depth:
            self._map_depth = 0
        if depth == self._in_world_pawns_depth:
            self._in_world_pawns_depth = 0

        self.names.pop()


class _ReferenceScanner:
    """Pass 2: stream the entire save XML and record every external reference."""

    def __init__(
        self,
        candidates: list[_Candidate],
        token_to_candidates: dict[str, list[int]],
        forced_offsets: dict[int, set[int]],
    ) -> None:
        self.candidates = candidates
        self.token_to_candidates = token_to_candidates
        self.forced_offsets = forced_offsets
        self.max_token_len = max((len(t) for t in token_to_candidates), default=0)
        self.parser: expat.XMLParserType | None = None
        self.names: list[str] = []
        self.elem_starts: list[int] = []
        self.text_parts: list[str] = []
        self.text_len: int = 0

    def _record_token_hit(self, token: str, byte_offset: int, attr_name: str | None) -> None:
        cand_indices = self.token_to_candidates.get(token)
        if not cand_indices:
            return
        path = "/".join(self.names)
        if attr_name:
            path = f"{path}@{attr_name}"
        for idx in cand_indices:
            cand = self.candidates[idx]
            if cand.start <= byte_offset < cand.end:
                continue  # inside candidate's own span
            if byte_offset in self.forced_offsets.get(idx, ()):
                continue  # already recorded under more specific reason "forced_kept"
            cand.add_reason(
                RetentionReason(
                    reason="external_ref",
                    path=path,
                    token=token,
                    byte_offset=byte_offset,
                )
            )

    def _check_single_token(self, tok: str, byte_offset: int, attr_name: str | None) -> None:
        tokens = self.token_to_candidates
        if tok in tokens:
            self._record_token_hit(tok, byte_offset, attr_name)
        if "_" in tok:
            pos = tok.find("_")
            while pos != -1:
                prefix = tok[:pos]
                if prefix in tokens:
                    self._record_token_hit(prefix, byte_offset, attr_name)
                pos = tok.find("_", pos + 1)

    def _check_text(self, text: str, byte_offset: int, attr_name: str | None = None) -> None:
        stripped = text.strip()
        if not stripped:
            return
        if _IDENT_ONLY_RE.match(stripped):
            self._check_single_token(stripped, byte_offset, attr_name)
            return
        # Compound text (coordinates, log lines, lists, etc.)
        if stripped in self.token_to_candidates:
            self._record_token_hit(stripped, byte_offset, attr_name)
        for tok in _TOKEN_RE.findall(stripped):
            self._check_single_token(tok, byte_offset, attr_name)

    def _flush_text(self, *, keep_overlap: bool = False) -> None:
        if not self.text_parts:
            return
        combined = "".join(self.text_parts)
        byte_offset = self.elem_starts[-1] if self.elem_starts else 0
        self._check_text(combined, byte_offset)
        if keep_overlap and self.max_token_len > 0 and len(combined) > self.max_token_len:
            tail = combined[-self.max_token_len:]
            self.text_parts = [tail]
            self.text_len = len(tail)
        else:
            self.text_parts = []
            self.text_len = 0

    def _start(self, name: str, attrs: dict[str, str]) -> None:
        if self.text_parts:
            self._flush_text()
        self.names.append(name)
        elem_start = self.parser.CurrentByteIndex
        self.elem_starts.append(elem_start)
        if attrs:
            for attr_key, attr_val in attrs.items():
                if attr_val:
                    self._check_text(attr_val, elem_start, attr_name=attr_key)

    def _chars(self, data: str) -> None:
        if not data:
            return
        self.text_parts.append(data)
        self.text_len += len(data)
        if self.text_len >= CAPTURE_CAP:
            self._flush_text(keep_overlap=True)

    def _end(self, _name: str) -> None:
        if self.text_parts:
            self._flush_text()
        self.names.pop()
        self.elem_starts.pop()


def _write_excised_copy(
    source_path: Path,
    out_path: Path,
    removal_spans: list[tuple[int, int]],
) -> int:
    """Stream source XML to out_path while skipping sorted, non-overlapping spans."""
    spans = sorted(removal_spans)
    for (s1, e1), (s2, _e2) in zip(spans, spans[1:]):
        if e1 > s2:
            raise RuntimeError(f"overlapping removal spans: ({s1}, {e1}) and ({s2}, ...)")

    out_path.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(prefix=".rimsavexray-prune-", dir=str(out_path.parent))
    os.close(fd)
    tmp_path = Path(tmp_name)

    compress_out = out_path.name.lower().endswith(".gz")
    in_stream, _in_compressed = _open_stream(source_path)
    written_xml_bytes = 0
    try:
        out_stream = gzip.open(tmp_path, "wb") if compress_out else tmp_path.open("wb")
        try:
            pos = 0
            span_idx = 0
            total_spans = len(spans)
            while True:
                block = in_stream.read(CHUNK)
                if not block:
                    break
                block_end = pos + len(block)
                cursor = pos
                while span_idx < total_spans and spans[span_idx][0] < block_end:
                    s_start, s_end = spans[span_idx]
                    if s_end <= cursor:
                        span_idx += 1
                        continue
                    if s_start > cursor:
                        chunk_piece = block[cursor - pos : s_start - pos]
                        out_stream.write(chunk_piece)
                        written_xml_bytes += len(chunk_piece)
                    cursor = min(s_end, block_end)
                    if s_end <= block_end:
                        span_idx += 1
                    else:
                        break
                if cursor < block_end:
                    tail = block[cursor - pos :]
                    out_stream.write(tail)
                    written_xml_bytes += len(tail)
                pos = block_end
        finally:
            out_stream.close()
        os.replace(tmp_path, out_path)
    except BaseException:
        try:
            tmp_path.unlink(missing_ok=True)
        except OSError:
            pass
        raise
    finally:
        in_stream.close()

    return written_xml_bytes


def _apply_upfront_guards(
    collector: _CandidateCollector,
    *,
    prune_player_faction: bool,
) -> tuple[dict[str, list[int]], dict[int, set[int]]]:
    """Attach missing-id, player-faction, and forced-kept retention proofs and build token index."""
    player_faction_ids = {
        fac_ref
        for fac_ref, fdef in collector.faction_defs.items()
        if fdef and (fdef == collector.player_faction_def or fdef.startswith("Player"))
    }
    forced_lookup: dict[str, list[tuple[str, int]]] = {}
    for forced_val, forced_off in collector.forced_kept:
        for tok in _expand_id_tokens(forced_val):
            forced_lookup.setdefault(tok, []).append((forced_val, forced_off))

    token_to_candidates: dict[str, list[int]] = {}
    forced_offsets: dict[int, set[int]] = {}
    for cand in collector.candidates:
        if not cand.primary_id:
            cand.add_reason(
                RetentionReason(
                    reason="missing_id",
                    path=(
                        "savegame/game/world/worldPawns/pawnsDead/li"
                        if cand.kind == "dead_pawn"
                        else "savegame/game/maps/li/things/thing"
                    ),
                    token="",
                    byte_offset=cand.start,
                )
            )
        if cand.kind == "dead_pawn" and not prune_player_faction:
            if cand.faction and cand.faction in player_faction_ids:
                cand.add_reason(
                    RetentionReason(
                        reason="player_faction",
                        path="savegame/game/world/worldPawns/pawnsDead/li",
                        token=cand.faction,
                        byte_offset=cand.start,
                    )
                )
        seen_forced: set[int] = set()
        for tok in cand.tokens:
            for forced_val, forced_off in forced_lookup.get(tok, ()):
                if forced_off not in seen_forced:
                    seen_forced.add(forced_off)
                    cand.add_reason(
                        RetentionReason(
                            reason="forced_kept",
                            path="savegame/game/world/worldPawns/pawnsForcefullyKeptAsWorldPawns/li",
                            token=forced_val,
                            byte_offset=forced_off,
                        )
                    )
        if seen_forced:
            forced_offsets[cand.index] = seen_forced
        for tok in cand.tokens:
            token_to_candidates.setdefault(tok, []).append(cand.index)

    return token_to_candidates, forced_offsets


def prune_save(
    source_path: Path | str,
    *,
    output_path: Path | str | None = None,
    dry_run: bool = False,
    prune_player_faction: bool = False,
) -> PruneResult:
    """Conservatively prune unreferenced Filth_* and zero-referenced dead world pawns.

    Never modifies source_path in place. Writes to a verified copy (default
    <stem>.pruned.rws) unless dry_run=True, verifies source SHA-256 is unchanged,
    and runs stream_scan() on the written copy.
    """
    source = Path(source_path)
    if not source.is_file():
        raise UserError(f"{source}: no such file.")

    target: Path | None = None
    if not dry_run:
        target = Path(output_path) if output_path is not None else default_pruned_path(source)
        if target.expanduser().resolve() == source.expanduser().resolve():
            raise UserError(
                f"refusing to modify source save in place ({source}). "
                "Pass a different --prune-out path."
            )

    started = time.perf_counter()
    sha_before = sha256_of(source)

    # Pass 1: discover candidates and faction / forced-kept metadata.
    window = _StreamWindow()
    collector = _CandidateCollector(window)
    p1 = expat.ParserCreate()
    collector.parser = p1
    p1.StartElementHandler = collector._start
    p1.EndElementHandler = collector._end
    xml_bytes_before = _feed_expat_stream(source, p1, on_block=window.feed)

    token_to_candidates, forced_offsets = _apply_upfront_guards(
        collector, prune_player_faction=prune_player_faction
    )

    # Pass 2: stream the entire save XML for external references to any candidate token.
    if token_to_candidates:
        ref_scanner = _ReferenceScanner(collector.candidates, token_to_candidates, forced_offsets)
        p2 = expat.ParserCreate()
        ref_scanner.parser = p2
        p2.StartElementHandler = ref_scanner._start
        p2.EndElementHandler = ref_scanner._end
        p2.CharacterDataHandler = ref_scanner._chars
        _feed_expat_stream(source, p2)

    # Partition candidates into provably unreferenced (to prune) vs retained (with proof).
    to_prune: list[_Candidate] = []
    retained_by_ref: dict[str, list[dict]] = {}
    pruned_filth_ids: list[str] = []
    pruned_dead_pawn_ids: list[str] = []
    filth_candidates = 0
    dead_pawn_candidates = 0
    filth_retained = 0
    dead_pawns_retained = 0

    for cand in collector.candidates:
        if cand.kind == "filth":
            filth_candidates += 1
        else:
            dead_pawn_candidates += 1

        if cand.reasons:
            if cand.kind == "filth":
                filth_retained += 1
            else:
                dead_pawns_retained += 1
            retained_by_ref[cand.label_id] = [r.to_dict() for r in cand.reasons]
        else:
            to_prune.append(cand)
            if cand.kind == "filth":
                pruned_filth_ids.append(cand.primary_id)
            else:
                pruned_dead_pawn_ids.append(cand.primary_id)

    removal_spans = [(c.start, c.end) for c in to_prune]
    bytes_saved = sum(e - s for s, e in removal_spans)
    xml_bytes_after = xml_bytes_before - bytes_saved
    pruned_ids = pruned_filth_ids + pruned_dead_pawn_ids

    output_sha256 = ""
    post_scan: ScanResult | None = None
    if not dry_run and target is not None:
        written_xml = _write_excised_copy(source, target, removal_spans)
        if written_xml != xml_bytes_after:
            raise RuntimeError(
                f"pruned XML byte count mismatch: wrote {written_xml}, expected {xml_bytes_after}"
            )
        post_scan = stream_scan(target)
        if post_scan.xml_bytes != xml_bytes_after:
            raise RuntimeError(
                f"post-prune scan byte count mismatch: scanned {post_scan.xml_bytes}, expected {xml_bytes_after}"
            )
        output_sha256 = sha256_of(target)

    sha_after = sha256_of(source)
    if sha_after != sha_before:
        raise RuntimeError(
            f"source save SHA-256 changed during prune ({sha_before} != {sha_after})"
        )

    elapsed = time.perf_counter() - started
    return PruneResult(
        source_path=source,
        output_path=target,
        dry_run=dry_run,
        source_sha256_before=sha_before,
        source_sha256_after=sha_after,
        output_sha256=output_sha256,
        xml_bytes_before=xml_bytes_before,
        xml_bytes_after=xml_bytes_after,
        bytes_saved=bytes_saved,
        filth_candidates=filth_candidates,
        filth_pruned=len(pruned_filth_ids),
        filth_retained=filth_retained,
        dead_pawn_candidates=dead_pawn_candidates,
        dead_pawns_pruned=len(pruned_dead_pawn_ids),
        dead_pawns_retained=dead_pawns_retained,
        pruned_ids=pruned_ids,
        pruned_filth_ids=pruned_filth_ids,
        pruned_dead_pawn_ids=pruned_dead_pawn_ids,
        retained_by_ref=retained_by_ref,
        post_scan=post_scan,
        elapsed_seconds=elapsed,
    )


def format_prune_lines(result: PruneResult) -> list[str]:
    """Human-readable summary lines for CLI output."""
    mode = "dry-run (no file written)" if result.dry_run else f"wrote {result.output_path}"
    pct = (result.bytes_saved / result.xml_bytes_before * 100.0) if result.xml_bytes_before else 0.0
    lines = [
        f"prune ({mode})",
        f"  source          {result.source_path}",
        f"  source sha256   {result.source_sha256_before[:16]}... "
        f"({'untouched' if result.source_untouched else 'MODIFIED!'})",
        f"  xml bytes       {result.xml_bytes_before:,} -> {result.xml_bytes_after:,} "
        f"(-{result.bytes_saved:,} B, -{pct:.2f}%)",
        f"  filth           pruned {result.filth_pruned:,} / {result.filth_candidates:,} "
        f"(retained {result.filth_retained:,})",
        f"  dead worldpawns pruned {result.dead_pawns_pruned:,} / {result.dead_pawn_candidates:,} "
        f"(retained {result.dead_pawns_retained:,})",
    ]
    if result.retained_by_ref:
        reason_counts: dict[str, int] = {}
        for entries in result.retained_by_ref.values():
            primary_reason = entries[0]["reason"] if entries else "unknown"
            reason_counts[primary_reason] = reason_counts.get(primary_reason, 0) + 1
        breakdown = ", ".join(f"{k}={v}" for k, v in sorted(reason_counts.items()))
        lines.append(f"  retained proof  {len(result.retained_by_ref):,} items ({breakdown})")
    if result.post_scan is not None:
        lines.append(
            f"  verified copy   valid XML ({result.post_scan.xml_bytes:,} B, "
            f"filth={result.post_scan.filth:,}, dead pawns={result.post_scan.world_pawns_dead:,})"
        )
    return lines
