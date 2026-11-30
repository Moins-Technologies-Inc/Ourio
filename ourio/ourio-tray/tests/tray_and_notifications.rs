//! Integration tests for `ourio-tray` covering SNI, dbusmenu, sanitization, and notifications.

use std::collections::{HashMap, HashSet};

use ourio_tray::{
    ActionOutcome, CloseReason, DbusMenuTree, DbusNotificationPayload, FocusRouter, FocusTarget,
    InboxEntry, MAX_BODY_CHARS, MAX_TITLE_CHARS, MenuCommand, MenuEventKind, MenuItemType,
    NotificationDispatcher, NotificationRequest, NotificationSource, NotificationTransport,
    NotificationUrgency, SessionSummary, SniTransport, StaleTargetReason, StatusNotifierSnapshot,
    TabId, TargetLevel, TrayController, TrayError, TrayStatus, WindowId, WorkspaceId,
    WorkspaceSummary, ZellijPaneId, dbus_constants, sanitize_body, sanitize_label, sanitize_title,
};

#[derive(Default)]
struct MockSniTransport {
    registered: Vec<StatusNotifierSnapshot>,
    updates: Vec<StatusNotifierSnapshot>,
    menu_updates: Vec<DbusMenuTree>,
    unregistered_count: usize,
    fail_next: bool,
}

impl SniTransport for MockSniTransport {
    fn register_item(&mut self, item: &StatusNotifierSnapshot) -> Result<(), TrayError> {
        if self.fail_next {
            self.fail_next = false;
            return Err(TrayError::Transport {
                operation: "register_item".to_owned(),
                detail: "mock bus disconnected".to_owned(),
            });
        }
        self.registered.push(item.clone());
        Ok(())
    }

    fn update_item(&mut self, item: &StatusNotifierSnapshot) -> Result<(), TrayError> {
        if self.fail_next {
            self.fail_next = false;
            return Err(TrayError::Transport {
                operation: "update_item".to_owned(),
                detail: "mock bus disconnected".to_owned(),
            });
        }
        self.updates.push(item.clone());
        Ok(())
    }

    fn update_menu(&mut self, menu: &DbusMenuTree) -> Result<(), TrayError> {
        if self.fail_next {
            self.fail_next = false;
            return Err(TrayError::Transport {
                operation: "update_menu".to_owned(),
                detail: "mock bus disconnected".to_owned(),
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

struct MockNotificationTransport {
    next_id: u32,
    sent: Vec<(u32, DbusNotificationPayload)>,
    closed: Vec<u32>,
}

impl Default for MockNotificationTransport {
    fn default() -> Self {
        Self {
            next_id: 1,
            sent: Vec::new(),
            closed: Vec::new(),
        }
    }
}

impl NotificationTransport for MockNotificationTransport {
    fn notify(&mut self, payload: &DbusNotificationPayload) -> Result<u32, TrayError> {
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
        self.closed.push(id);
        Ok(())
    }
}

#[derive(Default)]
struct MockFocusRouter {
    windows: HashSet<String>,
    workspaces: HashSet<String>,
    tabs: HashSet<String>,
    panes: HashSet<String>,
    focused: Vec<FocusTarget>,
}

impl MockFocusRouter {
    fn with_target(target: &FocusTarget) -> Self {
        let mut router = Self::default();
        router.add_target(target);
        router
    }

    fn add_target(&mut self, target: &FocusTarget) {
        self.windows.insert(target.window_id().as_str().to_owned());
        self.workspaces
            .insert(target.workspace_id().as_str().to_owned());
        self.tabs.insert(target.tab_id().as_str().to_owned());
        if let Some(pane) = target.pane_id() {
            self.panes.insert(pane.as_str().to_owned());
        }
    }
}

impl FocusRouter for MockFocusRouter {
    fn validate_target(&self, target: &FocusTarget) -> Result<(), StaleTargetReason> {
        if !self.windows.contains(target.window_id().as_str()) {
            return Err(StaleTargetReason::new(
                TargetLevel::Window,
                target.window_id().as_str(),
            ));
        }
        if !self.workspaces.contains(target.workspace_id().as_str()) {
            return Err(StaleTargetReason::new(
                TargetLevel::Workspace,
                target.workspace_id().as_str(),
            ));
        }
        if !self.tabs.contains(target.tab_id().as_str()) {
            return Err(StaleTargetReason::new(
                TargetLevel::Tab,
                target.tab_id().as_str(),
            ));
        }
        if let Some(pane) = target.pane_id()
            && !self.panes.contains(pane.as_str())
        {
            return Err(StaleTargetReason::new(
                TargetLevel::ZellijPane,
                pane.as_str(),
            ));
        }
        Ok(())
    }

    fn focus(&mut self, target: &FocusTarget) -> Result<(), TrayError> {
        self.focused.push(target.clone());
        Ok(())
    }
}

fn sample_target() -> FocusTarget {
    FocusTarget::new(
        WindowId::new("win-1").unwrap(),
        WorkspaceId::new("ws-core").unwrap(),
        TabId::new("tab-2").unwrap(),
        Some(ZellijPaneId::new("pane-42").unwrap()),
    )
}

#[test]
fn sanitize_strips_ansi_osc_controls_and_bidi_chars() {
    let raw_title =
        "\x1b[31mBuild\x1b[0m \x1b]7501;spoof\x07\u{202E}gninraw\u{2066}\u{200B}\r\nDone\x00\x7f";
    let clean_title = sanitize_title(raw_title);
    assert_eq!(clean_title, "Build gninraw Done");
    assert!(!clean_title.contains('\x1b'));
    assert!(!clean_title.contains('\u{202E}'));
    assert!(!clean_title.contains('\u{200B}'));
    assert!(!clean_title.contains('\n'));

    let raw_body = "\x1b[1;32mLine 1\x1b[0m\r\nLine\t2\x1b]0;hidden\x1b\\\u{FEFF}\u{200F}\x07\nLine 3\u{0085}tail";
    let clean_body = sanitize_body(raw_body);
    assert_eq!(clean_body, "Line 1\nLine 2\nLine 3tail");
}

#[test]
fn sanitize_truncates_utf8_char_boundaries_cleanly() {
    let emoji_title = "🚀".repeat(MAX_TITLE_CHARS + 25);
    let truncated_title = sanitize_title(&emoji_title);
    assert_eq!(truncated_title.chars().count(), MAX_TITLE_CHARS);
    assert!(truncated_title.ends_with('…'));

    let cjk_body = "漢".repeat(MAX_BODY_CHARS + 40);
    let truncated_body = sanitize_body(&cjk_body);
    assert_eq!(truncated_body.chars().count(), MAX_BODY_CHARS);
    assert!(truncated_body.ends_with('…'));

    let short = sanitize_label("ok", 10);
    assert_eq!(short, "ok");
}

#[test]
fn sni_tray_registers_and_tracks_live_inbox_badge_and_attention_status() {
    let transport = MockSniTransport::default();
    let mut controller = TrayController::new(transport);
    controller.register().unwrap();

    assert_eq!(controller.transport().registered.len(), 1);
    let initial = &controller.transport().registered[0];
    assert_eq!(initial.id, dbus_constants::SNI_ITEM_ID);
    assert_eq!(initial.menu_path, dbus_constants::DBUSMENU_OBJECT_PATH);
    assert_eq!(initial.status, TrayStatus::Active);
    assert!(initial.item_is_menu);
    assert_eq!(initial.overlay_icon_name, None);
    assert_eq!(initial.unread_count, 0);
    assert_eq!(initial.badge_label(), None);

    let target = sample_target();
    controller
        .push_inbox_entry(InboxEntry::new(
            "notif-1",
            "Cargo build finished",
            NotificationSource::Osc7501,
            NotificationUrgency::Normal,
            target.clone(),
        ))
        .unwrap();
    let snap = controller.snapshot();
    assert_eq!(snap.status, TrayStatus::Active);
    assert_eq!(snap.unread_count, 1);
    assert_eq!(snap.badge_label().as_deref(), Some("1"));
    assert!(snap.tooltip.body.contains("1 unread"));

    controller
        .push_inbox_entry(InboxEntry::new(
            "notif-2",
            "Approval needed",
            NotificationSource::Attention,
            NotificationUrgency::Critical,
            target,
        ))
        .unwrap();
    let snap = controller.snapshot();
    assert_eq!(snap.status, TrayStatus::NeedsAttention);
    assert_eq!(snap.unread_count, 2);
    assert_eq!(snap.attention_count, 1);
    assert_eq!(snap.badge_label().as_deref(), Some("2"));

    for idx in 3..=105 {
        controller
            .push_inbox_entry(InboxEntry::new(
                format!("notif-{idx}"),
                format!("Event {idx}"),
                NotificationSource::Osc7501,
                NotificationUrgency::Normal,
                sample_target(),
            ))
            .unwrap();
    }
    assert_eq!(controller.snapshot().unread_count, 105);
    assert_eq!(controller.snapshot().badge_label().as_deref(), Some("99+"));

    controller.clear_inbox().unwrap();
    assert_eq!(controller.snapshot().status, TrayStatus::Active);
    assert_eq!(controller.snapshot().overlay_icon_name, None);
    assert_eq!(controller.snapshot().unread_count, 0);
    assert_eq!(controller.snapshot().badge_label(), None);
}

#[test]
fn dbusmenu_tree_exposes_quick_actions_sessions_workspaces_and_dispatches_clicks() {
    let transport = MockSniTransport::default();
    let mut controller = TrayController::new(transport);
    controller.register().unwrap();
    let rev_initial = controller.menu().revision();

    controller
        .set_sessions(vec![
            SessionSummary::new("dev-main", "dev-main", 4, true),
            SessionSummary::new("ops-prod", "ops-prod", 2, false),
        ])
        .unwrap();
    controller
        .set_workspaces(vec![
            WorkspaceSummary::new("ws-core", "Core", true),
            WorkspaceSummary::new("ws-docs", "Docs", false),
        ])
        .unwrap();
    controller
        .push_inbox_entry(InboxEntry::new(
            "inbox-7",
            "\x1b[33mTests passed\x1b[0m",
            NotificationSource::Osc7501,
            NotificationUrgency::Normal,
            sample_target(),
        ))
        .unwrap();

    let menu = controller.menu();
    assert!(menu.revision() > rev_initial);

    let mut id_by_label: HashMap<String, i32> = HashMap::new();
    let mut separator_ids = Vec::new();
    for node in menu.flatten() {
        if node.item_type == MenuItemType::Separator {
            separator_ids.push(node.id);
        } else if !node.label.is_empty() {
            id_by_label.insert(node.label.clone(), node.id);
        }
    }

    let inbox_id = *id_by_label
        .get("Inbox (1)")
        .expect("Inbox quick action with badge count");
    let new_window_id = *id_by_label
        .get("New Window")
        .expect("New Window quick action");
    let session_id = *id_by_label
        .iter()
        .find(|(label, _)| label.contains("dev-main"))
        .expect("dev-main session entry")
        .1;
    let workspace_id = *id_by_label
        .iter()
        .find(|(label, _)| label.contains("Docs"))
        .expect("Docs workspace entry")
        .1;
    let inbox_entry_id = *id_by_label
        .iter()
        .find(|(label, _)| label.contains("Tests passed"))
        .expect("sanitized inbox entry")
        .1;

    assert_eq!(
        controller
            .handle_menu_event(inbox_id, MenuEventKind::Clicked)
            .unwrap(),
        Some(MenuCommand::OpenInbox)
    );
    assert_eq!(
        controller
            .handle_menu_event(new_window_id, MenuEventKind::Clicked)
            .unwrap(),
        Some(MenuCommand::NewWindow)
    );
    assert_eq!(
        controller
            .handle_menu_event(session_id, MenuEventKind::Clicked)
            .unwrap(),
        Some(MenuCommand::FocusSession {
            session_id: "dev-main".to_owned(),
        })
    );
    assert_eq!(
        controller
            .handle_menu_event(workspace_id, MenuEventKind::Clicked)
            .unwrap(),
        Some(MenuCommand::SwitchWorkspace {
            workspace_id: "ws-docs".to_owned(),
        })
    );
    assert_eq!(
        controller
            .handle_menu_event(inbox_entry_id, MenuEventKind::Clicked)
            .unwrap(),
        Some(MenuCommand::FocusInboxEntry {
            entry_id: "inbox-7".to_owned(),
            target: sample_target(),
        })
    );

    let sep_err = controller
        .handle_menu_event(separator_ids[0], MenuEventKind::Clicked)
        .unwrap_err();
    assert!(matches!(sep_err, TrayError::MenuItemNotActionable { .. }));

    let unknown_err = controller
        .handle_menu_event(99_999, MenuEventKind::Clicked)
        .unwrap_err();
    assert!(matches!(
        unknown_err,
        TrayError::UnknownMenuItem { id: 99_999 }
    ));
}

#[test]
fn notification_click_routes_to_originating_window_workspace_tab_and_pane() {
    let target = sample_target();
    let transport = MockNotificationTransport::default();
    let router = MockFocusRouter::with_target(&target);
    let mut dispatcher = NotificationDispatcher::new(transport, router);

    let req = NotificationRequest::new(
        NotificationSource::Osc7501,
        "\x1b[32mDeploy complete\x1b[0m",
        "Service \u{202E}ready\r\non staging",
        target.clone(),
    )
    .with_urgency(NotificationUrgency::Critical);

    let id = dispatcher.send(req).unwrap();
    assert_eq!(id, 1);

    let (_, payload) = &dispatcher.transport().sent[0];
    assert_eq!(payload.summary, "Deploy complete");
    assert_eq!(payload.body, "Service ready\non staging");
    assert_eq!(payload.hints.urgency, NotificationUrgency::Critical);
    assert!(
        payload
            .actions
            .windows(2)
            .any(|pair| pair == ["default", "Focus"])
    );
    assert!(
        payload
            .actions
            .windows(2)
            .any(|pair| pair == ["dismiss", "Dismiss"])
    );

    let outcome = dispatcher.handle_action_invoked(id, "default").unwrap();
    assert_eq!(outcome, ActionOutcome::Focused(target.clone()));
    assert_eq!(dispatcher.focus_router().focused, vec![target]);
    assert_eq!(dispatcher.active_count(), 0);
}

#[test]
fn notification_click_detects_stale_targets_at_every_level_and_cleans_up() {
    let target = sample_target();

    for stale_level in [
        TargetLevel::Window,
        TargetLevel::Workspace,
        TargetLevel::Tab,
        TargetLevel::ZellijPane,
    ] {
        let transport = MockNotificationTransport::default();
        let mut router = MockFocusRouter::with_target(&target);
        match stale_level {
            TargetLevel::Window => {
                router.windows.clear();
            }
            TargetLevel::Workspace => {
                router.workspaces.clear();
            }
            TargetLevel::Tab => {
                router.tabs.clear();
            }
            TargetLevel::ZellijPane => {
                router.panes.clear();
            }
        }
        let mut dispatcher = NotificationDispatcher::new(transport, router);
        let id = dispatcher
            .send(NotificationRequest::new(
                NotificationSource::Osc7501,
                "Finished",
                "Done",
                target.clone(),
            ))
            .unwrap();

        let err = dispatcher.handle_action_invoked(id, "default").unwrap_err();
        assert!(
            matches!(err, TrayError::StaleTarget { level, .. } if level == stale_level),
            "expected stale error for {stale_level:?}, got {err:?}"
        );
        assert!(dispatcher.focus_router().focused.is_empty());
        assert_eq!(dispatcher.active_count(), 0);
    }
}

#[test]
fn notification_dismiss_close_eviction_and_target_validation() {
    assert!(matches!(
        WindowId::new(""),
        Err(TrayError::InvalidIdentifier { .. })
    ));
    assert!(matches!(
        ZellijPaneId::new("pane\x07bad"),
        Err(TrayError::InvalidIdentifier { .. })
    ));

    let target = sample_target();
    let transport = MockNotificationTransport::default();
    let router = MockFocusRouter::with_target(&target);
    let mut dispatcher = NotificationDispatcher::with_capacity(transport, router, 2);

    let id1 = dispatcher
        .send(NotificationRequest::new(
            NotificationSource::Osc7501,
            "One",
            "Body 1",
            target.clone(),
        ))
        .unwrap();
    let id2 = dispatcher
        .send(NotificationRequest::new(
            NotificationSource::Osc7501,
            "Two",
            "Body 2",
            target.clone(),
        ))
        .unwrap();
    let id3 = dispatcher
        .send(NotificationRequest::new(
            NotificationSource::Osc7501,
            "Three",
            "Body 3",
            target.clone(),
        ))
        .unwrap();

    // Capacity is 2, so id1 was evicted and closed.
    assert_eq!(dispatcher.active_count(), 2);
    assert_eq!(dispatcher.transport().closed, vec![id1]);

    // Dismissing id2 closes it via transport.
    let dismissed = dispatcher.handle_action_invoked(id2, "dismiss").unwrap();
    assert_eq!(
        dismissed,
        ActionOutcome::Dismissed {
            notification_id: id2
        }
    );
    assert_eq!(dispatcher.transport().closed, vec![id1, id2]);

    // NotificationClosed removes id3 and returns its target.
    let closed_target = dispatcher.handle_notification_closed(id3, CloseReason::Expired);
    assert_eq!(closed_target, Some(target));
    assert_eq!(dispatcher.active_count(), 0);

    // Unknown action / unknown notification returns typed error.
    let unknown = dispatcher
        .handle_action_invoked(id3, "default")
        .unwrap_err();
    assert!(matches!(unknown, TrayError::UnknownNotification { id } if id == id3));
}

#[test]
fn notification_replace_close_for_target_and_unknown_action() {
    let target_a = sample_target();
    let target_b = FocusTarget::new(
        WindowId::new("win-2").unwrap(),
        WorkspaceId::new("ws-other").unwrap(),
        TabId::new("tab-1").unwrap(),
        None,
    );

    let transport = MockNotificationTransport::default();
    let mut router = MockFocusRouter::with_target(&target_a);
    router.add_target(&target_b);
    let mut dispatcher = NotificationDispatcher::new(transport, router);

    let id_a1 = dispatcher
        .send(NotificationRequest::new(
            NotificationSource::Osc7501,
            "Build 1",
            "Running",
            target_a.clone(),
        ))
        .unwrap();
    let id_a1_replaced = dispatcher
        .send(
            NotificationRequest::new(
                NotificationSource::Osc7501,
                "Build 1 updated",
                "Still running",
                target_a.clone(),
            )
            .with_replaces_id(id_a1)
            .with_category("transfer.complete")
            .with_expire_timeout_ms(5000),
        )
        .unwrap();
    assert_eq!(id_a1_replaced, id_a1);
    assert_eq!(dispatcher.active_count(), 1);

    let id_b = dispatcher
        .send(NotificationRequest::new(
            NotificationSource::System,
            "Other tab",
            "Notice",
            target_b,
        ))
        .unwrap();
    assert_eq!(dispatcher.active_count(), 2);

    let unknown_action = dispatcher.handle_action_invoked(id_b, "bogus").unwrap_err();
    assert!(matches!(
        unknown_action,
        TrayError::UnknownAction {
            notification_id,
            ..
        } if notification_id == id_b
    ));
    // Unknown action must not remove the tracked notification.
    assert_eq!(dispatcher.active_count(), 2);

    let closed_count = dispatcher.close_for_target(&target_a).unwrap();
    assert_eq!(closed_count, 1);
    assert_eq!(dispatcher.active_count(), 1);
    assert_eq!(dispatcher.transport().closed, vec![id_a1]);
}

#[test]
fn sni_dismiss_unregister_non_click_events_and_transport_error() {
    let transport = MockSniTransport {
        fail_next: true,
        ..Default::default()
    };
    let mut controller = TrayController::new(transport);
    assert!(matches!(
        controller.register(),
        Err(TrayError::Transport { .. })
    ));

    controller.register().unwrap();
    let target = sample_target();
    controller
        .push_inbox_entry(InboxEntry::new(
            "e-1",
            "First",
            NotificationSource::Osc7501,
            NotificationUrgency::Normal,
            target,
        ))
        .unwrap();
    assert!(controller.dismiss_inbox_entry("e-1").unwrap());
    assert!(!controller.dismiss_inbox_entry("e-1").unwrap());
    assert_eq!(controller.snapshot().unread_count, 0);
    assert_eq!(controller.snapshot().status.as_dbus_str(), "Active");

    // Non-click events on valid nodes return Ok(None).
    assert_eq!(
        controller
            .handle_menu_event(ourio_tray::MENU_ID_INBOX, MenuEventKind::Hovered)
            .unwrap(),
        None
    );

    controller.unregister().unwrap();
    assert_eq!(controller.transport().unregistered_count, 1);
    // Second unregister is a no-op.
    controller.unregister().unwrap();
    assert_eq!(controller.transport().unregistered_count, 1);
}

#[test]
fn sanitize_c1_csi_unicode_tags_and_truncate_edges() {
    let input = "\u{009B}31mRed\u{009B}0m \u{E0001}\u{E0041}ok\u{00AD}ay";
    assert_eq!(sanitize_title(input), "Red okay");
    assert_eq!(ourio_tray::truncate_chars("abc", 0), "");
    assert_eq!(ourio_tray::truncate_chars("abc", 1), "…");
    assert_eq!(ourio_tray::truncate_chars("abc", 3), "abc");
    assert_eq!(CloseReason::from_dbus_code(1), CloseReason::Expired);
    assert_eq!(CloseReason::from_dbus_code(2), CloseReason::DismissedByUser);
    assert_eq!(CloseReason::from_dbus_code(3), CloseReason::ClosedByCall);
    assert_eq!(CloseReason::from_dbus_code(99), CloseReason::Undefined);
    assert_eq!(MenuItemType::Standard.as_dbus_str(), "standard");
    assert_eq!(MenuItemType::Separator.as_dbus_str(), "separator");
    assert_eq!(NotificationUrgency::Critical.as_dbus_byte(), 2);
}
