//! Pure parsers for non-Ouro fallback command outputs.

use crate::error::{ParseErrorKind, WidgetError};
use crate::model::{
    AudioState, BatteryState, BluetoothDevice, BluetoothState, MediaState, NetworkKind,
    NetworkState, PlaybackStatus, PowerStatus, WidgetKind,
};

fn non_empty_field(s: Option<&str>) -> Option<String> {
    s.map(str::trim)
        .filter(|v| !v.is_empty())
        .map(ToOwned::to_owned)
}

/// Parses `playerctl` ASCII Unit Separator (`\x1f`) delimited metadata
/// (`status\x1fplayer\x1ftitle\x1fartist\x1falbum`).
///
/// # Examples
///
/// ```
/// use ourio_widgets::{PlaybackStatus, parse_playerctl_metadata};
///
/// let media = parse_playerctl_metadata("Playing\x1fspotify\x1fSong\x1fArtist\x1fAlbum")?;
/// assert_eq!(media.status, PlaybackStatus::Playing);
/// assert_eq!(media.title.as_deref(), Some("Song"));
/// # Ok::<(), ourio_widgets::WidgetError>(())
/// ```
pub fn parse_playerctl_metadata(raw: &str) -> Result<MediaState, WidgetError> {
    let line = raw
        .lines()
        .find(|l| !l.trim().is_empty())
        .ok_or(WidgetError::ParseError {
            widget: WidgetKind::SpotifyMedia,
            detail: ParseErrorKind::EmptyOutput,
        })?;

    let mut parts = line.splitn(5, '\x1f');
    let status_str = parts.next().ok_or(WidgetError::ParseError {
        widget: WidgetKind::SpotifyMedia,
        detail: ParseErrorKind::MalformedFormat,
    })?;
    let status = match status_str.trim().to_ascii_lowercase().as_str() {
        "playing" => PlaybackStatus::Playing,
        "paused" => PlaybackStatus::Paused,
        "stopped" => PlaybackStatus::Stopped,
        _ => PlaybackStatus::Unknown,
    };

    Ok(MediaState {
        status,
        player: non_empty_field(parts.next()),
        title: non_empty_field(parts.next()),
        artist: non_empty_field(parts.next()),
        album: non_empty_field(parts.next()),
    })
}

/// Parses `wpctl get-volume @DEFAULT_AUDIO_SINK@` output (e.g. `Volume: 0.65 [MUTED]`).
///
/// # Examples
///
/// ```
/// use ourio_widgets::parse_wpctl_volume;
///
/// let audio = parse_wpctl_volume("Volume: 0.42 [MUTED]")?;
/// assert_eq!(audio.volume_percent, 42);
/// assert!(audio.muted);
/// # Ok::<(), ourio_widgets::WidgetError>(())
/// ```
pub fn parse_wpctl_volume(raw: &str) -> Result<AudioState, WidgetError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(WidgetError::ParseError {
            widget: WidgetKind::Audio,
            detail: ParseErrorKind::EmptyOutput,
        });
    }

    let rest = trimmed
        .strip_prefix("Volume:")
        .ok_or(WidgetError::ParseError {
            widget: WidgetKind::Audio,
            detail: ParseErrorKind::MalformedFormat,
        })?
        .trim();

    let mut tokens = rest.split_whitespace();
    let num_str = tokens.next().ok_or(WidgetError::ParseError {
        widget: WidgetKind::Audio,
        detail: ParseErrorKind::MalformedFormat,
    })?;
    let fraction: f32 = num_str.parse().map_err(|_| WidgetError::ParseError {
        widget: WidgetKind::Audio,
        detail: ParseErrorKind::InvalidNumber,
    })?;
    if !fraction.is_finite() || fraction < 0.0 {
        return Err(WidgetError::ParseError {
            widget: WidgetKind::Audio,
            detail: ParseErrorKind::InvalidNumber,
        });
    }

    let pct_f = (fraction * 100.0).round().clamp(0.0, 150.0);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "pct_f is finite and clamped to 0.0..=150.0 before casting to u8"
    )]
    let volume_percent = pct_f as u8;
    let muted = tokens.any(|t| t.eq_ignore_ascii_case("[MUTED]"));

    Ok(AudioState {
        volume_percent,
        muted,
        sink_name: None,
    })
}

/// Parses `bluetoothctl show` and `bluetoothctl devices Connected` outputs.
///
/// # Examples
///
/// ```
/// use ourio_widgets::parse_bluetoothctl_devices;
///
/// let bt = parse_bluetoothctl_devices("\tPowered: yes\n", "Device AA:BB:CC:DD:EE:FF Mouse\n");
/// assert!(bt.powered);
/// assert_eq!(bt.devices.len(), 1);
/// ```
#[must_use]
pub fn parse_bluetoothctl_devices(powered_raw: &str, devices_raw: &str) -> BluetoothState {
    let powered = powered_raw
        .lines()
        .any(|line| line.trim().eq_ignore_ascii_case("Powered: yes"));

    let mut devices = Vec::new();
    for line in devices_raw.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("Device ") else {
            continue;
        };
        let mut parts = rest.splitn(2, ' ');
        let Some(address) = parts.next().filter(|a| !a.is_empty()) else {
            continue;
        };
        let name = parts.next().map(str::trim).unwrap_or_default();
        devices.push(BluetoothDevice {
            address: address.to_owned(),
            name: name.to_owned(),
            connected: true,
            battery_percent: None,
        });
    }

    BluetoothState { powered, devices }
}

fn split_nmcli_fields(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut escaped = false;
    for ch in line.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == ':' {
            fields.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    if escaped {
        current.push('\\');
    }
    fields.push(current);
    fields
}

/// Parses `nmcli -t -f DEVICE,TYPE,STATE device` output.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{NetworkKind, parse_nmcli_status};
///
/// let net = parse_nmcli_status("wlan0:wifi:connected\n");
/// assert!(net.connected);
/// assert_eq!(net.kind, NetworkKind::Wifi);
/// ```
#[must_use]
pub fn parse_nmcli_status(raw: &str) -> NetworkState {
    for line in raw.lines() {
        let fields = split_nmcli_fields(line.trim());
        let mut parts = fields.into_iter();
        let Some(iface) = parts.next().filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(kind_str) = parts.next() else {
            continue;
        };
        let Some(state) = parts.next() else {
            continue;
        };
        if kind_str.eq_ignore_ascii_case("loopback") {
            continue;
        }
        if !state.to_ascii_lowercase().starts_with("connected") {
            continue;
        }
        let kind = match kind_str.to_ascii_lowercase().as_str() {
            "wifi" => NetworkKind::Wifi,
            "ethernet" => NetworkKind::Ethernet,
            "gsm" | "cdma" | "cellular" => NetworkKind::Cellular,
            _ => NetworkKind::Other,
        };
        return NetworkState {
            connected: true,
            kind,
            interface: Some(iface),
            signal_percent: None,
        };
    }

    NetworkState {
        connected: false,
        kind: NetworkKind::Offline,
        interface: None,
        signal_percent: None,
    }
}

/// Parses `upower -i <device>` output for battery percentage and power state.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{PowerStatus, parse_upower_battery};
///
/// let bat = parse_upower_battery("  state: discharging\n  percentage: 75%\n")?;
/// assert_eq!(bat.percentage, 75);
/// assert_eq!(bat.status, PowerStatus::Discharging);
/// # Ok::<(), ourio_widgets::WidgetError>(())
/// ```
pub fn parse_upower_battery(raw: &str) -> Result<BatteryState, WidgetError> {
    if raw.trim().is_empty() {
        return Err(WidgetError::ParseError {
            widget: WidgetKind::Battery,
            detail: ParseErrorKind::EmptyOutput,
        });
    }

    let mut status = PowerStatus::Unknown;
    let mut percentage: Option<u8> = None;

    for line in raw.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        if key.eq_ignore_ascii_case("state") {
            status = match value.to_ascii_lowercase().as_str() {
                "charging" => PowerStatus::Charging,
                "discharging" => PowerStatus::Discharging,
                "fully-charged" | "full" => PowerStatus::Full,
                "pending-charge" | "not-charging" => PowerStatus::NotCharging,
                _ => PowerStatus::Unknown,
            };
        } else if key.eq_ignore_ascii_case("percentage") {
            let digits = value.trim_end_matches('%').trim();
            let parsed_f: f32 = digits.parse().map_err(|_| WidgetError::ParseError {
                widget: WidgetKind::Battery,
                detail: ParseErrorKind::InvalidNumber,
            })?;
            if !parsed_f.is_finite() || parsed_f < 0.0 {
                return Err(WidgetError::ParseError {
                    widget: WidgetKind::Battery,
                    detail: ParseErrorKind::InvalidNumber,
                });
            }
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "parsed_f is finite and clamped to 0.0..=100.0 before casting to u8"
            )]
            let clamped = parsed_f.round().clamp(0.0, 100.0) as u8;
            percentage = Some(clamped);
        }
    }

    let percentage = percentage.ok_or(WidgetError::ParseError {
        widget: WidgetKind::Battery,
        detail: ParseErrorKind::MalformedFormat,
    })?;

    Ok(BatteryState {
        percentage,
        status,
        time_to_empty_secs: None,
        time_to_full_secs: None,
    })
}
