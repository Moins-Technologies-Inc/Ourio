//! Adaptive widget backend resolution, Ouro infra probing, and non-Ouro command fallback.

use std::path::{Component, Path, PathBuf};

use crate::command::{AllowedCommand, CommandAllowlist, CommandRunner};
use crate::error::{CommandRejectReason, WidgetError};
use crate::model::{BackendKind, WidgetAction, WidgetSnapshot};
pub use crate::parser::{
    parse_bluetoothctl_devices, parse_nmcli_status, parse_playerctl_metadata, parse_upower_battery,
    parse_wpctl_volume,
};
use crate::policy::{WidgetAccessPolicy, authorize_action};
use crate::sanitize::{is_valid_bluetooth_address, is_valid_cli_operand};

/// Discovered pre-existing Ouro infrastructure endpoint.
///
/// # Examples
///
/// ```
/// use std::path::PathBuf;
/// use ourio_widgets::OuroInfraEndpoint;
///
/// let ep = OuroInfraEndpoint::OuroSystemSocket(PathBuf::from("/srv/test/ouro-system.sock"));
/// assert!(matches!(ep, OuroInfraEndpoint::OuroSystemSocket(_)));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OuroInfraEndpoint {
    /// `OuroControlCenter` IPC socket path.
    ControlCenterSocket(PathBuf),
    /// `OuroSystem` (CORE-012) IPC socket path.
    OuroSystemSocket(PathBuf),
    /// `Module1` (CORE-008) D-Bus or IPC service name.
    Module1Bus(String),
}

/// Probes the host environment for pre-existing Ouro infrastructure.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{OuroInfraEndpoint, OuroInfraProbe};
///
/// struct NoOuro;
/// impl OuroInfraProbe for NoOuro {
///     fn probe(&self) -> Option<OuroInfraEndpoint> {
///         None
///     }
/// }
///
/// assert_eq!(NoOuro.probe(), None);
/// ```
pub trait OuroInfraProbe {
    /// Returns the highest-priority Ouro endpoint if present on this system.
    fn probe(&self) -> Option<OuroInfraEndpoint>;
}

/// Default probe that checks standard runtime socket paths for Ouro services.
///
/// # Examples
///
/// ```
/// use std::path::PathBuf;
/// use ourio_widgets::{OuroInfraProbe, SystemOuroInfraProbe};
///
/// let probe = SystemOuroInfraProbe::with_runtime_dir(PathBuf::from("/srv/test/nonexistent"));
/// assert_eq!(probe.probe(), None);
/// ```
#[derive(Debug, Clone, Default)]
pub struct SystemOuroInfraProbe {
    runtime_dir: Option<PathBuf>,
}

impl SystemOuroInfraProbe {
    /// Creates a probe that inspects `runtime_dir` for Ouro IPC sockets.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::path::PathBuf;
    /// use ourio_widgets::SystemOuroInfraProbe;
    ///
    /// let _probe = SystemOuroInfraProbe::with_runtime_dir(PathBuf::from("/srv/test/run"));
    /// ```
    #[must_use]
    pub fn with_runtime_dir(runtime_dir: PathBuf) -> Self {
        Self {
            runtime_dir: Some(runtime_dir),
        }
    }
}

fn is_safe_runtime_dir(dir: &Path) -> bool {
    dir.is_absolute()
        && !dir
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
}

fn validate_bluetooth_address(address: &str) -> Result<(), WidgetError> {
    if !is_valid_bluetooth_address(address) {
        return Err(WidgetError::CommandRejected {
            reason: CommandRejectReason::InvalidOperand,
        });
    }
    Ok(())
}

fn validate_cli_operand(operand: &str) -> Result<(), WidgetError> {
    if !is_valid_cli_operand(operand) {
        return Err(WidgetError::CommandRejected {
            reason: CommandRejectReason::InvalidOperand,
        });
    }
    Ok(())
}

impl OuroInfraProbe for SystemOuroInfraProbe {
    fn probe(&self) -> Option<OuroInfraEndpoint> {
        let runtime_dir = self
            .runtime_dir
            .clone()
            .or_else(|| std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from));

        if let Some(dir) = runtime_dir
            && is_safe_runtime_dir(&dir)
        {
            let control_center = dir.join("ouro-control-center.sock");
            if control_center.exists() {
                return Some(OuroInfraEndpoint::ControlCenterSocket(control_center));
            }
            let ouro_system = dir.join("ouro-system.sock");
            if ouro_system.exists() {
                return Some(OuroInfraEndpoint::OuroSystemSocket(ouro_system));
            }
        }

        if let Ok(bus) = std::env::var("OURO_MODULE1_BUS")
            && !bus.is_empty()
        {
            return Some(OuroInfraEndpoint::Module1Bus(bus));
        }

        None
    }
}

/// Trait implemented by concrete widget backends (Ouro infra or command fallback).
///
/// # Examples
///
/// ```
/// use ourio_widgets::{BackendKind, WidgetAction, WidgetBackend, WidgetError, WidgetSnapshot};
///
/// struct StubBackend;
/// impl WidgetBackend for StubBackend {
///     fn kind(&self) -> BackendKind {
///         BackendKind::OuroInfra
///     }
///     fn snapshot(&self) -> Result<WidgetSnapshot, WidgetError> {
///         Ok(WidgetSnapshot::empty(BackendKind::OuroInfra))
///     }
///     fn execute(&self, _action: &WidgetAction) -> Result<(), WidgetError> {
///         Ok(())
///     }
/// }
///
/// assert_eq!(StubBackend.kind(), BackendKind::OuroInfra);
/// ```
pub trait WidgetBackend {
    /// Returns the kind of this backend.
    fn kind(&self) -> BackendKind;

    /// Collects a read-only widget snapshot.
    fn snapshot(&self) -> Result<WidgetSnapshot, WidgetError>;

    /// Executes an already-authorized widget action.
    fn execute(&self, action: &WidgetAction) -> Result<(), WidgetError>;
}

/// Configurable executable names or paths for [`CommandFallbackBackend`].
///
/// # Examples
///
/// ```
/// use ourio_widgets::FallbackPrograms;
///
/// let programs = FallbackPrograms::default();
/// assert_eq!(programs.playerctl, "playerctl");
/// assert_eq!(programs.wpctl, "wpctl");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FallbackPrograms {
    /// Media player controller executable (default: `playerctl`).
    pub playerctl: String,
    /// PipeWire / WirePlumber volume executable (default: `wpctl`).
    pub wpctl: String,
    /// Bluetooth controller executable (default: `bluetoothctl`).
    pub bluetoothctl: String,
    /// NetworkManager CLI executable (default: `nmcli`).
    pub nmcli: String,
    /// UPower battery CLI executable (default: `upower`).
    pub upower: String,
    /// Brightness control executable (default: `brightnessctl`).
    pub brightnessctl: String,
}

impl Default for FallbackPrograms {
    fn default() -> Self {
        Self {
            playerctl: "playerctl".to_owned(),
            wpctl: "wpctl".to_owned(),
            bluetoothctl: "bluetoothctl".to_owned(),
            nmcli: "nmcli".to_owned(),
            upower: "upower".to_owned(),
            brightnessctl: "brightnessctl".to_owned(),
        }
    }
}

/// Non-Ouro fallback backend backed by allowlisted `argv` commands.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{BackendKind, CommandFallbackBackend, WidgetBackend};
///
/// let backend = CommandFallbackBackend::default();
/// assert_eq!(backend.kind(), BackendKind::CommandFallback);
/// ```
#[derive(Debug, Clone)]
pub struct CommandFallbackBackend {
    allowlist: CommandAllowlist,
    runner: CommandRunner,
    programs: FallbackPrograms,
}

impl CommandFallbackBackend {
    /// Creates a fallback backend with the given allowlist, runner, and program mapping.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::{
    ///     CommandAllowlist, CommandFallbackBackend, CommandRunner, FallbackPrograms,
    /// };
    ///
    /// let _backend = CommandFallbackBackend::new(
    ///     CommandAllowlist::default(),
    ///     CommandRunner::default(),
    ///     FallbackPrograms::default(),
    /// );
    /// ```
    #[must_use]
    pub const fn new(
        allowlist: CommandAllowlist,
        runner: CommandRunner,
        programs: FallbackPrograms,
    ) -> Self {
        Self {
            allowlist,
            runner,
            programs,
        }
    }

    fn run_text(&self, program: &str, args: &[&str]) -> Result<String, WidgetError> {
        let cmd = AllowedCommand::new(&self.allowlist, program, args.iter().copied())?;
        let output = self.runner.run(&cmd)?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn run_text_with_unit_separator(
        &self,
        program: &str,
        args: &[&str],
    ) -> Result<String, WidgetError> {
        let cmd = AllowedCommand::new_with_unit_separator(
            &self.allowlist,
            program,
            args.iter().copied(),
        )?;
        let output = self.runner.run(&cmd)?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

impl Default for CommandFallbackBackend {
    fn default() -> Self {
        Self::new(
            CommandAllowlist::default(),
            CommandRunner::default(),
            FallbackPrograms::default(),
        )
    }
}

impl WidgetBackend for CommandFallbackBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::CommandFallback
    }

    fn snapshot(&self) -> Result<WidgetSnapshot, WidgetError> {
        let mut snap = WidgetSnapshot::empty(BackendKind::CommandFallback);

        if let Ok(raw) = self.run_text_with_unit_separator(
            &self.programs.playerctl,
            &[
                "metadata",
                "--format",
                "{{status}}\x1f{{playerName}}\x1f{{title}}\x1f{{artist}}\x1f{{album}}",
            ],
        ) && let Ok(media) = parse_playerctl_metadata(&raw)
        {
            snap.media = Some(media);
        }

        if let Ok(raw) = self.run_text(
            &self.programs.wpctl,
            &["get-volume", "@DEFAULT_AUDIO_SINK@"],
        ) && let Ok(audio) = parse_wpctl_volume(&raw)
        {
            snap.audio = Some(audio);
        }

        if let Ok(show_raw) =
            self.run_text(&self.programs.bluetoothctl, &["--timeout", "2", "show"])
        {
            let devices_raw = self
                .run_text(
                    &self.programs.bluetoothctl,
                    &["--timeout", "2", "devices", "Connected"],
                )
                .unwrap_or_default();
            snap.bluetooth = Some(parse_bluetoothctl_devices(&show_raw, &devices_raw));
        }

        if let Ok(raw) = self.run_text(
            &self.programs.nmcli,
            &["-t", "-f", "DEVICE,TYPE,STATE", "device"],
        ) {
            snap.network = Some(parse_nmcli_status(&raw));
        }

        if let Ok(raw) = self.run_text(
            &self.programs.upower,
            &["-i", "/org/freedesktop/UPower/devices/DisplayDevice"],
        ) && let Ok(battery) = parse_upower_battery(&raw)
        {
            snap.battery = Some(battery);
        }

        Ok(snap)
    }

    fn execute(&self, action: &WidgetAction) -> Result<(), WidgetError> {
        match action {
            WidgetAction::MediaPlay => {
                self.run_text(&self.programs.playerctl, &["play"])?;
            }
            WidgetAction::MediaPause => {
                self.run_text(&self.programs.playerctl, &["pause"])?;
            }
            WidgetAction::MediaPlayPause => {
                self.run_text(&self.programs.playerctl, &["play-pause"])?;
            }
            WidgetAction::MediaNext => {
                self.run_text(&self.programs.playerctl, &["next"])?;
            }
            WidgetAction::MediaPrevious => {
                self.run_text(&self.programs.playerctl, &["previous"])?;
            }
            WidgetAction::AudioSetVolume { percent } => {
                let clamped = (*percent).min(150);
                let pct = format!("{clamped}%");
                self.run_text(
                    &self.programs.wpctl,
                    &["set-volume", "@DEFAULT_AUDIO_SINK@", &pct],
                )?;
            }
            WidgetAction::AudioToggleMute => {
                self.run_text(
                    &self.programs.wpctl,
                    &["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"],
                )?;
            }
            WidgetAction::AudioSelectSink { sink_id } => {
                validate_cli_operand(sink_id)?;
                self.run_text(&self.programs.wpctl, &["set-default", "--", sink_id])?;
            }
            WidgetAction::BrightnessSet { percent } => {
                let clamped = (*percent).min(100);
                let pct = format!("{clamped}%");
                self.run_text(&self.programs.brightnessctl, &["set", &pct])?;
            }
            WidgetAction::BluetoothSetPower { enabled } => {
                let mode = if *enabled { "on" } else { "off" };
                self.run_text(
                    &self.programs.bluetoothctl,
                    &["--timeout", "2", "power", mode],
                )?;
            }
            WidgetAction::BluetoothConnect { address } => {
                validate_bluetooth_address(address)?;
                self.run_text(
                    &self.programs.bluetoothctl,
                    &["--timeout", "2", "connect", address],
                )?;
            }
            WidgetAction::BluetoothDisconnect { address } => {
                validate_bluetooth_address(address)?;
                self.run_text(
                    &self.programs.bluetoothctl,
                    &["--timeout", "2", "disconnect", address],
                )?;
            }
            WidgetAction::BluetoothPair { address } => {
                validate_bluetooth_address(address)?;
                self.run_text(
                    &self.programs.bluetoothctl,
                    &["--timeout", "2", "pair", address],
                )?;
            }
            WidgetAction::NetworkSetWifi { enabled } => {
                let mode = if *enabled { "on" } else { "off" };
                self.run_text(&self.programs.nmcli, &["radio", "wifi", mode])?;
            }
            WidgetAction::NetworkConnect { connection_id } => {
                validate_cli_operand(connection_id)?;
                self.run_text(
                    &self.programs.nmcli,
                    &["connection", "up", "id", connection_id],
                )?;
            }
            WidgetAction::CustomAction { .. } => {
                return Err(WidgetError::UnsupportedAction {
                    widget: action.widget_kind(),
                    action: action.action_name(),
                });
            }
        }
        Ok(())
    }
}

/// Adaptive hub that selects Ouro infra when available and enforces [`WidgetAccessPolicy`].
///
/// # Examples
///
/// ```
/// use ourio_widgets::{
///     AdaptiveWidgetHub, BackendKind, CommandFallbackBackend, OuroInfraEndpoint, OuroInfraProbe,
///     WidgetAccessPolicy, WidgetAction, WidgetError,
/// };
///
/// struct NoOuro;
/// impl OuroInfraProbe for NoOuro {
///     fn probe(&self) -> Option<OuroInfraEndpoint> {
///         None
///     }
/// }
///
/// let hub = AdaptiveWidgetHub::resolve(
///     WidgetAccessPolicy::Locked,
///     &NoOuro,
///     |_| unreachable!(),
///     Box::new(CommandFallbackBackend::default()),
/// );
/// assert_eq!(hub.active_backend_kind(), BackendKind::CommandFallback);
/// assert!(matches!(
///     hub.dispatch(&WidgetAction::BluetoothSetPower { enabled: false }),
///     Err(WidgetError::UnlockRequired { .. })
/// ));
/// ```
pub struct AdaptiveWidgetHub {
    policy: WidgetAccessPolicy,
    backend: Box<dyn WidgetBackend>,
}

impl AdaptiveWidgetHub {
    /// Resolves the active backend: selects Ouro infra when `probe` discovers an endpoint,
    /// otherwise falls back to `fallback_backend`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::{
    ///     AdaptiveWidgetHub, BackendKind, CommandFallbackBackend, OuroInfraEndpoint, OuroInfraProbe,
    ///     WidgetAccessPolicy,
    /// };
    ///
    /// struct AbsentProbe;
    /// impl OuroInfraProbe for AbsentProbe {
    ///     fn probe(&self) -> Option<OuroInfraEndpoint> {
    ///         None
    ///     }
    /// }
    ///
    /// let hub = AdaptiveWidgetHub::resolve(
    ///     WidgetAccessPolicy::Unlocked,
    ///     &AbsentProbe,
    ///     |_| unreachable!(),
    ///     Box::new(CommandFallbackBackend::default()),
    /// );
    /// assert_eq!(hub.active_backend_kind(), BackendKind::CommandFallback);
    /// ```
    pub fn resolve<P, F>(
        policy: WidgetAccessPolicy,
        probe: &P,
        ouro_factory: F,
        fallback_backend: Box<dyn WidgetBackend>,
    ) -> Self
    where
        P: OuroInfraProbe,
        F: FnOnce(OuroInfraEndpoint) -> Box<dyn WidgetBackend>,
    {
        let backend = if let Some(endpoint) = probe.probe() {
            tracing::info!(
                backend = "ouro_infra",
                "selected pre-existing Ouro infrastructure widget backend"
            );
            ouro_factory(endpoint)
        } else {
            tracing::info!(
                backend = "command_fallback",
                "Ouro infrastructure absent; selected allowlisted command fallback backend"
            );
            fallback_backend
        };
        Self { policy, backend }
    }

    /// Returns the active backend kind.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::{
    ///     AdaptiveWidgetHub, BackendKind, CommandFallbackBackend, OuroInfraEndpoint, OuroInfraProbe,
    ///     WidgetAccessPolicy,
    /// };
    ///
    /// struct AbsentProbe;
    /// impl OuroInfraProbe for AbsentProbe {
    ///     fn probe(&self) -> Option<OuroInfraEndpoint> { None }
    /// }
    ///
    /// let hub = AdaptiveWidgetHub::resolve(
    ///     WidgetAccessPolicy::Locked,
    ///     &AbsentProbe,
    ///     |_| unreachable!(),
    ///     Box::new(CommandFallbackBackend::default()),
    /// );
    /// assert_eq!(hub.active_backend_kind(), BackendKind::CommandFallback);
    /// ```
    #[must_use]
    pub fn active_backend_kind(&self) -> BackendKind {
        self.backend.kind()
    }

    /// Returns the active session access policy.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::{
    ///     AdaptiveWidgetHub, CommandFallbackBackend, OuroInfraEndpoint, OuroInfraProbe,
    ///     WidgetAccessPolicy,
    /// };
    ///
    /// struct AbsentProbe;
    /// impl OuroInfraProbe for AbsentProbe {
    ///     fn probe(&self) -> Option<OuroInfraEndpoint> { None }
    /// }
    ///
    /// let hub = AdaptiveWidgetHub::resolve(
    ///     WidgetAccessPolicy::Locked,
    ///     &AbsentProbe,
    ///     |_| unreachable!(),
    ///     Box::new(CommandFallbackBackend::default()),
    /// );
    /// assert_eq!(hub.policy(), WidgetAccessPolicy::Locked);
    /// ```
    #[must_use]
    pub const fn policy(&self) -> WidgetAccessPolicy {
        self.policy
    }

    /// Updates the session access policy (e.g. when locking or unlocking the screen).
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::{
    ///     AdaptiveWidgetHub, CommandFallbackBackend, OuroInfraEndpoint, OuroInfraProbe,
    ///     WidgetAccessPolicy,
    /// };
    ///
    /// struct AbsentProbe;
    /// impl OuroInfraProbe for AbsentProbe {
    ///     fn probe(&self) -> Option<OuroInfraEndpoint> { None }
    /// }
    ///
    /// let mut hub = AdaptiveWidgetHub::resolve(
    ///     WidgetAccessPolicy::Locked,
    ///     &AbsentProbe,
    ///     |_| unreachable!(),
    ///     Box::new(CommandFallbackBackend::default()),
    /// );
    /// hub.set_policy(WidgetAccessPolicy::Unlocked);
    /// assert_eq!(hub.policy(), WidgetAccessPolicy::Unlocked);
    /// ```
    pub fn set_policy(&mut self, policy: WidgetAccessPolicy) {
        self.policy = policy;
    }

    /// Collects a read-only widget snapshot from the active backend.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use ourio_widgets::{
    ///     AdaptiveWidgetHub, CommandFallbackBackend, OuroInfraEndpoint, OuroInfraProbe,
    ///     WidgetAccessPolicy,
    /// };
    ///
    /// struct AbsentProbe;
    /// impl OuroInfraProbe for AbsentProbe {
    ///     fn probe(&self) -> Option<OuroInfraEndpoint> { None }
    /// }
    ///
    /// let hub = AdaptiveWidgetHub::resolve(
    ///     WidgetAccessPolicy::Locked,
    ///     &AbsentProbe,
    ///     |_| unreachable!(),
    ///     Box::new(CommandFallbackBackend::default()),
    /// );
    /// let _snapshot = hub.snapshot()?;
    /// # Ok::<(), ourio_widgets::WidgetError>(())
    /// ```
    pub fn snapshot(&self) -> Result<WidgetSnapshot, WidgetError> {
        self.backend.snapshot()
    }

    /// Authorizes `action` under the active policy, then dispatches it to the backend.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_widgets::{
    ///     AdaptiveWidgetHub, CommandFallbackBackend, OuroInfraEndpoint, OuroInfraProbe,
    ///     WidgetAccessPolicy, WidgetAction, WidgetError,
    /// };
    ///
    /// struct AbsentProbe;
    /// impl OuroInfraProbe for AbsentProbe {
    ///     fn probe(&self) -> Option<OuroInfraEndpoint> { None }
    /// }
    ///
    /// let hub = AdaptiveWidgetHub::resolve(
    ///     WidgetAccessPolicy::Locked,
    ///     &AbsentProbe,
    ///     |_| unreachable!(),
    ///     Box::new(CommandFallbackBackend::default()),
    /// );
    /// let err = hub.dispatch(&WidgetAction::BluetoothPair {
    ///     address: "AA:BB:CC:DD:EE:FF".to_owned(),
    /// });
    /// assert!(matches!(err, Err(WidgetError::UnlockRequired { .. })));
    /// ```
    pub fn dispatch(&self, action: &WidgetAction) -> Result<(), WidgetError> {
        authorize_action(self.policy, action)?;
        self.backend.execute(action)
    }
}
