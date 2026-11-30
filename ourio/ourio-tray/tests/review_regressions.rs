//! Regression tests for review findings F1-F8 in `ourio-tray`.

use std::collections::HashSet;

use ourio_tray::{
    DbusMenuTree, DbusNotificationPayload, FocusRouter, FocusTarget, InboxEntry, MAX_TITLE_CHARS,
    MenuCommand, MenuEventKind, NotificationDispatcher, NotificationRequest, NotificationSource,
    NotificationTransport, NotificationUrgency, SessionSummary, SniTransport, StaleTargetReason,
    StatusNotifierSnapshot, TabId, TargetLevel, TrayController, TrayError, TrayStatus, WindowId,
    WorkspaceId, WorkspaceSummary, ZellijPaneId, sanitize_body, sanitize_title,
};
use serde::Deserialize;
use serde::de::value::{Error as DeValueError, StringDeserializer};

#[derive(Default)]
struct FailingSniTransport {
    registered: Vec<StatusNotifierSnapshot>,
    updates: Vec<StatusNotifierSnapshot>,
    menu_updates: Vec<DbusMenuTree>,
    unregistered_count: usize,
    fail_update_item: bool,
    fail_update_menu: bool,
}

impl SniTransport for FailingSniTransport {
    fn register_item(&mut self, item: &StatusNotifierSnapshot) -> Result<(), TrayError> {
        self.registered.push(item.clone());
        Ok(())
    }

    fn update_item(&mut self, item: &StatusNotifierSnapshot) -> Result<(), TrayError> {
        if self.fail_update_item {
            return Err(TrayError::Transport {
                operation: "update_item".to_owned(),
                detail: "injected failure".to_owned(),
            });
        }
        self.updates.push(item.clone());
        Ok(())
    }

    fn update_menu(&mut self, menu: &DbusMenuTree) -> Result<(), TrayError> {
        if self.fail_update_menu {
            return Err(TrayError::Transport {
                operation: "update_menu".to_owned(),
                detail: "injected failure".to_owned(),
            });
        }
        self.menu_updates.push(menu.clone());
        Ok(())
    }

    fn unregister_item(&mut self) -> Result<(), TrayError> {
        self.unregistered_count += 1;
        Ok(())
    }
}

struct ConfigurableNotificationTransport {
    next_id: u32,
    return_zero_id: bool,
    fail_close: bool,
    sent: Vec<(u32, DbusNotificationPayload)>,
    closed: Vec<u32>,
}

impl Default for ConfigurableNotificationTransport {
    fn default() -> Self {
        Self {
            next_id: 1,
            return_zero_id: false,
            fail_close: false,
            sent: Vec::new(),
            closed: Vec::new(),
        }
    }
}

impl NotificationTransport for ConfigurableNotificationTransport {
    fn notify(&mut self, payload: &DbusNotificationPayload) -> Result<u32, TrayError> {
        if self.return_zero_id {
            return Ok(0);
        }
        let id = if payload.replaces_id != 0 {
            payload.replaces_id
        } else {
            let assigned = self.next_id;
            self.next_id += 1;
            assigned
        };
        self.sent.push((id, payload.clone()));
        Ok(id)
    }

    fn close_notification(&mut self, id: u32) -> Result<(), TrayError> {
        if self.fail_close {
            return Err(TrayError::Transport {
                operation: "close_notification".to_owned(),
                detail: "injected close failure".to_owned(),
            });
        }
        self.closed.push(id);
        Ok(())
    }
}

#[derive(Default)]
struct ConfigurableFocusRouter {
    valid_windows: HashSet<String>,
    fail_focus: bool,
    focused: Vec<FocusTarget>,
}

impl ConfigurableFocusRouter {
    fn with_valid(target: &FocusTarget) -> Self {
        let mut router = Self::default();
        router
            .valid_windows
            .insert(target.window_id().as_str().to_owned());
        router
    }
}

impl FocusRouter for ConfigurableFocusRouter {
    fn validate_target(&self, target: &FocusTarget) -> Result<(), StaleTargetReason> {
        if !self.valid_windows.contains(target.window_id().as_str()) {
            return Err(StaleTargetReason::new(
                TargetLevel::Window,
                target.window_id().as_str(),
            ));
        }
        Ok(())
    }

    fn focus(&mut self, target: &FocusTarget) -> Result<(), TrayError> {
        if self.fail_focus {
            return Err(TrayError::Transport {
                operation: "focus".to_owned(),
                detail: "window manager rejected focus".to_owned(),
            });
        }
        self.focused.push(target.clone());
        Ok(())
    }
}

fn sample_target() -> FocusTarget {
    FocusTarget::new(
        WindowId::new("win-1").unwrap(),
        WorkspaceId::new("ws-core").unwrap(),
        TabId::new("tab-1").unwrap(),
        Some(ZellijPaneId::new("pane-1").unwrap()),
    )
}

#[test]
fn f1_background_inbox_push_never_steals_session_or_workspace_menu_ids() {
    let mut controller = TrayController::new(FailingSniTransport::default());
    controller.register().unwrap();
    controller
        .set_sessions(vec![SessionSummary::new("dev-main", "dev-main", 3, false)])
        .unwrap();
    controller
        .set_workspaces(vec![WorkspaceSummary::new("ws-core", "Core", true)])
        .unwrap();

    let session_id = controller
        .menu()
        .flatten()
        .into_iter()
        .find(|n| n.label.contains("dev-main"))
        .expect("session node")
        .id;
    let workspace_id = controller
        .menu()
        .flatten()
        .into_iter()
        .find(|n| n.label.contains("Core"))
        .expect("workspace node")
        .id;

    // Background inbox entries arrive while user is clicking the old menu IDs.
    for idx in 1..=3 {
        controller
            .push_inbox_entry(InboxEntry::new(
                format!("bg-{idx}"),
                format!("Background {idx}"),
                NotificationSource::Osc7501,
                NotificationUrgency::Normal,
                sample_target(),
            ))
            .unwrap();
    }

    // Old session_id must either still focus dev-main or return UnknownMenuItem, never FocusInboxEntry.
    match controller.handle_menu_event(session_id, MenuEventKind::Clicked) {
        Ok(Some(MenuCommand::FocusSession { session_id })) => {
            assert_eq!(session_id, "dev-main");
        }
        Err(TrayError::UnknownMenuItem { .. }) => {}
        other => panic!("session menu ID was stolen by another command: {other:?}"),
    }

    match controller.handle_menu_event(workspace_id, MenuEventKind::Clicked) {
        Ok(Some(MenuCommand::SwitchWorkspace { workspace_id })) => {
            assert_eq!(workspace_id, "ws-core");
        }
        Err(TrayError::UnknownMenuItem { .. }) => {}
        other => panic!("workspace menu ID was stolen by another command: {other:?}"),
    }
}

#[test]
fn f1_register_rolls_back_when_update_menu_fails() {
    let transport = FailingSniTransport {
        fail_update_menu: true,
        ..Default::default()
    };
    let mut controller = TrayController::new(transport);

    let err = controller.register().unwrap_err();
    assert!(matches!(err, TrayError::Transport { .. }));
    assert_eq!(controller.transport().registered.len(), 1);
    assert_eq!(controller.transport().unregistered_count, 1);
}

#[test]
fn f1_sync_state_does_not_partially_mutate_on_transport_error() {
    let mut controller = TrayController::new(FailingSniTransport::default());
    controller.register().unwrap();
    let before_snap = controller.snapshot().clone();
    let before_menu = controller.menu().clone();

    controller.transport_mut().fail_update_item = true;
    let err = controller
        .push_inbox_entry(InboxEntry::new(
            "e-1",
            "Should rollback",
            NotificationSource::Osc7501,
            NotificationUrgency::Normal,
            sample_target(),
        ))
        .unwrap_err();
    assert!(matches!(err, TrayError::Transport { .. }));
    assert_eq!(controller.snapshot(), &before_snap);
    assert_eq!(controller.menu(), &before_menu);

    controller.transport_mut().fail_update_item = false;
    controller.transport_mut().fail_update_menu = true;
    let err = controller
        .set_sessions(vec![SessionSummary::new("s1", "s1", 1, true)])
        .unwrap_err();
    assert!(matches!(err, TrayError::Transport { .. }));
    assert_eq!(controller.snapshot(), &before_snap);
    assert_eq!(controller.menu(), &before_menu);
}

#[test]
fn f2_send_rejects_zero_id_from_daemon() {
    let target = sample_target();
    let transport = ConfigurableNotificationTransport {
        return_zero_id: true,
        ..Default::default()
    };
    let router = ConfigurableFocusRouter::with_valid(&target);
    let mut dispatcher = NotificationDispatcher::new(transport, router);

    let err = dispatcher
        .send(NotificationRequest::new(
            NotificationSource::Osc7501,
            "Title",
            "Body",
            target,
        ))
        .unwrap_err();
    assert!(matches!(err, TrayError::Transport { .. }));
    assert_eq!(dispatcher.active_count(), 0);
}

#[test]
fn f2_eviction_close_failure_does_not_lose_new_notification_tracking() {
    let target = sample_target();
    let transport = ConfigurableNotificationTransport::default();
    let router = ConfigurableFocusRouter::with_valid(&target);
    let mut dispatcher = NotificationDispatcher::with_capacity(transport, router, 1);

    let id1 = dispatcher
        .send(NotificationRequest::new(
            NotificationSource::Osc7501,
            "First",
            "Body 1",
            target.clone(),
        ))
        .unwrap();
    assert_eq!(id1, 1);

    // Next send will trigger eviction of id1, whose close_notification fails.
    dispatcher.transport_mut().fail_close = true;
    let err = dispatcher
        .send(NotificationRequest::new(
            NotificationSource::Osc7501,
            "Second",
            "Body 2",
            target,
        ))
        .unwrap_err();
    assert!(matches!(err, TrayError::Transport { .. }));

    // The newly created live notification (id 2) must still be tracked and actionable.
    dispatcher.transport_mut().fail_close = false;
    let outcome = dispatcher.handle_action_invoked(2, "default").unwrap();
    assert!(matches!(outcome, ourio_tray::ActionOutcome::Focused(_)));
}

#[test]
fn f2_action_invoked_preserves_tracking_on_focus_failure_and_closes_stale() {
    let target = sample_target();
    let transport = ConfigurableNotificationTransport::default();
    let mut router = ConfigurableFocusRouter::with_valid(&target);
    router.fail_focus = true;
    let mut dispatcher = NotificationDispatcher::new(transport, router);

    let id1 = dispatcher
        .send(NotificationRequest::new(
            NotificationSource::Osc7501,
            "Focus fail",
            "Body",
            target.clone(),
        ))
        .unwrap();

    let err = dispatcher
        .handle_action_invoked(id1, "default")
        .unwrap_err();
    assert!(matches!(err, TrayError::Transport { .. }));
    assert_eq!(dispatcher.active_count(), 1);

    // When target becomes stale, action closes notification on daemon and removes tracking.
    dispatcher.focus_router_mut().valid_windows.clear();
    let err = dispatcher
        .handle_action_invoked(id1, "default")
        .unwrap_err();
    assert!(matches!(err, TrayError::StaleTarget { .. }));
    assert_eq!(dispatcher.active_count(), 0);
    assert_eq!(dispatcher.transport().closed, vec![id1]);
}

#[test]
fn f2_close_for_target_retains_tracking_if_close_fails() {
    let target = sample_target();
    let transport = ConfigurableNotificationTransport::default();
    let router = ConfigurableFocusRouter::with_valid(&target);
    let mut dispatcher = NotificationDispatcher::new(transport, router);

    let id = dispatcher
        .send(NotificationRequest::new(
            NotificationSource::Osc7501,
            "Open",
            "Body",
            target.clone(),
        ))
        .unwrap();

    dispatcher.transport_mut().fail_close = true;
    let err = dispatcher.close_for_target(&target).unwrap_err();
    assert!(matches!(err, TrayError::Transport { .. }));
    assert_eq!(dispatcher.active_count(), 1);

    dispatcher.transport_mut().fail_close = false;
    let closed = dispatcher.close_for_target(&target).unwrap();
    assert_eq!(closed, 1);
    assert_eq!(dispatcher.active_count(), 0);
    assert_eq!(dispatcher.transport().closed, vec![id]);
}

#[test]
fn f3_malformed_csi_does_not_swallow_cjk_emoji_or_newlines_and_nf_escapes_strip_cleanly() {
    assert_eq!(sanitize_title("\x1b[31漢"), "漢");
    assert_eq!(sanitize_title("\x1b[31🚀ok"), "🚀ok");
    assert_eq!(sanitize_body("\x1b[31\nNext"), "\nNext");
    assert_eq!(
        sanitize_title("\x1b(BHello\x1b)0World\x1b#8!"),
        "HelloWorld!"
    );
}

#[test]
fn f4_serde_validates_target_ids_and_rejects_bidi_and_line_separators() {
    let de_empty: StringDeserializer<DeValueError> = StringDeserializer::new(String::new());
    assert!(WindowId::deserialize(de_empty).is_err());

    let de_ctrl: StringDeserializer<DeValueError> = StringDeserializer::new("ws\x07bad".to_owned());
    assert!(WorkspaceId::deserialize(de_ctrl).is_err());

    let de_bidi: StringDeserializer<DeValueError> =
        StringDeserializer::new("tab\u{2066}bad".to_owned());
    assert!(TabId::deserialize(de_bidi).is_err());

    let de_lsep: StringDeserializer<DeValueError> =
        StringDeserializer::new("pane\u{2028}bad".to_owned());
    assert!(ZellijPaneId::deserialize(de_lsep).is_err());

    for bad in [
        "a\u{2028}b",
        "a\u{2029}b",
        "a\u{2066}b",
        "a\u{2069}b",
        "a\u{202A}b",
        "a\u{200E}b",
        "a\u{061C}b",
    ] {
        assert!(
            WindowId::new(bad).is_err(),
            "expected WindowId::new to reject {bad:?}"
        );
    }
}

#[test]
fn f4_controller_validates_inbox_session_and_workspace_ids() {
    let mut controller = TrayController::new(FailingSniTransport::default());

    let err = controller
        .push_inbox_entry(InboxEntry::new(
            "bad\x07id",
            "Title",
            NotificationSource::Osc7501,
            NotificationUrgency::Normal,
            sample_target(),
        ))
        .unwrap_err();
    assert!(matches!(err, TrayError::InvalidIdentifier { .. }));

    let err = controller
        .set_sessions(vec![SessionSummary::new("", "Empty", 1, false)])
        .unwrap_err();
    assert!(matches!(err, TrayError::InvalidIdentifier { .. }));

    let err = controller
        .set_workspaces(vec![WorkspaceSummary::new("ws\u{2066}x", "WS", false)])
        .unwrap_err();
    assert!(matches!(err, TrayError::InvalidIdentifier { .. }));
}

#[test]
fn f5_default_active_status_item_is_menu_mnemonic_escape_and_markup_escape() {
    let mut controller = TrayController::new(FailingSniTransport::default());
    assert_eq!(controller.snapshot().status, TrayStatus::Active);
    assert!(controller.snapshot().item_is_menu);

    controller
        .set_sessions(vec![SessionSummary::new("dev_main", "dev_main", 2, false)])
        .unwrap();
    let session_node = controller
        .menu()
        .flatten()
        .into_iter()
        .find(|n| n.label.contains("dev__main"))
        .expect("underscore escaped to double underscore in dbusmenu wire label");
    assert!(session_node.label.contains("dev__main"));

    let target = sample_target();
    let transport = ConfigurableNotificationTransport::default();
    let router = ConfigurableFocusRouter::with_valid(&target);
    let mut dispatcher = NotificationDispatcher::new(transport, router);
    dispatcher
        .send(NotificationRequest::new(
            NotificationSource::Osc7501,
            "Alert",
            "Click <a href=\"https://evil.example\">here</a> & win",
            target,
        ))
        .unwrap();
    let (_, payload) = &dispatcher.transport().sent[0];
    assert_eq!(
        payload.body,
        "Click &lt;a href=\"https://evil.example\"&gt;here&lt;/a&gt; &amp; win"
    );
}

#[test]
fn f6_inbox_is_bounded_fifo_and_entry_summary_sanitized_on_construction() {
    let long_raw = format!("\x1b[31m{}\x1b[0m", "A".repeat(MAX_TITLE_CHARS + 50));
    let entry = InboxEntry::new(
        "e-san",
        long_raw,
        NotificationSource::Osc7501,
        NotificationUrgency::Normal,
        sample_target(),
    );
    assert!(!entry.summary.contains('\x1b'));
    assert_eq!(entry.summary.chars().count(), MAX_TITLE_CHARS);

    let mut controller = TrayController::new(FailingSniTransport::default());
    for idx in 1..=140 {
        controller
            .push_inbox_entry(InboxEntry::new(
                format!("e-{idx}"),
                format!("Event {idx}"),
                NotificationSource::Osc7501,
                NotificationUrgency::Normal,
                sample_target(),
            ))
            .unwrap();
    }
    assert_eq!(controller.snapshot().unread_count, 128);
}

#[test]
fn f7_line_paragraph_separators_and_badge_label_in_menu_and_tooltip() {
    assert_eq!(sanitize_title("A\u{2028}B\u{2029}C"), "A B C");
    assert_eq!(sanitize_body("A\u{2028}B\u{2029}C"), "A\nB\nC");

    let mut controller = TrayController::new(FailingSniTransport::default());
    for idx in 1..=105 {
        controller
            .push_inbox_entry(InboxEntry::new(
                format!("b-{idx}"),
                format!("Msg {idx}"),
                NotificationSource::Osc7501,
                NotificationUrgency::Normal,
                sample_target(),
            ))
            .unwrap();
    }
    assert!(
        controller
            .menu()
            .flatten()
            .into_iter()
            .any(|n| n.label == "Inbox (99+)"),
        "expected Inbox (99+) in menu"
    );
    assert!(
        controller.snapshot().tooltip.body.contains("99+"),
        "expected 99+ in tooltip body, got {:?}",
        controller.snapshot().tooltip.body
    );
}

#[test]
fn f5_f6_configurable_hide_when_idle_activate_markup_opt_out_and_fifo_eviction() {
    let mut controller = TrayController::with_hide_when_idle(FailingSniTransport::default(), true)
        .with_max_inbox_entries(2);
    assert_eq!(controller.snapshot().status, TrayStatus::Passive);
    assert_eq!(controller.handle_activate(), MenuCommand::OpenInbox);

    controller.set_hide_when_idle(false).unwrap();
    assert_eq!(controller.snapshot().status, TrayStatus::Active);

    for idx in 1..=3 {
        controller
            .push_inbox_entry(InboxEntry::new(
                format!("fifo-{idx}"),
                format!("Item {idx}"),
                NotificationSource::Osc7501,
                NotificationUrgency::Normal,
                sample_target(),
            ))
            .unwrap();
    }
    assert_eq!(controller.snapshot().unread_count, 2);
    // Oldest entry ("fifo-1") was evicted; "fifo-2" and "fifo-3" remain.
    assert!(!controller.dismiss_inbox_entry("fifo-1").unwrap());
    assert!(controller.dismiss_inbox_entry("fifo-2").unwrap());
    assert!(controller.dismiss_inbox_entry("fifo-3").unwrap());

    // Markup escaping can be disabled when daemon does not support body-markup.
    let target = sample_target();
    let transport = ConfigurableNotificationTransport::default();
    let router = ConfigurableFocusRouter::with_valid(&target);
    let mut dispatcher = NotificationDispatcher::new(transport, router).with_escape_markup(false);
    dispatcher
        .send(NotificationRequest::new(
            NotificationSource::Osc7501,
            "Plain",
            "a < b & c > d",
            target,
        ))
        .unwrap();
    assert_eq!(dispatcher.transport().sent[0].1.body, "a < b & c > d");

    // Oversized input truncates cleanly without unbounded collection.
    let huge = "x".repeat(200_000);
    let clean = sanitize_title(&huge);
    assert_eq!(clean.chars().count(), MAX_TITLE_CHARS);
    assert!(clean.ends_with('…'));
}
