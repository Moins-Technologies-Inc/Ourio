//! Integration tests for hardened `/dev/shm` Kitty `SharedFile` loading,
//! Kitty/Sixel bounds, and z-order compositing.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use ourio_renderframe::records::{
    GraphicsMedium, GraphicsRecord, PANE_FLOATING, PANE_PLUGIN_UI, PANE_POPUP,
    PANE_UNDER_FLOATING, PaneRect,
};
use ourio_renderframe_parity::error::ParityError;
use ourio_renderframe_parity::graphics::{
    CompositeLayerKind, GraphicsCompositor, GraphicsLimits, current_euid,
    load_verified_shared_file, verify_file_owner,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct ShmGuard(PathBuf);

impl Drop for ShmGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn unique_shm_path(tag: &str) -> PathBuf {
    let pid = std::process::id();
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    PathBuf::from(format!("/dev/shm/ourio-rfp-{tag}-{pid}-{seq}.bin"))
}

#[test]
fn kitty_inline_residency_placement_delete_and_clear() {
    let limits = GraphicsLimits {
        max_image_bytes: 64,
        max_total_bytes: 96,
        max_images: 2,
        ..GraphicsLimits::default()
    };
    let mut comp = GraphicsCompositor::new(limits);

    // 4x2 RGBA8 = 32 bytes
    let pixels = vec![0xAA; 32];
    comp.apply_record(&GraphicsRecord::Residency {
        id: 1,
        width: 4,
        height: 2,
        format: 0,
        medium: GraphicsMedium::Inline,
        byte_len: 32,
        data: pixels.clone(),
    })
    .unwrap();
    assert_eq!(comp.image_count(), 1);
    assert_eq!(comp.total_bytes(), 32);
    assert_eq!(comp.image(1).unwrap().pixels, pixels);

    // Second 4x2 image fits (total 64 <= 96)
    comp.apply_record(&GraphicsRecord::Residency {
        id: 2,
        width: 4,
        height: 2,
        format: 0,
        medium: GraphicsMedium::Inline,
        byte_len: 32,
        data: vec![0xBB; 32],
    })
    .unwrap();
    assert_eq!(comp.image_count(), 2);

    // Third image rejected by max_images = 2
    let err = comp
        .apply_record(&GraphicsRecord::Residency {
            id: 3,
            width: 2,
            height: 2,
            format: 0,
            medium: GraphicsMedium::Inline,
            byte_len: 16,
            data: vec![0xCC; 16],
        })
        .unwrap_err();
    assert!(matches!(
        err,
        ParityError::ImageCountLimitExceeded { limit: 2 }
    ));

    // Placement + DeletePlacement + DeleteImage + Clear
    comp.apply_record(&GraphicsRecord::Placement {
        image_id: 1,
        placement_id: 10,
        cell_x: 1,
        cell_y: 1,
        offset_x: 0,
        offset_y: 0,
        source_x: 0,
        source_y: 0,
        source_w: 4,
        source_h: 2,
        z: 0,
    })
    .unwrap();
    assert_eq!(comp.placement_count(), 1);

    comp.apply_record(&GraphicsRecord::DeletePlacement {
        image_id: 1,
        placement_id: 10,
    })
    .unwrap();
    assert_eq!(comp.placement_count(), 0);

    comp.apply_record(&GraphicsRecord::DeleteImage { id: 1 })
        .unwrap();
    assert_eq!(comp.image_count(), 1);
    assert_eq!(comp.total_bytes(), 32);

    comp.apply_record(&GraphicsRecord::Clear).unwrap();
    assert_eq!(comp.placement_count(), 0);
}

#[test]
fn kitty_shared_file_loads_verified_dev_shm_file() {
    let path = unique_shm_path("valid");
    let _guard = ShmGuard(path.clone());
    // 2x2 RGBA8 = 16 bytes
    let payload: Vec<u8> = (0u8..16u8).collect();
    fs::write(&path, &payload).unwrap();

    let raw = path.to_string_lossy().into_owned();
    let loaded = load_verified_shared_file(raw.as_bytes(), 16, 1024).unwrap();
    assert_eq!(loaded, payload);

    let mut comp = GraphicsCompositor::new(GraphicsLimits::default());
    comp.apply_record(&GraphicsRecord::Residency {
        id: 42,
        width: 2,
        height: 2,
        format: 0,
        medium: GraphicsMedium::SharedFile,
        byte_len: 16,
        data: raw.into_bytes(),
    })
    .unwrap();
    assert_eq!(comp.image(42).unwrap().pixels, payload);
}

#[test]
fn kitty_shared_file_rejects_traversal_symlink_size_mismatch_and_ownership() {
    // Traversal / outside /dev/shm / NUL byte
    assert!(load_verified_shared_file(b"/etc/passwd", 16, 1024).is_err());
    assert!(load_verified_shared_file(b"/dev/shm/../etc/passwd", 16, 1024).is_err());
    assert!(load_verified_shared_file(b"/dev/shm/nested/img.raw", 16, 1024).is_err());
    assert!(load_verified_shared_file(b"/dev/shm/a\0b", 16, 1024).is_err());

    // Symlink inside /dev/shm pointing to a real file inside /dev/shm must be rejected
    let target = unique_shm_path("sym-target");
    let link = unique_shm_path("sym-link");
    let _g1 = ShmGuard(target.clone());
    let _g2 = ShmGuard(link.clone());
    fs::write(&target, vec![1u8; 16]).unwrap();
    symlink(&target, &link).unwrap();

    let link_str = link.to_string_lossy().into_owned();
    assert!(load_verified_shared_file(link_str.as_bytes(), 16, 1024).is_err());

    // Size mismatch (expected 32, file is 16)
    let target_str = target.to_string_lossy().into_owned();
    let size_err =
        load_verified_shared_file(target_str.as_bytes(), 32, 1024).unwrap_err();
    assert!(matches!(
        size_err,
        ParityError::SharedFileSizeMismatch {
            expected: 32,
            actual: 16
        }
    ));

    // Cap exceeded (expected 16, max 8)
    let cap_err = load_verified_shared_file(target_str.as_bytes(), 16, 8).unwrap_err();
    assert!(matches!(
        cap_err,
        ParityError::ImageLimitExceeded { limit: 8 }
    ));

    // Ownership verification: current_euid succeeds without unsafe and rejects foreign uid
    let euid = current_euid().unwrap();
    assert!(verify_file_owner(euid, euid).is_ok());
    let foreign_uid = euid.wrapping_add(1);
    let own_err = verify_file_owner(euid, foreign_uid).unwrap_err();
    assert!(matches!(
        own_err,
        ParityError::SharedFileOwnershipMismatch {
            expected_uid,
            actual_uid,
        } if expected_uid == euid && actual_uid == foreign_uid
    ));
}

#[test]
fn sixel_chunk_enforces_bounds_and_clears() {
    let limits = GraphicsLimits {
        max_sixel_chunk_bytes: 16,
        max_sixel_chunks: 2,
        max_total_bytes: 64,
        ..GraphicsLimits::default()
    };
    let mut comp = GraphicsCompositor::new(limits);

    comp.apply_record(&GraphicsRecord::SixelChunk {
        cell_x: 0,
        cell_y: 0,
        pixel_x: 0,
        pixel_y: 0,
        pixel_w: 8,
        pixel_h: 6,
        payload: b"#0;2;100;0;0~".to_vec(),
    })
    .unwrap();
    assert_eq!(comp.sixel_count(), 1);

    // Oversized Sixel chunk rejected
    let err = comp
        .apply_record(&GraphicsRecord::SixelChunk {
            cell_x: 0,
            cell_y: 1,
            pixel_x: 0,
            pixel_y: 0,
            pixel_w: 8,
            pixel_h: 6,
            payload: vec![b'~'; 32],
        })
        .unwrap_err();
    assert!(matches!(err, ParityError::SixelLimitExceeded { limit: 16 }));

    comp.apply_record(&GraphicsRecord::Clear).unwrap();
    assert_eq!(comp.sixel_count(), 0);
}

#[test]
fn z_order_compositing_respects_pane_flags_and_placement_z() {
    let mut comp = GraphicsCompositor::new(GraphicsLimits::default());
    comp.apply_record(&GraphicsRecord::Residency {
        id: 1,
        width: 2,
        height: 2,
        format: 0,
        medium: GraphicsMedium::Inline,
        byte_len: 16,
        data: vec![0xFF; 16],
    })
    .unwrap();

    // Placement under tiled panes (z = -5)
    comp.apply_record(&GraphicsRecord::Placement {
        image_id: 1,
        placement_id: 1,
        cell_x: 0,
        cell_y: 0,
        offset_x: 0,
        offset_y: 0,
        source_x: 0,
        source_y: 0,
        source_w: 2,
        source_h: 2,
        z: -5,
    })
    .unwrap();
    // Placement over tiled panes, under floating (z = 0)
    comp.apply_record(&GraphicsRecord::Placement {
        image_id: 1,
        placement_id: 2,
        cell_x: 2,
        cell_y: 0,
        offset_x: 0,
        offset_y: 0,
        source_x: 0,
        source_y: 0,
        source_w: 2,
        source_h: 2,
        z: 0,
    })
    .unwrap();
    // Placement over floating, under plugin UI / popup (z = 1500)
    comp.apply_record(&GraphicsRecord::Placement {
        image_id: 1,
        placement_id: 3,
        cell_x: 4,
        cell_y: 0,
        offset_x: 0,
        offset_y: 0,
        source_x: 0,
        source_y: 0,
        source_w: 2,
        source_h: 2,
        z: 1500,
    })
    .unwrap();

    let mk = |flags| PaneRect {
        x: 0,
        y: 0,
        cols: 10,
        rows: 5,
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
        flags,
    };
    let panes = vec![
        mk(PANE_POPUP),
        mk(PANE_FLOATING),
        mk(PANE_UNDER_FLOATING),
        mk(0),
        mk(PANE_PLUGIN_UI),
    ];

    let layers = comp.compose(&panes);
    let tags: Vec<&'static str> = layers
        .iter()
        .map(|l| match &l.kind {
            CompositeLayerKind::GraphicsPlacement { placement, .. } => {
                match placement.placement_id {
                    1 => "img_neg",
                    2 => "img_zero",
                    3 => "img_over_float",
                    _ => "img_other",
                }
            }
            CompositeLayerKind::UnderFloatingPane { .. } => "under_floating",
            CompositeLayerKind::TiledPane { .. } => "tiled",
            CompositeLayerKind::FloatingPane { .. } => "floating",
            CompositeLayerKind::PluginUiPane { .. } => "plugin_ui",
            CompositeLayerKind::PopupPane { .. } => "popup",
            CompositeLayerKind::Sixel { .. } => "sixel",
        })
        .collect();

    assert_eq!(
        tags,
        vec![
            "img_neg",
            "under_floating",
            "tiled",
            "img_zero",
            "floating",
            "img_over_float",
            "plugin_ui",
            "popup",
        ]
    );
}

#[test]
fn kitty_placement_rejects_non_resident_image_and_enforces_cap() {
    let mut comp = GraphicsCompositor::new(GraphicsLimits::default());

    // F2: placement referencing non-resident image must fail
    let err = comp
        .apply_record(&GraphicsRecord::Placement {
            image_id: 999,
            placement_id: 1,
            cell_x: 0,
            cell_y: 0,
            offset_x: 0,
            offset_y: 0,
            source_x: 0,
            source_y: 0,
            source_w: 1,
            source_h: 1,
            z: 0,
        })
        .unwrap_err();
    assert!(
        err.to_string().contains("999"),
        "expected non-resident image error mentioning 999, got: {err}"
    );
    assert_eq!(comp.placement_count(), 0);

    // Register resident image 1 and exceed default 4096 placement cap
    comp.apply_record(&GraphicsRecord::Residency {
        id: 1,
        width: 1,
        height: 1,
        format: 0,
        medium: GraphicsMedium::Inline,
        byte_len: 4,
        data: vec![0xFF; 4],
    })
    .unwrap();

    for pid in 0..4096u64 {
        comp.apply_record(&GraphicsRecord::Placement {
            image_id: 1,
            placement_id: pid,
            cell_x: 0,
            cell_y: 0,
            offset_x: 0,
            offset_y: 0,
            source_x: 0,
            source_y: 0,
            source_w: 1,
            source_h: 1,
            z: 0,
        })
        .unwrap();
    }
    assert_eq!(comp.placement_count(), 4096);

    // Updating existing placement in-place must succeed at cap
    comp.apply_record(&GraphicsRecord::Placement {
        image_id: 1,
        placement_id: 0,
        cell_x: 2,
        cell_y: 3,
        offset_x: 0,
        offset_y: 0,
        source_x: 0,
        source_y: 0,
        source_w: 1,
        source_h: 1,
        z: 1,
    })
    .unwrap();
    assert_eq!(comp.placement_count(), 4096);

    // New placement beyond cap must be rejected
    let cap_err = comp
        .apply_record(&GraphicsRecord::Placement {
            image_id: 1,
            placement_id: 4096,
            cell_x: 0,
            cell_y: 0,
            offset_x: 0,
            offset_y: 0,
            source_x: 0,
            source_y: 0,
            source_w: 1,
            source_h: 1,
            z: 0,
        })
        .unwrap_err();
    assert!(
        cap_err.to_string().contains("4096"),
        "expected placement cap error mentioning 4096, got: {cap_err}"
    );
}

#[test]
fn graphics_compositor_reconciles_flag_clear_and_preserves_tail_deletes_on_error() {
    use ourio_renderframe::frame::{FLAG_CLEAR, FrameEncoder, decode_frame};
    use ourio_renderframe::records::TypedRecord;
    use ourio_renderframe::surface::RenderSurface;

    let mut surface = RenderSurface::new(10, 4);
    let mut comp = GraphicsCompositor::new(GraphicsLimits::default());

    // Frame 1: load image 1 + placement (1, 10)
    let mut enc1 = FrameEncoder::new(10, 4, 1);
    enc1.push_typed_record(TypedRecord::Graphics(GraphicsRecord::Residency {
        id: 1,
        width: 2,
        height: 2,
        format: 0,
        medium: GraphicsMedium::Inline,
        byte_len: 16,
        data: vec![0xAA; 16],
    }));
    enc1.push_typed_record(TypedRecord::Graphics(GraphicsRecord::Placement {
        image_id: 1,
        placement_id: 10,
        cell_x: 0,
        cell_y: 0,
        offset_x: 0,
        offset_y: 0,
        source_x: 0,
        source_y: 0,
        source_w: 2,
        source_h: 2,
        z: 0,
    }));
    surface
        .apply(&decode_frame(&enc1.finish()).unwrap())
        .unwrap();
    comp.apply_surface_events(&mut surface).unwrap();
    assert_eq!(comp.image_count(), 1);
    assert_eq!(comp.placement_count(), 1);

    // Frame 2: FLAG_CLEAR with no graphics records must reconcile compositor to empty
    let mut enc2 = FrameEncoder::new(10, 4, 2);
    enc2.set_flags(FLAG_CLEAR);
    surface
        .apply(&decode_frame(&enc2.finish()).unwrap())
        .unwrap();
    comp.apply_surface_events(&mut surface).unwrap();
    assert_eq!(comp.image_count(), 0);
    assert_eq!(comp.placement_count(), 0);
    assert_eq!(comp.total_bytes(), 0);

    // Frame 3: load image 2
    let mut enc3 = FrameEncoder::new(10, 4, 3);
    enc3.push_typed_record(TypedRecord::Graphics(GraphicsRecord::Residency {
        id: 2,
        width: 2,
        height: 2,
        format: 0,
        medium: GraphicsMedium::Inline,
        byte_len: 16,
        data: vec![0xBB; 16],
    }));
    surface
        .apply(&decode_frame(&enc3.finish()).unwrap())
        .unwrap();
    comp.apply_surface_events(&mut surface).unwrap();
    assert_eq!(comp.image_count(), 1);

    // Frame 4: invalid Residency followed by trailing DeleteImage { id: 2 }
    // The error must be returned AND the trailing DeleteImage must NOT be silently dropped!
    let mut enc4 = FrameEncoder::new(10, 4, 4);
    enc4.push_typed_record(TypedRecord::Graphics(GraphicsRecord::Residency {
        id: 99,
        width: 1,
        height: 1,
        format: 7, // unsupported format -> triggers validation error
        medium: GraphicsMedium::Inline,
        byte_len: 4,
        data: vec![0; 4],
    }));
    enc4.push_typed_record(TypedRecord::Graphics(GraphicsRecord::DeleteImage { id: 2 }));
    surface
        .apply(&decode_frame(&enc4.finish()).unwrap())
        .unwrap();
    let err = comp.apply_surface_events(&mut surface).unwrap_err();
    assert!(matches!(
        err,
        ParityError::UnsupportedImageFormat { format: 7 }
    ));
    assert_eq!(comp.image_count(), 0);
    assert_eq!(comp.total_bytes(), 0);
}

#[test]
fn kitty_shared_file_rejects_dev_shm_fifo_without_blocking() {
    let fifo_path = unique_shm_path("fifo");
    let _guard = ShmGuard(fifo_path.clone());
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo_path)
        .status()
        .expect("mkfifo should be available on Linux");
    assert!(status.success(), "mkfifo failed");

    let raw = fifo_path.to_string_lossy().into_owned();
    let err = load_verified_shared_file(raw.as_bytes(), 16, 1024).unwrap_err();
    assert!(
        matches!(
            err,
            ParityError::InvalidSharedFile { .. }
                | ParityError::OscParity(
                    ourio_osc_parity::ParityError::InvalidSharedFile { .. }
                )
        ),
        "expected InvalidSharedFile rejection for FIFO, got: {err}"
    );
}
