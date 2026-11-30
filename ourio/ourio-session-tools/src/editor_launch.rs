//! Safe, shell-free editor launch construction for resolved source targets.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::error::SessionToolError;
use crate::sanitize::contains_forbidden_control;
use crate::source_nav::ResolvedSourceTarget;

/// How a custom editor template formats the file and location arguments after `--`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocationArgStyle {
    /// Pass only the canonical path after `--`.
    PathOnly,
    /// Pass `path:line:col` (or `path:line` / `path`) after `--`.
    ColonSeparated,
    /// Pass `+{line}` before `--`, followed by the canonical path.
    PlusLine,
}

/// Supported typed editor argv templates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorTemplate {
    /// Visual Studio Code (`code --goto -- <path>[:line[:col]]`).
    VsCode,
    /// Helix (`hx -- <path>[:line[:col]]`).
    Helix,
    /// Neovim (`nvim [+call cursor(line,col) | +line] -- <path>`).
    Neovim,
    /// Zed (`zed -- <path>[:line[:col]]`).
    Zed,
    /// Custom argv prefix with a typed location style; `--` is always inserted before the path.
    Custom {
        /// Additional arguments placed before `--`.
        prefix_args: Vec<String>,
        /// How file location arguments are formatted.
        location_style: LocationArgStyle,
    },
}

/// Safe, shell-free process launch specification for an editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorLaunchSpec {
    /// Canonicalized executable path (never a shell wrapper).
    pub program: PathBuf,
    /// Direct argv vector (never passed through a shell).
    pub args: Vec<String>,
}

const FORBIDDEN_WRAPPERS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "fish",
    "dash",
    "ash",
    "ksh",
    "csh",
    "tcsh",
    "mksh",
    "nu",
    "nushell",
    "pwsh",
    "powershell",
    "cmd",
    "cmd.exe",
    "env",
    "xargs",
    "nohup",
    "timeout",
    "stdbuf",
    "nice",
    "ionice",
    "sudo",
    "doas",
    "pkexec",
    "su",
    "chroot",
    "bwrap",
    "flatpak-spawn",
    "busybox",
    "toybox",
    "python",
    "python2",
    "python3",
    "pypy",
    "perl",
    "ruby",
    "node",
    "nodejs",
    "deno",
    "bun",
    "php",
    "lua",
    "awk",
    "gawk",
    "mawk",
    "nawk",
    "sed",
    "tclsh",
    "wish",
    "expect",
    "guile",
    "elvish",
    "xonsh",
    "osh",
    "oil",
    "find",
    "gdb",
    "lldb",
    "systemd-run",
];

fn is_version_or_abi_suffix(rest: &str) -> bool {
    let bytes = rest.as_bytes();
    if bytes.is_empty() || !bytes.first().is_some_and(u8::is_ascii_digit) {
        return false;
    }
    let mut seen_alpha = false;
    for &b in bytes {
        if b.is_ascii_digit() || b == b'.' {
            if seen_alpha {
                return false;
            }
        } else if b.is_ascii_lowercase() {
            seen_alpha = true;
        } else {
            return false;
        }
    }
    true
}

fn is_forbidden_shell_wrapper(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if FORBIDDEN_WRAPPERS.contains(&lower.as_str()) {
        return true;
    }
    // Catch hyphen-versioned wrappers like bash-5.2, zsh-5.9, python-3.13t, guile-3.0.
    if let Some((base, suffix)) = lower.split_once('-')
        && is_version_or_abi_suffix(suffix)
        && FORBIDDEN_WRAPPERS.contains(&base)
    {
        return true;
    }
    // Catch versioned/ABI-suffixed interpreters like python3.13t, pypy3, perl5.38, ruby3.3, lua5.4.
    for prefix in [
        "python", "pypy", "perl", "ruby", "lua", "php", "node", "guile", "tclsh", "wish",
    ] {
        if let Some(rest) = lower.strip_prefix(prefix)
            && is_version_or_abi_suffix(rest)
        {
            return true;
        }
    }
    false
}

fn is_forbidden_custom_prefix_arg(arg: &str) -> bool {
    if arg.starts_with('+') {
        return true;
    }
    if !arg.starts_with("--")
        && let Some(short_cluster) = arg.strip_prefix('-')
        && short_cluster
            .chars()
            .any(|ch| matches!(ch, 'c' | 'e' | 'f' | 'l' | 's' | 'S' | 'u'))
    {
        return true;
    }
    let lower = arg.to_ascii_lowercase();
    let stripped = lower.strip_prefix("--").or_else(|| lower.strip_prefix('-'));
    if let Some(rest) = stripped {
        for name in [
            "eval",
            "cmd",
            "command",
            "exec",
            "execute",
            "init-command",
            "funcall",
            "load",
            "script",
        ] {
            if rest == name
                || rest
                    .strip_prefix(name)
                    .is_some_and(|after| after.starts_with('='))
            {
                return true;
            }
        }
    }
    false
}

fn format_colon_target(path_str: &str, line: Option<u32>, column: Option<u32>) -> String {
    match (line, column) {
        (Some(l), Some(c)) => format!("{path_str}:{l}:{c}"),
        (Some(l), None) => format!("{path_str}:{l}"),
        (None, _) => path_str.to_string(),
    }
}

fn template_uses_colon_location(template: &EditorTemplate) -> bool {
    matches!(
        template,
        EditorTemplate::VsCode
            | EditorTemplate::Helix
            | EditorTemplate::Zed
            | EditorTemplate::Custom {
                location_style: LocationArgStyle::ColonSeparated,
                ..
            }
    )
}

/// Constructs a safe, shell-free [`EditorLaunchSpec`] for a resolved source target.
///
/// Canonicalizes `editor_binary`, rejects shell or script interpreter wrappers (including
/// symlinks pointing to them), re-verifies that `target.canonical_path` is a canonical
/// non-symlink regular file, rejects `:` in paths when using colon-delimited templates,
/// and always passes `--` before the file path argument.
///
/// # Errors
///
/// Returns [`SessionToolError::InvalidEditorBinary`],
/// [`SessionToolError::ShellWrapperForbidden`],
/// [`SessionToolError::InvalidSourceSpan`], [`SessionToolError::PathNotFound`], or
/// [`SessionToolError::EditorTemplateInvalid`].
///
/// # Examples
///
/// ```
/// use std::fs;
/// use std::os::unix::fs::PermissionsExt;
/// use ourio_session_tools::{
///     EditorTemplate, build_editor_launch, parse_source_span, resolve_source_target,
/// };
///
/// let dir = tempfile::tempdir().unwrap();
/// let root = fs::canonicalize(dir.path()).unwrap();
/// let file = root.join("main.rs");
/// fs::write(&file, "fn main() {}\n").unwrap();
/// let editor = root.join("hx");
/// fs::write(&editor, "#!/bin/true\n").unwrap();
/// fs::set_permissions(&editor, fs::Permissions::from_mode(0o755)).unwrap();
///
/// let span = parse_source_span("main.rs:1:1").unwrap();
/// let target = resolve_source_target(&span, &root, &root).unwrap();
/// let spec = build_editor_launch(&editor, &EditorTemplate::Helix, &target).unwrap();
/// assert_eq!(spec.args[0], "--");
/// ```
pub fn build_editor_launch(
    editor_binary: &Path,
    template: &EditorTemplate,
    target: &ResolvedSourceTarget,
) -> Result<EditorLaunchSpec, SessionToolError> {
    if !editor_binary.is_absolute() {
        return Err(SessionToolError::InvalidEditorBinary {
            reason: "editor binary path must be absolute",
        });
    }
    let binary_str =
        editor_binary
            .to_str()
            .ok_or(SessionToolError::InvalidEditorBinary {
                reason: "editor binary path is not valid UTF-8",
            })?;
    if binary_str.is_empty() || contains_forbidden_control(binary_str) {
        return Err(SessionToolError::InvalidEditorBinary {
            reason: "editor binary path is empty or contains control characters",
        });
    }

    if let Some(requested_name) = editor_binary.file_name().and_then(|n| n.to_str())
        && is_forbidden_shell_wrapper(requested_name)
    {
        return Err(SessionToolError::ShellWrapperForbidden {
            name: requested_name.to_string(),
        });
    }

    let canonical_editor = fs::canonicalize(editor_binary).map_err(|_| {
        SessionToolError::InvalidEditorBinary {
            reason: "editor binary does not exist or could not be canonicalized",
        }
    })?;
    let meta = fs::metadata(&canonical_editor).map_err(|_| {
        SessionToolError::InvalidEditorBinary {
            reason: "editor binary metadata unavailable",
        }
    })?;
    if !meta.is_file() || (meta.permissions().mode() & 0o111) == 0 {
        return Err(SessionToolError::InvalidEditorBinary {
            reason: "editor binary is not an executable file",
        });
    }

    let canonical_name = canonical_editor
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(SessionToolError::InvalidEditorBinary {
            reason: "editor binary has invalid filename",
        })?;
    if is_forbidden_shell_wrapper(canonical_name) {
        return Err(SessionToolError::ShellWrapperForbidden {
            name: canonical_name.to_string(),
        });
    }

    if target.line == Some(0) || target.column == Some(0) {
        return Err(SessionToolError::InvalidSourceSpan {
            reason: "line and column numbers must be 1-based",
        });
    }
    let target_str =
        target
            .canonical_path
            .to_str()
            .ok_or(SessionToolError::InvalidSourceSpan {
                reason: "resolved target path is not valid UTF-8",
            })?;
    if !target.canonical_path.is_absolute()
        || contains_forbidden_control(target_str)
        || target_str.starts_with('-')
    {
        return Err(SessionToolError::InvalidSourceSpan {
            reason: "resolved target path is invalid",
        });
    }
    if template_uses_colon_location(template) && target_str.contains(':') {
        return Err(SessionToolError::InvalidSourceSpan {
            reason: "target path contains ':' which is ambiguous with colon-delimited editor templates",
        });
    }
    let target_meta = fs::symlink_metadata(&target.canonical_path)
        .map_err(|_| SessionToolError::PathNotFound)?;
    if target_meta.file_type().is_symlink() {
        return Err(SessionToolError::InvalidSourceSpan {
            reason: "resolved target path must not be a symlink",
        });
    }
    if !target_meta.is_file() {
        return Err(SessionToolError::PathNotFound);
    }
    let re_canonical = fs::canonicalize(&target.canonical_path)
        .map_err(|_| SessionToolError::PathNotFound)?;
    if re_canonical != target.canonical_path {
        return Err(SessionToolError::InvalidSourceSpan {
            reason: "resolved target path is not canonical",
        });
    }

    let mut args = Vec::new();
    match template {
        EditorTemplate::VsCode => {
            args.push("--goto".to_string());
            args.push("--".to_string());
            args.push(format_colon_target(target_str, target.line, target.column));
        }
        EditorTemplate::Helix | EditorTemplate::Zed => {
            args.push("--".to_string());
            args.push(format_colon_target(target_str, target.line, target.column));
        }
        EditorTemplate::Neovim => {
            match (target.line, target.column) {
                (Some(l), Some(c)) => args.push(format!("+call cursor({l},{c})")),
                (Some(l), None) => args.push(format!("+{l}")),
                (None, _) => {}
            }
            args.push("--".to_string());
            args.push(target_str.to_string());
        }
        EditorTemplate::Custom {
            prefix_args,
            location_style,
        } => {
            for arg in prefix_args {
                if arg.is_empty() || contains_forbidden_control(arg) || arg == "--" {
                    return Err(SessionToolError::EditorTemplateInvalid {
                        reason: "custom prefix arg is empty, '--', or contains control chars",
                    });
                }
                if is_forbidden_custom_prefix_arg(arg) {
                    return Err(SessionToolError::EditorTemplateInvalid {
                        reason: "custom prefix arg contains forbidden eval or command flag",
                    });
                }
                args.push(arg.clone());
            }
            match location_style {
                LocationArgStyle::PathOnly => {
                    args.push("--".to_string());
                    args.push(target_str.to_string());
                }
                LocationArgStyle::ColonSeparated => {
                    args.push("--".to_string());
                    args.push(format_colon_target(
                        target_str,
                        target.line,
                        target.column,
                    ));
                }
                LocationArgStyle::PlusLine => {
                    if let Some(l) = target.line {
                        args.push(format!("+{l}"));
                    }
                    args.push("--".to_string());
                    args.push(target_str.to_string());
                }
            }
        }
    }

    Ok(EditorLaunchSpec {
        program: canonical_editor,
        args,
    })
}
