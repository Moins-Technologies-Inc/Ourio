//! Integration tests for built-in Ourio sidebar & status-bar widgets,
//! untrusted text sanitization, lock-screen policy gating, and custom widget execution.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use ourio_widgets::{
    AudioSink, AudioState, BackendKind, BatteryState, BluetoothDevice, BluetoothState,
    CommandAllowlist, CustomWidgetConfig, CustomWidgetState, MediaState, NetworkKind, NetworkState,
    PlaybackStatus, PowerProfile, PowerStatus, VpnState, WidgetAccessPolicy, WidgetAction,
    WidgetError, WidgetExtraState, WidgetKind, WidgetSeverity, WidgetSlotConfig, WidgetSnapshot,
    WidgetSurface, WidgetsConfig, execute_custom_widget, render_widgets, sanitize_display_text,
};
use tempfile::tempdir;

fn make_stub(dir: &Path, name: &str, script: &str) -> PathBuf {
    use std::io::Write;
    let tmp_path = dir.join(format!(".{name}.tmp"));
    let final_path = dir.join(name);
    {
        let mut file = fs::File::create(&tmp_path).expect("create temp stub");
        file.write_all(script.as_bytes()).expect("write stub");
        file.sync_all().expect("sync stub");
    }
    let mut perms = fs::metadata(&tmp_path).expect("metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&tmp_path, perms).expect("chmod +x");
    fs::rename(&tmp_path, &final_path).expect("rename stub");
    final_path
}

fn full_snapshot() -> (WidgetSnapshot, WidgetExtraState) {
    let mut snap = WidgetSnapshot::empty(BackendKind::CommandFallback);
    snap.media = Some(MediaState {
        status: PlaybackStatus::Playing,
        player: Some("spotify".to_owned()),
        title: Some("Midnight City".to_owned()),
        artist: Some("M83".to_owned()),
        album: Some("Hurry Up, We're Dreaming".to_owned()),
    });
    snap.audio = Some(AudioState {
        volume_percent: 65,
        muted: false,
        sink_name: Some("USB DAC".to_owned()),
    });
    snap.bluetooth = Some(BluetoothState {
        powered: true,
        devices: vec![
            BluetoothDevice {
                address: "AA:BB:CC:DD:EE:FF".to_owned(),
                name: "WH-1000XM5".to_owned(),
                connected: true,
                battery_percent: Some(82),
            },
            BluetoothDevice {
                address: "11:22:33:44:55:66".to_owned(),
                name: "Keychron K2".to_owned(),
                connected: false,
                battery_percent: None,
            },
        ],
    });
    snap.network = Some(NetworkState {
        connected: true,
        kind: NetworkKind::Wifi,
        interface: Some("wlan0".to_owned()),
        signal_percent: Some(78),
    });
    snap.battery = Some(BatteryState {
        percentage: 18,
        status: PowerStatus::Discharging,
        time_to_empty_secs: Some(3600),
        time_to_full_secs: None,
    });
    snap.custom.push(CustomWidgetState {
        id: "pomodoro".to_owned(),
        label: "Pomodoro".to_owned(),
        payload: serde_json::json!({ "text": "24:10 focus", "badge": "RUN" }),
    });

    let extra = WidgetExtraState {
        audio_sinks: vec![
            AudioSink {
                id: "42".to_owned(),
                name: "USB DAC".to_owned(),
                active: true,
            },
            AudioSink {
                id: "58".to_owned(),
                name: "HDMI Out".to_owned(),
                active: false,
            },
        ],
        network_ssid: Some("Studio-5G".to_owned()),
        vpn: Some(VpnState {
            active: true,
            name: Some("corp-wg0".to_owned()),
            protocol: Some("WireGuard".to_owned()),
        }),
        power_profile: Some(PowerProfile::PowerSaver),
    };

    (snap, extra)
}

#[test]
fn renders_all_six_builtin_widgets_for_sidebar_and_status_bar() {
    let (snap, extra) = full_snapshot();
    let mut cfg = WidgetsConfig::default();
    cfg.custom_widgets.push(CustomWidgetConfig {
        id: "pomodoro".to_owned(),
        label: "Pomodoro".to_owned(),
        program: "upower".to_owned(),
        args: vec!["--version".to_owned()],
        refresh_interval_secs: 15,
        timeout_ms: 1500,
        max_output_bytes: 1024,
        surface: WidgetSurface::Both,
        visible: true,
        order: 60,
        theme_token: Some("widget.custom.focus".to_owned()),
    });

    let rendered = render_widgets(&snap, &extra, &cfg, WidgetAccessPolicy::Unlocked);

    let sidebar_ids: Vec<&str> = rendered.sidebar.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        sidebar_ids,
        vec![
            "spotify-media",
            "audio",
            "bluetooth",
            "network",
            "battery",
            "pomodoro",
        ]
    );

    let bar_ids: Vec<&str> = rendered.status_bar.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        bar_ids,
        vec![
            "spotify-media",
            "audio",
            "bluetooth",
            "network",
            "battery",
            "pomodoro",
        ]
    );

    // Spotify/MPRIS panel and slot
    let media_panel = &rendered.sidebar[0];
    assert_eq!(media_panel.kind, WidgetKind::SpotifyMedia);
    assert!(
        media_panel
            .rows
            .iter()
            .any(|r| r.value.contains("Midnight City"))
    );
    assert!(
        media_panel
            .controls
            .iter()
            .any(|c| c.action == WidgetAction::MediaPlayPause && c.enabled)
    );
    assert!(
        media_panel
            .controls
            .iter()
            .any(|c| c.action == WidgetAction::MediaNext && c.enabled)
    );
    assert!(
        media_panel
            .controls
            .iter()
            .any(|c| c.action == WidgetAction::MediaPrevious && c.enabled)
    );

    // Audio panel has volume/mute and sink switcher controls
    let audio_panel = &rendered.sidebar[1];
    assert_eq!(audio_panel.kind, WidgetKind::Audio);
    assert!(
        audio_panel
            .controls
            .iter()
            .any(|c| c.action == WidgetAction::AudioToggleMute && c.enabled)
    );
    assert!(audio_panel.controls.iter().any(|c| matches!(
        &c.action,
        WidgetAction::AudioSelectSink { sink_id } if sink_id == "58"
    ) && c.enabled));

    // Bluetooth panel has connect/disconnect controls for devices
    let bt_panel = &rendered.sidebar[2];
    assert_eq!(bt_panel.kind, WidgetKind::Bluetooth);
    assert!(bt_panel.controls.iter().any(|c| matches!(
        &c.action,
        WidgetAction::BluetoothDisconnect { address } if address == "AA:BB:CC:DD:EE:FF"
    ) && c.enabled));
    assert!(bt_panel.controls.iter().any(|c| matches!(
        &c.action,
        WidgetAction::BluetoothConnect { address } if address == "11:22:33:44:55:66"
    ) && c.enabled));

    // Network/VPN panel and slot include SSID and VPN status
    let net_panel = &rendered.sidebar[3];
    assert_eq!(net_panel.kind, WidgetKind::Network);
    assert!(net_panel.rows.iter().any(|r| r.value.contains("Studio-5G")));
    assert!(net_panel.rows.iter().any(|r| r.value.contains("corp-wg0")));
    let net_slot = &rendered.status_bar[3];
    assert_eq!(net_slot.badge.as_deref(), Some("VPN"));

    // Battery/power profile panel and slot reflect 18% Warning + PowerSaver
    let bat_panel = &rendered.sidebar[4];
    assert_eq!(bat_panel.kind, WidgetKind::Battery);
    assert!(
        bat_panel
            .rows
            .iter()
            .any(|r| r.value.contains("Power Saver"))
    );
    let bat_slot = &rendered.status_bar[4];
    assert_eq!(bat_slot.severity, WidgetSeverity::Warning);

    // Custom widget panel and slot
    let custom_panel = &rendered.sidebar[5];
    assert_eq!(custom_panel.kind, WidgetKind::Custom("pomodoro".to_owned()));
    assert_eq!(custom_panel.theme_token, "widget.custom.focus");
    assert!(
        custom_panel
            .rows
            .iter()
            .any(|r| r.value.contains("24:10 focus"))
    );
    let custom_slot = &rendered.status_bar[5];
    assert_eq!(custom_slot.badge.as_deref(), Some("RUN"));
}

#[test]
fn locked_policy_disables_privileged_controls_while_keeping_safe_controls_enabled() {
    let (snap, extra) = full_snapshot();
    let cfg = WidgetsConfig::default();

    let rendered = render_widgets(&snap, &extra, &cfg, WidgetAccessPolicy::Locked);

    let media_panel = rendered
        .sidebar
        .iter()
        .find(|p| p.id == "spotify-media")
        .expect("media panel");
    assert!(
        media_panel
            .controls
            .iter()
            .all(|c| c.enabled && !c.requires_unlock)
    );

    let audio_panel = rendered
        .sidebar
        .iter()
        .find(|p| p.id == "audio")
        .expect("audio panel");
    let mute_ctrl = audio_panel
        .controls
        .iter()
        .find(|c| c.action == WidgetAction::AudioToggleMute)
        .expect("mute control");
    assert!(mute_ctrl.enabled);
    assert!(!mute_ctrl.requires_unlock);

    let sink_ctrl = audio_panel
        .controls
        .iter()
        .find(|c| matches!(c.action, WidgetAction::AudioSelectSink { .. }))
        .expect("sink switcher control");
    assert!(
        !sink_ctrl.enabled,
        "sink switching must be disabled when locked"
    );
    assert!(sink_ctrl.requires_unlock);

    let bt_panel = rendered
        .sidebar
        .iter()
        .find(|p| p.id == "bluetooth")
        .expect("bluetooth panel");
    assert!(!bt_panel.controls.is_empty());
    assert!(
        bt_panel
            .controls
            .iter()
            .all(|c| !c.enabled && c.requires_unlock),
        "all bluetooth controls must require unlock"
    );

    let net_panel = rendered
        .sidebar
        .iter()
        .find(|p| p.id == "network")
        .expect("network panel");
    assert!(
        net_panel
            .controls
            .iter()
            .all(|c| !c.enabled && c.requires_unlock),
        "network controls must require unlock"
    );
}

#[test]
fn sanitizes_untrusted_mpris_ssid_bluetooth_and_custom_text() {
    // Direct unit checks on sanitize_display_text
    let ansi = "\x1b[31mEvil\x1b[0m \x1b]0;pwned-title\x07\x1b]8;;https://evil.example\x1b\\Link";
    assert_eq!(sanitize_display_text(ansi, 64), "Evil Link");

    let bidi_and_ctrl = "Normal\u{202E}reversed\u{2066}\0\x07\n\tName\x7f";
    assert_eq!(
        sanitize_display_text(bidi_and_ctrl, 64),
        "Normalreversed Name"
    );

    let long = "a".repeat(200);
    let truncated = sanitize_display_text(&long, 20);
    assert_eq!(truncated.chars().count(), 20);
    assert!(truncated.ends_with('…'));

    // End-to-end render sanitization across untrusted fields
    let mut snap = WidgetSnapshot::empty(BackendKind::CommandFallback);
    snap.media = Some(MediaState {
        status: PlaybackStatus::Playing,
        player: Some("spotify\x1b[2J".to_owned()),
        title: Some("\x1b]0;hijack\x07Track\nTitle\u{202E}".to_owned()),
        artist: Some("Art\0ist".to_owned()),
        album: None,
    });
    snap.bluetooth = Some(BluetoothState {
        powered: true,
        devices: vec![BluetoothDevice {
            address: "AA:BB:CC:DD:EE:FF".to_owned(),
            name: "\x1b[31mFake\x07Headset\u{202E}".to_owned(),
            connected: true,
            battery_percent: Some(50),
        }],
    });
    snap.network = Some(NetworkState {
        connected: true,
        kind: NetworkKind::Wifi,
        interface: Some("wlan0".to_owned()),
        signal_percent: Some(90),
    });
    snap.custom.push(CustomWidgetState {
        id: "ticker".to_owned(),
        label: "\x1b[1mTicker\x1b[0m".to_owned(),
        payload: serde_json::json!({ "text": "line1\n\x1b[32mline2\x1b[0m\0" }),
    });

    let extra = WidgetExtraState {
        audio_sinks: Vec::new(),
        network_ssid: Some("\x1b]52;c;AAAA\x07Cafe_WiFi\r\n".to_owned()),
        vpn: Some(VpnState {
            active: true,
            name: Some("wg\x1b[33m-prod\x1b[0m".to_owned()),
            protocol: None,
        }),
        power_profile: None,
    };

    let mut cfg = WidgetsConfig::default();
    cfg.custom_widgets.push(CustomWidgetConfig {
        id: "ticker".to_owned(),
        label: "\x1b[1mTicker\x1b[0m".to_owned(),
        program: "upower".to_owned(),
        args: Vec::new(),
        refresh_interval_secs: 30,
        timeout_ms: 1000,
        max_output_bytes: 512,
        surface: WidgetSurface::Both,
        visible: true,
        order: 90,
        theme_token: None,
    });

    let rendered = render_widgets(&snap, &extra, &cfg, WidgetAccessPolicy::Unlocked);
    for panel in &rendered.sidebar {
        assert!(!panel.title.contains('\x1b'));
        assert!(!panel.title.contains('\0'));
        assert!(!panel.title.contains('\u{202E}'));
        for row in &panel.rows {
            assert!(
                !row.value.contains('\x1b'),
                "escape leaked in row: {:?}",
                row.value
            );
            assert!(
                !row.value.contains('\0'),
                "NUL leaked in row: {:?}",
                row.value
            );
            assert!(
                !row.value.contains('\n'),
                "newline leaked in row: {:?}",
                row.value
            );
            assert!(
                !row.value.contains('\u{202E}'),
                "BiDi leaked in row: {:?}",
                row.value
            );
        }
    }
    for slot in &rendered.status_bar {
        assert!(
            !slot.value.contains('\x1b'),
            "escape leaked in slot: {:?}",
            slot.value
        );
        assert!(
            !slot.value.contains('\n'),
            "newline leaked in slot: {:?}",
            slot.value
        );
    }
}

#[test]
fn layout_ordering_visibility_and_surface_filtering_work_deterministically() {
    let (snap, extra) = full_snapshot();
    let mut cfg = WidgetsConfig {
        layout: vec![
            WidgetSlotConfig {
                id: "battery".to_owned(),
                visible: true,
                surface: WidgetSurface::StatusBar,
                order: 5,
                theme_token: Some("widget.battery.custom".to_owned()),
            },
            WidgetSlotConfig {
                id: "audio".to_owned(),
                visible: true,
                surface: WidgetSurface::Sidebar,
                order: 1,
                theme_token: None,
            },
            WidgetSlotConfig {
                id: "network".to_owned(),
                visible: false,
                surface: WidgetSurface::Both,
                order: 2,
                theme_token: None,
            },
            WidgetSlotConfig {
                id: "bluetooth".to_owned(),
                visible: true,
                surface: WidgetSurface::Hidden,
                order: 3,
                theme_token: None,
            },
            WidgetSlotConfig {
                id: "spotify-media".to_owned(),
                visible: true,
                surface: WidgetSurface::Both,
                order: 10,
                theme_token: None,
            },
        ],
        ..WidgetsConfig::default()
    };

    let rendered = render_widgets(&snap, &extra, &cfg, WidgetAccessPolicy::Unlocked);
    let sidebar_ids: Vec<&str> = rendered.sidebar.iter().map(|p| p.id.as_str()).collect();
    let bar_ids: Vec<&str> = rendered.status_bar.iter().map(|s| s.id.as_str()).collect();

    assert_eq!(sidebar_ids, vec!["audio", "spotify-media"]);
    assert_eq!(bar_ids, vec!["battery", "spotify-media"]);
    assert_eq!(rendered.status_bar[0].theme_token, "widget.battery.custom");

    // Global surface toggles suppress all entries on that surface
    cfg.sidebar_visible = false;
    let bar_only = render_widgets(&snap, &extra, &cfg, WidgetAccessPolicy::Unlocked);
    assert!(bar_only.sidebar.is_empty());
    assert_eq!(bar_only.status_bar.len(), 2);

    cfg.enabled = false;
    let disabled = render_widgets(&snap, &extra, &cfg, WidgetAccessPolicy::Unlocked);
    assert!(disabled.sidebar.is_empty());
    assert!(disabled.status_bar.is_empty());
}

#[test]
fn custom_widget_executor_enforces_allowlist_bounds_and_sanitizes_output() {
    let dir = tempdir().expect("create tempdir");
    let stub = make_stub(
        dir.path(),
        "fake-custom",
        "#!/bin/sh\nprintf '\\033[32mCPU 14%%\\033[0m\\n'\n",
    );
    let stub_str = stub.to_string_lossy().into_owned();

    let allowlist = CommandAllowlist::default().with_allowed_program(stub_str.clone());
    let def = CustomWidgetConfig {
        id: "cpu-temp".to_owned(),
        label: "CPU".to_owned(),
        program: stub_str,
        args: vec!["--brief".to_owned()],
        refresh_interval_secs: 10,
        timeout_ms: 2000,
        max_output_bytes: 512,
        surface: WidgetSurface::Both,
        visible: true,
        order: 80,
        theme_token: None,
    };

    let state = execute_custom_widget(&def, &allowlist, WidgetAccessPolicy::Unlocked)
        .expect("allowlisted custom widget runs");
    assert_eq!(state.id, "cpu-temp");
    assert_eq!(state.label, "CPU");
    assert_eq!(state.payload["text"].as_str(), Some("CPU 14%"));

    // Reject shell wrapper even if someone tries to pass it
    let shell_def = CustomWidgetConfig {
        program: "sh".to_owned(),
        args: vec!["-c".to_owned(), "echo hi".to_owned()],
        ..def.clone()
    };
    let err =
        execute_custom_widget(&shell_def, &allowlist, WidgetAccessPolicy::Unlocked).unwrap_err();
    assert!(matches!(err, WidgetError::CommandRejected { .. }));

    // Reject program not in allowlist
    let unlisted = CustomWidgetConfig {
        program: "/usr/bin/uname".to_owned(),
        args: Vec::new(),
        ..def
    };
    let err =
        execute_custom_widget(&unlisted, &allowlist, WidgetAccessPolicy::Unlocked).unwrap_err();
    assert!(matches!(err, WidgetError::CommandRejected { .. }));
}
