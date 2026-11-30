//! Managed `$XDG_CONFIG_HOME/ourio/` paths and zero-migration default files.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, ErrorKind, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use crate::config::StackError;

/// Default contents for `$XDG_CONFIG_HOME/ourio/stack.toml`.
pub const STACK_DEFAULT_CONFIG: &str = "\
# Ourio default stack configuration.
# Set mode = \"plain\" (or launch with `rio --plain`) to bypass Zellij and Atuin.
[stack]
mode = \"default\"
";

/// Default contents for `$XDG_CONFIG_HOME/ourio/zellij/config.kdl`.
pub const ZELLIJ_DEFAULT_CONFIG: &str = "\
// Ourio-managed Zellij defaults.
// Pre-existing ~/.config/zellij files are never modified.
show_startup_tips false
";

/// Default contents for `$XDG_CONFIG_HOME/ourio/atuin/config.toml` (OD-5 Option A:
/// local-only history, no sync, no update checks, secrets filter on, output and
/// threads disabled).
pub const ATUIN_DEFAULT_CONFIG: &str = "\
# Ourio-managed local-only Atuin defaults (OD-5 Option A).
# Pre-existing ~/.config/atuin files are never modified.
auto_sync = false
update_check = false
secrets_filter = true

[output]
enabled = false

[threads]
enabled = false
";

/// Default Fish vendor hook for Atuin (`Ctrl-R` bound, Fish Up-arrow preserved).
pub const FISH_ATUIN_HOOK: &str = "\
# Ourio-managed Atuin hook for Fish (OD-5 Option A).
# Loaded via XDG_DATA_DIRS without modifying ~/.config/fish/config.fish.
if test \"$OURIO_STACK_MODE\" = \"default\"; and status is-interactive; and command -q atuin
    atuin init fish --disable-up-arrow | source
end
";

/// Paths strictly under `$XDG_CONFIG_HOME/ourio/` managed by Ourio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedPaths {
    /// Root `$XDG_CONFIG_HOME/ourio` directory.
    pub root: PathBuf,
    /// Path to `$XDG_CONFIG_HOME/ourio/stack.toml`.
    pub stack_config: PathBuf,
    /// Directory `$XDG_CONFIG_HOME/ourio/zellij`.
    pub zellij_dir: PathBuf,
    /// Path to `$XDG_CONFIG_HOME/ourio/zellij/config.kdl`.
    pub zellij_config: PathBuf,
    /// Directory `$XDG_CONFIG_HOME/ourio/atuin`.
    pub atuin_dir: PathBuf,
    /// Path to `$XDG_CONFIG_HOME/ourio/atuin/config.toml`.
    pub atuin_config: PathBuf,
    /// Root `$XDG_CONFIG_HOME/ourio/shell` directory (prepended to `XDG_DATA_DIRS`).
    pub shell_data_dir: PathBuf,
    /// Path to `$XDG_CONFIG_HOME/ourio/shell/fish/vendor_conf.d/ourio-atuin.fish`.
    pub fish_atuin_hook: PathBuf,
}

impl ManagedPaths {
    /// Builds all managed paths rooted under `ourio_root`.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::path::PathBuf;
    /// use ourio_stack::ManagedPaths;
    ///
    /// let paths = ManagedPaths::from_root(PathBuf::from("/tmp/xdg/ourio"));
    /// assert_eq!(paths.stack_config, PathBuf::from("/tmp/xdg/ourio/stack.toml"));
    /// ```
    #[must_use]
    pub fn from_root(ourio_root: PathBuf) -> Self {
        let stack_config = ourio_root.join("stack.toml");
        let zellij_dir = ourio_root.join("zellij");
        let zellij_config = zellij_dir.join("config.kdl");
        let atuin_dir = ourio_root.join("atuin");
        let atuin_config = atuin_dir.join("config.toml");
        let shell_data_dir = ourio_root.join("shell");
        let fish_atuin_hook = shell_data_dir
            .join("fish")
            .join("vendor_conf.d")
            .join("ourio-atuin.fish");

        Self {
            root: ourio_root,
            stack_config,
            zellij_dir,
            zellij_config,
            atuin_dir,
            atuin_config,
            shell_data_dir,
            fish_atuin_hook,
        }
    }
}

/// Resolves the `$XDG_CONFIG_HOME/ourio` directory without mutating the filesystem.
///
/// Falls back to `$HOME/.config/ourio` when `xdg_config_home` is absent or empty,
/// and to `.config/ourio` if neither is set.
///
/// # Examples
///
/// ```
/// use std::path::{Path, PathBuf};
/// use ourio_stack::resolve_ourio_config_dir;
///
/// let dir = resolve_ourio_config_dir(Some(Path::new("/tmp/xdg")), None);
/// assert_eq!(dir, PathBuf::from("/tmp/xdg/ourio"));
/// ```
#[must_use]
pub fn resolve_ourio_config_dir(
    xdg_config_home: Option<&Path>,
    home: Option<&Path>,
) -> PathBuf {
    if let Some(xdg) = xdg_config_home
        && !xdg.as_os_str().is_empty()
    {
        return xdg.join("ourio");
    }

    if let Some(home_dir) = home
        && !home_dir.as_os_str().is_empty()
    {
        return home_dir.join(".config").join("ourio");
    }

    PathBuf::from(".config").join("ourio")
}

/// Materializes Ourio-managed directories (`0700`) and default config files
/// (`0600`) strictly under `$XDG_CONFIG_HOME/ourio/` without overwriting
/// existing files or touching any user config outside `paths.root`.
///
/// Symlinks on `paths.root`, any managed subdirectory component, or any
/// managed file (existing or dangling) are rejected.
///
/// # Errors
///
/// Returns [`StackError::Materialize`] if directory or file creation fails or
/// a managed path component is a symlink.
pub fn materialize_defaults(paths: &ManagedPaths) -> Result<(), StackError> {
    if let Some(parent) = paths.root.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|source| StackError::Materialize {
            path: parent.to_path_buf(),
            source,
        })?;
    }

    let fish_dir = paths.shell_data_dir.join("fish");
    let fish_vendor_dir = fish_dir.join("vendor_conf.d");

    for dir in [
        paths.root.as_path(),
        paths.zellij_dir.as_path(),
        paths.atuin_dir.as_path(),
        paths.shell_data_dir.as_path(),
        fish_dir.as_path(),
        fish_vendor_dir.as_path(),
    ] {
        ensure_managed_dir_tree(&paths.root, dir)?;
    }

    write_private_file_if_missing(&paths.stack_config, STACK_DEFAULT_CONFIG)?;
    write_private_file_if_missing(&paths.zellij_config, ZELLIJ_DEFAULT_CONFIG)?;
    write_private_file_if_missing(&paths.atuin_config, ATUIN_DEFAULT_CONFIG)?;
    write_private_file_if_missing(&paths.fish_atuin_hook, FISH_ATUIN_HOOK)?;

    Ok(())
}

fn ensure_managed_dir_tree(root: &Path, target: &Path) -> Result<(), StackError> {
    ensure_single_private_dir(root)?;

    if target == root {
        return Ok(());
    }

    let Ok(rel) = target.strip_prefix(root) else {
        return ensure_single_private_dir(target);
    };

    let mut current = root.to_path_buf();
    for component in rel.components() {
        match component {
            Component::Normal(part) => {
                current.push(part);
                ensure_single_private_dir(&current)?;
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(StackError::Materialize {
                    path: target.to_path_buf(),
                    source: io::Error::new(
                        ErrorKind::InvalidInput,
                        "managed directory path escapes root",
                    ),
                });
            }
        }
    }

    Ok(())
}

fn ensure_single_private_dir(dir: &Path) -> Result<(), StackError> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(StackError::Materialize {
                    path: dir.to_path_buf(),
                    source: io::Error::new(
                        ErrorKind::InvalidInput,
                        "refusing symlink for managed directory",
                    ),
                });
            }
            if !meta.is_dir() {
                return Err(StackError::Materialize {
                    path: dir.to_path_buf(),
                    source: io::Error::new(
                        ErrorKind::AlreadyExists,
                        "managed directory path is not a directory",
                    ),
                });
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {
            let mut builder = DirBuilder::new();
            #[cfg(unix)]
            builder.mode(0o700);
            match builder.create(dir) {
                Ok(()) => {}
                Err(create_err) if create_err.kind() == ErrorKind::AlreadyExists => {}
                Err(source) => {
                    return Err(StackError::Materialize {
                        path: dir.to_path_buf(),
                        source,
                    });
                }
            }
        }
        Err(source) => {
            return Err(StackError::Materialize {
                path: dir.to_path_buf(),
                source,
            });
        }
    }

    #[cfg(unix)]
    {
        let dir_file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
            .open(dir)
            .map_err(|source| StackError::Materialize {
                path: dir.to_path_buf(),
                source,
            })?;
        dir_file
            .set_permissions(fs::Permissions::from_mode(0o700))
            .map_err(|source| StackError::Materialize {
                path: dir.to_path_buf(),
                source,
            })?;
    }

    Ok(())
}

fn verify_existing_regular_file(path: &Path) -> Result<(), StackError> {
    let meta = fs::symlink_metadata(path).map_err(|source| StackError::Materialize {
        path: path.to_path_buf(),
        source,
    })?;
    if meta.file_type().is_symlink() {
        return Err(StackError::Materialize {
            path: path.to_path_buf(),
            source: io::Error::new(
                ErrorKind::InvalidInput,
                "refusing symlink for managed file",
            ),
        });
    }
    if !meta.is_file() {
        return Err(StackError::Materialize {
            path: path.to_path_buf(),
            source: io::Error::new(
                ErrorKind::InvalidInput,
                "managed file path is not a regular file",
            ),
        });
    }

    #[cfg(unix)]
    {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
            .map_err(|source| StackError::Materialize {
                path: path.to_path_buf(),
                source,
            })?;
        let fd_meta = file.metadata().map_err(|source| StackError::Materialize {
            path: path.to_path_buf(),
            source,
        })?;
        if !fd_meta.is_file() {
            return Err(StackError::Materialize {
                path: path.to_path_buf(),
                source: io::Error::new(
                    ErrorKind::InvalidInput,
                    "managed file path is not a regular file",
                ),
            });
        }
    }

    Ok(())
}

fn write_private_file_if_missing(path: &Path, content: &str) -> Result<(), StackError> {
    match fs::symlink_metadata(path) {
        Ok(_) => return verify_existing_regular_file(path),
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(source) => {
            return Err(StackError::Materialize {
                path: path.to_path_buf(),
                source,
            });
        }
    }

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);

    match opts.open(path) {
        Ok(mut file) => {
            file.write_all(content.as_bytes()).map_err(|source| {
                StackError::Materialize {
                    path: path.to_path_buf(),
                    source,
                }
            })?;
            #[cfg(unix)]
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(|source| StackError::Materialize {
                    path: path.to_path_buf(),
                    source,
                })?;
            file.sync_all().map_err(|source| StackError::Materialize {
                path: path.to_path_buf(),
                source,
            })?;
            Ok(())
        }
        Err(err) if err.kind() == ErrorKind::AlreadyExists => {
            verify_existing_regular_file(path)
        }
        Err(source) => Err(StackError::Materialize {
            path: path.to_path_buf(),
            source,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_dir_falls_back_to_home_when_xdg_empty() {
        let dir = resolve_ourio_config_dir(
            Some(Path::new("")),
            Some(Path::new("/srv/users/example")),
        );
        assert_eq!(dir, PathBuf::from("/srv/users/example/.config/ourio"));
    }
}
