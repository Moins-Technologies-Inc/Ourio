//! Core typed settings enums and full configuration structs.

use serde::{Deserialize, Serialize};

/// Stack launch mode for Ourio (`"default"` or `"plain"`, with `"full"` accepted as alias).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StackMode {
    /// Default integrated stack: Ourio + Zellij + Atuin.
    #[default]
    #[serde(alias = "full")]
    Default,
    /// Plain terminal mode bypassing Zellij and Atuin integrations.
    Plain,
}

/// Position of the Ourio workspace sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SidebarPosition {
    /// Docked on the left edge.
    #[default]
    Left,
    /// Docked on the right edge.
    Right,
    /// Hidden from the viewport.
    Hidden,
}

/// Policy controlling whether custom UI widgets may be enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WidgetsPolicy {
    /// Widgets are locked to the minimal built-in baseline.
    #[default]
    Locked,
    /// User-selected widgets may be enabled.
    Unlocked,
}

/// Zellij session integration mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ZellijMode {
    /// Ourio launches and manages the Zellij multiplexer session.
    #[default]
    Managed,
    /// Attach to an existing external Zellij session.
    Attach,
    /// Disable Zellij multiplexer integration.
    Off,
}

/// Rendering bridge mode between Ourio and Zellij.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ZellijRenderMode {
    /// Phase 1 terminal bridge (default, stable).
    #[default]
    Phase1Bridge,
    /// Phase 2 direct renderframe pipeline (opt-in).
    Phase2Renderframe,
}

/// Default history search scope for Atuin integration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AtuinHistoryScope {
    /// Scoped to the current workspace.
    #[default]
    Workspace,
    /// Combined workspace and session history.
    Combined,
    /// Global local history across all workspaces.
    Global,
    /// Scoped strictly to the active terminal session.
    Session,
}

/// Query backend used by Ourio to read Atuin command history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AtuinQueryBackend {
    /// Direct read-only local SQLite queries (default).
    #[default]
    Sqlite,
    /// Shell out to the `atuin` CLI binary.
    Cli,
    /// Query the local Atuin background daemon.
    Daemon,
}

/// Root settings document (`[terminal.ourio.*]`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OurioSettings {
    /// Top-level `terminal` namespace.
    pub terminal: TerminalNamespace,
}

/// `terminal.*` namespace.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TerminalNamespace {
    /// `terminal.ourio.*` namespace.
    pub ourio: OurioNamespace,
}

/// `terminal.ourio.*` namespace containing all Ourio, Zellij, and Atuin sections.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OurioNamespace {
    /// Stack orchestration settings (`terminal.ourio.stack`).
    pub stack: StackSettings,
    /// User interface settings (`terminal.ourio.ui`).
    pub ui: UiSettings,
    /// Zellij multiplexer integration settings (`terminal.ourio.zellij`).
    pub zellij: ZellijSettings,
    /// Atuin shell history integration settings (`terminal.ourio.atuin`).
    pub atuin: AtuinSettings,
    /// Automation and control IPC settings (`terminal.ourio.automation`).
    pub automation: AutomationSettings,
    /// OuroWarden integration settings (`terminal.ourio.ourowarden`).
    pub ourowarden: OuroWardenSettings,
    /// Session recording settings (`terminal.ourio.recording`).
    pub recording: RecordingSettings,
    /// URI scheme link handling settings (`terminal.ourio.links`).
    pub links: LinksSettings,
}

/// Settings for `Terminal > Ourio > Stack`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StackSettings {
    /// Launch mode (`default` or `plain`).
    pub mode: StackMode,
    /// Whether the `--plain` CLI escape hatch is permitted.
    pub plain_escape_hatch: bool,
    /// Opt-in non-destructive migration of existing user configs.
    pub migrate_existing: bool,
    /// Optional explicit shell executable name or path.
    pub shell: Option<String>,
}

impl Default for StackSettings {
    fn default() -> Self {
        Self {
            mode: StackMode::Default,
            plain_escape_hatch: true,
            migrate_existing: false,
            shell: None,
        }
    }
}

/// Settings for `Terminal > Ourio > UI`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UiSettings {
    /// Position of the workspace switcher sidebar.
    pub sidebar_position: SidebarPosition,
    /// Width of the workspace switcher sidebar in logical pixels (`120..=640`).
    pub sidebar_width_px: u16,
    /// Whether the workspace overview grid is enabled.
    pub overview_grid: bool,
    /// Whether UI transition animations are enabled.
    pub animations: bool,
    /// Accessibility preference to minimize motion and animations.
    pub reduced_motion: bool,
    /// Whether Ourio follows the desktop theme automatically.
    pub theme_sync: bool,
    /// Whether quake-style dropdown mode is enabled.
    pub quake_dropdown: bool,
    /// Whether a system tray icon is shown.
    pub tray_icon: bool,
    /// Policy controlling whether widgets can be enabled (`locked` or `unlocked`).
    pub widgets_policy: WidgetsPolicy,
    /// Explicitly enabled widget identifiers (requires `widgets_policy = "unlocked"`).
    pub enabled_widgets: Vec<String>,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            sidebar_position: SidebarPosition::Left,
            sidebar_width_px: 240,
            overview_grid: true,
            animations: true,
            reduced_motion: false,
            theme_sync: true,
            quake_dropdown: false,
            tray_icon: true,
            widgets_policy: WidgetsPolicy::Locked,
            enabled_widgets: Vec::new(),
        }
    }
}

/// Settings for `Terminal > Ourio > Zellij (multiplexer)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ZellijSettings {
    /// Zellij integration mode (`managed`, `attach`, or `off`).
    pub mode: ZellijMode,
    /// Default Zellij layout name.
    pub default_layout: String,
    /// Whether Zellij serializes pane viewports (false for clean alt-screen recovery).
    pub serialize_pane_viewport: bool,
    /// Off-screen client non-clamping policy.
    pub offscreen_client_non_clamping: bool,
    /// Rendering bridge mode (`phase1-bridge` or opt-in `phase2-renderframe`).
    pub render_mode: ZellijRenderMode,
    /// Trust OSC 7 working-directory reporting sequences.
    pub trust_osc7: bool,
    /// Trust OSC 52 clipboard write sequences.
    pub trust_osc52_write: bool,
    /// Allow OSC 52 clipboard read sequences (elevated security impact).
    pub osc52_read: bool,
    /// Trust OSC 133 semantic shell prompt sequences.
    pub trust_osc133: bool,
    /// Trust OSC 7501 Ourio extended control sequences (defaults to true).
    pub trust_osc7501: bool,
    /// Trust Kitty graphics protocol sequences.
    pub trust_kitty_graphics: bool,
    /// Allow Kitty file transfer protocol sequences (opt-in, elevated).
    pub kitty_file_transfer: bool,
    /// Allow raw DCS passthrough sequences (opt-in, elevated).
    pub dcs_passthrough: bool,
    /// Allow raw CSI passthrough sequences (opt-in, elevated).
    pub csi_passthrough: bool,
    /// Enable native Zellij plugin bridge `ourio.ui.v1` (opt-in).
    pub native_plugin_bridge: bool,
}

impl Default for ZellijSettings {
    fn default() -> Self {
        Self {
            mode: ZellijMode::Managed,
            default_layout: "ourio-default".to_owned(),
            serialize_pane_viewport: false,
            offscreen_client_non_clamping: true,
            render_mode: ZellijRenderMode::Phase1Bridge,
            trust_osc7: true,
            trust_osc52_write: true,
            osc52_read: false,
            trust_osc133: true,
            trust_osc7501: true,
            trust_kitty_graphics: true,
            kitty_file_transfer: false,
            dcs_passthrough: false,
            csi_passthrough: false,
            native_plugin_bridge: false,
        }
    }
}

/// Settings for `Terminal > Ourio > Atuin` (OD-5 local-only defaults).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AtuinSettings {
    /// Whether Atuin history integration is enabled.
    pub enabled: bool,
    /// Local-only lock preventing remote sync while enabled (OD-5).
    pub local_only_lock: bool,
    /// Whether Atuin remote auto-sync is enabled (defaults to false).
    pub auto_sync: bool,
    /// Whether Atuin checks for upstream updates (defaults to false).
    pub update_check: bool,
    /// Whether Atuin filters secrets from recorded history (defaults to true).
    pub secrets_filter: bool,
    /// Whether Atuin disables up-arrow interception (defaults to true).
    pub disable_up_arrow: bool,
    /// Default history scope (`workspace`, `combined`, `global`, or `session`).
    pub history_scope: AtuinHistoryScope,
    /// Whether sidecar session correlation is enabled.
    pub sidecar_correlation: bool,
    /// Whether Atuin command output capture is enabled (opt-in, defaults to false).
    pub output_enabled: bool,
    /// Whether Atuin command thread grouping is enabled (opt-in, defaults to false).
    pub threads_enabled: bool,
    /// Optional remote Atuin sync server address (ignored while `local_only_lock = true`).
    pub sync_address: Option<String>,
    /// Backend used to query Atuin history (`sqlite`, `cli`, or `daemon`).
    pub query_backend: AtuinQueryBackend,
    /// Optional sensitive sync token (never exported in plaintext).
    pub sync_token: Option<String>,
}

impl Default for AtuinSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            local_only_lock: true,
            auto_sync: false,
            update_check: false,
            secrets_filter: true,
            disable_up_arrow: true,
            history_scope: AtuinHistoryScope::Workspace,
            sidecar_correlation: true,
            output_enabled: false,
            threads_enabled: false,
            sync_address: None,
            query_backend: AtuinQueryBackend::Sqlite,
            sync_token: None,
        }
    }
}

/// Settings for `Terminal > Ourio > Automation` (OD-8 fail-closed defaults).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AutomationSettings {
    /// Master switch for automation IPC (fail-closed: defaults to false).
    pub enabled: bool,
    /// Whether remote/local control commands are allowed (requires `enabled = true`).
    pub allow_control: bool,
    /// Maximum automation IPC frame size in bytes (`1024..=16_777_216`).
    pub max_frame_bytes: u32,
    /// I/O timeout for automation IPC operations in milliseconds (`100..=300_000`).
    pub io_timeout_ms: u64,
    /// Maximum concurrent automation IPC client connections (`1..=256`).
    pub max_connections: u16,
}

impl Default for AutomationSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            allow_control: false,
            max_frame_bytes: 65_536,
            io_timeout_ms: 5_000,
            max_connections: 16,
        }
    }
}

/// Settings for `Terminal > Ourio > OuroWarden`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OuroWardenSettings {
    /// Enable OuroWarden security IPC bridge (fail-closed: defaults to false).
    pub ipc_enabled: bool,
}

/// Settings for `Terminal > Ourio > Recording`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RecordingSettings {
    /// Enable terminal session recording (fail-closed: defaults to false).
    pub enabled: bool,
}

/// Settings for `Terminal > Ourio > Links`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LinksSettings {
    /// Enable handling of the `ourio://` URI scheme.
    pub enable_ourio_scheme: bool,
    /// Enable legacy compatibility for the `rio://` URI scheme (opt-in).
    pub enable_rio_compat_scheme: bool,
    /// Maximum accepted URI length in bytes (`256..=65_536`).
    pub max_uri_bytes: u32,
}

impl Default for LinksSettings {
    fn default() -> Self {
        Self {
            enable_ourio_scheme: true,
            enable_rio_compat_scheme: false,
            max_uri_bytes: 512,
        }
    }
}
