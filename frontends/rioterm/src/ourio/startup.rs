//! Start-up resolution of the Ourio stack mode and settings (OUR-037).
//!
//! Precedence, highest first: `-e` / Rio `config.shell`, `--plain`,
//! `settings.toml`, `stack.toml`, built-in defaults. `--plain` is always
//! honoured (E616) and reads no file. An explicit shell never opens
//! `settings.toml`, holds no settings and starts no watcher; it consults only
//! the mode in `stack.toml`, exactly as before OUR-037 (a plain mode there
//! selects the plain plan instead of the bare bypass). Otherwise a symlink or
//! non-regular file on the
//! Ourio config directory, `settings.toml` or `stack.toml` fails closed to
//! `PlainFallback` (E601). A malformed, oversized or credential-bearing
//! `settings.toml` is refused whole: defaults apply, `stack.toml` still
//! decides the mode, and the stack stays active (E615). Nothing here writes,
//! creates or deletes a file.

use std::path::Path;

use ourio_host::ourio_settings_adapter::{
    resolve_layers, OurioSettings, SettingsStore, StackMode as SettingsStackMode,
    WritableByOthers,
};
use ourio_stack::{
    BinaryProbe, EffectiveStackMode, LaunchEnv, LaunchPlan, ManagedPaths, StackConfig,
    StackMode,
};

use crate::ourio::settings_notice::Rejection;

const COMPONENT: &str = "ourio-settings";

/// Everything the frontend host needs from start-up.
pub struct OurioStartup {
    /// Effective stack mode after materialization.
    pub mode: EffectiveStackMode,
    /// Settings loaded at start-up; `None` when nothing was read.
    pub settings: Option<OurioSettings>,
    /// What the start-up load refused, if anything. The host derives the
    /// banner from this and from the settings in force.
    pub rejection: Option<Rejection>,
    /// Store to reload from; `None` keeps the host free of settings state.
    pub store: Option<SettingsStore>,
    /// Whether `settings.toml` existed at the start-up load.
    pub file_present: bool,
    /// Whether a settings file read at start-up is writable by other users.
    pub file_writable_by_others: WritableByOthers,
}

impl OurioStartup {
    /// A start-up that holds no settings state at all: the bypass taken when
    /// an explicit shell (`-e` / `config.shell`) replaces a stack that would
    /// otherwise start.
    #[must_use]
    pub fn plain(mode: EffectiveStackMode) -> Self {
        Self {
            mode,
            settings: None,
            rejection: None,
            store: None,
            file_present: false,
            file_writable_by_others: WritableByOthers::default(),
        }
    }
}

/// Outcome of [`decide_startup`], before the managed files are materialized.
#[derive(Debug)]
pub struct StartupDecision {
    /// Launch plan after precedence and fail-closed handling.
    pub plan: LaunchPlan,
    /// `true` when `-e` / `config.shell` bypasses a stack that would start.
    pub explicit_shell_plain: bool,
    /// Settings loaded from the files; `None` when nothing was read or the
    /// start-up failed closed.
    pub settings: Option<OurioSettings>,
    /// What the start-up load refused, if anything.
    pub rejection: Option<Rejection>,
    /// Store to reload from; `None` when `settings.toml` was never opened
    /// (`--plain`, explicit shell).
    pub store: Option<SettingsStore>,
    /// Whether `settings.toml` existed (loaded or refused) at start-up.
    pub file_present: bool,
    /// Whether a settings file read at start-up is writable by other users.
    pub file_writable_by_others: WritableByOthers,
}

impl StartupDecision {
    fn without_settings(plan: LaunchPlan, explicit_shell_plain: bool) -> Self {
        Self {
            plan,
            explicit_shell_plain,
            settings: None,
            rejection: None,
            store: None,
            file_present: false,
            file_writable_by_others: WritableByOthers::default(),
        }
    }
}

struct LoadedStartup {
    stack_config: StackConfig,
    settings: Option<OurioSettings>,
    fail_closed: bool,
    rejection: Option<Rejection>,
    file_present: bool,
    file_writable_by_others: WritableByOthers,
}

fn stack_config_of(settings: &OurioSettings) -> StackConfig {
    StackConfig::with_mode(match settings.terminal.ourio.stack.mode {
        SettingsStackMode::Default => StackMode::Default,
        SettingsStackMode::Plain => StackMode::Plain,
    })
}

impl LoadedStartup {
    fn fail_closed(error_code: &str) -> Self {
        tracing::warn!(
            component = COMPONENT,
            error_code,
            fallback = "plain-fallback",
            "ourio_settings_path_refused"
        );
        Self {
            stack_config: StackConfig::default(),
            settings: None,
            fail_closed: true,
            rejection: Some(Rejection {
                key: None,
                code: error_code.to_owned(),
            }),
            file_present: false,
            file_writable_by_others: WritableByOthers::default(),
        }
    }

    fn loaded(
        settings: OurioSettings,
        rejection: Option<Rejection>,
        file_present: bool,
    ) -> Self {
        Self {
            stack_config: stack_config_of(&settings),
            settings: Some(settings),
            fail_closed: false,
            rejection,
            file_present,
            file_writable_by_others: WritableByOthers::default(),
        }
    }
}

fn load_startup_settings(store: &SettingsStore) -> LoadedStartup {
    match store.load() {
        Ok(outcome) => {
            tracing::info!(
                component = COMPONENT,
                changed_count = outcome.changed.len(),
                diagnostic_count = outcome.diagnostics.len(),
                source_kind = if outcome.file_present {
                    "file"
                } else {
                    "defaults"
                },
                "ourio_settings_loaded"
            );
            LoadedStartup {
                file_writable_by_others: outcome.writable_by_others,
                ..LoadedStartup::loaded(outcome.settings, None, outcome.file_present)
            }
        }
        Err(err) if err.is_unsafe_path() => LoadedStartup::fail_closed(err.code()),
        Err(err) => {
            tracing::warn!(
                component = COMPONENT,
                error_code = err.code(),
                "ourio_settings_reload_rejected"
            );
            let rejection = Rejection::of(&err);
            // `settings.toml` is refused whole; `stack.toml` still decides.
            match store.stack_fallback_layer() {
                // The refused file exists: deleting it later is a removal.
                Ok(layer) => LoadedStartup::loaded(
                    resolve_layers(layer.as_slice()),
                    Some(rejection),
                    true,
                ),
                Err(stack_err) => LoadedStartup::fail_closed(stack_err.code()),
            }
        }
    }
}

/// The stack mode an explicit shell start-up uses: `stack.toml` only, as
/// before OUR-037. A missing, malformed or refused file means the default;
/// `settings.toml` is never opened.
fn stack_only_config(ourio_dir: &Path) -> StackConfig {
    match SettingsStore::new(ourio_dir).stack_fallback_layer() {
        Ok(layer) => stack_config_of(&resolve_layers(layer.as_slice())),
        Err(err) => {
            tracing::warn!(
                component = COMPONENT,
                error_code = err.code(),
                "ourio_settings_stack_fallback_ignored"
            );
            StackConfig::default()
        }
    }
}

/// Resolve the launch plan and the start-up settings.
///
/// Pure with respect to the file system: it only reads, and with `--plain`
/// it does not read at all (no store is built). With an explicit shell only
/// `stack.toml` is read.
#[must_use]
pub fn decide_startup(
    cli_plain: bool,
    has_explicit_shell: bool,
    env: &LaunchEnv,
    probe: &impl BinaryProbe,
    ourio_dir: &Path,
) -> StartupDecision {
    if cli_plain {
        let plan =
            ourio_stack::resolve_launch_plan(true, &StackConfig::default(), env, probe);
        return StartupDecision::without_settings(plan, false);
    }
    if has_explicit_shell {
        let stack_config = stack_only_config(ourio_dir);
        let plan = ourio_stack::resolve_launch_plan(false, &stack_config, env, probe);
        let explicit_shell_plain = plan.mode.uses_zellij();
        return StartupDecision::without_settings(plan, explicit_shell_plain);
    }

    let store = SettingsStore::new(ourio_dir);
    let loaded = load_startup_settings(&store);
    let plan = ourio_stack::resolve_launch_plan(false, &loaded.stack_config, env, probe);
    let plan = if loaded.fail_closed && plan.mode.uses_zellij() {
        let paths = ManagedPaths::from_root(ourio_dir.to_path_buf());
        ourio_stack::fallback_plain_plan(env, &paths)
    } else {
        plan
    };

    StartupDecision {
        plan,
        explicit_shell_plain: false,
        settings: loaded.settings,
        rejection: loaded.rejection,
        store: Some(store),
        file_present: loaded.file_present,
        file_writable_by_others: loaded.file_writable_by_others,
    }
}

#[cfg(test)]
#[path = "startup_tests.rs"]
mod tests;
