//! Export-safe value extraction and raw equality helpers for settings and patches.

use crate::model::{
    AtuinHistoryScope, AtuinQueryBackend, OurioSettings, OurioSettingsPatch, PatchField,
    SidebarPosition, StackMode, WidgetsPolicy, ZellijMode, ZellijRenderMode,
};
use crate::redact::redact_personal_paths;
use crate::schema::SettingValue;

fn stack_mode_str(v: StackMode) -> String {
    match v {
        StackMode::Default => "default".to_owned(),
        StackMode::Plain => "plain".to_owned(),
    }
}

fn sidebar_pos_str(v: SidebarPosition) -> String {
    match v {
        SidebarPosition::Left => "left".to_owned(),
        SidebarPosition::Right => "right".to_owned(),
        SidebarPosition::Hidden => "hidden".to_owned(),
    }
}

fn widgets_policy_str(v: WidgetsPolicy) -> String {
    match v {
        WidgetsPolicy::Locked => "locked".to_owned(),
        WidgetsPolicy::Unlocked => "unlocked".to_owned(),
    }
}

fn zellij_mode_str(v: ZellijMode) -> String {
    match v {
        ZellijMode::Managed => "managed".to_owned(),
        ZellijMode::Attach => "attach".to_owned(),
        ZellijMode::Off => "off".to_owned(),
    }
}

fn render_mode_str(v: ZellijRenderMode) -> String {
    match v {
        ZellijRenderMode::Phase1Bridge => "phase1-bridge".to_owned(),
        ZellijRenderMode::Phase2Renderframe => "phase2-renderframe".to_owned(),
    }
}

fn history_scope_str(v: AtuinHistoryScope) -> String {
    match v {
        AtuinHistoryScope::Workspace => "workspace".to_owned(),
        AtuinHistoryScope::Combined => "combined".to_owned(),
        AtuinHistoryScope::Global => "global".to_owned(),
        AtuinHistoryScope::Session => "session".to_owned(),
    }
}

fn query_backend_str(v: AtuinQueryBackend) -> String {
    match v {
        AtuinQueryBackend::Sqlite => "sqlite".to_owned(),
        AtuinQueryBackend::Cli => "cli".to_owned(),
        AtuinQueryBackend::Daemon => "daemon".to_owned(),
    }
}

fn extract_nullable_patch(
    field: &PatchField<String>,
    sensitive: bool,
) -> Option<SettingValue> {
    match field {
        PatchField::Unchanged => None,
        PatchField::Clear => Some(SettingValue::OptionalString(None)),
        PatchField::Set(value) => {
            if sensitive {
                Some(SettingValue::Redacted)
            } else {
                Some(SettingValue::OptionalString(Some(redact_personal_paths(
                    value,
                ))))
            }
        }
    }
}

/// Compares the unredacted raw field values for `key` between `left` and `right`.
///
/// Used by `preview()` to detect secret rotations and cross-user home path changes
/// without ever exposing raw secret values in exported [`SettingValue`]s.
#[must_use]
pub(crate) fn setting_values_equal(
    left: &OurioSettings,
    right: &OurioSettings,
    key: &str,
) -> bool {
    let l = &left.terminal.ourio;
    let r = &right.terminal.ourio;
    match key {
        "terminal.ourio.stack.mode" => l.stack.mode == r.stack.mode,
        "terminal.ourio.stack.plain_escape_hatch" => {
            l.stack.plain_escape_hatch == r.stack.plain_escape_hatch
        }
        "terminal.ourio.stack.migrate_existing" => {
            l.stack.migrate_existing == r.stack.migrate_existing
        }
        "terminal.ourio.stack.shell" => l.stack.shell == r.stack.shell,
        "terminal.ourio.ui.sidebar_position" => {
            l.ui.sidebar_position == r.ui.sidebar_position
        }
        "terminal.ourio.ui.sidebar_width_px" => {
            l.ui.sidebar_width_px == r.ui.sidebar_width_px
        }
        "terminal.ourio.ui.overview_grid" => l.ui.overview_grid == r.ui.overview_grid,
        "terminal.ourio.ui.animations" => l.ui.animations == r.ui.animations,
        "terminal.ourio.ui.reduced_motion" => l.ui.reduced_motion == r.ui.reduced_motion,
        "terminal.ourio.ui.theme_sync" => l.ui.theme_sync == r.ui.theme_sync,
        "terminal.ourio.ui.quake_dropdown" => l.ui.quake_dropdown == r.ui.quake_dropdown,
        "terminal.ourio.ui.tray_icon" => l.ui.tray_icon == r.ui.tray_icon,
        "terminal.ourio.ui.widgets_policy" => l.ui.widgets_policy == r.ui.widgets_policy,
        "terminal.ourio.ui.enabled_widgets" => {
            l.ui.enabled_widgets == r.ui.enabled_widgets
        }
        "terminal.ourio.zellij.mode" => l.zellij.mode == r.zellij.mode,
        "terminal.ourio.zellij.default_layout" => {
            l.zellij.default_layout == r.zellij.default_layout
        }
        "terminal.ourio.zellij.serialize_pane_viewport" => {
            l.zellij.serialize_pane_viewport == r.zellij.serialize_pane_viewport
        }
        "terminal.ourio.zellij.offscreen_client_non_clamping" => {
            l.zellij.offscreen_client_non_clamping
                == r.zellij.offscreen_client_non_clamping
        }
        "terminal.ourio.zellij.render_mode" => {
            l.zellij.render_mode == r.zellij.render_mode
        }
        "terminal.ourio.zellij.trust_osc7" => l.zellij.trust_osc7 == r.zellij.trust_osc7,
        "terminal.ourio.zellij.trust_osc52_write" => {
            l.zellij.trust_osc52_write == r.zellij.trust_osc52_write
        }
        "terminal.ourio.zellij.osc52_read" => l.zellij.osc52_read == r.zellij.osc52_read,
        "terminal.ourio.zellij.trust_osc133" => {
            l.zellij.trust_osc133 == r.zellij.trust_osc133
        }
        "terminal.ourio.zellij.trust_osc7501" => {
            l.zellij.trust_osc7501 == r.zellij.trust_osc7501
        }
        "terminal.ourio.zellij.trust_kitty_graphics" => {
            l.zellij.trust_kitty_graphics == r.zellij.trust_kitty_graphics
        }
        "terminal.ourio.zellij.kitty_file_transfer" => {
            l.zellij.kitty_file_transfer == r.zellij.kitty_file_transfer
        }
        "terminal.ourio.zellij.dcs_passthrough" => {
            l.zellij.dcs_passthrough == r.zellij.dcs_passthrough
        }
        "terminal.ourio.zellij.csi_passthrough" => {
            l.zellij.csi_passthrough == r.zellij.csi_passthrough
        }
        "terminal.ourio.zellij.native_plugin_bridge" => {
            l.zellij.native_plugin_bridge == r.zellij.native_plugin_bridge
        }
        "terminal.ourio.atuin.enabled" => l.atuin.enabled == r.atuin.enabled,
        "terminal.ourio.atuin.local_only_lock" => {
            l.atuin.local_only_lock == r.atuin.local_only_lock
        }
        "terminal.ourio.atuin.auto_sync" => l.atuin.auto_sync == r.atuin.auto_sync,
        "terminal.ourio.atuin.update_check" => {
            l.atuin.update_check == r.atuin.update_check
        }
        "terminal.ourio.atuin.secrets_filter" => {
            l.atuin.secrets_filter == r.atuin.secrets_filter
        }
        "terminal.ourio.atuin.disable_up_arrow" => {
            l.atuin.disable_up_arrow == r.atuin.disable_up_arrow
        }
        "terminal.ourio.atuin.history_scope" => {
            l.atuin.history_scope == r.atuin.history_scope
        }
        "terminal.ourio.atuin.sidecar_correlation" => {
            l.atuin.sidecar_correlation == r.atuin.sidecar_correlation
        }
        "terminal.ourio.atuin.output_enabled" => {
            l.atuin.output_enabled == r.atuin.output_enabled
        }
        "terminal.ourio.atuin.threads_enabled" => {
            l.atuin.threads_enabled == r.atuin.threads_enabled
        }
        "terminal.ourio.atuin.sync_address" => {
            l.atuin.sync_address == r.atuin.sync_address
        }
        "terminal.ourio.atuin.query_backend" => {
            l.atuin.query_backend == r.atuin.query_backend
        }
        "terminal.ourio.atuin.sync_token" => l.atuin.sync_token == r.atuin.sync_token,
        "terminal.ourio.automation.enabled" => {
            l.automation.enabled == r.automation.enabled
        }
        "terminal.ourio.automation.allow_control" => {
            l.automation.allow_control == r.automation.allow_control
        }
        "terminal.ourio.automation.max_frame_bytes" => {
            l.automation.max_frame_bytes == r.automation.max_frame_bytes
        }
        "terminal.ourio.automation.io_timeout_ms" => {
            l.automation.io_timeout_ms == r.automation.io_timeout_ms
        }
        "terminal.ourio.automation.max_connections" => {
            l.automation.max_connections == r.automation.max_connections
        }
        "terminal.ourio.ourowarden.ipc_enabled" => {
            l.ourowarden.ipc_enabled == r.ourowarden.ipc_enabled
        }
        "terminal.ourio.recording.enabled" => l.recording.enabled == r.recording.enabled,
        "terminal.ourio.links.enable_ourio_scheme" => {
            l.links.enable_ourio_scheme == r.links.enable_ourio_scheme
        }
        "terminal.ourio.links.enable_rio_compat_scheme" => {
            l.links.enable_rio_compat_scheme == r.links.enable_rio_compat_scheme
        }
        "terminal.ourio.links.max_uri_bytes" => {
            l.links.max_uri_bytes == r.links.max_uri_bytes
        }
        _ => true,
    }
}

/// Extracts a sanitized, export-safe [`SettingValue`] for `key` from `settings`.
///
/// Sensitive values are returned as [`SettingValue::Redacted`] when set, and
/// personal home paths are rewritten to `~`.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::{OurioSettings, SettingValue, extract_setting_value};
///
/// let settings = OurioSettings::default();
/// assert_eq!(
///     extract_setting_value(&settings, "terminal.ourio.ui.sidebar_width_px"),
///     Some(SettingValue::Integer(220))
/// );
/// ```
#[must_use]
pub fn extract_setting_value(
    settings: &OurioSettings,
    key: &str,
) -> Option<SettingValue> {
    let o = &settings.terminal.ourio;
    let val = match key {
        "terminal.ourio.stack.mode" => SettingValue::String(stack_mode_str(o.stack.mode)),
        "terminal.ourio.stack.plain_escape_hatch" => {
            SettingValue::Bool(o.stack.plain_escape_hatch)
        }
        "terminal.ourio.stack.migrate_existing" => {
            SettingValue::Bool(o.stack.migrate_existing)
        }
        "terminal.ourio.stack.shell" => SettingValue::OptionalString(
            o.stack.shell.as_deref().map(redact_personal_paths),
        ),
        "terminal.ourio.ui.sidebar_position" => {
            SettingValue::String(sidebar_pos_str(o.ui.sidebar_position))
        }
        "terminal.ourio.ui.sidebar_width_px" => {
            SettingValue::Integer(i64::from(o.ui.sidebar_width_px))
        }
        "terminal.ourio.ui.overview_grid" => SettingValue::Bool(o.ui.overview_grid),
        "terminal.ourio.ui.animations" => SettingValue::Bool(o.ui.animations),
        "terminal.ourio.ui.reduced_motion" => SettingValue::Bool(o.ui.reduced_motion),
        "terminal.ourio.ui.theme_sync" => SettingValue::Bool(o.ui.theme_sync),
        "terminal.ourio.ui.quake_dropdown" => SettingValue::Bool(o.ui.quake_dropdown),
        "terminal.ourio.ui.tray_icon" => SettingValue::Bool(o.ui.tray_icon),
        "terminal.ourio.ui.widgets_policy" => {
            SettingValue::String(widgets_policy_str(o.ui.widgets_policy))
        }
        "terminal.ourio.ui.enabled_widgets" => SettingValue::StringList(
            o.ui.enabled_widgets
                .iter()
                .map(|w| redact_personal_paths(w))
                .collect(),
        ),
        "terminal.ourio.zellij.mode" => {
            SettingValue::String(zellij_mode_str(o.zellij.mode))
        }
        "terminal.ourio.zellij.default_layout" => {
            SettingValue::String(redact_personal_paths(&o.zellij.default_layout))
        }
        "terminal.ourio.zellij.serialize_pane_viewport" => {
            SettingValue::Bool(o.zellij.serialize_pane_viewport)
        }
        "terminal.ourio.zellij.offscreen_client_non_clamping" => {
            SettingValue::Bool(o.zellij.offscreen_client_non_clamping)
        }
        "terminal.ourio.zellij.render_mode" => {
            SettingValue::String(render_mode_str(o.zellij.render_mode))
        }
        "terminal.ourio.zellij.trust_osc7" => SettingValue::Bool(o.zellij.trust_osc7),
        "terminal.ourio.zellij.trust_osc52_write" => {
            SettingValue::Bool(o.zellij.trust_osc52_write)
        }
        "terminal.ourio.zellij.osc52_read" => SettingValue::Bool(o.zellij.osc52_read),
        "terminal.ourio.zellij.trust_osc133" => SettingValue::Bool(o.zellij.trust_osc133),
        "terminal.ourio.zellij.trust_osc7501" => {
            SettingValue::Bool(o.zellij.trust_osc7501)
        }
        "terminal.ourio.zellij.trust_kitty_graphics" => {
            SettingValue::Bool(o.zellij.trust_kitty_graphics)
        }
        "terminal.ourio.zellij.kitty_file_transfer" => {
            SettingValue::Bool(o.zellij.kitty_file_transfer)
        }
        "terminal.ourio.zellij.dcs_passthrough" => {
            SettingValue::Bool(o.zellij.dcs_passthrough)
        }
        "terminal.ourio.zellij.csi_passthrough" => {
            SettingValue::Bool(o.zellij.csi_passthrough)
        }
        "terminal.ourio.zellij.native_plugin_bridge" => {
            SettingValue::Bool(o.zellij.native_plugin_bridge)
        }
        "terminal.ourio.atuin.enabled" => SettingValue::Bool(o.atuin.enabled),
        "terminal.ourio.atuin.local_only_lock" => {
            SettingValue::Bool(o.atuin.local_only_lock)
        }
        "terminal.ourio.atuin.auto_sync" => SettingValue::Bool(o.atuin.auto_sync),
        "terminal.ourio.atuin.update_check" => SettingValue::Bool(o.atuin.update_check),
        "terminal.ourio.atuin.secrets_filter" => {
            SettingValue::Bool(o.atuin.secrets_filter)
        }
        "terminal.ourio.atuin.disable_up_arrow" => {
            SettingValue::Bool(o.atuin.disable_up_arrow)
        }
        "terminal.ourio.atuin.history_scope" => {
            SettingValue::String(history_scope_str(o.atuin.history_scope))
        }
        "terminal.ourio.atuin.sidecar_correlation" => {
            SettingValue::Bool(o.atuin.sidecar_correlation)
        }
        "terminal.ourio.atuin.output_enabled" => {
            SettingValue::Bool(o.atuin.output_enabled)
        }
        "terminal.ourio.atuin.threads_enabled" => {
            SettingValue::Bool(o.atuin.threads_enabled)
        }
        "terminal.ourio.atuin.sync_address" => SettingValue::OptionalString(
            o.atuin.sync_address.as_deref().map(redact_personal_paths),
        ),
        "terminal.ourio.atuin.query_backend" => {
            SettingValue::String(query_backend_str(o.atuin.query_backend))
        }
        "terminal.ourio.atuin.sync_token" => {
            if o.atuin.sync_token.is_some() {
                SettingValue::Redacted
            } else {
                SettingValue::OptionalString(None)
            }
        }
        "terminal.ourio.automation.enabled" => SettingValue::Bool(o.automation.enabled),
        "terminal.ourio.automation.allow_control" => {
            SettingValue::Bool(o.automation.allow_control)
        }
        "terminal.ourio.automation.max_frame_bytes" => {
            SettingValue::Integer(i64::from(o.automation.max_frame_bytes))
        }
        "terminal.ourio.automation.io_timeout_ms" => SettingValue::Integer(
            i64::try_from(o.automation.io_timeout_ms).unwrap_or(i64::MAX),
        ),
        "terminal.ourio.automation.max_connections" => {
            SettingValue::Integer(i64::from(o.automation.max_connections))
        }
        "terminal.ourio.ourowarden.ipc_enabled" => {
            SettingValue::Bool(o.ourowarden.ipc_enabled)
        }
        "terminal.ourio.recording.enabled" => SettingValue::Bool(o.recording.enabled),
        "terminal.ourio.links.enable_ourio_scheme" => {
            SettingValue::Bool(o.links.enable_ourio_scheme)
        }
        "terminal.ourio.links.enable_rio_compat_scheme" => {
            SettingValue::Bool(o.links.enable_rio_compat_scheme)
        }
        "terminal.ourio.links.max_uri_bytes" => {
            SettingValue::Integer(i64::from(o.links.max_uri_bytes))
        }
        _ => return None,
    };
    Some(val)
}

/// Extracts a sanitized, export-safe [`SettingValue`] if `patch` explicitly overrides `key`.
#[must_use]
pub(crate) fn extract_patch_value(
    patch: &OurioSettingsPatch,
    key: &str,
) -> Option<SettingValue> {
    let o = patch.terminal.as_ref()?.ourio.as_ref()?;
    match key {
        "terminal.ourio.stack.mode" => o
            .stack
            .as_ref()?
            .mode
            .map(|v| SettingValue::String(stack_mode_str(v))),
        "terminal.ourio.stack.plain_escape_hatch" => {
            o.stack.as_ref()?.plain_escape_hatch.map(SettingValue::Bool)
        }
        "terminal.ourio.stack.migrate_existing" => {
            o.stack.as_ref()?.migrate_existing.map(SettingValue::Bool)
        }
        "terminal.ourio.stack.shell" => {
            extract_nullable_patch(&o.stack.as_ref()?.shell, false)
        }
        "terminal.ourio.ui.sidebar_position" => {
            o.ui.as_ref()?
                .sidebar_position
                .map(|v| SettingValue::String(sidebar_pos_str(v)))
        }
        "terminal.ourio.ui.sidebar_width_px" => {
            o.ui.as_ref()?
                .sidebar_width_px
                .map(|v| SettingValue::Integer(i64::from(v)))
        }
        "terminal.ourio.ui.overview_grid" => {
            o.ui.as_ref()?.overview_grid.map(SettingValue::Bool)
        }
        "terminal.ourio.ui.animations" => {
            o.ui.as_ref()?.animations.map(SettingValue::Bool)
        }
        "terminal.ourio.ui.reduced_motion" => {
            o.ui.as_ref()?.reduced_motion.map(SettingValue::Bool)
        }
        "terminal.ourio.ui.theme_sync" => {
            o.ui.as_ref()?.theme_sync.map(SettingValue::Bool)
        }
        "terminal.ourio.ui.quake_dropdown" => {
            o.ui.as_ref()?.quake_dropdown.map(SettingValue::Bool)
        }
        "terminal.ourio.ui.tray_icon" => o.ui.as_ref()?.tray_icon.map(SettingValue::Bool),
        "terminal.ourio.ui.widgets_policy" => {
            o.ui.as_ref()?
                .widgets_policy
                .map(|v| SettingValue::String(widgets_policy_str(v)))
        }
        "terminal.ourio.ui.enabled_widgets" => {
            o.ui.as_ref()?.enabled_widgets.as_ref().map(|ws| {
                SettingValue::StringList(
                    ws.iter().map(|w| redact_personal_paths(w)).collect(),
                )
            })
        }
        "terminal.ourio.zellij.mode" => o
            .zellij
            .as_ref()?
            .mode
            .map(|v| SettingValue::String(zellij_mode_str(v))),
        "terminal.ourio.zellij.default_layout" => o
            .zellij
            .as_ref()?
            .default_layout
            .as_deref()
            .map(|s| SettingValue::String(redact_personal_paths(s))),
        "terminal.ourio.zellij.serialize_pane_viewport" => o
            .zellij
            .as_ref()?
            .serialize_pane_viewport
            .map(SettingValue::Bool),
        "terminal.ourio.zellij.offscreen_client_non_clamping" => o
            .zellij
            .as_ref()?
            .offscreen_client_non_clamping
            .map(SettingValue::Bool),
        "terminal.ourio.zellij.render_mode" => o
            .zellij
            .as_ref()?
            .render_mode
            .map(|v| SettingValue::String(render_mode_str(v))),
        "terminal.ourio.zellij.trust_osc7" => {
            o.zellij.as_ref()?.trust_osc7.map(SettingValue::Bool)
        }
        "terminal.ourio.zellij.trust_osc52_write" => {
            o.zellij.as_ref()?.trust_osc52_write.map(SettingValue::Bool)
        }
        "terminal.ourio.zellij.osc52_read" => {
            o.zellij.as_ref()?.osc52_read.map(SettingValue::Bool)
        }
        "terminal.ourio.zellij.trust_osc133" => {
            o.zellij.as_ref()?.trust_osc133.map(SettingValue::Bool)
        }
        "terminal.ourio.zellij.trust_osc7501" => {
            o.zellij.as_ref()?.trust_osc7501.map(SettingValue::Bool)
        }
        "terminal.ourio.zellij.trust_kitty_graphics" => o
            .zellij
            .as_ref()?
            .trust_kitty_graphics
            .map(SettingValue::Bool),
        "terminal.ourio.zellij.kitty_file_transfer" => o
            .zellij
            .as_ref()?
            .kitty_file_transfer
            .map(SettingValue::Bool),
        "terminal.ourio.zellij.dcs_passthrough" => {
            o.zellij.as_ref()?.dcs_passthrough.map(SettingValue::Bool)
        }
        "terminal.ourio.zellij.csi_passthrough" => {
            o.zellij.as_ref()?.csi_passthrough.map(SettingValue::Bool)
        }
        "terminal.ourio.zellij.native_plugin_bridge" => o
            .zellij
            .as_ref()?
            .native_plugin_bridge
            .map(SettingValue::Bool),
        "terminal.ourio.atuin.enabled" => {
            o.atuin.as_ref()?.enabled.map(SettingValue::Bool)
        }
        "terminal.ourio.atuin.local_only_lock" => {
            o.atuin.as_ref()?.local_only_lock.map(SettingValue::Bool)
        }
        "terminal.ourio.atuin.auto_sync" => {
            o.atuin.as_ref()?.auto_sync.map(SettingValue::Bool)
        }
        "terminal.ourio.atuin.update_check" => {
            o.atuin.as_ref()?.update_check.map(SettingValue::Bool)
        }
        "terminal.ourio.atuin.secrets_filter" => {
            o.atuin.as_ref()?.secrets_filter.map(SettingValue::Bool)
        }
        "terminal.ourio.atuin.disable_up_arrow" => {
            o.atuin.as_ref()?.disable_up_arrow.map(SettingValue::Bool)
        }
        "terminal.ourio.atuin.history_scope" => o
            .atuin
            .as_ref()?
            .history_scope
            .map(|v| SettingValue::String(history_scope_str(v))),
        "terminal.ourio.atuin.sidecar_correlation" => o
            .atuin
            .as_ref()?
            .sidecar_correlation
            .map(SettingValue::Bool),
        "terminal.ourio.atuin.output_enabled" => {
            o.atuin.as_ref()?.output_enabled.map(SettingValue::Bool)
        }
        "terminal.ourio.atuin.threads_enabled" => {
            o.atuin.as_ref()?.threads_enabled.map(SettingValue::Bool)
        }
        "terminal.ourio.atuin.sync_address" => {
            extract_nullable_patch(&o.atuin.as_ref()?.sync_address, false)
        }
        "terminal.ourio.atuin.query_backend" => o
            .atuin
            .as_ref()?
            .query_backend
            .map(|v| SettingValue::String(query_backend_str(v))),
        "terminal.ourio.atuin.sync_token" => {
            extract_nullable_patch(&o.atuin.as_ref()?.sync_token, true)
        }
        "terminal.ourio.automation.enabled" => {
            o.automation.as_ref()?.enabled.map(SettingValue::Bool)
        }
        "terminal.ourio.automation.allow_control" => {
            o.automation.as_ref()?.allow_control.map(SettingValue::Bool)
        }
        "terminal.ourio.automation.max_frame_bytes" => o
            .automation
            .as_ref()?
            .max_frame_bytes
            .map(|v| SettingValue::Integer(i64::from(v))),
        "terminal.ourio.automation.io_timeout_ms" => o
            .automation
            .as_ref()?
            .io_timeout_ms
            .map(|v| SettingValue::Integer(i64::try_from(v).unwrap_or(i64::MAX))),
        "terminal.ourio.automation.max_connections" => o
            .automation
            .as_ref()?
            .max_connections
            .map(|v| SettingValue::Integer(i64::from(v))),
        "terminal.ourio.ourowarden.ipc_enabled" => {
            o.ourowarden.as_ref()?.ipc_enabled.map(SettingValue::Bool)
        }
        "terminal.ourio.recording.enabled" => {
            o.recording.as_ref()?.enabled.map(SettingValue::Bool)
        }
        "terminal.ourio.links.enable_ourio_scheme" => o
            .links
            .as_ref()?
            .enable_ourio_scheme
            .map(SettingValue::Bool),
        "terminal.ourio.links.enable_rio_compat_scheme" => o
            .links
            .as_ref()?
            .enable_rio_compat_scheme
            .map(SettingValue::Bool),
        "terminal.ourio.links.max_uri_bytes" => o
            .links
            .as_ref()?
            .max_uri_bytes
            .map(|v| SettingValue::Integer(i64::from(v))),
        _ => None,
    }
}
