//! Integration tests for `ourio-switcher` (Ourio #11 & #12).

use std::sync::Arc;
use std::thread;

use ourio_switcher::{
    AttentionCounts, OverviewAction, OverviewKey, PickerAdapter, PickerExecutionPlan,
    PickerMode, PickerWorkflow, SessionLifecycle, SessionSnapshot, SidebarMode,
    SidebarState, SwitcherError, SwitcherEvent, SwitcherEventChannel, SwitcherSnapshot,
    WorkspaceOverview, WorkspaceSnapshot, sanitize_label,
};
use ourio_workspace::{
    Workspace, WorkspaceAppearance, WorkspaceId, WorkspaceLayout, WorkspaceRegistry,
};

fn build_sample_registry() -> WorkspaceRegistry {
    let mut reg = WorkspaceRegistry::new();
    let w1 = Workspace::new(WorkspaceId::new("work").unwrap(), "Work Main")
        .unwrap()
        .with_appearance(WorkspaceAppearance {
            icon: Some("briefcase".to_owned()),
            accent_color: Some("#3b82f6".to_owned()),
            theme: Some("ouro-dark".to_owned()),
        })
        .unwrap()
        .with_layout(WorkspaceLayout {
            zellij_session: Some("work-main".to_owned()),
            ..WorkspaceLayout::default()
        })
        .unwrap();
    let w2 = Workspace::new(WorkspaceId::new("cafe").unwrap(), "Café Ops")
        .unwrap()
        .with_layout(WorkspaceLayout {
            zellij_session: Some("cafe-ops".to_owned()),
            ..WorkspaceLayout::default()
        })
        .unwrap();
    let w3 = Workspace::new(WorkspaceId::new("scratch").unwrap(), "Scratchpad").unwrap();

    reg.create(w1).unwrap();
    reg.create(w2).unwrap();
    reg.create(w3).unwrap();
    reg
}

fn build_sample_sessions() -> Vec<SessionSnapshot> {
    vec![
        SessionSnapshot::new(
            "work-main",
            SessionLifecycle::Current,
            vec!["editor".to_owned(), "logs".to_owned()],
            Some(WorkspaceId::new("work").unwrap()),
            AttentionCounts {
                unread_bell: 1,
                active_progress: 0,
                error_count: 0,
            },
        ),
        SessionSnapshot::new(
            "cafe-ops",
            SessionLifecycle::Running,
            vec!["deploy".to_owned()],
            Some(WorkspaceId::new("cafe").unwrap()),
            AttentionCounts {
                unread_bell: 0,
                active_progress: 2,
                error_count: 1,
            },
        ),
        SessionSnapshot::new(
            "old-release",
            SessionLifecycle::Exited,
            vec![],
            None,
            AttentionCounts::default(),
        ),
    ]
}

fn build_sample_snapshot() -> SwitcherSnapshot {
    let reg = build_sample_registry();
    let sessions = build_sample_sessions();
    SwitcherSnapshot::from_registry(
        1,
        &reg,
        sessions,
        Some(WorkspaceId::new("work").unwrap()),
        Some("work-main".to_owned()),
    )
}

#[test]
fn sidebar_mode_toggle_and_counts_and_attention_badges() {
    let mut sidebar = SidebarState::new(SidebarMode::Expanded);
    assert_eq!(sidebar.mode(), SidebarMode::Expanded);
    assert_eq!(sidebar.toggle(), SidebarMode::Compact);
    assert_eq!(sidebar.toggle(), SidebarMode::Expanded);

    sidebar.set_mode(SidebarMode::Hidden);
    assert_eq!(sidebar.mode(), SidebarMode::Hidden);
    assert_eq!(sidebar.toggle(), SidebarMode::Expanded);

    let snapshot = build_sample_snapshot();
    sidebar.apply_snapshot(snapshot);

    let summary = sidebar.summary();
    assert_eq!(summary.workspace_count, 3);
    assert_eq!(summary.session_count, 3);
    assert_eq!(summary.running_session_count, 2);
    assert_eq!(summary.exited_session_count, 1);
    assert_eq!(summary.total_tab_count, 3);
    assert_eq!(summary.total_attention.unread_bell, 1);
    assert_eq!(summary.total_attention.active_progress, 2);
    assert_eq!(summary.total_attention.error_count, 1);
    assert_eq!(summary.total_attention.total(), 4);

    assert_eq!(
        sidebar.active_workspace().map(WorkspaceId::as_str),
        Some("work")
    );
    assert_eq!(sidebar.active_session(), Some("work-main"));

    let entries = sidebar.entries();
    assert_eq!(entries.len(), 3);
    assert!(entries[0].is_active);
    assert_eq!(entries[0].attention.unread_bell, 1);
    assert!(!entries[1].is_active);
    assert_eq!(entries[1].attention.error_count, 1);
    assert_eq!(entries[1].attention.active_progress, 2);
}

#[test]
fn bounded_nonblocking_channel_backpressure_and_drain() {
    assert!(matches!(
        SwitcherEventChannel::bounded(0),
        Err(SwitcherError::InvalidChannelCapacity)
    ));

    let (tx, rx) = SwitcherEventChannel::bounded(2).unwrap();
    let snap1 = build_sample_snapshot();
    let mut snap2 = build_sample_snapshot();
    snap2.revision = 2;
    let mut snap3 = build_sample_snapshot();
    snap3.revision = 3;

    tx.try_send(SwitcherEvent::Snapshot(snap1)).unwrap();
    tx.try_send(SwitcherEvent::Snapshot(snap2)).unwrap();
    let err = tx.try_send(SwitcherEvent::Snapshot(snap3)).unwrap_err();
    assert!(matches!(err, SwitcherError::ChannelFull { capacity: 2 }));
    assert_eq!(tx.dropped_count(), 1);

    let mut sidebar = SidebarState::new(SidebarMode::Expanded);
    let applied = sidebar.drain_channel(&rx);
    assert_eq!(applied, 2);
    assert_eq!(sidebar.snapshot_revision(), 2);
    assert_eq!(sidebar.drain_channel(&rx), 0);

    // Background producer never blocks render thread.
    let tx_bg = Arc::new(tx);
    let tx_clone = Arc::clone(&tx_bg);
    let handle = thread::spawn(move || {
        for rev in 10..20u64 {
            let _ = tx_clone.try_send(SwitcherEvent::ActiveChanged {
                workspace_id: Some(WorkspaceId::new("cafe").unwrap()),
                session_name: Some(format!("s-{rev}")),
            });
        }
    });
    handle.join().unwrap();
    let drained = sidebar.drain_channel(&rx);
    assert!(drained <= 2);
    assert_eq!(
        sidebar.active_workspace().map(WorkspaceId::as_str),
        Some("cafe")
    );
}

#[test]
fn overview_unicode_case_insensitive_fuzzy_filtering_and_navigation() {
    let snapshot = build_sample_snapshot();
    let mut overview = WorkspaceOverview::from_snapshot(&snapshot);

    // 3 workspaces + 3 sessions = 6 items
    assert_eq!(overview.filtered_items().len(), 6);
    assert_eq!(overview.selected_index(), Some(0));

    // Unicode case-insensitive fuzzy query matching "Café Ops"
    overview.set_filter_query("CAFÉ");
    assert_eq!(overview.filtered_items().len(), 1);
    assert_eq!(overview.filtered_items()[0].label, "Café Ops");
    assert_eq!(
        overview.handle_key(OverviewKey::Confirm),
        OverviewAction::SwitchWorkspace(WorkspaceId::new("cafe").unwrap())
    );

    // Subsequence fuzzy match
    overview.set_filter_query("olrel");
    assert_eq!(overview.filtered_items().len(), 1);
    assert_eq!(overview.filtered_items()[0].label, "old-release");
    assert_eq!(
        overview.handle_key(OverviewKey::Confirm),
        OverviewAction::ResurrectSession("old-release".to_owned())
    );

    // Clear filter and navigate with keyboard + NextAttention
    overview.clear_filter();
    assert_eq!(overview.filtered_items().len(), 6);
    overview.handle_key(OverviewKey::SelectIndex(0));
    overview.handle_key(OverviewKey::MoveDown);
    assert_eq!(overview.selected_index(), Some(1));
    overview.handle_key(OverviewKey::MoveUp);
    assert_eq!(overview.selected_index(), Some(0));

    // NextAttention jumps to next item with unread bell / progress / error
    overview.handle_key(OverviewKey::NextAttention);
    let selected = overview.selected_item().unwrap();
    assert!(selected.attention.has_attention());

    assert_eq!(
        overview.handle_key(OverviewKey::Cancel),
        OverviewAction::Dismissed
    );
}

#[test]
fn sanitizer_strips_ecma48_c1_bidi_and_zero_width_controls() {
    let malicious = "\x1b[31;1mWork\x1b[0m\x1b]0;pwn\x07\u{009B}32m\u{202E}Ops\u{200B}\u{FEFF}\u{2066}Tab\u{2069}\r\n";
    let clean = sanitize_label(malicious);
    assert_eq!(clean, "WorkOpsTab");

    let ws_snap = WorkspaceSnapshot::new(
        WorkspaceId::new("sec").unwrap(),
        "\x1b[33mSec\u{202E}ure\u{200D}",
        Some("\x1b]8;;https://evil\x07shield"),
        Some("#10b981".to_owned()),
        Some("sec-sess".to_owned()),
        1,
        AttentionCounts::default(),
    );
    assert_eq!(ws_snap.display_name, "Secure");
    assert_eq!(ws_snap.icon.as_deref(), Some("shield"));

    let sess_snap = SessionSnapshot::new(
        "sec-sess",
        SessionLifecycle::Running,
        vec!["\u{009D}0;evil\u{009C}shell\u{200C}".to_owned()],
        None,
        AttentionCounts::default(),
    );
    assert_eq!(sess_snap.tab_labels, vec!["shell".to_owned()]);
}

#[test]
fn picker_adapter_supports_native_and_standalone_cli_workflows() {
    let reg = build_sample_registry();
    let raw_zellij = "\
\x1b[32mold-release\x1b[0m [Created 4d ago] (EXITED - attach to resurrect)
work-main [Created 5m ago] (current)
cafe-ops [Created 1m ago]
--evil [Created 1s ago]
";
    let parsed = PickerAdapter::parse_zellij_sessions(raw_zellij);
    assert_eq!(parsed.len(), 3);
    assert_eq!(parsed[0].name, "work-main");
    assert_eq!(parsed[0].lifecycle, SessionLifecycle::Current);
    assert_eq!(parsed[1].name, "cafe-ops");
    assert_eq!(parsed[1].lifecycle, SessionLifecycle::Running);
    assert_eq!(parsed[2].name, "old-release");
    assert_eq!(parsed[2].lifecycle, SessionLifecycle::Exited);

    // NativeSwitcher mode
    let mut native = PickerAdapter::new(PickerMode::NativeSwitcher);
    native.sync_from_registry_and_sessions(
        &reg,
        parsed.clone(),
        Some(WorkspaceId::new("work").unwrap()),
        Some("work-main".to_owned()),
    );

    let ws_plan = native
        .plan_workflow(&PickerWorkflow::SwitchWorkspace {
            workspace_id: WorkspaceId::new("cafe").unwrap(),
        })
        .unwrap();
    assert_eq!(
        ws_plan,
        PickerExecutionPlan::NativeWorkspaceSwitch {
            workspace_id: WorkspaceId::new("cafe").unwrap(),
            bound_session: Some("cafe-ops".to_owned()),
        }
    );

    // StandaloneCli mode uses the exact same discovery & workflow model
    let mut cli = PickerAdapter::new(PickerMode::StandaloneCli);
    cli.sync_from_registry_and_sessions(
        &reg,
        parsed,
        Some(WorkspaceId::new("work").unwrap()),
        Some("work-main".to_owned()),
    );

    let cli_ws_plan = cli
        .plan_workflow(&PickerWorkflow::SwitchWorkspace {
            workspace_id: WorkspaceId::new("cafe").unwrap(),
        })
        .unwrap();
    assert!(matches!(
        cli_ws_plan,
        PickerExecutionPlan::SpawnCommand(ref spec)
            if spec.program == "zellij"
                && spec.args == vec!["attach", "--create", "cafe-ops", "options", "--on-force-close", "detach"]
    ));

    let attach = cli
        .plan_workflow(&PickerWorkflow::AttachSession {
            session: "work-main".to_owned(),
        })
        .unwrap();
    assert!(matches!(
        attach,
        PickerExecutionPlan::SpawnCommand(ref spec)
            if spec.args == vec!["attach", "work-main", "options", "--on-force-close", "detach"]
    ));

    let create = cli
        .plan_workflow(&PickerWorkflow::CreateSession {
            name: Some("dev-2".to_owned()),
            workspace_id: None,
        })
        .unwrap();
    assert!(matches!(
        create,
        PickerExecutionPlan::SpawnCommand(ref spec)
            if spec.args == vec!["attach", "--create", "dev-2", "options", "--on-force-close", "detach"]
    ));

    let kill = cli
        .plan_workflow(&PickerWorkflow::KillSession {
            session: "old-release".to_owned(),
        })
        .unwrap();
    assert!(matches!(
        kill,
        PickerExecutionPlan::SpawnCommand(ref spec)
            if spec.args == vec!["delete-session", "--force", "old-release"]
    ));

    let resurrect = cli
        .plan_workflow(&PickerWorkflow::ResurrectSession {
            session: "old-release".to_owned(),
        })
        .unwrap();
    assert!(matches!(
        resurrect,
        PickerExecutionPlan::SpawnCommand(ref spec)
            if spec.args == vec!["attach", "old-release", "options", "--on-force-close", "detach"]
    ));

    let shell = cli.plan_workflow(&PickerWorkflow::OpenPlainShell).unwrap();
    assert_eq!(shell, PickerExecutionPlan::ExecPlainShell);

    // Invalid session name rejected
    assert!(matches!(
        cli.plan_workflow(&PickerWorkflow::KillSession {
            session: "--bad".to_owned(),
        }),
        Err(SwitcherError::InvalidSessionName { .. })
    ));

    // CLI text rendering stays within width/height and has no escape codes
    let lines = cli.render_cli_lines(40, 10);
    assert!(!lines.is_empty());
    assert!(lines.len() <= 10);
    assert!(
        lines
            .iter()
            .all(|l| l.chars().count() <= 40 && !l.contains('\x1b'))
    );
}

#[test]
fn f1_f3_parse_zellij_sessions_strips_multiline_osc_and_requires_created_metadata() {
    let raw = "\
good-a [Created 2m ago] (current)
\x1b]0;injected-title
spoofed-session [Created 1s ago]
\x07\x1bP1$r
spoofed-dcs [Created 1s ago]
\x1b\\Error: zellij socket permission denied
warning no metadata here
good-b [Created 5s ago]
";
    let parsed = PickerAdapter::parse_zellij_sessions(raw);
    let names: Vec<&str> = parsed.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["good-a", "good-b"]);
}

#[test]
fn f2_plan_workflow_validates_native_bound_session_and_create_workspace_id() {
    let mut adapter = PickerAdapter::new(PickerMode::NativeSwitcher);
    let mut snapshot = build_sample_snapshot();
    snapshot.workspaces.push(WorkspaceSnapshot::new(
        WorkspaceId::new("bad-ws").unwrap(),
        "Bad WS",
        None,
        None,
        Some("--evil-flag".to_owned()),
        0,
        AttentionCounts::default(),
    ));
    snapshot.workspaces.push(WorkspaceSnapshot::new(
        WorkspaceId::new("opt-ws").unwrap(),
        "Opt WS",
        None,
        None,
        Some("options".to_owned()),
        0,
        AttentionCounts::default(),
    ));
    adapter.sidebar_mut().apply_snapshot(snapshot);

    // NativeSwitcher must reject invalid bound_session
    assert!(matches!(
        adapter.plan_workflow(&PickerWorkflow::SwitchWorkspace {
            workspace_id: WorkspaceId::new("bad-ws").unwrap(),
        }),
        Err(SwitcherError::InvalidSessionName { .. })
    ));
    assert!(matches!(
        adapter.plan_workflow(&PickerWorkflow::SwitchWorkspace {
            workspace_id: WorkspaceId::new("opt-ws").unwrap(),
        }),
        Err(SwitcherError::InvalidSessionName { .. })
    ));

    // CreateSession must reject unknown workspace_id
    let missing = WorkspaceId::new("does-not-exist").unwrap();
    assert_eq!(
        adapter.plan_workflow(&PickerWorkflow::CreateSession {
            name: Some("fresh".to_owned()),
            workspace_id: Some(missing.clone()),
        }),
        Err(SwitcherError::WorkspaceNotFound { id: missing })
    );
    // CreateSession succeeds when workspace_id exists
    assert!(
        adapter
            .plan_workflow(&PickerWorkflow::CreateSession {
                name: Some("fresh".to_owned()),
                workspace_id: Some(WorkspaceId::new("work").unwrap()),
            })
            .is_ok()
    );
}

#[test]
fn f4_sidebar_attention_reaggregates_unlinked_summary_and_running_session_count() {
    let mut sidebar = SidebarState::new(SidebarMode::Expanded);
    let mut snapshot = build_sample_snapshot();
    // Add an exited session linked to "work" and attention on unlinked "scratch"
    snapshot.sessions.push(SessionSnapshot::new(
        "work-old",
        SessionLifecycle::Exited,
        vec![],
        Some(WorkspaceId::new("work").unwrap()),
        AttentionCounts {
            unread_bell: 0,
            active_progress: 0,
            error_count: 1,
        },
    ));
    for ws in &mut snapshot.workspaces {
        if ws.id.as_str() == "scratch" {
            ws.tab_count = 2;
            ws.attention = AttentionCounts {
                unread_bell: 3,
                active_progress: 0,
                error_count: 0,
            };
        }
    }
    sidebar.apply_snapshot(snapshot);

    // Exited session linked to "work" must not inflate running session_count
    let work_entry = sidebar
        .entries()
        .into_iter()
        .find(|e| e.workspace_id.as_str() == "work")
        .unwrap();
    assert_eq!(work_entry.session_count, 1);

    // Unlinked "scratch" tabs (2) and attention (3 bells) must be included in summary
    // alongside linked sessions (work-main: 2 tabs, 1 bell; cafe-ops: 1 tab, 2 prog, 1 err; work-old: 0 tabs, 1 err)
    let summary = sidebar.summary();
    assert_eq!(summary.total_tab_count, 5);
    assert_eq!(summary.total_attention.unread_bell, 4);
    assert_eq!(summary.total_attention.active_progress, 2);
    assert_eq!(summary.total_attention.error_count, 2);

    // AttentionUpdated for session "work-main" must re-aggregate linked workspace "work"
    // (work-main updated to bell=4 + work-old error=1 => bell=4, error=1)
    sidebar.apply_event(SwitcherEvent::AttentionUpdated {
        workspace_id: None,
        session_name: Some("work-main".to_owned()),
        attention: AttentionCounts {
            unread_bell: 4,
            active_progress: 0,
            error_count: 0,
        },
    });
    let work_attn = sidebar.attention_for_workspace(&WorkspaceId::new("work").unwrap());
    assert_eq!(work_attn.unread_bell, 4);
    assert_eq!(work_attn.error_count, 1);
}

#[test]
fn f5_overview_selection_reset_identity_preservation_and_zero_cli_bounds() {
    let snapshot = build_sample_snapshot();
    let mut overview = WorkspaceOverview::from_snapshot(&snapshot);

    // Select item index 2 ("Scratchpad")
    overview.select_index(2).unwrap();
    assert_eq!(overview.selected_item().unwrap().label, "Scratchpad");

    // set_filter_query resets selection to Some(0) even when multiple items match
    overview.set_filter_query("a");
    assert!(overview.filtered_items().len() >= 2);
    assert_eq!(overview.selected_index(), Some(0));

    // Move down to index 1, then clear_filter must reset selection to Some(0)
    overview.handle_key(OverviewKey::MoveDown);
    assert_eq!(overview.selected_index(), Some(1));
    overview.clear_filter();
    assert_eq!(overview.selected_index(), Some(0));

    // Select "Café Ops" (index 1), then prepend a new workspace in a fresh snapshot:
    // update_snapshot must preserve "Café Ops" identity at its new index (2).
    overview.select_index(1).unwrap();
    assert_eq!(overview.selected_item().unwrap().label, "Café Ops");
    let mut updated = build_sample_snapshot();
    updated.workspaces.insert(
        0,
        WorkspaceSnapshot::new(
            WorkspaceId::new("alpha").unwrap(),
            "Alpha",
            None,
            None,
            None,
            0,
            AttentionCounts::default(),
        ),
    );
    overview.update_snapshot(&updated);
    assert_eq!(overview.selected_index(), Some(2));
    assert_eq!(overview.selected_item().unwrap().label, "Café Ops");

    // Zero width or height in render_cli_lines returns empty Vec
    let adapter = PickerAdapter::new(PickerMode::StandaloneCli);
    assert!(adapter.render_cli_lines(0, 10).is_empty());
    assert!(adapter.render_cli_lines(40, 0).is_empty());
    assert!(adapter.render_cli_lines(0, 0).is_empty());
}

#[test]
fn f6_channel_drain_pending_caps_to_capacity_under_concurrent_producer() {
    let (tx, rx) = SwitcherEventChannel::bounded(3).unwrap();
    tx.try_send(SwitcherEvent::discovery_error("e1")).unwrap();
    tx.try_send(SwitcherEvent::discovery_error("e2")).unwrap();
    tx.try_send(SwitcherEvent::discovery_error("e3")).unwrap();

    // Even if another thread continuously pushes while draining, one drain_pending()
    // call never returns more than capacity (3) events.
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_bg = Arc::clone(&stop);
    let handle = thread::spawn(move || {
        while !stop_bg.load(std::sync::atomic::Ordering::Relaxed) {
            let _ = tx.try_send(SwitcherEvent::discovery_error("flood"));
        }
    });

    for _ in 0..20 {
        let batch = rx.drain_pending();
        assert!(batch.len() <= 3, "drained {} > capacity 3", batch.len());
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    handle.join().unwrap();
}

#[test]
fn f8_fuzzy_excludes_boilerplate_subtitle_and_sanitizes_accent_color() {
    let snapshot = build_sample_snapshot();
    let mut overview = WorkspaceOverview::from_snapshot(&snapshot);

    // Querying "workspace" or "session" must not match items solely via boilerplate subtitle prefix
    overview.set_filter_query("workspace");
    assert!(
        overview.filtered_items().is_empty(),
        "unexpected boilerplate matches: {:?}",
        overview.filtered_items()
    );
    overview.set_filter_query("session");
    assert!(
        overview.filtered_items().is_empty(),
        "unexpected boilerplate matches: {:?}",
        overview.filtered_items()
    );

    // accent_color must be sanitized in WorkspaceSnapshot::new
    let ws = WorkspaceSnapshot::new(
        WorkspaceId::new("color").unwrap(),
        "Color",
        None,
        Some("\x1b[31m#ff0000\x1b[0m\u{202E}".to_owned()),
        None,
        0,
        AttentionCounts::default(),
    );
    assert_eq!(ws.accent_color.as_deref(), Some("#ff0000"));
}

#[test]
fn f7_picker_adapter_apply_event_and_drain_channel_updates_both_sidebar_and_overview() {
    let mut adapter = PickerAdapter::new(PickerMode::NativeSwitcher);
    let snapshot = build_sample_snapshot();

    // apply_event(Snapshot) updates both sidebar and overview
    adapter.apply_event(SwitcherEvent::Snapshot(snapshot));
    assert_eq!(adapter.sidebar().snapshot_revision(), 1);
    assert_eq!(adapter.overview().filtered_items().len(), 6);

    // drain_channel applies batched events and refreshes both sidebar and overview
    let (tx, rx) = SwitcherEventChannel::bounded(4).unwrap();
    tx.try_send(SwitcherEvent::AttentionUpdated {
        workspace_id: None,
        session_name: Some("work-main".to_owned()),
        attention: AttentionCounts {
            unread_bell: 5,
            active_progress: 0,
            error_count: 0,
        },
    })
    .unwrap();
    tx.try_send(SwitcherEvent::ActiveChanged {
        workspace_id: Some(WorkspaceId::new("cafe").unwrap()),
        session_name: Some("cafe-ops".to_owned()),
    })
    .unwrap();

    let applied = adapter.drain_channel(&rx);
    assert_eq!(applied, 2);
    assert_eq!(
        adapter
            .sidebar()
            .active_workspace()
            .map(WorkspaceId::as_str),
        Some("cafe")
    );
    assert_eq!(
        adapter
            .sidebar()
            .attention_for_workspace(&WorkspaceId::new("work").unwrap())
            .unread_bell,
        5
    );
    let overview_work = adapter
        .overview()
        .filtered_items()
        .iter()
        .find(|item| item.label == "Work Main")
        .unwrap();
    assert_eq!(overview_work.attention.unread_bell, 5);
    let overview_cafe = adapter
        .overview()
        .filtered_items()
        .iter()
        .find(|item| item.label == "Café Ops")
        .unwrap();
    assert!(overview_cafe.is_active);
}

#[test]
fn r2_f1_parse_zellij_sessions_preserves_newline_after_truncated_csi_c1_and_nf() {
    let truncated_csi = PickerAdapter::parse_zellij_sessions(
        "spoof \x1b[\nx [Created 5m ago] (EXITED)\n",
    );
    assert_eq!(truncated_csi.len(), 1);
    assert_eq!(truncated_csi[0].name, "x");
    assert_eq!(truncated_csi[0].lifecycle, SessionLifecycle::Exited);

    let truncated_c1_csi = PickerAdapter::parse_zellij_sessions(
        "spoof \u{009B}\nx [Created 5m ago] (EXITED)\n",
    );
    assert_eq!(truncated_c1_csi.len(), 1);
    assert_eq!(truncated_c1_csi[0].name, "x");
    assert_eq!(truncated_c1_csi[0].lifecycle, SessionLifecycle::Exited);

    let truncated_nf = PickerAdapter::parse_zellij_sessions(
        "spoof \x1b(\nx [Created 5m ago] (EXITED)\n",
    );
    assert_eq!(truncated_nf.len(), 1);
    assert_eq!(truncated_nf[0].name, "x");
    assert_eq!(truncated_nf[0].lifecycle, SessionLifecycle::Exited);

    let error_prefix_csi = PickerAdapter::parse_zellij_sessions(
        "Error\x1b[31\nwork-main [Created 5m ago] (current)\n",
    );
    assert_eq!(error_prefix_csi.len(), 1);
    assert_eq!(error_prefix_csi[0].name, "work-main");
    assert_eq!(error_prefix_csi[0].lifecycle, SessionLifecycle::Current);
}

#[test]
fn r2_s1_confirm_selection_keeps_overview_is_active_synchronized_with_sidebar() {
    let reg = build_sample_registry();
    let sessions = build_sample_sessions();
    let mut adapter = PickerAdapter::new(PickerMode::NativeSwitcher);
    adapter.sync_from_registry_and_sessions(
        &reg,
        sessions,
        Some(WorkspaceId::new("work").unwrap()),
        Some("work-main".to_owned()),
    );

    // Confirm workspace "Café Ops" (index 1)
    adapter.overview_mut().select_index(1).unwrap();
    let wf = adapter.confirm_selection();
    assert_eq!(
        wf,
        Some(PickerWorkflow::SwitchWorkspace {
            workspace_id: WorkspaceId::new("cafe").unwrap(),
        })
    );
    assert_eq!(
        adapter
            .sidebar()
            .active_workspace()
            .map(WorkspaceId::as_str),
        Some("cafe")
    );
    let cafe_ws = adapter
        .overview()
        .filtered_items()
        .iter()
        .find(|item| item.label == "Café Ops")
        .unwrap();
    let work_ws = adapter
        .overview()
        .filtered_items()
        .iter()
        .find(|item| item.label == "Work Main")
        .unwrap();
    assert!(cafe_ws.is_active);
    assert!(!work_ws.is_active);

    // Confirm session "cafe-ops" (index 4: 3 workspaces + work-main + cafe-ops)
    adapter.overview_mut().select_index(4).unwrap();
    let sess_wf = adapter.confirm_selection();
    assert_eq!(
        sess_wf,
        Some(PickerWorkflow::AttachSession {
            session: "cafe-ops".to_owned(),
        })
    );
    assert_eq!(adapter.sidebar().active_session(), Some("cafe-ops"));
    let cafe_sess = adapter
        .overview()
        .filtered_items()
        .iter()
        .find(|item| item.label == "cafe-ops")
        .unwrap();
    assert!(cafe_sess.is_active);
}
