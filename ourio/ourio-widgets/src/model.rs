//! Data models for widget snapshots, actions, and backend kinds.

use serde::{Deserialize, Serialize};

use crate::error::WidgetError;

/// Identifies which widget backend is currently active.
///
/// # Examples
///
/// ```
/// use ourio_widgets::BackendKind;
///
/// assert_ne!(BackendKind::OuroInfra, BackendKind::CommandFallback);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackendKind {
    /// Pre-existing Ouro infrastructure (OuroControlCenter / OuroSystem / Module1).
    OuroInfra,
    /// Allowlisted non-Ouro command fallback (`playerctl`, `wpctl`, `bluetoothctl`, etc.).
    CommandFallback,
}

/// Identifies a widget domain.
///
/// # Examples
///
/// ```
/// use ourio_widgets::WidgetKind;
///
/// let custom = WidgetKind::Custom("pomodoro".to_owned());
/// assert_ne!(custom, WidgetKind::SpotifyMedia);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WidgetKind {
    /// Spotify / MPRIS media playback widget.
    SpotifyMedia,
    /// Audio volume, mute, and sink selection widget.
    Audio,
    /// Bluetooth adapter and device status widget.
    Bluetooth,
    /// Network connectivity widget.
    Network,
    /// Battery and power status widget.
    Battery,
    /// Display brightness control widget.
    Brightness,
    /// Extensible custom widget identified by a stable ID.
    Custom(String),
}

/// Media playback state reported by MPRIS or Ouro media services.
///
/// # Examples
///
/// ```
/// use ourio_widgets::PlaybackStatus;
///
/// assert_eq!(PlaybackStatus::Playing, PlaybackStatus::Playing);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaybackStatus {
    /// Media is actively playing.
    Playing,
    /// Media is paused.
    Paused,
    /// Media playback is stopped.
    Stopped,
    /// Playback status could not be determined.
    Unknown,
}

/// Snapshot of the active media player.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{MediaState, PlaybackStatus};
///
/// let state = MediaState {
///     status: PlaybackStatus::Playing,
///     player: Some("spotify".to_owned()),
///     title: Some("Track".to_owned()),
///     artist: None,
///     album: None,
/// };
/// assert_eq!(state.status, PlaybackStatus::Playing);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaState {
    /// Current playback status.
    pub status: PlaybackStatus,
    /// Active player identifier, if known.
    pub player: Option<String>,
    /// Current track title, if available.
    pub title: Option<String>,
    /// Current track artist, if available.
    pub artist: Option<String>,
    /// Current album name, if available.
    pub album: Option<String>,
}

/// Snapshot of the default audio output sink.
///
/// # Examples
///
/// ```
/// use ourio_widgets::AudioState;
///
/// let audio = AudioState {
///     volume_percent: 50,
///     muted: false,
///     sink_name: None,
/// };
/// assert_eq!(audio.volume_percent, 50);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioState {
    /// Output volume percentage (`0..=150`).
    pub volume_percent: u8,
    /// Whether the default sink is muted.
    pub muted: bool,
    /// Active sink display name, if known.
    pub sink_name: Option<String>,
}

/// Single Bluetooth device entry.
///
/// # Examples
///
/// ```
/// use ourio_widgets::BluetoothDevice;
///
/// let dev = BluetoothDevice {
///     address: "AA:BB:CC:DD:EE:FF".to_owned(),
///     name: "Headphones".to_owned(),
///     connected: true,
///     battery_percent: Some(85),
/// };
/// assert!(dev.connected);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BluetoothDevice {
    /// Bluetooth MAC address.
    pub address: String,
    /// Device display name.
    pub name: String,
    /// Whether the device is currently connected.
    pub connected: bool,
    /// Reported battery percentage, if available.
    pub battery_percent: Option<u8>,
}

/// Snapshot of Bluetooth adapter and paired/connected devices.
///
/// # Examples
///
/// ```
/// use ourio_widgets::BluetoothState;
///
/// let bt = BluetoothState {
///     powered: true,
///     devices: Vec::new(),
/// };
/// assert!(bt.powered);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BluetoothState {
    /// Whether the Bluetooth adapter is powered on.
    pub powered: bool,
    /// Known or connected Bluetooth devices.
    pub devices: Vec<BluetoothDevice>,
}

/// High-level network link type.
///
/// # Examples
///
/// ```
/// use ourio_widgets::NetworkKind;
///
/// assert_ne!(NetworkKind::Wifi, NetworkKind::Offline);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NetworkKind {
    /// Wireless LAN connection.
    Wifi,
    /// Wired Ethernet connection.
    Ethernet,
    /// Cellular modem connection.
    Cellular,
    /// No active network connection.
    Offline,
    /// Other active network interface type.
    Other,
}

/// Snapshot of network connectivity.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{NetworkKind, NetworkState};
///
/// let net = NetworkState {
///     connected: true,
///     kind: NetworkKind::Ethernet,
///     interface: Some("eth0".to_owned()),
///     signal_percent: None,
/// };
/// assert!(net.connected);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkState {
    /// Whether a network link is currently active.
    pub connected: bool,
    /// Active connection type.
    pub kind: NetworkKind,
    /// Active network interface name, if known.
    pub interface: Option<String>,
    /// Signal strength percentage (`0..=100`), if applicable.
    pub signal_percent: Option<u8>,
}

/// Battery charging state.
///
/// # Examples
///
/// ```
/// use ourio_widgets::PowerStatus;
///
/// assert_ne!(PowerStatus::Charging, PowerStatus::Discharging);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PowerStatus {
    /// Battery is charging.
    Charging,
    /// Battery is discharging.
    Discharging,
    /// Battery is full.
    Full,
    /// Battery is plugged in but not charging.
    NotCharging,
    /// Power state is unknown.
    Unknown,
}

/// Snapshot of battery and power status.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{BatteryState, PowerStatus};
///
/// let battery = BatteryState {
///     percentage: 90,
///     status: PowerStatus::Charging,
///     time_to_empty_secs: None,
///     time_to_full_secs: Some(600),
/// };
/// assert_eq!(battery.percentage, 90);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatteryState {
    /// Remaining charge percentage (`0..=100`).
    pub percentage: u8,
    /// Current power state.
    pub status: PowerStatus,
    /// Estimated seconds until empty, if discharging.
    pub time_to_empty_secs: Option<u64>,
    /// Estimated seconds until full, if charging.
    pub time_to_full_secs: Option<u64>,
}

/// Extensible custom widget snapshot payload.
///
/// # Examples
///
/// ```
/// use ourio_widgets::CustomWidgetState;
///
/// let custom = CustomWidgetState {
///     id: "weather".to_owned(),
///     label: "Weather".to_owned(),
///     payload: serde_json::json!({ "temp_c": 21 }),
/// };
/// assert_eq!(custom.id, "weather");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomWidgetState {
    /// Unique custom widget identifier.
    pub id: String,
    /// Display label for the custom widget.
    pub label: String,
    /// Structured JSON payload.
    pub payload: serde_json::Value,
}

/// Aggregated read-only snapshot across all widgets.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{BackendKind, WidgetSnapshot};
///
/// let snap = WidgetSnapshot::empty(BackendKind::OuroInfra);
/// let json = snap.to_json()?;
/// let decoded = WidgetSnapshot::from_json(&json)?;
/// assert_eq!(decoded, snap);
/// # Ok::<(), ourio_widgets::WidgetError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetSnapshot {
    /// Backend that produced this snapshot.
    pub backend: BackendKind,
    /// Media widget state, if available.
    pub media: Option<MediaState>,
    /// Audio widget state, if available.
    pub audio: Option<AudioState>,
    /// Bluetooth widget state, if available.
    pub bluetooth: Option<BluetoothState>,
    /// Network widget state, if available.
    pub network: Option<NetworkState>,
    /// Battery widget state, if available.
    pub battery: Option<BatteryState>,
    /// Custom widget snapshots.
    pub custom: Vec<CustomWidgetState>,
}

impl WidgetSnapshot {
    /// Creates an empty snapshot tagged with `backend`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::{BackendKind, WidgetSnapshot};
    ///
    /// let snap = WidgetSnapshot::empty(BackendKind::CommandFallback);
    /// assert!(snap.media.is_none());
    /// ```
    #[must_use]
    pub fn empty(backend: BackendKind) -> Self {
        Self {
            backend,
            media: None,
            audio: None,
            bluetooth: None,
            network: None,
            battery: None,
            custom: Vec::new(),
        }
    }

    /// Serializes this snapshot to JSON.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::{BackendKind, WidgetSnapshot};
    ///
    /// let json = WidgetSnapshot::empty(BackendKind::OuroInfra).to_json()?;
    /// assert!(json.contains("OuroInfra"));
    /// # Ok::<(), ourio_widgets::WidgetError>(())
    /// ```
    pub fn to_json(&self) -> Result<String, WidgetError> {
        Ok(serde_json::to_string(self)?)
    }

    /// Deserializes a snapshot from JSON.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::{BackendKind, WidgetSnapshot};
    ///
    /// let snap = WidgetSnapshot::empty(BackendKind::OuroInfra);
    /// let decoded = WidgetSnapshot::from_json(&snap.to_json()?)?;
    /// assert_eq!(decoded.backend, BackendKind::OuroInfra);
    /// # Ok::<(), ourio_widgets::WidgetError>(())
    /// ```
    pub fn from_json(raw: &str) -> Result<Self, WidgetError> {
        Ok(serde_json::from_str(raw)?)
    }
}

/// User-initiated widget action dispatched through [`crate::backend::AdaptiveWidgetHub`].
///
/// # Examples
///
/// ```
/// use ourio_widgets::WidgetAction;
///
/// assert!(WidgetAction::MediaPlayPause.is_allowed_when_locked());
/// assert!(!WidgetAction::BluetoothSetPower { enabled: false }.is_allowed_when_locked());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WidgetAction {
    /// Resume media playback (safe on lock screen).
    MediaPlay,
    /// Pause media playback (safe on lock screen).
    MediaPause,
    /// Toggle media play/pause (safe on lock screen).
    MediaPlayPause,
    /// Skip to next media track (safe on lock screen).
    MediaNext,
    /// Skip to previous media track (safe on lock screen).
    MediaPrevious,
    /// Set default sink volume percentage (safe on lock screen).
    AudioSetVolume {
        /// Target volume percentage (`0..=150`).
        percent: u8,
    },
    /// Toggle default sink mute (safe on lock screen).
    AudioToggleMute,
    /// Set display brightness percentage (safe on lock screen).
    BrightnessSet {
        /// Target brightness percentage (`0..=100`).
        percent: u8,
    },
    /// Switch the default audio output sink (requires unlocked session).
    AudioSelectSink {
        /// Target sink identifier.
        sink_id: String,
    },
    /// Enable or disable Bluetooth radio power (requires unlocked session).
    BluetoothSetPower {
        /// Whether to power Bluetooth on (`true`) or off (`false`).
        enabled: bool,
    },
    /// Connect to a Bluetooth device (requires unlocked session).
    BluetoothConnect {
        /// Target Bluetooth MAC address.
        address: String,
    },
    /// Disconnect a Bluetooth device (requires unlocked session).
    BluetoothDisconnect {
        /// Target Bluetooth MAC address.
        address: String,
    },
    /// Pair a new Bluetooth device (requires unlocked session).
    BluetoothPair {
        /// Target Bluetooth MAC address.
        address: String,
    },
    /// Enable or disable Wi-Fi radio (requires unlocked session).
    NetworkSetWifi {
        /// Whether to enable (`true`) or disable (`false`) Wi-Fi.
        enabled: bool,
    },
    /// Activate a saved network connection (requires unlocked session).
    NetworkConnect {
        /// Target network connection identifier.
        connection_id: String,
    },
    /// Invoke a custom widget mutation (requires unlocked session).
    CustomAction {
        /// Custom widget identifier.
        id: String,
        /// Action name to invoke.
        action: String,
    },
}

impl WidgetAction {
    /// Returns the widget domain targeted by this action.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::{WidgetAction, WidgetKind};
    ///
    /// assert_eq!(WidgetAction::MediaNext.widget_kind(), WidgetKind::SpotifyMedia);
    /// ```
    #[must_use]
    pub fn widget_kind(&self) -> WidgetKind {
        match self {
            Self::MediaPlay
            | Self::MediaPause
            | Self::MediaPlayPause
            | Self::MediaNext
            | Self::MediaPrevious => WidgetKind::SpotifyMedia,
            Self::AudioSetVolume { .. } | Self::AudioToggleMute | Self::AudioSelectSink { .. } => {
                WidgetKind::Audio
            }
            Self::BrightnessSet { .. } => WidgetKind::Brightness,
            Self::BluetoothSetPower { .. }
            | Self::BluetoothConnect { .. }
            | Self::BluetoothDisconnect { .. }
            | Self::BluetoothPair { .. } => WidgetKind::Bluetooth,
            Self::NetworkSetWifi { .. } | Self::NetworkConnect { .. } => WidgetKind::Network,
            Self::CustomAction { id, .. } => WidgetKind::Custom(id.clone()),
        }
    }

    /// Returns a static action identifier suitable for structured logging and errors.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::WidgetAction;
    ///
    /// assert_eq!(WidgetAction::AudioToggleMute.action_name(), "audio.toggle_mute");
    /// ```
    #[must_use]
    pub const fn action_name(&self) -> &'static str {
        match self {
            Self::MediaPlay => "media.play",
            Self::MediaPause => "media.pause",
            Self::MediaPlayPause => "media.play_pause",
            Self::MediaNext => "media.next",
            Self::MediaPrevious => "media.previous",
            Self::AudioSetVolume { .. } => "audio.set_volume",
            Self::AudioToggleMute => "audio.toggle_mute",
            Self::BrightnessSet { .. } => "brightness.set",
            Self::AudioSelectSink { .. } => "audio.select_sink",
            Self::BluetoothSetPower { .. } => "bluetooth.set_power",
            Self::BluetoothConnect { .. } => "bluetooth.connect",
            Self::BluetoothDisconnect { .. } => "bluetooth.disconnect",
            Self::BluetoothPair { .. } => "bluetooth.pair",
            Self::NetworkSetWifi { .. } => "network.set_wifi",
            Self::NetworkConnect { .. } => "network.connect",
            Self::CustomAction { .. } => "custom.action",
        }
    }

    /// Returns whether this action is permitted under [`crate::policy::WidgetAccessPolicy::Locked`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::WidgetAction;
    ///
    /// assert!(WidgetAction::BrightnessSet { percent: 50 }.is_allowed_when_locked());
    /// assert!(!WidgetAction::NetworkSetWifi { enabled: false }.is_allowed_when_locked());
    /// ```
    #[must_use]
    pub const fn is_allowed_when_locked(&self) -> bool {
        matches!(
            self,
            Self::MediaPlay
                | Self::MediaPause
                | Self::MediaPlayPause
                | Self::MediaNext
                | Self::MediaPrevious
                | Self::AudioSetVolume { .. }
                | Self::AudioToggleMute
                | Self::BrightnessSet { .. }
        )
    }
}
