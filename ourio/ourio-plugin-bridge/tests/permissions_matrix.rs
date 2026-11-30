//! Integration tests for the exhaustive 17-permission Zellij security matrix,
//! host-authoritative permission enforcement, and native UI surfaces.

use ourio_plugin_bridge::{
    BridgeDecision, BridgeEnvelope, BridgeError, DialogAction, FilePickerScope,
    HostPermissionTable, NotificationUrgency, PROTOCOL_V1, PermissionSet, PermissionType,
    PipeFrame, PluginBridgeGate, ScopedSurfaceId, ThemeToken, UiRequest, WebMethod,
    WorkspaceActionKind,
};

fn make_frame(plugin_id: &str, request: UiRequest) -> PipeFrame {
    let envelope = BridgeEnvelope {
        protocol: PROTOCOL_V1.to_owned(),
        plugin_id: plugin_id.to_owned(),
        request_id: "req-matrix".to_owned(),
        payload: request,
    };
    PipeFrame {
        pipe_name: PROTOCOL_V1.to_owned(),
        payload: serde_json::to_vec(&envelope).expect("envelope serializes"),
    }
}

/// Returns a canonical `UiRequest` that strictly requires `permission`.
fn canonical_request_for(permission: PermissionType) -> UiRequest {
    match permission {
        PermissionType::ReadApplicationState => UiRequest::SetStatusWidget {
            widget_id: "status-1".to_owned(),
            text: "Ready".to_owned(),
            tooltip: Some("Active".to_owned()),
        },
        PermissionType::ChangeApplicationState => UiRequest::InvokeWorkspaceAction {
            action: WorkspaceActionKind::SwitchWorkspace {
                workspace_id: "ws-main".to_owned(),
            },
        },
        PermissionType::OpenFiles => UiRequest::OpenFilePicker {
            picker_id: "pick-ws".to_owned(),
            title: "Select workspace file".to_owned(),
            scope: FilePickerScope::Workspace,
            multiple: false,
        },
        PermissionType::RunCommands => UiRequest::InvokeWorkspaceAction {
            action: WorkspaceActionKind::RunCommand {
                command_id: "cmd-build".to_owned(),
            },
        },
        PermissionType::OpenTerminalsOrPlugins => UiRequest::OpenTerminalOrPlugin {
            target_id: "pane-shell".to_owned(),
            title: "Shell".to_owned(),
        },
        PermissionType::WriteToStdin => UiRequest::WritePaneStdin {
            pane_id: 7,
            data: "ls\n".to_owned(),
        },
        PermissionType::WebAccess => UiRequest::OpenWebRequest {
            url: "https://example.com/status".to_owned(),
            method: WebMethod::Get,
        },
        PermissionType::ReadCliPipes => UiRequest::SubscribePipeEvents {
            channel: "build-events".to_owned(),
        },
        PermissionType::MessageAndLaunchOtherPlugins => {
            UiRequest::DispatchPluginMessage {
                target_plugin_id: "plugin.target".to_owned(),
                channel: "sync".to_owned(),
                message: "ping".to_owned(),
            }
        }
        PermissionType::Reconfigure => UiRequest::RegisterThemeExtension {
            theme_id: "theme.midnight".to_owned(),
            name: "Midnight".to_owned(),
            tokens: vec![ThemeToken {
                key: "bg.primary".to_owned(),
                value: "#0b0f19".to_owned(),
            }],
        },
        PermissionType::FullHdAccess => UiRequest::OpenFilePicker {
            picker_id: "pick-full".to_owned(),
            title: "Select any file".to_owned(),
            scope: FilePickerScope::FullFilesystem,
            multiple: true,
        },
        PermissionType::StartWebServer => UiRequest::ExposeLocalWebPanel {
            panel_id: "web-preview".to_owned(),
            title: "Preview".to_owned(),
        },
        PermissionType::InterceptInput => UiRequest::RegisterInputInterceptor {
            interceptor_id: "vi-mode".to_owned(),
            label: "Vi Modal Layer".to_owned(),
        },
        PermissionType::ReadPaneContents => UiRequest::ReadPaneSnapshot {
            pane_id: 3,
            max_lines: 100,
        },
        PermissionType::RunActionsAsUser => UiRequest::InvokeWorkspaceAction {
            action: WorkspaceActionKind::RunUserAction {
                action_id: "user-deploy".to_owned(),
            },
        },
        PermissionType::WriteToClipboard => UiRequest::WriteClipboard {
            text: "copied text".to_owned(),
        },
        PermissionType::ReadSessionEnvironmentVariables => UiRequest::ReadSessionEnv {
            variable_names: vec!["TERM".to_owned()],
        },
    }
}

#[test]
fn models_all_17_upstream_zellij_permission_variants() {
    assert_eq!(PermissionType::ALL.len(), 17);
    let expected_names = [
        "ReadApplicationState",
        "ChangeApplicationState",
        "OpenFiles",
        "RunCommands",
        "OpenTerminalsOrPlugins",
        "WriteToStdin",
        "WebAccess",
        "ReadCliPipes",
        "MessageAndLaunchOtherPlugins",
        "Reconfigure",
        "FullHdAccess",
        "StartWebServer",
        "InterceptInput",
        "ReadPaneContents",
        "RunActionsAsUser",
        "WriteToClipboard",
        "ReadSessionEnvironmentVariables",
    ];
    let actual_names: Vec<&str> = PermissionType::ALL
        .iter()
        .map(PermissionType::as_str)
        .collect();
    assert_eq!(actual_names, expected_names);
}

#[test]
fn exhaustive_17_permission_negative_security_matrix() {
    let gate = PluginBridgeGate::new();

    for &required_perm in &PermissionType::ALL {
        let request = canonical_request_for(required_perm);
        let frame = make_frame("plugin.matrix", request);

        // Grant ALL 16 OTHER permissions, omitting only `required_perm`.
        let other_16 = PermissionSet::all().without(required_perm);
        assert_eq!(other_16.len(), 16);

        let err = gate.evaluate("plugin.matrix", &frame, other_16).expect_err(
            "missing required permission MUST fail closed even with other 16 granted",
        );
        match err {
            BridgeError::PermissionDenied {
                plugin_id, missing, ..
            } => {
                assert_eq!(plugin_id, "plugin.matrix");
                assert_eq!(
                    missing,
                    vec![required_perm],
                    "expected exact missing permission {required_perm:?}"
                );
            }
            other => {
                panic!("expected PermissionDenied for {required_perm:?}, got {other:?}")
            }
        }

        // Now verify granting all 17 succeeds.
        let decision = gate
            .evaluate("plugin.matrix", &frame, PermissionSet::all())
            .expect("all 17 permissions must authorize canonical request");
        assert!(matches!(decision, BridgeDecision::Dispatch(_)));
    }
}

#[test]
fn compound_permission_actions_require_every_permission() {
    let gate = PluginBridgeGate::new();

    // FullFilesystem file picker requires BOTH OpenFiles and FullHdAccess.
    let picker_frame = make_frame(
        "plugin.fs",
        UiRequest::OpenFilePicker {
            picker_id: "p-1".to_owned(),
            title: "Export".to_owned(),
            scope: FilePickerScope::FullFilesystem,
            multiple: false,
        },
    );
    let err = gate
        .evaluate("plugin.fs", &picker_frame, PermissionSet::empty())
        .expect_err("must fail with both missing");
    assert!(matches!(
        err,
        BridgeError::PermissionDenied { ref missing, .. }
            if missing == &[PermissionType::OpenFiles, PermissionType::FullHdAccess]
    ));

    // RunCommand requires BOTH ChangeApplicationState and RunCommands.
    let run_cmd_frame = make_frame(
        "plugin.cmd",
        UiRequest::InvokeWorkspaceAction {
            action: WorkspaceActionKind::RunCommand {
                command_id: "fmt".to_owned(),
            },
        },
    );
    let only_run = PermissionSet::from_iter([PermissionType::RunCommands]);
    let err = gate
        .evaluate("plugin.cmd", &run_cmd_frame, only_run)
        .expect_err("RunCommands without ChangeApplicationState must fail");
    assert!(matches!(
        err,
        BridgeError::PermissionDenied { ref missing, .. }
            if missing == &[PermissionType::ChangeApplicationState]
    ));

    // RunUserAction requires BOTH ChangeApplicationState and RunActionsAsUser.
    let run_user_frame = make_frame(
        "plugin.user",
        UiRequest::InvokeWorkspaceAction {
            action: WorkspaceActionKind::RunUserAction {
                action_id: "restart".to_owned(),
            },
        },
    );
    let only_change = PermissionSet::from_iter([PermissionType::ChangeApplicationState]);
    let err = gate
        .evaluate("plugin.user", &run_user_frame, only_change)
        .expect_err("ChangeApplicationState without RunActionsAsUser must fail");
    assert!(matches!(
        err,
        BridgeError::PermissionDenied { ref missing, .. }
            if missing == &[PermissionType::RunActionsAsUser]
    ));
}

#[test]
fn host_permission_table_fails_closed_for_unknown_plugins() {
    let gate = PluginBridgeGate::new();
    let mut table = HostPermissionTable::new();
    table.set_permissions(
        "plugin.known",
        PermissionSet::from_iter([PermissionType::ReadApplicationState]),
    );

    let known_frame = make_frame(
        "plugin.known",
        UiRequest::SendNotification {
            title: "Build".to_owned(),
            body: "Done".to_owned(),
            urgency: NotificationUrgency::Low,
        },
    );
    assert!(matches!(
        gate.evaluate_with_table("plugin.known", &known_frame, &table),
        Ok(BridgeDecision::Dispatch(_))
    ));

    let unknown_frame = make_frame(
        "plugin.unknown",
        UiRequest::SendNotification {
            title: "Build".to_owned(),
            body: "Done".to_owned(),
            urgency: NotificationUrgency::Low,
        },
    );
    let err = gate
        .evaluate_with_table("plugin.unknown", &unknown_frame, &table)
        .expect_err("unregistered plugin must fail closed");
    assert_eq!(
        err,
        BridgeError::UnknownPlugin {
            plugin_id: "plugin.unknown".to_owned()
        }
    );
}

#[test]
fn marks_elevated_surfaces_as_requiring_user_consent() {
    let gate = PluginBridgeGate::new();
    let all = PermissionSet::all();

    let consent_required = [
        UiRequest::ShowDialog {
            dialog_id: "dlg-elevated".to_owned(),
            title: "Confirm action".to_owned(),
            body: "Proceed?".to_owned(),
            actions: vec![DialogAction {
                action_id: "yes".to_owned(),
                label: "Yes".to_owned(),
            }],
            elevated: true,
        },
        UiRequest::ShowDialog {
            dialog_id: "dlg-non-elevated".to_owned(),
            title: "Spoofed non-elevated".to_owned(),
            body: "Proceed?".to_owned(),
            actions: vec![DialogAction {
                action_id: "yes".to_owned(),
                label: "Yes".to_owned(),
            }],
            elevated: false,
        },
        UiRequest::OpenFilePicker {
            picker_id: "fp-1".to_owned(),
            title: "Open".to_owned(),
            scope: FilePickerScope::Workspace,
            multiple: false,
        },
        UiRequest::ExposeLocalWebPanel {
            panel_id: "web-1".to_owned(),
            title: "Preview".to_owned(),
        },
        UiRequest::RegisterInputInterceptor {
            interceptor_id: "vi-1".to_owned(),
            label: "Vi Mode".to_owned(),
        },
        UiRequest::WriteClipboard {
            text: "copied".to_owned(),
        },
        UiRequest::SendNotification {
            title: "Urgent".to_owned(),
            body: "Check now".to_owned(),
            urgency: NotificationUrgency::Critical,
        },
    ];

    for req in consent_required {
        let frame = make_frame("plugin.ui", req);
        let BridgeDecision::Dispatch(auth) =
            gate.evaluate("plugin.ui", &frame, all).expect("allowed")
        else {
            panic!("expected dispatch");
        };
        assert!(
            auth.requires_user_consent,
            "expected requires_user_consent == true for {:?}",
            auth.request
        );
    }

    let no_consent_required = [
        UiRequest::SetStatusWidget {
            widget_id: "w-1".to_owned(),
            text: "Idle".to_owned(),
            tooltip: None,
        },
        UiRequest::SendNotification {
            title: "Info".to_owned(),
            body: "Done".to_owned(),
            urgency: NotificationUrgency::Normal,
        },
    ];

    for req in no_consent_required {
        let frame = make_frame("plugin.ui", req);
        let BridgeDecision::Dispatch(auth) =
            gate.evaluate("plugin.ui", &frame, all).expect("allowed")
        else {
            panic!("expected dispatch");
        };
        assert!(
            !auth.requires_user_consent,
            "expected requires_user_consent == false for {:?}",
            auth.request
        );
    }
}

#[test]
fn covers_all_owner_requested_native_ui_surfaces() {
    let gate = PluginBridgeGate::new();
    let read_state = PermissionSet::from_iter([PermissionType::ReadApplicationState]);

    let surfaces = [
        UiRequest::SetToolbarButton {
            button_id: "tb-1".to_owned(),
            label: "Run".to_owned(),
            tooltip: Some("Run tests".to_owned()),
            icon: Some("play".to_owned()),
        },
        UiRequest::RegisterSidebarPanel {
            panel_id: "sb-1".to_owned(),
            title: "Explorer".to_owned(),
            icon: Some("folder".to_owned()),
        },
        UiRequest::UpdateSidebarPanel {
            panel_id: "sb-1".to_owned(),
            title: Some("Explorer (2)".to_owned()),
            body: "item-a\nitem-b".to_owned(),
        },
        UiRequest::RegisterCommandPaletteEntry {
            entry_id: "cp-1".to_owned(),
            title: "Open Inspector".to_owned(),
            subtitle: Some("Plugin".to_owned()),
        },
    ];

    for req in surfaces {
        let frame = make_frame("plugin.surfaces", req);
        assert!(
            matches!(
                gate.evaluate("plugin.surfaces", &frame, read_state),
                Ok(BridgeDecision::Dispatch(_))
            ),
            "surface must authorize with ReadApplicationState"
        );
        assert!(
            matches!(
                gate.evaluate("plugin.surfaces", &frame, PermissionSet::empty()),
                Err(BridgeError::PermissionDenied { .. })
            ),
            "surface must fail closed without ReadApplicationState"
        );
    }
}

#[test]
fn scopes_surface_ids_by_plugin_id_to_prevent_cross_plugin_collisions() {
    let gate = PluginBridgeGate::new();
    let all = PermissionSet::all();

    let alpha_frame = make_frame(
        "plugin.alpha",
        UiRequest::RegisterSidebarPanel {
            panel_id: "panel-1".to_owned(),
            title: "Alpha".to_owned(),
            icon: None,
        },
    );
    let beta_frame = make_frame(
        "plugin.beta",
        UiRequest::RegisterSidebarPanel {
            panel_id: "panel-1".to_owned(),
            title: "Beta".to_owned(),
            icon: None,
        },
    );

    let BridgeDecision::Dispatch(alpha_auth) = gate
        .evaluate("plugin.alpha", &alpha_frame, all)
        .expect("alpha allowed")
    else {
        panic!("expected dispatch");
    };
    let BridgeDecision::Dispatch(beta_auth) = gate
        .evaluate("plugin.beta", &beta_frame, all)
        .expect("beta allowed")
    else {
        panic!("expected dispatch");
    };

    assert_eq!(
        alpha_auth.scoped_surface_id(),
        Some(ScopedSurfaceId::new("plugin.alpha", "panel-1"))
    );
    assert_eq!(
        beta_auth.scoped_surface_id(),
        Some(ScopedSurfaceId::new("plugin.beta", "panel-1"))
    );
    assert_ne!(
        alpha_auth.scoped_surface_id(),
        beta_auth.scoped_surface_id()
    );
    assert_ne!(
        alpha_auth
            .scoped_surface_id()
            .as_ref()
            .map(ScopedSurfaceId::as_scoped_key),
        beta_auth
            .scoped_surface_id()
            .as_ref()
            .map(ScopedSurfaceId::as_scoped_key)
    );

    let non_surface_frame = make_frame(
        "plugin.alpha",
        UiRequest::WriteClipboard {
            text: "hello".to_owned(),
        },
    );
    let BridgeDecision::Dispatch(non_surface_auth) = gate
        .evaluate("plugin.alpha", &non_surface_frame, all)
        .expect("clipboard allowed")
    else {
        panic!("expected dispatch");
    };
    assert_eq!(non_surface_auth.scoped_surface_id(), None);
}
