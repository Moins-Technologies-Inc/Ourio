//! The Zellij actions the helper uses, each as a plain argument list:
//! `set-resurrect-command`, `save-session`, `list-panes` and `send-keys`.

use std::ffi::OsString;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use crate::bounded::{RunError, run_bounded};
use crate::logging::Reason;

/// Time limit of one Zellij call.
const CALL_LIMIT: Duration = Duration::from_secs(5);

/// Calls `zellij --session <name> action ...` for one session.
#[derive(Debug, Clone)]
pub(crate) struct Zellij {
    session: String,
}

impl Zellij {
    /// Targets the session called `session` (validated by the caller).
    pub(crate) fn new(session: &str) -> Self {
        Self {
            session: session.to_owned(),
        }
    }

    fn action(&self, tail: &[&str]) -> Vec<OsString> {
        let mut args = vec![
            OsString::from("--session"),
            OsString::from(&self.session),
            OsString::from("action"),
        ];
        args.extend(tail.iter().map(OsString::from));
        args
    }

    /// Registers `argv` as the command pane `pane` is resurrected with.
    pub(crate) fn set_command_args(
        &self,
        pane: &str,
        cwd: &Path,
        argv: &[String],
    ) -> Vec<OsString> {
        let mut args =
            self.action(&["set-resurrect-command", "--pane-id", pane, "--cwd"]);
        args.push(cwd.as_os_str().to_owned());
        args.push(OsString::from("--"));
        args.extend(argv.iter().map(OsString::from));
        args
    }

    /// Removes the registered command of pane `pane`.
    pub(crate) fn clear_args(&self, pane: &str) -> Vec<OsString> {
        self.action(&["set-resurrect-command", "--pane-id", pane, "--clear"])
    }

    /// Writes the session's layout to disk now.
    pub(crate) fn save_args(&self) -> Vec<OsString> {
        self.action(&["save-session"])
    }

    /// Lists every pane with all fields as JSON.
    pub(crate) fn list_args(&self) -> Vec<OsString> {
        self.action(&["list-panes", "-a", "-j"])
    }

    /// Sends one Enter to terminal pane number `pane`.
    pub(crate) fn enter_args(&self, pane: u64) -> Vec<OsString> {
        let pane = format!("terminal_{pane}");
        self.action(&["send-keys", "-p", &pane, "Enter"])
    }

    /// Runs one action; its output is discarded.
    pub(crate) fn run(&self, args: &[OsString]) -> Result<(), Reason> {
        self.call(args, false).map(|_| ())
    }

    /// Runs one action and returns what it printed on standard output.
    pub(crate) fn run_capture(&self, args: &[OsString]) -> Result<Vec<u8>, Reason> {
        self.call(args, true)
    }

    fn call(&self, args: &[OsString], capture: bool) -> Result<Vec<u8>, Reason> {
        let mut command = Command::new("zellij");
        command.args(args);
        match run_bounded(&mut command, CALL_LIMIT, capture) {
            Ok(done) if done.code == Some(0) => Ok(done.stdout),
            Ok(_) => Err(Reason::ZellijFailed),
            Err(RunError::NotFound) => Err(Reason::ZellijNotFound),
            Err(RunError::Spawn) => Err(Reason::ZellijSpawnFailed),
            Err(RunError::TimedOut) => Err(Reason::ZellijTimedOut),
        }
    }
}
