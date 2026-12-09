//! Partial overlay patch structs and in-place patch application.

use serde::{Deserialize, Serialize};

use super::PatchField;
use super::types::{
    AtuinHistoryScope, AtuinQueryBackend, OurioSettings, SidebarPosition, StackMode,
    WidgetsPolicy, ZellijMode, ZellijRenderMode,
};

/// Partial overlay patch for layered configuration resolution and previews.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OurioSettingsPatch {
    /// Partial `terminal` namespace overlay.
    #[serde(deserialize_with = "super::table_only")]
    pub terminal: Option<TerminalNamespacePatch>,
}

/// Partial `terminal.*` overlay.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TerminalNamespacePatch {
    /// Partial `terminal.ourio.*` overlay.
    #[serde(deserialize_with = "super::table_only")]
    pub ourio: Option<OurioNamespacePatch>,
}

/// Partial `terminal.ourio.*` overlay.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OurioNamespacePatch {
    /// Partial stack settings overlay.
    #[serde(deserialize_with = "super::table_only")]
    pub stack: Option<StackSettingsPatch>,
    /// Partial UI settings overlay.
    #[serde(deserialize_with = "super::table_only")]
    pub ui: Option<UiSettingsPatch>,
    /// Partial Zellij settings overlay.
    #[serde(deserialize_with = "super::table_only")]
    pub zellij: Option<ZellijSettingsPatch>,
    /// Partial Atuin settings overlay.
    #[serde(deserialize_with = "super::table_only")]
    pub atuin: Option<AtuinSettingsPatch>,
    /// Partial automation settings overlay.
    #[serde(deserialize_with = "super::table_only")]
    pub automation: Option<AutomationSettingsPatch>,
    /// Partial OuroWarden settings overlay.
    #[serde(deserialize_with = "super::table_only")]
    pub ourowarden: Option<OuroWardenSettingsPatch>,
    /// Partial recording settings overlay.
    #[serde(deserialize_with = "super::table_only")]
    pub recording: Option<RecordingSettingsPatch>,
    /// Partial links settings overlay.
    #[serde(deserialize_with = "super::table_only")]
    pub links: Option<LinksSettingsPatch>,
}

/// Partial overlay for `terminal.ourio.stack`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StackSettingsPatch {
    /// Override for `stack.mode`.
    pub mode: Option<StackMode>,
    /// Override for `stack.plain_escape_hatch`.
    pub plain_escape_hatch: Option<bool>,
    /// Override for `stack.migrate_existing`.
    pub migrate_existing: Option<bool>,
    /// Override or explicit clear for `stack.shell`.
    #[serde(skip_serializing_if = "PatchField::is_unchanged")]
    pub shell: PatchField<String>,
}

/// Partial overlay for `terminal.ourio.ui`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UiSettingsPatch {
    /// Override for `ui.sidebar_position`.
    pub sidebar_position: Option<SidebarPosition>,
    /// Override for `ui.sidebar_width_px`.
    #[serde(deserialize_with = "super::saturating_int")]
    pub sidebar_width_px: Option<u16>,
    /// Override for `ui.overview_grid`.
    pub overview_grid: Option<bool>,
    /// Override for `ui.animations`.
    pub animations: Option<bool>,
    /// Override for `ui.reduced_motion`.
    pub reduced_motion: Option<bool>,
    /// Override for `ui.theme_sync`.
    pub theme_sync: Option<bool>,
    /// Override for `ui.quake_dropdown`.
    pub quake_dropdown: Option<bool>,
    /// Override for `ui.tray_icon`.
    pub tray_icon: Option<bool>,
    /// Override for `ui.widgets_policy`.
    pub widgets_policy: Option<WidgetsPolicy>,
    /// Override for `ui.enabled_widgets`.
    pub enabled_widgets: Option<Vec<String>>,
}

/// Partial overlay for `terminal.ourio.zellij`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ZellijSettingsPatch {
    /// Override for `zellij.mode`.
    pub mode: Option<ZellijMode>,
    /// Override for `zellij.default_layout`.
    pub default_layout: Option<String>,
    /// Override for `zellij.serialize_pane_viewport`.
    pub serialize_pane_viewport: Option<bool>,
    /// Override for `zellij.offscreen_client_non_clamping`.
    pub offscreen_client_non_clamping: Option<bool>,
    /// Override for `zellij.render_mode`.
    pub render_mode: Option<ZellijRenderMode>,
    /// Override for `zellij.trust_osc7`.
    pub trust_osc7: Option<bool>,
    /// Override for `zellij.trust_osc52_write`.
    pub trust_osc52_write: Option<bool>,
    /// Override for `zellij.osc52_read`.
    pub osc52_read: Option<bool>,
    /// Override for `zellij.trust_osc133`.
    pub trust_osc133: Option<bool>,
    /// Override for `zellij.trust_osc7501`.
    pub trust_osc7501: Option<bool>,
    /// Override for `zellij.trust_kitty_graphics`.
    pub trust_kitty_graphics: Option<bool>,
    /// Override for `zellij.kitty_file_transfer`.
    pub kitty_file_transfer: Option<bool>,
    /// Override for `zellij.dcs_passthrough`.
    pub dcs_passthrough: Option<bool>,
    /// Override for `zellij.csi_passthrough`.
    pub csi_passthrough: Option<bool>,
    /// Override for `zellij.native_plugin_bridge`.
    pub native_plugin_bridge: Option<bool>,
}

/// Partial overlay for `terminal.ourio.atuin`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AtuinSettingsPatch {
    /// Override for `atuin.enabled`.
    pub enabled: Option<bool>,
    /// Override for `atuin.local_only_lock`.
    pub local_only_lock: Option<bool>,
    /// Override for `atuin.auto_sync`.
    pub auto_sync: Option<bool>,
    /// Override for `atuin.update_check`.
    pub update_check: Option<bool>,
    /// Override for `atuin.secrets_filter`.
    pub secrets_filter: Option<bool>,
    /// Override for `atuin.disable_up_arrow`.
    pub disable_up_arrow: Option<bool>,
    /// Override for `atuin.history_scope`.
    pub history_scope: Option<AtuinHistoryScope>,
    /// Override for `atuin.sidecar_correlation`.
    pub sidecar_correlation: Option<bool>,
    /// Override for `atuin.output_enabled`.
    pub output_enabled: Option<bool>,
    /// Override for `atuin.threads_enabled`.
    pub threads_enabled: Option<bool>,
    /// Override or explicit clear for `atuin.sync_address`.
    #[serde(skip_serializing_if = "PatchField::is_unchanged")]
    pub sync_address: PatchField<String>,
    /// Override for `atuin.query_backend`.
    pub query_backend: Option<AtuinQueryBackend>,
    /// Override or explicit clear for `atuin.sync_token`.
    #[serde(skip_serializing_if = "PatchField::is_unchanged")]
    pub sync_token: PatchField<String>,
}

/// Partial overlay for `terminal.ourio.automation`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AutomationSettingsPatch {
    /// Override for `automation.enabled`.
    pub enabled: Option<bool>,
    /// Override for `automation.allow_control`.
    pub allow_control: Option<bool>,
    /// Override for `automation.max_frame_bytes`.
    #[serde(deserialize_with = "super::saturating_int")]
    pub max_frame_bytes: Option<u32>,
    /// Override for `automation.io_timeout_ms`.
    #[serde(deserialize_with = "super::saturating_int")]
    pub io_timeout_ms: Option<u64>,
    /// Override for `automation.max_connections`.
    #[serde(deserialize_with = "super::saturating_int")]
    pub max_connections: Option<u16>,
}

/// Partial overlay for `terminal.ourio.ourowarden`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OuroWardenSettingsPatch {
    /// Override for `ourowarden.ipc_enabled`.
    pub ipc_enabled: Option<bool>,
}

/// Partial overlay for `terminal.ourio.recording`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RecordingSettingsPatch {
    /// Override for `recording.enabled`.
    pub enabled: Option<bool>,
}

/// Partial overlay for `terminal.ourio.links`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LinksSettingsPatch {
    /// Override for `links.enable_ourio_scheme`.
    pub enable_ourio_scheme: Option<bool>,
    /// Override for `links.enable_rio_compat_scheme`.
    pub enable_rio_compat_scheme: Option<bool>,
    /// Override for `links.max_uri_bytes`.
    #[serde(deserialize_with = "super::saturating_int")]
    pub max_uri_bytes: Option<u32>,
}

fn apply_nullable_field(dst: &mut Option<String>, patch: &PatchField<String>) {
    match patch {
        PatchField::Unchanged => {}
        PatchField::Clear => *dst = None,
        PatchField::Set(v) => *dst = Some(v.clone()),
    }
}

impl OurioSettings {
    /// Applies a partial overlay patch onto `self` in place.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_settings_adapter::{OurioSettings, parse_patch_toml};
    ///
    /// let mut settings = OurioSettings::default();
    /// let patch = parse_patch_toml("[terminal.ourio.ui]\nsidebar_width_px = 320\n")
    ///     .expect("valid patch");
    /// settings.apply_patch(&patch);
    /// assert_eq!(settings.terminal.ourio.ui.sidebar_width_px, 320);
    /// ```
    pub fn apply_patch(&mut self, patch: &OurioSettingsPatch) {
        let Some(term) = patch.terminal.as_ref() else {
            return;
        };
        let Some(ourio) = term.ourio.as_ref() else {
            return;
        };
        let dst = &mut self.terminal.ourio;

        if let Some(p) = ourio.stack.as_ref() {
            if let Some(v) = p.mode {
                dst.stack.mode = v;
            }
            if let Some(v) = p.plain_escape_hatch {
                dst.stack.plain_escape_hatch = v;
            }
            if let Some(v) = p.migrate_existing {
                dst.stack.migrate_existing = v;
            }
            apply_nullable_field(&mut dst.stack.shell, &p.shell);
        }
        if let Some(p) = ourio.ui.as_ref() {
            if let Some(v) = p.sidebar_position {
                dst.ui.sidebar_position = v;
            }
            if let Some(v) = p.sidebar_width_px {
                dst.ui.sidebar_width_px = v;
            }
            if let Some(v) = p.overview_grid {
                dst.ui.overview_grid = v;
            }
            if let Some(v) = p.animations {
                dst.ui.animations = v;
            }
            if let Some(v) = p.reduced_motion {
                dst.ui.reduced_motion = v;
            }
            if let Some(v) = p.theme_sync {
                dst.ui.theme_sync = v;
            }
            if let Some(v) = p.quake_dropdown {
                dst.ui.quake_dropdown = v;
            }
            if let Some(v) = p.tray_icon {
                dst.ui.tray_icon = v;
            }
            if let Some(v) = p.widgets_policy {
                dst.ui.widgets_policy = v;
            }
            if let Some(v) = p.enabled_widgets.as_ref() {
                dst.ui.enabled_widgets = v.clone();
            }
        }
        if let Some(p) = ourio.zellij.as_ref() {
            if let Some(v) = p.mode {
                dst.zellij.mode = v;
            }
            if let Some(v) = p.default_layout.as_ref() {
                dst.zellij.default_layout = v.clone();
            }
            if let Some(v) = p.serialize_pane_viewport {
                dst.zellij.serialize_pane_viewport = v;
            }
            if let Some(v) = p.offscreen_client_non_clamping {
                dst.zellij.offscreen_client_non_clamping = v;
            }
            if let Some(v) = p.render_mode {
                dst.zellij.render_mode = v;
            }
            if let Some(v) = p.trust_osc7 {
                dst.zellij.trust_osc7 = v;
            }
            if let Some(v) = p.trust_osc52_write {
                dst.zellij.trust_osc52_write = v;
            }
            if let Some(v) = p.osc52_read {
                dst.zellij.osc52_read = v;
            }
            if let Some(v) = p.trust_osc133 {
                dst.zellij.trust_osc133 = v;
            }
            if let Some(v) = p.trust_osc7501 {
                dst.zellij.trust_osc7501 = v;
            }
            if let Some(v) = p.trust_kitty_graphics {
                dst.zellij.trust_kitty_graphics = v;
            }
            if let Some(v) = p.kitty_file_transfer {
                dst.zellij.kitty_file_transfer = v;
            }
            if let Some(v) = p.dcs_passthrough {
                dst.zellij.dcs_passthrough = v;
            }
            if let Some(v) = p.csi_passthrough {
                dst.zellij.csi_passthrough = v;
            }
            if let Some(v) = p.native_plugin_bridge {
                dst.zellij.native_plugin_bridge = v;
            }
        }
        if let Some(p) = ourio.atuin.as_ref() {
            if let Some(v) = p.enabled {
                dst.atuin.enabled = v;
            }
            if let Some(v) = p.local_only_lock {
                dst.atuin.local_only_lock = v;
            }
            if let Some(v) = p.auto_sync {
                dst.atuin.auto_sync = v;
            }
            if let Some(v) = p.update_check {
                dst.atuin.update_check = v;
            }
            if let Some(v) = p.secrets_filter {
                dst.atuin.secrets_filter = v;
            }
            if let Some(v) = p.disable_up_arrow {
                dst.atuin.disable_up_arrow = v;
            }
            if let Some(v) = p.history_scope {
                dst.atuin.history_scope = v;
            }
            if let Some(v) = p.sidecar_correlation {
                dst.atuin.sidecar_correlation = v;
            }
            if let Some(v) = p.output_enabled {
                dst.atuin.output_enabled = v;
            }
            if let Some(v) = p.threads_enabled {
                dst.atuin.threads_enabled = v;
            }
            apply_nullable_field(&mut dst.atuin.sync_address, &p.sync_address);
            if let Some(v) = p.query_backend {
                dst.atuin.query_backend = v;
            }
            apply_nullable_field(&mut dst.atuin.sync_token, &p.sync_token);
        }
        if let Some(p) = ourio.automation.as_ref() {
            if let Some(v) = p.enabled {
                dst.automation.enabled = v;
            }
            if let Some(v) = p.allow_control {
                dst.automation.allow_control = v;
            }
            if let Some(v) = p.max_frame_bytes {
                dst.automation.max_frame_bytes = v;
            }
            if let Some(v) = p.io_timeout_ms {
                dst.automation.io_timeout_ms = v;
            }
            if let Some(v) = p.max_connections {
                dst.automation.max_connections = v;
            }
        }
        if let Some(p) = ourio.ourowarden.as_ref()
            && let Some(v) = p.ipc_enabled
        {
            dst.ourowarden.ipc_enabled = v;
        }
        if let Some(p) = ourio.recording.as_ref()
            && let Some(v) = p.enabled
        {
            dst.recording.enabled = v;
        }
        if let Some(p) = ourio.links.as_ref() {
            if let Some(v) = p.enable_ourio_scheme {
                dst.links.enable_ourio_scheme = v;
            }
            if let Some(v) = p.enable_rio_compat_scheme {
                dst.links.enable_rio_compat_scheme = v;
            }
            if let Some(v) = p.max_uri_bytes {
                dst.links.max_uri_bytes = v;
            }
        }
    }
}
