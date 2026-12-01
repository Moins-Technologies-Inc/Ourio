//! Pure argv builders and output parsers for stock Zellij `v0.46.1+` CLI
//! commands (`action ...`, `list-sessions`, and `pipe --name ourio-bridge`).

use std::ffi::OsString;
use std::path::Path;

use serde_json::Value;

use crate::error::BridgeError;
use crate::protocol::{BRIDGE_PIPE_NAME, encode_pipe_command};
use crate::sanitize::{
    validate_abs_path, validate_pane_id, validate_pane_name, validate_session_name,
    validate_tab_name,
};

/// Direction for `zellij action new-pane --direction <dir>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitDirection {
    /// Split horizontally to the right (`right`).
    Right,
    /// Split vertically downward (`down`).
    Down,
}

impl SplitDirection {
    /// Returns the exact stock Zellij CLI direction token.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Right => "right",
            Self::Down => "down",
        }
    }
}

/// Direction for `zellij action move-focus <dir>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusDirection {
    /// Move focus right (`right`).
    Right,
    /// Move focus left (`left`).
    Left,
    /// Move focus up (`up`).
    Up,
    /// Move focus down (`down`).
    Down,
}

impl FocusDirection {
    /// Returns the exact stock Zellij CLI direction token.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Right => "right",
            Self::Left => "left",
            Self::Up => "up",
            Self::Down => "down",
        }
    }
}

/// Summary of a Zellij session parsed from `zellij list-sessions --no-formatting`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSummary {
    /// Session name.
    pub name: String,
    /// Whether Zellij marked this session as `(current)`.
    pub is_current: bool,
    /// Whether Zellij marked this session as `(EXITED ...)`.
    pub is_exited: bool,
}

/// Parses stdout from `zellij list-sessions --no-formatting` into structured
/// [`SessionSummary`] records.
///
/// # Examples
///
/// ```
/// use ourio_zellij_bridge::parse_list_sessions_output;
///
/// let sessions = parse_list_sessions_output("work [Created 2s ago] (current)\n");
/// assert_eq!(sessions.len(), 1);
/// assert_eq!(sessions.first().map(|s| s.name.as_str()), Some("work"));
/// ```
#[must_use]
pub fn parse_list_sessions_output(stdout: &str) -> Vec<SessionSummary> {
    let mut sessions = Vec::new();
    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let Some(name) = line.split_whitespace().next() else {
            continue;
        };
        if validate_session_name(name).is_err() {
            continue;
        }
        let is_current = line.contains("(current)");
        let is_exited = line.contains("(EXITED");
        sessions.push(SessionSummary {
            name: name.to_owned(),
            is_current,
            is_exited,
        });
    }
    sessions
}

pub(crate) fn build_new_tab_argv(
    session: &str,
    name: Option<&str>,
    cwd: Option<&Path>,
) -> Result<Vec<OsString>, BridgeError> {
    validate_session_name(session)?;
    let mut args = vec![
        OsString::from(format!("--session={session}")),
        OsString::from("action"),
        OsString::from("new-tab"),
    ];
    if let Some(tab_name) = name {
        validate_tab_name(tab_name)?;
        args.push(OsString::from("--name"));
        args.push(OsString::from(tab_name));
    }
    if let Some(dir) = cwd {
        let validated = validate_abs_path(dir)?;
        args.push(OsString::from("--cwd"));
        args.push(validated.into_os_string());
    }
    Ok(args)
}

pub(crate) fn build_go_to_tab_argv(
    session: &str,
    index: usize,
) -> Result<Vec<OsString>, BridgeError> {
    validate_session_name(session)?;
    if index == 0 {
        return Err(BridgeError::InvalidTabIndex { index });
    }
    Ok(vec![
        OsString::from(format!("--session={session}")),
        OsString::from("action"),
        OsString::from("go-to-tab"),
        OsString::from(index.to_string()),
    ])
}

pub(crate) fn build_go_to_tab_by_id_argv(
    session: &str,
    tab_id: u32,
) -> Result<Vec<OsString>, BridgeError> {
    validate_session_name(session)?;
    Ok(vec![
        OsString::from(format!("--session={session}")),
        OsString::from("action"),
        OsString::from("go-to-tab-by-id"),
        OsString::from(tab_id.to_string()),
    ])
}

pub(crate) fn build_go_to_tab_name_argv(
    session: &str,
    name: &str,
    create: bool,
) -> Result<Vec<OsString>, BridgeError> {
    validate_session_name(session)?;
    validate_tab_name(name)?;
    let mut args = vec![
        OsString::from(format!("--session={session}")),
        OsString::from("action"),
        OsString::from("go-to-tab-name"),
    ];
    if create {
        args.push(OsString::from("--create"));
    }
    args.push(OsString::from(name));
    Ok(args)
}

pub(crate) fn build_rename_tab_argv(
    session: &str,
    name: &str,
    tab_id: Option<u32>,
) -> Result<Vec<OsString>, BridgeError> {
    validate_session_name(session)?;
    validate_tab_name(name)?;
    let mut args = vec![
        OsString::from(format!("--session={session}")),
        OsString::from("action"),
        OsString::from("rename-tab"),
    ];
    if let Some(id) = tab_id {
        args.push(OsString::from("--tab-id"));
        args.push(OsString::from(id.to_string()));
    }
    args.push(OsString::from(name));
    Ok(args)
}

pub(crate) fn build_close_tab_argv(
    session: &str,
    tab_id: Option<u32>,
) -> Result<Vec<OsString>, BridgeError> {
    validate_session_name(session)?;
    let mut args = vec![
        OsString::from(format!("--session={session}")),
        OsString::from("action"),
        OsString::from("close-tab"),
    ];
    if let Some(id) = tab_id {
        args.push(OsString::from("--tab-id"));
        args.push(OsString::from(id.to_string()));
    }
    Ok(args)
}

pub(crate) fn build_new_pane_argv(
    session: &str,
    direction: Option<SplitDirection>,
    name: Option<&str>,
    cwd: Option<&Path>,
) -> Result<Vec<OsString>, BridgeError> {
    validate_session_name(session)?;
    let mut args = vec![
        OsString::from(format!("--session={session}")),
        OsString::from("action"),
        OsString::from("new-pane"),
    ];
    if let Some(dir) = direction {
        args.push(OsString::from("--direction"));
        args.push(OsString::from(dir.as_str()));
    }
    if let Some(pane_name) = name {
        validate_pane_name(pane_name)?;
        args.push(OsString::from("--name"));
        args.push(OsString::from(pane_name));
    }
    if let Some(dir) = cwd {
        let validated = validate_abs_path(dir)?;
        args.push(OsString::from("--cwd"));
        args.push(validated.into_os_string());
    }
    Ok(args)
}

pub(crate) fn build_move_focus_argv(
    session: &str,
    direction: FocusDirection,
) -> Result<Vec<OsString>, BridgeError> {
    validate_session_name(session)?;
    Ok(vec![
        OsString::from(format!("--session={session}")),
        OsString::from("action"),
        OsString::from("move-focus"),
        OsString::from(direction.as_str()),
    ])
}

pub(crate) fn build_close_pane_argv(
    session: &str,
    pane_id: Option<&str>,
) -> Result<Vec<OsString>, BridgeError> {
    validate_session_name(session)?;
    let mut args = vec![
        OsString::from(format!("--session={session}")),
        OsString::from("action"),
        OsString::from("close-pane"),
    ];
    if let Some(id) = pane_id {
        validate_pane_id(id)?;
        args.push(OsString::from("--pane-id"));
        args.push(OsString::from(id));
    }
    Ok(args)
}

pub(crate) fn build_list_sessions_argv() -> Vec<OsString> {
    vec![
        OsString::from("list-sessions"),
        OsString::from("--no-formatting"),
    ]
}

pub(crate) fn build_pipe_argv(
    session: &str,
    op: &str,
    args: Value,
) -> Result<Vec<OsString>, BridgeError> {
    validate_session_name(session)?;
    let payload = encode_pipe_command(op, args)?;
    Ok(vec![
        OsString::from(format!("--session={session}")),
        OsString::from("pipe"),
        OsString::from("--name"),
        OsString::from(BRIDGE_PIPE_NAME),
        OsString::from("--"),
        OsString::from(payload),
    ])
}
