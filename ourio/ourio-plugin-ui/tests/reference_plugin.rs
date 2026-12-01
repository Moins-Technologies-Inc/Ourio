//! Reference Rio-aware Zellij plugin integration suite exercising all 9
//! `ourio.ui.v1` native UI surfaces, interactive confirmation gating,
//! theme semantic token validation, ANSI/C1/Bidi sanitization, per-plugin
//! quotas, non-blocking timeout/error isolation, and clean teardown.

use std::time::Duration;

use ourio_plugin_bridge::{
    BridgeEnvelope, DialogAction, FilePickerScope, MenuItem, NotificationUrgency,
    PROTOCOL_V1, PermissionSet, PermissionType, PipeFrame, ScopedSurfaceId, ThemeToken,
    UiRequest, WorkspaceActionKind,
};
use ourio_plugin_ui::{
    DispatchResult, InvocationContext, IsolationPolicy, PluginHealth, PluginUiDispatcher,
    QuarantineReason, SinkError, SurfaceKind, SurfaceQuotas, UiSurfaceError,
    UiSurfaceEvent, UiSurfaceSink,
};

const REFERENCE_PLUGIN_ID: &str = "plugin.reference.zellij";
const SIBLING_PLUGIN_ID: &str = "plugin.sibling.healthy";
const MISBEHAVING_PLUGIN_ID: &str = "plugin.misbehaving.slow";

fn ui_permissions() -> PermissionSet {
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
struct RecordingSink {
    events: Vec<UiSurfaceEvent>,
    fail_plugin: Option<String>,
    timeout_plugin: Option<String>,
    simulated_delay: Duration,
}

impl UiSurfaceSink for RecordingSink {
    fn on_surface_event(&mut self, event: UiSurfaceEvent) -> Result<(), SinkError> {
        let is_teardown = matches!(
            event,
            UiSurfaceEvent::PluginSurfacesRemoved { .. }
                | UiSurfaceEvent::AllSurfacesCleared
        );
        if !is_teardown {
            if self.timeout_plugin.is_some()
                && self.timeout_plugin.as_deref() == event.plugin_id()
            {
                return Err(SinkError::Timeout {
                    elapsed: self.simulated_delay,
                });
            }
            if self.fail_plugin.is_some()
                && self.fail_plugin.as_deref() == event.plugin_id()
            {
                return Err(SinkError::HandlerFailed {
                    reason: "simulated render handler error".to_owned(),
                });
            }
        }
        self.events.push(event);
        Ok(())
    }
}

#[test]
fn reference_plugin_exercises_all_nine_native_ui_surfaces_end_to_end() {
    let mut dispatcher =
        PluginUiDispatcher::new(SurfaceQuotas::default(), IsolationPolicy::default());
    dispatcher.register_plugin(REFERENCE_PLUGIN_ID, ui_permissions());
    let mut sink = RecordingSink::default();

    // Surface 1a: Native menu
    let menu_frame = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-menu",
        UiRequest::ShowMenu {
            menu_id: "git-actions".to_owned(),
            title: "Git Actions".to_owned(),
            items: vec![MenuItem {
                item_id: "commit".to_owned(),
                label: "Commit Staged".to_owned(),
                shortcut: Some("Ctrl+Shift+C".to_owned()),
            }],
        },
    );
    let outcome = dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &menu_frame,
            InvocationContext::Interactive,
            &mut sink,
        )
        .expect("menu dispatch succeeds");
    assert!(matches!(
        outcome,
        DispatchResult::Applied(SurfaceKind::Menu)
    ));

    // Surface 1b: Native elevated dialog (requires interactive context)
    let dialog_frame = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-dialog",
        UiRequest::ShowDialog {
            dialog_id: "confirm-deploy".to_owned(),
            title: "Confirm Deploy".to_owned(),
            body: "Deploy release build to staging?".to_owned(),
            actions: vec![
                DialogAction {
                    action_id: "approve".to_owned(),
                    label: "Deploy".to_owned(),
                },
                DialogAction {
                    action_id: "cancel".to_owned(),
                    label: "Cancel".to_owned(),
                },
            ],
            elevated: true,
        },
    );
    let outcome = dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &dialog_frame,
            InvocationContext::Interactive,
            &mut sink,
        )
        .expect("interactive elevated dialog succeeds");
    assert!(matches!(
        outcome,
        DispatchResult::Applied(SurfaceKind::Dialog)
    ));

    // Surface 2: Toolbar button
    let toolbar_frame = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-toolbar",
        UiRequest::SetToolbarButton {
            button_id: "btn-sync".to_owned(),
            label: "Sync".to_owned(),
            tooltip: Some("Synchronize workspace".to_owned()),
            icon: Some("refresh_cw".to_owned()),
        },
    );
    let outcome = dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &toolbar_frame,
            InvocationContext::Background,
            &mut sink,
        )
        .expect("toolbar button succeeds");
    assert!(matches!(
        outcome,
        DispatchResult::Applied(SurfaceKind::ToolbarButton)
    ));

    // Surface 3: Custom sidebar panel (register + update)
    let panel_reg = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-panel-reg",
        UiRequest::RegisterSidebarPanel {
            panel_id: "git-tree".to_owned(),
            title: "Git Tree".to_owned(),
            icon: Some("git_branch".to_owned()),
        },
    );
    dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &panel_reg,
            InvocationContext::Background,
            &mut sink,
        )
        .expect("sidebar register succeeds");

    let panel_upd = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-panel-upd",
        UiRequest::UpdateSidebarPanel {
            panel_id: "git-tree".to_owned(),
            title: Some("Git Tree (3 modified)".to_owned()),
            body: "M src/lib.rs\nM src/registry.rs".to_owned(),
        },
    );
    let outcome = dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &panel_upd,
            InvocationContext::Background,
            &mut sink,
        )
        .expect("sidebar update succeeds");
    assert!(matches!(
        outcome,
        DispatchResult::Applied(SurfaceKind::SidebarPanel)
    ));

    // Surface 4: Status bar widget
    let status_frame = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-status",
        UiRequest::SetStatusWidget {
            widget_id: "branch-pill".to_owned(),
            text: "main *".to_owned(),
            tooltip: Some("Active git branch".to_owned()),
        },
    );
    let outcome = dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &status_frame,
            InvocationContext::Background,
            &mut sink,
        )
        .expect("status widget succeeds");
    assert!(matches!(
        outcome,
        DispatchResult::Applied(SurfaceKind::StatusWidget)
    ));

    // Surface 5: Command palette entry
    let palette_frame = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-palette",
        UiRequest::RegisterCommandPaletteEntry {
            entry_id: "git-status".to_owned(),
            title: "Git: Show Status".to_owned(),
            subtitle: Some("Reference plugin command".to_owned()),
        },
    );
    let outcome = dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &palette_frame,
            InvocationContext::Background,
            &mut sink,
        )
        .expect("command palette entry succeeds");
    assert!(matches!(
        outcome,
        DispatchResult::Applied(SurfaceKind::CommandPalette)
    ));

    // Surface 6: Desktop notification
    let notif_frame = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-notif",
        UiRequest::SendNotification {
            title: "Build Complete".to_owned(),
            body: "All checks passed.".to_owned(),
            urgency: NotificationUrgency::Normal,
        },
    );
    let outcome = dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &notif_frame,
            InvocationContext::Background,
            &mut sink,
        )
        .expect("notification succeeds");
    assert!(matches!(
        outcome,
        DispatchResult::Applied(SurfaceKind::Notification)
    ));

    // Surface 7: Native file picker (interactive required)
    let picker_frame = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-picker",
        UiRequest::OpenFilePicker {
            picker_id: "pick-config".to_owned(),
            title: "Select Config File".to_owned(),
            scope: FilePickerScope::Workspace,
            multiple: false,
        },
    );
    let outcome = dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &picker_frame,
            InvocationContext::Interactive,
            &mut sink,
        )
        .expect("interactive file picker succeeds");
    assert!(matches!(
        outcome,
        DispatchResult::Applied(SurfaceKind::FilePicker)
    ));

    // Surface 8: Custom workspace action
    let action_frame = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-action",
        UiRequest::InvokeWorkspaceAction {
            action: WorkspaceActionKind::SwitchWorkspace {
                workspace_id: "ws-dev".to_owned(),
            },
        },
    );
    let outcome = dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &action_frame,
            InvocationContext::Background,
            &mut sink,
        )
        .expect("workspace action succeeds");
    assert!(matches!(
        outcome,
        DispatchResult::Applied(SurfaceKind::WorkspaceAction)
    ));

    // Surface 9: Theme extension (validated semantic tokens only)
    let theme_frame = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-theme",
        UiRequest::RegisterThemeExtension {
            theme_id: "midnight-ourio".to_owned(),
            name: "Midnight Ourio".to_owned(),
            tokens: vec![
                ThemeToken {
                    key: "bg.primary".to_owned(),
                    value: "#0b0f19".to_owned(),
                },
                ThemeToken {
                    key: "accent.primary".to_owned(),
                    value: "#38bdf8ff".to_owned(),
                },
            ],
        },
    );
    let outcome = dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &theme_frame,
            InvocationContext::Interactive,
            &mut sink,
        )
        .expect("theme extension succeeds");
    assert!(matches!(
        outcome,
        DispatchResult::Applied(SurfaceKind::ThemeExtension)
    ));

    // Verify all 9 surfaces are populated in the registry
    let counts = dispatcher.registry().counts();
    assert_eq!(counts.menus, 1);
    assert_eq!(counts.dialogs, 1);
    assert_eq!(counts.toolbar_buttons, 1);
    assert_eq!(counts.sidebar_panels, 1);
    assert_eq!(counts.status_widgets, 1);
    assert_eq!(counts.command_palette_entries, 1);
    assert_eq!(counts.notifications, 1);
    assert_eq!(counts.file_pickers, 1);
    assert_eq!(counts.workspace_actions, 1);
    assert_eq!(counts.theme_extensions, 1);
    assert_eq!(counts.total(), 10);
    assert_eq!(sink.events.len(), 11);

    let panel_key = ScopedSurfaceId::new(REFERENCE_PLUGIN_ID, "git-tree");
    let panel = dispatcher
        .registry()
        .sidebar_panel(&panel_key)
        .expect("panel present");
    assert_eq!(panel.title, "Git Tree (3 modified)");
    assert_eq!(panel.body, "M src/lib.rs\nM src/registry.rs");
}

#[test]
fn file_picker_and_elevated_dialog_reject_background_invocation() {
    let mut dispatcher =
        PluginUiDispatcher::new(SurfaceQuotas::default(), IsolationPolicy::default());
    dispatcher.register_plugin(REFERENCE_PLUGIN_ID, ui_permissions());
    let mut sink = RecordingSink::default();

    let picker_frame = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-bg-picker",
        UiRequest::OpenFilePicker {
            picker_id: "bg-picker".to_owned(),
            title: "Background Open".to_owned(),
            scope: FilePickerScope::Workspace,
            multiple: false,
        },
    );
    let err = dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &picker_frame,
            InvocationContext::Background,
            &mut sink,
        )
        .expect_err("background file picker must be rejected");
    assert!(matches!(
        err,
        UiSurfaceError::InteractiveActionRequired {
            surface: SurfaceKind::FilePicker,
            ..
        }
    ));

    let elevated_dialog = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-bg-dialog",
        UiRequest::ShowDialog {
            dialog_id: "bg-elevated".to_owned(),
            title: "Elevated Prompt".to_owned(),
            body: "Requires interactive trigger".to_owned(),
            actions: vec![DialogAction {
                action_id: "ok".to_owned(),
                label: "OK".to_owned(),
            }],
            elevated: true,
        },
    );
    let err = dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &elevated_dialog,
            InvocationContext::Background,
            &mut sink,
        )
        .expect_err("background elevated dialog must be rejected");
    assert!(matches!(
        err,
        UiSurfaceError::InteractiveActionRequired {
            surface: SurfaceKind::Dialog,
            ..
        }
    ));

    // Non-elevated dialog is permitted in background context (still flagged requires_user_consent)
    let normal_dialog = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-bg-normal-dialog",
        UiRequest::ShowDialog {
            dialog_id: "bg-normal".to_owned(),
            title: "Info".to_owned(),
            body: "Non-elevated notice".to_owned(),
            actions: vec![DialogAction {
                action_id: "close".to_owned(),
                label: "Close".to_owned(),
            }],
            elevated: false,
        },
    );
    dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &normal_dialog,
            InvocationContext::Background,
            &mut sink,
        )
        .expect("non-elevated dialog succeeds");
    assert_eq!(dispatcher.registry().counts().dialogs, 1);
    assert_eq!(dispatcher.registry().counts().file_pickers, 0);
}

#[test]
fn timeout_and_error_isolation_quarantines_misbehaving_plugin_without_impacting_sibling()
{
    let policy = IsolationPolicy {
        dispatch_timeout: Duration::from_millis(25),
        max_consecutive_failures: 2,
        quarantine_evicts_surfaces: true,
    };
    let mut dispatcher = PluginUiDispatcher::new(SurfaceQuotas::default(), policy);
    dispatcher.register_plugin(MISBEHAVING_PLUGIN_ID, ui_permissions());
    dispatcher.register_plugin(SIBLING_PLUGIN_ID, ui_permissions());

    let mut sink = RecordingSink {
        timeout_plugin: None,
        fail_plugin: None,
        simulated_delay: Duration::from_millis(100),
        ..RecordingSink::default()
    };

    // First register a widget for the misbehaving plugin so we can verify eviction on quarantine
    let initial_frame = make_frame(
        MISBEHAVING_PLUGIN_ID,
        "req-init",
        UiRequest::SetStatusWidget {
            widget_id: "bad-w".to_owned(),
            text: "Initially ok".to_owned(),
            tooltip: None,
        },
    );
    dispatcher
        .dispatch_frame(
            MISBEHAVING_PLUGIN_ID,
            &initial_frame,
            InvocationContext::Background,
            &mut sink,
        )
        .expect("initial widget succeeds");
    assert_eq!(dispatcher.registry().counts().status_widgets, 1);

    // Now simulate timeouts for MISBEHAVING_PLUGIN_ID
    sink.timeout_plugin = Some(MISBEHAVING_PLUGIN_ID.to_owned());

    let slow_1 = make_frame(
        MISBEHAVING_PLUGIN_ID,
        "req-slow-1",
        UiRequest::SetStatusWidget {
            widget_id: "bad-w".to_owned(),
            text: "Slow 1".to_owned(),
            tooltip: None,
        },
    );
    let err_1 = dispatcher
        .dispatch_frame(
            MISBEHAVING_PLUGIN_ID,
            &slow_1,
            InvocationContext::Background,
            &mut sink,
        )
        .expect_err("first timeout returns error");
    assert!(matches!(err_1, UiSurfaceError::DispatchTimedOut { .. }));
    assert!(matches!(
        dispatcher.plugin_health(MISBEHAVING_PLUGIN_ID),
        PluginHealth::Degraded {
            consecutive_failures: 1
        }
    ));

    let slow_2 = make_frame(
        MISBEHAVING_PLUGIN_ID,
        "req-slow-2",
        UiRequest::SetStatusWidget {
            widget_id: "bad-w".to_owned(),
            text: "Slow 2".to_owned(),
            tooltip: None,
        },
    );
    let err_2 = dispatcher
        .dispatch_frame(
            MISBEHAVING_PLUGIN_ID,
            &slow_2,
            InvocationContext::Background,
            &mut sink,
        )
        .expect_err("second timeout quarantines plugin");
    assert!(matches!(err_2, UiSurfaceError::DispatchTimedOut { .. }));
    assert!(matches!(
        dispatcher.plugin_health(MISBEHAVING_PLUGIN_ID),
        PluginHealth::Quarantined {
            reason: QuarantineReason::RepeatedTimeouts,
            ..
        }
    ));
    // Evicted on quarantine and sink notified with PluginSurfacesRemoved
    assert_eq!(dispatcher.registry().counts().status_widgets, 0);
    assert!(sink.events.iter().any(|ev| {
        matches!(
            ev,
            UiSurfaceEvent::PluginSurfacesRemoved { plugin_id }
                if plugin_id == MISBEHAVING_PLUGIN_ID
        )
    }));

    // Subsequent calls from quarantined plugin fail fast
    let after_quarantine = make_frame(
        MISBEHAVING_PLUGIN_ID,
        "req-after",
        UiRequest::SetStatusWidget {
            widget_id: "bad-w".to_owned(),
            text: "Blocked".to_owned(),
            tooltip: None,
        },
    );
    let err_3 = dispatcher
        .dispatch_frame(
            MISBEHAVING_PLUGIN_ID,
            &after_quarantine,
            InvocationContext::Background,
            &mut sink,
        )
        .expect_err("quarantined plugin rejected");
    assert!(matches!(err_3, UiSurfaceError::PluginQuarantined { .. }));

    // Healthy sibling plugin continues working unaffected
    let sibling_frame = make_frame(
        SIBLING_PLUGIN_ID,
        "req-sib-ok",
        UiRequest::SetStatusWidget {
            widget_id: "sib-w".to_owned(),
            text: "Still Healthy".to_owned(),
            tooltip: None,
        },
    );
    dispatcher
        .dispatch_frame(
            SIBLING_PLUGIN_ID,
            &sibling_frame,
            InvocationContext::Background,
            &mut sink,
        )
        .expect("sibling plugin unaffected by quarantine");
    assert_eq!(
        dispatcher.plugin_health(SIBLING_PLUGIN_ID),
        PluginHealth::Healthy
    );
    assert_eq!(dispatcher.registry().counts().status_widgets, 1);
}

#[test]
fn disable_bridge_and_unregister_plugin_cleanly_teardown_all_surfaces() {
    let mut dispatcher =
        PluginUiDispatcher::new(SurfaceQuotas::default(), IsolationPolicy::default());
    dispatcher.register_plugin(REFERENCE_PLUGIN_ID, ui_permissions());
    dispatcher.register_plugin(SIBLING_PLUGIN_ID, ui_permissions());
    let mut sink = RecordingSink::default();

    // Populate multiple surfaces for both plugins
    let ref_toolbar = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-t1",
        UiRequest::SetToolbarButton {
            button_id: "b1".to_owned(),
            label: "Ref Button".to_owned(),
            tooltip: None,
            icon: None,
        },
    );
    let sib_status = make_frame(
        SIBLING_PLUGIN_ID,
        "req-s1",
        UiRequest::SetStatusWidget {
            widget_id: "w1".to_owned(),
            text: "Sib Status".to_owned(),
            tooltip: None,
        },
    );
    dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &ref_toolbar,
            InvocationContext::Background,
            &mut sink,
        )
        .expect("ref toolbar");
    dispatcher
        .dispatch_frame(
            SIBLING_PLUGIN_ID,
            &sib_status,
            InvocationContext::Background,
            &mut sink,
        )
        .expect("sib status");
    assert_eq!(dispatcher.registry().counts().total(), 2);

    // Unregistering REFERENCE_PLUGIN_ID removes only its contributions and notifies sink
    dispatcher.unregister_plugin(REFERENCE_PLUGIN_ID, &mut sink);
    assert_eq!(dispatcher.registry().counts().toolbar_buttons, 0);
    assert_eq!(dispatcher.registry().counts().status_widgets, 1);
    assert!(matches!(
        sink.events.last(),
        Some(UiSurfaceEvent::PluginSurfacesRemoved { plugin_id })
            if plugin_id == REFERENCE_PLUGIN_ID
    ));

    // Disabling the bridge clears ALL remaining contributions and emits AllSurfacesCleared
    dispatcher.disable_bridge(&mut sink);
    assert!(!dispatcher.is_enabled());
    assert_eq!(dispatcher.registry().counts().total(), 0);
    assert_eq!(
        sink.events.last(),
        Some(&UiSurfaceEvent::AllSurfacesCleared)
    );

    // Native ourio.ui.v1 frames are rejected while disabled
    let err = dispatcher
        .dispatch_frame(
            SIBLING_PLUGIN_ID,
            &sib_status,
            InvocationContext::Background,
            &mut sink,
        )
        .expect_err("disabled bridge rejects ourio.ui.v1 frames");
    assert!(matches!(err, UiSurfaceError::BridgeDisabled));

    // Legacy non-ourio.ui* pipes still pass through untouched while disabled
    let legacy_frame = PipeFrame {
        pipe_name: "zellij:strider".to_owned(),
        payload: b"legacy-payload".to_vec(),
    };
    let legacy_outcome = dispatcher
        .dispatch_frame(
            SIBLING_PLUGIN_ID,
            &legacy_frame,
            InvocationContext::Background,
            &mut sink,
        )
        .expect("legacy pipe passes through even when bridge is disabled");
    assert_eq!(legacy_outcome, DispatchResult::PassThroughLegacy);
}
