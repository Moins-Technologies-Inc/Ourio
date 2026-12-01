//! Round-1 review finding regression tests (F1–F6) for `ourio-viewport-policy`.

use ourio_viewport_policy::{
    CellSize, ClientAttachment, ClientId, MAX_AUDIT_EVENTS_LIMIT, MAX_CLIENTS_LIMIT,
    ParkingState, PolicyAuditEvent, PolicyTransition, ViewportAction,
    ViewportPolicyConfig, ViewportPolicyController, ViewportPolicyError,
    WindowVisibility,
};
use ourio_zellij_bridge::SessionLifecycleState;
use serde::Deserialize;
use serde::de::value::{Error as ValueDeError, MapDeserializer};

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

fn deserialize_cell_size(cols: u16, rows: u16) -> Result<CellSize, ValueDeError> {
    let fields = [("cols", cols), ("rows", rows)];
    let de = MapDeserializer::<_, ValueDeError>::new(fields.into_iter());
    CellSize::deserialize(de)
}

#[test]
fn f1_minimizing_and_unminimizing_claim_parked_peer_never_restores_or_reclamps() {
    let mut ctrl = ViewportPolicyController::new();

    ctrl.attach(attachment(
        "big",
        "work",
        1,
        160,
        48,
        WindowVisibility::VisibleFocused,
    ))
    .expect("attach big");
    ctrl.attach(attachment(
        "small",
        "work",
        1,
        80,
        24,
        WindowVisibility::VisibleUnfocused,
    ))
    .expect("attach small");

    ctrl.claim_viewport(&cid("big")).expect("big claims tab 1");
    assert_eq!(ctrl.effective_tab_size("work", 1), Some(size(160, 48)));

    // Minimizing a ClaimParked peer must preserve ClaimParked and emit no actions.
    let min_t = ctrl
        .update_visibility(&cid("small"), WindowVisibility::Minimized)
        .expect("minimize small");
    assert!(min_t.actions.is_empty());
    let snap = ctrl.client(&cid("small")).expect("small exists");
    assert_eq!(snap.visibility, WindowVisibility::Minimized);
    assert_eq!(
        snap.parking,
        ParkingState::ClaimParked {
            claimed_by: cid("big"),
        }
    );

    // Unminimizing while big still holds the claim must NOT restore or re-clamp.
    let unmin_t = ctrl
        .update_visibility(&cid("small"), WindowVisibility::VisibleFocused)
        .expect("unminimize small");
    assert!(unmin_t.actions.is_empty());
    assert!(unmin_t.audit_events.is_empty());
    assert_eq!(ctrl.effective_tab_size("work", 1), Some(size(160, 48)));
    assert_eq!(
        ctrl.client(&cid("small")).expect("small exists").parking,
        ParkingState::ClaimParked {
            claimed_by: cid("big"),
        }
    );
}

#[test]
fn f1_switch_tab_on_non_visible_claim_parked_peer_auto_parks_then_restores_when_visible()
{
    let mut ctrl = ViewportPolicyController::new();

    ctrl.attach(attachment(
        "big",
        "work",
        1,
        160,
        48,
        WindowVisibility::VisibleFocused,
    ))
    .expect("attach big");
    ctrl.attach(attachment(
        "small",
        "work",
        1,
        80,
        24,
        WindowVisibility::VisibleUnfocused,
    ))
    .expect("attach small");

    ctrl.claim_viewport(&cid("big")).expect("big claims tab 1");
    ctrl.update_visibility(&cid("small"), WindowVisibility::Minimized)
        .expect("minimize small");

    // Switching tabs while minimized leaves the contested tab and becomes AutoParked
    // without emitting RestoreClient immediately.
    let sw = ctrl
        .switch_tab(&cid("small"), 2)
        .expect("switch minimized small to tab 2");
    assert!(sw.actions.is_empty());
    assert_eq!(
        ctrl.client(&cid("small")).expect("small exists").parking,
        ParkingState::AutoParked {
            visibility: WindowVisibility::Minimized,
        }
    );
    assert_eq!(ctrl.effective_tab_size("work", 2), None);

    // Restoring visibility on tab 2 now restores small on tab 2.
    let vis = ctrl
        .update_visibility(&cid("small"), WindowVisibility::VisibleFocused)
        .expect("unminimize small on tab 2");
    assert_eq!(
        vis.actions,
        vec![ViewportAction::RestoreClient {
            client_id: cid("small"),
            session_name: "work".to_owned(),
            tab_id: 2,
        }]
    );
    assert_eq!(ctrl.effective_tab_size("work", 2), Some(size(80, 24)));
}

#[test]
fn f2_claim_viewport_rebinds_existing_claim_parked_peers_without_duplicate_park() {
    let mut ctrl = ViewportPolicyController::new();

    ctrl.attach(attachment(
        "a",
        "work",
        1,
        200,
        60,
        WindowVisibility::VisibleFocused,
    ))
    .expect("attach a");
    ctrl.attach(attachment(
        "b",
        "work",
        1,
        120,
        30,
        WindowVisibility::VisibleUnfocused,
    ))
    .expect("attach b");
    ctrl.attach(attachment(
        "c",
        "work",
        1,
        80,
        24,
        WindowVisibility::VisibleUnfocused,
    ))
    .expect("attach c");

    ctrl.claim_viewport(&cid("a")).expect("a claims tab 1");

    // b reclaims: restores b, parks a, and rebinds c to b without duplicate ParkClient(c).
    let reclaim = ctrl.claim_viewport(&cid("b")).expect("b reclaims tab 1");
    assert_eq!(
        reclaim.actions,
        vec![
            ViewportAction::RestoreClient {
                client_id: cid("b"),
                session_name: "work".to_owned(),
                tab_id: 1,
            },
            ViewportAction::ParkClient {
                client_id: cid("a"),
                session_name: "work".to_owned(),
            },
        ]
    );
    assert_eq!(
        ctrl.client(&cid("c")).expect("c exists").parking,
        ParkingState::ClaimParked {
            claimed_by: cid("b"),
        }
    );

    // Detaching a must NOT release c because b now owns the claim.
    let detach_a = ctrl.detach(&cid("a")).expect("detach a");
    assert!(detach_a.actions.is_empty());
    assert_eq!(ctrl.effective_tab_size("work", 1), Some(size(120, 30)));

    // Detaching b releases c back to Active on tab 1.
    let detach_b = ctrl.detach(&cid("b")).expect("detach b");
    assert_eq!(
        detach_b.actions,
        vec![ViewportAction::RestoreClient {
            client_id: cid("c"),
            session_name: "work".to_owned(),
            tab_id: 1,
        }]
    );
    assert_eq!(ctrl.effective_tab_size("work", 1), Some(size(80, 24)));
}

#[test]
fn f2_claimer_detach_releases_visible_and_auto_parks_hidden_claimed_peers() {
    let mut ctrl = ViewportPolicyController::new();

    ctrl.attach(attachment(
        "claimer",
        "work",
        1,
        200,
        60,
        WindowVisibility::VisibleFocused,
    ))
    .expect("attach claimer");
    ctrl.attach(attachment(
        "vis",
        "work",
        1,
        100,
        30,
        WindowVisibility::VisibleUnfocused,
    ))
    .expect("attach vis");
    ctrl.attach(attachment(
        "hid",
        "work",
        1,
        80,
        24,
        WindowVisibility::VisibleUnfocused,
    ))
    .expect("attach hid");

    ctrl.claim_viewport(&cid("claimer"))
        .expect("claimer claims");
    ctrl.update_visibility(&cid("hid"), WindowVisibility::Hidden)
        .expect("hide hid");

    let detach = ctrl.detach(&cid("claimer")).expect("detach claimer");
    assert_eq!(
        detach.actions,
        vec![ViewportAction::RestoreClient {
            client_id: cid("vis"),
            session_name: "work".to_owned(),
            tab_id: 1,
        }]
    );
    assert_eq!(
        ctrl.client(&cid("vis")).expect("vis exists").parking,
        ParkingState::Active
    );
    assert_eq!(
        ctrl.client(&cid("hid")).expect("hid exists").parking,
        ParkingState::AutoParked {
            visibility: WindowVisibility::Hidden,
        }
    );
    assert_eq!(ctrl.effective_tab_size("work", 1), Some(size(100, 30)));
}

#[test]
fn f2_claimer_switch_tab_releases_claimed_peers() {
    let mut ctrl = ViewportPolicyController::new();

    ctrl.attach(attachment(
        "claimer",
        "work",
        1,
        200,
        60,
        WindowVisibility::VisibleFocused,
    ))
    .expect("attach claimer");
    ctrl.attach(attachment(
        "peer",
        "work",
        1,
        80,
        24,
        WindowVisibility::VisibleUnfocused,
    ))
    .expect("attach peer");

    ctrl.claim_viewport(&cid("claimer"))
        .expect("claimer claims");

    let sw = ctrl
        .switch_tab(&cid("claimer"), 2)
        .expect("claimer switches to tab 2");
    assert_eq!(
        sw.actions,
        vec![ViewportAction::RestoreClient {
            client_id: cid("peer"),
            session_name: "work".to_owned(),
            tab_id: 1,
        }]
    );
    assert_eq!(ctrl.effective_tab_size("work", 1), Some(size(80, 24)));
    assert_eq!(ctrl.effective_tab_size("work", 2), Some(size(200, 60)));
}

#[test]
fn f2_claimer_auto_park_releases_claimed_peers() {
    let mut ctrl = ViewportPolicyController::new();

    ctrl.attach(attachment(
        "claimer",
        "work",
        1,
        200,
        60,
        WindowVisibility::VisibleFocused,
    ))
    .expect("attach claimer");
    ctrl.attach(attachment(
        "peer",
        "work",
        1,
        80,
        24,
        WindowVisibility::VisibleUnfocused,
    ))
    .expect("attach peer");

    ctrl.claim_viewport(&cid("claimer"))
        .expect("claimer claims");

    let park = ctrl
        .update_visibility(&cid("claimer"), WindowVisibility::Minimized)
        .expect("minimize claimer");
    assert_eq!(
        park.actions,
        vec![
            ViewportAction::ParkClient {
                client_id: cid("claimer"),
                session_name: "work".to_owned(),
            },
            ViewportAction::RestoreClient {
                client_id: cid("peer"),
                session_name: "work".to_owned(),
                tab_id: 1,
            },
        ]
    );
    assert_eq!(ctrl.effective_tab_size("work", 1), Some(size(80, 24)));
}

#[test]
fn f2_session_exited_removes_clients_without_spurious_restore_events() {
    let mut ctrl = ViewportPolicyController::new();

    ctrl.attach(attachment(
        "a-claimer",
        "ephemeral",
        1,
        200,
        60,
        WindowVisibility::VisibleFocused,
    ))
    .expect("attach a-claimer");
    ctrl.attach(attachment(
        "b-peer",
        "ephemeral",
        1,
        80,
        24,
        WindowVisibility::VisibleUnfocused,
    ))
    .expect("attach b-peer");

    ctrl.claim_viewport(&cid("a-claimer"))
        .expect("a-claimer claims");
    let before = ctrl.audit_log().len();

    let removed = ctrl
        .apply_session_lifecycle("ephemeral", SessionLifecycleState::Exited)
        .expect("session exited");
    assert_eq!(removed, vec![cid("a-claimer"), cid("b-peer")]);

    let added: Vec<&PolicyAuditEvent> = ctrl.audit_log().iter().skip(before).collect();
    assert_eq!(added.len(), 2);
    assert!(
        added
            .iter()
            .all(|ev| matches!(ev, PolicyAuditEvent::ClientDetached { .. }))
    );
}

#[test]
fn f3_cell_size_deserialize_rejects_zero_cols_and_zero_rows() {
    assert_eq!(
        deserialize_cell_size(80, 24).expect("valid cell size deserializes"),
        size(80, 24)
    );
    assert!(
        deserialize_cell_size(0, 24).is_err(),
        "cols == 0 must fail deserialization"
    );
    assert!(
        deserialize_cell_size(80, 0).is_err(),
        "rows == 0 must fail deserialization"
    );
}

#[test]
fn f4_noop_update_size_and_switch_tab_emit_no_audit_events() {
    let mut ctrl = ViewportPolicyController::with_config(ViewportPolicyConfig {
        max_clients: 4,
        max_audit_events: 2,
    })
    .expect("valid config");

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
        .expect("resize c1");
    let before: Vec<PolicyAuditEvent> = ctrl.audit_log().iter().cloned().collect();

    let noop_size = ctrl
        .update_size(&cid("c1"), size(110, 35))
        .expect("same size is no-op");
    assert_eq!(noop_size, PolicyTransition::default());

    let noop_tab = ctrl.switch_tab(&cid("c1"), 1).expect("same tab is no-op");
    assert_eq!(noop_tab, PolicyTransition::default());

    let after: Vec<PolicyAuditEvent> = ctrl.audit_log().iter().cloned().collect();
    assert_eq!(before, after);
}

#[test]
fn f6_with_config_rejects_excessive_max_clients_and_max_audit_events() {
    assert!(
        ViewportPolicyController::with_config(ViewportPolicyConfig {
            max_clients: MAX_CLIENTS_LIMIT,
            max_audit_events: MAX_AUDIT_EVENTS_LIMIT,
        })
        .is_ok()
    );
    assert!(matches!(
        ViewportPolicyController::with_config(ViewportPolicyConfig {
            max_clients: MAX_CLIENTS_LIMIT + 1,
            max_audit_events: 16,
        }),
        Err(ViewportPolicyError::InvalidConfig { .. })
    ));
    assert!(matches!(
        ViewportPolicyController::with_config(ViewportPolicyConfig {
            max_clients: 16,
            max_audit_events: MAX_AUDIT_EVENTS_LIMIT + 1,
        }),
        Err(ViewportPolicyError::InvalidConfig { .. })
    ));
}
