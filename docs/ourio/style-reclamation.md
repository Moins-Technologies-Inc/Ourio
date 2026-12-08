# Incremental Style Reclamation (`rio-vt`)

Feature ID: `OUR-038` (tracking: `Moins-Technologies-Inc/Ourio#100`)

## Problem

`rio-vt` interns cell SGR attributes `(fg, bg, underline_color, flags)` into 16-bit
`StyleId`s inside per-grid `StyleSet` (`0` = `DEFAULT_STYLE_ID`, cap `u16::MAX`).
Previously, `Grid::reclaim_styles` performed a full-ring mark-and-sweep over every
styled row in `Storage::inner` (visible rows, scrollback, and up to `MAX_CACHE_SIZE`
hidden cached rows). Under dense 24-bit truecolor output with deep scrollback, the
table saturated and re-walked the entire scrollback every `SWEEP_MIN_NOVEL = 4096`
novel interns.

## Design (B-lite: Non-Visible Cell Refcounting)

`StyleSet` tracks exact cell counts **only for non-visible rows** (scrollback plus
hidden cached rows in `Storage::inner`), leaving all per-cell print hot paths,
`Row<T>` (40 B), `Square` (8 B), and `Storage<T>` untouched:

- **`non_visible_refs: Vec<u32>`** (parallel to `styles`):
  - Bits `0..30` (`REFCOUNT_MASK = 0x7FFF_FFFF`) store the exact count of cells in
    non-visible rows whose `GridSquare::style_id_for_reclaim()` is `Some(id)`.
  - Bit `31` (`CANDIDATE_BIT = 1 << 31`) indicates whether `id` is currently queued
    in `zero_candidates: Vec<StyleId>`, providing O(1) deduplication and bounding
    `zero_candidates.len() <= u16::MAX`.
  - `DEFAULT_STYLE_ID` (`0`) and inline bg-only cells (`BgPalette`, `BgRgb`) are
    never counted, never queued, and never freed.
- **Lazy activation with bounded-cost cutoff (`styles_need_resync`, `cutoff_tripped`, `SWEEP_HIGH_WATER`, `boundary_cells_since_sweep`):**
  - `Grid::new` starts with `styles_need_resync = true` (untracked). While untracked,
    plain ASCII and light-colour sessions (such as build logs or `ls --color` with a
    handful of styles below `SWEEP_HIGH_WATER = 32,768`) skip the cold boundary hooks
    via a predictable boolean check on a byte in the hot scroll metadata cache line
    and pay zero per-row boundary overhead.
  - Crossing `SWEEP_HIGH_WATER` triggers a first sweep, which runs one full recount of
    the scrollback (same cost as baseline's full walk), clears `styles_need_resync`,
    and resets `boundary_cells_since_sweep = 0`. All subsequent sweeps while tracking
    stays active are incremental (`O(screen_lines * cols + candidates)`).
  - Between sweeps, each styled-row scan in `track_boundary_row` checks whether
    `boundary_cells_since_sweep + row.inner.len()` would exceed
    `non_visible_recount_budget = history_size.max(screen_lines) * columns` (one full
    recount's worth of scrollback cells, floored at one screen when scrollback is
    empty). If so, it sets `styles_need_resync = true` and `cutoff_tripped = true`
    before scanning the row.
  - Once `cutoff_tripped` is set, a subsequent non-saturated full-recount sweep leaves
    tracking off while `2 * evicted_since_last > history_size.max(screen_lines)` (so
    slow-sweep cycling workloads pay zero hook work after at most one tripped
    interval, matching baseline). Tracking re-enables automatically when saturated or
    when an interval completes with `2 * evicted_since_last <= history_size.max(screen_lines)`.
  - Primary and alternate screens own independent `StyleSet`s and tracking state.
- **Viewport-boundary hooks (`Grid::scroll_up`, `Grid::scroll_down`):**
  - Both `scroll_up` (`region.start == 0`) and `scroll_down` (`max_scroll_limit == 0`)
    keep the single upstream `rotate`/`swap`/`rotate_down` statements intact and wrap
    them only with `#[cold] #[inline(never)]` `pre_*_track` / `post_*_track` hooks
    guarded by `if !self.styles_need_resync`.
  - `pre_scroll_up_track`: if `positions > region.end.0`, sets `styles_need_resync =
    true` and returns (preventing `post_scroll_up_track` from running); otherwise calls
    `track_boundary_row(i, true)` on `Line(0)..Line(positions)`. `post_scroll_up_track`
    calls `track_boundary_row(i, false)` on `Line(region.end - positions)..Line(region.end)`
    before `Row::reset`. Sub-region scrolls (`region.start != 0`) do not cross the
    viewport boundary and do zero work.
  - `pre_scroll_down_track` / `post_scroll_down_track`: call `track_boundary_row` on
    displaced bottom rows before `rotate_down` and on `Line(0)..Line(positions)` after
    `rotate_down` and before `Row::reset`.
  - While tracking is active, unstyled rows (`!row.has_styles`) exit in O(1) without
    reading cells or spending budget, and styled rows coalesce contiguous runs of
    identical `StyleId`s into a single `add_non_visible_refs` / `sub_non_visible_refs`
    update per run.
- **Incremental `Grid::reclaim_styles`:**
  - Marks only styled visible rows (`Line(0)..Line(screen_lines)`) plus bounds-checked
    `cursor.template` and `saved_cursor.template` into a stack-local 8 KiB bitset
    (`visible_live`).
  - `StyleSet::sweep_candidates` drains `zero_candidates`: tombstoned or
    `non_visible_refs > 0` entries clear `CANDIDATE_BIT` and drop; entries marked in
    `visible_live` stay queued with `CANDIDATE_BIT` set so overwritten visible styles
    and former cursor templates are reclaimed on a later sweep; unmarked zero-ref
    entries are freed and trailing tombstones are truncated.
- **Cadence and saturation recovery:**
  - `evicted_zero_candidates` counts `dec_non_visible_ref` transitions from non-zero
    to zero (never incremented by `intern_slow`, full resync, or retained candidates).
  - At `u16::MAX` saturation, `should_sweep` triggers when
    `novel_since_sweep >= SWEEP_MIN_NOVEL (4096)` or
    `evicted_zero_candidates >= EVICTED_SWEEP_THRESHOLD (256)`.
  - `Grid::intern_style` also triggers `reclaim_styles` immediately when
    `styles_need_resync && style_set.is_saturated()`.

## Non-Visible Style Immutability Invariant

Callers obtaining `&mut Row<T>` via `Grid::index_mut(Line)` for a non-visible line
(`Line < 0`) must never mutate any cell's `style_id` or `content_tag` in place.
Existing callers only clear/set `Row::dirty` (`snapshot_visible`, `damage_range_rows`,
hint highlights) or clear `Wide::Narrow` on a soft-wrap seam (`write_cell`,
`split_wide_seam`), which never alters style bits.

## Full Resync Fallback (`styles_need_resync`)

Rare bulk layout/history mutations (`resize`, `clear_history`, `update_history`,
`reset`, `truncate`, `initialize_all`), `scroll_up` with `region.start == 0` and
`positions > region.end`, and defensive refcount anomaly checks set
`styles_need_resync = true`. `clear_history` (and `reset`) and shrinking
`update_history` also call `raw.truncate()` so explicitly discarded history rows
move to `Storage::free` rather than pinning style ids in the hidden cache on wide
grids (height shrinks keep the ring untruncated to avoid allocation churn during
resizes). Incremental boundary helpers become no-ops until the next
`reclaim_styles()` runs a one-time rebuild:

1. Clear `styles_need_resync`, zero `non_visible_refs`, clear `zero_candidates`,
   reset `evicted_zero_candidates`.
2. Add raw counts across all styled rows in `raw.rows()`, then subtract raw counts
   across styled visible rows while marking `visible_live` (+ cursor templates).
3. Sweep unmarked zero-ref live slots, queue marked zero-ref live slots once with
   `CANDIDATE_BIT`, truncate trailing tombstones, and re-arm `novel_needed`.
