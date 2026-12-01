//! Resize coordinator, side-channel fallback, and Unix socket path limit tests.

use std::path::Path;

use ourio_renderframe::client::resolve_session_socket_path;
use ourio_renderframe::error::{FallbackReason, IpcError};
use ourio_renderframe::proto::Size;
use ourio_renderframe::resize::{
    FallbackDecision, IntegrationMode, IntegrationSession, ResizeCoordinator,
    ResizeOutcome,
};

#[test]
fn resize_coordinator_coalesces_bursts_and_tracks_generation() {
    let mut coord = ResizeCoordinator::new(Size { cols: 80, rows: 24 });

    // Rapid burst of 50 window resizes should coalesce to the latest target
    for step in 1..=50u32 {
        coord.request_window_resize(Size {
            cols: 80 + step,
            rows: 24 + (step / 2),
        });
    }

    let dispatched = coord
        .take_pending_resize()
        .expect("coalesced resize must be dispatched");
    assert_eq!(
        dispatched.size,
        Size {
            cols: 130,
            rows: 49
        }
    );
    assert_eq!(dispatched.generation, 50);
    assert!(coord.take_pending_resize().is_none());

    // Frame with old dimensions while generation 50 is in flight is marked stale
    assert_eq!(
        coord.observe_frame(Size { cols: 80, rows: 24 }, 10),
        ResizeOutcome::StaleWhileResizing {
            pending_generation: 50,
        }
    );

    // Frame matching target dimensions settles the pending resize
    assert_eq!(
        coord.observe_frame(
            Size {
                cols: 130,
                rows: 49
            },
            11
        ),
        ResizeOutcome::Settled { generation: 50 }
    );
    assert!(!coord.has_in_flight_resize());

    // Duplicate resize to same active size is a no-op
    coord.request_window_resize(Size {
        cols: 130,
        rows: 49,
    });
    assert!(coord.take_pending_resize().is_none());
}

#[test]
fn resize_coordinator_tracks_per_pane_requests() {
    let mut coord = ResizeCoordinator::new(Size {
        cols: 120,
        rows: 40,
    });
    coord.request_pane_resize(7, Size { cols: 60, rows: 20 });
    coord.request_pane_resize(7, Size { cols: 64, rows: 22 });

    let pane_req = coord
        .take_pending_pane_resize(7)
        .expect("pane resize must be queued");
    assert_eq!(pane_req.size, Size { cols: 64, rows: 22 });
    assert!(coord.take_pending_pane_resize(7).is_none());
}

#[test]
fn integration_session_falls_back_to_side_channel_on_incompatible_contract_or_wire() {
    let mut session = IntegrationSession::new_native(1);
    assert_eq!(session.mode(), IntegrationMode::NativeRenderFrame);

    // Unsupported wire version triggers SideChannel fallback
    let decision = session.evaluate_wire_version(99);
    assert_eq!(
        decision,
        FallbackDecision::FallbackToSideChannel(FallbackReason::UnsupportedWireVersion {
            version: 99,
        })
    );
    assert_eq!(session.mode(), IntegrationMode::SideChannel);

    // Contract version mismatch triggers SideChannel fallback
    let mut session2 = IntegrationSession::new_native(1);
    let decision2 = session2.evaluate_contract_version(2);
    assert_eq!(
        decision2,
        FallbackDecision::FallbackToSideChannel(
            FallbackReason::ContractVersionMismatch {
                expected: 1,
                observed: 2,
            }
        )
    );
    assert_eq!(session2.mode(), IntegrationMode::SideChannel);

    // Handshake failure triggers SideChannel fallback
    let mut session3 = IntegrationSession::new_native(1);
    let decision3 = session3.record_handshake_failure("legacy ANSI Render received");
    assert_eq!(
        decision3,
        FallbackDecision::FallbackToSideChannel(FallbackReason::HandshakeFailed {
            detail: "legacy ANSI Render received".to_string(),
        })
    );
    assert_eq!(session3.mode(), IntegrationMode::SideChannel);
}

#[test]
fn socket_path_rejects_sun_path_over_107_bytes() {
    let long_dir = format!("/tmp/{}", "a".repeat(95));
    let err = resolve_session_socket_path(Path::new(&long_dir), "0123456789ab")
        .expect_err("path over 107 bytes must fail");
    assert!(matches!(err, IpcError::SocketPathTooLong { .. }));
}

#[test]
fn resize_coordinator_handles_a_b_a_without_premature_settle() {
    let mut coord = ResizeCoordinator::new(Size { cols: 80, rows: 24 });

    // 80x24 -> 100x30 (gen 1) dispatched
    coord.request_window_resize(Size {
        cols: 100,
        rows: 30,
    });
    let req1 = coord.take_pending_resize().expect("gen 1 dispatched");
    assert_eq!(req1.generation, 1);
    assert_eq!(
        req1.size,
        Size {
            cols: 100,
            rows: 30
        }
    );

    // While gen 1 is in flight, user resizes back to 80x24 (gen 2)
    coord.request_window_resize(Size { cols: 80, rows: 24 });
    // Must hold at most one in_flight on the wire until gen 1 settles
    assert!(
        coord.take_pending_resize().is_none(),
        "must not overwrite in_flight gen 1 while unconfirmed"
    );

    // Pre-resize 80x24 frame arrives while gen 1 (100x30) is in flight -> stale
    assert!(matches!(
        coord.observe_frame(Size { cols: 80, rows: 24 }, 1),
        ResizeOutcome::StaleWhileResizing { .. }
    ));

    // Transient 100x30 frame arrives confirming gen 1, but gen 2 (80x24) is queued!
    assert_eq!(
        coord.observe_frame(
            Size {
                cols: 100,
                rows: 30
            },
            2
        ),
        ResizeOutcome::StaleWhileResizing {
            pending_generation: 2
        }
    );

    // Now gen 2 is ready to dispatch (or promoted)
    let req2 = coord
        .take_pending_resize()
        .expect("gen 2 must be dispatched once gen 1 settles");
    assert_eq!(req2.generation, 2);
    assert_eq!(req2.size, Size { cols: 80, rows: 24 });

    // Final 80x24 frame arrives -> settles gen 2!
    assert_eq!(
        coord.observe_frame(Size { cols: 80, rows: 24 }, 3),
        ResizeOutcome::Settled { generation: 2 }
    );
    assert!(!coord.has_in_flight_resize());
    assert_eq!(coord.active_size(), Size { cols: 80, rows: 24 });
}

#[test]
fn resize_coordinator_clamps_sizes_to_u16_bounds() {
    let mut coord = ResizeCoordinator::new(Size { cols: 80, rows: 24 });
    let max_u16 = u32::from(u16::MAX);

    coord.request_window_resize(Size {
        cols: max_u16 + 500,
        rows: max_u16 + 1,
    });
    let req = coord.take_pending_resize().expect("clamped window resize");
    assert_eq!(
        req.size,
        Size {
            cols: max_u16,
            rows: max_u16
        }
    );

    coord.request_pane_resize(
        9,
        Size {
            cols: max_u16 + 42,
            rows: max_u16 + 99,
        },
    );
    let pane_req = coord
        .take_pending_pane_resize(9)
        .expect("clamped pane resize");
    assert_eq!(
        pane_req.size,
        Size {
            cols: max_u16,
            rows: max_u16
        }
    );
}
