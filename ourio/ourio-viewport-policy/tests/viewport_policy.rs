//! Multi-client resize, auto-parking, and claim-viewport regression suite for
//! `ourio-viewport-policy` (`OUR-M2-3` / `OD-2`).

use ourio_viewport_policy::{
    CellSize, ClaimViewportAction, ClampIndicator, ClientAttachment, ClientId,
    ParkingState, PolicyAuditEvent, ViewportAction, ViewportPolicyConfig,
    ViewportPolicyController, ViewportPolicyError, WindowVisibility,
};
use ourio_zellij_bridge::SessionLifecycleState;

fn cid(raw: &str) -> ClientId {
    ClientId::new(raw).expect("valid test client id")
}

fn size(cols: u16, rows: u16) -> CellSize {
    CellSize::new(cols, rows).expect("valid non-zero test cell size")
}

fn attachment(
    id: &str,
    session: &str,
    tab_id: u32,
    cols: u16,
    rows: u16,
    visibility: WindowVisibility,
) -> ClientAttachment {
    ClientAttachment {
        client_id: cid(id),
        session_name: session.to_owned(),
        active_tab_id: tab_id,
        size: size(cols, rows),
        visibility,
    }
}

#[test]
fn cross_tab_clients_in_same_session_never_clamp_each_other() {
    let mut ctrl = ViewportPolicyController::new();

    let t1 = ctrl
        .attach(attachment(
            "win-large",
            "work-1",
            1,
            200,
            60,
            WindowVisibility::VisibleFocused,
        ))
        .expect("attach win-large");
    assert!(t1.actions.is_empty());

    let t2 = ctrl
        .attach(attachment(
            "win-small",
            "work-1",
            2,
            80,
            24,
            WindowVisibility::VisibleUnfocused,
        ))
        .expect("attach win-small");
    assert!(t2.actions.is_empty());

    assert_eq!(ctrl.effective_tab_size("work-1", 1), Some(size(200, 60)));
    assert_eq!(ctrl.effective_tab_size("work-1", 2), Some(size(80, 24)));
    assert_eq!(ctrl.clamp_indicator(&cid("win-large")), None);
    assert_eq!(ctrl.clamp_indicator(&cid("win-small")), None);
    assert!(ctrl.active_clamp_indicators("work-1").is_empty());
}

#[test]
fn same_tab_id_in_different_sessions_never_clamps() {
    let mut ctrl = ViewportPolicyController::new();

    ctrl.attach(attachment(
        "win-a",
        "session-a",
        1,
        180,
        50,
        WindowVisibility::VisibleFocused,
    ))
    .expect("attach win-a");
    ctrl.attach(attachment(
        "win-b",
        "session-b",
        1,
        70,
        20,
        WindowVisibility::VisibleFocused,
    ))
    .expect("attach win-b");

    assert_eq!(ctrl.effective_tab_size("session-a", 1), Some(size(180, 50)));
    assert_eq!(ctrl.effective_tab_size("session-b", 1), Some(size(70, 20)));
    assert_eq!(ctrl.clamp_indicator(&cid("win-a")), None);
    assert_eq!(ctrl.clamp_indicator(&cid("win-b")), None);
}

#[test]
fn minimized_hidden_and_offscreen_transitions_auto_park_and_unclamp() {
    let mut ctrl = ViewportPolicyController::new();

    ctrl.attach(attachment(
        "desktop-main",
        "dev",
        1,
        160,
        48,
        WindowVisibility::VisibleFocused,
    ))
    .expect("attach desktop-main");
    ctrl.attach(attachment(
        "side-pane",
        "dev",
        1,
        80,
        24,
        WindowVisibility::VisibleUnfocused,
    ))
    .expect("attach side-pane");

    // Both visible on tab 1 -> clamped to 80x24.
    assert_eq!(ctrl.effective_tab_size("dev", 1), Some(size(80, 24)));
    assert!(ctrl.clamp_indicator(&cid("desktop-main")).is_some());

    // Minimizing side-pane auto-parks it and restores desktop-main to full 160x48.
    let park = ctrl
        .update_visibility(&cid("side-pane"), WindowVisibility::Minimized)
        .expect("minimize side-pane");
    assert_eq!(
        park.actions,
        vec![ViewportAction::ParkClient {
            client_id: cid("side-pane"),
            session_name: "dev".to_owned(),
        }]
    );
    assert_eq!(ctrl.effective_tab_size("dev", 1), Some(size(160, 48)));
    assert_eq!(ctrl.clamp_indicator(&cid("desktop-main")), None);
    assert_eq!(
        ctrl.client(&cid("side-pane"))
            .expect("client exists")
            .parking,
        ParkingState::AutoParked {
            visibility: WindowVisibility::Minimized,
        }
    );

    // Switching from Minimized -> Hidden -> OffScreenWorkspace does not emit
    // duplicate ParkClient actions.
    let hidden = ctrl
        .update_visibility(&cid("side-pane"), WindowVisibility::Hidden)
        .expect("hide side-pane");
    assert!(hidden.actions.is_empty());

    let offscreen = ctrl
        .update_visibility(&cid("side-pane"), WindowVisibility::OffScreenWorkspace)
        .expect("move side-pane offscreen");
    assert!(offscreen.actions.is_empty());
    assert_eq!(ctrl.effective_tab_size("dev", 1), Some(size(160, 48)));

    // Restoring to VisibleUnfocused emits RestoreClient and re-applies clamp.
    let restore = ctrl
        .update_visibility(&cid("side-pane"), WindowVisibility::VisibleUnfocused)
        .expect("restore side-pane");
    assert_eq!(
        restore.actions,
        vec![ViewportAction::RestoreClient {
            client_id: cid("side-pane"),
            session_name: "dev".to_owned(),
            tab_id: 1,
        }]
    );
    assert_eq!(ctrl.effective_tab_size("dev", 1), Some(size(80, 24)));
    assert!(ctrl.clamp_indicator(&cid("desktop-main")).is_some());
}

#[test]
fn attaching_already_hidden_client_parks_immediately_without_clamping() {
    let mut ctrl = ViewportPolicyController::new();

    ctrl.attach(attachment(
        "active",
        "work-1",
        3,
        150,
        45,
        WindowVisibility::VisibleFocused,
    ))
    .expect("attach active");

    let hidden_attach = ctrl
        .attach(attachment(
            "bg-win",
            "work-1",
            3,
            60,
            18,
            WindowVisibility::OffScreenWorkspace,
        ))
        .expect("attach bg-win");

    assert_eq!(
        hidden_attach.actions,
        vec![ViewportAction::ParkClient {
            client_id: cid("bg-win"),
            session_name: "work-1".to_owned(),
        }]
    );
    assert_eq!(ctrl.effective_tab_size("work-1", 3), Some(size(150, 45)));
    assert_eq!(ctrl.clamp_indicator(&cid("active")), None);
}

#[test]
fn same_tab_clamp_indicator_and_claim_viewport_parks_competing_peers() {
    let mut ctrl = ViewportPolicyController::new();

    ctrl.attach(attachment(
        "monitor-4k",
        "main",
        1,
        220,
        65,
        WindowVisibility::VisibleFocused,
    ))
    .expect("attach monitor-4k");
    ctrl.attach(attachment(
        "laptop-b",
        "main",
        1,
        100,
        30,
        WindowVisibility::VisibleUnfocused,
    ))
    .expect("attach laptop-b");
    ctrl.attach(attachment(
        "laptop-a",
        "main",
        1,
        120,
        25,
        WindowVisibility::VisibleUnfocused,
    ))
    .expect("attach laptop-a");

    // Effective size is min(220,100,120) x min(65,30,25) = 100x25.
    assert_eq!(ctrl.effective_tab_size("main", 1), Some(size(100, 25)));

    let indicator = ctrl
        .clamp_indicator(&cid("monitor-4k"))
        .expect("monitor-4k should be clamped");
    assert_eq!(
        indicator,
        ClampIndicator {
            tab_id: 1,
            effective_size: size(100, 25),
            requested_size: size(220, 65),
            clamping_client_ids: vec![cid("laptop-a"), cid("laptop-b")],
            claim_action: ClaimViewportAction {
                client_id: cid("monitor-4k"),
                session_name: "main".to_owned(),
                tab_id: 1,
                peers_to_park: vec![cid("laptop-a"), cid("laptop-b")],
            },
        }
    );

    // Claiming viewport parks competing same-tab clients in deterministic order.
    let claim = ctrl
        .claim_viewport(&cid("monitor-4k"))
        .expect("claim viewport");
    assert_eq!(
        claim.actions,
        vec![
            ViewportAction::ParkClient {
                client_id: cid("laptop-a"),
                session_name: "main".to_owned(),
            },
            ViewportAction::ParkClient {
                client_id: cid("laptop-b"),
                session_name: "main".to_owned(),
            },
        ]
    );
    assert_eq!(ctrl.effective_tab_size("main", 1), Some(size(220, 65)));
    assert_eq!(ctrl.clamp_indicator(&cid("monitor-4k")), None);

    // Audit log records the claim event.
    assert!(ctrl.audit_log().iter().any(|ev| matches!(
        ev,
        PolicyAuditEvent::ViewportClaimed {
            claimer_id,
            tab_id: 1,
            parked_peers,
            ..
        } if claimer_id == &cid("monitor-4k")
            && parked_peers == &vec![cid("laptop-a"), cid("laptop-b")]
    )));

    // A previously ClaimParked visible client can reclaim the viewport.
    let reclaim = ctrl
        .claim_viewport(&cid("laptop-a"))
        .expect("reclaim viewport by laptop-a");
    assert_eq!(
        reclaim.actions,
        vec![
            ViewportAction::RestoreClient {
                client_id: cid("laptop-a"),
                session_name: "main".to_owned(),
                tab_id: 1,
            },
            ViewportAction::ParkClient {
                client_id: cid("monitor-4k"),
                session_name: "main".to_owned(),
            },
        ]
    );
    assert_eq!(ctrl.effective_tab_size("main", 1), Some(size(120, 25)));
}

#[test]
fn claim_viewport_rejects_non_visible_client() {
    let mut ctrl = ViewportPolicyController::new();

    ctrl.attach(attachment(
        "hidden-win",
        "main",
        1,
        120,
        40,
        WindowVisibility::Minimized,
    ))
    .expect("attach hidden-win");

    let err = ctrl
        .claim_viewport(&cid("hidden-win"))
        .expect_err("minimized client cannot claim viewport");
    assert!(matches!(err, ViewportPolicyError::ClientNotVisible { .. }));
}

#[test]
fn switch_tab_and_resize_recompute_effective_sizes_and_restore_claim_parked() {
    let mut ctrl = ViewportPolicyController::new();

    ctrl.attach(attachment(
        "win-1",
        "work",
        1,
        160,
        50,
        WindowVisibility::VisibleFocused,
    ))
    .expect("attach win-1");
    ctrl.attach(attachment(
        "win-2",
        "work",
        1,
        90,
        30,
        WindowVisibility::VisibleUnfocused,
    ))
    .expect("attach win-2");

    ctrl.claim_viewport(&cid("win-1")).expect("win-1 claims");
    assert_eq!(ctrl.effective_tab_size("work", 1), Some(size(160, 50)));

    // When claim-parked win-2 switches to tab 2, it is no longer competing on tab 1
    // and restores cleanly on tab 2.
    let sw = ctrl
        .switch_tab(&cid("win-2"), 2)
        .expect("win-2 switches to tab 2");
    assert_eq!(
        sw.actions,
        vec![ViewportAction::RestoreClient {
            client_id: cid("win-2"),
            session_name: "work".to_owned(),
            tab_id: 2,
        }]
    );
    assert_eq!(ctrl.effective_tab_size("work", 1), Some(size(160, 50)));
    assert_eq!(ctrl.effective_tab_size("work", 2), Some(size(90, 30)));

    // Resizing win-2 updates tab 2 effective size without touching tab 1.
    ctrl.update_size(&cid("win-2"), size(140, 42))
        .expect("resize win-2");
    assert_eq!(ctrl.effective_tab_size("work", 2), Some(size(140, 42)));
    assert_eq!(ctrl.effective_tab_size("work", 1), Some(size(160, 50)));
}

#[test]
fn disconnect_cleanup_removes_client_and_unclamps_remaining_peers() {
    let mut ctrl = ViewportPolicyController::new();

    ctrl.attach(attachment(
        "big",
        "ops",
        1,
        180,
        55,
        WindowVisibility::VisibleFocused,
    ))
    .expect("attach big");
    ctrl.attach(attachment(
        "small",
        "ops",
        1,
        80,
        24,
        WindowVisibility::VisibleUnfocused,
    ))
    .expect("attach small");

    assert_eq!(ctrl.effective_tab_size("ops", 1), Some(size(80, 24)));

    ctrl.detach(&cid("small")).expect("detach small");
    assert_eq!(ctrl.client_count(), 1);
    assert_eq!(ctrl.effective_tab_size("ops", 1), Some(size(180, 55)));
    assert_eq!(ctrl.clamp_indicator(&cid("big")), None);

    // Detaching last client clears tab effective size.
    ctrl.detach(&cid("big")).expect("detach big");
    assert_eq!(ctrl.client_count(), 0);
    assert_eq!(ctrl.effective_tab_size("ops", 1), None);
}

#[test]
fn session_ended_lifecycle_prunes_all_clients_in_session() {
    let mut ctrl = ViewportPolicyController::new();

    ctrl.attach(attachment(
        "c1",
        "ephemeral",
        1,
        120,
        40,
        WindowVisibility::VisibleFocused,
    ))
    .expect("attach c1");
    ctrl.attach(attachment(
        "c2",
        "other",
        1,
        120,
        40,
        WindowVisibility::VisibleFocused,
    ))
    .expect("attach c2");

    let removed = ctrl
        .apply_session_lifecycle("ephemeral", SessionLifecycleState::Exited)
        .expect("apply exited lifecycle");
    assert_eq!(removed, vec![cid("c1")]);
    assert_eq!(ctrl.client_count(), 1);
    assert!(ctrl.client(&cid("c2")).is_some());
}

#[test]
fn boundary_validation_rejects_invalid_ids_zero_dims_and_capacity_overflow() {
    // Invalid client IDs
    assert!(matches!(
        ClientId::new(""),
        Err(ViewportPolicyError::InvalidClientId { .. })
    ));
    assert!(matches!(
        ClientId::new("-bad"),
        Err(ViewportPolicyError::InvalidClientId { .. })
    ));
    assert!(matches!(
        ClientId::new("bad id\n"),
        Err(ViewportPolicyError::InvalidClientId { .. })
    ));
    let overlong = "a".repeat(129);
    assert!(matches!(
        ClientId::new(&overlong),
        Err(ViewportPolicyError::InvalidClientId { .. })
    ));

    // Zero cell dimensions
    assert!(matches!(
        CellSize::new(0, 24),
        Err(ViewportPolicyError::InvalidCellSize { cols: 0, rows: 24 })
    ));
    assert!(matches!(
        CellSize::new(80, 0),
        Err(ViewportPolicyError::InvalidCellSize { cols: 80, rows: 0 })
    ));

    // Invalid session name rejected via ourio-zellij-bridge
    let mut ctrl = ViewportPolicyController::with_config(ViewportPolicyConfig {
        max_clients: 2,
        max_audit_events: 16,
    })
    .expect("valid config");

    let bad_session = ctrl.attach(attachment(
        "c1",
        "-evil-flag",
        1,
        80,
        24,
        WindowVisibility::VisibleFocused,
    ));
    assert!(matches!(bad_session, Err(ViewportPolicyError::Bridge(_))));

    // Duplicate attach and capacity overflow
    ctrl.attach(attachment(
        "c1",
        "work",
        1,
        80,
        24,
        WindowVisibility::VisibleFocused,
    ))
    .expect("attach c1");
    assert!(matches!(
        ctrl.attach(attachment(
            "c1",
            "work",
            1,
            80,
            24,
            WindowVisibility::VisibleFocused,
        )),
        Err(ViewportPolicyError::DuplicateClient { .. })
    ));

    ctrl.attach(attachment(
        "c2",
        "work",
        2,
        100,
        30,
        WindowVisibility::VisibleFocused,
    ))
    .expect("attach c2");

    assert!(matches!(
        ctrl.attach(attachment(
            "c3",
            "work",
            3,
            100,
            30,
            WindowVisibility::VisibleFocused,
        )),
        Err(ViewportPolicyError::CapacityExceeded { max: 2 })
    ));
}

#[test]
fn asymmetric_mutual_clamping_reports_indicators_for_both_clients() {
    let mut ctrl = ViewportPolicyController::new();

    ctrl.attach(attachment(
        "wide-short",
        "mix",
        1,
        160,
        24,
        WindowVisibility::VisibleFocused,
    ))
    .expect("attach wide-short");
    ctrl.attach(attachment(
        "narrow-tall",
        "mix",
        1,
        80,
        48,
        WindowVisibility::VisibleUnfocused,
    ))
    .expect("attach narrow-tall");

    assert_eq!(ctrl.effective_tab_size("mix", 1), Some(size(80, 24)));

    let wide = ctrl
        .clamp_indicator(&cid("wide-short"))
        .expect("wide-short clamped on cols");
    assert_eq!(wide.effective_size, size(80, 24));
    assert_eq!(wide.clamping_client_ids, vec![cid("narrow-tall")]);

    let narrow = ctrl
        .clamp_indicator(&cid("narrow-tall"))
        .expect("narrow-tall clamped on rows");
    assert_eq!(narrow.effective_size, size(80, 24));
    assert_eq!(narrow.clamping_client_ids, vec![cid("wide-short")]);

    let all = ctrl.active_clamp_indicators("mix");
    assert_eq!(all.len(), 2);
}

#[test]
fn bounded_audit_log_evicts_oldest_and_zero_max_clients_rejected() {
    assert!(matches!(
        ViewportPolicyController::with_config(ViewportPolicyConfig {
            max_clients: 0,
            max_audit_events: 8,
        }),
        Err(ViewportPolicyError::InvalidConfig { .. })
    ));

    let mut ctrl = ViewportPolicyController::with_config(ViewportPolicyConfig {
        max_clients: 4,
        max_audit_events: 2,
    })
    .expect("valid bounded config");

    ctrl.attach(attachment(
        "c1",
        "work",
        1,
        100,
        30,
        WindowVisibility::VisibleFocused,
    ))
    .expect("attach c1");
    ctrl.update_size(&cid("c1"), size(110, 35))
        .expect("resize 1");
    ctrl.update_size(&cid("c1"), size(120, 40))
        .expect("resize 2");

    assert_eq!(ctrl.audit_log().len(), 2);
    assert!(matches!(
        ctrl.audit_log().front(),
        Some(PolicyAuditEvent::ClientResized { size, .. }) if *size == CellSize { cols: 110, rows: 35 }
    ));
    assert!(matches!(
        ctrl.audit_log().back(),
        Some(PolicyAuditEvent::ClientResized { size, .. }) if *size == CellSize { cols: 120, rows: 40 }
    ));
}

#[test]
fn unknown_client_operations_return_typed_unknown_client_error() {
    let mut ctrl = ViewportPolicyController::new();
    let missing = cid("ghost");

    assert!(matches!(
        ctrl.detach(&missing),
        Err(ViewportPolicyError::UnknownClient { .. })
    ));
    assert!(matches!(
        ctrl.update_visibility(&missing, WindowVisibility::Minimized),
        Err(ViewportPolicyError::UnknownClient { .. })
    ));
    assert!(matches!(
        ctrl.update_size(&missing, size(80, 24)),
        Err(ViewportPolicyError::UnknownClient { .. })
    ));
    assert!(matches!(
        ctrl.switch_tab(&missing, 2),
        Err(ViewportPolicyError::UnknownClient { .. })
    ));
    assert!(matches!(
        ctrl.claim_viewport(&missing),
        Err(ViewportPolicyError::UnknownClient { .. })
    ));
}
