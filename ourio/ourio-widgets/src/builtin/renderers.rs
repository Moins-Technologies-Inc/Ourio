//! Per-widget sidebar and status-bar renderers with untrusted text sanitization
//! and lock-screen access policy enforcement.

use crate::builtin::{
    PanelRow, SidebarPanel, StatusBarSlot, WidgetControl, WidgetExtraState, WidgetSeverity,
};
use crate::config::{CustomWidgetConfig, WidgetsConfig};
use crate::model::{
    AudioState, BatteryState, BluetoothState, CustomWidgetState, MediaState, NetworkKind,
    NetworkState, PlaybackStatus, PowerStatus, WidgetAction, WidgetKind,
};
use crate::policy::WidgetAccessPolicy;
use crate::sanitize::{
    DEFAULT_MAX_CUSTOM_TEXT_CHARS, DEFAULT_MAX_LABEL_CHARS, DEFAULT_MAX_VALUE_CHARS,
    is_valid_bluetooth_address, is_valid_cli_operand, sanitize_display_text,
};

const ICON_MEDIA_MUSIC: &str = "icon.media.music";
const ICON_AUDIO_VOLUME: &str = "icon.audio.volume";
const ICON_BLUETOOTH: &str = "icon.bluetooth";
const ICON_NETWORK: &str = "icon.network";
const ICON_BATTERY: &str = "icon.battery";
const ICON_WIDGET_CUSTOM: &str = "icon.widget.custom";

fn make_control(
    id: impl Into<String>,
    label: impl Into<String>,
    action: WidgetAction,
    policy: WidgetAccessPolicy,
) -> WidgetControl {
    let requires_unlock = !action.is_allowed_when_locked();
    let enabled = matches!(policy, WidgetAccessPolicy::Unlocked) || !requires_unlock;
    WidgetControl {
        id: id.into(),
        label: sanitize_display_text(&label.into(), DEFAULT_MAX_LABEL_CHARS),
        action,
        enabled,
        requires_unlock,
    }
}

fn resolve_theme_token(
    override_token: Option<&str>,
    severity: WidgetSeverity,
    cfg: &WidgetsConfig,
) -> String {
    if let Some(tok) = override_token {
        return tok.to_owned();
    }
    match severity {
        WidgetSeverity::Normal => cfg.theme.surface_fg.clone(),
        WidgetSeverity::Accent => cfg.theme.accent.clone(),
        WidgetSeverity::Warning => cfg.theme.warning.clone(),
        WidgetSeverity::Critical => cfg.theme.critical.clone(),
        WidgetSeverity::Muted => cfg.theme.muted.clone(),
    }
}

pub(super) fn render_media(
    media: Option<&MediaState>,
    theme_override: Option<&str>,
    cfg: &WidgetsConfig,
    policy: WidgetAccessPolicy,
) -> (SidebarPanel, StatusBarSlot) {
    let (severity, subtitle, rows, compact_value, badge) = match media {
        Some(m) => {
            let status_label = match m.status {
                PlaybackStatus::Playing => "Playing",
                PlaybackStatus::Paused => "Paused",
                PlaybackStatus::Stopped => "Stopped",
                PlaybackStatus::Unknown => "Idle",
            };
            let sev = match m.status {
                PlaybackStatus::Playing => WidgetSeverity::Accent,
                PlaybackStatus::Paused => WidgetSeverity::Normal,
                PlaybackStatus::Stopped | PlaybackStatus::Unknown => WidgetSeverity::Muted,
            };
            let title = m
                .title
                .as_deref()
                .map(|t| sanitize_display_text(t, DEFAULT_MAX_VALUE_CHARS))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "No Track".to_owned());
            let artist = m
                .artist
                .as_deref()
                .map(|a| sanitize_display_text(a, DEFAULT_MAX_VALUE_CHARS))
                .filter(|s| !s.is_empty());
            let player = m
                .player
                .as_deref()
                .map(|p| sanitize_display_text(p, DEFAULT_MAX_LABEL_CHARS))
                .filter(|s| !s.is_empty());

            let mut rows = vec![PanelRow {
                label: "Track".to_owned(),
                value: title.clone(),
                badge: Some(status_label.to_owned()),
                severity: sev,
            }];
            if let Some(art) = &artist {
                rows.push(PanelRow {
                    label: "Artist".to_owned(),
                    value: art.clone(),
                    badge: None,
                    severity: WidgetSeverity::Normal,
                });
            }
            if let Some(alb) = m
                .album
                .as_deref()
                .map(|a| sanitize_display_text(a, DEFAULT_MAX_VALUE_CHARS))
                .filter(|s| !s.is_empty())
            {
                rows.push(PanelRow {
                    label: "Album".to_owned(),
                    value: alb,
                    badge: None,
                    severity: WidgetSeverity::Muted,
                });
            }
            let compact = match artist {
                Some(art) => sanitize_display_text(&format!("{title} - {art}"), 48),
                None => sanitize_display_text(&title, 48),
            };
            (sev, player, rows, compact, Some(status_label.to_owned()))
        }
        None => (
            WidgetSeverity::Muted,
            None,
            vec![PanelRow {
                label: "Status".to_owned(),
                value: "No active player".to_owned(),
                badge: None,
                severity: WidgetSeverity::Muted,
            }],
            "Idle".to_owned(),
            None,
        ),
    };

    let controls = vec![
        make_control("media-prev", "Prev", WidgetAction::MediaPrevious, policy),
        make_control(
            "media-play-pause",
            "Play/Pause",
            WidgetAction::MediaPlayPause,
            policy,
        ),
        make_control("media-next", "Next", WidgetAction::MediaNext, policy),
    ];
    let theme_token = resolve_theme_token(theme_override, severity, cfg);

    let panel = SidebarPanel {
        id: "spotify-media".to_owned(),
        kind: WidgetKind::SpotifyMedia,
        title: "Media".to_owned(),
        subtitle,
        icon_token: ICON_MEDIA_MUSIC.to_owned(),
        theme_token: theme_token.clone(),
        rows,
        controls,
    };
    let slot = StatusBarSlot {
        id: "spotify-media".to_owned(),
        kind: WidgetKind::SpotifyMedia,
        label: "Media".to_owned(),
        icon_token: ICON_MEDIA_MUSIC.to_owned(),
        value: compact_value,
        badge,
        severity,
        theme_token,
        click_action: Some(WidgetAction::MediaPlayPause),
        interactive: true,
    };
    (panel, slot)
}

pub(super) fn render_audio(
    audio: Option<&AudioState>,
    extra: &WidgetExtraState,
    theme_override: Option<&str>,
    cfg: &WidgetsConfig,
    policy: WidgetAccessPolicy,
) -> (SidebarPanel, StatusBarSlot) {
    let (severity, subtitle, mut rows, compact_value, badge) = match audio {
        Some(a) => {
            let sev = if a.muted {
                WidgetSeverity::Muted
            } else {
                WidgetSeverity::Normal
            };
            let sink = a
                .sink_name
                .as_deref()
                .map(|s| sanitize_display_text(s, DEFAULT_MAX_LABEL_CHARS))
                .filter(|s| !s.is_empty());
            let vol_str = format!("{}%", a.volume_percent);
            let badge = if a.muted {
                Some("MUTED".to_owned())
            } else {
                None
            };
            let rows = vec![PanelRow {
                label: "Volume".to_owned(),
                value: vol_str.clone(),
                badge: badge.clone(),
                severity: sev,
            }];
            (sev, sink, rows, vol_str, badge)
        }
        None => (
            WidgetSeverity::Muted,
            None,
            vec![PanelRow {
                label: "Volume".to_owned(),
                value: "Unavailable".to_owned(),
                badge: None,
                severity: WidgetSeverity::Muted,
            }],
            "--".to_owned(),
            None,
        ),
    };

    let mut controls = vec![make_control(
        "audio-mute",
        "Toggle Mute",
        WidgetAction::AudioToggleMute,
        policy,
    )];

    for sink in &extra.audio_sinks {
        let clean_name = sanitize_display_text(&sink.name, DEFAULT_MAX_LABEL_CHARS);
        rows.push(PanelRow {
            label: "Sink".to_owned(),
            value: clean_name.clone(),
            badge: if sink.active {
                Some("ACTIVE".to_owned())
            } else {
                None
            },
            severity: if sink.active {
                WidgetSeverity::Accent
            } else {
                WidgetSeverity::Normal
            },
        });
        if !sink.active && is_valid_cli_operand(&sink.id) {
            controls.push(make_control(
                format!("audio-sink-{}", sink.id),
                format!("Use {clean_name}"),
                WidgetAction::AudioSelectSink {
                    sink_id: sink.id.clone(),
                },
                policy,
            ));
        }
    }

    let theme_token = resolve_theme_token(theme_override, severity, cfg);
    let panel = SidebarPanel {
        id: "audio".to_owned(),
        kind: WidgetKind::Audio,
        title: "Audio".to_owned(),
        subtitle,
        icon_token: ICON_AUDIO_VOLUME.to_owned(),
        theme_token: theme_token.clone(),
        rows,
        controls,
    };
    let slot = StatusBarSlot {
        id: "audio".to_owned(),
        kind: WidgetKind::Audio,
        label: "Audio".to_owned(),
        icon_token: ICON_AUDIO_VOLUME.to_owned(),
        value: compact_value,
        badge,
        severity,
        theme_token,
        click_action: Some(WidgetAction::AudioToggleMute),
        interactive: true,
    };
    (panel, slot)
}

pub(super) fn render_bluetooth(
    bluetooth: Option<&BluetoothState>,
    theme_override: Option<&str>,
    cfg: &WidgetsConfig,
    policy: WidgetAccessPolicy,
) -> (SidebarPanel, StatusBarSlot) {
    let mut rows = Vec::new();
    let mut controls = Vec::new();

    let (severity, subtitle, compact_value, badge, click_action) = match bluetooth {
        Some(bt) => {
            let connected_count = bt.devices.iter().filter(|d| d.connected).count();
            let sev = if !bt.powered {
                WidgetSeverity::Muted
            } else if connected_count > 0 {
                WidgetSeverity::Accent
            } else {
                WidgetSeverity::Normal
            };
            controls.push(make_control(
                "bt-power",
                if bt.powered { "Power Off" } else { "Power On" },
                WidgetAction::BluetoothSetPower {
                    enabled: !bt.powered,
                },
                policy,
            ));

            for dev in &bt.devices {
                let clean_name = sanitize_display_text(&dev.name, DEFAULT_MAX_LABEL_CHARS);
                let dev_badge = dev.battery_percent.map(|p| format!("{p}%"));
                rows.push(PanelRow {
                    label: if dev.connected {
                        "Connected".to_owned()
                    } else {
                        "Paired".to_owned()
                    },
                    value: clean_name.clone(),
                    badge: dev_badge,
                    severity: if dev.connected {
                        WidgetSeverity::Accent
                    } else {
                        WidgetSeverity::Muted
                    },
                });
                if is_valid_bluetooth_address(&dev.address) {
                    let (ctrl_id, ctrl_label, action) = if dev.connected {
                        (
                            format!("bt-disconnect-{}", dev.address),
                            format!("Disconnect {clean_name}"),
                            WidgetAction::BluetoothDisconnect {
                                address: dev.address.clone(),
                            },
                        )
                    } else {
                        (
                            format!("bt-connect-{}", dev.address),
                            format!("Connect {clean_name}"),
                            WidgetAction::BluetoothConnect {
                                address: dev.address.clone(),
                            },
                        )
                    };
                    controls.push(make_control(ctrl_id, ctrl_label, action, policy));
                }
            }

            if rows.is_empty() {
                rows.push(PanelRow {
                    label: "Adapter".to_owned(),
                    value: if bt.powered {
                        "No devices".to_owned()
                    } else {
                        "Powered off".to_owned()
                    },
                    badge: None,
                    severity: sev,
                });
            }

            let compact = if !bt.powered {
                "Off".to_owned()
            } else if connected_count > 0 {
                format!("{connected_count} connected")
            } else {
                "On".to_owned()
            };
            (
                sev,
                Some(
                    if bt.powered {
                        "Powered On"
                    } else {
                        "Powered Off"
                    }
                    .to_owned(),
                ),
                compact,
                if connected_count > 0 {
                    Some(connected_count.to_string())
                } else {
                    None
                },
                Some(WidgetAction::BluetoothSetPower {
                    enabled: !bt.powered,
                }),
            )
        }
        None => {
            rows.push(PanelRow {
                label: "Adapter".to_owned(),
                value: "Unavailable".to_owned(),
                badge: None,
                severity: WidgetSeverity::Muted,
            });
            (WidgetSeverity::Muted, None, "--".to_owned(), None, None)
        }
    };

    let theme_token = resolve_theme_token(theme_override, severity, cfg);
    let interactive = matches!(policy, WidgetAccessPolicy::Unlocked) && click_action.is_some();
    let click_action = if interactive { click_action } else { None };

    let panel = SidebarPanel {
        id: "bluetooth".to_owned(),
        kind: WidgetKind::Bluetooth,
        title: "Bluetooth".to_owned(),
        subtitle,
        icon_token: ICON_BLUETOOTH.to_owned(),
        theme_token: theme_token.clone(),
        rows,
        controls,
    };
    let slot = StatusBarSlot {
        id: "bluetooth".to_owned(),
        kind: WidgetKind::Bluetooth,
        label: "BT".to_owned(),
        icon_token: ICON_BLUETOOTH.to_owned(),
        value: compact_value,
        badge,
        severity,
        theme_token,
        click_action,
        interactive,
    };
    (panel, slot)
}

pub(super) fn render_network(
    network: Option<&NetworkState>,
    extra: &WidgetExtraState,
    theme_override: Option<&str>,
    cfg: &WidgetsConfig,
    policy: WidgetAccessPolicy,
) -> (SidebarPanel, StatusBarSlot) {
    let mut rows = Vec::new();
    let mut controls = Vec::new();
    let vpn_active = extra.vpn.as_ref().is_some_and(|v| v.active);

    let (severity, subtitle, compact_value) = match network {
        Some(net) if net.connected => {
            let kind_label = match net.kind {
                NetworkKind::Wifi => "Wi-Fi",
                NetworkKind::Ethernet => "Ethernet",
                NetworkKind::Cellular => "Cellular",
                NetworkKind::Offline => "Offline",
                NetworkKind::Other => "Network",
            };
            let clean_iface = net
                .interface
                .as_deref()
                .map(|i| sanitize_display_text(i, DEFAULT_MAX_LABEL_CHARS))
                .filter(|s| !s.is_empty());
            let clean_ssid = extra
                .network_ssid
                .as_deref()
                .map(|s| sanitize_display_text(s, DEFAULT_MAX_LABEL_CHARS))
                .filter(|s| !s.is_empty());

            let link_value = clean_ssid
                .clone()
                .or_else(|| clean_iface.clone())
                .unwrap_or_else(|| kind_label.to_owned());
            let signal_badge = net.signal_percent.map(|s| format!("{s}%"));
            rows.push(PanelRow {
                label: kind_label.to_owned(),
                value: link_value.clone(),
                badge: signal_badge,
                severity: WidgetSeverity::Normal,
            });
            controls.push(make_control(
                "net-wifi-off",
                "Disable Wi-Fi",
                WidgetAction::NetworkSetWifi { enabled: false },
                policy,
            ));

            let sev = if vpn_active {
                WidgetSeverity::Accent
            } else {
                WidgetSeverity::Normal
            };
            (sev, clean_iface, link_value)
        }
        Some(_) => {
            rows.push(PanelRow {
                label: "Status".to_owned(),
                value: "Offline".to_owned(),
                badge: None,
                severity: WidgetSeverity::Muted,
            });
            controls.push(make_control(
                "net-wifi-on",
                "Enable Wi-Fi",
                WidgetAction::NetworkSetWifi { enabled: true },
                policy,
            ));
            (WidgetSeverity::Muted, None, "Offline".to_owned())
        }
        None => {
            rows.push(PanelRow {
                label: "Status".to_owned(),
                value: "Unavailable".to_owned(),
                badge: None,
                severity: WidgetSeverity::Muted,
            });
            (WidgetSeverity::Muted, None, "--".to_owned())
        }
    };

    if let Some(vpn) = &extra.vpn {
        let vpn_label = vpn
            .name
            .as_deref()
            .map(|n| sanitize_display_text(n, DEFAULT_MAX_LABEL_CHARS))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if vpn.active {
                    "Connected".to_owned()
                } else {
                    "Disconnected".to_owned()
                }
            });
        let proto = vpn
            .protocol
            .as_deref()
            .map(|p| sanitize_display_text(p, 24))
            .filter(|s| !s.is_empty());
        rows.push(PanelRow {
            label: "VPN".to_owned(),
            value: vpn_label,
            badge: proto,
            severity: if vpn.active {
                WidgetSeverity::Accent
            } else {
                WidgetSeverity::Muted
            },
        });
    }

    let badge = if vpn_active {
        Some("VPN".to_owned())
    } else {
        None
    };
    let theme_token = resolve_theme_token(theme_override, severity, cfg);

    let panel = SidebarPanel {
        id: "network".to_owned(),
        kind: WidgetKind::Network,
        title: "Network".to_owned(),
        subtitle,
        icon_token: ICON_NETWORK.to_owned(),
        theme_token: theme_token.clone(),
        rows,
        controls,
    };
    let slot = StatusBarSlot {
        id: "network".to_owned(),
        kind: WidgetKind::Network,
        label: "Net".to_owned(),
        icon_token: ICON_NETWORK.to_owned(),
        value: compact_value,
        badge,
        severity,
        theme_token,
        click_action: None,
        interactive: false,
    };
    (panel, slot)
}

pub(super) fn render_battery(
    battery: Option<&BatteryState>,
    extra: &WidgetExtraState,
    theme_override: Option<&str>,
    cfg: &WidgetsConfig,
) -> (SidebarPanel, StatusBarSlot) {
    let mut rows = Vec::new();
    let (severity, subtitle, compact_value, badge) = match battery {
        Some(bat) => {
            let status_str = match bat.status {
                PowerStatus::Charging => "Charging",
                PowerStatus::Discharging => "Discharging",
                PowerStatus::Full => "Full",
                PowerStatus::NotCharging => "Plugged In",
                PowerStatus::Unknown => "Unknown",
            };
            let sev = if bat.status == PowerStatus::Discharging && bat.percentage <= 10 {
                WidgetSeverity::Critical
            } else if bat.status == PowerStatus::Discharging && bat.percentage <= 20 {
                WidgetSeverity::Warning
            } else if bat.status == PowerStatus::Charging {
                WidgetSeverity::Accent
            } else {
                WidgetSeverity::Normal
            };
            let pct = format!("{}%", bat.percentage);
            rows.push(PanelRow {
                label: "Charge".to_owned(),
                value: pct.clone(),
                badge: Some(status_str.to_owned()),
                severity: sev,
            });
            if let Some(secs) = bat.time_to_empty_secs {
                rows.push(PanelRow {
                    label: "Remaining".to_owned(),
                    value: format!("{}m", secs / 60),
                    badge: None,
                    severity: WidgetSeverity::Normal,
                });
            } else if let Some(secs) = bat.time_to_full_secs {
                rows.push(PanelRow {
                    label: "Until Full".to_owned(),
                    value: format!("{}m", secs / 60),
                    badge: None,
                    severity: WidgetSeverity::Normal,
                });
            }
            (sev, Some(status_str.to_owned()), pct, None)
        }
        None => {
            rows.push(PanelRow {
                label: "Charge".to_owned(),
                value: "Unavailable".to_owned(),
                badge: None,
                severity: WidgetSeverity::Muted,
            });
            (WidgetSeverity::Muted, None, "--".to_owned(), None)
        }
    };

    if let Some(profile) = extra.power_profile {
        rows.push(PanelRow {
            label: "Profile".to_owned(),
            value: profile.display_label().to_owned(),
            badge: None,
            severity: WidgetSeverity::Normal,
        });
    }

    let theme_token = resolve_theme_token(theme_override, severity, cfg);
    let panel = SidebarPanel {
        id: "battery".to_owned(),
        kind: WidgetKind::Battery,
        title: "Battery".to_owned(),
        subtitle,
        icon_token: ICON_BATTERY.to_owned(),
        theme_token: theme_token.clone(),
        rows,
        controls: Vec::new(),
    };
    let slot = StatusBarSlot {
        id: "battery".to_owned(),
        kind: WidgetKind::Battery,
        label: "Bat".to_owned(),
        icon_token: ICON_BATTERY.to_owned(),
        value: compact_value,
        badge,
        severity,
        theme_token,
        click_action: None,
        interactive: false,
    };
    (panel, slot)
}

pub(super) fn render_custom(
    def: &CustomWidgetConfig,
    state: Option<&CustomWidgetState>,
    theme_override: Option<&str>,
    cfg: &WidgetsConfig,
    policy: WidgetAccessPolicy,
) -> (SidebarPanel, StatusBarSlot) {
    let clean_label = sanitize_display_text(&def.label, DEFAULT_MAX_LABEL_CHARS);
    let (value_text, badge, severity) = match state {
        Some(st) => {
            let text_raw = st
                .payload
                .get("text")
                .and_then(serde_json::Value::as_str)
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| st.payload.to_string());
            let clean_text = sanitize_display_text(&text_raw, DEFAULT_MAX_CUSTOM_TEXT_CHARS);
            let badge = st
                .payload
                .get("badge")
                .and_then(serde_json::Value::as_str)
                .map(|b| sanitize_display_text(b, 16))
                .filter(|s| !s.is_empty());
            (
                if clean_text.is_empty() {
                    "--".to_owned()
                } else {
                    clean_text
                },
                badge,
                WidgetSeverity::Normal,
            )
        }
        None => ("Pending".to_owned(), None, WidgetSeverity::Muted),
    };

    let effective_override = theme_override.or(def.theme_token.as_deref());
    let theme_token = resolve_theme_token(effective_override, severity, cfg);
    let refresh_action = WidgetAction::CustomAction {
        id: def.id.clone(),
        action: "refresh".to_owned(),
    };
    let controls = vec![make_control(
        format!("custom-refresh-{}", def.id),
        "Refresh",
        refresh_action.clone(),
        policy,
    )];

    let panel = SidebarPanel {
        id: def.id.clone(),
        kind: WidgetKind::Custom(def.id.clone()),
        title: clean_label.clone(),
        subtitle: None,
        icon_token: ICON_WIDGET_CUSTOM.to_owned(),
        theme_token: theme_token.clone(),
        rows: vec![PanelRow {
            label: clean_label.clone(),
            value: value_text.clone(),
            badge: badge.clone(),
            severity,
        }],
        controls,
    };
    let interactive = matches!(policy, WidgetAccessPolicy::Unlocked);
    let slot = StatusBarSlot {
        id: def.id.clone(),
        kind: WidgetKind::Custom(def.id.clone()),
        label: clean_label,
        icon_token: ICON_WIDGET_CUSTOM.to_owned(),
        value: sanitize_display_text(&value_text, 48),
        badge,
        severity,
        theme_token,
        click_action: if interactive {
            Some(refresh_action)
        } else {
            None
        },
        interactive,
    };
    (panel, slot)
}
