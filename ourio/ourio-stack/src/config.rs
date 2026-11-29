//! Configuration types and TOML loading for `ourio-stack`.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Configured stack launch mode under `$XDG_CONFIG_HOME/ourio/stack.toml`.
///
/// # Examples
///
/// ```
/// use ourio_stack::StackMode;
///
/// assert_eq!(StackMode::default(), StackMode::Default);
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StackMode {
    /// Launch the default Ourio + Zellij + Atuin stack.
    #[default]
    Default,
    /// Bypass Zellij, Atuin hooks, plugin bridge, and automation socket.
    Plain,
}

/// The `[stack]` table inside `stack.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackSection {
    /// Launch mode (`"default"` or `"plain"`).
    #[serde(default)]
    pub mode: StackMode,
}

/// Top-level Ourio stack configuration loaded from `$XDG_CONFIG_HOME/ourio/stack.toml`.
///
/// # Examples
///
/// ```
/// use ourio_stack::{StackConfig, StackMode};
///
/// let cfg = StackConfig::with_mode(StackMode::Plain);
/// assert_eq!(cfg.mode(), StackMode::Plain);
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackConfig {
    /// Stack launch settings.
    #[serde(default)]
    pub stack: StackSection,
}

impl StackConfig {
    /// Constructs a [`StackConfig`] with the given [`StackMode`].
    #[must_use]
    pub const fn with_mode(mode: StackMode) -> Self {
        Self {
            stack: StackSection { mode },
        }
    }

    /// Returns the configured [`StackMode`].
    #[must_use]
    pub const fn mode(&self) -> StackMode {
        self.stack.mode
    }
}

/// Typed errors returned by `ourio-stack` configuration and filesystem helpers.
#[derive(Debug, Error)]
pub enum StackError {
    /// Failed to read a configuration file.
    #[error("failed to read stack config at {path}: {source}")]
    ReadConfig {
        /// Path that failed to read.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// Failed to parse TOML configuration.
    #[error("failed to parse stack config: {source}")]
    ParseConfig {
        /// Underlying TOML parse error.
        #[source]
        source: toml::de::Error,
    },
    /// Failed to create or set permissions on a managed directory or file.
    #[error("failed to materialize managed path {path}: {source}")]
    Materialize {
        /// Path that failed to materialize.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
}

/// Parses a `stack.toml` string into a [`StackConfig`].
///
/// # Examples
///
/// ```
/// use ourio_stack::{StackMode, parse_stack_config};
///
/// let cfg = parse_stack_config("[stack]\nmode = \"plain\"\n")?;
/// assert_eq!(cfg.mode(), StackMode::Plain);
/// # Ok::<(), ourio_stack::StackError>(())
/// ```
///
/// # Errors
///
/// Returns [`StackError::ParseConfig`] if `raw` is not valid TOML or contains
/// an invalid `stack.mode` value.
pub fn parse_stack_config(raw: &str) -> Result<StackConfig, StackError> {
    toml::from_str(raw).map_err(|source| StackError::ParseConfig { source })
}

fn check_no_symlink_ancestors(path: &Path) -> Result<(), StackError> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    let mut current = PathBuf::new();
    for component in parent.components() {
        current.push(component);
        if current.as_os_str().is_empty() {
            continue;
        }
        let meta =
            fs::symlink_metadata(&current).map_err(|source| StackError::ReadConfig {
                path: path.to_path_buf(),
                source,
            })?;
        if meta.file_type().is_symlink() {
            return Err(StackError::ReadConfig {
                path: path.to_path_buf(),
                source: std::io::Error::new(
                    ErrorKind::InvalidInput,
                    "refusing symlink ancestor for stack config",
                ),
            });
        }
    }
    Ok(())
}

/// Loads a [`StackConfig`] from `path`.
///
/// Refuses symlinks on `path` or any ancestor directory component, and verifies
/// the opened descriptor is a regular file before reading.
///
/// # Errors
///
/// Returns [`StackError::ReadConfig`] if reading fails or `path` (or an
/// ancestor) is a symlink or non-regular file, or [`StackError::ParseConfig`]
/// if the TOML is malformed.
pub fn load_stack_config(path: &Path) -> Result<StackConfig, StackError> {
    check_no_symlink_ancestors(path)?;

    let link_meta =
        fs::symlink_metadata(path).map_err(|source| StackError::ReadConfig {
            path: path.to_path_buf(),
            source,
        })?;
    if link_meta.file_type().is_symlink() {
        return Err(StackError::ReadConfig {
            path: path.to_path_buf(),
            source: std::io::Error::new(
                ErrorKind::InvalidInput,
                "refusing symlink for stack config",
            ),
        });
    }
    if !link_meta.is_file() {
        return Err(StackError::ReadConfig {
            path: path.to_path_buf(),
            source: std::io::Error::new(
                ErrorKind::InvalidInput,
                "stack config path is not a regular file",
            ),
        });
    }

    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    opts.custom_flags(libc::O_NOFOLLOW);

    let mut file = opts.open(path).map_err(|source| StackError::ReadConfig {
        path: path.to_path_buf(),
        source,
    })?;
    let fd_meta = file.metadata().map_err(|source| StackError::ReadConfig {
        path: path.to_path_buf(),
        source,
    })?;
    if !fd_meta.is_file() {
        return Err(StackError::ReadConfig {
            path: path.to_path_buf(),
            source: std::io::Error::new(
                ErrorKind::InvalidInput,
                "stack config path is not a regular file",
            ),
        });
    }

    let mut raw = String::new();
    file.read_to_string(&mut raw)
        .map_err(|source| StackError::ReadConfig {
            path: path.to_path_buf(),
            source,
        })?;
    parse_stack_config(&raw)
}

/// Loads a [`StackConfig`] from `path`, recovering to [`StackConfig::default`]
/// if the file is missing or malformed.
#[must_use]
pub fn load_stack_config_or_default(path: &Path) -> StackConfig {
    match load_stack_config(path) {
        Ok(config) => config,
        Err(StackError::ReadConfig { source, .. })
            if source.kind() == ErrorKind::NotFound =>
        {
            StackConfig::default()
        }
        Err(StackError::ReadConfig { source, .. }) => {
            tracing::warn!(
                component = "stack-config",
                file = "stack.toml",
                error_kind = ?source.kind(),
                "unreadable Ourio stack config; recovering to default mode"
            );
            StackConfig::default()
        }
        Err(StackError::ParseConfig { .. }) => {
            tracing::warn!(
                component = "stack-config",
                file = "stack.toml",
                error_kind = "parse",
                "invalid Ourio stack config; recovering to default mode"
            );
            StackConfig::default()
        }
        Err(StackError::Materialize { source, .. }) => {
            tracing::warn!(
                component = "stack-config",
                file = "stack.toml",
                error_kind = ?source.kind(),
                "failed to access Ourio stack config; recovering to default mode"
            );
            StackConfig::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_toml_defaults_to_default_mode() -> Result<(), StackError> {
        let cfg = parse_stack_config("")?;
        assert_eq!(cfg.mode(), StackMode::Default);
        Ok(())
    }

    #[test]
    fn unknown_mode_is_rejected() {
        let err = parse_stack_config("[stack]\nmode = \"bogus\"\n");
        assert!(matches!(err, Err(StackError::ParseConfig { .. })));
    }

    #[cfg(unix)]
    #[test]
    fn load_stack_config_rejects_symlink_file() -> Result<(), Box<dyn std::error::Error>>
    {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::TempDir::new()?;
        let target = tmp.path().join("outside.toml");
        std::fs::write(&target, "[stack]\nmode = \"plain\"\n")?;

        let ourio_dir = tmp.path().join("ourio");
        std::fs::create_dir_all(&ourio_dir)?;
        let link = ourio_dir.join("stack.toml");
        symlink(&target, &link)?;

        let err = load_stack_config(&link);
        assert!(
            matches!(err, Err(StackError::ReadConfig { .. })),
            "symlinked stack.toml must be refused, got: {err:?}"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn load_stack_config_rejects_symlink_ancestor()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::TempDir::new()?;
        let real_dir = tmp.path().join("real-ourio");
        std::fs::create_dir_all(&real_dir)?;
        std::fs::write(real_dir.join("stack.toml"), "[stack]\nmode = \"plain\"\n")?;

        let link_dir = tmp.path().join("ourio-link");
        symlink(&real_dir, &link_dir)?;

        let err = load_stack_config(&link_dir.join("stack.toml"));
        assert!(
            matches!(err, Err(StackError::ReadConfig { .. })),
            "stack.toml under symlinked ancestor must be refused, got: {err:?}"
        );
        Ok(())
    }
}
