//! `ourio-hermes start-held`: after a restore through the picker, start the
//! held panes that hold this helper's own `resume` command (plan `OUR-041`,
//! section 1.5 D).
//!
//! Only Hermes tabs start without a key press (decision OD-41-7): a held pane
//! gets one Enter only when its command string starts with this executable's
//! own path followed by `resume`. The pane list is untrusted; nothing from it
//! is started, parsed as arguments or logged.

use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::cli::StartHeldArgs;
use crate::env::valid_session_name;
use crate::logging::{Reason, reason_of};
use crate::spec::helper_path;
use crate::zellij::Zellij;

/// How long the restored session may take to answer.
const ANSWER_LIMIT: Duration = Duration::from_secs(10);
/// How long the pane list may keep changing after the first answer.
const SETTLE_LIMIT: Duration = Duration::from_secs(5);
/// Pause between two listings.
const POLL: Duration = Duration::from_millis(100);

/// The fields of one terminal pane that matter here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TerminalPane {
    /// Number of the pane (`terminal_<id>`).
    pub(crate) id: u64,
    /// The pane waits for Enter before it runs its command.
    pub(crate) held: bool,
    /// The pane's command as one string, if it has one.
    pub(crate) command: Option<String>,
}

/// Reduces the output of `zellij action list-panes -a -j` to its terminal
/// panes. `None` when the output is not a list of panes.
pub(crate) fn terminal_panes(json: &[u8]) -> Option<Vec<TerminalPane>> {
    let Value::Array(entries) = serde_json::from_slice(json).ok()? else {
        return None;
    };
    let mut panes = Vec::new();
    for entry in &entries {
        let id = entry.get("id")?.as_u64()?;
        if entry.get("is_plugin")?.as_bool()? {
            continue;
        }
        panes.push(TerminalPane {
            id,
            held: entry
                .get("is_held")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            command: entry
                .get("terminal_command")
                .and_then(Value::as_str)
                .map(str::to_owned),
        });
    }
    Some(panes)
}

/// Returns `true` when `command` is `helper`, one space, and the word
/// `resume` (alone or followed by a space).
pub(crate) fn is_own_resume(command: &str, helper: &str) -> bool {
    command
        .strip_prefix(helper)
        .and_then(|rest| rest.strip_prefix(" resume"))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
}

/// The ids of the held panes whose command is this helper's `resume`.
pub(crate) fn held_own_panes(panes: &[TerminalPane], helper: &str) -> Vec<u64> {
    panes
        .iter()
        .filter(|pane| pane.held)
        .filter(|pane| {
            pane.command
                .as_deref()
                .is_some_and(|command| is_own_resume(command, helper))
        })
        .map(|pane| pane.id)
        .collect()
}

/// Runs the command. The status is 0 always; failures are only logged.
pub(crate) fn run(args: Option<&StartHeldArgs>) -> ExitCode {
    if let Err(error) = start(args) {
        tracing::warn!(reason = reason_of(&error).as_str(), "held_panes_failed");
    }
    ExitCode::SUCCESS
}

fn start(args: Option<&StartHeldArgs>) -> anyhow::Result<()> {
    let session = args
        .map(|args| args.session.as_str())
        .filter(|name| valid_session_name(name))
        .ok_or(Reason::InvalidArguments)?;
    let helper = helper_path().ok_or(Reason::NoHelperPath)?;
    let zellij = Zellij::new(session);
    let panes = settled_panes(&zellij)?;

    let mut started: usize = 0;
    for pane in held_own_panes(&panes, &helper) {
        match zellij.run(&zellij.enter_args(pane)) {
            Ok(()) => started += 1,
            Err(reason) => {
                tracing::warn!(
                    pane_id = pane,
                    reason = reason.as_str(),
                    "held_panes_failed"
                );
            }
        }
    }
    tracing::info!(count = started, mode = "enter", "held_panes_started");
    Ok(())
}

/// Lists the panes until the session answers and two listings in a row agree
/// (a session that is still being rebuilt keeps adding panes). When the list
/// has not settled in time, the last listing is used.
fn settled_panes(zellij: &Zellij) -> Result<Vec<TerminalPane>, Reason> {
    let started = Instant::now();
    let mut answered: Option<(Instant, Vec<TerminalPane>)> = None;
    loop {
        match zellij.run_capture(&zellij.list_args()) {
            Ok(output) => {
                let panes = terminal_panes(&output).ok_or(Reason::UnexpectedOutput)?;
                match answered.take() {
                    Some((_, previous)) if previous == panes => return Ok(panes),
                    Some((first, _)) => answered = Some((first, panes)),
                    None => answered = Some((Instant::now(), panes)),
                }
            }
            // Without the program there is nothing to wait for.
            Err(Reason::ZellijNotFound) => return Err(Reason::ZellijNotFound),
            Err(_) => {}
        }
        match &answered {
            Some((first, _)) if first.elapsed() >= SETTLE_LIMIT => break,
            None if started.elapsed() >= ANSWER_LIMIT => {
                return Err(Reason::SessionNotAnswering);
            }
            _ => thread::sleep(POLL),
        }
    }
    answered
        .map(|(_, panes)| panes)
        .ok_or(Reason::SessionNotAnswering)
}
