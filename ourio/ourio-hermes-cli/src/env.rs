//! The environment the helper reads: the names of plan `OUR-041`, section
//! 1.6, the two Zellij variables of a pane, and the log sink.

use std::collections::HashMap;
use std::time::Duration;

use crate::logging::Reason;

/// Directory holding the shell hook files (set by the launcher).
pub(crate) const HOOK_DIR: &str = "OURIO_HERMES_HOOK_DIR";
/// Marker of the pane that already has a watcher: `<session>:<pane id>`.
pub(crate) const WATCH: &str = "OURIO_HERMES_WATCH";
/// Session id for the shell hook of a restored pane.
pub(crate) const RESUME_SESSION: &str = "OURIO_HERMES_RESUME_SESSION";
/// Directory for the shell hook of a restored pane.
pub(crate) const RESUME_CWD: &str = "OURIO_HERMES_RESUME_CWD";
/// Profile for the shell hook of a restored pane.
pub(crate) const RESUME_PROFILE: &str = "OURIO_HERMES_RESUME_PROFILE";
/// Pid of the one shell the three resume values are meant for.
pub(crate) const RESUME_PID: &str = "OURIO_HERMES_RESUME_PID";
/// The four variables a restored pane's shell hook consumes and erases.
pub(crate) const RESUME_VARS: [&str; 4] =
    [RESUME_SESSION, RESUME_CWD, RESUME_PROFILE, RESUME_PID];
/// Marker of a pane whose root process was `ourio-hermes resume`.
pub(crate) const PANE_ROOT: &str = "OURIO_HERMES_PANE_ROOT";
/// `1` switches session recovery off.
pub(crate) const DISABLE: &str = "OURIO_HERMES_DISABLE";
/// Grace period before a quit counts as deliberate, in milliseconds.
pub(crate) const CLEAR_GRACE_MS: &str = "OURIO_HERMES_CLEAR_GRACE_MS";
/// Log sink: an absolute file path. Without it nothing is logged.
pub(crate) const LOG: &str = "OURIO_HERMES_LOG";
/// Log level of the sink (`error`, `warn`, `info`, `debug`, `trace`).
pub(crate) const LOG_LEVEL: &str = "OURIO_HERMES_LOG_LEVEL";
/// Name of the Zellij session a pane belongs to (set by Zellij).
pub(crate) const ZELLIJ_SESSION_NAME: &str = "ZELLIJ_SESSION_NAME";
/// Id of the pane (set by Zellij).
pub(crate) const ZELLIJ_PANE_ID: &str = "ZELLIJ_PANE_ID";

const DEFAULT_GRACE_MS: u64 = 3000;
const GRACE_RANGE_MS: std::ops::RangeInclusive<u64> = 500..=30_000;
const MAX_SESSION_NAME_LEN: usize = 128;
const MAX_PANE_DIGITS: usize = 20;

/// A snapshot of the process environment (values that are valid UTF-8).
#[derive(Debug, Clone, Default)]
pub(crate) struct Env {
    vars: HashMap<String, String>,
}

impl Env {
    /// Reads the environment of this process once.
    pub(crate) fn from_process() -> Self {
        let vars = std::env::vars_os()
            .filter_map(|(key, value)| {
                Some((key.into_string().ok()?, value.into_string().ok()?))
            })
            .collect();
        Self { vars }
    }

    /// Builds an environment from given values.
    #[cfg(test)]
    pub(crate) fn from_map(vars: HashMap<String, String>) -> Self {
        Self { vars }
    }

    /// Returns the value of `name`, if set.
    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.vars.get(name).map(String::as_str)
    }
}

/// Returns `true` when recovery is switched off (`OURIO_HERMES_DISABLE=1`).
pub(crate) fn recovery_disabled(env: &Env) -> bool {
    env.get(DISABLE) == Some("1")
}

/// Returns the grace period: `OURIO_HERMES_CLEAR_GRACE_MS` when it is a plain
/// number from 500 to 30000, otherwise the default of 3000 ms.
pub(crate) fn clear_grace(env: &Env) -> Duration {
    let millis = env
        .get(CLEAR_GRACE_MS)
        .filter(|text| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|text| text.parse::<u64>().ok())
        .filter(|millis| GRACE_RANGE_MS.contains(millis))
        .unwrap_or(DEFAULT_GRACE_MS);
    Duration::from_millis(millis)
}

/// The Zellij session and pane a helper process runs in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PaneTarget {
    /// Validated session name.
    pub(crate) session: String,
    /// Validated pane id: `<digits>` or `terminal_<digits>`.
    pub(crate) pane: String,
}

impl PaneTarget {
    /// Reads and validates `ZELLIJ_SESSION_NAME` and `ZELLIJ_PANE_ID`.
    pub(crate) fn from_env(env: &Env) -> Result<Self, Reason> {
        let session = env.get(ZELLIJ_SESSION_NAME).ok_or(Reason::NotInZellij)?;
        let pane = env.get(ZELLIJ_PANE_ID).ok_or(Reason::NotInZellij)?;
        if !valid_session_name(session) || !valid_pane_id(pane) {
            return Err(Reason::NotInZellij);
        }
        Ok(Self {
            session: session.to_owned(),
            pane: pane.to_owned(),
        })
    }

    /// The value of the watcher marker and of the pane-root marker for this
    /// pane: `<session name>:<pane id>`.
    pub(crate) fn marker(&self) -> String {
        format!("{}:{}", self.session, self.pane)
    }
}

/// A session name that is safe as one argument: not empty, at most 128
/// bytes, no leading `-`, no control character and no path separator.
pub(crate) fn valid_session_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_SESSION_NAME_LEN
        && !name.starts_with('-')
        && name != "."
        && name != ".."
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
}

fn valid_pane_id(pane: &str) -> bool {
    let digits = pane.strip_prefix("terminal_").unwrap_or(pane);
    !digits.is_empty()
        && digits.len() <= MAX_PANE_DIGITS
        && digits.bytes().all(|b| b.is_ascii_digit())
}
