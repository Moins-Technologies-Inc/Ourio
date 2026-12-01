//! Regression tests for round-1 review findings F2, F3, F4, and F6:
//! atomic dispatch rollback, direct-caller registry defense-in-depth,
//! host surface lifecycle / teardown events, and quota/error hardening.

use std::time::Duration;

use ourio_plugin_bridge::{
    AuthorizedRequest, BridgeEnvelope, BridgeError, DialogAction, FilePickerScope,
    MAX_COLLECTION_ITEMS, MAX_ENVELOPE_BYTES, MenuItem, NotificationUrgency, PROTOCOL_V1,
    PermissionSet, PermissionType, PipeFrame, ProtocolVersion, ScopedSurfaceId,
    UiRequest, WorkspaceActionKind,
};
use ourio_plugin_ui::{
    InvocationContext, IsolationPolicy, PluginUiDispatcher, PluginUiRegistry, SinkError,
    SurfaceQuotas, UiSurfaceError, UiSurfaceEvent, UiSurfaceSink,
};

const PLUGIN_ID: &str = "plugin.hardening.test";

fn all_ui_permissions() -> PermissionSet {
    PermissionSet::from_iter([
        PermissionType::ReadApplicationState,
        PermissionType::ChangeApplicationState,
        PermissionType::OpenFiles,
        PermissionType::RunCommands,
        PermissionType::Reconfigure,
    ])
}

fn make_frame(plugin_id: &str, request_id: &str, payload: UiRequest) -> PipeFrame {
    let envelope = BridgeEnvelope {
        protocol: PROTOCOL_V1.to_owned(),
        plugin_id: plugin_id.to_owned(),
        request_id: request_id.to_owned(),
        payload,
    };
    PipeFrame {
        pipe_name: PROTOCOL_V1.to_owned(),
        payload: serde_json::to_vec(&envelope).expect("envelope serializes"),
    }
}

#[derive(Default)]
struct ControllableSink {
    mode: SinkMode,
    events: Vec<UiSurfaceEvent>,
}

#[derive(Default, Clone)]
enum SinkMode {
    #[default]
    Ok,
    Timeout(Duration),
    Fail(String),
}

impl UiSurfaceSink for ControllableSink {
    fn on_surface_event(&mut self, event: UiSurfaceEvent) -> Result<(), SinkError> {
        match &self.mode {
            SinkMode::Ok => {
                self.events.push(event);
                Ok(())
            }
            SinkMode::Timeout(elapsed) => Err(SinkError::Timeout { elapsed: *elapsed }),
            SinkMode::Fail(reason) => Err(SinkError::HandlerFailed {
                reason: reason.clone(),
            }),
        }
    }
}

#[test]
fn f2_sink_timeout_and_failure_leave_registry_and_quotas_unchanged_and_allow_retry() {
    let quotas = SurfaceQuotas {
        max_items_per_surface: 1,
        max_payload_bytes: 4096,
        max_plugin_bytes: 4096,
    };
    let policy = IsolationPolicy {
        dispatch_timeout: Duration::from_millis(50),
        max_consecutive_failures: 5,
        quarantine_evicts_surfaces: true,
    };
    let mut dispatcher = PluginUiDispatcher::new(quotas, policy);
    dispatcher.register_plugin(PLUGIN_ID, all_ui_permissions());

    let notif = make_frame(
        PLUGIN_ID,
        "req-n1",
        UiRequest::SendNotification {
            title: "Build finished".to_owned(),
            body: "All green".to_owned(),
            urgency: NotificationUrgency::Normal,
        },
    );

    // 1. Timeout must NOT mutate registry or consume quota
    let mut sink = ControllableSink {
        mode: SinkMode::Timeout(Duration::from_millis(120)),
        events: Vec::new(),
    };
    let err = dispatcher
        .dispatch_frame(PLUGIN_ID, &notif, InvocationContext::Background, &mut sink)
        .expect_err("timeout returns DispatchTimedOut");
    assert!(matches!(err, UiSurfaceError::DispatchTimedOut { .. }));
    assert_eq!(dispatcher.registry().counts().total(), 0);
    assert_eq!(dispatcher.registry().plugin_byte_usage(PLUGIN_ID), 0);

    // 2. HandlerFailed must NOT mutate registry or consume quota
    sink.mode = SinkMode::Fail("\u{001B}[31mboom\u{001B}[0m\nsecret".to_owned());
    let err = dispatcher
        .dispatch_frame(PLUGIN_ID, &notif, InvocationContext::Background, &mut sink)
        .expect_err("handler failure returns SinkFailed");
    match err {
        UiSurfaceError::SinkFailed { reason, .. } => {
            assert_eq!(reason, "boomsecret");
        }
        other => panic!("expected SinkFailed, got {other:?}"),
    }
    assert_eq!(dispatcher.registry().counts().total(), 0);
    assert_eq!(dispatcher.registry().plugin_byte_usage(PLUGIN_ID), 0);

    // 3. Retry at max_items_per_surface = 1 succeeds cleanly
    sink.mode = SinkMode::Ok;
    dispatcher
        .dispatch_frame(PLUGIN_ID, &notif, InvocationContext::Background, &mut sink)
        .expect("retry after sink failure must succeed");
    assert_eq!(dispatcher.registry().counts().notifications, 1);
    assert!(dispatcher.registry().plugin_byte_usage(PLUGIN_ID) > 0);
}

#[test]
fn f3_direct_registry_rejects_invisible_text_invalid_ids_and_enforces_consent() {
    let mut registry = PluginUiRegistry::new(SurfaceQuotas::default());

    // Invisible / zero-width-only text must be rejected
    for invisible in [
        "\u{200C}\u{200D}",
        "\u{034F}",
        "\u{2800}",
        "\u{3164}",
        "\u{FFA0}",
        "\u{FE0F}",
        "  \t\u{200B} ",
    ] {
        let req = AuthorizedRequest {
            plugin_id: PLUGIN_ID.to_owned(),
            request_id: "req-inv".to_owned(),
            protocol: ProtocolVersion::V1,
            request: UiRequest::SetStatusWidget {
                widget_id: "w1".to_owned(),
                text: invisible.to_owned(),
                tooltip: None,
            },
            required_permissions: &[PermissionType::ReadApplicationState],
            requires_user_consent: false,
        };
        let err = registry
            .apply_authorized(&req, InvocationContext::Background)
            .expect_err("invisible-only text must be rejected");
        assert!(matches!(
            err,
            UiSurfaceError::EmptySanitizedText { field: "text" }
        ));
    }

    // Invalid identifiers (slash, NUL, control) must be rejected on direct apply_authorized
    let bad_plugin = AuthorizedRequest {
        plugin_id: "evil/plugin".to_owned(),
        request_id: "req-1".to_owned(),
        protocol: ProtocolVersion::V1,
        request: UiRequest::SetStatusWidget {
            widget_id: "w1".to_owned(),
            text: "ok".to_owned(),
            tooltip: None,
        },
        required_permissions: &[PermissionType::ReadApplicationState],
        requires_user_consent: false,
    };
    assert!(matches!(
        registry.apply_authorized(&bad_plugin, InvocationContext::Background),
        Err(UiSurfaceError::Bridge(BridgeError::InvalidIdentifier {
            field: "plugin_id"
        }))
    ));

    let bad_icon = AuthorizedRequest {
        plugin_id: PLUGIN_ID.to_owned(),
        request_id: "req-2".to_owned(),
        protocol: ProtocolVersion::V1,
        request: UiRequest::SetToolbarButton {
            button_id: "b1".to_owned(),
            label: "Run".to_owned(),
            tooltip: None,
            icon: Some("bad/icon\0".to_owned()),
        },
        required_permissions: &[PermissionType::ReadApplicationState],
        requires_user_consent: false,
    };
    assert!(matches!(
        registry.apply_authorized(&bad_icon, InvocationContext::Background),
        Err(UiSurfaceError::Bridge(BridgeError::InvalidIdentifier {
            field: "icon"
        }))
    ));

    // Empty dialog actions rejected
    let empty_actions = AuthorizedRequest {
        plugin_id: PLUGIN_ID.to_owned(),
        request_id: "req-3".to_owned(),
        protocol: ProtocolVersion::V1,
        request: UiRequest::ShowDialog {
            dialog_id: "d1".to_owned(),
            title: "Confirm".to_owned(),
            body: "Proceed?".to_owned(),
            actions: Vec::new(),
            elevated: false,
        },
        required_permissions: &[PermissionType::ReadApplicationState],
        requires_user_consent: false,
    };
    assert!(matches!(
        registry.apply_authorized(&empty_actions, InvocationContext::Interactive),
        Err(UiSurfaceError::Bridge(BridgeError::EmptyField {
            field: "actions"
        }))
    ));

    // Oversized menu collection rejected (> MAX_COLLECTION_ITEMS)
    let too_many_items: Vec<MenuItem> = (0..=MAX_COLLECTION_ITEMS)
        .map(|i| MenuItem {
            item_id: format!("item-{i}"),
            label: format!("Item {i}"),
            shortcut: None,
        })
        .collect();
    let big_menu = AuthorizedRequest {
        plugin_id: PLUGIN_ID.to_owned(),
        request_id: "req-4".to_owned(),
        protocol: ProtocolVersion::V1,
        request: UiRequest::ShowMenu {
            menu_id: "m1".to_owned(),
            title: "Menu".to_owned(),
            items: too_many_items,
        },
        required_permissions: &[PermissionType::ReadApplicationState],
        requires_user_consent: false,
    };
    assert!(matches!(
        registry.apply_authorized(&big_menu, InvocationContext::Interactive),
        Err(UiSurfaceError::Bridge(BridgeError::CollectionTooLarge {
            field: "items",
            ..
        }))
    ));

    // Duplicate menu item_id rejected
    let dup_menu = AuthorizedRequest {
        plugin_id: PLUGIN_ID.to_owned(),
        request_id: "req-5".to_owned(),
        protocol: ProtocolVersion::V1,
        request: UiRequest::ShowMenu {
            menu_id: "m2".to_owned(),
            title: "Menu".to_owned(),
            items: vec![
                MenuItem {
                    item_id: "same".to_owned(),
                    label: "First".to_owned(),
                    shortcut: None,
                },
                MenuItem {
                    item_id: "same".to_owned(),
                    label: "Second".to_owned(),
                    shortcut: None,
                },
            ],
        },
        required_permissions: &[PermissionType::ReadApplicationState],
        requires_user_consent: false,
    };
    assert!(matches!(
        registry.apply_authorized(&dup_menu, InvocationContext::Interactive),
        Err(UiSurfaceError::Bridge(BridgeError::DuplicateIdentifier {
            field: "item_id"
        }))
    ));

    // Dialog and Critical notification ALWAYS enforce requires_user_consent = true
    let dialog_req = AuthorizedRequest {
        plugin_id: PLUGIN_ID.to_owned(),
        request_id: "req-6".to_owned(),
        protocol: ProtocolVersion::V1,
        request: UiRequest::ShowDialog {
            dialog_id: "d-consent".to_owned(),
            title: "Confirm".to_owned(),
            body: "Proceed?".to_owned(),
            actions: vec![DialogAction {
                action_id: "ok".to_owned(),
                label: "OK".to_owned(),
            }],
            elevated: false,
        },
        required_permissions: &[PermissionType::ReadApplicationState],
        requires_user_consent: false,
    };
    registry
        .apply_authorized(&dialog_req, InvocationContext::Background)
        .expect("valid dialog succeeds");
    let stored_dialog = registry
        .dialog(&ScopedSurfaceId::new(PLUGIN_ID, "d-consent"))
        .expect("dialog stored");
    assert!(stored_dialog.requires_user_consent);

    let crit_notif = AuthorizedRequest {
        plugin_id: PLUGIN_ID.to_owned(),
        request_id: "req-7".to_owned(),
        protocol: ProtocolVersion::V1,
        request: UiRequest::SendNotification {
            title: "Critical Alert".to_owned(),
            body: "Disk full".to_owned(),
            urgency: NotificationUrgency::Critical,
        },
        required_permissions: &[PermissionType::ReadApplicationState],
        requires_user_consent: false,
    };
    registry
        .apply_authorized(&crit_notif, InvocationContext::Background)
        .expect("critical notification succeeds");
    let stored_notif = registry
        .notifications_for(PLUGIN_ID)
        .first()
        .expect("notification stored");
    assert!(stored_notif.requires_user_consent);
}

#[test]
fn f6_payload_quota_clamped_and_id_bytes_accounted() {
    let huge_quotas = SurfaceQuotas {
        max_items_per_surface: 4,
        max_payload_bytes: MAX_ENVELOPE_BYTES * 10,
        max_plugin_bytes: 1024,
    };
    let registry = PluginUiRegistry::new(huge_quotas);
    assert_eq!(registry.quotas().max_payload_bytes, MAX_ENVELOPE_BYTES);

    let mut reg = PluginUiRegistry::new(SurfaceQuotas::default());
    let req = AuthorizedRequest {
        plugin_id: PLUGIN_ID.to_owned(),
        request_id: "req-bytes".to_owned(),
        protocol: ProtocolVersion::V1,
        request: UiRequest::SetStatusWidget {
            widget_id: "wid-12345".to_owned(),
            text: "OK".to_owned(),
            tooltip: None,
        },
        required_permissions: &[PermissionType::ReadApplicationState],
        requires_user_consent: false,
    };
    reg.apply_authorized(&req, InvocationContext::Background)
        .expect("widget succeeds");
    let usage = reg.plugin_byte_usage(PLUGIN_ID);
    assert!(
        usage >= PLUGIN_ID.len() + "wid-12345".len() + "OK".len(),
        "expected ID bytes accounted in usage={usage}"
    );

    // release_quarantine must ignore unknown plugins rather than inserting health entries
    let mut dispatcher = PluginUiDispatcher::new(huge_quotas, IsolationPolicy::default());
    assert_eq!(
        dispatcher.registry().quotas().max_payload_bytes,
        MAX_ENVELOPE_BYTES
    );
    assert!(!dispatcher.release_quarantine("plugin.never.registered"));
    dispatcher.register_plugin(PLUGIN_ID, all_ui_permissions());
    assert!(dispatcher.release_quarantine(PLUGIN_ID));
}

#[test]
fn f4_host_lifecycle_consume_and_dismiss_refunds_bytes_and_quotas() {
    let quotas = SurfaceQuotas {
        max_items_per_surface: 1,
        max_payload_bytes: 4096,
        max_plugin_bytes: 4096,
    };
    let mut dispatcher = PluginUiDispatcher::new(quotas, IsolationPolicy::default());
    dispatcher.register_plugin(PLUGIN_ID, all_ui_permissions());
    let mut sink = ControllableSink::default();

    // 1. Notifications: pop_notification refunds quota + bytes so plugin can send again
    let n1 = make_frame(
        PLUGIN_ID,
        "req-n1",
        UiRequest::SendNotification {
            title: "First".to_owned(),
            body: "Body 1".to_owned(),
            urgency: NotificationUrgency::Normal,
        },
    );
    dispatcher
        .dispatch_frame(PLUGIN_ID, &n1, InvocationContext::Background, &mut sink)
        .expect("first notification");
    assert_eq!(dispatcher.registry().counts().notifications, 1);
    let popped = dispatcher
        .pop_notification(PLUGIN_ID)
        .expect("pop returns oldest notification");
    assert_eq!(popped.request_id, "req-n1");
    assert_eq!(dispatcher.registry().counts().notifications, 0);
    assert_eq!(dispatcher.registry().plugin_byte_usage(PLUGIN_ID), 0);

    let n2 = make_frame(
        PLUGIN_ID,
        "req-n2",
        UiRequest::SendNotification {
            title: "Second".to_owned(),
            body: "Body 2".to_owned(),
            urgency: NotificationUrgency::Normal,
        },
    );
    dispatcher
        .dispatch_frame(PLUGIN_ID, &n2, InvocationContext::Background, &mut sink)
        .expect("second notification succeeds after pop");
    let dismissed = dispatcher
        .dismiss_notification(PLUGIN_ID, "req-n2")
        .expect("dismiss by request_id");
    assert_eq!(dismissed.title, "Second");
    assert_eq!(dispatcher.registry().plugin_byte_usage(PLUGIN_ID), 0);

    // 2. Workspace actions: take_workspace_action + dismiss_workspace_action
    let a1 = make_frame(
        PLUGIN_ID,
        "req-a1",
        UiRequest::InvokeWorkspaceAction {
            action: WorkspaceActionKind::SwitchWorkspace {
                workspace_id: "ws-main".to_owned(),
            },
        },
    );
    dispatcher
        .dispatch_frame(PLUGIN_ID, &a1, InvocationContext::Background, &mut sink)
        .expect("workspace action");
    let taken = dispatcher
        .take_workspace_action(PLUGIN_ID)
        .expect("take workspace action");
    assert_eq!(taken.request_id, "req-a1");
    assert_eq!(dispatcher.registry().plugin_byte_usage(PLUGIN_ID), 0);

    // 3. Dialog, Menu, FilePicker dismiss refund bytes & slots
    let dialog_frame = make_frame(
        PLUGIN_ID,
        "req-d1",
        UiRequest::ShowDialog {
            dialog_id: "dlg-1".to_owned(),
            title: "Confirm".to_owned(),
            body: "Continue?".to_owned(),
            actions: vec![DialogAction {
                action_id: "ok".to_owned(),
                label: "OK".to_owned(),
            }],
            elevated: false,
        },
    );
    dispatcher
        .dispatch_frame(
            PLUGIN_ID,
            &dialog_frame,
            InvocationContext::Interactive,
            &mut sink,
        )
        .expect("dialog");
    assert!(
        dispatcher
            .dismiss_dialog(&ScopedSurfaceId::new(PLUGIN_ID, "dlg-1"))
            .is_some()
    );
    assert_eq!(dispatcher.registry().counts().dialogs, 0);
    assert_eq!(dispatcher.registry().plugin_byte_usage(PLUGIN_ID), 0);

    let menu_frame = make_frame(
        PLUGIN_ID,
        "req-m1",
        UiRequest::ShowMenu {
            menu_id: "menu-1".to_owned(),
            title: "Actions".to_owned(),
            items: vec![MenuItem {
                item_id: "run".to_owned(),
                label: "Run".to_owned(),
                shortcut: None,
            }],
        },
    );
    dispatcher
        .dispatch_frame(
            PLUGIN_ID,
            &menu_frame,
            InvocationContext::Interactive,
            &mut sink,
        )
        .expect("menu");
    assert!(
        dispatcher
            .dismiss_menu(&ScopedSurfaceId::new(PLUGIN_ID, "menu-1"))
            .is_some()
    );
    assert_eq!(dispatcher.registry().counts().menus, 0);
    assert_eq!(dispatcher.registry().plugin_byte_usage(PLUGIN_ID), 0);

    let picker_frame = make_frame(
        PLUGIN_ID,
        "req-p1",
        UiRequest::OpenFilePicker {
            picker_id: "pick-1".to_owned(),
            title: "Pick file".to_owned(),
            scope: FilePickerScope::Workspace,
            multiple: false,
        },
    );
    dispatcher
        .dispatch_frame(
            PLUGIN_ID,
            &picker_frame,
            InvocationContext::Interactive,
            &mut sink,
        )
        .expect("file picker");
    assert!(
        dispatcher
            .dismiss_file_picker(&ScopedSurfaceId::new(PLUGIN_ID, "pick-1"))
            .is_some()
    );
    assert_eq!(dispatcher.registry().counts().file_pickers, 0);
    assert_eq!(dispatcher.registry().plugin_byte_usage(PLUGIN_ID), 0);
}

fn near_max_show_menu_frame_without_shortcut(title: &str) -> PipeFrame {
    // 64 items omitting `"shortcut"` with 4-byte UTF-8 labels push compact JSON
    // within a few hundred bytes of MAX_ENVELOPE_BYTES so adding `,"shortcut":null`
    // (16 bytes * 64 = 1024 bytes) would exceed MAX_ENVELOPE_BYTES.
    let pad_unit = "😀"; // 1 Unicode scalar value, 4 UTF-8 bytes
    let label_pad = pad_unit.repeat(245);
    let items: Vec<serde_json::Value> = (0..MAX_COLLECTION_ITEMS)
        .map(|i| {
            serde_json::json!({
                "item_id": format!("item-{i:02}"),
                "label": format!("{i:02}-{label_pad}"),
            })
        })
        .collect();
    let payload_json = serde_json::json!({
        "protocol": PROTOCOL_V1,
        "plugin_id": PLUGIN_ID,
        "request_id": "req-b1-menu",
        "payload": {
            "kind": "show_menu",
            "menu_id": "menu-b1",
            "title": title,
            "items": items,
        }
    });
    let payload = serde_json::to_vec(&payload_json).expect("menu json serializes");
    assert!(
        payload.len() <= MAX_ENVELOPE_BYTES,
        "fixture payload {} must fit within MAX_ENVELOPE_BYTES ({MAX_ENVELOPE_BYTES})",
        payload.len()
    );
    assert!(
        payload.len() + MAX_COLLECTION_ITEMS * ",\"shortcut\":null".len()
            > MAX_ENVELOPE_BYTES,
        "fixture payload {} must overflow MAX_ENVELOPE_BYTES if null shortcuts are emitted",
        payload.len()
    );
    PipeFrame {
        pipe_name: PROTOCOL_V1.to_owned(),
        payload,
    }
}

#[test]
fn b1_near_max_show_menu_omitting_shortcut_strips_osc_and_csi_from_title() {
    let mut dispatcher =
        PluginUiDispatcher::new(SurfaceQuotas::default(), IsolationPolicy::default());
    dispatcher.register_plugin(PLUGIN_ID, all_ui_permissions());
    let mut sink = ControllableSink::default();

    let frame = near_max_show_menu_frame_without_shortcut(
        "\u{001B}]0;evil-title\u{0007}\u{001B}[31mMenu\u{001B}[0m",
    );
    dispatcher
        .dispatch_frame(PLUGIN_ID, &frame, InvocationContext::Interactive, &mut sink)
        .expect("near-max ShowMenu omitting shortcut must succeed after ANSI stripping");

    let menu = dispatcher
        .registry()
        .menu(&ScopedSurfaceId::new(PLUGIN_ID, "menu-b1"))
        .expect("menu stored");
    assert_eq!(menu.title, "Menu");
}

#[test]
fn b1_near_max_show_menu_omitting_shortcut_rejects_ansi_only_title() {
    let mut dispatcher =
        PluginUiDispatcher::new(SurfaceQuotas::default(), IsolationPolicy::default());
    dispatcher.register_plugin(PLUGIN_ID, all_ui_permissions());
    let mut sink = ControllableSink::default();

    let frame = near_max_show_menu_frame_without_shortcut("\u{001B}[0m");
    let err = dispatcher
        .dispatch_frame(PLUGIN_ID, &frame, InvocationContext::Interactive, &mut sink)
        .expect_err("ANSI-only title must be rejected as empty");
    assert!(
        matches!(
            err,
            UiSurfaceError::Bridge(BridgeError::EmptyField { field: "title" })
        ),
        "expected BridgeError::EmptyField(title), got {err:?}"
    );
}
