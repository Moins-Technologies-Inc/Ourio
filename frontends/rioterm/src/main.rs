// With the default subsystem, 'console', windows creates an additional console
// window for the program.
// This is silently ignored on non-windows systems.
// See https://msdn.microsoft.com/en-us/library/4cc7ya5b.aspx for more details.
#![windows_subsystem = "windows"]

mod application;
mod bindings;
mod cli;
mod constants;
mod context;
mod global_hotkey;
mod hints;
mod ime;
mod layout;
mod messenger;
mod mouse;
#[cfg(target_os = "linux")]
mod ourio;
#[cfg(windows)]
mod panic;
mod platform;
mod renderer;
mod router;
mod scheduler;
mod screen;
mod shell_integration;
mod watcher;

use clap::Parser;
use rio_backend::config::config_dir_path;
use rio_backend::event::EventPayload;
use rio_backend::{ansi, crosswords, event, performer, selection};
use std::path::PathBuf;
use std::str::FromStr;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::{
    self, layer::SubscriberExt, util::SubscriberInitExt, EnvFilter, Layer,
};

#[cfg(windows)]
use windows_sys::Win32::System::Console::{
    AttachConsole, FreeConsole, ATTACH_PARENT_PROCESS,
};

const LOG_LEVEL_ENV: &str = "RIO_LOG_LEVEL";

fn parse_env_assignment(env_config: &str) -> Option<(&str, &str)> {
    let (key, val) = env_config.split_once('=')?;
    if key.is_empty() {
        None
    } else {
        Some((key, val))
    }
}

pub fn setup_environment_variables(config: &rio_backend::config::Config) {
    #[cfg(unix)]
    {
        let terminfo = match (
            teletypewriter::terminfo_exists("xterm-rio"),
            teletypewriter::terminfo_exists("rio"),
        ) {
            // In case `xterm-rio` exists we prioritize it
            (true, _) => "xterm-rio",
            // If is only `rio` installed (which was the default for versions under 0.2.27)
            (false, true) => "rio",
            // If none, then fallback to `xterm-256color`
            (false, false) => "xterm-256color",
        };

        let span = tracing::span!(tracing::Level::INFO, "setup_environment_variables");
        let _guard = span.enter();
        tracing::info!("terminfo: {terminfo}");
        std::env::set_var("TERM", terminfo);
    }

    // https://github.com/raphamorim/rio/issues/200
    std::env::set_var("TERM_PROGRAM", "rio");
    std::env::set_var("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));

    std::env::set_var("COLORTERM", "truecolor");
    std::env::remove_var("DESKTOP_STARTUP_ID");
    std::env::remove_var("XDG_ACTIVATION_TOKEN");
    #[cfg(target_os = "macos")]
    {
        platform::macos::set_locale_environment();
        std::env::set_current_dir(dirs::home_dir().unwrap()).unwrap();
    }

    // Set env vars from config.
    for env_config in config.env_vars.iter() {
        if let Some((key, val)) = parse_env_assignment(env_config) {
            std::env::set_var(key, val);
        }
    }
}

fn setup_logs_by_filter_level(
    log_level: &str,
    log_file: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut filter_level = LevelFilter::from_str(log_level).unwrap_or(LevelFilter::OFF);

    if let Ok(data) = std::env::var(LOG_LEVEL_ENV) {
        if !data.is_empty() {
            filter_level = LevelFilter::from_str(&data).unwrap_or(filter_level);
        }
    }

    let env_filter = EnvFilter::builder().with_default_directive(filter_level.into());
    let stdout_subscriber = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stdout)
        .with_ansi(true)
        .with_filter(env_filter.parse("")?);
    let subscriber = tracing_subscriber::registry().with(stdout_subscriber);

    let mut log_file_path = PathBuf::new();
    if log_file {
        let log_dir_path = config_dir_path().join("log");
        log_file_path = log_dir_path.join("rio.log");
        std::fs::create_dir_all(&log_dir_path)?;
        let log_file = std::fs::File::create(&log_file_path)?;
        let file_subscriber = tracing_subscriber::fmt::layer()
            .with_file(true)
            .with_line_number(true)
            .with_writer(log_file)
            .with_target(false)
            .with_ansi(false)
            .with_filter(env_filter.parse("")?);
        subscriber.with(file_subscriber).init();
    } else {
        subscriber.init();
    }

    let span = tracing::span!(tracing::Level::INFO, "logger");
    let _guard = span.enter();
    tracing::info!("logging level: {log_level}");
    if log_file {
        tracing::info!("logging to a file: {}", log_file_path.display());
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "linux")]
    ourio::startup_trace::init_from_env();

    #[cfg(windows)]
    panic::attach_handler();

    // When linked with the windows subsystem windows won't automatically attach
    // to the console of the parent process, so we do it explicitly. This fails
    // silently if the parent has no console.
    #[cfg(windows)]
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }

    // Load command line options.
    #[cfg(target_os = "linux")]
    let mut _startup_phase = ourio::startup_trace::PhaseCursor::start("cli_parse");
    let args = cli::Cli::parse();
    #[cfg(target_os = "linux")]
    _startup_phase.pause();

    #[cfg(target_os = "linux")]
    if let Some(ourio::settings_cli::OurioSubcommand::Settings(cmd)) = args.subcommand {
        std::process::exit(ourio::settings_cli::run(cmd));
    }

    let write_config_path = args.window_options.terminal_options.write_config.clone();
    if let Some(config_path) = write_config_path {
        let _ = setup_logs_by_filter_level("TRACE", false);
        rio_backend::config::create_config_file(config_path);
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    _startup_phase.next("config_load");
    let (mut config, config_error) = match rio_backend::config::Config::try_load() {
        Ok(config) => (config, None),
        Err(err) => (rio_backend::config::Config::default(), Some(err)),
    };

    #[cfg(target_os = "linux")]
    _startup_phase.next("logger_setup");
    let log_to_file = args.window_options.terminal_options.enable_log_file;
    if let Err(e) = setup_logs_by_filter_level(
        &config.developer.log_level,
        log_to_file || config.developer.enable_log_file,
    ) {
        eprintln!("unable to configure the logger: {e:?}");
    }
    #[cfg(target_os = "linux")]
    _startup_phase.pause();

    let mut overrides = args.window_options.terminal_options.overrides();
    overrides.apply(&mut config);

    #[cfg(target_os = "linux")]
    _startup_phase.next("ourio_host_init");
    #[cfg(target_os = "linux")]
    let ourio_host = ourio::OurioFrontendHost::from_startup(apply_ourio_stack(
        &mut overrides,
        &mut config,
    ));

    #[cfg(target_os = "linux")]
    _startup_phase.next("env_setup");
    setup_environment_variables(&config);

    #[cfg(target_os = "linux")]
    _startup_phase.next("event_loop_build");
    let window_event_loop =
        rio_window::event_loop::EventLoop::<EventPayload>::with_user_event().build()?;

    #[cfg(target_os = "linux")]
    _startup_phase.pause();
    let app_id = args.window_options.terminal_options.app_id;

    #[cfg(target_os = "linux")]
    _startup_phase.next("application_new");
    let mut application = crate::application::Application::new(
        config,
        config_error,
        &window_event_loop,
        app_id,
        overrides,
        #[cfg(target_os = "linux")]
        ourio_host,
    );
    #[cfg(target_os = "linux")]
    _startup_phase.end();
    let _ = application.run(window_event_loop);

    #[cfg(windows)]
    unsafe {
        FreeConsole();
    }

    Ok(())
}

#[cfg(target_os = "linux")]
fn materialize_or_fallback<F>(
    plan: ourio_stack::LaunchPlan,
    env: &ourio_stack::LaunchEnv,
    materialize: F,
) -> ourio_stack::LaunchPlan
where
    F: FnOnce(&ourio_stack::ManagedPaths) -> Result<(), ourio_stack::StackError>,
{
    if let Some(paths) = plan.managed_paths.as_ref() {
        if let Err(err) = materialize(paths) {
            let (file, error_kind) = match &err {
                ourio_stack::StackError::Materialize { path, source } => (
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("ourio"),
                    format!("{:?}", source.kind()),
                ),
                ourio_stack::StackError::ReadConfig { source, .. } => {
                    ("stack.toml", format!("{:?}", source.kind()))
                }
                ourio_stack::StackError::ParseConfig { .. } => {
                    ("stack.toml", "parse".to_string())
                }
            };
            tracing::warn!(
                component = "ourio-stack",
                file = file,
                error_kind = %error_kind,
                "failed to materialize Ourio stack defaults; degrading to plain fallback"
            );
            return ourio_stack::fallback_plain_plan(env, paths);
        }
    }
    plan
}

#[cfg(target_os = "linux")]
fn stack_override_from_plan(plan: ourio_stack::LaunchPlan) -> cli::StackOverride {
    let shell = if plan.mode.uses_zellij() {
        Some(rio_backend::config::Shell {
            program: Some(plan.program),
            args: plan.args,
        })
    } else {
        None
    };

    let env_force = if plan.mode == ourio_stack::EffectiveStackMode::FullStack {
        vec!["OURIO_STACK_MODE".to_string()]
    } else {
        vec!["OURIO_STACK_MODE".to_string(), "XDG_DATA_DIRS".to_string()]
    };

    cli::StackOverride {
        shell,
        env_remove: plan.env_remove,
        env_set: plan.env.into_iter().collect(),
        env_force,
    }
}

#[cfg(target_os = "linux")]
fn apply_ourio_stack(
    overrides: &mut cli::Overrides,
    config: &mut rio_backend::config::Config,
) -> ourio::startup::OurioStartup {
    let env = ourio_stack::LaunchEnv::from_process();
    let ourio_dir = ourio_stack::resolve_ourio_config_dir(
        env.xdg_config_home.as_deref(),
        env.home.as_deref(),
    );
    // OUR-037: `-e`/`config.shell` > `--plain` > settings.toml > stack.toml >
    // defaults; a symlinked settings path fails closed to the plain fallback.
    // `--plain` reads no file; an explicit shell reads only stack.toml.
    let probe = ourio_stack::PathBinaryProbe::from_process();
    let has_explicit_shell = overrides.has_shell() || config.shell.program.is_some();
    let decision = ourio::startup::decide_startup(
        overrides.plain(),
        has_explicit_shell,
        &env,
        &probe,
        &ourio_dir,
    );
    if decision.explicit_shell_plain {
        return ourio::startup::OurioStartup::plain(
            ourio_stack::EffectiveStackMode::Plain,
        );
    }

    let plan =
        materialize_or_fallback(decision.plan, &env, ourio_stack::materialize_defaults);
    let effective_mode = plan.mode;

    for key in &plan.env_remove {
        std::env::remove_var(key);
    }

    overrides.set_stack(stack_override_from_plan(plan));
    overrides.apply_stack(config);
    ourio::startup::OurioStartup {
        mode: effective_mode,
        settings: decision.settings,
        rejection: decision.rejection,
        store: decision.store,
        file_present: decision.file_present,
        file_writable_by_others: decision.file_writable_by_others,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_env_assignment_preserves_equals_in_value_and_rejects_empty_key() {
        assert_eq!(
            parse_env_assignment("KEY=VAL=WITH=EQUALS"),
            Some(("KEY", "VAL=WITH=EQUALS"))
        );
        assert_eq!(parse_env_assignment("KEY="), Some(("KEY", "")));
        assert_eq!(parse_env_assignment("=VALUE"), None);
        assert_eq!(parse_env_assignment("NO_EQUALS"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn materialize_failure_degrades_plan_to_plain_fallback_with_no_shell() {
        struct BothBins;
        impl ourio_stack::BinaryProbe for BothBins {
            fn find_binary(&self, name: &str) -> Option<PathBuf> {
                match name {
                    "zellij" => Some(PathBuf::from("/usr/bin/zellij")),
                    "atuin" => Some(PathBuf::from("/usr/bin/atuin")),
                    _ => None,
                }
            }
        }

        let env = ourio_stack::LaunchEnv {
            xdg_config_home: Some(PathBuf::from("/tmp/xdg")),
            home: Some(PathBuf::from("/srv/users/example")),
            shell: Some("/usr/bin/fish".to_string()),
            xdg_data_dirs: Some("/tmp/xdg/ourio/shell:/usr/share".to_string()),
            path: None,
        };
        let initial = ourio_stack::resolve_launch_plan(
            false,
            &ourio_stack::StackConfig::default(),
            &env,
            &BothBins,
        );
        assert_eq!(initial.mode, ourio_stack::EffectiveStackMode::FullStack);

        let degraded = materialize_or_fallback(initial, &env, |paths| {
            Err(ourio_stack::StackError::Materialize {
                path: paths.root.clone(),
                source: std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "refusing symlink",
                ),
            })
        });
        assert_eq!(
            degraded.mode,
            ourio_stack::EffectiveStackMode::PlainFallback
        );
        assert_eq!(
            degraded.env.get("OURIO_STACK_MODE").map(String::as_str),
            Some("fallback-plain")
        );
        assert_eq!(
            degraded.env.get("XDG_DATA_DIRS").map(String::as_str),
            Some("/usr/share")
        );
        for removed in [
            "ZELLIJ_CONFIG_DIR",
            "ATUIN_CONFIG_DIR",
            "OURIO_PLUGIN_BRIDGE",
            "OURIO_AUTOMATION_SOCKET",
        ] {
            assert!(
                degraded.env_remove.iter().any(|k| k == removed),
                "degraded plan must remove {removed}"
            );
        }

        let stack_override = stack_override_from_plan(degraded);
        assert!(stack_override.shell.is_none());
        assert!(stack_override
            .env_force
            .iter()
            .any(|k| k == "XDG_DATA_DIRS"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn zellij_only_mode_forces_xdg_data_dirs_override() {
        struct ZellijOnlyBins;
        impl ourio_stack::BinaryProbe for ZellijOnlyBins {
            fn find_binary(&self, name: &str) -> Option<PathBuf> {
                if name == "zellij" {
                    Some(PathBuf::from("/usr/bin/zellij"))
                } else {
                    None
                }
            }
        }

        let env = ourio_stack::LaunchEnv {
            xdg_config_home: Some(PathBuf::from("/tmp/xdg")),
            home: Some(PathBuf::from("/srv/users/example")),
            shell: Some("/usr/bin/fish".to_string()),
            xdg_data_dirs: Some("/tmp/xdg/ourio/shell:/usr/share".to_string()),
            path: None,
        };
        let plan = ourio_stack::resolve_launch_plan(
            false,
            &ourio_stack::StackConfig::default(),
            &env,
            &ZellijOnlyBins,
        );
        assert_eq!(plan.mode, ourio_stack::EffectiveStackMode::ZellijOnly);

        let stack_override = stack_override_from_plan(plan);
        assert!(stack_override.shell.is_some());
        assert!(stack_override
            .env_force
            .iter()
            .any(|k| k == "OURIO_STACK_MODE"));
        assert!(stack_override
            .env_force
            .iter()
            .any(|k| k == "XDG_DATA_DIRS"));
    }
}
