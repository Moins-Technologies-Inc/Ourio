// Per-grid style intern table for cells.
//
// Each unique combination of (fg, bg, underline_color, sgr_flags) is hashed
// and assigned a `StyleId: u16`. The cell stores only the id; the actual
// style data lives in `StyleSet::styles`. This means:
//
//   - Most cells share `style_id == 0` (the default style) and require no
//     lookup at render time.
//   - A row of 200 characters with the same SGR state shares one id.
//   - The `Square` struct stays at u64.

use crate::config::colors::{AnsiColor, NamedColor};
use bitflags::bitflags;
use rustc_hash::FxHashMap;

/// Index into the per-grid `StyleSet`. Id `0` is always the default style
/// (`Style::default()`), so a freshly-zeroed cell renders correctly without
/// any lookup.
pub type StyleId = u16;

/// The id of the default style. Always present.
pub const DEFAULT_STYLE_ID: StyleId = 0;

bitflags! {
    /// SGR-related cell attributes that live inside the style table.
    /// Distinct from the per-cell flags that stay on `Square` (wide,
    /// wrapline, presence bits).
    #[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
    pub struct StyleFlags: u16 {
        const INVERSE          = 1 << 0;
        const BOLD             = 1 << 1;
        const ITALIC           = 1 << 2;
        const DIM              = 1 << 3;
        const HIDDEN           = 1 << 4;
        const STRIKEOUT        = 1 << 5;
        // One-hot underline kind in bits 6-10; at most one is set.
        const UNDERLINE        = 1 << 6;
        const DOUBLE_UNDERLINE = 1 << 7;
        const UNDERCURL        = 1 << 8;
        const DOTTED_UNDERLINE = 1 << 9;
        const DASHED_UNDERLINE = 1 << 10;
        const SLOW_BLINK       = 1 << 11;
        const RAPID_BLINK      = 1 << 12;
        const ALL_BLINK        = Self::SLOW_BLINK.bits() | Self::RAPID_BLINK.bits();
        const ALL_UNDERLINES   = Self::UNDERLINE.bits()
                               | Self::DOUBLE_UNDERLINE.bits()
                               | Self::UNDERCURL.bits()
                               | Self::DOTTED_UNDERLINE.bits()
                               | Self::DASHED_UNDERLINE.bits();
        // Combined intensity for shaping decisions.
        const DIM_BOLD         = Self::DIM.bits() | Self::BOLD.bits();
    }
}

/// The five one-hot underline kinds behind `StyleFlags` bits 6-10.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnderlineKind {
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

impl UnderlineKind {
    /// The one-hot `StyleFlags` bit for this kind.
    #[inline]
    pub fn flag(self) -> StyleFlags {
        match self {
            UnderlineKind::Single => StyleFlags::UNDERLINE,
            UnderlineKind::Double => StyleFlags::DOUBLE_UNDERLINE,
            UnderlineKind::Curly => StyleFlags::UNDERCURL,
            UnderlineKind::Dotted => StyleFlags::DOTTED_UNDERLINE,
            UnderlineKind::Dashed => StyleFlags::DASHED_UNDERLINE,
        }
    }
}

impl StyleFlags {
    /// Replace the underline kind (`None` removes it), keeping the kind
    /// bits one-hot. The write side of `underline_kind`.
    #[inline]
    pub fn set_underline(&mut self, kind: Option<UnderlineKind>) {
        self.remove(StyleFlags::ALL_UNDERLINES);
        if let Some(kind) = kind {
            self.insert(kind.flag());
        }
    }

    /// The underline kind these flags carry, or `None` without one. The
    /// kind bits are one-hot (`set_underline` keeps them so); the
    /// priority order here settles any corrupt state.
    #[inline]
    pub fn underline_kind(self) -> Option<UnderlineKind> {
        if self.contains(StyleFlags::UNDERLINE) {
            Some(UnderlineKind::Single)
        } else if self.contains(StyleFlags::DOUBLE_UNDERLINE) {
            Some(UnderlineKind::Double)
        } else if self.contains(StyleFlags::UNDERCURL) {
            Some(UnderlineKind::Curly)
        } else if self.contains(StyleFlags::DOTTED_UNDERLINE) {
            Some(UnderlineKind::Dotted)
        } else if self.contains(StyleFlags::DASHED_UNDERLINE) {
            Some(UnderlineKind::Dashed)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Style {
    pub fg: AnsiColor,
    pub bg: AnsiColor,
    pub underline_color: Option<AnsiColor>,
    pub flags: StyleFlags,
}

impl Style {
    /// Whether this style renders anything on a BLANK cell: a
    /// non-default background, an underline, a strikeout, or inverse
    /// (which paints the fg color as the cell's ground). Fg-only
    /// attributes (color, bold, dim, italic, hidden, blink) draw
    /// nothing without a glyph. The single authority for
    /// serialization trimming; renderers adding a new visible-on-blank
    /// attribute (an overline, say) must extend this, or snapshots
    /// will silently trim cells that render.
    #[inline]
    pub fn renders_on_blank(&self) -> bool {
        self.bg != AnsiColor::Named(NamedColor::Background)
            || self.flags.underline_kind().is_some()
            || self
                .flags
                .intersects(StyleFlags::STRIKEOUT | StyleFlags::INVERSE)
    }
}

impl Default for Style {
    #[inline]
    fn default() -> Self {
        Self {
            fg: AnsiColor::Named(NamedColor::Foreground),
            bg: AnsiColor::Named(NamedColor::Background),
            underline_color: None,
            flags: StyleFlags::empty(),
        }
    }
}

/// Interning table for `Style` values, owned per-grid.
#[derive(Clone, Debug)]
pub struct StyleSet {
    styles: Vec<Style>,
    /// Lossless 128-bit packing of each interned style, parallel to
    /// `styles`. Memo verification and hashmap lookups compare/hash this
    /// single word instead of walking `Style`'s enum fields.
    packed: Vec<u128>,
    lookup: FxHashMap<u128, StyleId>,
    /// Direct-mapped cache of candidate ids fronting `lookup`; slots are
    /// verified against `packed`, so a stale slot misses, never lies.
    memo: [StyleId; MEMO_SLOTS],
    /// Ids freed by `sweep_unmarked`, reused before growing `styles`.
    free: Vec<StyleId>,
    /// Novel interns (lookup misses, including ones that failed at the
    /// id cap) since the last sweep. Drives the sweep cadence.
    novel_since_sweep: usize,
    /// Novel interns required before the next sweep. Re-armed by each
    /// sweep to the number of ids it freed (with a floor), so a sweep
    /// that reclaimed plenty allows the next one as soon as those ids
    /// are used up, instead of stranding novel styles on the default
    /// fallback for the remainder of a fixed cadence.
    novel_needed: usize,
    /// Per-id count of cells in non-visible rows (scrollback + hidden cache)
    /// referencing this style (bits 0..30), plus `CANDIDATE_BIT` (bit 31)
    /// indicating membership in `zero_candidates`. Always parallel to `styles`.
    non_visible_refs: Vec<u32>,
    /// Style ids whose non-visible refcount is (or was recently) zero and
    /// may be reclaimable if also absent from visible rows and cursor templates.
    /// Deduplicated via `CANDIDATE_BIT`, so `len() <= u16::MAX`.
    zero_candidates: Vec<StyleId>,
    /// Count of `dec_non_visible_ref` transitions from non-zero to 0 since the
    /// last sweep. Drives timely saturation recovery when styled rows evict.
    evicted_zero_candidates: usize,
    #[cfg(test)]
    sweep_high_water: usize,
}

const MEMO_BITS: u32 = 10;
const MEMO_SLOTS: usize = 1 << MEMO_BITS;

/// `pack_style` output never sets bits above 111 (flags occupy 96..112),
/// so this can never collide with a real key. Freed slots hold it so a
/// stale memo candidate verifies against it and misses.
const TOMBSTONE_KEY: u128 = 1 << 127;

/// Lower bound for the novel-intern count between sweeps. Counting
/// misses that failed at the id cap keeps sweeps, and therefore
/// recovery, coming even while interns fall back to the default style.
const SWEEP_MIN_NOVEL: usize = 4096;

/// No sweep runs while the table is smaller than this, no matter the
/// cadence: sessions with modest style sets never pay the sweep,
/// and after a spike the trailing-tombstone truncation can drop the
/// table back below it.
const SWEEP_HIGH_WATER: usize = 32768;

/// Number of non-visible-refcount-to-zero eviction transitions that triggers
/// a sweep when the table is saturated at `u16::MAX`.
const EVICTED_SWEEP_THRESHOLD: usize = 256;

/// Bit 31 of `non_visible_refs[id]`: set while `id` is queued in `zero_candidates`.
const CANDIDATE_BIT: u32 = 1 << 31;

/// Bits 0..30 of `non_visible_refs[id]`: exact cell count across non-visible rows.
const REFCOUNT_MASK: u32 = 0x7FFF_FFFF;

/// Pack a style into a unique `u128`: 32 bits per color (tag + payload),
/// 32 for the optional underline color, the flag bits on top. Injective,
/// so equality of packings IS equality of styles.
#[inline]
fn pack_style(style: &Style) -> u128 {
    #[inline]
    fn color_key(c: AnsiColor) -> u32 {
        match c {
            AnsiColor::Named(n) => 0x0100_0000 | (n as u32),
            AnsiColor::Indexed(i) => 0x0200_0000 | (i as u32),
            AnsiColor::Spec(rgb) => {
                0x0400_0000 | ((rgb.r as u32) << 16 | (rgb.g as u32) << 8 | rgb.b as u32)
            }
        }
    }
    let underline = match style.underline_color {
        None => 0u32,
        Some(c) => 0x0800_0000 | color_key(c),
    };
    (color_key(style.fg) as u128)
        | (color_key(style.bg) as u128) << 32
        | (underline as u128) << 64
        | (style.flags.bits() as u128) << 96
}

/// Direct-mapped slot for a packed style: a cheap multiply-fold.
#[inline]
fn memo_index(key: u128) -> usize {
    let folded = (key as u64) ^ (key >> 64) as u64;
    let h = (folded as u32 ^ (folded >> 32) as u32).wrapping_mul(0x9E37_79B9);
    (h >> (32 - MEMO_BITS)) as usize
}

impl PartialEq for StyleSet {
    fn eq(&self, other: &Self) -> bool {
        // Two style sets are considered equal if they intern the same set
        // of styles in the same id order. Used by snapshot diffing.
        self.styles == other.styles
    }
}

impl StyleSet {
    /// Create a new style set with the default style pre-interned at id 0.
    pub fn new() -> Self {
        let default_style = Style::default();
        let key = pack_style(&default_style);
        let mut lookup = FxHashMap::default();
        lookup.insert(key, DEFAULT_STYLE_ID);
        Self {
            styles: vec![default_style],
            packed: vec![key],
            lookup,
            memo: [DEFAULT_STYLE_ID; MEMO_SLOTS],
            free: Vec::new(),
            novel_since_sweep: 0,
            novel_needed: SWEEP_MIN_NOVEL,
            non_visible_refs: vec![0],
            zero_candidates: Vec::new(),
            evicted_zero_candidates: 0,
            #[cfg(test)]
            sweep_high_water: SWEEP_HIGH_WATER,
        }
    }

    /// Look up the style for an id. Returns the default style for unknown
    /// ids (defensive — should never happen in practice).
    ///
    /// Hot path note: this is called once per cell during rendering, so the
    /// `id == 0` (default style) check is intentionally inlined first. The
    /// overwhelming majority of cells in a typical terminal use the default
    /// style; that branch becomes a single compare + copy of a constant.
    #[inline(always)]
    pub fn get(&self, id: StyleId) -> Style {
        if id == DEFAULT_STYLE_ID {
            return Style::default();
        }
        // Safety: ids are only ever produced by `intern`, which guarantees
        // they index into `self.styles`. The bounds check is provably dead
        // on the hot path but the optimizer doesn't always remove it.
        // We still fall back to the default if the slot is somehow gone.
        self.styles
            .get(id as usize)
            .copied()
            .unwrap_or_else(Style::default)
    }

    /// Intern a style and return its id. If the style already exists,
    /// returns the existing id. If not, inserts it, reusing a swept id
    /// when one is free.
    ///
    /// Saturates at `u16::MAX` styles per grid: any attempt to intern beyond
    /// that returns `DEFAULT_STYLE_ID`. `Grid::reclaim_styles` sweeps
    /// unreferenced ids before the cap is reached, so hitting it means the
    /// grid genuinely displays 65k distinct styles at once.
    pub fn intern(&mut self, style: Style) -> StyleId {
        let key = pack_style(&style);
        let slot = memo_index(key);
        let cand = self.memo[slot];
        if let Some(&packed) = self.packed.get(cand as usize) {
            if packed == key {
                return cand;
            }
        }
        let id = self.intern_slow(style, key);
        self.memo[slot] = id;
        id
    }

    fn intern_slow(&mut self, style: Style, key: u128) -> StyleId {
        if let Some(&id) = self.lookup.get(&key) {
            return id;
        }
        self.novel_since_sweep += 1;
        let id = match self.free.pop() {
            Some(id) => {
                let idx = id as usize;
                if let Some(slot) = self.styles.get_mut(idx) {
                    *slot = style;
                }
                if let Some(slot) = self.packed.get_mut(idx) {
                    *slot = key;
                }
                if let Some(slot) = self.non_visible_refs.get_mut(idx) {
                    *slot = CANDIDATE_BIT;
                }
                self.zero_candidates.push(id);
                id
            }
            None => {
                if self.styles.len() >= u16::MAX as usize {
                    tracing::warn!(
                        component = "rio_vt::style",
                        live_styles = self.styles.len(),
                        free_count = self.free.len(),
                        "style_set_saturated"
                    );
                    return DEFAULT_STYLE_ID;
                }
                let id = self.styles.len() as StyleId;
                self.styles.push(style);
                self.packed.push(key);
                self.non_visible_refs.push(CANDIDATE_BIT);
                self.zero_candidates.push(id);
                id
            }
        };
        self.lookup.insert(key, id);
        id
    }

    #[inline(always)]
    pub(crate) fn sweep_high_water(&self) -> usize {
        #[cfg(test)]
        {
            self.sweep_high_water
        }
        #[cfg(not(test))]
        {
            SWEEP_HIGH_WATER
        }
    }

    /// Whether the caller should run a reclamation sweep before the next
    /// intern: freed ids ran out, the table is past the high-water mark,
    /// and either enough novel interns arrived or (at saturation) enough
    /// non-visible styles dropped to zero refs.
    #[inline]
    pub fn should_sweep(&self) -> bool {
        self.should_sweep_with_resync(false)
    }

    /// Like [`Self::should_sweep`], also triggering immediately when saturated
    /// and a full resync is pending (e.g. after `clear_history` or shrinking
    /// `update_history`). Putting both checks behind the single high-water
    /// guard keeps the common below-threshold `intern_style` path identical to
    /// a single `should_sweep` check.
    #[inline]
    pub(crate) fn should_sweep_with_resync(&self, resync_pending: bool) -> bool {
        if !self.free.is_empty() || self.styles.len() < self.sweep_high_water() {
            return false;
        }
        if self.styles.len() >= u16::MAX as usize {
            return resync_pending
                || self.novel_since_sweep >= SWEEP_MIN_NOVEL
                || self.evicted_zero_candidates >= EVICTED_SWEEP_THRESHOLD;
        }
        self.novel_since_sweep >= self.novel_needed
    }

    /// Whether the table is at its `u16::MAX` id cap with no free slots.
    #[inline]
    pub(crate) fn is_saturated(&self) -> bool {
        self.free.is_empty() && self.styles.len() >= u16::MAX as usize
    }

    /// Add `delta` to the non-visible cell refcount for `id`. Returns `false`
    /// if an overflow or out-of-range id was detected (caller triggers resync).
    #[inline]
    pub(crate) fn add_non_visible_refs(&mut self, id: StyleId, delta: u32) -> bool {
        if id == DEFAULT_STYLE_ID || delta == 0 {
            return true;
        }
        let Some(slot) = self.non_visible_refs.get_mut(id as usize) else {
            debug_assert!(false, "non_visible_refs out of bounds on inc: id={id}");
            tracing::error!(
                component = "rio_vt::style",
                style_id = id,
                kind = "overflow",
                "style_refcount_anomaly_resync"
            );
            return false;
        };
        let count = *slot & REFCOUNT_MASK;
        let Some(new_count) = count.checked_add(delta).filter(|&n| n <= REFCOUNT_MASK)
        else {
            debug_assert!(false, "non_visible_refs overflow: id={id} delta={delta}");
            tracing::error!(
                component = "rio_vt::style",
                style_id = id,
                kind = "overflow",
                "style_refcount_anomaly_resync"
            );
            return false;
        };
        *slot = (*slot & CANDIDATE_BIT) | new_count;
        true
    }

    /// Subtract `delta` from the non-visible cell refcount for `id`. Returns
    /// `false` if an underflow or out-of-range id was detected (caller triggers resync).
    #[inline]
    pub(crate) fn sub_non_visible_refs(&mut self, id: StyleId, delta: u32) -> bool {
        if id == DEFAULT_STYLE_ID || delta == 0 {
            return true;
        }
        let Some(slot) = self.non_visible_refs.get_mut(id as usize) else {
            debug_assert!(false, "non_visible_refs out of bounds on dec: id={id}");
            tracing::error!(
                component = "rio_vt::style",
                style_id = id,
                kind = "underflow",
                "style_refcount_anomaly_resync"
            );
            return false;
        };
        let count = *slot & REFCOUNT_MASK;
        let Some(new_count) = count.checked_sub(delta) else {
            debug_assert!(false, "non_visible_refs underflow: id={id} delta={delta}");
            tracing::error!(
                component = "rio_vt::style",
                style_id = id,
                kind = "underflow",
                "style_refcount_anomaly_resync"
            );
            return false;
        };
        if new_count == 0 {
            self.evicted_zero_candidates += 1;
            if (*slot & CANDIDATE_BIT) == 0 {
                *slot = CANDIDATE_BIT;
                self.zero_candidates.push(id);
            } else {
                *slot = CANDIDATE_BIT;
            }
        } else {
            *slot = (*slot & CANDIDATE_BIT) | new_count;
        }
        true
    }

    /// Increment the non-visible cell refcount for `id` by 1.
    #[cfg(test)]
    #[inline]
    pub(crate) fn inc_non_visible_ref(&mut self, id: StyleId) -> bool {
        self.add_non_visible_refs(id, 1)
    }

    /// Incremental sweep over `zero_candidates`: free every candidate whose
    /// non-visible refcount is zero and whose bit is unset in `visible_live`.
    /// Returns `(candidates_checked, freed)`.
    pub(crate) fn sweep_candidates(&mut self, visible_live: &[u64]) -> (usize, usize) {
        self.novel_since_sweep = 0;
        self.evicted_zero_candidates = 0;
        let mut cands = std::mem::take(&mut self.zero_candidates);
        let candidates_checked = cands.len();
        let mut freed = 0usize;
        let styles_len = self.styles.len();

        cands.retain(|&id| {
            let idx = id as usize;
            if idx == 0 || idx >= styles_len {
                return false;
            }
            let Some(&key) = self.packed.get(idx) else {
                return false;
            };
            let Some(ref_slot) = self.non_visible_refs.get_mut(idx) else {
                return false;
            };
            let count = *ref_slot & REFCOUNT_MASK;
            if key == TOMBSTONE_KEY || count > 0 {
                *ref_slot = count;
                return false;
            }
            let is_visible = visible_live
                .get(idx / 64)
                .is_some_and(|&word| word & (1u64 << (idx % 64)) != 0);
            if is_visible {
                return true;
            }
            *ref_slot = 0;
            self.lookup.remove(&key);
            if let Some(p) = self.packed.get_mut(idx) {
                *p = TOMBSTONE_KEY;
            }
            if let Some(s) = self.styles.get_mut(idx) {
                *s = Style::default();
            }
            self.free.push(id);
            freed += 1;
            false
        });
        self.zero_candidates = cands;
        self.novel_needed = freed.max(SWEEP_MIN_NOVEL);
        self.truncate_trailing_tombstones(freed > 0);
        (candidates_checked, freed)
    }

    /// Prepare for a full resync rebuild of `non_visible_refs` and `zero_candidates`.
    pub(crate) fn begin_full_resync(&mut self) {
        self.non_visible_refs.fill(0);
        self.zero_candidates.clear();
        self.evicted_zero_candidates = 0;
    }

    /// Raw non-visible count increment used exclusively during full resync.
    #[inline]
    pub(crate) fn raw_inc_non_visible_ref(&mut self, id: StyleId) {
        if id == DEFAULT_STYLE_ID {
            return;
        }
        if let Some(slot) = self.non_visible_refs.get_mut(id as usize) {
            *slot = slot.saturating_add(1).min(REFCOUNT_MASK);
        }
    }

    /// Raw non-visible count decrement used exclusively during full resync.
    #[inline]
    pub(crate) fn raw_dec_non_visible_ref(&mut self, id: StyleId) {
        if id == DEFAULT_STYLE_ID {
            return;
        }
        if let Some(slot) = self.non_visible_refs.get_mut(id as usize) {
            debug_assert!(*slot > 0, "full resync underflow on style id {id}");
            *slot = slot.saturating_sub(1);
        }
    }

    /// Finish a full resync: free unmarked zero-ref slots, enqueue live
    /// zero-ref slots once with `CANDIDATE_BIT`, and truncate trailing tombstones.
    pub(crate) fn finish_full_resync(
        &mut self,
        visible_live: &[u64],
        min_novel: usize,
    ) -> usize {
        let mut freed = 0usize;
        for id in 1..self.styles.len() {
            let Some(&key) = self.packed.get(id) else {
                break;
            };
            if key == TOMBSTONE_KEY {
                if let Some(slot) = self.non_visible_refs.get_mut(id) {
                    *slot = 0;
                }
                continue;
            }
            let count = self.non_visible_refs.get(id).copied().unwrap_or(0);
            if count == 0 {
                let is_visible = visible_live
                    .get(id / 64)
                    .is_some_and(|&word| word & (1u64 << (id % 64)) != 0);
                if !is_visible {
                    self.lookup.remove(&key);
                    if let Some(p) = self.packed.get_mut(id) {
                        *p = TOMBSTONE_KEY;
                    }
                    if let Some(s) = self.styles.get_mut(id) {
                        *s = Style::default();
                    }
                    self.free.push(id as StyleId);
                    freed += 1;
                } else {
                    if let Some(slot) = self.non_visible_refs.get_mut(id) {
                        *slot = CANDIDATE_BIT;
                    }
                    self.zero_candidates.push(id as StyleId);
                }
            }
        }
        self.truncate_trailing_tombstones(freed > 0);
        self.novel_since_sweep = 0;
        self.evicted_zero_candidates = 0;
        self.novel_needed = freed.max(min_novel).max(SWEEP_MIN_NOVEL);
        freed
    }

    fn truncate_trailing_tombstones(&mut self, scrub_lists: bool) {
        while self.styles.len() > 1 && self.packed.last() == Some(&TOMBSTONE_KEY) {
            self.styles.pop();
            self.packed.pop();
            self.non_visible_refs.pop();
        }
        if scrub_lists {
            let len = self.styles.len();
            self.free.retain(|&id| (id as usize) < len);
            self.zero_candidates.retain(|&id| (id as usize) < len);
        }
    }

    /// Free every non-default id whose bit is unset in `live`, making it
    /// reusable by later interns. `live` is a bitset indexed by id;
    /// callers mark every id still referenced by a cell or cursor
    /// template before calling, and pass `min_novel` to scale the
    /// re-arm floor with the cost of the mark walk. Freed slots keep
    /// the default style so a stale read renders defensively rather
    /// than garbage.
    pub fn sweep_unmarked(&mut self, live: &[u64], min_novel: usize) {
        self.novel_since_sweep = 0;
        self.evicted_zero_candidates = 0;
        let mut freed = 0usize;
        for id in 1..self.styles.len() {
            if live
                .get(id / 64)
                .is_some_and(|&word| word & (1u64 << (id % 64)) != 0)
            {
                continue;
            }
            let Some(&key) = self.packed.get(id) else {
                break;
            };
            if key == TOMBSTONE_KEY {
                continue;
            }
            self.lookup.remove(&key);
            if let Some(p) = self.packed.get_mut(id) {
                *p = TOMBSTONE_KEY;
            }
            if let Some(s) = self.styles.get_mut(id) {
                *s = Style::default();
            }
            if let Some(r) = self.non_visible_refs.get_mut(id) {
                *r = 0;
            }
            self.free.push(id as StyleId);
            freed += 1;
        }
        self.novel_needed = freed.max(min_novel).max(SWEEP_MIN_NOVEL);
        // Drop trailing tombstoned slots so a one-off style spike doesn't
        // permanently inflate every later table copy. Ids past the new
        // length resolve through `get`'s default fallback, and a stale
        // memo candidate past the length fails the `packed.get` verify.
        while self.styles.len() > 1 && self.packed.last() == Some(&TOMBSTONE_KEY) {
            self.styles.pop();
            self.packed.pop();
            self.non_visible_refs.pop();
        }
        if freed > 0 {
            let len = self.styles.len();
            self.free.retain(|&id| (id as usize) < len);
            self.zero_candidates.retain(|&id| {
                let idx = id as usize;
                idx < len && self.packed.get(idx) != Some(&TOMBSTONE_KEY)
            });
        }
    }

    #[inline]
    pub fn styles(&self) -> &[Style] {
        &self.styles
    }

    /// Number of distinct styles currently interned.
    #[inline]
    pub fn len(&self) -> usize {
        self.styles.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.styles.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn non_visible_refcount(&self, id: StyleId) -> u32 {
        self.non_visible_refs
            .get(id as usize)
            .map_or(0, |&v| v & REFCOUNT_MASK)
    }

    #[cfg(test)]
    pub(crate) fn non_visible_refs_len(&self) -> usize {
        self.non_visible_refs.len()
    }

    #[cfg(test)]
    pub(crate) fn zero_candidates(&self) -> &[StyleId] {
        &self.zero_candidates
    }

    #[cfg(test)]
    pub(crate) fn evicted_zero_candidates(&self) -> usize {
        self.evicted_zero_candidates
    }

    #[cfg(test)]
    pub(crate) fn has_candidate_bit(&self, id: StyleId) -> bool {
        self.non_visible_refs
            .get(id as usize)
            .is_some_and(|&v| (v & CANDIDATE_BIT) != 0)
    }

    #[cfg(test)]
    pub(crate) fn is_tombstoned(&self, id: StyleId) -> bool {
        self.packed.get(id as usize) == Some(&TOMBSTONE_KEY)
    }

    #[cfg(test)]
    pub(crate) fn set_sweep_high_water_for_test(&mut self, high_water: usize) {
        self.sweep_high_water = high_water;
    }
}

impl Default for StyleSet {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_style_at_id_zero() {
        let set = StyleSet::new();
        assert_eq!(set.get(DEFAULT_STYLE_ID), Style::default());
        assert_eq!(set.len(), 1);
    }

    #[test]
    fn intern_returns_existing_id() {
        let mut set = StyleSet::new();
        let s = Style {
            fg: AnsiColor::Named(NamedColor::Red),
            ..Style::default()
        };
        let id1 = set.intern(s);
        let id2 = set.intern(s);
        assert_eq!(id1, id2);
        assert_ne!(id1, DEFAULT_STYLE_ID);
        assert_eq!(set.len(), 2);
    }

    #[test]
    fn sweep_frees_and_reuses_ids() {
        let mut set = StyleSet::new();
        let red = Style {
            fg: AnsiColor::Named(NamedColor::Red),
            ..Style::default()
        };
        let blue = Style {
            fg: AnsiColor::Named(NamedColor::Blue),
            ..Style::default()
        };
        // Blue first so the swept slot is interior (red stays live at the
        // tail) and exercises tombstone + reuse rather than truncation.
        let blue_id = set.intern(blue);
        let red_id = set.intern(red);

        // Keep red alive, sweep blue.
        let mut live = vec![0u64; crate::crosswords::grid::ID_BITSET_WORDS];
        live[red_id as usize / 64] |= 1u64 << (red_id % 64);
        set.sweep_unmarked(&live, 0);

        // Red survives with its id; blue's slot reads as default.
        assert_eq!(set.intern(red), red_id);
        assert_eq!(set.get(blue_id), Style::default());

        // The freed id is reused before the table grows.
        let len = set.len();
        let green = Style {
            fg: AnsiColor::Named(NamedColor::Green),
            ..Style::default()
        };
        assert_eq!(set.intern(green), blue_id);
        assert_eq!(set.get(blue_id), green);
        assert_eq!(set.len(), len);

        // Re-interning the swept style allocates a fresh id.
        assert_ne!(set.intern(blue), blue_id);
    }

    #[test]
    fn sweep_truncates_trailing_tombstones() {
        let mut set = StyleSet::new();
        let red = Style {
            fg: AnsiColor::Named(NamedColor::Red),
            ..Style::default()
        };
        let blue = Style {
            fg: AnsiColor::Named(NamedColor::Blue),
            ..Style::default()
        };
        let red_id = set.intern(red);
        let blue_id = set.intern(blue);

        // Keep red alive; blue is the trailing slot and gets truncated.
        let mut live = vec![0u64; crate::crosswords::grid::ID_BITSET_WORDS];
        live[red_id as usize / 64] |= 1u64 << (red_id % 64);
        set.sweep_unmarked(&live, 0);
        assert_eq!(set.len(), 2);
        assert_eq!(set.get(blue_id), Style::default());
        assert_eq!(set.get(red_id), red);

        // Fresh interns regrow from the truncated end.
        let green = Style {
            fg: AnsiColor::Named(NamedColor::Green),
            ..Style::default()
        };
        assert_eq!(set.intern(green), blue_id);
        assert_eq!(set.len(), 3);
    }

    #[test]
    fn sweep_cadence_counts_novel_interns() {
        use crate::config::colors::ColorRgb;
        let mut set = StyleSet::new();
        assert!(!set.should_sweep());
        // Past both gates: enough novel interns AND past the high-water
        // table size, with no freed ids available.
        for i in 0..SWEEP_HIGH_WATER {
            set.intern(Style {
                fg: AnsiColor::Spec(ColorRgb {
                    r: (i >> 8) as u8,
                    g: (i & 0xFF) as u8,
                    b: 0,
                }),
                ..Style::default()
            });
        }
        assert!(set.should_sweep());

        // A sweep resets the cadence even when nothing is freed, so a
        // fully-live table can't re-trigger a sweep per intern.
        let live = vec![u64::MAX; crate::crosswords::grid::ID_BITSET_WORDS];
        set.sweep_unmarked(&live, 0);
        assert!(!set.should_sweep());
    }

    #[test]
    fn sweep_rearm_respects_min_novel_floor() {
        use crate::config::colors::ColorRgb;
        fn distinct(i: usize) -> Style {
            Style {
                fg: AnsiColor::Spec(ColorRgb {
                    r: (i & 0xFF) as u8,
                    g: ((i >> 8) & 0xFF) as u8,
                    b: ((i >> 16) & 0xFF) as u8,
                }),
                ..Style::default()
            }
        }

        let mut set = StyleSet::new();
        for i in 0..SWEEP_HIGH_WATER {
            set.intern(distinct(i));
        }

        // Everything live, nothing freed: the caller-provided floor
        // re-arms the cadence.
        let live = vec![u64::MAX; crate::crosswords::grid::ID_BITSET_WORDS];
        set.sweep_unmarked(&live, 9_999);
        assert!(!set.should_sweep());
        for i in 0..9_998 {
            set.intern(distinct(SWEEP_HIGH_WATER + i));
        }
        assert!(!set.should_sweep());
        set.intern(distinct(SWEEP_HIGH_WATER + 9_998));
        assert!(set.should_sweep());
    }

    #[test]
    fn distinct_styles_get_distinct_ids() {
        let mut set = StyleSet::new();
        let red = Style {
            fg: AnsiColor::Named(NamedColor::Red),
            ..Style::default()
        };
        let blue = Style {
            fg: AnsiColor::Named(NamedColor::Blue),
            ..Style::default()
        };
        assert_ne!(set.intern(red), set.intern(blue));
        assert_eq!(set.len(), 3);
    }

    #[test]
    fn sweep_unmarked_keeps_non_visible_refs_and_candidates_in_sync() {
        let mut set = StyleSet::new();
        assert_eq!(set.non_visible_refs_len(), set.len());

        let red = Style {
            fg: AnsiColor::Named(NamedColor::Red),
            ..Style::default()
        };
        let blue = Style {
            fg: AnsiColor::Named(NamedColor::Blue),
            ..Style::default()
        };
        let green = Style {
            fg: AnsiColor::Named(NamedColor::Green),
            ..Style::default()
        };
        // Blue is interior (1), red stays live (2), green is trailing (3).
        let blue_id = set.intern(blue);
        let red_id = set.intern(red);
        let green_id = set.intern(green);
        assert_eq!(set.non_visible_refs_len(), set.len());

        // Give blue and red non-zero non-visible refcounts before sweeping so
        // checking `non_visible_refcount(blue_id) == 0` after sweep is non-vacuous (F3).
        assert!(set.inc_non_visible_ref(blue_id));
        assert!(set.inc_non_visible_ref(red_id));
        assert_eq!(set.non_visible_refcount(blue_id), 1);
        assert_eq!(set.non_visible_refcount(red_id), 1);

        // Keep only red live; blue (interior) and green (trailing) are swept.
        let mut live = vec![0u64; crate::crosswords::grid::ID_BITSET_WORDS];
        live[red_id as usize / 64] |= 1u64 << (red_id % 64);
        set.sweep_unmarked(&live, 0);

        // Trailing tombstone (green) truncated; non_visible_refs matches styles.len().
        assert_eq!(set.len(), 3);
        assert_eq!(set.non_visible_refs_len(), set.len());
        // Interior freed slot (blue) has count zeroed and candidate bit cleared;
        // surviving live slot (red) retains its non-visible refcount.
        assert_eq!(set.non_visible_refcount(blue_id), 0);
        assert_eq!(set.non_visible_refcount(red_id), 1);
        assert!(!set.has_candidate_bit(blue_id));
        assert!(!set.zero_candidates().contains(&blue_id));
        assert!(!set.zero_candidates().contains(&green_id));
        assert_eq!(set.evicted_zero_candidates(), 0);

        // Reusing blue's slot via intern re-arms it cleanly without duplicating candidates.
        let yellow = Style {
            fg: AnsiColor::Named(NamedColor::Yellow),
            ..Style::default()
        };
        let reused = set.intern(yellow);
        assert_eq!(reused, blue_id);
        assert_eq!(set.non_visible_refs_len(), set.len());
        assert_eq!(set.non_visible_refcount(reused), 0);
        assert!(set.has_candidate_bit(reused));
        let occurrences = set
            .zero_candidates()
            .iter()
            .filter(|&&id| id == reused)
            .count();
        assert_eq!(occurrences, 1);
    }
}
