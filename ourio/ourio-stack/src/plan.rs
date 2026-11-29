//! Pure launch-plan resolver for the Ourio + Zellij + Atuin stack.

use std::collections::BTreeMap;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::config::{StackConfig, StackMode};
use crate::paths::{ManagedPaths, resolve_ourio_config_dir};

const DEFAULT_FALLBACK_SHELL: &str = "/bin/sh";
const DEFAULT_XDG_DATA_DIRS: &str = "/usr/local/share:/usr/share";
const ENV_OURIO_STACK_MODE: &str = "OURIO_STACK_MODE";
const ENV_ZELLIJ_CONFIG_DIR: &str = "ZELLIJ_CONFIG_DIR";
const ENV_ATUIN_CONFIG_DIR: &str = "ATUIN_CONFIG_DIR";
const ENV_XDG_DATA_DIRS: &str = "XDG_DATA_DIRS";
const ENV_OURIO_PLUGIN_BRIDGE: &str = "OURIO_PLUGIN_BRIDGE";
const ENV_OURIO_AUTOMATION_SOCKET: &str = "OURIO_AUTOMATION_SOCKET";

/// Snapshot of process environment inputs consumed by [`resolve_launch_plan`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchEnv {
    /// Value of `XDG_CONFIG_HOME`, if set and non-empty.
    pub xdg_config_home: Option<PathBuf>,
    /// Value of `HOME`, if set and non-empty.
    pub home: Option<PathBuf>,
    /// Value of `SHELL`, if set and non-empty.
    pub shell: Option<String>,
    /// Value of `XDG_DATA_DIRS`, if set and non-empty.
    pub xdg_data_dirs: Option<String>,
    /// Value of `PATH`, if set and non-empty.
    pub path: Option<String>,
}

impl LaunchEnv {
    /// Captures the relevant environment variables from the current process.
    #[must_use]
    pub fn from_process() -> Self {
        Self {
            xdg_config_home: non_empty_env_path("XDG_CONFIG_HOME"),
            home: non_empty_env_path("HOME"),
            shell: non_empty_env("SHELL"),
            xdg_data_dirs: non_empty_env(ENV_XDG_DATA_DIRS),
            path: non_empty_env("PATH"),
        }
    }
}

fn non_empty_env(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|val| !val.is_empty())
}

fn non_empty_env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|val| !val.is_empty())
        .map(PathBuf::from)
}

/// Abstraction for probing executable binaries in `PATH` or test doubles.
pub trait BinaryProbe {
    /// Resolves `name` to an executable path, or `None` if unavailable.
    fn find_binary(&self, name: &str) -> Option<PathBuf>;
}

/// Probes executable binaries from a `PATH` string.
#[derive(Debug, Clone, Default)]
pub struct PathBinaryProbe {
    path_var: Option<String>,
}

impl PathBinaryProbe {
    /// Creates a probe backed by the current process `PATH`.
    #[must_use]
    pub fn from_process() -> Self {
        Self {
            path_var: non_empty_env("PATH"),
        }
    }

    /// Creates a probe backed by an explicit `PATH` value.
    #[must_use]
    pub fn new(path_var: Option<String>) -> Self {
        Self { path_var }
    }
}

impl BinaryProbe for PathBinaryProbe {
    fn find_binary(&self, name: &str) -> Option<PathBuf> {
        let path_var = self.path_var.as_deref()?;
        for dir in std::env::split_paths(path_var) {
            let candidate = dir.join(name);
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
        None
    }
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        (metadata.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Effective runtime stack mode selected by [`resolve_launch_plan`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectiveStackMode {
    /// Full Ourio + Zellij + Atuin default stack.
    FullStack,
    /// Zellij is active, but Atuin was unavailable and degraded cleanly.
    ZellijOnly,
    /// Plain shell requested explicitly via `--plain` or `stack.mode = "plain"`.
    Plain,
    /// Zellij was unavailable; fell back cleanly to a plain shell.
    PlainFallback,
}

impl EffectiveStackMode {
    /// Returns `true` when this mode launches Zellij as the session wrapper.
    #[must_use]
    pub const fn uses_zellij(self) -> bool {
        matches!(self, Self::FullStack | Self::ZellijOnly)
    }
}

/// Structured non-fatal warning produced when a stack component is unavailable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackWarning {
    /// `zellij` was not found in `PATH`; fell back to plain shell.
    MissingZellij,
    /// `atuin` was not found in `PATH`; Atuin hook disabled cleanly.
    MissingAtuin,
    /// A resolved stack or binary path was not valid UTF-8; degraded cleanly.
    NonUtf8Path,
}

/// Resolved launch specification returned by [`resolve_launch_plan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchPlan {
    /// Effective stack mode chosen.
    pub mode: EffectiveStackMode,
    /// Executable program to spawn.
    pub program: String,
    /// Arguments to pass to `program`.
    pub args: Vec<String>,
    /// Environment variables to inject for the child session.
    pub env: BTreeMap<String, String>,
    /// Environment variables to strip from the child session.
    pub env_remove: Vec<String>,
    /// Whether the Ourio plugin bridge should be enabled.
    pub plugin_bridge_enabled: bool,
    /// Whether the Ourio automation socket should be enabled.
    pub automation_socket_enabled: bool,
    /// Structured degradation warnings, if any.
    pub warnings: Vec<StackWarning>,
    /// Managed `$XDG_CONFIG_HOME/ourio/` paths to materialize, if applicable.
    pub managed_paths: Option<ManagedPaths>,
}

/// Pure launch-plan resolver for the default Ourio + Zellij + Atuin stack.
///
/// # Examples
///
/// ```
/// use std::path::PathBuf;
/// use ourio_stack::{
///     BinaryProbe, EffectiveStackMode, LaunchEnv, StackConfig, resolve_launch_plan,
/// };
///
/// struct NoBins;
/// impl BinaryProbe for NoBins {
///     fn find_binary(&self, _name: &str) -> Option<PathBuf> {
///         None
///     }
/// }
///
/// let env = LaunchEnv {
///     shell: Some("/bin/bash".to_string()),
///     ..LaunchEnv::default()
/// };
/// let plan = resolve_launch_plan(true, &StackConfig::default(), &env, &NoBins);
/// assert_eq!(plan.mode, EffectiveStackMode::Plain);
/// assert_eq!(plan.program, "/bin/bash");
/// ```
#[must_use]
pub fn resolve_launch_plan(
    cli_plain: bool,
    config: &StackConfig,
    env: &LaunchEnv,
    binary_probe: &impl BinaryProbe,
) -> LaunchPlan {
    let plain_shell = env
        .shell
        .as_deref()
        .filter(|shell| !shell.is_empty())
        .unwrap_or(DEFAULT_FALLBACK_SHELL)
        .to_string();

    let ourio_root =
        resolve_ourio_config_dir(env.xdg_config_home.as_deref(), env.home.as_deref());
    let paths = ManagedPaths::from_root(ourio_root);

    if cli_plain || config.mode() == StackMode::Plain {
        return build_plain_plan(
            EffectiveStackMode::Plain,
            "plain",
            plain_shell,
            &paths.shell_data_dir,
            env.xdg_data_dirs.as_deref(),
            Vec::new(),
        );
    }

    let zellij_bin = binary_probe.find_binary("zellij");
    let atuin_bin = binary_probe.find_binary("atuin");
    let mut warnings = Vec::new();

    let Some(zellij_path) = zellij_bin else {
        tracing::warn!(
            component = "zellij",
            binary = "zellij",
            fallback = "plain-shell",
            "zellij binary not found in PATH; falling back cleanly to plain shell"
        );
        push_warning_unique(&mut warnings, StackWarning::MissingZellij);
        if atuin_bin.is_none() {
            tracing::warn!(
                component = "atuin",
                binary = "atuin",
                fallback = "disable-atuin-hook",
                "atuin binary not found in PATH; continuing without Atuin hook"
            );
            push_warning_unique(&mut warnings, StackWarning::MissingAtuin);
        }
        return build_plain_plan(
            EffectiveStackMode::PlainFallback,
            "fallback-plain",
            plain_shell,
            &paths.shell_data_dir,
            env.xdg_data_dirs.as_deref(),
            warnings,
        );
    };

    let (Some(zellij_prog), Some(zellij_dir_str)) =
        (zellij_path.to_str(), paths.zellij_dir.to_str())
    else {
        tracing::warn!(
            component = "zellij",
            fallback = "plain-shell",
            "non-UTF-8 Zellij path; falling back cleanly to plain shell"
        );
        push_warning_unique(&mut warnings, StackWarning::NonUtf8Path);
        if atuin_bin.is_none() {
            push_warning_unique(&mut warnings, StackWarning::MissingAtuin);
        }
        return build_plain_plan(
            EffectiveStackMode::PlainFallback,
            "fallback-plain",
            plain_shell,
            &paths.shell_data_dir,
            env.xdg_data_dirs.as_deref(),
            warnings,
        );
    };

    let mut plan_env = BTreeMap::new();
    let mut env_remove = Vec::new();
    plan_env.insert(
        ENV_ZELLIJ_CONFIG_DIR.to_string(),
        zellij_dir_str.to_string(),
    );

    let atuin_active = if atuin_bin.is_some() {
        if let (Some(atuin_dir_str), Some(shell_data_str)) =
            (paths.atuin_dir.to_str(), paths.shell_data_dir.to_str())
        {
            plan_env.insert(ENV_ATUIN_CONFIG_DIR.to_string(), atuin_dir_str.to_string());
            plan_env.insert(
                ENV_XDG_DATA_DIRS.to_string(),
                prepend_xdg_data_dir(shell_data_str, env.xdg_data_dirs.as_deref()),
            );
            true
        } else {
            tracing::warn!(
                component = "atuin",
                fallback = "disable-atuin-hook",
                "non-UTF-8 managed path; disabling Atuin hook"
            );
            push_warning_unique(&mut warnings, StackWarning::NonUtf8Path);
            env_remove.push(ENV_ATUIN_CONFIG_DIR.to_string());
            strip_shell_data_dir_into(
                &paths.shell_data_dir,
                env.xdg_data_dirs.as_deref(),
                &mut plan_env,
                &mut env_remove,
            );
            false
        }
    } else {
        tracing::warn!(
            component = "atuin",
            binary = "atuin",
            fallback = "disable-atuin-hook",
            "atuin binary not found in PATH; continuing without Atuin hook"
        );
        push_warning_unique(&mut warnings, StackWarning::MissingAtuin);
        env_remove.push(ENV_ATUIN_CONFIG_DIR.to_string());
        strip_shell_data_dir_into(
            &paths.shell_data_dir,
            env.xdg_data_dirs.as_deref(),
            &mut plan_env,
            &mut env_remove,
        );
        false
    };

    let (mode, mode_label) = if atuin_active {
        (EffectiveStackMode::FullStack, "default")
    } else {
        (EffectiveStackMode::ZellijOnly, "degraded-no-atuin")
    };
    plan_env.insert(ENV_OURIO_STACK_MODE.to_string(), mode_label.to_string());

    LaunchPlan {
        mode,
        program: zellij_prog.to_string(),
        args: vec!["--config-dir".to_string(), zellij_dir_str.to_string()],
        env: plan_env,
        env_remove,
        plugin_bridge_enabled: true,
        automation_socket_enabled: true,
        warnings,
        managed_paths: Some(paths),
    }
}

/// Builds a [`EffectiveStackMode::PlainFallback`] launch plan that strips
/// Ourio-managed stack variables (`ZELLIJ_CONFIG_DIR`, `ATUIN_CONFIG_DIR`,
/// `OURIO_PLUGIN_BRIDGE`, `OURIO_AUTOMATION_SOCKET`) and removes
/// `paths.shell_data_dir` from `XDG_DATA_DIRS`.
///
/// # Examples
///
/// ```
/// use std::path::PathBuf;
/// use ourio_stack::{
///     EffectiveStackMode, LaunchEnv, ManagedPaths, fallback_plain_plan,
/// };
///
/// let paths = ManagedPaths::from_root(PathBuf::from("/tmp/xdg/ourio"));
/// let env = LaunchEnv {
///     shell: Some("/bin/sh".to_string()),
///     ..LaunchEnv::default()
/// };
/// let plan = fallback_plain_plan(&env, &paths);
/// assert_eq!(plan.mode, EffectiveStackMode::PlainFallback);
/// ```
#[must_use]
pub fn fallback_plain_plan(env: &LaunchEnv, paths: &ManagedPaths) -> LaunchPlan {
    let plain_shell = env
        .shell
        .as_deref()
        .filter(|shell| !shell.is_empty())
        .unwrap_or(DEFAULT_FALLBACK_SHELL)
        .to_string();

    build_plain_plan(
        EffectiveStackMode::PlainFallback,
        "fallback-plain",
        plain_shell,
        &paths.shell_data_dir,
        env.xdg_data_dirs.as_deref(),
        Vec::new(),
    )
}

fn build_plain_plan(
    mode: EffectiveStackMode,
    mode_label: &str,
    plain_shell: String,
    shell_data_dir: &Path,
    existing_xdg_data_dirs: Option<&str>,
    warnings: Vec<StackWarning>,
) -> LaunchPlan {
    let mut plan_env = BTreeMap::new();
    plan_env.insert(ENV_OURIO_STACK_MODE.to_string(), mode_label.to_string());

    let mut env_remove = vec![
        ENV_OURIO_PLUGIN_BRIDGE.to_string(),
        ENV_OURIO_AUTOMATION_SOCKET.to_string(),
        ENV_ZELLIJ_CONFIG_DIR.to_string(),
        ENV_ATUIN_CONFIG_DIR.to_string(),
    ];

    strip_shell_data_dir_into(
        shell_data_dir,
        existing_xdg_data_dirs,
        &mut plan_env,
        &mut env_remove,
    );

    LaunchPlan {
        mode,
        program: plain_shell,
        args: Vec::new(),
        env: plan_env,
        env_remove,
        plugin_bridge_enabled: false,
        automation_socket_enabled: false,
        warnings,
        managed_paths: None,
    }
}

fn push_warning_unique(warnings: &mut Vec<StackWarning>, warning: StackWarning) {
    if !warnings.contains(&warning) {
        warnings.push(warning);
    }
}

fn strip_shell_data_dir_into(
    shell_data_dir: &Path,
    existing: Option<&str>,
    plan_env: &mut BTreeMap<String, String>,
    env_remove: &mut Vec<String>,
) {
    let Some(target) = shell_data_dir.to_str() else {
        return;
    };
    let Some(existing_val) = existing else {
        return;
    };
    if !existing_val.split(':').any(|entry| entry == target) {
        return;
    }

    let cleaned = existing_val
        .split(':')
        .filter(|entry| *entry != target)
        .collect::<Vec<_>>()
        .join(":");

    if cleaned.is_empty() {
        env_remove.push(ENV_XDG_DATA_DIRS.to_string());
    } else {
        plan_env.insert(ENV_XDG_DATA_DIRS.to_string(), cleaned);
    }
}

fn prepend_xdg_data_dir(shell_data_dir: &str, existing: Option<&str>) -> String {
    let base = existing
        .filter(|val| !val.is_empty())
        .unwrap_or(DEFAULT_XDG_DATA_DIRS);
    format!("{shell_data_dir}:{base}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepend_xdg_data_dir_uses_standard_default_when_unset() {
        let joined = prepend_xdg_data_dir("/tmp/ourio/shell", None);
        assert_eq!(joined, "/tmp/ourio/shell:/usr/local/share:/usr/share");
    }

    #[test]
    fn fallback_plain_plan_strips_stack_env_and_shell_data_dir() {
        let paths = ManagedPaths::from_root(PathBuf::from("/tmp/xdg/ourio"));
        let env = LaunchEnv {
            xdg_config_home: Some(PathBuf::from("/tmp/xdg")),
            home: Some(PathBuf::from("/srv/users/example")),
            shell: Some("/usr/bin/fish".to_string()),
            xdg_data_dirs: Some(format!(
                "{}:/usr/local/share:/usr/share",
                paths.shell_data_dir.display()
            )),
            path: None,
        };

        let plan = fallback_plain_plan(&env, &paths);
        assert_eq!(plan.mode, EffectiveStackMode::PlainFallback);
        assert_eq!(plan.program, "/usr/bin/fish");
        assert!(plan.args.is_empty());
        assert!(plan.managed_paths.is_none());
        assert!(!plan.plugin_bridge_enabled);
        assert!(!plan.automation_socket_enabled);
        assert_eq!(
            plan.env.get(ENV_OURIO_STACK_MODE).map(String::as_str),
            Some("fallback-plain")
        );
        assert_eq!(
            plan.env.get(ENV_XDG_DATA_DIRS).map(String::as_str),
            Some("/usr/local/share:/usr/share")
        );
        for removed in [
            ENV_ZELLIJ_CONFIG_DIR,
            ENV_ATUIN_CONFIG_DIR,
            ENV_OURIO_PLUGIN_BRIDGE,
            ENV_OURIO_AUTOMATION_SOCKET,
        ] {
            assert!(
                plan.env_remove.iter().any(|k| k == removed),
                "fallback_plain_plan must remove {removed}"
            );
        }
    }
}
