//! `WireCell`, `WireColor`, cursor metadata, and typed `graphics`-section records
//! (`kind = 0..=10`) for Zellij `v0.46.1` `structured_render` frames.
//!
//! # Example
//!
//! ```
//! use ourio_renderframe::records::WireColor;
//!
//! let encoded = WireColor::Rgb(0x12, 0x34, 0x56).encode();
//! assert_eq!(WireColor::decode(encoded), WireColor::Rgb(0x12, 0x34, 0x56));
//! ```

mod codec;

pub use codec::{decode_typed_records, encode_typed_record};
pub(crate) use codec::{take_u16, take_u32, take_u64};

/// Base value for `WireCell::ch` indicating a grapheme cluster reference (`ch - CLUSTER_CH_BASE`).
pub const CLUSTER_CH_BASE: u32 = 0x0011_0000;
/// Maximum byte length of a single UTF-8 grapheme cluster entry (4 KiB).
pub const MAX_CLUSTER_ENTRY_LEN: usize = 4 * 1024;
/// Maximum total payload byte length of a `ClusterRecord` (1 MiB).
pub const MAX_CLUSTER_RECORD_LEN: usize = 1024 * 1024;
/// Sentinel link ID meaning "no hyperlink".
pub const LINK_NONE: u8 = 0;
/// Maximum byte length of a single hyperlink URI (2048 B).
pub const MAX_LINK_URI_LEN: usize = 2048;

/// Cell attribute bit: bold.
pub const ATTR_BOLD: u16 = 1 << 0;
/// Cell attribute bit: dim/faint.
pub const ATTR_DIM: u16 = 1 << 1;
/// Cell attribute bit: italic.
pub const ATTR_ITALIC: u16 = 1 << 2;
/// Cell attribute bit: reverse video.
pub const ATTR_REVERSE: u16 = 1 << 3;
/// Cell attribute bit: hidden/invisible.
pub const ATTR_HIDDEN: u16 = 1 << 4;
/// Cell attribute bit: strikethrough.
pub const ATTR_STRIKE: u16 = 1 << 5;
/// Cell attribute bit: slow blink.
pub const ATTR_SLOW_BLINK: u16 = 1 << 6;
/// Cell attribute bit: fast blink.
pub const ATTR_FAST_BLINK: u16 = 1 << 7;
/// Cell attribute bit: continuation of a grouped glyph run.
pub const ATTR_GROUP_CONTINUE: u16 = 1 << 11;
/// Bit shift of the 3-bit underline style inside `WireCell::attrs`.
pub const UNDERLINE_SHIFT: u32 = 8;

/// Pane geometry flag: pane has a drawn frame.
pub const PANE_FRAMED: u8 = 1 << 0;
/// Pane geometry flag: pane is focused.
pub const PANE_FOCUSED: u8 = 1 << 1;
/// Pane geometry flag: pane requests mouse events.
pub const PANE_WANTS_MOUSE: u8 = 1 << 2;
/// Pane geometry flag: pane text is selectable.
pub const PANE_SELECTABLE: u8 = 1 << 3;
/// Pane geometry flag: floating pane.
pub const PANE_FLOATING: u8 = 1 << 4;
/// Pane geometry flag: popup overlay.
pub const PANE_POPUP: u8 = 1 << 5;
/// Pane geometry flag: plugin UI pane.
pub const PANE_PLUGIN_UI: u8 = 1 << 6;
/// Pane geometry flag: pane sits underneath a floating pane.
pub const PANE_UNDER_FLOATING: u8 = 1 << 7;

/// Bit flag in `FrameHeader::cursor_shape` indicating a blinking cursor.
pub const CURSOR_BLINKING: u8 = 1 << 7;
const CURSOR_SHAPE_MASK: u8 = 0b0111_1111;

/// Packed 32-bit wire color encoding used in [`WireCell`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WireColor {
    /// Terminal default color (`tag = 0`).
    #[default]
    Default,
    /// Named ANSI color index (`tag = 1`).
    Named(u8),
    /// 256-color palette index (`tag = 2`).
    Indexed(u8),
    /// 24-bit truecolor RGB (`tag = 3`).
    Rgb(u8, u8, u8),
}

impl WireColor {
    /// Encode this color into the packed `u32` wire representation.
    pub const fn encode(self) -> u32 {
        match self {
            Self::Default => 0,
            Self::Named(n) => (1u32 << 24) | (n as u32),
            Self::Indexed(i) => (2u32 << 24) | (i as u32),
            Self::Rgb(r, g, b) => {
                (3u32 << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
            }
        }
    }

    /// Decode a packed `u32` wire color into [`WireColor`].
    pub const fn decode(raw: u32) -> Self {
        match (raw >> 24) as u8 {
            1 => Self::Named((raw & 0xff) as u8),
            2 => Self::Indexed((raw & 0xff) as u8),
            3 => Self::Rgb(
                ((raw >> 16) & 0xff) as u8,
                ((raw >> 8) & 0xff) as u8,
                (raw & 0xff) as u8,
            ),
            _ => Self::Default,
        }
    }
}

/// 20-byte cell record from the `cells` section of a `RenderFrame`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WireCell {
    /// Unicode scalar value, or `>= CLUSTER_CH_BASE` for a `ClusterRecord` ID.
    pub ch: u32,
    /// Packed foreground [`WireColor`].
    pub fg: u32,
    /// Packed background [`WireColor`].
    pub bg: u32,
    /// Packed underline [`WireColor`].
    pub underline_color: u32,
    /// Attribute and underline bitmask.
    pub attrs: u16,
    /// Cell display width (`0`, `1`, or `2`).
    pub width: u8,
    /// Hyperlink ID (`0` = [`LINK_NONE`]).
    pub link: u8,
}

impl WireCell {
    /// Blank default space cell.
    pub const BLANK: Self = Self {
        ch: ' ' as u32,
        fg: 0,
        bg: 0,
        underline_color: 0,
        attrs: 0,
        width: 1,
        link: LINK_NONE,
    };

    /// Return the character for non-cluster cells, falling back to `' '` for invalid scalars.
    pub fn character(&self) -> char {
        char::from_u32(self.ch).unwrap_or(' ')
    }

    /// Return the `ClusterRecord` ID if `self.ch >= CLUSTER_CH_BASE`.
    pub fn cluster_id(&self) -> Option<u16> {
        self.ch
            .checked_sub(CLUSTER_CH_BASE)
            .and_then(|offset| u16::try_from(offset).ok())
    }

    /// Decode a 20-byte slice into a [`WireCell`].
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 20 {
            return None;
        }
        Some(Self {
            ch: take_u32(bytes, 0)?,
            fg: take_u32(bytes, 4)?,
            bg: take_u32(bytes, 8)?,
            underline_color: take_u32(bytes, 12)?,
            attrs: take_u16(bytes, 16)?,
            width: *bytes.get(18)?,
            link: *bytes.get(19)?,
        })
    }

    /// Append this cell's 20-byte little-endian encoding to `out`.
    pub fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.ch.to_le_bytes());
        out.extend_from_slice(&self.fg.to_le_bytes());
        out.extend_from_slice(&self.bg.to_le_bytes());
        out.extend_from_slice(&self.underline_color.to_le_bytes());
        out.extend_from_slice(&self.attrs.to_le_bytes());
        out.push(self.width);
        out.push(self.link);
    }
}

impl Default for WireCell {
    fn default() -> Self {
        Self::BLANK
    }
}

/// Cursor glyph shape encoded in bits `0..=6` of `FrameHeader::cursor_shape`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorShape {
    /// Solid block cursor (`0`).
    Block,
    /// Underline cursor (`1`).
    Underline,
    /// Vertical beam cursor (`2`).
    Beam,
    /// Terminal default cursor shape (`3`).
    #[default]
    Default,
}

impl CursorShape {
    /// Decode bits `0..=6` of the wire cursor shape byte.
    pub const fn from_wire(raw: u8) -> Self {
        match raw & CURSOR_SHAPE_MASK {
            0 => Self::Block,
            1 => Self::Underline,
            2 => Self::Beam,
            _ => Self::Default,
        }
    }

    /// Encode this shape into its wire discriminant (`0..=3`).
    pub const fn to_wire(self) -> u8 {
        match self {
            Self::Block => 0,
            Self::Underline => 1,
            Self::Beam => 2,
            Self::Default => 3,
        }
    }
}

/// Decoded cursor position, shape, blink flag, and visibility from `FrameHeader`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CursorState {
    /// 0-based cursor column.
    pub x: u16,
    /// 0-based cursor row.
    pub y: u16,
    /// Cursor shape.
    pub shape: CursorShape,
    /// Whether the cursor blinks.
    pub blinking: bool,
    /// Whether the cursor is visible.
    pub visible: bool,
}

/// Transport medium for [`GraphicsRecord::Residency`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphicsMedium {
    /// Image pixels are carried inline in `data` (`0`).
    Inline,
    /// `data` contains a `/dev/shm` shared file path (`1`).
    SharedFile,
}

impl GraphicsMedium {
    pub(crate) fn from_wire(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Inline),
            1 => Some(Self::SharedFile),
            _ => None,
        }
    }

    /// Wire byte representation (`0` = inline, `1` = shared file).
    pub const fn to_wire(self) -> u8 {
        match self {
            Self::Inline => 0,
            Self::SharedFile => 1,
        }
    }
}

/// Typed graphics records (`kind = 0..=5`) inside the `graphics` section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphicsRecord {
    /// Upload or reference an image buffer (`kind = 0`).
    Residency {
        /// Unique image identifier.
        id: u64,
        /// Pixel width.
        width: u32,
        /// Pixel height.
        height: u32,
        /// Pixel format (`0` = RGBA8).
        format: u32,
        /// Inline or shared-memory medium.
        medium: GraphicsMedium,
        /// Uncompressed pixel byte length.
        byte_len: u32,
        /// Inline pixels or shared file path bytes.
        data: Vec<u8>,
    },
    /// Place a resident image on the grid (`kind = 1`).
    Placement {
        /// Resident image identifier.
        image_id: u64,
        /// Placement identifier.
        placement_id: u64,
        /// Target cell column.
        cell_x: u32,
        /// Target cell row.
        cell_y: u32,
        /// Sub-cell X pixel offset.
        offset_x: u32,
        /// Sub-cell Y pixel offset.
        offset_y: u32,
        /// Source crop X.
        source_x: u32,
        /// Source crop Y.
        source_y: u32,
        /// Source crop width.
        source_w: u32,
        /// Source crop height.
        source_h: u32,
        /// Z-index layer.
        z: i32,
    },
    /// Delete a resident image (`kind = 2`).
    DeleteImage {
        /// Image identifier to delete.
        id: u64,
    },
    /// Delete a single placement (`kind = 3`).
    DeletePlacement {
        /// Image identifier.
        image_id: u64,
        /// Placement identifier.
        placement_id: u64,
    },
    /// Clear all active graphics placements (`kind = 4`).
    Clear,
    /// Raw Sixel graphics chunk (`kind = 5`).
    SixelChunk {
        /// Target cell column.
        cell_x: u32,
        /// Target cell row.
        cell_y: u32,
        /// Pixel X offset.
        pixel_x: u32,
        /// Pixel Y offset.
        pixel_y: u32,
        /// Pixel width.
        pixel_w: u32,
        /// Pixel height.
        pixel_h: u32,
        /// Raw Sixel payload bytes.
        payload: Vec<u8>,
    },
}

/// 16-byte pane rectangle inside [`GeometryRecord`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneRect {
    /// Leftmost column.
    pub x: u16,
    /// Topmost row.
    pub y: u16,
    /// Width in columns.
    pub cols: u16,
    /// Height in rows.
    pub rows: u16,
    /// Top border thickness in cells.
    pub top: u8,
    /// Bottom border thickness in cells.
    pub bottom: u8,
    /// Left border thickness in cells.
    pub left: u8,
    /// Right border thickness in cells.
    pub right: u8,
    /// Pane flags bitmask (`PANE_*`).
    pub flags: u8,
}

impl PaneRect {
    /// Whether this pane is focused.
    pub const fn focused(&self) -> bool {
        (self.flags & PANE_FOCUSED) != 0
    }

    /// Whether this pane has a frame border.
    pub const fn framed(&self) -> bool {
        (self.flags & PANE_FRAMED) != 0
    }

    /// Whether this pane fits within a `(frame_cols, frame_rows)` viewport.
    pub fn fits_in(&self, frame_cols: u16, frame_rows: u16) -> bool {
        let end_x = u32::from(self.x) + u32::from(self.cols);
        let end_y = u32::from(self.y) + u32::from(self.rows);
        end_x <= u32::from(frame_cols) && end_y <= u32::from(frame_rows)
    }
}

/// Pane layout geometry snapshot (`kind = 6`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GeometryRecord {
    /// Ordered list of visible pane rectangles.
    pub panes: Vec<PaneRect>,
}

/// Single OSC-8 hyperlink table entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkEntry {
    /// Non-zero hyperlink ID referenced by `WireCell::link`.
    pub id: u8,
    /// Valid UTF-8 hyperlink URI (`<= MAX_LINK_URI_LEN`).
    pub uri: String,
}

/// Hyperlink table record (`kind = 7`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LinkRecord {
    /// Hyperlink entries.
    pub entries: Vec<LinkEntry>,
}

/// Scroll delta entry for a single pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrollEntry {
    /// Pane index.
    pub pane: u16,
    /// Signed scroll line delta.
    pub lines: i16,
}

/// Scroll delta record (`kind = 8`, wire version `>= 3`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScrollRecord {
    /// Scroll entries.
    pub entries: Vec<ScrollEntry>,
}

/// Grapheme cluster table entry referenced by `WireCell::ch >= CLUSTER_CH_BASE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClusterEntry {
    /// Cluster ID (`ch - CLUSTER_CH_BASE`).
    pub id: u16,
    /// Non-empty UTF-8 grapheme cluster text (`<= MAX_CLUSTER_ENTRY_LEN`).
    pub text: String,
}

/// Grapheme cluster table record (`kind = 9`, wire version `>= 4`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClusterRecord {
    /// Cluster entries.
    pub entries: Vec<ClusterEntry>,
}

impl ClusterRecord {
    /// Look up a cluster text by `id` using binary search on sorted entries.
    pub fn get(&self, id: u16) -> Option<&str> {
        self.entries
            .binary_search_by_key(&id, |entry| entry.id)
            .ok()
            .and_then(|idx| self.entries.get(idx))
            .map(|entry| entry.text.as_str())
    }
}

/// Rectangular row-shift delta entry inside [`ShiftRecord`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShiftEntry {
    /// Leftmost column of the shifted region.
    pub x: u16,
    /// Topmost row of the shifted region.
    pub y: u16,
    /// Region width in columns.
    pub cols: u16,
    /// Region height in rows.
    pub rows: u16,
    /// Number of lines to shift upward.
    pub lines: u16,
}

impl ShiftEntry {
    /// Whether this shift entry is non-empty and fits within `(frame_cols, frame_rows)`.
    pub fn fits(&self, frame_cols: usize, frame_rows: usize) -> bool {
        self.lines > 0
            && usize::from(self.x).saturating_add(usize::from(self.cols)) <= frame_cols
            && usize::from(self.y).saturating_add(usize::from(self.rows)) <= frame_rows
    }
}

/// Row-shift delta record (`kind = 10`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShiftRecord {
    /// Ordered shift entries to apply before row blits.
    pub entries: Vec<ShiftEntry>,
}

/// Unified typed record decoded from the `graphics` section (`kind = 0..=10`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypedRecord {
    /// Graphics operation (`kind = 0..=5`).
    Graphics(GraphicsRecord),
    /// Pane geometry (`kind = 6`).
    Geometry(GeometryRecord),
    /// OSC-8 hyperlink table (`kind = 7`).
    Links(LinkRecord),
    /// Pane scroll deltas (`kind = 8`).
    Scroll(ScrollRecord),
    /// Grapheme cluster table (`kind = 9`).
    Clusters(ClusterRecord),
    /// Row shift deltas (`kind = 10`).
    Shifts(ShiftRecord),
}
