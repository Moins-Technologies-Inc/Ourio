//! Hardened `/dev/shm` Kitty `SharedFile` loader and Kitty/Sixel z-order compositor.
//!
//! Zero `unsafe` code: effective UID ownership is verified via `/proc/self/status`
//! combined with `std::os::unix::fs::MetadataExt::uid()` and `O_NOFOLLOW | O_NONBLOCK`
//! descriptor checks.
//!
//! # Examples
//!
//! ```
//! use ourio_renderframe::records::{GraphicsMedium, GraphicsRecord};
//! use ourio_renderframe_parity::graphics::{GraphicsCompositor, GraphicsLimits};
//!
//! let mut comp = GraphicsCompositor::new(GraphicsLimits::default());
//! comp.apply_record(&GraphicsRecord::Residency {
//!     id: 1,
//!     width: 1,
//!     height: 1,
//!     format: 0,
//!     medium: GraphicsMedium::Inline,
//!     byte_len: 4,
//!     data: vec![255, 0, 0, 255],
//! })
//! .unwrap();
//! assert_eq!(comp.image_count(), 1);
//! ```

use std::collections::BTreeMap;

use ourio_osc_parity::{
    DEFAULT_MAX_CHUNK_BYTES, DEFAULT_MAX_IMAGE_BYTES, DEFAULT_MAX_IMAGES,
    DEFAULT_MAX_TOTAL_BYTES,
};
use ourio_renderframe::records::{
    GraphicsMedium, GraphicsRecord, PANE_FLOATING, PANE_PLUGIN_UI, PANE_POPUP,
    PANE_UNDER_FLOATING, PaneRect,
};
use ourio_renderframe::surface::{GraphicsPlacement, RenderSurface};

use crate::error::ParityError;
pub use crate::graphics_shm::{
    current_euid, load_verified_shared_file, verify_file_owner,
};

/// Pixel format code for RGBA8.
pub const FORMAT_RGBA8: u32 = 0;

/// Z-order band for panes sitting underneath a floating pane (`PANE_UNDER_FLOATING`).
pub const Z_UNDER_FLOATING: i64 = 0;
/// Z-order band for standard tiled panes.
pub const Z_TILED_PANE: i64 = 10;
/// Z-order band for Sixel graphics chunks rendered above tiled text.
pub const Z_SIXEL_DEFAULT: i64 = 20;
/// Z-order band for floating panes (`PANE_FLOATING`).
pub const Z_FLOATING_PANE: i64 = 1_000;
/// Z-order band for WASM plugin UI panes (`PANE_PLUGIN_UI`).
pub const Z_PLUGIN_UI_PANE: i64 = 2_000;
/// Z-order band for modal popup overlays (`PANE_POPUP`).
pub const Z_POPUP_PANE: i64 = 3_000;
/// Default maximum number of active Kitty placements.
pub const DEFAULT_MAX_PLACEMENTS: usize = 4_096;
/// Default maximum number of retained Sixel chunks.
pub const DEFAULT_MAX_SIXEL_CHUNKS: usize = 256;

/// Configurable memory and count caps for [`GraphicsCompositor`].
///
/// # Examples
///
/// ```
/// use ourio_renderframe_parity::graphics::GraphicsLimits;
///
/// let limits = GraphicsLimits::default();
/// assert!(limits.max_total_bytes >= limits.max_image_bytes);
/// assert!(limits.max_placements > 0);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphicsLimits {
    /// Maximum byte length of a single decoded RGBA8 image.
    pub max_image_bytes: usize,
    /// Maximum total bytes across all resident images and Sixel chunks.
    pub max_total_bytes: usize,
    /// Maximum number of resident Kitty images.
    pub max_images: usize,
    /// Maximum number of active Kitty placements.
    pub max_placements: usize,
    /// Maximum payload byte length of a single Sixel chunk.
    pub max_sixel_chunk_bytes: usize,
    /// Maximum number of active Sixel chunks.
    pub max_sixel_chunks: usize,
}

impl Default for GraphicsLimits {
    fn default() -> Self {
        Self {
            max_image_bytes: DEFAULT_MAX_IMAGE_BYTES,
            max_total_bytes: DEFAULT_MAX_TOTAL_BYTES,
            max_images: DEFAULT_MAX_IMAGES,
            max_placements: DEFAULT_MAX_PLACEMENTS,
            max_sixel_chunk_bytes: DEFAULT_MAX_CHUNK_BYTES,
            max_sixel_chunks: DEFAULT_MAX_SIXEL_CHUNKS,
        }
    }
}

/// Verified resident RGBA8 image stored inside [`GraphicsCompositor`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedImage {
    /// Unique image identifier.
    pub id: u64,
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Pixel format (`FORMAT_RGBA8` = `0`).
    pub format: u32,
    /// Verified RGBA8 pixel bytes (`len == width * height * 4`).
    pub pixels: Vec<u8>,
}

/// Retained Sixel graphics chunk stored inside [`GraphicsCompositor`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SixelLayer {
    /// Target cell column.
    pub cell_x: u32,
    /// Target cell row.
    pub cell_y: u32,
    /// Pixel X offset.
    pub pixel_x: u32,
    /// Pixel Y offset.
    pub pixel_y: u32,
    /// Pixel width.
    pub pixel_w: u32,
    /// Pixel height.
    pub pixel_h: u32,
    /// Raw Sixel payload bytes.
    pub payload: Vec<u8>,
}

/// Typed payload of a single z-ordered [`CompositeLayer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompositeLayerKind {
    /// Pane explicitly marked `PANE_UNDER_FLOATING`.
    UnderFloatingPane {
        /// Pane index in the input slice.
        pane_index: usize,
        /// Pane rectangle.
        pane: PaneRect,
    },
    /// Standard tiled pane.
    TiledPane {
        /// Pane index in the input slice.
        pane_index: usize,
        /// Pane rectangle.
        pane: PaneRect,
    },
    /// Active Kitty graphics placement referencing a resident image.
    GraphicsPlacement {
        /// Placement geometry and z-index.
        placement: GraphicsPlacement,
        /// Resident image width in pixels.
        image_width: u32,
        /// Resident image height in pixels.
        image_height: u32,
    },
    /// Active Sixel chunk layer.
    Sixel {
        /// Index into the compositor's Sixel list.
        index: usize,
        /// Target cell column.
        cell_x: u32,
        /// Target cell row.
        cell_y: u32,
        /// Pixel width.
        pixel_w: u32,
        /// Pixel height.
        pixel_h: u32,
    },
    /// Floating pane overlay (`PANE_FLOATING`).
    FloatingPane {
        /// Pane index in the input slice.
        pane_index: usize,
        /// Pane rectangle.
        pane: PaneRect,
    },
    /// WASM plugin UI pane (`PANE_PLUGIN_UI`).
    PluginUiPane {
        /// Pane index in the input slice.
        pane_index: usize,
        /// Pane rectangle.
        pane: PaneRect,
    },
    /// Modal popup overlay (`PANE_POPUP`).
    PopupPane {
        /// Pane index in the input slice.
        pane_index: usize,
        /// Pane rectangle.
        pane: PaneRect,
    },
}

/// Single renderable layer in back-to-front compositor order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompositeLayer {
    /// Resolved back-to-front z-order value.
    pub z_order: i64,
    /// Layer kind and metadata.
    pub kind: CompositeLayerKind,
}

struct ResidencyInput<'a> {
    id: u64,
    width: u32,
    height: u32,
    format: u32,
    medium: GraphicsMedium,
    byte_len: u32,
    data: &'a [u8],
}

struct SixelInput<'a> {
    cell_x: u32,
    cell_y: u32,
    pixel_x: u32,
    pixel_y: u32,
    pixel_w: u32,
    pixel_h: u32,
    payload: &'a [u8],
}

/// Bounded Kitty & Sixel graphics state and z-order layer compositor.
#[derive(Debug, Clone)]
pub struct GraphicsCompositor {
    limits: GraphicsLimits,
    images: BTreeMap<u64, LoadedImage>,
    placements: BTreeMap<(u64, u64), GraphicsPlacement>,
    sixels: Vec<SixelLayer>,
    total_bytes: usize,
}

impl GraphicsCompositor {
    /// Create a new compositor enforcing `limits`.
    pub fn new(limits: GraphicsLimits) -> Self {
        Self {
            limits,
            images: BTreeMap::new(),
            placements: BTreeMap::new(),
            sixels: Vec::new(),
            total_bytes: 0,
        }
    }

    /// Clear all resident images, active placements, and Sixel chunks (matching
    /// `RenderFrame` `FLAG_CLEAR`).
    pub fn clear_all(&mut self) {
        self.images.clear();
        self.placements.clear();
        self.sixels.clear();
        self.total_bytes = 0;
    }

    /// Apply a single [`GraphicsRecord`] while enforcing memory, count, and
    /// `/dev/shm` security invariants.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ParityError`] if validation or resource caps fail.
    pub fn apply_record(&mut self, record: &GraphicsRecord) -> Result<(), ParityError> {
        match record {
            GraphicsRecord::Residency {
                id,
                width,
                height,
                format,
                medium,
                byte_len,
                data,
            } => self.apply_residency(ResidencyInput {
                id: *id,
                width: *width,
                height: *height,
                format: *format,
                medium: *medium,
                byte_len: *byte_len,
                data,
            }),
            GraphicsRecord::Placement {
                image_id,
                placement_id,
                cell_x,
                cell_y,
                offset_x,
                offset_y,
                source_x,
                source_y,
                source_w,
                source_h,
                z,
            } => {
                if !self.images.contains_key(image_id) {
                    return Err(ParityError::UnknownGraphicsImage {
                        image_id: *image_id,
                    });
                }
                let key = (*image_id, *placement_id);
                let is_new = !self.placements.contains_key(&key);
                if is_new && self.placements.len() >= self.limits.max_placements {
                    return Err(ParityError::PlacementCountLimitExceeded {
                        limit: self.limits.max_placements,
                    });
                }
                self.placements.insert(
                    key,
                    GraphicsPlacement {
                        image_id: *image_id,
                        placement_id: *placement_id,
                        cell_x: *cell_x,
                        cell_y: *cell_y,
                        offset_x: *offset_x,
                        offset_y: *offset_y,
                        source_x: *source_x,
                        source_y: *source_y,
                        source_w: *source_w,
                        source_h: *source_h,
                        z: *z,
                    },
                );
                Ok(())
            }
            GraphicsRecord::DeleteImage { id } => {
                if let Some(removed) = self.images.remove(id) {
                    self.total_bytes =
                        self.total_bytes.saturating_sub(removed.pixels.len());
                }
                self.placements.retain(|&(img_id, _), _| img_id != *id);
                Ok(())
            }
            GraphicsRecord::DeletePlacement {
                image_id,
                placement_id,
            } => {
                self.placements.remove(&(*image_id, *placement_id));
                Ok(())
            }
            GraphicsRecord::Clear => {
                self.placements.clear();
                let sixel_bytes: usize =
                    self.sixels.iter().map(|s| s.payload.len()).sum();
                self.total_bytes = self.total_bytes.saturating_sub(sixel_bytes);
                self.sixels.clear();
                Ok(())
            }
            GraphicsRecord::SixelChunk {
                cell_x,
                cell_y,
                pixel_x,
                pixel_y,
                pixel_w,
                pixel_h,
                payload,
            } => self.apply_sixel(SixelInput {
                cell_x: *cell_x,
                cell_y: *cell_y,
                pixel_x: *pixel_x,
                pixel_y: *pixel_y,
                pixel_w: *pixel_w,
                pixel_h: *pixel_h,
                payload,
            }),
        }
    }

    /// Reconcile compositor state against `surface` (clearing stale images and
    /// placements evicted by `FLAG_CLEAR`), then drain and apply every pending
    /// graphics event in order without silently dropping trailing events on error.
    ///
    /// # Errors
    ///
    /// Returns the first [`ParityError`] encountered while still applying any
    /// remaining valid records (such as trailing deletes or clears).
    pub fn apply_surface_events(
        &mut self,
        surface: &mut RenderSurface,
    ) -> Result<usize, ParityError> {
        self.reconcile_with_surface(surface);
        let events = surface.take_graphics_events();
        let mut applied = 0usize;
        let mut first_err: Option<ParityError> = None;
        for rec in &events {
            match self.apply_record(rec) {
                Ok(()) => applied = applied.saturating_add(1),
                Err(err) => {
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                }
            }
        }
        if let Some(err) = first_err {
            return Err(err);
        }
        Ok(applied)
    }

    /// Produce deterministic back-to-front [`CompositeLayer`]s for `panes`,
    /// live Kitty placements, and active Sixel chunks.
    pub fn compose(&self, panes: &[PaneRect]) -> Vec<CompositeLayer> {
        let mut items: Vec<(i64, u8, u64, CompositeLayerKind)> = Vec::new();

        for (pane_index, &pane) in panes.iter().enumerate() {
            let (z_order, tie_group, kind) = classify_pane_layer(pane_index, pane);
            items.push((z_order, tie_group, pane_index as u64, kind));
        }

        for placement in self.placements.values() {
            let Some(img) = self.images.get(&placement.image_id) else {
                continue;
            };
            let z_order = placement_z_order(placement.z);
            items.push((
                z_order,
                1,
                placement.placement_id,
                CompositeLayerKind::GraphicsPlacement {
                    placement: *placement,
                    image_width: img.width,
                    image_height: img.height,
                },
            ));
        }

        for (index, sixel) in self.sixels.iter().enumerate() {
            items.push((
                Z_SIXEL_DEFAULT,
                2,
                index as u64,
                CompositeLayerKind::Sixel {
                    index,
                    cell_x: sixel.cell_x,
                    cell_y: sixel.cell_y,
                    pixel_w: sixel.pixel_w,
                    pixel_h: sixel.pixel_h,
                },
            ));
        }

        items.sort_by_key(|&(z, group, id, _)| (z, group, id));
        items
            .into_iter()
            .map(|(z_order, _, _, kind)| CompositeLayer { z_order, kind })
            .collect()
    }

    /// Look up a resident image by ID.
    pub fn image(&self, id: u64) -> Option<&LoadedImage> {
        self.images.get(&id)
    }

    /// Number of currently resident Kitty images.
    pub fn image_count(&self) -> usize {
        self.images.len()
    }

    /// Number of currently active Kitty placements.
    pub fn placement_count(&self) -> usize {
        self.placements.len()
    }

    /// Number of currently active Sixel chunks.
    pub fn sixel_count(&self) -> usize {
        self.sixels.len()
    }

    /// Total memory bytes retained across all resident images and Sixel chunks.
    pub const fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    /// Configured resource limits.
    pub const fn limits(&self) -> GraphicsLimits {
        self.limits
    }

    fn reconcile_with_surface(&mut self, surface: &RenderSurface) {
        let live_images = surface.resident_images();
        let live_placements = surface.live_placements();

        let mut removed_bytes = 0usize;
        self.images.retain(|id, img| {
            let keep = live_images.contains_key(id);
            if !keep {
                removed_bytes = removed_bytes.saturating_add(img.pixels.len());
            }
            keep
        });
        self.total_bytes = self.total_bytes.saturating_sub(removed_bytes);

        self.placements.retain(|key, _| {
            self.images.contains_key(&key.0) && live_placements.contains_key(key)
        });
    }

    fn apply_residency(&mut self, input: ResidencyInput<'_>) -> Result<(), ParityError> {
        if input.format != FORMAT_RGBA8 {
            return Err(ParityError::UnsupportedImageFormat {
                format: input.format,
            });
        }
        let expected_bytes = checked_rgba8_bytes(input.width, input.height)?;
        let declared_bytes = usize::try_from(input.byte_len).unwrap_or(usize::MAX);
        if declared_bytes != expected_bytes {
            return Err(ParityError::InvalidImageDimensions {
                width: input.width,
                height: input.height,
                expected_bytes,
                actual_bytes: declared_bytes,
            });
        }
        if expected_bytes > self.limits.max_image_bytes {
            return Err(ParityError::ImageLimitExceeded {
                limit: self.limits.max_image_bytes,
            });
        }

        let is_new = !self.images.contains_key(&input.id);
        if is_new && self.images.len() >= self.limits.max_images {
            return Err(ParityError::ImageCountLimitExceeded {
                limit: self.limits.max_images,
            });
        }
        let prev_bytes = self.images.get(&input.id).map_or(0, |img| img.pixels.len());
        let projected_total = self
            .total_bytes
            .saturating_sub(prev_bytes)
            .saturating_add(expected_bytes);
        if projected_total > self.limits.max_total_bytes {
            return Err(ParityError::TotalMemoryLimitExceeded {
                limit: self.limits.max_total_bytes,
            });
        }

        let pixels = match input.medium {
            GraphicsMedium::Inline => {
                if input.data.len() != expected_bytes {
                    return Err(ParityError::InvalidImageDimensions {
                        width: input.width,
                        height: input.height,
                        expected_bytes,
                        actual_bytes: input.data.len(),
                    });
                }
                input.data.to_vec()
            }
            GraphicsMedium::SharedFile => load_verified_shared_file(
                input.data,
                expected_bytes,
                self.limits.max_image_bytes,
            )?,
        };

        self.total_bytes = projected_total;
        self.images.insert(
            input.id,
            LoadedImage {
                id: input.id,
                width: input.width,
                height: input.height,
                format: input.format,
                pixels,
            },
        );
        tracing::debug!(
            image_id = input.id,
            width = input.width,
            height = input.height,
            bytes = expected_bytes,
            total_bytes = self.total_bytes,
            "loaded resident graphics image"
        );
        Ok(())
    }

    fn apply_sixel(&mut self, input: SixelInput<'_>) -> Result<(), ParityError> {
        if input.payload.len() > self.limits.max_sixel_chunk_bytes {
            return Err(ParityError::SixelLimitExceeded {
                limit: self.limits.max_sixel_chunk_bytes,
            });
        }
        if self.sixels.len() >= self.limits.max_sixel_chunks {
            return Err(ParityError::SixelLimitExceeded {
                limit: self.limits.max_sixel_chunks,
            });
        }
        let projected = self.total_bytes.saturating_add(input.payload.len());
        if projected > self.limits.max_total_bytes {
            return Err(ParityError::TotalMemoryLimitExceeded {
                limit: self.limits.max_total_bytes,
            });
        }
        self.total_bytes = projected;
        self.sixels.push(SixelLayer {
            cell_x: input.cell_x,
            cell_y: input.cell_y,
            pixel_x: input.pixel_x,
            pixel_y: input.pixel_y,
            pixel_w: input.pixel_w,
            pixel_h: input.pixel_h,
            payload: input.payload.to_vec(),
        });
        Ok(())
    }
}

fn checked_rgba8_bytes(width: u32, height: u32) -> Result<usize, ParityError> {
    if width == 0 || height == 0 {
        return Err(ParityError::InvalidImageDimensions {
            width,
            height,
            expected_bytes: 0,
            actual_bytes: 0,
        });
    }
    usize::try_from(width)
        .ok()
        .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
        .and_then(|px| px.checked_mul(4))
        .ok_or(ParityError::InvalidImageDimensions {
            width,
            height,
            expected_bytes: usize::MAX,
            actual_bytes: 0,
        })
}

fn classify_pane_layer(
    pane_index: usize,
    pane: PaneRect,
) -> (i64, u8, CompositeLayerKind) {
    if (pane.flags & PANE_POPUP) != 0 {
        (
            Z_POPUP_PANE,
            0,
            CompositeLayerKind::PopupPane { pane_index, pane },
        )
    } else if (pane.flags & PANE_PLUGIN_UI) != 0 {
        (
            Z_PLUGIN_UI_PANE,
            0,
            CompositeLayerKind::PluginUiPane { pane_index, pane },
        )
    } else if (pane.flags & PANE_FLOATING) != 0 {
        (
            Z_FLOATING_PANE,
            0,
            CompositeLayerKind::FloatingPane { pane_index, pane },
        )
    } else if (pane.flags & PANE_UNDER_FLOATING) != 0 {
        (
            Z_UNDER_FLOATING,
            0,
            CompositeLayerKind::UnderFloatingPane { pane_index, pane },
        )
    } else {
        (
            Z_TILED_PANE,
            0,
            CompositeLayerKind::TiledPane { pane_index, pane },
        )
    }
}

fn placement_z_order(z: i32) -> i64 {
    if z < 0 {
        i64::from(z)
    } else {
        Z_TILED_PANE + 1 + i64::from(z)
    }
}
