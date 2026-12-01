//! Native scrollback, selection, cross-pane search, hardened `/dev/shm` Kitty/Sixel
//! z-order compositing, and multi-client overlay parity for Ourio `RenderFrame`.
//!
//! # Modules
//!
//! - [`scrollback`]: per-pane bounded ring buffers enforcing both `max_lines` and
//!   `max_bytes` with `ClusterRecord` grapheme fidelity.
//! - [`selection`]: native mouse and keyboard selection (`Character`, `Word`, `Line`,
//!   `Block`) across tiled and floating panes.
//! - [`search`]: deterministic cross-pane search across visible and scrollback panes
//!   with wrap-around navigation.
//! - [`graphics`]: hardened `/dev/shm` `SharedFile` loader (zero `unsafe`, `euid`
//!   ownership check) and Kitty/Sixel z-order compositor.
//! - [`multiclient`]: isolated multi-client viewports with floating, popup, and WASM
//!   plugin (`PANE_PLUGIN_UI`) overlay lifecycle management.
//!
//! # Examples
//!
//! ```
//! use ourio_renderframe_parity::multiclient::{ClientId, MultiClientParityCoordinator};
//! use ourio_renderframe_parity::scrollback::ScrollbackLimits;
//!
//! let mut coord = MultiClientParityCoordinator::new(ScrollbackLimits::default()).unwrap();
//! coord.attach_client(ClientId(1), 80, 24).unwrap();
//! assert_eq!(coord.client_count(), 1);
//! ```

pub mod error;
pub mod graphics;
mod graphics_shm;
pub mod multiclient;
pub mod scrollback;
pub mod search;
pub mod selection;

pub use error::ParityError;
pub use graphics::{
    CompositeLayer, CompositeLayerKind, DEFAULT_MAX_PLACEMENTS, DEFAULT_MAX_SIXEL_CHUNKS,
    FORMAT_RGBA8, GraphicsCompositor, GraphicsLimits, LoadedImage, SixelLayer,
    Z_FLOATING_PANE, Z_PLUGIN_UI_PANE, Z_POPUP_PANE, Z_SIXEL_DEFAULT, Z_TILED_PANE,
    Z_UNDER_FLOATING, current_euid, load_verified_shared_file, verify_file_owner,
};
pub use multiclient::{
    ClientId, ClientViewport, MultiClientParityCoordinator, OverlayKind, OverlayPane,
};
pub use scrollback::{
    DEFAULT_MAX_SCROLLBACK_BYTES, DEFAULT_MAX_SCROLLBACK_LINES, PaneScrollback,
    ScrollbackLimits, ScrollbackLine, ScrollbackStore,
};
pub use search::{
    CrossPaneSearcher, DEFAULT_MAX_SEARCH_MATCHES, PaneLayer, PaneTarget, SearchMatch,
    SearchOptions,
};
pub use selection::{
    GridPoint, NormalizedSelection, SelectionEngine, SelectionMode,
    extract_scrollback_text,
};
