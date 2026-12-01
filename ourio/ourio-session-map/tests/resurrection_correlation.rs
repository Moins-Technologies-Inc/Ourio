//! Integration tests for Zellij kill/resurrect multi-generation correlation
//! and hierarchical workspace/window/session/tab/pane history queries.

use ourio_session_map::{
    BindingInput, PredecessorRef, SessionMapError, SessionMapStore, resolve_db_path,
};
use std::ffi::OsStr;
use std::path::PathBuf;

const UUID_G1_PANE_A: &str = "0190a1b2-0001-7000-8000-000000000001";
const UUID_G2_PANE_A: &str = "0190a1b2-0002-7000-8000-000000000002";
const UUID_G3_PANE_A: &str = "0190a1b2-0003-7000-8000-000000000003";
const UUID_PANE_B: &str = "0190a1b2-0004-7000-8000-000000000004";
const UUID_OTHER_TAB: &str = "0190a1b2-0005-7000-8000-000000000005";
const UUID_OTHER_WS: &str = "0190a1b2-0006-7000-8000-000000000006";
const UUID_OTHER_WIN: &str = "0190a1b2-0007-7000-8000-000000000007";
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
fn multi_generation_pane_resurrection_preserves_full_lineage_and_hierarchy() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("ourio").join("session-map.db");
    let mut store = SessionMapStore::open(&db_path).expect("open store");

    // Generation 1: initial pane A, sibling pane B in tab-1, another pane in tab-2,
    // another workspace ws-2 in win-1, and another window win-2.
    store
        .record_binding(&binding(
            UUID_G1_PANE_A,
            "win-1",
            "ws-1",
            "zj-main",
            "tab-1",
            "pane-a",
            (1_000, 1_100),
        ))
        .expect("record gen1");
    store
        .record_binding(&binding(
            UUID_PANE_B,
            "win-1",
            "ws-1",
            "zj-main",
            "tab-1",
            "pane-b",
            (1_200, 1_300),
        ))
        .expect("record pane b");
    store
        .record_binding(&binding(
            UUID_OTHER_TAB,
            "win-1",
            "ws-1",
            "zj-main",
            "tab-2",
            "pane-c",
            (1_400, 1_500),
        ))
        .expect("record other tab");
    store
        .record_binding(&binding(
            UUID_OTHER_WS,
            "win-1",
            "ws-2",
            "zj-ws2",
            "tab-1",
            "pane-1",
            (1_600, 1_700),
        ))
        .expect("record other ws");
    store
        .record_binding(&binding(
            UUID_OTHER_WIN,
            "win-2",
            "ws-9",
            "zj-win2",
            "tab-1",
            "pane-1",
            (1_800, 1_900),
        ))
        .expect("record other win");

    // Zellij kill #1 -> resurrect pane-a into pane-a-r2 in same session/tab.
    store
        .record_resurrection(
            &PredecessorRef::Pane {
                zellij_session: "zj-main".to_owned(),
                zellij_tab_id: "tab-1".to_owned(),
                zellij_pane_id: "pane-a".to_owned(),
            },
            &binding(
                UUID_G2_PANE_A,
                "win-1",
                "ws-1",
                "zj-main",
                "tab-1",
                "pane-a-r2",
                (2_000, 2_100),
            ),
        )
        .expect("resurrect gen2");

    // Zellij kill #2 -> resurrect pane-a-r2 into a new session name and pane ID.
    store
        .record_resurrection(
            &PredecessorRef::Pane {
                zellij_session: "zj-main".to_owned(),
                zellij_tab_id: "tab-1".to_owned(),
                zellij_pane_id: "pane-a-r2".to_owned(),
            },
            &binding(
                UUID_G3_PANE_A,
                "win-1",
                "ws-1",
                "zj-main-reborn",
                "tab-1",
                "pane-a-r3",
                (3_000, 3_100),
            ),
        )
        .expect("resurrect gen3");

    // Pane query on the gen-3 pane returns all 3 generations in deterministic order.
    let pane_a_sessions = store
        .sessions_for_pane("zj-main-reborn", "tab-1", "pane-a-r3")
        .expect("sessions_for_pane");
    assert_eq!(
        pane_a_sessions,
        vec![
            UUID_G1_PANE_A.to_owned(),
            UUID_G2_PANE_A.to_owned(),
            UUID_G3_PANE_A.to_owned(),
        ]
    );

    // Sibling pane B does NOT see pane A's sessions.
    let pane_b_sessions = store
        .sessions_for_pane("zj-main", "tab-1", "pane-b")
        .expect("sessions_for_pane b");
    assert_eq!(pane_b_sessions, vec![UUID_PANE_B.to_owned()]);

    // Tab query on (zj-main, tab-1) includes pane A's full lineage + pane B.
    let tab1_sessions = store
        .sessions_for_tab("zj-main", "tab-1")
        .expect("sessions_for_tab");
    assert_eq!(
        tab1_sessions,
        vec![
            UUID_G1_PANE_A.to_owned(),
            UUID_PANE_B.to_owned(),
            UUID_G2_PANE_A.to_owned(),
            UUID_G3_PANE_A.to_owned(),
        ]
    );

    // Zellij session query on zj-main includes tab-1 (with gen3) + tab-2.
    let zj_sessions = store
        .sessions_for_zellij_session("zj-main")
        .expect("sessions_for_zellij_session");
    assert_eq!(
        zj_sessions,
        vec![
            UUID_G1_PANE_A.to_owned(),
            UUID_PANE_B.to_owned(),
            UUID_OTHER_TAB.to_owned(),
            UUID_G2_PANE_A.to_owned(),
            UUID_G3_PANE_A.to_owned(),
        ]
    );

    // Workspace query on ws-1 excludes ws-2 and win-2.
    let ws1_sessions = store
        .sessions_for_workspace("ws-1")
        .expect("sessions_for_workspace");
    assert_eq!(ws1_sessions, zj_sessions);

    // Window query on win-1 includes ws-1 + ws-2, excludes win-2.
    let win1_sessions = store
        .sessions_for_window("win-1")
        .expect("sessions_for_window");
    assert_eq!(
        win1_sessions,
        vec![
            UUID_G1_PANE_A.to_owned(),
            UUID_PANE_B.to_owned(),
            UUID_OTHER_TAB.to_owned(),
            UUID_OTHER_WS.to_owned(),
            UUID_G2_PANE_A.to_owned(),
            UUID_G3_PANE_A.to_owned(),
        ]
    );
}

#[test]
fn session_level_resurrection_unifies_predecessor_session_lineage() {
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
            (1_000, 1_050),
        ))
        .expect("record old");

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
                (2_000, 2_050),
            ),
        )
        .expect("resurrect session");

    let sessions = store
        .sessions_for_zellij_session("zj-new")
        .expect("sessions_for_zellij_session");
    assert_eq!(
        sessions,
        vec![UUID_G1_PANE_A.to_owned(), UUID_SIMPLE_HEX.to_owned()]
    );
}

#[test]
fn upsert_and_prune_older_than_work_deterministically() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("session-map.db");
    let mut store = SessionMapStore::open(&db_path).expect("open store");

    store
        .record_binding(&binding(
            UUID_G1_PANE_A,
            "win-1",
            "ws-1",
            "zj-1",
            "tab-1",
            "pane-1",
            (1_000, 1_500),
        ))
        .expect("insert 1");
    // Upsert same UUID with later timestamp.
    store
        .record_binding(&binding(
            UUID_G1_PANE_A,
            "win-1",
            "ws-1",
            "zj-1",
            "tab-1",
            "pane-1",
            (1_000, 2_500),
        ))
        .expect("upsert 1");
    store
        .record_binding(&binding(
            UUID_PANE_B,
            "win-1",
            "ws-1",
            "zj-1",
            "tab-1",
            "pane-2",
            (1_000, 1_200),
        ))
        .expect("insert 2");

    let pruned = store.prune_older_than(2_000).expect("prune");
    assert_eq!(pruned, 1);

    let remaining = store
        .sessions_for_window("win-1")
        .expect("sessions_for_window");
    assert_eq!(remaining, vec![UUID_G1_PANE_A.to_owned()]);
}

#[test]
fn rejects_invalid_uuid_empty_ids_control_chars_and_missing_predecessor() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("session-map.db");
    let mut store = SessionMapStore::open(&db_path).expect("open store");

    let bad_uuid = binding(
        "not-a-uuid",
        "win-1",
        "ws-1",
        "zj-1",
        "tab-1",
        "pane-1",
        (1_000, 1_000),
    );
    assert!(matches!(
        store.record_binding(&bad_uuid),
        Err(SessionMapError::InvalidUuid { .. })
    ));

    let empty_pane = binding(
        UUID_G1_PANE_A,
        "win-1",
        "ws-1",
        "zj-1",
        "tab-1",
        "   ",
        (1_000, 1_000),
    );
    assert!(matches!(
        store.record_binding(&empty_pane),
        Err(SessionMapError::InvalidIdentifier { .. })
    ));

    let ctrl_tab = binding(
        UUID_G1_PANE_A,
        "win-1",
        "ws-1",
        "zj-1",
        "tab\n1",
        "pane-1",
        (1_000, 1_000),
    );
    assert!(matches!(
        store.record_binding(&ctrl_tab),
        Err(SessionMapError::InvalidIdentifier { .. })
    ));

    let inverted_ts = binding(
        UUID_G1_PANE_A,
        "win-1",
        "ws-1",
        "zj-1",
        "tab-1",
        "pane-1",
        (2_000, 1_000),
    );
    assert!(matches!(
        store.record_binding(&inverted_ts),
        Err(SessionMapError::InvalidTimestamp { .. })
    ));

    let missing_pred = store.record_resurrection(
        &PredecessorRef::Pane {
            zellij_session: "missing".to_owned(),
            zellij_tab_id: "tab-1".to_owned(),
            zellij_pane_id: "pane-1".to_owned(),
        },
        &binding(
            UUID_G2_PANE_A,
            "win-1",
            "ws-1",
            "zj-1",
            "tab-1",
            "pane-2",
            (2_000, 2_000),
        ),
    );
    assert!(matches!(
        missing_pred,
        Err(SessionMapError::PredecessorNotFound)
    ));
}

#[test]
fn resolve_db_path_uses_xdg_state_home_or_home_fallback() {
    let from_xdg = resolve_db_path(
        Some(OsStr::new("/srv/state")),
        Some(OsStr::new("/srv/user")),
    )
    .expect("xdg path");
    assert_eq!(from_xdg, PathBuf::from("/srv/state/ourio/session-map.db"));

    let from_home =
        resolve_db_path(None, Some(OsStr::new("/srv/user"))).expect("home fallback path");
    assert_eq!(
        from_home,
        PathBuf::from("/srv/user/.local/state/ourio/session-map.db")
    );

    let relative_xdg = resolve_db_path(Some(OsStr::new("relative/state")), None);
    assert!(matches!(
        relative_xdg,
        Err(SessionMapError::UnsafePath { .. })
    ));
}
