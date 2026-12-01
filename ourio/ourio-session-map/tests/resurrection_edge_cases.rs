//! Regression tests for resurrection edge cases: sibling isolation after
//! session-level resurrection (F1), spawn-before-resurrection continuity (F2a),
//! stale pane-ID reuse (F2b), and cycle rejection / idempotency (F2c).

use ourio_session_map::{BindingInput, PredecessorRef, SessionMapError, SessionMapStore};

const UUID_G1_PANE_A: &str = "0190a1b2-0001-7000-8000-000000000001";
const UUID_G2_PANE_A: &str = "0190a1b2-0002-7000-8000-000000000002";
const UUID_G3_PANE_A: &str = "0190a1b2-0003-7000-8000-000000000003";
const UUID_PANE_B: &str = "0190a1b2-0004-7000-8000-000000000004";
const UUID_OTHER_TAB: &str = "0190a1b2-0005-7000-8000-000000000005";
const UUID_SIMPLE_HEX: &str = "0190a1b2000870008000000000000008";

fn binding(
    session: &str,
    window: &str,
    workspace: &str,
    zj_session: &str,
    tab: &str,
    pane: &str,
    timestamps: (i64, i64),
) -> BindingInput {
    BindingInput {
        atuin_session_id: session.to_owned(),
        ourio_window_id: window.to_owned(),
        ourio_workspace_id: workspace.to_owned(),
        zellij_session: zj_session.to_owned(),
        zellij_tab_id: tab.to_owned(),
        zellij_pane_id: pane.to_owned(),
        created_at_ms: timestamps.0,
        last_seen_at_ms: timestamps.1,
    }
}

#[test]
fn session_level_resurrection_does_not_leak_sibling_panes_or_tabs() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("session-map.db");
    let mut store = SessionMapStore::open(&db_path).expect("open store");

    store
        .record_binding(&binding(
            UUID_G1_PANE_A,
            "win-1",
            "ws-1",
            "zj-old",
            "tab-1",
            "pane-1",
            (1_000, 1_100),
        ))
        .expect("record pane-1");
    store
        .record_binding(&binding(
            UUID_PANE_B,
            "win-1",
            "ws-1",
            "zj-old",
            "tab-1",
            "pane-2",
            (1_200, 1_300),
        ))
        .expect("record pane-2");
    store
        .record_binding(&binding(
            UUID_OTHER_TAB,
            "win-1",
            "ws-1",
            "zj-old",
            "tab-2",
            "pane-3",
            (1_400, 1_500),
        ))
        .expect("record tab-2");

    store
        .record_resurrection(
            &PredecessorRef::Session {
                zellij_session: "zj-old".to_owned(),
            },
            &binding(
                UUID_SIMPLE_HEX,
                "win-2",
                "ws-2",
                "zj-new",
                "tab-9",
                "pane-9",
                (2_000, 2_100),
            ),
        )
        .expect("session-level resurrection");

    // Pane queries must NOT leak sibling panes or tabs.
    assert_eq!(
        store
            .sessions_for_pane("zj-old", "tab-1", "pane-1")
            .expect("pane-1"),
        vec![UUID_G1_PANE_A.to_owned()]
    );
    assert_eq!(
        store
            .sessions_for_pane("zj-old", "tab-1", "pane-2")
            .expect("pane-2"),
        vec![UUID_PANE_B.to_owned()]
    );
    assert_eq!(
        store
            .sessions_for_pane("zj-new", "tab-9", "pane-9")
            .expect("pane-9"),
        vec![UUID_SIMPLE_HEX.to_owned()]
    );

    // Tab queries must NOT leak sibling tabs.
    assert_eq!(
        store
            .sessions_for_tab("zj-old", "tab-1")
            .expect("old tab-1"),
        vec![UUID_G1_PANE_A.to_owned(), UUID_PANE_B.to_owned()]
    );
    assert_eq!(
        store
            .sessions_for_tab("zj-new", "tab-9")
            .expect("new tab-9"),
        vec![UUID_SIMPLE_HEX.to_owned()]
    );

    // Session, workspace, and window queries on the resurrected session include predecessor history.
    let expected_full = vec![
        UUID_G1_PANE_A.to_owned(),
        UUID_PANE_B.to_owned(),
        UUID_OTHER_TAB.to_owned(),
        UUID_SIMPLE_HEX.to_owned(),
    ];
    assert_eq!(
        store.sessions_for_zellij_session("zj-new").expect("zj-new"),
        expected_full
    );
    assert_eq!(
        store.sessions_for_workspace("ws-2").expect("ws-2"),
        expected_full
    );
    assert_eq!(
        store.sessions_for_window("win-2").expect("win-2"),
        expected_full
    );
}

#[test]
fn spawn_before_resurrection_preserves_existing_children_lineage() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("session-map.db");
    let mut store = SessionMapStore::open(&db_path).expect("open store");

    // Predecessor pane recorded first.
    store
        .record_binding(&binding(
            UUID_G1_PANE_A,
            "win-1",
            "ws-1",
            "zj-1",
            "tab-1",
            "pane-old",
            (1_000, 1_100),
        ))
        .expect("record pred");

    // Successor U2 spawns and records a binding BEFORE resurrection arrives,
    // and child U3 attaches to U2's pane/lineage.
    store
        .record_binding(&binding(
            UUID_G2_PANE_A,
            "win-1",
            "ws-1",
            "zj-1",
            "tab-1",
            "pane-new",
            (2_000, 2_100),
        ))
        .expect("record u2 before resurrection");
    store
        .record_resurrection(
            &PredecessorRef::Pane {
                zellij_session: "zj-1".to_owned(),
                zellij_tab_id: "tab-1".to_owned(),
                zellij_pane_id: "pane-new".to_owned(),
            },
            &binding(
                UUID_G3_PANE_A,
                "win-1",
                "ws-1",
                "zj-1",
                "tab-1",
                "pane-grandchild",
                (3_000, 3_100),
            ),
        )
        .expect("record u3 child");

    // Late resurrection links pane-old -> U2. Child U3 must remain correlated!
    store
        .record_resurrection(
            &PredecessorRef::Pane {
                zellij_session: "zj-1".to_owned(),
                zellij_tab_id: "tab-1".to_owned(),
                zellij_pane_id: "pane-old".to_owned(),
            },
            &binding(
                UUID_G2_PANE_A,
                "win-1",
                "ws-1",
                "zj-1",
                "tab-1",
                "pane-new",
                (2_000, 2_200),
            ),
        )
        .expect("late resurrection");

    assert_eq!(
        store
            .sessions_for_pane("zj-1", "tab-1", "pane-grandchild")
            .expect("grandchild"),
        vec![
            UUID_G1_PANE_A.to_owned(),
            UUID_G2_PANE_A.to_owned(),
            UUID_G3_PANE_A.to_owned(),
        ]
    );
}

#[test]
fn stale_pane_id_reuse_binds_to_latest_active_occupant() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("session-map.db");
    let mut store = SessionMapStore::open(&db_path).expect("open store");

    // Dead historical occupant on pane-1.
    store
        .record_binding(&binding(
            UUID_G1_PANE_A,
            "win-1",
            "ws-1",
            "zj-1",
            "tab-1",
            "pane-1",
            (1_000, 1_100),
        ))
        .expect("dead occupant");

    // Different lineage on pane-2 that later reuses pane-1 as its resurrected target.
    store
        .record_binding(&binding(
            UUID_PANE_B,
            "win-1",
            "ws-1",
            "zj-1",
            "tab-1",
            "pane-2",
            (2_000, 2_100),
        ))
        .expect("pane-2 origin");
    store
        .record_resurrection(
            &PredecessorRef::Pane {
                zellij_session: "zj-1".to_owned(),
                zellij_tab_id: "tab-1".to_owned(),
                zellij_pane_id: "pane-2".to_owned(),
            },
            &binding(
                UUID_G2_PANE_A,
                "win-1",
                "ws-1",
                "zj-1",
                "tab-1",
                "pane-1",
                (3_000, 3_500),
            ),
        )
        .expect("resurrect pane-2 into reused pane-1");

    // A new binding on reused pane-1 must attach to the latest active occupant.
    store
        .record_binding(&binding(
            UUID_G3_PANE_A,
            "win-1",
            "ws-1",
            "zj-1",
            "tab-1",
            "pane-1",
            (4_000, 4_100),
        ))
        .expect("new binding on reused pane-1");

    // Resurrecting pane-1 into pane-3 must follow the active occupant, NOT the dead historical occupant.
    store
        .record_resurrection(
            &PredecessorRef::Pane {
                zellij_session: "zj-1".to_owned(),
                zellij_tab_id: "tab-1".to_owned(),
                zellij_pane_id: "pane-1".to_owned(),
            },
            &binding(
                UUID_OTHER_TAB,
                "win-1",
                "ws-1",
                "zj-1",
                "tab-1",
                "pane-3",
                (5_000, 5_100),
            ),
        )
        .expect("resurrect reused pane-1 into pane-3");

    assert_eq!(
        store
            .sessions_for_pane("zj-1", "tab-1", "pane-3")
            .expect("pane-3"),
        vec![
            UUID_PANE_B.to_owned(),
            UUID_G2_PANE_A.to_owned(),
            UUID_G3_PANE_A.to_owned(),
            UUID_OTHER_TAB.to_owned(),
        ]
    );
}

#[test]
fn rejects_self_resurrection_and_ancestor_cycles_and_allows_idempotent_replay() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("session-map.db");
    let mut store = SessionMapStore::open(&db_path).expect("open store");

    let u1 = binding(
        UUID_G1_PANE_A,
        "win-1",
        "ws-1",
        "zj-1",
        "tab-1",
        "pane-1",
        (1_000, 1_100),
    );
    let u2 = binding(
        UUID_G2_PANE_A,
        "win-1",
        "ws-1",
        "zj-2",
        "tab-1",
        "pane-2",
        (2_000, 2_100),
    );
    store.record_binding(&u1).expect("record u1");

    // Self-resurrection (pane): U1 -> U1 must fail.
    let self_pane = store.record_resurrection(
        &PredecessorRef::Pane {
            zellij_session: "zj-1".to_owned(),
            zellij_tab_id: "tab-1".to_owned(),
            zellij_pane_id: "pane-1".to_owned(),
        },
        &u1,
    );
    assert!(matches!(
        self_pane,
        Err(SessionMapError::ResurrectionCycle { .. })
    ));

    // Self-resurrection (session): U1 in zj-1 -> PredecessorRef::Session("zj-1") must fail.
    let self_session = store.record_resurrection(
        &PredecessorRef::Session {
            zellij_session: "zj-1".to_owned(),
        },
        &u1,
    );
    assert!(matches!(
        self_session,
        Err(SessionMapError::ResurrectionCycle { .. })
    ));

    // Valid pane resurrection U1 -> U2, plus idempotent replay.
    let pane_pred = PredecessorRef::Pane {
        zellij_session: "zj-1".to_owned(),
        zellij_tab_id: "tab-1".to_owned(),
        zellij_pane_id: "pane-1".to_owned(),
    };
    store
        .record_resurrection(&pane_pred, &u2)
        .expect("u1 -> u2");
    store
        .record_resurrection(&pane_pred, &u2)
        .expect("idempotent replay u1 -> u2");

    // Ancestor cycle (pane): U2 -> U1 must fail.
    let pane_cycle = store.record_resurrection(
        &PredecessorRef::Pane {
            zellij_session: "zj-2".to_owned(),
            zellij_tab_id: "tab-1".to_owned(),
            zellij_pane_id: "pane-2".to_owned(),
        },
        &u1,
    );
    assert!(matches!(
        pane_cycle,
        Err(SessionMapError::ResurrectionCycle { .. })
    ));

    // Session-level resurrection zj-1 -> zj-2, then cycle zj-2 -> zj-1 must fail.
    store
        .record_resurrection(
            &PredecessorRef::Session {
                zellij_session: "zj-1".to_owned(),
            },
            &u2,
        )
        .expect("zj-1 -> zj-2");

    let session_cycle = store.record_resurrection(
        &PredecessorRef::Session {
            zellij_session: "zj-2".to_owned(),
        },
        &binding(
            UUID_G3_PANE_A,
            "win-1",
            "ws-1",
            "zj-1",
            "tab-1",
            "pane-3",
            (3_000, 3_100),
        ),
    );
    assert!(matches!(
        session_cycle,
        Err(SessionMapError::ResurrectionCycle { .. })
    ));
}

#[test]
fn in_place_same_pane_resurrection_idempotent_replay_including_after_third_gen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("session-map.db");
    let mut store = SessionMapStore::open(&db_path).expect("open store");

    let pane_pred = PredecessorRef::Pane {
        zellij_session: "zj-1".to_owned(),
        zellij_tab_id: "tab-1".to_owned(),
        zellij_pane_id: "pane-1".to_owned(),
    };
    let u1 = binding(
        UUID_G1_PANE_A,
        "win-1",
        "ws-1",
        "zj-1",
        "tab-1",
        "pane-1",
        (1_000, 1_100),
    );
    let u2 = binding(
        UUID_G2_PANE_A,
        "win-1",
        "ws-1",
        "zj-1",
        "tab-1",
        "pane-1",
        (2_000, 2_100),
    );
    let u3 = binding(
        UUID_G3_PANE_A,
        "win-1",
        "ws-1",
        "zj-1",
        "tab-1",
        "pane-1",
        (3_000, 3_100),
    );

    store.record_binding(&u1).expect("record u1");
    store
        .record_resurrection(&pane_pred, &u2)
        .expect("in-place u1 -> u2");
    store
        .record_resurrection(&pane_pred, &u2)
        .expect("immediate idempotent replay u1 -> u2 on same pane");
    store
        .record_resurrection(&pane_pred, &u3)
        .expect("in-place u2 -> u3");
    store
        .record_resurrection(&pane_pred, &u2)
        .expect("idempotent replay of u2 after u3 on same pane");

    assert_eq!(
        store
            .sessions_for_pane("zj-1", "tab-1", "pane-1")
            .expect("pane-1 sessions"),
        vec![
            UUID_G1_PANE_A.to_owned(),
            UUID_G2_PANE_A.to_owned(),
            UUID_G3_PANE_A.to_owned(),
        ]
    );

    // Ancestor cycle U1 -> U2 -> U1 on the same pane must still be rejected.
    let same_pane_cycle = store.record_resurrection(&pane_pred, &u1);
    assert!(matches!(
        same_pane_cycle,
        Err(SessionMapError::ResurrectionCycle { .. })
    ));
}

#[test]
fn in_place_same_pane_spawn_before_resurrection_preserves_attached_child() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("session-map.db");
    let mut store = SessionMapStore::open(&db_path).expect("open store");

    let pane_pred = PredecessorRef::Pane {
        zellij_session: "zj-1".to_owned(),
        zellij_tab_id: "tab-1".to_owned(),
        zellij_pane_id: "pane-1".to_owned(),
    };
    let u1 = binding(
        UUID_G1_PANE_A,
        "win-1",
        "ws-1",
        "zj-1",
        "tab-1",
        "pane-1",
        (1_000, 1_100),
    );
    let u2 = binding(
        UUID_G2_PANE_A,
        "win-1",
        "ws-1",
        "zj-1",
        "tab-1",
        "pane-1",
        (2_000, 2_100),
    );
    let u3 = binding(
        UUID_G3_PANE_A,
        "win-1",
        "ws-1",
        "zj-1",
        "tab-1",
        "pane-child",
        (3_000, 3_100),
    );

    store.record_binding(&u1).expect("record u1");
    store
        .record_binding(&u2)
        .expect("record u2 before resurrection on same pane");
    store
        .record_resurrection(&pane_pred, &u3)
        .expect("attach child u3 to u2");
    store
        .record_resurrection(&pane_pred, &u2)
        .expect("late in-place resurrection of u2");

    let expected = vec![
        UUID_G1_PANE_A.to_owned(),
        UUID_G2_PANE_A.to_owned(),
        UUID_G3_PANE_A.to_owned(),
    ];
    assert_eq!(
        store
            .sessions_for_pane("zj-1", "tab-1", "pane-1")
            .expect("pane-1"),
        expected
    );
    assert_eq!(
        store
            .sessions_for_pane("zj-1", "tab-1", "pane-child")
            .expect("pane-child"),
        expected
    );
}

#[test]
fn in_place_same_session_resurrection_idempotent_replay_and_spawn_before_resurrection() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("session-map.db");
    let mut store = SessionMapStore::open(&db_path).expect("open store");

    let session_pred = PredecessorRef::Session {
        zellij_session: "zj-same".to_owned(),
    };
    let u1 = binding(
        UUID_G1_PANE_A,
        "win-1",
        "ws-1",
        "zj-same",
        "tab-1",
        "pane-1",
        (1_000, 1_100),
    );
    let u2 = binding(
        UUID_G2_PANE_A,
        "win-1",
        "ws-1",
        "zj-same",
        "tab-1",
        "pane-2",
        (2_000, 2_100),
    );
    let u3 = binding(
        UUID_G3_PANE_A,
        "win-1",
        "ws-1",
        "zj-same",
        "tab-2",
        "pane-3",
        (3_000, 3_100),
    );

    store.record_binding(&u1).expect("record u1");

    // True self-resurrection when u1 is the only binding in zj-same must still fail.
    let self_only = store.record_resurrection(&session_pred, &u1);
    assert!(matches!(
        self_only,
        Err(SessionMapError::ResurrectionCycle { .. })
    ));

    // In-place same-session resurrection and idempotent replay.
    store
        .record_resurrection(&session_pred, &u2)
        .expect("in-place session resurrection u2");
    store
        .record_resurrection(&session_pred, &u2)
        .expect("idempotent replay of in-place session resurrection u2");

    // Spawn-before-resurrection in the same session.
    store
        .record_binding(&u3)
        .expect("record u3 before session resurrection");
    store
        .record_resurrection(&session_pred, &u3)
        .expect("late in-place session resurrection u3");
    store
        .record_resurrection(&session_pred, &u3)
        .expect("idempotent replay of u3");

    assert_eq!(
        store
            .sessions_for_zellij_session("zj-same")
            .expect("zj-same sessions"),
        vec![
            UUID_G1_PANE_A.to_owned(),
            UUID_G2_PANE_A.to_owned(),
            UUID_G3_PANE_A.to_owned(),
        ]
    );

    // Cross-session resurrection where valid.atuin_session_id already exists in pred_session must still fail.
    let u1_moved = binding(
        UUID_G1_PANE_A,
        "win-2",
        "ws-2",
        "zj-other",
        "tab-1",
        "pane-1",
        (4_000, 4_100),
    );
    let cross_self = store.record_resurrection(&session_pred, &u1_moved);
    assert!(matches!(
        cross_self,
        Err(SessionMapError::ResurrectionCycle { .. })
    ));
}
