//! Integration tests for semantic theme validation, ANSI/C1/Bidi sanitization,
//! per-plugin item & byte quotas, non-UI capability rejection, and handler error
//! quarantine recovery.

use std::time::Duration;

use ourio_plugin_bridge::{
    AuthorizedRequest, BridgeEnvelope, BridgeError, PROTOCOL_V1, PermissionSet,
    PermissionType, PipeFrame, ProtocolVersion, ScopedSurfaceId, ThemeToken, UiRequest,
};
use ourio_plugin_ui::{
    InvocationContext, IsolationPolicy, PluginHealth, PluginUiDispatcher,
    PluginUiRegistry, QuarantineReason, SinkError, SurfaceKind, SurfaceQuotas,
    UiSurfaceError, UiSurfaceEvent, UiSurfaceSink,
};

const REFERENCE_PLUGIN_ID: &str = "plugin.reference.zellij";
const SIBLING_PLUGIN_ID: &str = "plugin.sibling.healthy";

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
struct FaultySink {
    fail_plugin: Option<String>,
}

impl UiSurfaceSink for FaultySink {
    fn on_surface_event(&mut self, event: UiSurfaceEvent) -> Result<(), SinkError> {
        if self.fail_plugin.is_some() && self.fail_plugin.as_deref() == event.plugin_id()
        {
            return Err(SinkError::HandlerFailed {
                reason: "simulated render handler error".to_owned(),
            });
        }
        Ok(())
    }
}

#[test]
fn theme_extension_rejects_raw_css_and_unknown_keys() {
    let mut dispatcher =
        PluginUiDispatcher::new(SurfaceQuotas::default(), IsolationPolicy::default());
    dispatcher.register_plugin(REFERENCE_PLUGIN_ID, ui_permissions());
    let mut sink = FaultySink::default();

    let raw_css_frame = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-bad-css",
        UiRequest::RegisterThemeExtension {
            theme_id: "evil-css".to_owned(),
            name: "Evil CSS".to_owned(),
            tokens: vec![ThemeToken {
                key: "bg.primary".to_owned(),
                value: "url(javascript:alert(1)); body { display: none }".to_owned(),
            }],
        },
    );
    let err = dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &raw_css_frame,
            InvocationContext::Interactive,
            &mut sink,
        )
        .expect_err("raw CSS token value must be rejected");
    assert!(matches!(err, UiSurfaceError::InvalidThemeToken { .. }));

    let unknown_key_frame = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-bad-key",
        UiRequest::RegisterThemeExtension {
            theme_id: "unknown-key".to_owned(),
            name: "Unknown Key".to_owned(),
            tokens: vec![ThemeToken {
                key: "custom.injected_rule".to_owned(),
                value: "#112233".to_owned(),
            }],
        },
    );
    let err = dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &unknown_key_frame,
            InvocationContext::Interactive,
            &mut sink,
        )
        .expect_err("non-semantic theme token key must be rejected");
    assert!(matches!(err, UiSurfaceError::InvalidThemeToken { .. }));
    assert_eq!(dispatcher.registry().counts().theme_extensions, 0);
}

#[test]
fn untrusted_strings_strip_ansi_c1_and_bidi_controls() {
    let mut dispatcher =
        PluginUiDispatcher::new(SurfaceQuotas::default(), IsolationPolicy::default());
    dispatcher.register_plugin(REFERENCE_PLUGIN_ID, ui_permissions());
    let mut sink = FaultySink::default();

    let dirty_widget = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-dirty",
        UiRequest::SetStatusWidget {
            widget_id: "clean-me".to_owned(),
            text: "\u{001B}[31;1mAlert\u{001B}[0m \u{202E}spoof\u{009B}2J!".to_owned(),
            tooltip: Some("\u{001B}]0;title\u{0007}Safe tip".to_owned()),
        },
    );
    dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &dirty_widget,
            InvocationContext::Background,
            &mut sink,
        )
        .expect("sanitized widget succeeds");

    let key = ScopedSurfaceId::new(REFERENCE_PLUGIN_ID, "clean-me");
    let widget = dispatcher
        .registry()
        .status_widget(&key)
        .expect("widget present");
    assert_eq!(widget.text, "Alert spoof!");
    assert_eq!(widget.tooltip.as_deref(), Some("Safe tip"));

    // ANSI-only title must fail closed with BridgeError::EmptyField
    let ansi_only_frame = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-ansi-only",
        UiRequest::RegisterSidebarPanel {
            panel_id: "ansi-only".to_owned(),
            title: "\u{001B}[31;1m\u{001B}[0m\u{001B}]0;hidden\u{0007}".to_owned(),
            icon: None,
        },
    );
    let err = dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &ansi_only_frame,
            InvocationContext::Background,
            &mut sink,
        )
        .expect_err("ANSI-only title must be rejected as empty");
    assert!(matches!(
        err,
        UiSurfaceError::Bridge(BridgeError::EmptyField { field: "title" })
    ));

    // DCS, APC, and nF (ESC ( B) sequences are fully stripped before bridge gate
    let extended_ansi_frame = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-ext-ansi",
        UiRequest::SetStatusWidget {
            widget_id: "ext-clean".to_owned(),
            text:
                "\u{001B}Pdcs-payload\u{001B}\\OK\u{001B}_apc-data\u{001B}\\\u{001B}(B!"
                    .to_owned(),
            tooltip: Some("\u{0090}c1-dcs\u{009C}Tip\u{009F}c1-apc\u{0018}".to_owned()),
        },
    );
    dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &extended_ansi_frame,
            InvocationContext::Background,
            &mut sink,
        )
        .expect("extended ANSI/C1 sequences stripped cleanly");
    let ext_key = ScopedSurfaceId::new(REFERENCE_PLUGIN_ID, "ext-clean");
    let ext_widget = dispatcher
        .registry()
        .status_widget(&ext_key)
        .expect("extended widget present");
    assert_eq!(ext_widget.text, "OK!");
    assert_eq!(ext_widget.tooltip.as_deref(), Some("Tip"));

    // Direct PluginUiRegistry defense-in-depth strips full ANSI CSI/OSC/C1 sequences
    let mut registry = PluginUiRegistry::new(SurfaceQuotas::default());
    let raw_req = AuthorizedRequest {
        plugin_id: REFERENCE_PLUGIN_ID.to_owned(),
        request_id: "req-direct".to_owned(),
        protocol: ProtocolVersion::V1,
        request: UiRequest::SetStatusWidget {
            widget_id: "direct-clean".to_owned(),
            text: "\u{001B}[31;1mAlert\u{001B}[0m \u{202E}spoof\u{009B}2J!".to_owned(),
            tooltip: Some("\u{001B}]0;title\u{0007}Safe tip".to_owned()),
        },
        required_permissions: &[PermissionType::ReadApplicationState],
        requires_user_consent: false,
    };
    registry
        .apply_authorized(&raw_req, InvocationContext::Background)
        .expect("direct registry apply succeeds");
    let direct_key = ScopedSurfaceId::new(REFERENCE_PLUGIN_ID, "direct-clean");
    let direct_widget = registry
        .status_widget(&direct_key)
        .expect("direct widget present");
    assert_eq!(direct_widget.text, "Alert spoof!");
    assert_eq!(direct_widget.tooltip.as_deref(), Some("Safe tip"));
}

#[test]
fn per_plugin_quotas_enforce_max_items_without_affecting_other_plugins() {
    let quotas = SurfaceQuotas {
        max_items_per_surface: 2,
        max_payload_bytes: 4096,
        max_plugin_bytes: 16 * 1024,
    };
    let mut dispatcher = PluginUiDispatcher::new(quotas, IsolationPolicy::default());
    dispatcher.register_plugin(REFERENCE_PLUGIN_ID, ui_permissions());
    dispatcher.register_plugin(SIBLING_PLUGIN_ID, ui_permissions());
    let mut sink = FaultySink::default();

    for idx in 1..=2 {
        let frame = make_frame(
            REFERENCE_PLUGIN_ID,
            &format!("req-w-{idx}"),
            UiRequest::SetStatusWidget {
                widget_id: format!("w-{idx}"),
                text: format!("Widget {idx}"),
                tooltip: None,
            },
        );
        dispatcher
            .dispatch_frame(
                REFERENCE_PLUGIN_ID,
                &frame,
                InvocationContext::Background,
                &mut sink,
            )
            .expect("within quota");
    }

    let update_frame = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-w-1-upd",
        UiRequest::SetStatusWidget {
            widget_id: "w-1".to_owned(),
            text: "Widget 1 updated".to_owned(),
            tooltip: None,
        },
    );
    dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &update_frame,
            InvocationContext::Background,
            &mut sink,
        )
        .expect("updating existing item stays within quota");

    let overflow_frame = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-w-3",
        UiRequest::SetStatusWidget {
            widget_id: "w-3".to_owned(),
            text: "Widget 3".to_owned(),
            tooltip: None,
        },
    );
    let err = dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &overflow_frame,
            InvocationContext::Background,
            &mut sink,
        )
        .expect_err("exceeding per-surface item quota must fail");
    assert!(matches!(
        err,
        UiSurfaceError::QuotaExceeded {
            surface: SurfaceKind::StatusWidget,
            ..
        }
    ));

    let sibling_frame = make_frame(
        SIBLING_PLUGIN_ID,
        "req-sib-1",
        UiRequest::SetStatusWidget {
            widget_id: "sib-w-1".to_owned(),
            text: "Healthy sibling".to_owned(),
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
        .expect("sibling plugin quota is isolated");
}

#[test]
fn non_ui_capability_and_byte_quotas_and_handler_error_quarantine_are_enforced() {
    let mut perms = ui_permissions();
    perms.insert(PermissionType::WriteToClipboard);
    let quotas = SurfaceQuotas {
        max_items_per_surface: 8,
        max_payload_bytes: 4096,
        max_plugin_bytes: 64,
    };
    let policy = IsolationPolicy {
        dispatch_timeout: Duration::from_millis(50),
        max_consecutive_failures: 2,
        quarantine_evicts_surfaces: true,
    };
    let mut dispatcher = PluginUiDispatcher::new(quotas, policy);
    dispatcher.register_plugin(REFERENCE_PLUGIN_ID, perms);
    let mut sink = FaultySink::default();

    let clip_frame = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-clip",
        UiRequest::WriteClipboard {
            text: "hello".to_owned(),
        },
    );
    let err = dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &clip_frame,
            InvocationContext::Interactive,
            &mut sink,
        )
        .expect_err("non-UI request must be rejected");
    assert!(matches!(
        err,
        UiSurfaceError::UnsupportedUiSurface {
            request_kind: "write_clipboard"
        }
    ));

    let big_widget = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-big",
        UiRequest::SetStatusWidget {
            widget_id: "big".to_owned(),
            text: "x".repeat(80),
            tooltip: None,
        },
    );
    let err = dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &big_widget,
            InvocationContext::Background,
            &mut sink,
        )
        .expect_err("cumulative byte quota must reject");
    assert!(matches!(
        err,
        UiSurfaceError::PluginByteQuotaExceeded { .. }
    ));

    sink.fail_plugin = Some(REFERENCE_PLUGIN_ID.to_owned());
    let small_widget = make_frame(
        REFERENCE_PLUGIN_ID,
        "req-err-1",
        UiRequest::SetStatusWidget {
            widget_id: "ok".to_owned(),
            text: "hi".to_owned(),
            tooltip: None,
        },
    );
    let _ = dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &small_widget,
            InvocationContext::Background,
            &mut sink,
        )
        .expect_err("first sink error");
    let _ = dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &small_widget,
            InvocationContext::Background,
            &mut sink,
        )
        .expect_err("second sink error quarantines");
    assert!(matches!(
        dispatcher.plugin_health(REFERENCE_PLUGIN_ID),
        PluginHealth::Quarantined {
            reason: QuarantineReason::RepeatedHandlerErrors,
            ..
        }
    ));

    sink.fail_plugin = None;
    dispatcher.release_quarantine(REFERENCE_PLUGIN_ID);
    assert_eq!(
        dispatcher.plugin_health(REFERENCE_PLUGIN_ID),
        PluginHealth::Healthy
    );
    dispatcher
        .dispatch_frame(
            REFERENCE_PLUGIN_ID,
            &small_widget,
            InvocationContext::Background,
            &mut sink,
        )
        .expect("dispatch succeeds after quarantine release");
}
