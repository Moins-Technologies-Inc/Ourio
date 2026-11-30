//! Zellij KDL theme generation (lossless over Zellij's 11-slot [`ZellijThemeRecord`]),
//! atomic `0600` symlink-safe writing, and live session synchronization.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;

use crate::error::ThemeSyncError;
use crate::palette::{OurioThemePalette, Rgb8, validate_theme_name};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Parsed representation of a single theme block inside a Zellij KDL `themes { ... }` document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZellijThemeRecord {
    /// Theme identifier.
    pub name: String,
    /// Foreground RGB color.
    pub fg: Rgb8,
    /// Background RGB color.
    pub bg: Rgb8,
    /// ANSI black (`color0`).
    pub black: Rgb8,
    /// ANSI red (`color1`).
    pub red: Rgb8,
    /// ANSI green (`color2`).
    pub green: Rgb8,
    /// ANSI yellow (`color3`).
    pub yellow: Rgb8,
    /// ANSI blue (`color4`).
    pub blue: Rgb8,
    /// ANSI magenta (`color5`).
    pub magenta: Rgb8,
    /// ANSI cyan (`color6`).
    pub cyan: Rgb8,
    /// ANSI white (`color7`).
    pub white: Rgb8,
    /// Highlight / accent color (`orange` in Zellij KDL).
    pub orange: Rgb8,
}

/// Renders a single [`OurioThemePalette`] into a Zellij KDL `themes { ... }` block.
///
/// The KDL representation is lossless over Zellij's 11-slot [`ZellijThemeRecord`] (`fg`, `bg`,
/// `black`..`white`, and `orange`); Ourio-only fields such as cursor, selection, borders, and
/// bright ANSI colors `color8..color15` are not part of Zellij's theme schema.
///
/// # Examples
///
/// ```
/// use ourio_theme_sync::palette::OurioThemePalette;
/// use ourio_theme_sync::zellij::render_zellij_theme_kdl;
///
/// let kdl = render_zellij_theme_kdl(&OurioThemePalette::moinstech_dark())?;
/// assert!(kdl.contains("moinstech-dark {"));
/// # Ok::<(), ourio_theme_sync::error::ThemeSyncError>(())
/// ```
///
/// # Errors
///
/// Returns [`ThemeSyncError::InvalidThemeName`] if the palette name fails validation.
pub fn render_zellij_theme_kdl(palette: &OurioThemePalette) -> Result<String, ThemeSyncError> {
    render_zellij_themes_kdl(&[palette])
}

/// Renders one or more [`OurioThemePalette`] entries into a deterministic Zellij KDL `themes` file.
///
/// Round-tripping through [`parse_zellij_themes_kdl`] is lossless over Zellij's 11-slot
/// [`ZellijThemeRecord`].
///
/// # Examples
///
/// ```
/// use ourio_theme_sync::palette::OurioThemePalette;
/// use ourio_theme_sync::zellij::render_zellij_themes_kdl;
///
/// let p = OurioThemePalette::moinstech_dark();
/// let kdl = render_zellij_themes_kdl(&[&p])?;
/// assert!(kdl.starts_with("themes {\n"));
/// # Ok::<(), ourio_theme_sync::error::ThemeSyncError>(())
/// ```
///
/// # Errors
///
/// Returns [`ThemeSyncError::InvalidThemeName`] if any palette name fails validation.
pub fn render_zellij_themes_kdl(palettes: &[&OurioThemePalette]) -> Result<String, ThemeSyncError> {
    let mut out = String::from("themes {\n");
    for palette in palettes {
        palette.validate()?;
        let [black, red, green, yellow, blue, magenta, cyan, white, ..] = palette.ansi;
        let _ = writeln!(out, "    {} {{", palette.name);
        let _ = writeln!(out, "        fg {}", palette.fg.to_zellij_rgb());
        let _ = writeln!(out, "        bg {}", palette.bg.to_zellij_rgb());
        let _ = writeln!(out, "        black {}", black.to_zellij_rgb());
        let _ = writeln!(out, "        red {}", red.to_zellij_rgb());
        let _ = writeln!(out, "        green {}", green.to_zellij_rgb());
        let _ = writeln!(out, "        yellow {}", yellow.to_zellij_rgb());
        let _ = writeln!(out, "        blue {}", blue.to_zellij_rgb());
        let _ = writeln!(out, "        magenta {}", magenta.to_zellij_rgb());
        let _ = writeln!(out, "        cyan {}", cyan.to_zellij_rgb());
        let _ = writeln!(out, "        white {}", white.to_zellij_rgb());
        let _ = writeln!(out, "        orange {}", palette.accent.to_zellij_rgb());
        out.push_str("    }\n");
    }
    out.push_str("}\n");
    Ok(out)
}

/// Parses a Zellij KDL `themes { ... }` document back into 11-slot [`ZellijThemeRecord`] entries.
///
/// Requires at least one `themes { ... }` block and rejects duplicate color keys within a theme.
///
/// # Examples
///
/// ```
/// use ourio_theme_sync::palette::OurioThemePalette;
/// use ourio_theme_sync::zellij::{parse_zellij_themes_kdl, render_zellij_theme_kdl};
///
/// let kdl = render_zellij_theme_kdl(&OurioThemePalette::moinstech_dark())?;
/// let records = parse_zellij_themes_kdl(&kdl)?;
/// assert_eq!(records.len(), 1);
/// # Ok::<(), ourio_theme_sync::error::ThemeSyncError>(())
/// ```
///
/// # Errors
///
/// Returns [`ThemeSyncError::InvalidTokenFormat`] if the KDL structure, `themes` block,
/// duplicate color keys, or RGB channels are invalid, or [`ThemeSyncError::MissingToken`]
/// if a theme block omits a required color key.
pub fn parse_zellij_themes_kdl(kdl: &str) -> Result<Vec<ZellijThemeRecord>, ThemeSyncError> {
    let mut records = Vec::new();
    let mut seen_themes_block = false;
    let mut in_themes = false;
    let mut current_name: Option<String> = None;
    let mut current_fields = ThemeFieldBuilder::default();

    for (line_idx, raw_line) in kdl.lines().enumerate() {
        let line = raw_line.split("//").next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }

        if !in_themes {
            if line == "themes {" {
                seen_themes_block = true;
                in_themes = true;
                continue;
            }
            return Err(ThemeSyncError::InvalidTokenFormat {
                format: "kdl",
                message: format!(
                    "line {}: expected `themes {{`, found `{line}`",
                    line_idx + 1
                ),
            });
        }

        if line == "}" {
            if let Some(name) = current_name.take() {
                records.push(current_fields.build(name)?);
                current_fields = ThemeFieldBuilder::default();
            } else {
                in_themes = false;
            }
            continue;
        }

        if current_name.is_none() {
            let name = line.strip_suffix('{').map(str::trim).ok_or_else(|| {
                ThemeSyncError::InvalidTokenFormat {
                    format: "kdl",
                    message: format!("line {}: expected `<theme-name> {{`", line_idx + 1),
                }
            })?;
            validate_theme_name(name)?;
            current_name = Some(name.to_owned());
            continue;
        }

        let mut parts = line.split_whitespace();
        let key = parts
            .next()
            .ok_or_else(|| ThemeSyncError::InvalidTokenFormat {
                format: "kdl",
                message: format!("line {}: missing color key", line_idx + 1),
            })?;
        let r = parse_channel(parts.next(), line_idx + 1)?;
        let g = parse_channel(parts.next(), line_idx + 1)?;
        let b = parse_channel(parts.next(), line_idx + 1)?;
        if parts.next().is_some() {
            return Err(ThemeSyncError::InvalidTokenFormat {
                format: "kdl",
                message: format!("line {}: unexpected trailing tokens", line_idx + 1),
            });
        }
        current_fields.set(key, Rgb8::new(r, g, b), line_idx + 1)?;
    }

    if !seen_themes_block {
        return Err(ThemeSyncError::InvalidTokenFormat {
            format: "kdl",
            message: "missing `themes { ... }` block".to_owned(),
        });
    }

    if in_themes || current_name.is_some() {
        return Err(ThemeSyncError::InvalidTokenFormat {
            format: "kdl",
            message: "unclosed brace in Zellij KDL document".to_owned(),
        });
    }

    Ok(records)
}

fn parse_channel(token: Option<&str>, line_no: usize) -> Result<u8, ThemeSyncError> {
    let raw = token.ok_or_else(|| ThemeSyncError::InvalidTokenFormat {
        format: "kdl",
        message: format!("line {line_no}: expected 3 RGB channel integers"),
    })?;
    raw.parse::<u8>()
        .map_err(|_| ThemeSyncError::InvalidTokenFormat {
            format: "kdl",
            message: format!("line {line_no}: invalid u8 RGB channel `{raw}`"),
        })
}

#[derive(Default)]
struct ThemeFieldBuilder {
    fg: Option<Rgb8>,
    bg: Option<Rgb8>,
    black: Option<Rgb8>,
    red: Option<Rgb8>,
    green: Option<Rgb8>,
    yellow: Option<Rgb8>,
    blue: Option<Rgb8>,
    magenta: Option<Rgb8>,
    cyan: Option<Rgb8>,
    white: Option<Rgb8>,
    orange: Option<Rgb8>,
}

impl ThemeFieldBuilder {
    fn set(&mut self, key: &str, rgb: Rgb8, line_no: usize) -> Result<(), ThemeSyncError> {
        let slot = match key {
            "fg" => &mut self.fg,
            "bg" => &mut self.bg,
            "black" => &mut self.black,
            "red" => &mut self.red,
            "green" => &mut self.green,
            "yellow" => &mut self.yellow,
            "blue" => &mut self.blue,
            "magenta" => &mut self.magenta,
            "cyan" => &mut self.cyan,
            "white" => &mut self.white,
            "orange" => &mut self.orange,
            other => {
                return Err(ThemeSyncError::InvalidTokenFormat {
                    format: "kdl",
                    message: format!("line {line_no}: unsupported color key `{other}`"),
                });
            }
        };
        if slot.replace(rgb).is_some() {
            return Err(ThemeSyncError::InvalidTokenFormat {
                format: "kdl",
                message: format!("line {line_no}: duplicate color key `{key}`"),
            });
        }
        Ok(())
    }

    fn build(self, name: String) -> Result<ZellijThemeRecord, ThemeSyncError> {
        let req = |opt: Option<Rgb8>, key: &str| {
            opt.ok_or_else(|| ThemeSyncError::MissingToken {
                token: format!("{name}.{key}"),
            })
        };
        Ok(ZellijThemeRecord {
            fg: req(self.fg, "fg")?,
            bg: req(self.bg, "bg")?,
            black: req(self.black, "black")?,
            red: req(self.red, "red")?,
            green: req(self.green, "green")?,
            yellow: req(self.yellow, "yellow")?,
            blue: req(self.blue, "blue")?,
            magenta: req(self.magenta, "magenta")?,
            cyan: req(self.cyan, "cyan")?,
            white: req(self.white, "white")?,
            orange: req(self.orange, "orange")?,
            name,
        })
    }
}

/// Writes a Zellij theme file atomically with `0600` permissions while rejecting symlink targets.
///
/// Requires an absolute, normalized path (no `.` or `..` components). Every ancestor prefix is
/// checked with `symlink_metadata` before creating missing parent directories with `0700`
/// permissions, creating a private temporary sibling via `O_CREAT | O_EXCL` (`create_new(true)`),
/// syncing its contents to disk, enforcing `0600` mode bits, atomically renaming into place,
/// and calling `sync_all` on the parent directory descriptor.
///
/// # Examples
///
/// ```no_run
/// use std::path::Path;
/// use ourio_theme_sync::zellij::write_theme_file_atomic;
///
/// write_theme_file_atomic(Path::new("/tmp/ourio-example/theme.kdl"), "themes {\n}\n")?;
/// # Ok::<(), ourio_theme_sync::error::ThemeSyncError>(())
/// ```
///
/// # Errors
///
/// Returns [`ThemeSyncError::SymlinkTargetRejected`] if `path` or any ancestor directory is a
/// symlink, or [`ThemeSyncError::Io`] on relative/unnormalized paths or filesystem failure.
pub fn write_theme_file_atomic(path: &Path, content: &str) -> Result<(), ThemeSyncError> {
    if !path.is_absolute() {
        return Err(ThemeSyncError::Io {
            path: path.to_path_buf(),
            source: std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "theme file path must be absolute",
            ),
        });
    }
    if path
        .components()
        .any(|c| matches!(c, Component::CurDir | Component::ParentDir))
    {
        return Err(ThemeSyncError::Io {
            path: path.to_path_buf(),
            source: std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "theme file path must be normalized without `.` or `..`",
            ),
        });
    }
    if path.file_name().is_none() {
        return Err(ThemeSyncError::Io {
            path: path.to_path_buf(),
            source: std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "theme file path must name a file",
            ),
        });
    }

    let parent = path.parent().ok_or_else(|| ThemeSyncError::Io {
        path: path.to_path_buf(),
        source: std::io::Error::new(std::io::ErrorKind::InvalidInput, "path has no parent"),
    })?;

    ensure_no_symlink_ancestors(parent)?;
    if !parent.exists() {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .map_err(|source| ThemeSyncError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
    }
    ensure_no_symlink_ancestors(parent)?;
    ensure_not_symlink(path)?;

    let pid = std::process::id();
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(".ourio-theme-sync-{pid}-{seq}.tmp");
    let tmp_path = parent.join(tmp_name);

    let write_result = (|| -> Result<(), ThemeSyncError> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp_path)
            .map_err(|source| ThemeSyncError::Io {
                path: tmp_path.clone(),
                source,
            })?;

        file.write_all(content.as_bytes())
            .map_err(|source| ThemeSyncError::Io {
                path: tmp_path.clone(),
                source,
            })?;
        file.sync_all().map_err(|source| ThemeSyncError::Io {
            path: tmp_path.clone(),
            source,
        })?;
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|source| ThemeSyncError::Io {
                path: tmp_path.clone(),
                source,
            })?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = ensure_not_symlink(path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(source) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(ThemeSyncError::Io {
            path: path.to_path_buf(),
            source,
        });
    }

    let parent_dir = File::open(parent).map_err(|source| ThemeSyncError::Io {
        path: parent.to_path_buf(),
        source,
    })?;
    parent_dir.sync_all().map_err(|source| ThemeSyncError::Io {
        path: parent.to_path_buf(),
        source,
    })?;

    Ok(())
}

fn ensure_no_symlink_ancestors(dir: &Path) -> Result<(), ThemeSyncError> {
    let mut prefix = PathBuf::new();
    for component in dir.components() {
        prefix.push(component);
        ensure_not_symlink(&prefix)?;
    }
    Ok(())
}

fn ensure_not_symlink(path: &Path) -> Result<(), ThemeSyncError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(ThemeSyncError::SymlinkTargetRejected {
            path: path.to_path_buf(),
        }),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(ThemeSyncError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// Request passed to a [`ZellijSyncDispatcher`] to apply a theme live to running sessions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZellijLiveSyncRequest {
    /// Theme identifier written into the KDL file.
    pub theme_name: String,
    /// Path to the atomically written `.kdl` theme file.
    pub theme_file: PathBuf,
    /// Running Zellij session names to notify without restarting.
    pub target_sessions: Vec<String>,
    /// Generated KDL theme content.
    pub kdl_content: String,
}

/// Result reported by a [`ZellijSyncDispatcher`] after live theme application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZellijSyncReport {
    /// Sessions that received the live theme update.
    pub updated_sessions: Vec<String>,
    /// Number of sessions restarted (always `0` for live theme sync).
    pub restarted_sessions: usize,
}

/// Dispatcher abstraction for applying a written Zellij theme to running sessions without restarts.
pub trait ZellijSyncDispatcher {
    /// Applies the theme described by `request` to running Zellij sessions.
    ///
    /// # Errors
    ///
    /// Returns [`ThemeSyncError::DispatchFailed`] if the live IPC/CLI update fails.
    fn apply_theme(
        &self,
        request: &ZellijLiveSyncRequest,
    ) -> Result<ZellijSyncReport, ThemeSyncError>;
}

#[derive(Serialize)]
struct BridgeThemeArgs<'a> {
    theme: &'a str,
}

#[derive(Serialize)]
struct BridgeThemeCommand<'a> {
    schema: &'static str,
    op: &'static str,
    args: BridgeThemeArgs<'a>,
}

fn validate_session_name(session: &str) -> Result<(), ThemeSyncError> {
    let bytes = session.as_bytes();
    let Some(&first) = bytes.first() else {
        return Err(ThemeSyncError::DispatchFailed {
            session: Some(session.to_owned()),
            message: "session name must not be empty".to_owned(),
        });
    };
    if bytes.len() > 128
        || !(first.is_ascii_alphanumeric() || first == b'_')
        || !bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(ThemeSyncError::DispatchFailed {
            session: Some(session.to_owned()),
            message: "session name contains unsafe or leading-dash characters".to_owned(),
        });
    }
    Ok(())
}

/// Builds the live-update `zellij` bridge pipe argument vector for applying a theme without
/// restarting (`OUR-M2-1` §6.3):
/// `zellij --session=<session> pipe --name ourio-bridge -- <json-theme-event>`.
///
/// # Examples
///
/// ```
/// use ourio_theme_sync::zellij::build_zellij_live_sync_args;
///
/// let args = build_zellij_live_sync_args("work-1", "moinstech-dark")?;
/// assert_eq!(args.first().map(String::as_str), Some("--session=work-1"));
/// # Ok::<(), ourio_theme_sync::error::ThemeSyncError>(())
/// ```
///
/// # Errors
///
/// Returns [`ThemeSyncError::DispatchFailed`] if `session` is empty, starts with `-`, or
/// contains unsafe characters, or [`ThemeSyncError::InvalidThemeName`] if `theme_name` fails
/// validation.
pub fn build_zellij_live_sync_args(
    session: &str,
    theme_name: &str,
) -> Result<Vec<String>, ThemeSyncError> {
    validate_session_name(session)?;
    validate_theme_name(theme_name)?;

    let command = BridgeThemeCommand {
        schema: "ourio.zellij.bridge.v1",
        op: "set_theme",
        args: BridgeThemeArgs { theme: theme_name },
    };
    let payload =
        serde_json::to_string(&command).map_err(|err| ThemeSyncError::DispatchFailed {
            session: Some(session.to_owned()),
            message: err.to_string(),
        })?;

    Ok(vec![
        format!("--session={session}"),
        "pipe".to_owned(),
        "--name".to_owned(),
        "ourio-bridge".to_owned(),
        "--".to_owned(),
        payload,
    ])
}

/// Outcome returned by [`ThemeSyncCoordinator::sync_palette`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncOutcome {
    /// `ui.theme_sync` is disabled; no file was written and no session was notified.
    Disabled,
    /// Palette file and all target sessions already match the current fingerprint.
    Unchanged,
    /// Theme file was written atomically (if needed) and dispatched live to Zellij sessions.
    Applied {
        /// Path of the `.kdl` theme file.
        theme_file: PathBuf,
        /// Live dispatch report.
        report: ZellijSyncReport,
    },
}

/// Coordinates fingerprint-deduplicated Zellij KDL theme writes and per-session live syncs.
#[derive(Debug)]
pub struct ThemeSyncCoordinator<D> {
    theme_dir: PathBuf,
    dispatcher: D,
    enabled: bool,
    written_file_fingerprint: Option<u64>,
    applied_sessions: BTreeMap<String, u64>,
}

impl<D: ZellijSyncDispatcher> ThemeSyncCoordinator<D> {
    /// Creates a new coordinator targeting `theme_dir` with the given `dispatcher`.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::path::PathBuf;
    /// use ourio_theme_sync::error::ThemeSyncError;
    /// use ourio_theme_sync::zellij::{
    ///     ThemeSyncCoordinator, ZellijLiveSyncRequest, ZellijSyncDispatcher, ZellijSyncReport,
    /// };
    ///
    /// struct NoopDispatcher;
    /// impl ZellijSyncDispatcher for NoopDispatcher {
    ///     fn apply_theme(
    ///         &self,
    ///         req: &ZellijLiveSyncRequest,
    ///     ) -> Result<ZellijSyncReport, ThemeSyncError> {
    ///         Ok(ZellijSyncReport {
    ///             updated_sessions: req.target_sessions.clone(),
    ///             restarted_sessions: 0,
    ///         })
    ///     }
    /// }
    ///
    /// let coord = ThemeSyncCoordinator::new(PathBuf::from("/tmp/themes"), NoopDispatcher, false);
    /// let _ = coord.dispatcher();
    /// ```
    #[must_use]
    pub const fn new(theme_dir: PathBuf, dispatcher: D, enabled: bool) -> Self {
        Self {
            theme_dir,
            dispatcher,
            enabled,
            written_file_fingerprint: None,
            applied_sessions: BTreeMap::new(),
        }
    }

    /// Returns a shared reference to the underlying dispatcher.
    #[must_use]
    pub const fn dispatcher(&self) -> &D {
        &self.dispatcher
    }

    /// Enables or disables automatic theme synchronization (`ui.theme_sync`).
    ///
    /// Disabling clears cached file and per-session fingerprints so re-enabling triggers a
    /// fresh sync.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.written_file_fingerprint = None;
            self.applied_sessions.clear();
        }
    }

    /// Synchronizes `palette` to disk and notifies any `sessions` that have not yet received
    /// the current palette fingerprint.
    ///
    /// # Errors
    ///
    /// Returns validation, atomic file-write, or live-dispatch errors.
    pub fn sync_palette(
        &mut self,
        palette: &OurioThemePalette,
        sessions: &[String],
    ) -> Result<SyncOutcome, ThemeSyncError> {
        if !self.enabled {
            return Ok(SyncOutcome::Disabled);
        }

        palette.validate()?;
        let fingerprint = palette.fingerprint();
        let theme_file = self.theme_dir.join(format!("{}.kdl", palette.name));

        if !theme_file.exists() {
            self.written_file_fingerprint = None;
            self.applied_sessions.clear();
        }

        let needs_write = self.written_file_fingerprint != Some(fingerprint);
        let mut seen = BTreeSet::new();
        let pending_sessions: Vec<String> = sessions
            .iter()
            .filter(|s| {
                seen.insert((*s).as_str()) && self.applied_sessions.get(*s) != Some(&fingerprint)
            })
            .cloned()
            .collect();

        if !needs_write && pending_sessions.is_empty() {
            return Ok(SyncOutcome::Unchanged);
        }

        let kdl_content = render_zellij_theme_kdl(palette)?;
        if needs_write {
            write_theme_file_atomic(&theme_file, &kdl_content)?;
            self.written_file_fingerprint = Some(fingerprint);
        }

        let request = ZellijLiveSyncRequest {
            theme_name: palette.name.clone(),
            theme_file: theme_file.clone(),
            target_sessions: pending_sessions,
            kdl_content,
        };
        let report = self.dispatcher.apply_theme(&request)?;
        for session in &report.updated_sessions {
            self.applied_sessions.insert(session.clone(), fingerprint);
        }

        tracing::info!(
            theme = %palette.name,
            sessions = report.updated_sessions.len(),
            restarted = report.restarted_sessions,
            "synchronized Zellij theme live"
        );

        Ok(SyncOutcome::Applied { theme_file, report })
    }
}
