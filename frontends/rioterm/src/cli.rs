// cli.rs was retired originally from https://github.com/alacritty/alacritty/blob/e35e5ad14fce8456afdd89f2b392b9924bb27471/alacritty/src/cli.rs
// which is licensed under Apache 2.0 license.

use clap::{Args, Parser, ValueHint};
use rio_backend::config::Shell;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Parser, Default, Debug)]
#[clap(author, about)]
#[cfg_attr(
    target_os = "linux",
    clap(
        name = "ourio",
        version = crate::ourio::version_string(),
        args_conflicts_with_subcommands = true,
        subcommand_negates_reqs = true,
    )
)]
#[cfg_attr(not(target_os = "linux"), clap(version))]
pub struct Cli {
    /// Options which can be passed via IPC.
    #[clap(flatten)]
    pub window_options: WindowOptions,

    /// Linux-only Ourio subcommands (e.g. `ourio settings ...`).
    #[cfg(target_os = "linux")]
    #[command(subcommand)]
    pub subcommand: Option<crate::ourio::settings_cli::OurioSubcommand>,
}

#[derive(Serialize, Deserialize, Args, Default, Clone, Debug, PartialEq, Eq)]
pub struct WindowOptions {
    /// Terminal options which can be passed via IPC.
    #[clap(flatten)]
    pub terminal_options: TerminalOptions,
}

#[derive(Serialize, Deserialize, Args, Default, Debug, Clone, PartialEq, Eq)]
pub struct TerminalOptions {
    /// Command and args to execute (must be last argument).
    #[clap(short = 'e', long, allow_hyphen_values = true, num_args = 1..)]
    pub command: Vec<String>,

    /// Start the shell in the specified working directory.
    #[clap(short, long, value_hint = ValueHint::FilePath)]
    pub working_dir: Option<String>,

    /// Writes the config to a given path or the default location.
    #[clap(long, value_name = "PATH", value_hint = ValueHint::FilePath)]
    pub write_config: Option<Option<PathBuf>>,

    /// Writes the logs to a file inside the config directory.
    #[clap(long)]
    pub enable_log_file: bool,

    /// Start window with specified title
    #[clap(long, name = "title-placeholder")]
    pub title_placeholder: Option<String>,

    /// Set a fixed window title, ignoring titles set by the shell
    #[clap(long)]
    pub title: Option<String>,

    /// Keep the window open after the command exits, until a key is pressed
    #[clap(long)]
    pub hold: bool,

    /// Set the Wayland app_id or X11 WM_CLASS (Linux/BSD only)
    #[clap(long)]
    pub app_id: Option<String>,

    /// Bypass the default Ourio + Zellij + Atuin stack and launch a plain shell
    #[clap(long)]
    pub plain: bool,
}

impl TerminalOptions {
    /// The flags a config reload must keep.
    pub fn overrides(&self) -> Overrides {
        Overrides {
            shell: self.command(),
            working_dir: self.working_dir.as_deref().map(resolve_working_dir),
            title: self.title.clone(),
            title_placeholder: self.title_placeholder.clone(),
            hold: self.hold,
            plain: self.plain,
            stack: None,
        }
    }

    /// Shell override passed through the CLI.
    pub fn command(&self) -> Option<Shell> {
        let (program, args) = self.command.split_first()?;
        if program.is_empty() {
            return None;
        }

        Some(Shell {
            program: Some(program.clone()),
            args: args.to_vec(),
        })
    }
}

/// Startup-resolved pure Ourio stack overrides re-applied on config reload
/// without mutating process-global environment variables.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StackOverride {
    /// Stack-selected shell (e.g. Zellij) applied only when neither CLI `-e`
    /// nor `config.shell.program` explicitly overrides the session shell.
    pub shell: Option<Shell>,
    /// Environment variable keys to purge from `config.env_vars`.
    pub env_remove: Vec<String>,
    /// Environment variables to inject into `config.env_vars`.
    pub env_set: Vec<(String, String)>,
    /// Keys in `env_set` that force-override any existing `config.env_vars` entry.
    pub env_force: Vec<String>,
}

/// Launch flags applied on top of the config file, at startup and on reload.
#[derive(Clone, Debug, Default)]
pub struct Overrides {
    shell: Option<Shell>,
    /// The resolved `--working-dir`, or `Some(None)` when it was invalid.
    working_dir: Option<Option<String>>,
    title: Option<String>,
    title_placeholder: Option<String>,
    hold: bool,
    plain: bool,
    stack: Option<StackOverride>,
}

/// Canonicalizes `--working-dir`, or warns and returns None when it is
/// not a directory.
fn resolve_working_dir(path: &str) -> Option<String> {
    #[cfg(target_os = "windows")]
    let canonical = dunce::canonicalize(path);
    #[cfg(not(target_os = "windows"))]
    let canonical = std::fs::canonicalize(path);

    let resolved = canonical.and_then(|path| {
        if !path.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotADirectory,
                "Path is not a directory",
            ));
        }
        path.into_os_string().into_string().map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "Invalid UTF-8 in path")
        })
    });

    match resolved {
        Ok(path) => Some(path),
        Err(e) => {
            tracing::warn!(
                "Failed to set working directory '{path}': {e}. Using default instead."
            );
            None
        }
    }
}

impl Overrides {
    /// Whether `--plain` was passed to bypass the default Ourio stack.
    #[cfg(any(target_os = "linux", test))]
    pub fn plain(&self) -> bool {
        self.plain
    }

    /// Whether an explicit CLI `-e` command override was provided.
    #[cfg(any(target_os = "linux", test))]
    pub fn has_shell(&self) -> bool {
        self.shell.is_some()
    }

    /// Stores the startup-resolved pure stack override so live config reloads
    /// preserve it without mutating process-global environment variables.
    #[cfg(any(target_os = "linux", test))]
    pub fn set_stack(&mut self, stack: StackOverride) {
        self.stack = Some(stack);
    }

    /// Applies the startup-resolved pure stack override to `config`.
    pub fn apply_stack(&self, config: &mut rio_backend::config::Config) {
        let Some(stack) = &self.stack else {
            return;
        };

        let has_explicit_shell = self.shell.is_some() || config.shell.program.is_some();
        if stack.shell.is_some() && has_explicit_shell {
            return;
        }

        if !stack.env_remove.is_empty() {
            config.env_vars.retain(|entry| {
                let key = entry.split_once('=').map_or(entry.as_str(), |(k, _)| k);
                !stack.env_remove.iter().any(|removed| removed == key)
            });
        }

        for (key, value) in &stack.env_set {
            let force = stack.env_force.iter().any(|k| k == key);
            if force {
                config
                    .env_vars
                    .retain(|entry| entry.split_once('=').is_none_or(|(k, _)| k != key));
                config.env_vars.push(format!("{key}={value}"));
            } else {
                let already_set = config
                    .env_vars
                    .iter()
                    .any(|entry| entry.split_once('=').is_some_and(|(k, _)| k == key));
                if !already_set {
                    config.env_vars.push(format!("{key}={value}"));
                }
            }
        }

        if let Some(stack_shell) = &stack.shell {
            config.shell = stack_shell.clone();
            config.use_fork = false;
        }
    }

    /// Applies the platform blocks, then the launch flags, to a freshly
    /// loaded config.
    pub fn apply(&self, config: &mut rio_backend::config::Config) {
        config.overwrite_based_on_platform();

        if let Some(shell) = &self.shell {
            config.shell = shell.clone();
            config.use_fork = false;
        }
        if let Some(working_dir) = &self.working_dir {
            config.working_dir = working_dir.clone();
        }
        if let Some(title) = &self.title {
            config.title.placeholder = Some(title.clone());
            config.title.content = title.clone();
        } else if let Some(placeholder) = &self.title_placeholder {
            config.title.placeholder = Some(placeholder.clone());
        }
        if self.hold {
            config.hold = true;
        }

        #[cfg(target_os = "linux")]
        if std::path::Path::new("/.flatpak-info").exists() {
            config.use_fork = false;
        }

        self.apply_stack(config);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rio_backend::config::Config;

    fn options(args: &[&str]) -> TerminalOptions {
        let mut argv = vec!["rio"];
        argv.extend_from_slice(args);
        Cli::parse_from(argv).window_options.terminal_options
    }

    #[test]
    fn title_pins_the_window_title() {
        let mut config = Config::default();
        options(&["--title=btop", "--title-placeholder=x"])
            .overrides()
            .apply(&mut config);
        assert_eq!(config.title.content, "btop");
        assert_eq!(config.title.placeholder.as_deref(), Some("btop"));
    }

    #[test]
    fn title_placeholder_keeps_the_title_template() {
        let mut config = Config::default();
        let content = config.title.content.clone();
        options(&["--title-placeholder=x"])
            .overrides()
            .apply(&mut config);
        assert_eq!(config.title.content, content);
        assert_eq!(config.title.placeholder.as_deref(), Some("x"));
    }

    #[test]
    fn no_flags_keep_the_configured_title() {
        let mut config = Config::default();
        config.title.placeholder = Some(String::from("Rio"));
        options(&[]).overrides().apply(&mut config);
        assert_eq!(config.title.placeholder.as_deref(), Some("Rio"));
        assert!(!config.hold);
    }

    #[test]
    fn command_survives_reapplying() {
        let overrides = options(&["-e", "htop"]).overrides();
        let mut config = Config::default();
        overrides.apply(&mut config);
        assert_eq!(config.shell.program.as_deref(), Some("htop"));
        assert!(!config.use_fork);
    }

    #[test]
    fn hold_flag_sets_hold() {
        let mut config = Config::default();
        options(&["--hold", "-e", "true"])
            .overrides()
            .apply(&mut config);
        assert!(config.hold);
    }

    #[test]
    fn plain_flag_sets_plain_override() {
        assert!(!options(&[]).overrides().plain);
        assert!(options(&["--plain"]).overrides().plain);
    }

    #[test]
    fn stack_override_survives_update_config_reload() {
        let mut overrides = options(&[]).overrides();
        overrides.set_stack(StackOverride {
            shell: Some(Shell {
                program: Some("/usr/bin/zellij".to_string()),
                args: vec![
                    "--config-dir".to_string(),
                    "/tmp/xdg/ourio/zellij".to_string(),
                ],
            }),
            env_remove: Vec::new(),
            env_set: vec![
                (
                    "ZELLIJ_CONFIG_DIR".to_string(),
                    "/tmp/xdg/ourio/zellij".to_string(),
                ),
                ("OURIO_STACK_MODE".to_string(), "default".to_string()),
            ],
            env_force: vec!["OURIO_STACK_MODE".to_string()],
        });

        let mut startup_cfg = Config::default();
        overrides.apply(&mut startup_cfg);
        assert_eq!(
            startup_cfg.shell.program.as_deref(),
            Some("/usr/bin/zellij")
        );
        assert!(!startup_cfg.use_fork);

        let mut reloaded_cfg = Config::default();
        overrides.apply(&mut reloaded_cfg);
        assert_eq!(
            reloaded_cfg.shell.program.as_deref(),
            Some("/usr/bin/zellij")
        );
        assert!(!reloaded_cfg.use_fork);
        assert!(reloaded_cfg
            .env_vars
            .iter()
            .any(|e| e == "ZELLIJ_CONFIG_DIR=/tmp/xdg/ourio/zellij"));
        assert!(reloaded_cfg
            .env_vars
            .iter()
            .any(|e| e == "OURIO_STACK_MODE=default"));
    }

    #[test]
    fn explicit_cli_command_or_config_shell_bypasses_zellij_stack_injection() {
        let zellij_stack = StackOverride {
            shell: Some(Shell {
                program: Some("/usr/bin/zellij".to_string()),
                args: vec!["--config-dir".to_string(), "/tmp/z".to_string()],
            }),
            env_remove: Vec::new(),
            env_set: vec![
                ("ZELLIJ_CONFIG_DIR".to_string(), "/tmp/z".to_string()),
                ("OURIO_STACK_MODE".to_string(), "default".to_string()),
            ],
            env_force: vec!["OURIO_STACK_MODE".to_string()],
        };

        let mut cli_cmd_overrides = options(&["-e", "htop"]).overrides();
        cli_cmd_overrides.set_stack(zellij_stack.clone());
        let mut cfg_cli = Config::default();
        cli_cmd_overrides.apply(&mut cfg_cli);
        assert_eq!(cfg_cli.shell.program.as_deref(), Some("htop"));
        assert!(!cfg_cli.use_fork);
        assert!(!cfg_cli
            .env_vars
            .iter()
            .any(|e| e.starts_with("ZELLIJ_CONFIG_DIR=")));
        assert!(!cfg_cli
            .env_vars
            .iter()
            .any(|e| e == "OURIO_STACK_MODE=default"));

        let mut plain_overrides = options(&[]).overrides();
        plain_overrides.set_stack(zellij_stack);
        let mut cfg_user_shell = Config::default();
        cfg_user_shell.shell.program = Some("/bin/bash".to_string());
        plain_overrides.apply(&mut cfg_user_shell);
        assert_eq!(cfg_user_shell.shell.program.as_deref(), Some("/bin/bash"));
        assert!(!cfg_user_shell
            .env_vars
            .iter()
            .any(|e| e.starts_with("ZELLIJ_CONFIG_DIR=")));
        assert!(!cfg_user_shell
            .env_vars
            .iter()
            .any(|e| e == "OURIO_STACK_MODE=default"));
    }

    #[test]
    fn plain_stack_override_purges_env_remove_and_force_overrides_mode() {
        let mut overrides = options(&["--plain"]).overrides();
        overrides.set_stack(StackOverride {
            shell: None,
            env_remove: vec![
                "OURIO_PLUGIN_BRIDGE".to_string(),
                "ZELLIJ_CONFIG_DIR".to_string(),
                "ATUIN_CONFIG_DIR".to_string(),
            ],
            env_set: vec![
                ("OURIO_STACK_MODE".to_string(), "plain".to_string()),
                ("XDG_DATA_DIRS".to_string(), "/usr/share".to_string()),
            ],
            env_force: vec!["OURIO_STACK_MODE".to_string(), "XDG_DATA_DIRS".to_string()],
        });

        let mut cfg = Config {
            env_vars: vec![
                "OURIO_PLUGIN_BRIDGE=1".to_string(),
                "ZELLIJ_CONFIG_DIR=/stale".to_string(),
                "ATUIN_CONFIG_DIR=/stale".to_string(),
                "OURIO_STACK_MODE=default".to_string(),
                "KEEP_ME=yes".to_string(),
            ],
            ..Config::default()
        };
        overrides.apply(&mut cfg);

        assert!(!cfg
            .env_vars
            .iter()
            .any(|e| e.starts_with("OURIO_PLUGIN_BRIDGE=")));
        assert!(!cfg
            .env_vars
            .iter()
            .any(|e| e.starts_with("ZELLIJ_CONFIG_DIR=")));
        assert!(!cfg
            .env_vars
            .iter()
            .any(|e| e.starts_with("ATUIN_CONFIG_DIR=")));
        assert!(cfg.env_vars.iter().any(|e| e == "OURIO_STACK_MODE=plain"));
        assert!(!cfg.env_vars.iter().any(|e| e == "OURIO_STACK_MODE=default"));
        assert!(cfg.env_vars.iter().any(|e| e == "XDG_DATA_DIRS=/usr/share"));
        assert!(cfg.env_vars.iter().any(|e| e == "KEEP_ME=yes"));
    }
}
