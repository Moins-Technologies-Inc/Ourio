//! Integration tests for the Linux OuroSearch runner provider and privacy filters.

use ourio_runner::{
    OuroSearchProvider, RecentCommandRecord, RunnerActivation, RunnerIndexSnapshot,
    RunnerPrivacyConfig, RunnerQueryRequest, RunnerQueryResponse, RunnerResultKind, TabRecord,
    WorkspaceRecord, ZellijSessionRecord, sanitize_subtitle, sanitize_title,
};

fn sample_snapshot() -> RunnerIndexSnapshot {
    RunnerIndexSnapshot {
        workspaces: vec![
            WorkspaceRecord {
                id: "ws-core".to_owned(),
                title: "Core Platform".to_owned(),
                subtitle: Some("Rust workspace".to_owned()),
                cwd_label: Some("projects/core".to_owned()),
                active: true,
                tab_count: 3,
            },
            WorkspaceRecord {
                id: "ws-private".to_owned(),
                title: "Private Vault".to_owned(),
                subtitle: Some("Sensitive ops".to_owned()),
                cwd_label: Some("projects/private".to_owned()),
                active: false,
                tab_count: 1,
            },
        ],
        zellij_sessions: vec![
            ZellijSessionRecord {
                name: "core-dev".to_owned(),
                workspace_id: Some("ws-core".to_owned()),
                pane_count: 4,
                attached: true,
                exited: false,
            },
            ZellijSessionRecord {
                name: "private-ops".to_owned(),
                workspace_id: Some("ws-private".to_owned()),
                pane_count: 2,
                attached: false,
                exited: false,
            },
        ],
        tabs: vec![
            TabRecord {
                id: "tab-build".to_owned(),
                workspace_id: "ws-core".to_owned(),
                title: "\x1b[31mBuild\x1b[0m \u{202E}Watcher\u{0085}Runner".to_owned(),
                pane_id: Some("pane-1".to_owned()),
                active: true,
            },
            TabRecord {
                id: "tab-incog".to_owned(),
                workspace_id: "ws-core".to_owned(),
                title: "Incognito Shell".to_owned(),
                pane_id: Some("pane-incog".to_owned()),
                active: false,
            },
            TabRecord {
                id: "tab-priv".to_owned(),
                workspace_id: "ws-private".to_owned(),
                title: "Private Tab".to_owned(),
                pane_id: Some("pane-priv".to_owned()),
                active: false,
            },
        ],
        recent_commands: vec![
            RecentCommandRecord {
                id: "cmd-1".to_owned(),
                command: "cargo test --workspace".to_owned(),
                workspace_id: Some("ws-core".to_owned()),
                pane_id: Some("pane-1".to_owned()),
                exit_code: Some(0),
                timestamp_secs: 1_700_000_100,
                incognito: false,
            },
            RecentCommandRecord {
                id: "cmd-2".to_owned(),
                command: "cargo clippy --all-targets".to_owned(),
                workspace_id: Some("ws-core".to_owned()),
                pane_id: Some("pane-incog".to_owned()),
                exit_code: Some(0),
                timestamp_secs: 1_700_000_200,
                incognito: false,
            },
            RecentCommandRecord {
                id: "cmd-3".to_owned(),
                command: "git status".to_owned(),
                workspace_id: Some("ws-core".to_owned()),
                pane_id: Some("pane-1".to_owned()),
                exit_code: Some(0),
                timestamp_secs: 1_700_000_300,
                incognito: true,
            },
            RecentCommandRecord {
                id: "cmd-4".to_owned(),
                command: "export DEMO_PASSWORD=not-for-search".to_owned(),
                workspace_id: Some("ws-core".to_owned()),
                pane_id: Some("pane-1".to_owned()),
                exit_code: Some(0),
                timestamp_secs: 1_700_000_400,
                incognito: false,
            },
            RecentCommandRecord {
                id: "cmd-5".to_owned(),
                command: "curl -H 'Authorization: Bearer xyz123' https://example.invalid"
                    .to_owned(),
                workspace_id: Some("ws-core".to_owned()),
                pane_id: Some("pane-1".to_owned()),
                exit_code: Some(0),
                timestamp_secs: 1_700_000_500,
                incognito: false,
            },
            RecentCommandRecord {
                id: "cmd-6".to_owned(),
                command: "vault read internal/path".to_owned(),
                workspace_id: Some("ws-core".to_owned()),
                pane_id: Some("pane-1".to_owned()),
                exit_code: Some(0),
                timestamp_secs: 1_700_000_600,
                incognito: false,
            },
            RecentCommandRecord {
                id: "cmd-7".to_owned(),
                command: "ls -la".to_owned(),
                workspace_id: Some("ws-private".to_owned()),
                pane_id: Some("pane-priv".to_owned()),
                exit_code: Some(0),
                timestamp_secs: 1_700_000_700,
                incognito: false,
            },
        ],
    }
}

#[test]
fn recent_commands_are_excluded_by_default() {
    let privacy = RunnerPrivacyConfig::default();
    assert!(!privacy.include_recent_commands);

    let provider = OuroSearchProvider::with_snapshot(privacy, sample_snapshot());
    let results = provider.search("cargo", 20);
    assert!(
        results
            .iter()
            .all(|r| r.kind != RunnerResultKind::RecentCommand),
        "recent commands must not appear when include_recent_commands is false"
    );
}

#[test]
fn privacy_filters_block_excluded_workspaces_incognito_patterns_and_secrets() {
    let privacy = RunnerPrivacyConfig {
        include_recent_commands: true,
        excluded_workspaces: vec!["ws-private".to_owned()],
        incognito_panes: vec!["pane-incog".to_owned()],
        command_filter_patterns: vec!["vault *".to_owned()],
        redact_secret_commands: true,
    };

    let provider = OuroSearchProvider::with_snapshot(privacy, sample_snapshot());
    let all = provider.search("", 50);

    // Excluded workspace items (workspace, zellij session, tab, command) must never appear
    assert!(!all.iter().any(|r| r.title.contains("Private")));
    assert!(!all.iter().any(|r| r.title.contains("private-ops")));
    assert!(!all.iter().any(|r| r.title.contains("ls -la")));

    // Incognito pane tab and command must never appear
    assert!(!all.iter().any(|r| r.title.contains("Incognito")));
    assert!(!all.iter().any(|r| r.title.contains("cargo clippy")));

    // Incognito-flagged command must never appear
    assert!(!all.iter().any(|r| r.title.contains("git status")));

    // Secret-looking commands must never appear
    assert!(!all.iter().any(|r| r.title.contains("DEMO_PASSWORD")));
    assert!(!all.iter().any(|r| r.title.contains("Bearer")));

    // Filter pattern matched command must never appear
    assert!(!all.iter().any(|r| r.title.contains("vault read")));

    // Safe command in allowed workspace/pane DOES appear
    let cmd_results = provider.search("cargo test", 10);
    assert_eq!(cmd_results.len(), 1);
    assert_eq!(cmd_results[0].kind, RunnerResultKind::RecentCommand);
    assert_eq!(
        cmd_results[0].activation,
        RunnerActivation::InsertCommand {
            command: "cargo test --workspace".to_owned(),
            workspace_id: Some("ws-core".to_owned()),
        }
    );
}

#[test]
fn search_ranks_prefix_above_fuzzy_deterministically() {
    let provider = OuroSearchProvider::with_snapshot(
        RunnerPrivacyConfig {
            excluded_workspaces: vec!["ws-private".to_owned()],
            ..RunnerPrivacyConfig::default()
        },
        sample_snapshot(),
    );

    let results = provider.search("core", 10);
    assert!(results.len() >= 2);
    // "Core Platform" (workspace, prefix match) and "core-dev" (zellij session, prefix match)
    assert_eq!(
        results[0].activation,
        RunnerActivation::FocusWorkspace {
            workspace_id: "ws-core".to_owned()
        }
    );
    assert_eq!(
        results[1].activation,
        RunnerActivation::AttachZellijSession {
            session_name: "core-dev".to_owned()
        }
    );

    // Fuzzy query "bldw" matches "Build Watcher Runner" tab
    let fuzzy = provider.search("bldw", 10);
    assert_eq!(fuzzy.len(), 1);
    assert_eq!(
        fuzzy[0].activation,
        RunnerActivation::FocusTab {
            workspace_id: "ws-core".to_owned(),
            tab_id: "tab-build".to_owned(),
        }
    );
}

#[test]
fn display_text_sanitizes_ansi_c1_and_bidi_controls() {
    let cleaned = sanitize_title("\x1b[31mBuild\x1b[0m \u{202E}Watcher\u{0085}Runner");
    assert_eq!(cleaned, "Build Watcher Runner");

    let cleaned_sub = sanitize_subtitle("\x1b]0;WindowTitle\x07\u{2066}Safe\u{2069}\tSub");
    assert_eq!(cleaned_sub, "Safe Sub");

    let provider = OuroSearchProvider::with_snapshot(
        RunnerPrivacyConfig {
            excluded_workspaces: vec!["ws-private".to_owned()],
            incognito_panes: vec!["pane-incog".to_owned()],
            ..RunnerPrivacyConfig::default()
        },
        sample_snapshot(),
    );
    let results = provider.search("Watcher", 10);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].title, "Build Watcher Runner");
}

#[test]
fn json_ipc_roundtrip_serializes_and_deserializes_cleanly() {
    let provider = OuroSearchProvider::with_snapshot(
        RunnerPrivacyConfig {
            excluded_workspaces: vec!["ws-private".to_owned()],
            ..RunnerPrivacyConfig::default()
        },
        sample_snapshot(),
    );

    let req = RunnerQueryRequest {
        query: "core".to_owned(),
        max_results: 5,
    };
    let req_json = serde_json::to_string(&req).unwrap();
    let resp_json = provider.handle_json_request(&req_json).unwrap();
    let resp: RunnerQueryResponse = serde_json::from_str(&resp_json).unwrap();

    assert_eq!(resp.query, "core");
    assert_eq!(resp.results.len(), 4);
    assert_eq!(
        resp.results[0].activation,
        RunnerActivation::FocusWorkspace {
            workspace_id: "ws-core".to_owned()
        }
    );
    assert_eq!(
        resp.results[1].activation,
        RunnerActivation::AttachZellijSession {
            session_name: "core-dev".to_owned()
        }
    );
    assert_eq!(resp.results[2].kind, RunnerResultKind::Tab);
    assert_eq!(resp.results[3].kind, RunnerResultKind::Tab);
}

#[test]
fn json_ipc_rejects_malformed_json_with_typed_error() {
    let provider = OuroSearchProvider::new(RunnerPrivacyConfig::default());
    let err = provider.handle_json_request("{not valid json").unwrap_err();
    assert!(matches!(err, ourio_runner::RunnerError::InvalidJson { .. }));
}

#[test]
fn secret_detector_catches_embedded_url_credentials_and_max_results_zero() {
    assert!(ourio_runner::looks_like_secret_command(
        "curl https://alice:secretpass@example.invalid/api"
    ));
    assert!(!ourio_runner::looks_like_secret_command(
        "curl https://example.invalid/api"
    ));

    let provider =
        OuroSearchProvider::with_snapshot(RunnerPrivacyConfig::default(), sample_snapshot());
    assert!(provider.search("core", 0).is_empty());
}

#[test]
fn f5_recent_command_preserves_interior_spaces_and_skips_oversized_commands() {
    let long_valid_cmd = format!("echo  \"{}\"", "a".repeat(200));
    let oversized_cmd = format!("echo {}", "b".repeat(5000));

    let mut snap = RunnerIndexSnapshot::default();
    snap.recent_commands.push(RecentCommandRecord {
        id: "cmd-long".to_owned(),
        command: long_valid_cmd.clone(),
        workspace_id: Some("ws-core".to_owned()),
        pane_id: Some("pane-1".to_owned()),
        exit_code: Some(0),
        timestamp_secs: 1,
        incognito: false,
    });
    snap.recent_commands.push(RecentCommandRecord {
        id: "cmd-huge".to_owned(),
        command: oversized_cmd,
        workspace_id: Some("ws-core".to_owned()),
        pane_id: Some("pane-1".to_owned()),
        exit_code: Some(0),
        timestamp_secs: 2,
        incognito: false,
    });

    let provider = OuroSearchProvider::with_snapshot(
        RunnerPrivacyConfig {
            include_recent_commands: true,
            ..RunnerPrivacyConfig::default()
        },
        snap,
    );

    let results = provider.search("echo", 10);
    assert_eq!(
        results.len(),
        1,
        "oversized command > 4096 chars must be skipped"
    );
    assert!(results[0].title.chars().count() <= 120);
    assert_eq!(
        results[0].activation,
        RunnerActivation::InsertCommand {
            command: long_valid_cmd,
            workspace_id: Some("ws-core".to_owned()),
        }
    );
}

#[test]
fn f6_ipc_bounds_unknown_fields_sanitized_empty_query_and_redacted_debug() {
    let provider = OuroSearchProvider::with_snapshot(
        RunnerPrivacyConfig {
            include_recent_commands: true,
            ..RunnerPrivacyConfig::default()
        },
        sample_snapshot(),
    );

    // Unknown field must be rejected
    let unknown_err = provider
        .handle_json_request(r#"{"query":"core","max_results":5,"extra":true}"#)
        .unwrap_err();
    assert!(matches!(
        unknown_err,
        ourio_runner::RunnerError::InvalidJson { .. }
    ));

    // InvalidJson must not echo raw secret-like input
    let raw_err = provider
        .handle_json_request(r#"{"query": "SENSITIVE_MARKER_XYZ""#)
        .unwrap_err();
    assert!(!raw_err.to_string().contains("SENSITIVE_MARKER_XYZ"));

    // Oversized JSON payload (> 16 KiB) must be rejected
    let huge_json = format!(r#"{{"query":"{}","max_results":5}}"#, "x".repeat(20_000));
    assert!(provider.handle_json_request(&huge_json).is_err());

    // Non-whitespace query that sanitizes to empty must return empty results
    assert!(provider.search("\x1b[31m\x1b[0m", 10).is_empty());
    assert!(provider.search("\u{200B}\u{202E}", 10).is_empty());
    let ansi_req = serde_json::to_string(&RunnerQueryRequest {
        query: "\x1b[31m\x1b[0m".to_owned(),
        max_results: 10,
    })
    .unwrap();
    let ansi_resp: RunnerQueryResponse =
        serde_json::from_str(&provider.handle_json_request(&ansi_req).unwrap()).unwrap();
    assert!(ansi_resp.results.is_empty());

    // Redacted Debug must never leak command strings
    let rec = RecentCommandRecord {
        id: "cmd-dbg".to_owned(),
        command: "SUPER_SECRET_COMMAND_BODY".to_owned(),
        workspace_id: None,
        pane_id: None,
        exit_code: Some(0),
        timestamp_secs: 0,
        incognito: false,
    };
    assert!(!format!("{rec:?}").contains("SUPER_SECRET_COMMAND_BODY"));
    assert!(!format!("{provider:?}").contains("DEMO_PASSWORD"));
}

#[test]
fn f8_search_matches_unicode_case_insensitively() {
    let mut snap = RunnerIndexSnapshot::default();
    snap.workspaces.push(WorkspaceRecord {
        id: "ws-uni".to_owned(),
        title: "ÉCOLE".to_owned(),
        subtitle: None,
        cwd_label: None,
        active: false,
        tab_count: 1,
    });
    let provider = OuroSearchProvider::with_snapshot(RunnerPrivacyConfig::default(), snap);
    assert_eq!(provider.search("école", 5).len(), 1);
}

#[test]
fn f6_search_clamps_max_results_to_max_runner_results_and_classifies_json_errors() {
    let mut snap = RunnerIndexSnapshot::default();
    for i in 0..250usize {
        snap.workspaces.push(WorkspaceRecord {
            id: format!("ws-{i:03}"),
            title: format!("Workspace {i:03}"),
            subtitle: None,
            cwd_label: None,
            active: false,
            tab_count: 1,
        });
    }
    let provider = OuroSearchProvider::with_snapshot(RunnerPrivacyConfig::default(), snap);
    assert_eq!(
        provider.search("", 500).len(),
        ourio_runner::MAX_RUNNER_RESULTS
    );

    let err = provider
        .handle_json_request(r#"{"query":"ws","max_results":1,"unknown":1}"#)
        .unwrap_err();
    assert!(matches!(
        err,
        ourio_runner::RunnerError::InvalidJson {
            category: ourio_runner::JsonErrorCategory::Data,
            line: 1,
            ..
        }
    ));

    let too_big = " ".repeat(ourio_runner::MAX_IPC_REQUEST_BYTES + 1);
    assert!(matches!(
        provider.handle_json_request(&too_big),
        Err(ourio_runner::RunnerError::RequestTooLarge { .. })
    ));
}
