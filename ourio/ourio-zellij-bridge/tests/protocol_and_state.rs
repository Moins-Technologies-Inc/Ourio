//! Integration tests for `ourio.zellij.bridge.v1` protocol parsing, title
//! sanitization, and live `BridgeState` synchronization.

use ourio_zellij_bridge::{
    AttentionKind, BRIDGE_PIPE_NAME, BRIDGE_SCHEMA_V1, BridgeError, BridgeEvent,
    BridgeEventEnvelope, BridgeState, MAX_EVENT_PAYLOAD_BYTES, MAX_PANES_PER_TAB,
    MAX_TABS_PER_SESSION, MAX_TITLE_LEN, MAX_TRACKED_SESSIONS, PaneInfo, SessionLifecycleState,
    TabInfo, encode_pipe_command, parse_bridge_event, sanitize_title,
};
use serde_json::json;

#[test]
fn rejects_oversized_event_payload() {
    let payload = vec![b' '; MAX_EVENT_PAYLOAD_BYTES + 1];
    let err = parse_bridge_event(&payload).expect_err("oversized payload must fail");
    assert!(matches!(
        err,
        BridgeError::PayloadTooLarge { size, max }
            if size == MAX_EVENT_PAYLOAD_BYTES + 1 && max == MAX_EVENT_PAYLOAD_BYTES
    ));
}

#[test]
fn rejects_unknown_schema_version() {
    let raw = serde_json::to_vec(&json!({
        "schema": "ourio.zellij.bridge.v99",
        "session": "work-1",
        "seq": 1,
        "event": {
            "type": "session_lifecycle",
            "state": "started"
        }
    }))
    .expect("serialize");
    let err = parse_bridge_event(&raw).expect_err("unknown schema must fail");
    assert!(matches!(
        err,
        BridgeError::InvalidSchema { expected, found }
            if expected == BRIDGE_SCHEMA_V1 && found == "ourio.zellij.bridge.v99"
    ));
}

#[test]
fn sanitizes_ansi_c1_and_bidi_from_titles() {
    let hostile =
        "\x1b[31mRed\x1b[0m \x1b]0;evil-osc\x07\u{009b}2J\u{202e}gnp.exe\u{202c} \x00tab\nname";
    let clean = sanitize_title(hostile);
    assert!(!clean.contains('\x1b'));
    assert!(!clean.contains('\x07'));
    assert!(!clean.contains('\x00'));
    assert!(!clean.contains('\u{009b}'));
    assert!(!clean.contains('\u{202e}'));
    assert!(!clean.contains('\u{202c}'));
    assert!(!clean.contains('\n'));
    assert!(clean.contains("Red"));
    assert!(clean.contains("tab"));
    assert!(clean.contains("name"));
    assert!(clean.len() <= MAX_TITLE_LEN);
}

#[test]
fn truncates_overlong_titles_on_char_boundary() {
    let long = "é".repeat(MAX_TITLE_LEN);
    let clean = sanitize_title(&long);
    assert!(clean.len() <= MAX_TITLE_LEN);
    assert!(clean.is_char_boundary(clean.len()));
}

#[test]
fn synchronizes_tabs_panes_focus_titles_attention_and_lifecycle() {
    let mut state = BridgeState::new();

    let tab_event = serde_json::to_vec(&json!({
        "schema": BRIDGE_SCHEMA_V1,
        "session": "dev-main",
        "seq": 1,
        "event": {
            "type": "tab_update",
            "tabs": [
                { "id": 1, "position": 0, "name": "\x1b[32meditor\x1b[0m", "active": true, "attention": false },
                { "id": 2, "position": 1, "name": "logs", "active": false, "attention": true }
            ]
        }
    }))
    .expect("serialize");
    state.apply_raw_event(&tab_event).expect("apply tab_update");

    let pane_event = serde_json::to_vec(&json!({
        "schema": BRIDGE_SCHEMA_V1,
        "session": "dev-main",
        "seq": 2,
        "event": {
            "type": "pane_update",
            "tab_id": 1,
            "panes": [
                { "id": "terminal_1", "title": "vim \u{202e}spoof", "is_plugin": false, "is_focused": true, "is_floating": false, "exited": false },
                { "id": "terminal_2", "title": "cargo", "is_plugin": false, "is_focused": false, "is_floating": false, "exited": false }
            ]
        }
    }))
    .expect("serialize");
    state
        .apply_raw_event(&pane_event)
        .expect("apply pane_update");

    let focus_event = serde_json::to_vec(&json!({
        "schema": BRIDGE_SCHEMA_V1,
        "session": "dev-main",
        "seq": 3,
        "event": {
            "type": "focus_changed",
            "tab_id": 1,
            "pane_id": "terminal_2"
        }
    }))
    .expect("serialize");
    state
        .apply_raw_event(&focus_event)
        .expect("apply focus_changed");

    let title_event = serde_json::to_vec(&json!({
        "schema": BRIDGE_SCHEMA_V1,
        "session": "dev-main",
        "seq": 4,
        "event": {
            "type": "title_changed",
            "tab_id": 1,
            "pane_id": "terminal_2",
            "title": "\x1b[1mcargo test\x1b[0m"
        }
    }))
    .expect("serialize");
    state
        .apply_raw_event(&title_event)
        .expect("apply title_changed");

    let attention_event = serde_json::to_vec(&json!({
        "schema": BRIDGE_SCHEMA_V1,
        "session": "dev-main",
        "seq": 5,
        "event": {
            "type": "attention",
            "tab_id": 1,
            "pane_id": "terminal_2",
            "kind": "bell",
            "active": true
        }
    }))
    .expect("serialize");
    state
        .apply_raw_event(&attention_event)
        .expect("apply attention");

    let snap = state.session("dev-main").expect("session exists");
    assert_eq!(snap.last_seq, 5);
    assert_eq!(snap.active_tab_id, Some(1));
    assert_eq!(snap.focused_pane_id.as_deref(), Some("terminal_2"));
    let tab1 = snap.tabs.get(&1).expect("tab 1");
    assert_eq!(tab1.title, "editor");
    assert!(tab1.attention);
    assert_eq!(tab1.attention_kind, Some(AttentionKind::Bell));
    let pane1 = tab1.panes.get("terminal_1").expect("pane 1");
    assert!(!pane1.title.contains('\u{202e}'));
    assert!(!pane1.is_focused);
    let pane2 = tab1.panes.get("terminal_2").expect("pane 2");
    assert_eq!(pane2.title, "cargo test");
    assert!(pane2.is_focused);
    assert!(pane2.attention);
    assert_eq!(state.total_attention_count(), 2);

    let exit_event = serde_json::to_vec(&json!({
        "schema": BRIDGE_SCHEMA_V1,
        "session": "dev-main",
        "seq": 6,
        "event": {
            "type": "session_lifecycle",
            "state": "exited"
        }
    }))
    .expect("serialize");
    let snap = state.apply_raw_event(&exit_event).expect("apply lifecycle");
    assert_eq!(snap.lifecycle, SessionLifecycleState::Exited);
}

#[test]
fn encodes_pipe_command_consistent_with_theme_sync_envelope() {
    assert_eq!(BRIDGE_PIPE_NAME, "ourio-bridge");
    let encoded = encode_pipe_command("set_theme", json!({ "theme": "moinstech-dark" }))
        .expect("encode pipe command");
    let parsed: serde_json::Value = serde_json::from_str(&encoded).expect("valid json");
    assert_eq!(parsed["schema"], BRIDGE_SCHEMA_V1);
    assert_eq!(parsed["op"], "set_theme");
    assert_eq!(parsed["args"]["theme"], "moinstech-dark");
}

#[test]
fn rejects_invalid_pane_id_in_event() {
    let raw = serde_json::to_vec(&json!({
        "schema": BRIDGE_SCHEMA_V1,
        "session": "dev-main",
        "seq": 1,
        "event": {
            "type": "focus_changed",
            "tab_id": 1,
            "pane_id": "--evil"
        }
    }))
    .expect("serialize");
    let err = parse_bridge_event(&raw).expect_err("invalid pane id must fail");
    assert!(matches!(err, BridgeError::InvalidPaneId { .. }));
    let _ = std::any::type_name::<BridgeEvent>();
}

#[test]
fn sanitizes_interrupted_csi_nf_escapes_and_invisible_unicode() {
    assert_eq!(sanitize_title("\x1b[\x1b]0;evil\x07ok"), "ok");
    assert_eq!(sanitize_title("\x1b(0ok"), "ok");
    assert_eq!(
        sanitize_title("a\u{2028}b\u{2029}c\u{200b}d\u{2060}e\u{feff}f\u{e0041}g"),
        "abcdefg"
    );
    for bad in [
        "line\u{2028}sep",
        "para\u{2029}sep",
        "zwsp\u{200b}x",
        "wj\u{2060}x",
        "bom\u{feff}x",
        "tag\u{e0041}x",
    ] {
        assert!(
            ourio_zellij_bridge::validate_tab_name(bad).is_err(),
            "expected validate_tab_name to reject {bad:?}"
        );
    }
}

#[test]
fn sanitizes_and_caps_protocol_error_details() {
    let hostile_schema = format!("\x1b[31m{}\x1b[0m", "s".repeat(200));
    let raw = serde_json::to_vec(&json!({
        "schema": hostile_schema,
        "session": "work-1",
        "seq": 1,
        "event": { "type": "session_lifecycle", "state": "started" }
    }))
    .expect("serialize");
    let err = parse_bridge_event(&raw).expect_err("hostile schema must fail");
    match err {
        BridgeError::InvalidSchema { found, .. } => {
            assert!(!found.contains('\x1b'));
            assert!(found.len() <= 128, "found len {} > 128", found.len());
        }
        other => panic!("expected InvalidSchema, got {other:?}"),
    }

    let bad_json = format!("{{\"schema\":\"\x1b[31m{}\"", "x".repeat(300));
    let err = parse_bridge_event(bad_json.as_bytes()).expect_err("bad json must fail");
    match err {
        BridgeError::ProtocolParse { message } => {
            assert!(!message.contains('\x1b'));
            assert!(message.len() <= 128, "message len {} > 128", message.len());
        }
        other => panic!("expected ProtocolParse, got {other:?}"),
    }
}

#[test]
fn state_recomputes_focus_ignores_stale_seq_and_preserves_active_session() {
    let mut state = BridgeState::new();

    let start_a = serde_json::to_vec(&json!({
        "schema": BRIDGE_SCHEMA_V1,
        "session": "alpha",
        "seq": 1,
        "event": { "type": "session_lifecycle", "state": "started" }
    }))
    .expect("serialize");
    state.apply_raw_event(&start_a).expect("start alpha");
    assert_eq!(
        state.active_session().map(|s| s.name.as_str()),
        Some("alpha")
    );

    // Background TabUpdate for beta must not hijack active_session from alpha.
    let bg_beta = serde_json::to_vec(&json!({
        "schema": BRIDGE_SCHEMA_V1,
        "session": "beta",
        "seq": 1,
        "event": {
            "type": "tab_update",
            "tabs": [{ "id": 1, "position": 0, "name": "bg", "active": true, "attention": false }]
        }
    }))
    .expect("serialize");
    state.apply_raw_event(&bg_beta).expect("bg beta");
    assert_eq!(
        state.active_session().map(|s| s.name.as_str()),
        Some("alpha"),
        "background TabUpdate must not hijack active_session"
    );

    // TabUpdate + PaneUpdate with focused pane, then PaneUpdate with no focused pane -> None.
    let tabs_a = serde_json::to_vec(&json!({
        "schema": BRIDGE_SCHEMA_V1,
        "session": "alpha",
        "seq": 2,
        "event": {
            "type": "tab_update",
            "tabs": [
                { "id": 1, "position": 0, "name": "t1", "active": true, "attention": false },
                { "id": 2, "position": 1, "name": "t2", "active": false, "attention": false }
            ]
        }
    }))
    .expect("serialize");
    state.apply_raw_event(&tabs_a).expect("tabs alpha");

    let panes_focused = serde_json::to_vec(&json!({
        "schema": BRIDGE_SCHEMA_V1,
        "session": "alpha",
        "seq": 3,
        "event": {
            "type": "pane_update",
            "tab_id": 1,
            "panes": [
                { "id": "terminal_1", "title": "sh", "is_focused": true }
            ]
        }
    }))
    .expect("serialize");
    let snap = state
        .apply_raw_event(&panes_focused)
        .expect("panes focused");
    assert_eq!(snap.focused_pane_id.as_deref(), Some("terminal_1"));

    // Switching active tab via TabUpdate to tab 2 (which has no focused pane) clears focused_pane_id.
    let switch_tab = serde_json::to_vec(&json!({
        "schema": BRIDGE_SCHEMA_V1,
        "session": "alpha",
        "seq": 4,
        "event": {
            "type": "tab_update",
            "tabs": [
                { "id": 1, "position": 0, "name": "t1", "active": false, "attention": false },
                { "id": 2, "position": 1, "name": "t2", "active": true, "attention": false }
            ]
        }
    }))
    .expect("serialize");
    let snap = state.apply_raw_event(&switch_tab).expect("switch tab");
    assert_eq!(snap.active_tab_id, Some(2));
    assert_eq!(snap.focused_pane_id, None);

    // Stale seq <= 4 must be ignored.
    let stale = serde_json::to_vec(&json!({
        "schema": BRIDGE_SCHEMA_V1,
        "session": "alpha",
        "seq": 3,
        "event": {
            "type": "tab_update",
            "tabs": [
                { "id": 1, "position": 0, "name": "stale", "active": true, "attention": false }
            ]
        }
    }))
    .expect("serialize");
    let snap = state.apply_raw_event(&stale).expect("stale ignored");
    assert_eq!(snap.last_seq, 4);
    assert_eq!(snap.active_tab_id, Some(2));

    // PaneUpdate clearing focus on active tab sets focused_pane_id to None.
    let panes_tab2 = serde_json::to_vec(&json!({
        "schema": BRIDGE_SCHEMA_V1,
        "session": "alpha",
        "seq": 5,
        "event": {
            "type": "pane_update",
            "tab_id": 2,
            "panes": [{ "id": "terminal_9", "title": "hx", "is_focused": true }]
        }
    }))
    .expect("serialize");
    assert_eq!(
        state
            .apply_raw_event(&panes_tab2)
            .expect("panes tab2")
            .focused_pane_id
            .as_deref(),
        Some("terminal_9")
    );
    let panes_unfocused = serde_json::to_vec(&json!({
        "schema": BRIDGE_SCHEMA_V1,
        "session": "alpha",
        "seq": 6,
        "event": {
            "type": "pane_update",
            "tab_id": 2,
            "panes": [{ "id": "terminal_9", "title": "hx", "is_focused": false }]
        }
    }))
    .expect("serialize");
    assert_eq!(
        state
            .apply_raw_event(&panes_unfocused)
            .expect("panes unfocused")
            .focused_pane_id,
        None
    );

    // Exited on active session reselects non-exited session beta, then clears to None when beta exits.
    let exit_a = serde_json::to_vec(&json!({
        "schema": BRIDGE_SCHEMA_V1,
        "session": "alpha",
        "seq": 7,
        "event": { "type": "session_lifecycle", "state": "exited" }
    }))
    .expect("serialize");
    state.apply_raw_event(&exit_a).expect("exit alpha");
    assert_eq!(
        state.active_session().map(|s| s.name.as_str()),
        Some("beta")
    );

    let exit_b = serde_json::to_vec(&json!({
        "schema": BRIDGE_SCHEMA_V1,
        "session": "beta",
        "seq": 2,
        "event": { "type": "session_lifecycle", "state": "exited" }
    }))
    .expect("serialize");
    state.apply_raw_event(&exit_b).expect("exit beta");
    assert_eq!(state.active_session(), None);
}

#[test]
fn apply_event_enforces_validation_and_sanitization_on_direct_envelopes() {
    let mut state = BridgeState::new();

    let bad_session = BridgeEventEnvelope {
        schema: BRIDGE_SCHEMA_V1.to_owned(),
        session: "--evil".to_owned(),
        seq: 1,
        event: BridgeEvent::SessionLifecycle {
            state: SessionLifecycleState::Started,
        },
    };
    assert!(matches!(
        state.apply_event(bad_session),
        Err(BridgeError::InvalidSessionName { .. })
    ));

    let bad_pane = BridgeEventEnvelope {
        schema: BRIDGE_SCHEMA_V1.to_owned(),
        session: "work-1".to_owned(),
        seq: 1,
        event: BridgeEvent::FocusChanged {
            tab_id: 1,
            pane_id: Some("--evil".to_owned()),
        },
    };
    assert!(matches!(
        state.apply_event(bad_pane),
        Err(BridgeError::InvalidPaneId { .. })
    ));

    let unsanitized_tab = BridgeEventEnvelope {
        schema: BRIDGE_SCHEMA_V1.to_owned(),
        session: "work-1".to_owned(),
        seq: 1,
        event: BridgeEvent::TabUpdate {
            tabs: vec![TabInfo {
                id: 1,
                position: 0,
                name: "\x1b[31mred\x1b[0m\u{202e}".to_owned(),
                active: true,
                attention: false,
            }],
        },
    };
    let snap = state
        .apply_event(unsanitized_tab)
        .expect("direct tab_update sanitized");
    assert_eq!(snap.tabs.get(&1).expect("tab 1").title, "red");

    let unsanitized_pane = BridgeEventEnvelope {
        schema: BRIDGE_SCHEMA_V1.to_owned(),
        session: "work-1".to_owned(),
        seq: 2,
        event: BridgeEvent::PaneUpdate {
            tab_id: 1,
            panes: vec![PaneInfo {
                id: "terminal_1".to_owned(),
                title: "\x1b(0shell\u{200b}".to_owned(),
                is_plugin: false,
                is_focused: true,
                is_floating: false,
                exited: false,
            }],
        },
    };
    let snap = state
        .apply_event(unsanitized_pane)
        .expect("direct pane_update sanitized");
    assert_eq!(
        snap.tabs
            .get(&1)
            .expect("tab 1")
            .panes
            .get("terminal_1")
            .expect("pane 1")
            .title,
        "shell"
    );
}

#[test]
fn state_enforces_bounded_session_tab_and_pane_caps() {
    let mut state = BridgeState::new();
    for i in 0..MAX_TRACKED_SESSIONS {
        let env = BridgeEventEnvelope {
            schema: BRIDGE_SCHEMA_V1.to_owned(),
            session: format!("sess-{i}"),
            seq: 1,
            event: BridgeEvent::SessionLifecycle {
                state: SessionLifecycleState::Started,
            },
        };
        state.apply_event(env).expect("within session cap");
    }
    let overflow_session = BridgeEventEnvelope {
        schema: BRIDGE_SCHEMA_V1.to_owned(),
        session: "sess-overflow".to_owned(),
        seq: 1,
        event: BridgeEvent::SessionLifecycle {
            state: SessionLifecycleState::Started,
        },
    };
    assert!(matches!(
        state.apply_event(overflow_session),
        Err(BridgeError::CapacityExceeded {
            resource: "sessions",
            max
        }) if max == MAX_TRACKED_SESSIONS
    ));

    let too_many_tabs = BridgeEventEnvelope {
        schema: BRIDGE_SCHEMA_V1.to_owned(),
        session: "sess-0".to_owned(),
        seq: 2,
        event: BridgeEvent::TabUpdate {
            tabs: (0..=MAX_TABS_PER_SESSION)
                .map(|i| TabInfo {
                    id: u32::try_from(i).expect("u32"),
                    position: i,
                    name: format!("t{i}"),
                    active: i == 0,
                    attention: false,
                })
                .collect(),
        },
    };
    assert!(matches!(
        state.apply_event(too_many_tabs),
        Err(BridgeError::CapacityExceeded {
            resource: "tabs",
            max
        }) if max == MAX_TABS_PER_SESSION
    ));

    let too_many_panes = BridgeEventEnvelope {
        schema: BRIDGE_SCHEMA_V1.to_owned(),
        session: "sess-0".to_owned(),
        seq: 3,
        event: BridgeEvent::PaneUpdate {
            tab_id: 1,
            panes: (0..=MAX_PANES_PER_TAB)
                .map(|i| PaneInfo {
                    id: format!("terminal_{i}"),
                    title: format!("p{i}"),
                    is_plugin: false,
                    is_focused: i == 0,
                    is_floating: false,
                    exited: false,
                })
                .collect(),
        },
    };
    assert!(matches!(
        state.apply_event(too_many_panes),
        Err(BridgeError::CapacityExceeded {
            resource: "panes",
            max
        }) if max == MAX_PANES_PER_TAB
    ));
}
