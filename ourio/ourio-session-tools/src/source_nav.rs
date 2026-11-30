//! Modifier-click `file:line:col` source navigation and safe editor launch construction.

use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

pub use crate::editor_launch::{
    EditorLaunchSpec, EditorTemplate, LocationArgStyle, build_editor_launch,
};
use crate::error::SessionToolError;
use crate::sanitize::contains_forbidden_control;

/// Parsed source location span extracted from terminal output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceSpan {
    /// Raw path string before resolution against CWD.
    pub path: String,
    /// Optional 1-based line number.
    pub line: Option<u32>,
    /// Optional 1-based column number.
    pub column: Option<u32>,
}

/// Canonicalized source file target verified to reside within an allowed root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSourceTarget {
    /// Canonical filesystem path to the target file.
    pub canonical_path: PathBuf,
    /// Optional 1-based line number.
    pub line: Option<u32>,
    /// Optional 1-based column number.
    pub column: Option<u32>,
}

fn parse_positive_u32(text: &str) -> Result<u32, SessionToolError> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SessionToolError::InvalidSourceSpan {
            reason: "line or column is not a valid positive integer",
        });
    }
    let val = text
        .parse::<u32>()
        .map_err(|_| SessionToolError::InvalidSourceSpan {
            reason: "line or column overflows u32",
        })?;
    if val == 0 {
        return Err(SessionToolError::InvalidSourceSpan {
            reason: "line and column numbers must be 1-based",
        });
    }
    Ok(val)
}

fn validate_raw_path(path: &str) -> Result<(), SessionToolError> {
    if path.is_empty() {
        return Err(SessionToolError::InvalidSourceSpan {
            reason: "empty source path",
        });
    }
    if contains_forbidden_control(path) {
        return Err(SessionToolError::InvalidSourceSpan {
            reason: "source path contains control or bidi characters",
        });
    }
    if path.starts_with('-') {
        return Err(SessionToolError::InvalidSourceSpan {
            reason: "source path must not start with '-'",
        });
    }
    Ok(())
}

/// Parses a source location span from terminal text.
///
/// Supports `path`, `path:line`, `path:line:col`, `path(line)`, `path(line,col)`,
/// and Rust diagnostic `--> path:line:col` prefixes.
///
/// # Errors
///
/// Returns [`SessionToolError::InvalidSourceSpan`] if the input is empty, starts with `-`,
/// contains control/bidi/zero-width characters, or has invalid/zero line or column numbers.
///
/// # Examples
///
/// ```
/// use ourio_session_tools::{SourceSpan, parse_source_span};
///
/// let span = parse_source_span("--> src/lib.rs:42:7").unwrap();
/// assert_eq!(
///     span,
///     SourceSpan {
///         path: "src/lib.rs".to_string(),
///         line: Some(42),
///         column: Some(7),
///     }
/// );
/// ```
pub fn parse_source_span(raw: &str) -> Result<SourceSpan, SessionToolError> {
    if contains_forbidden_control(raw) {
        return Err(SessionToolError::InvalidSourceSpan {
            reason: "span contains control or bidi characters",
        });
    }

    let trimmed = raw.trim_matches(|c: char| c == ' ' || c == '\t');
    let without_arrow = trimmed
        .strip_prefix("-->")
        .map(|rest| rest.trim_matches(|c: char| c == ' ' || c == '\t'))
        .unwrap_or(trimmed);

    if without_arrow.is_empty() {
        return Err(SessionToolError::InvalidSourceSpan {
            reason: "empty source span",
        });
    }

    // Parenthesized form: path(line,col) or path(line)
    if let Some(before_close) = without_arrow.strip_suffix(')')
        && let Some((path_part, coords)) = before_close.rsplit_once('(')
    {
        validate_raw_path(path_part)?;
        let (line, column) = if let Some((l_str, c_str)) = coords.split_once(',') {
            (
                Some(parse_positive_u32(l_str.trim())?),
                Some(parse_positive_u32(c_str.trim())?),
            )
        } else {
            (Some(parse_positive_u32(coords.trim())?), None)
        };
        return Ok(SourceSpan {
            path: path_part.to_string(),
            line,
            column,
        });
    }

    // Colon-separated form: path:line:col or path:line (optional trailing ':')
    let candidate = without_arrow.strip_suffix(':').unwrap_or(without_arrow);
    if let Some((rest, last)) = candidate.rsplit_once(':')
        && !last.is_empty()
        && last.bytes().all(|b| b.is_ascii_digit())
    {
        let last_num = parse_positive_u32(last)?;
        if let Some((prefix, mid)) = rest.rsplit_once(':')
            && !mid.is_empty()
            && mid.bytes().all(|b| b.is_ascii_digit())
        {
            let mid_num = parse_positive_u32(mid)?;
            validate_raw_path(prefix)?;
            return Ok(SourceSpan {
                path: prefix.to_string(),
                line: Some(mid_num),
                column: Some(last_num),
            });
        }
        validate_raw_path(rest)?;
        return Ok(SourceSpan {
            path: rest.to_string(),
            line: Some(last_num),
            column: None,
        });
    }

    validate_raw_path(candidate)?;
    Ok(SourceSpan {
        path: candidate.to_string(),
        line: None,
        column: None,
    })
}

const MAX_SYMLINK_HOPS: usize = 40;

fn pop_dir_within_root(
    cur: &Path,
    canonical_root: &Path,
) -> Result<PathBuf, SessionToolError> {
    let mut popped = cur.to_path_buf();
    popped.pop();
    if !popped.starts_with(canonical_root) {
        return Err(SessionToolError::PathOutsideAllowedRoot);
    }
    match fs::symlink_metadata(cur) {
        Ok(meta) if meta.is_dir() => Ok(popped),
        Ok(_) => Err(SessionToolError::PathNotFound),
        Err(err)
            if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) =>
        {
            Err(SessionToolError::PathNotFound)
        }
        Err(err) => Err(SessionToolError::Io(err)),
    }
}

fn resolve_symlink_step(
    link_path: &Path,
    canonical_root: &Path,
    allowed_root: &Path,
    hops_left: &mut usize,
) -> Result<PathBuf, SessionToolError> {
    let mut current = link_path.to_path_buf();
    loop {
        if *hops_left == 0 {
            return Err(SessionToolError::PathOutsideAllowedRoot);
        }
        let Ok(meta) = fs::symlink_metadata(&current) else {
            return Ok(current);
        };
        if !meta.file_type().is_symlink() {
            if let Ok(canon) = fs::canonicalize(&current) {
                if !canon.starts_with(canonical_root) {
                    return Err(SessionToolError::PathOutsideAllowedRoot);
                }
                return Ok(canon);
            }
            return Ok(current);
        }
        *hops_left -= 1;
        let Ok(link_target) = fs::read_link(&current) else {
            return Err(SessionToolError::PathOutsideAllowedRoot);
        };
        let next = if link_target.is_absolute() {
            resolve_components_from_root(
                &link_target,
                canonical_root,
                allowed_root,
                hops_left,
            )?
        } else {
            let parent = current.parent().unwrap_or(Path::new("/"));
            let base = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
            resolve_relative_components(
                &base,
                &link_target,
                canonical_root,
                allowed_root,
                hops_left,
            )?
        };
        if !next.starts_with(canonical_root) {
            return Err(SessionToolError::PathOutsideAllowedRoot);
        }
        current = next;
    }
}

fn resolve_relative_components(
    base: &Path,
    rel_path: &Path,
    canonical_root: &Path,
    allowed_root: &Path,
    hops_left: &mut usize,
) -> Result<PathBuf, SessionToolError> {
    let mut cur = base.to_path_buf();
    for comp in rel_path.components() {
        match comp {
            Component::RootDir => cur = PathBuf::from("/"),
            Component::CurDir | Component::Prefix(_) => {}
            Component::ParentDir => {
                cur = pop_dir_within_root(&cur, canonical_root)?;
            }
            Component::Normal(seg) => {
                cur.push(seg);
                if let Ok(meta) = fs::symlink_metadata(&cur)
                    && meta.file_type().is_symlink()
                {
                    cur = resolve_symlink_step(
                        &cur,
                        canonical_root,
                        allowed_root,
                        hops_left,
                    )?;
                }
            }
        }
    }
    if !cur.starts_with(canonical_root) {
        return Err(SessionToolError::PathOutsideAllowedRoot);
    }
    Ok(cur)
}

fn resolve_components_from_root(
    abs_path: &Path,
    canonical_root: &Path,
    allowed_root: &Path,
    hops_left: &mut usize,
) -> Result<PathBuf, SessionToolError> {
    let mut cur = PathBuf::new();
    let mut entered_root = false;
    for comp in abs_path.components() {
        match comp {
            Component::RootDir => {
                cur.push("/");
                if cur.starts_with(canonical_root) {
                    entered_root = true;
                }
            }
            Component::CurDir | Component::Prefix(_) => {}
            Component::ParentDir => {
                if !entered_root {
                    return Err(SessionToolError::PathOutsideAllowedRoot);
                }
                cur = pop_dir_within_root(&cur, canonical_root)?;
            }
            Component::Normal(seg) => {
                cur.push(seg);
                if !entered_root {
                    if cur.starts_with(canonical_root) {
                        entered_root = true;
                    } else if !(canonical_root.starts_with(&cur)
                        || allowed_root.starts_with(&cur))
                    {
                        return Err(SessionToolError::PathOutsideAllowedRoot);
                    }
                }
                if let Ok(meta) = fs::symlink_metadata(&cur)
                    && meta.file_type().is_symlink()
                {
                    if entered_root {
                        cur = resolve_symlink_step(
                            &cur,
                            canonical_root,
                            allowed_root,
                            hops_left,
                        )?;
                    } else if let Ok(canon) = fs::canonicalize(&cur) {
                        cur = canon;
                        if cur.starts_with(canonical_root) {
                            entered_root = true;
                        }
                    }
                }
            }
        }
    }
    if !cur.starts_with(canonical_root) {
        return Err(SessionToolError::PathOutsideAllowedRoot);
    }
    Ok(cur)
}

/// Resolves a parsed [`SourceSpan`] against a validated absolute OSC 7 `cwd` and `allowed_root`.
///
/// Rejects relative or symlinked `cwd`, paths outside `allowed_root`, and symlinks
/// escaping `allowed_root`.
///
/// # Errors
///
/// Returns [`SessionToolError::InvalidSourceSpan`], [`SessionToolError::InvalidAllowedRoot`],
/// [`SessionToolError::InvalidCwd`], [`SessionToolError::PathOutsideAllowedRoot`],
/// [`SessionToolError::PathNotFound`], or [`SessionToolError::Io`].
///
/// # Examples
///
/// ```
/// use std::fs;
/// use ourio_session_tools::{parse_source_span, resolve_source_target};
///
/// let dir = tempfile::tempdir().unwrap();
/// let root = fs::canonicalize(dir.path()).unwrap();
/// let file = root.join("lib.rs");
/// fs::write(&file, "pub fn ok() {}\n").unwrap();
///
/// let span = parse_source_span("lib.rs:1:5").unwrap();
/// let target = resolve_source_target(&span, &root, &root).unwrap();
/// assert_eq!(target.canonical_path, file);
/// ```
pub fn resolve_source_target(
    span: &SourceSpan,
    cwd: &Path,
    allowed_root: &Path,
) -> Result<ResolvedSourceTarget, SessionToolError> {
    validate_raw_path(&span.path)?;

    if span.line == Some(0) || span.column == Some(0) {
        return Err(SessionToolError::InvalidSourceSpan {
            reason: "line and column numbers must be 1-based",
        });
    }

    if !allowed_root.is_absolute() {
        return Err(SessionToolError::InvalidAllowedRoot {
            reason: "allowed_root must be absolute",
        });
    }
    let root_str = allowed_root
        .to_str()
        .ok_or(SessionToolError::InvalidAllowedRoot {
            reason: "allowed_root is not valid UTF-8",
        })?;
    if contains_forbidden_control(root_str) {
        return Err(SessionToolError::InvalidAllowedRoot {
            reason: "allowed_root contains control or bidi characters",
        });
    }
    let canonical_root = fs::canonicalize(allowed_root).map_err(|_| {
        SessionToolError::InvalidAllowedRoot {
            reason: "allowed_root could not be canonicalized",
        }
    })?;
    if !canonical_root.is_dir() {
        return Err(SessionToolError::InvalidAllowedRoot {
            reason: "allowed_root is not a directory",
        });
    }

    if !cwd.is_absolute() {
        return Err(SessionToolError::InvalidCwd {
            reason: "cwd must be absolute",
        });
    }
    let cwd_str = cwd.to_str().ok_or(SessionToolError::InvalidCwd {
        reason: "cwd is not valid UTF-8",
    })?;
    if contains_forbidden_control(cwd_str) {
        return Err(SessionToolError::InvalidCwd {
            reason: "cwd contains control or bidi characters",
        });
    }
    if cwd.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(SessionToolError::InvalidCwd {
            reason: "cwd must not contain parent traversal components",
        });
    }
    let cwd_meta =
        fs::symlink_metadata(cwd).map_err(|_| SessionToolError::InvalidCwd {
            reason: "cwd does not exist or is unreadable",
        })?;
    if cwd_meta.file_type().is_symlink() || !cwd_meta.is_dir() {
        return Err(SessionToolError::InvalidCwd {
            reason: "cwd must be a real directory, not a symlink",
        });
    }
    let canonical_cwd =
        fs::canonicalize(cwd).map_err(|_| SessionToolError::InvalidCwd {
            reason: "cwd could not be canonicalized",
        })?;
    if canonical_cwd != cwd {
        return Err(SessionToolError::InvalidCwd {
            reason: "cwd contains a symlinked ancestor or non-canonical segment",
        });
    }
    if !canonical_cwd.starts_with(&canonical_root) {
        return Err(SessionToolError::InvalidCwd {
            reason: "cwd is outside allowed_root",
        });
    }

    let raw_path = Path::new(&span.path);
    let mut hops_left = MAX_SYMLINK_HOPS;
    let candidate = if raw_path.is_absolute() {
        let _resolved = resolve_components_from_root(
            raw_path,
            &canonical_root,
            allowed_root,
            &mut hops_left,
        )?;
        raw_path.to_path_buf()
    } else {
        let _resolved = resolve_relative_components(
            &canonical_cwd,
            raw_path,
            &canonical_root,
            allowed_root,
            &mut hops_left,
        )?;
        canonical_cwd.join(raw_path)
    };

    match fs::canonicalize(&candidate) {
        Ok(canonical_target) => {
            if !canonical_target.starts_with(&canonical_root) {
                tracing::warn!("source navigation rejected path outside allowed root");
                return Err(SessionToolError::PathOutsideAllowedRoot);
            }
            if !canonical_target.is_file() {
                return Err(SessionToolError::PathNotFound);
            }
            Ok(ResolvedSourceTarget {
                canonical_path: canonical_target,
                line: span.line,
                column: span.column,
            })
        }
        Err(err) => {
            if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) {
                Err(SessionToolError::PathNotFound)
            } else {
                Err(SessionToolError::Io(err))
            }
        }
    }
}
