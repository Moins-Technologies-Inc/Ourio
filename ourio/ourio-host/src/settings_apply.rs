//! Live application of Ourio settings to the active host runtime (OUR-037).
//!
//! Keys wired here take effect in running windows the moment a reload
//! succeeds: `ui.sidebar_position`, `ui.sidebar_width_px`, `ui.overview_grid`
//! (visible in the frontend), and `ui.animations`, `ui.reduced_motion`,
//! `atuin.secrets_filter`, `links.*` (host controllers). Every other key is
//! only swapped into the in-memory settings until its feature wires it.

use ourio_links::DeepLinkPolicy;
use ourio_settings_adapter::{
    OurioSettings, SettingChange, SidebarPosition, diff_settings,
};
use ourio_theme_sync::animation::ReducedMotionState;

use crate::services_host::{ActiveHostState, OurioHostRuntime};
use crate::workspace_host::SidebarDock;

/// Pushes the wired live keys of `active.settings` into the host controllers.
pub(crate) fn apply_wired_keys(active: &mut ActiveHostState) {
    let cfg = &active.settings.terminal.ourio;

    let dock = match cfg.ui.sidebar_position {
        SidebarPosition::Left => Some(SidebarDock::Left),
        SidebarPosition::Right => Some(SidebarDock::Right),
        SidebarPosition::Hidden => None,
    };
    active.workspace.apply_ui_settings(
        dock,
        cfg.ui.sidebar_width_px,
        cfg.ui.overview_grid,
    );

    if let Some(engine) = active.pane_transitions.as_mut() {
        engine.set_reduced_motion(ReducedMotionState {
            config_reduced_motion: cfg.ui.reduced_motion || !cfg.ui.animations,
            // The desktop preference is not read yet (owned by OUR-032).
            desktop_reduced_motion: false,
        });
    }

    let mut privacy = active.runner.privacy().clone();
    privacy.redact_secret_commands = cfg.atuin.secrets_filter;
    active.runner.update_privacy(privacy);

    active.deep_link_policy = DeepLinkPolicy {
        enable_ourio_scheme: cfg.links.enable_ourio_scheme,
        enable_rio_compat_scheme: cfg.links.enable_rio_compat_scheme,
        max_uri_bytes: usize::try_from(cfg.links.max_uri_bytes).unwrap_or(usize::MAX),
    };
}

impl OurioHostRuntime {
    /// Swap in validated settings and apply every wired live key at once.
    ///
    /// Returns the keys whose value changed (sensitive values redacted). A
    /// strict no-op returning an empty list in `Plain` and `PlainFallback`.
    /// The caller validates `next` first; this method never fails.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_host::{OurioHostRuntime, SidebarDock};
    /// use ourio_settings_adapter::{OurioSettings, SidebarPosition};
    /// use ourio_stack::EffectiveStackMode;
    ///
    /// let mut runtime = OurioHostRuntime::from_stack_mode(EffectiveStackMode::FullStack);
    /// let mut next = OurioSettings::default();
    /// next.terminal.ourio.ui.sidebar_position = SidebarPosition::Right;
    /// let changes = runtime.apply_settings_update(next);
    /// assert_eq!(changes.len(), 1);
    /// assert_eq!(
    ///     runtime.workspace().map(|ws| ws.sidebar_dock()),
    ///     Some(SidebarDock::Right)
    /// );
    ///
    /// let mut plain = OurioHostRuntime::from_stack_mode(EffectiveStackMode::Plain);
    /// assert!(plain.apply_settings_update(OurioSettings::default()).is_empty());
    /// ```
    pub fn apply_settings_update(&mut self, next: OurioSettings) -> Vec<SettingChange> {
        let Some(active) = self.active_mut() else {
            return Vec::new();
        };
        let span = tracing::debug_span!("ourio_settings_apply_live");
        let _entered = span.enter();

        let changes = diff_settings(&active.settings, &next);
        active.settings = next;
        apply_wired_keys(active);

        for change in &changes {
            tracing::trace!(
                component = "settings-apply",
                key = %change.key,
                apply_scope = ?change.apply_scope,
                "ourio_settings_key_applied"
            );
        }
        changes
    }
}
