//! Atomic TOML persistence with user-private permissions (`0700`/`0600`) and safe recovery.

use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

use crate::error::{ConfigDiagnostic, LoadOutcome, WorkspaceError};
use crate::model::{Workspace, WorkspaceAppearance, WorkspaceId, WorkspaceLayout};
use crate::registry::WorkspaceRegistry;
use crate::validation::line_and_column;

const SCHEMA_VERSION: u32 = 1;
const CONFIG_SUBDIR: &str = "ourio";
const CONFIG_FILENAME: &str = "workspaces.toml";
const MAX_TEMP_ATTEMPTS: usize = 16;

#[cfg(target_os = "linux")]
const O_NOFOLLOW: i32 = 0o400_000;

#[cfg(target_os = "linux")]
const ELOOP_ERRNO: i32 = 40;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Serialize)]
struct PersistedConfigRef<'a> {
    version: u32,
    workspaces: &'a [Workspace],
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPersistedConfig {
    version: u32,
    #[serde(default)]
    workspaces: Vec<RawWorkspace>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWorkspace {
    id: String,
    name: String,
    #[serde(default)]
    appearance: WorkspaceAppearance,
    #[serde(default)]
    layout: WorkspaceLayout,
}

impl RawWorkspace {
    fn into_validated(self) -> Result<Workspace, WorkspaceError> {
        let id = WorkspaceId::new(self.id)?;
        Workspace::new(id, self.name)?
            .with_appearance(self.appearance)?
            .with_layout(self.layout)
    }
}

fn valid_env_dir(value: &OsStr) -> Option<PathBuf> {
    if value.is_empty() {
        return None;
    }
    let path = Path::new(value);
    if !path.is_absolute() {
        return None;
    }
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return None;
    }
    Some(path.to_path_buf())
}

/// Resolves the workspace config path from explicit `XDG_CONFIG_HOME` and `HOME` values.
///
/// Prefers `$XDG_CONFIG_HOME/ourio/workspaces.toml` when `XDG_CONFIG_HOME` is a valid
/// absolute path without `..` components, otherwise falls back to
/// `$HOME/.config/ourio/workspaces.toml` when `HOME` is a valid absolute path without
/// `..` components.
///
/// # Errors
///
/// Returns [`WorkspaceError::MissingConfigDir`] when neither value is a valid absolute
/// directory path without parent-traversal components.
///
/// # Examples
///
/// ```
/// use std::ffi::OsStr;
/// use std::path::PathBuf;
/// use ourio_workspace::resolve_config_path;
///
/// let path = resolve_config_path(Some(OsStr::new("/xdg")), None)?;
/// assert_eq!(path, PathBuf::from("/xdg/ourio/workspaces.toml"));
/// # Ok::<(), ourio_workspace::WorkspaceError>(())
/// ```
pub fn resolve_config_path(
    xdg_config_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Result<PathBuf, WorkspaceError> {
    if let Some(xdg) = xdg_config_home.and_then(valid_env_dir) {
        return Ok(xdg.join(CONFIG_SUBDIR).join(CONFIG_FILENAME));
    }
    if let Some(home_dir) = home.and_then(valid_env_dir) {
        return Ok(home_dir
            .join(".config")
            .join(CONFIG_SUBDIR)
            .join(CONFIG_FILENAME));
    }
    Err(WorkspaceError::MissingConfigDir)
}

/// Resolves the default `$XDG_CONFIG_HOME/ourio/workspaces.toml` path from the environment.
///
/// # Errors
///
/// Returns [`WorkspaceError::MissingConfigDir`] when neither `XDG_CONFIG_HOME`
/// nor `HOME` is set to a valid absolute directory path.
///
/// # Examples
///
/// ```
/// use ourio_workspace::default_config_path;
///
/// // Succeeds in standard Linux sessions where HOME or XDG_CONFIG_HOME is set.
/// let _ = default_config_path();
/// ```
pub fn default_config_path() -> Result<PathBuf, WorkspaceError> {
    let xdg = std::env::var_os("XDG_CONFIG_HOME");
    let home = std::env::var_os("HOME");
    resolve_config_path(xdg.as_deref(), home.as_deref())
}

/// Atomic TOML persistence store for [`WorkspaceRegistry`].
///
/// Writes use a sibling temporary file created with `0600` permissions, fd-level
/// permission enforcement, `fsync`, atomic rename into place, and parent-directory
/// `fsync`. Relative paths, parent-traversal (`..`) components, and symbolic links
/// anywhere in the ancestor chain or target file are always refused.
///
/// # Examples
///
/// ```
/// use std::path::PathBuf;
/// use ourio_workspace::WorkspaceStore;
///
/// let store = WorkspaceStore::new(PathBuf::from("/tmp/ourio-example/workspaces.toml"));
/// assert!(store.path().ends_with("workspaces.toml"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceStore {
    path: PathBuf,
}

impl WorkspaceStore {
    /// Creates a store targeting an explicit TOML file path.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::path::PathBuf;
    /// use ourio_workspace::WorkspaceStore;
    ///
    /// let store = WorkspaceStore::new(PathBuf::from("/tmp/workspaces.toml"));
    /// assert_eq!(store.path(), PathBuf::from("/tmp/workspaces.toml").as_path());
    /// ```
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// Creates a store targeting the default `$XDG_CONFIG_HOME/ourio/workspaces.toml` path.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::MissingConfigDir`] if neither `XDG_CONFIG_HOME`
    /// nor `HOME` is set to a valid absolute directory path.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::WorkspaceStore;
    ///
    /// let _ = WorkspaceStore::from_default_path();
    /// ```
    pub fn from_default_path() -> Result<Self, WorkspaceError> {
        default_config_path().map(Self::new)
    }

    /// Returns the configured TOML file path.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::path::PathBuf;
    /// use ourio_workspace::WorkspaceStore;
    ///
    /// let store = WorkspaceStore::new(PathBuf::from("/tmp/workspaces.toml"));
    /// assert_eq!(store.path().file_name().and_then(|n| n.to_str()), Some("workspaces.toml"));
    /// ```
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Persists the registry atomically with `0700` directory and `0600` file permissions.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::InvalidPath`] if the store path is relative or contains
    /// `..`, [`WorkspaceError::SymlinkRefused`] if any ancestor or the target file is a
    /// symbolic link, [`WorkspaceError::SerializeConfig`] on serialization failure, or
    /// [`WorkspaceError::Io`] on filesystem failure.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{Workspace, WorkspaceId, WorkspaceRegistry, WorkspaceStore};
    ///
    /// let dir = tempfile::tempdir()?;
    /// let store = WorkspaceStore::new(dir.path().join("ourio/workspaces.toml"));
    /// let mut reg = WorkspaceRegistry::new();
    /// reg.create(Workspace::new(WorkspaceId::new("work")?, "Work")?)?;
    /// store.save(&reg)?;
    /// assert_eq!(store.load_strict()?, reg);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn save(&self, registry: &WorkspaceRegistry) -> Result<(), WorkspaceError> {
        validate_store_path(&self.path)?;

        let validated = WorkspaceRegistry::from_workspaces(registry.list().to_vec())?;
        let payload = PersistedConfigRef {
            version: SCHEMA_VERSION,
            workspaces: validated.list(),
        };
        let serialized = toml::to_string_pretty(&payload).map_err(|err| {
            WorkspaceError::SerializeConfig {
                message: err.to_string(),
            }
        })?;

        let parent = self
            .path
            .parent()
            .ok_or_else(|| WorkspaceError::InvalidPath {
                field: "config_path",
                path: self.path.clone(),
                reason: "config path must have a parent directory",
            })?;

        refuse_symlink_ancestors(&self.path)?;
        ensure_private_dir(parent)?;
        refuse_symlink_ancestors(&self.path)?;

        let (temp_path, mut temp_file) = create_private_temp_file(parent)?;
        let write_result = (|| -> Result<(), WorkspaceError> {
            temp_file
                .write_all(serialized.as_bytes())
                .map_err(|source| WorkspaceError::Io {
                    operation: "write temp config",
                    path: temp_path.clone(),
                    source,
                })?;
            enforce_file_mode(&temp_file, &temp_path)?;
            temp_file.sync_all().map_err(|source| WorkspaceError::Io {
                operation: "fsync temp config",
                path: temp_path.clone(),
                source,
            })?;
            Ok(())
        })();

        drop(temp_file);

        if let Err(err) = write_result {
            let _ = fs::remove_file(&temp_path);
            return Err(err);
        }

        if let Err(source) = fs::rename(&temp_path, &self.path) {
            let _ = fs::remove_file(&temp_path);
            return Err(WorkspaceError::Io {
                operation: "atomic rename config",
                path: self.path.clone(),
                source,
            });
        }

        sync_parent_dir(parent)?;
        debug!(
            path = %self.path.display(),
            workspace_count = validated.len(),
            "saved workspace config atomically"
        );
        Ok(())
    }

    /// Loads and validates the registry strictly, returning an error on any problem.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::InvalidPath`], [`WorkspaceError::SymlinkRefused`],
    /// [`WorkspaceError::Io`], [`WorkspaceError::ParseConfig`], or a
    /// validation/uniqueness error.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{WorkspaceRegistry, WorkspaceStore};
    ///
    /// let dir = tempfile::tempdir()?;
    /// let store = WorkspaceStore::new(dir.path().join("ourio/workspaces.toml"));
    /// store.save(&WorkspaceRegistry::new())?;
    /// assert!(store.load_strict()?.is_empty());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn load_strict(&self) -> Result<WorkspaceRegistry, WorkspaceError> {
        validate_store_path(&self.path)?;
        refuse_symlink_ancestors(&self.path)?;

        let raw = read_regular_config_file(&self.path)?;

        let parsed: RawPersistedConfig = toml::from_str(&raw).map_err(|err| {
            let (line, column) = err
                .span()
                .map(|span| line_and_column(&raw, span.start))
                .map_or((None, None), |(l, c)| (Some(l), Some(c)));
            WorkspaceError::ParseConfig {
                path: self.path.clone(),
                message: err.message().to_owned(),
                line,
                column,
            }
        })?;

        if parsed.version != SCHEMA_VERSION {
            return Err(WorkspaceError::ParseConfig {
                path: self.path.clone(),
                message: format!(
                    "unsupported workspace config schema version {} (expected {SCHEMA_VERSION})",
                    parsed.version
                ),
                line: None,
                column: None,
            });
        }

        let mut workspaces = Vec::with_capacity(parsed.workspaces.len());
        for raw_ws in parsed.workspaces {
            workspaces.push(raw_ws.into_validated()?);
        }

        WorkspaceRegistry::from_workspaces(workspaces)
    }

    /// Loads the registry or recovers safely to an empty registry with diagnostics.
    ///
    /// Never panics and never overwrites a broken or malformed config file on disk.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{LoadOutcome, WorkspaceStore};
    ///
    /// let dir = tempfile::tempdir()?;
    /// let store = WorkspaceStore::new(dir.path().join("ourio/workspaces.toml"));
    /// assert!(matches!(store.load_or_recover(), LoadOutcome::InitializedEmpty(_)));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn load_or_recover(&self) -> LoadOutcome {
        if let Err(err) = validate_store_path(&self.path) {
            return self.recovered_empty(&err);
        }
        if let Err(err) = refuse_symlink_ancestors(&self.path) {
            return self.recovered_empty(&err);
        }

        match fs::symlink_metadata(&self.path) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                LoadOutcome::InitializedEmpty(WorkspaceRegistry::new())
            }
            Ok(_) | Err(_) => match self.load_strict() {
                Ok(registry) => LoadOutcome::Loaded(registry),
                Err(err) => self.recovered_empty(&err),
            },
        }
    }

    fn recovered_empty(&self, err: &WorkspaceError) -> LoadOutcome {
        let diagnostic = ConfigDiagnostic::from_error(self.path.clone(), err);
        warn!(
            path = %diagnostic.path.display(),
            summary = %diagnostic.summary,
            detail = %diagnostic.detail,
            line = ?diagnostic.line,
            column = ?diagnostic.column,
            preserved_original = diagnostic.preserved_original,
            "recovered empty workspace registry without modifying broken config"
        );
        LoadOutcome::RecoveredEmpty {
            registry: WorkspaceRegistry::new(),
            diagnostic,
        }
    }
}

fn validate_store_path(path: &Path) -> Result<(), WorkspaceError> {
    if path.as_os_str().is_empty() {
        return Err(WorkspaceError::InvalidPath {
            field: "config_path",
            path: path.to_path_buf(),
            reason: "config path must not be empty",
        });
    }
    if !path.is_absolute() {
        return Err(WorkspaceError::InvalidPath {
            field: "config_path",
            path: path.to_path_buf(),
            reason: "config path must be absolute",
        });
    }
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(WorkspaceError::InvalidPath {
            field: "config_path",
            path: path.to_path_buf(),
            reason: "config path must not contain '..' components",
        });
    }
    Ok(())
}

fn refuse_symlink_ancestors(path: &Path) -> Result<(), WorkspaceError> {
    let mut ancestors: Vec<&Path> = path
        .ancestors()
        .filter(|ancestor| !ancestor.as_os_str().is_empty())
        .collect();
    ancestors.reverse();

    for ancestor in ancestors {
        match fs::symlink_metadata(ancestor) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(WorkspaceError::SymlinkRefused {
                    path: ancestor.to_path_buf(),
                });
            }
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(WorkspaceError::Io {
                    operation: "stat path",
                    path: ancestor.to_path_buf(),
                    source,
                });
            }
        }
    }
    Ok(())
}

fn read_regular_config_file(path: &Path) -> Result<String, WorkspaceError> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(O_NOFOLLOW);
    }

    let mut file = opts.open(path).map_err(|source| {
        if is_symlink_loop_error(&source) {
            WorkspaceError::SymlinkRefused {
                path: path.to_path_buf(),
            }
        } else {
            WorkspaceError::Io {
                operation: "open config",
                path: path.to_path_buf(),
                source,
            }
        }
    })?;

    let meta = file.metadata().map_err(|source| WorkspaceError::Io {
        operation: "stat opened config",
        path: path.to_path_buf(),
        source,
    })?;
    if !meta.file_type().is_file() {
        return Err(WorkspaceError::InvalidPath {
            field: "config_path",
            path: path.to_path_buf(),
            reason: "config path must be a regular file",
        });
    }

    let mut raw = String::new();
    file.read_to_string(&mut raw)
        .map_err(|source| WorkspaceError::Io {
            operation: "read config",
            path: path.to_path_buf(),
            source,
        })?;
    Ok(raw)
}

#[cfg(target_os = "linux")]
fn is_symlink_loop_error(err: &io::Error) -> bool {
    err.raw_os_error() == Some(ELOOP_ERRNO)
}

#[cfg(not(target_os = "linux"))]
fn is_symlink_loop_error(_err: &io::Error) -> bool {
    false
}

fn ensure_private_dir(dir: &Path) -> Result<(), WorkspaceError> {
    refuse_symlink_ancestors(dir)?;

    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir).map_err(|source| WorkspaceError::Io {
        operation: "create config directory",
        path: dir.to_path_buf(),
        source,
    })?;

    refuse_symlink_ancestors(dir)?;
    enforce_dir_mode(dir)?;
    Ok(())
}

#[cfg(unix)]
fn enforce_dir_mode(dir: &Path) -> Result<(), WorkspaceError> {
    use std::os::unix::fs::PermissionsExt;

    let perms = fs::Permissions::from_mode(0o700);
    fs::set_permissions(dir, perms).map_err(|source| WorkspaceError::Io {
        operation: "set 0700 directory permissions",
        path: dir.to_path_buf(),
        source,
    })
}

#[cfg(not(unix))]
fn enforce_dir_mode(_dir: &Path) -> Result<(), WorkspaceError> {
    Ok(())
}

#[cfg(unix)]
fn enforce_file_mode(file: &File, path: &Path) -> Result<(), WorkspaceError> {
    use std::os::unix::fs::PermissionsExt;

    let perms = fs::Permissions::from_mode(0o600);
    file.set_permissions(perms)
        .map_err(|source| WorkspaceError::Io {
            operation: "set 0600 file permissions",
            path: path.to_path_buf(),
            source,
        })
}

#[cfg(not(unix))]
fn enforce_file_mode(_file: &File, _path: &Path) -> Result<(), WorkspaceError> {
    Ok(())
}

fn create_private_temp_file(dir: &Path) -> Result<(PathBuf, File), WorkspaceError> {
    let pid = std::process::id();
    for _ in 0..MAX_TEMP_ATTEMPTS {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = dir.join(format!(".workspaces.toml.tmp.{pid}.{seq}"));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&candidate) {
            Ok(file) => return Ok((candidate, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(source) => {
                return Err(WorkspaceError::Io {
                    operation: "create temp config file",
                    path: candidate,
                    source,
                });
            }
        }
    }

    Err(WorkspaceError::Io {
        operation: "allocate unique temp config file",
        path: dir.to_path_buf(),
        source: io::Error::new(
            io::ErrorKind::AlreadyExists,
            "exhausted temp file candidates",
        ),
    })
}

fn sync_parent_dir(dir: &Path) -> Result<(), WorkspaceError> {
    let handle = File::open(dir).map_err(|source| WorkspaceError::Io {
        operation: "open parent directory for fsync",
        path: dir.to_path_buf(),
        source,
    })?;
    handle.sync_all().map_err(|source| WorkspaceError::Io {
        operation: "fsync parent directory",
        path: dir.to_path_buf(),
        source,
    })?;
    Ok(())
}
