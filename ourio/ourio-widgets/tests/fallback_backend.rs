//! Integration tests for non-Ouro command fallback parsers and end-to-end stubs.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ourio_widgets::{
    BackendKind, CommandAllowlist, CommandFallbackBackend, CommandLimits, CommandRunner,
    FallbackPrograms, NetworkKind, PlaybackStatus, PowerStatus, WidgetAction, WidgetBackend,
    WidgetSnapshot, parse_bluetoothctl_devices, parse_nmcli_status, parse_playerctl_metadata,
    parse_upower_battery, parse_wpctl_volume,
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

#[test]
fn parses_playerctl_wpctl_bluetoothctl_nmcli_and_upower_outputs() {
    let media =
        parse_playerctl_metadata("Playing\x1fspotify\x1fMidnight City\x1fM83\x1fHurry Up\n")
            .expect("valid playerctl metadata");
    assert_eq!(media.status, PlaybackStatus::Playing);
    assert_eq!(media.player.as_deref(), Some("spotify"));
    assert_eq!(media.title.as_deref(), Some("Midnight City"));
    assert_eq!(media.artist.as_deref(), Some("M83"));
    assert_eq!(media.album.as_deref(), Some("Hurry Up"));

    let audio = parse_wpctl_volume("Volume: 0.65\n").expect("valid wpctl");
    assert_eq!(audio.volume_percent, 65);
    assert!(!audio.muted);

    let muted = parse_wpctl_volume("Volume: 0.42 [MUTED]\n").expect("valid muted wpctl");
    assert_eq!(muted.volume_percent, 42);
    assert!(muted.muted);

    let bt = parse_bluetoothctl_devices(
        "Controller 11:22:33:44:55:66\n\tPowered: yes\n",
        "Device AA:BB:CC:DD:EE:FF WH-1000XM5\nDevice 00:11:22:33:44:55 Keychron K2\n",
    );
    assert!(bt.powered);
    assert_eq!(bt.devices.len(), 2);
    assert_eq!(bt.devices[0].address, "AA:BB:CC:DD:EE:FF");
    assert_eq!(bt.devices[0].name, "WH-1000XM5");
    assert!(bt.devices[0].connected);

    let net = parse_nmcli_status("lo:loopback:unmanaged\nwlan0:wifi:connected\n");
    assert!(net.connected);
    assert_eq!(net.kind, NetworkKind::Wifi);
    assert_eq!(net.interface.as_deref(), Some("wlan0"));

    let battery =
        parse_upower_battery("  state:               discharging\n  percentage:          83%\n")
            .expect("valid upower output");
    assert_eq!(battery.percentage, 83);
    assert_eq!(battery.status, PowerStatus::Discharging);
}

#[test]
fn fallback_backend_executes_snapshot_and_actions_via_real_stubs() {
    let dir = tempdir().expect("create tempdir");
    let log_path = dir.path().join("invocations.log");
    let log_str = log_path.to_string_lossy().into_owned();

    let playerctl = make_stub(
        dir.path(),
        "fake-playerctl",
        &format!(
            "#!/bin/sh\necho \"playerctl $*\" >> \"{log_str}\"\nif [ \"$1\" = \"metadata\" ]; then printf 'Paused\\037spotify\\037Track One\\037Artist\\037Album\\n'; fi\n"
        ),
    );
    let wpctl = make_stub(
        dir.path(),
        "fake-wpctl",
        &format!(
            "#!/bin/sh\necho \"wpctl $*\" >> \"{log_str}\"\nif [ \"$1\" = \"get-volume\" ]; then echo 'Volume: 0.72'; fi\n"
        ),
    );
    let bluetoothctl = make_stub(
        dir.path(),
        "fake-bluetoothctl",
        &format!(
            "#!/bin/sh\necho \"bluetoothctl $*\" >> \"{log_str}\"\nif [ \"$3\" = \"show\" ]; then printf '\\tPowered: yes\\n'; elif [ \"$3\" = \"devices\" ]; then echo 'Device AA:BB:CC:DD:EE:FF Headphones'; fi\n"
        ),
    );
    let nmcli = make_stub(
        dir.path(),
        "fake-nmcli",
        &format!(
            "#!/bin/sh\necho \"nmcli $*\" >> \"{log_str}\"\nif [ \"$1\" = \"-t\" ]; then echo 'eth0:ethernet:connected'; fi\n"
        ),
    );
    let upower = make_stub(
        dir.path(),
        "fake-upower",
        &format!(
            "#!/bin/sh\necho \"upower $*\" >> \"{log_str}\"\nprintf '  state:               charging\\n  percentage:          91%%\\n'\n"
        ),
    );
    let brightnessctl = make_stub(
        dir.path(),
        "fake-brightnessctl",
        &format!("#!/bin/sh\necho \"brightnessctl $*\" >> \"{log_str}\"\n"),
    );

    let programs = FallbackPrograms {
        playerctl: playerctl.to_string_lossy().into_owned(),
        wpctl: wpctl.to_string_lossy().into_owned(),
        bluetoothctl: bluetoothctl.to_string_lossy().into_owned(),
        nmcli: nmcli.to_string_lossy().into_owned(),
        upower: upower.to_string_lossy().into_owned(),
        brightnessctl: brightnessctl.to_string_lossy().into_owned(),
    };

    let allowlist = CommandAllowlist::from_programs([
        programs.playerctl.clone(),
        programs.wpctl.clone(),
        programs.bluetoothctl.clone(),
        programs.nmcli.clone(),
        programs.upower.clone(),
        programs.brightnessctl.clone(),
    ]);

    let backend = CommandFallbackBackend::new(
        allowlist,
        CommandRunner::new(CommandLimits {
            timeout: Duration::from_secs(5),
            max_output_bytes: 16 * 1024,
        }),
        programs,
    );

    let snapshot = backend
        .snapshot()
        .expect("fallback snapshot should succeed");
    assert_eq!(snapshot.backend, BackendKind::CommandFallback);
    assert_eq!(
        snapshot.media.as_ref().map(|m| m.status),
        Some(PlaybackStatus::Paused)
    );
    assert_eq!(snapshot.audio.as_ref().map(|a| a.volume_percent), Some(72));
    assert_eq!(
        snapshot.bluetooth.as_ref().map(|b| b.devices.len()),
        Some(1)
    );
    assert_eq!(
        snapshot.network.as_ref().map(|n| n.kind),
        Some(NetworkKind::Ethernet)
    );
    assert_eq!(snapshot.battery.as_ref().map(|b| b.percentage), Some(91));

    // JSON round-trip check
    let encoded = snapshot.to_json().expect("serialize snapshot");
    let decoded = WidgetSnapshot::from_json(&encoded).expect("deserialize snapshot");
    assert_eq!(decoded, snapshot);

    // Execute actions
    backend
        .execute(&WidgetAction::MediaPlayPause)
        .expect("media play-pause");
    backend
        .execute(&WidgetAction::AudioSetVolume { percent: 60 })
        .expect("audio volume");
    backend
        .execute(&WidgetAction::BrightnessSet { percent: 50 })
        .expect("brightness set");
    backend
        .execute(&WidgetAction::BluetoothSetPower { enabled: false })
        .expect("bluetooth power off");

    let log = fs::read_to_string(&log_path).expect("read invocation log");
    assert!(log.contains("playerctl play-pause"));
    assert!(log.contains("wpctl set-volume @DEFAULT_AUDIO_SINK@ 60%"));
    assert!(log.contains("brightnessctl set 50%"));
    assert!(log.contains("bluetoothctl --timeout 2 power off"));
}

#[test]
fn rejects_invalid_operands_before_spawning_child() {
    let dir = tempdir().expect("create tempdir");
    let log_path = dir.path().join("must-not-exist.log");
    let log_str = log_path.to_string_lossy().into_owned();

    let stub = make_stub(
        dir.path(),
        "fake-tool",
        &format!("#!/bin/sh\necho \"$*\" >> \"{log_str}\"\n"),
    );
    let stub_str = stub.to_string_lossy().into_owned();
    let programs = FallbackPrograms {
        playerctl: stub_str.clone(),
        wpctl: stub_str.clone(),
        bluetoothctl: stub_str.clone(),
        nmcli: stub_str.clone(),
        upower: stub_str.clone(),
        brightnessctl: stub_str.clone(),
    };
    let backend = CommandFallbackBackend::new(
        CommandAllowlist::from_programs([stub_str]),
        CommandRunner::default(),
        programs,
    );

    let invalid_actions = [
        WidgetAction::AudioSelectSink {
            sink_id: "--help".to_owned(),
        },
        WidgetAction::AudioSelectSink {
            sink_id: String::new(),
        },
        WidgetAction::AudioSelectSink {
            sink_id: "42 extra".to_owned(),
        },
        WidgetAction::NetworkConnect {
            connection_id: "--show-secrets".to_owned(),
        },
        WidgetAction::NetworkConnect {
            connection_id: "   ".to_owned(),
        },
        WidgetAction::BluetoothConnect {
            address: "--init-script=/tmp/x".to_owned(),
        },
        WidgetAction::BluetoothDisconnect {
            address: "not-a-mac".to_owned(),
        },
        WidgetAction::BluetoothPair {
            address: "GG:BB:CC:DD:EE:FF".to_owned(),
        },
        WidgetAction::BluetoothPair {
            address: "AA:BB:CC:DD:EE".to_owned(),
        },
    ];

    for action in &invalid_actions {
        let err = backend
            .execute(action)
            .expect_err("invalid operand must be rejected before spawning");
        assert!(
            matches!(err, ourio_widgets::WidgetError::CommandRejected { .. }),
            "expected CommandRejected for {action:?}, got {err:?}"
        );
    }

    assert!(
        !log_path.exists(),
        "no child process may be spawned for rejected operands"
    );
}

#[test]
fn parses_playerctl_unit_separator_preserving_tabs_and_pipes() {
    let media = parse_playerctl_metadata(
        "Playing\x1fspotify\x1fTitle\tWith||Pipes\x1fArtist||One\x1fAlbum\tTwo\n",
    )
    .expect("valid unit-separator metadata");
    assert_eq!(media.status, PlaybackStatus::Playing);
    assert_eq!(media.player.as_deref(), Some("spotify"));
    assert_eq!(media.title.as_deref(), Some("Title\tWith||Pipes"));
    assert_eq!(media.artist.as_deref(), Some("Artist||One"));
    assert_eq!(media.album.as_deref(), Some("Album\tTwo"));
}

#[test]
fn parses_nmcli_skips_loopback_handles_local_only_and_escaped_colons() {
    let loopback_only = parse_nmcli_status("lo:loopback:connected\nwlan0:wifi:disconnected\n");
    assert!(!loopback_only.connected);
    assert_eq!(loopback_only.kind, NetworkKind::Offline);
    assert_eq!(loopback_only.interface, None);

    let local_only = parse_nmcli_status("wlan0:wifi:connected (local only)\n");
    assert!(local_only.connected);
    assert_eq!(local_only.kind, NetworkKind::Wifi);
    assert_eq!(local_only.interface.as_deref(), Some("wlan0"));

    let escaped = parse_nmcli_status("eth0\\:1:ethernet:connected\n");
    assert!(escaped.connected);
    assert_eq!(escaped.kind, NetworkKind::Ethernet);
    assert_eq!(escaped.interface.as_deref(), Some("eth0:1"));
}

#[test]
fn clamps_volume_to_150_and_brightness_to_100() {
    let dir = tempdir().expect("create tempdir");
    let log_path = dir.path().join("clamp.log");
    let log_str = log_path.to_string_lossy().into_owned();

    let wpctl = make_stub(
        dir.path(),
        "fake-wpctl",
        &format!("#!/bin/sh\necho \"wpctl $*\" >> \"{log_str}\"\n"),
    );
    let brightnessctl = make_stub(
        dir.path(),
        "fake-brightnessctl",
        &format!("#!/bin/sh\necho \"brightnessctl $*\" >> \"{log_str}\"\n"),
    );
    let nmcli = make_stub(
        dir.path(),
        "fake-nmcli",
        &format!("#!/bin/sh\necho \"nmcli $*\" >> \"{log_str}\"\n"),
    );

    let programs = FallbackPrograms {
        wpctl: wpctl.to_string_lossy().into_owned(),
        brightnessctl: brightnessctl.to_string_lossy().into_owned(),
        nmcli: nmcli.to_string_lossy().into_owned(),
        ..FallbackPrograms::default()
    };
    let allowlist = CommandAllowlist::from_programs([
        programs.wpctl.clone(),
        programs.brightnessctl.clone(),
        programs.nmcli.clone(),
    ]);
    let backend = CommandFallbackBackend::new(allowlist, CommandRunner::default(), programs);

    backend
        .execute(&WidgetAction::AudioSetVolume { percent: 255 })
        .expect("clamped volume");
    backend
        .execute(&WidgetAction::BrightnessSet { percent: 255 })
        .expect("clamped brightness");
    backend
        .execute(&WidgetAction::AudioSelectSink {
            sink_id: "42".to_owned(),
        })
        .expect("select sink");
    backend
        .execute(&WidgetAction::NetworkConnect {
            connection_id: "corp-wifi".to_owned(),
        })
        .expect("network connect");

    let log = fs::read_to_string(&log_path).expect("read clamp log");
    assert!(log.contains("wpctl set-volume @DEFAULT_AUDIO_SINK@ 150%"));
    assert!(log.contains("brightnessctl set 100%"));
    assert!(log.contains("wpctl set-default -- 42"));
    assert!(log.contains("nmcli connection up id corp-wifi"));
}
