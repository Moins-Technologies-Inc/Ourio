//! Read-only breadcrumb resolution by terminal device across the Hermes home
//! root and its profiles (`OUR-041`).
//!
//! Hermes keys a breadcrumb by the terminal device first
//! (`tty-dev-pts-<N>`), and a profile keeps its breadcrumbs under its own
//! home, so one terminal can have a breadcrumb in several places:
//!
//! ```text
//! <root>/terminal-sessions/tty-dev-pts-<N>                    profile "default"
//! <root>/profiles/<name>/terminal-sessions/tty-dev-pts-<N>    profile <name>
//! ```

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::baseline::{BreadcrumbIdentity, BreadcrumbSnapshot};
use crate::breadcrumb::{
    MAX_BREADCRUMB_BYTES, dir_identity, normalize_and_validate_hermes_home,
    open_dir_nofollow, verify_ancestor_chain, verify_dir_identity,
};
use crate::command::SessionId;
use crate::error::HermesRecoveryError;
use crate::tty_key::{ProfileName, tty_breadcrumb_key, validate_resume_directory};

/// Largest number of named profiles that are searched; further ones (in name
/// order) are ignored so one tick stays bounded.
pub const MAX_PROFILES: usize = 256;

const TERMINAL_SESSIONS_DIR: &str = "terminal-sessions";
const PROFILES_DIR: &str = "profiles";

/// A validated breadcrumb found for a terminal device.
///
/// # Examples
///
/// ```
/// use std::path::Path;
/// use ourio_hermes::{ProfileName, TtyBreadcrumb, TtyBreadcrumbResolver};
///
/// let resolver =
///     TtyBreadcrumbResolver::new(Path::new("/srv/test/no-such-hermes-home"), "/dev/pts/3")
///         .expect("valid home and device");
/// let found: Option<TtyBreadcrumb> = resolver
///     .read(&ProfileName::default_profile())
///     .expect("a missing home is not an error");
/// assert!(found.is_none());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TtyBreadcrumb {
    /// Validated Hermes session identifier.
    pub session_id: SessionId,
    /// Directory recorded by Hermes, checked with
    /// [`validate_resume_directory`]; `None` when the breadcrumb has none.
    pub cwd: Option<PathBuf>,
    /// Profile whose home holds the breadcrumb.
    pub profile: ProfileName,
    /// Identity of the file the content was read from.
    pub identity: BreadcrumbIdentity,
}

#[derive(Debug, Deserialize)]
struct RawTtyBreadcrumb {
    session_id: String,
    #[serde(default)]
    cwd: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct ProfileCache {
    listed: bool,
    profiles_dir: Option<BreadcrumbIdentity>,
    entries: Vec<(ProfileName, PathBuf)>,
}

/// Read-only resolver for the breadcrumbs of one terminal device.
///
/// Hardening, as for [`BreadcrumbResolver`](crate::BreadcrumbResolver):
/// - the Hermes home must be absolute and free of `.` and `..`;
/// - no symbolic link is followed: every directory from `/` down to
///   `terminal-sessions` is checked, directories are opened with
///   `O_DIRECTORY | O_NOFOLLOW`, the file with `O_NOFOLLOW | O_NONBLOCK`, and
///   the chain is checked again after the open;
/// - only regular files of at most [`MAX_BREADCRUMB_BYTES`] are read;
/// - every open is read-only, and nothing is created or written.
///
/// A configured home that is itself a profile directory
/// (`<root>/profiles/<name>`) resolves to `<root>`. A profile directory that
/// is a symbolic link is skipped. Unlike the pane resolver, no clock is
/// compared: freshness is decided by
/// [`BreadcrumbBaseline`](crate::BreadcrumbBaseline).
///
/// # Examples
///
/// ```
/// use std::path::Path;
/// use ourio_hermes::TtyBreadcrumbResolver;
///
/// let mut resolver = TtyBreadcrumbResolver::new(
///     Path::new("/srv/test/hermes/profiles/work"),
///     "/dev/pts/12",
/// )
/// .expect("valid home and device");
/// assert_eq!(resolver.root(), Path::new("/srv/test/hermes"));
/// assert_eq!(resolver.key(), "tty-dev-pts-12");
/// assert!(resolver.snapshot().expect("missing home is empty").is_empty());
/// ```
#[derive(Debug, Clone)]
pub struct TtyBreadcrumbResolver {
    root: PathBuf,
    key: String,
    max_bytes: u64,
    cache: ProfileCache,
}

impl TtyBreadcrumbResolver {
    /// Creates a resolver for `tty_device` under the configured Hermes home.
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::InvalidHermesHome`] for a home that is
    /// not absolute or holds `.` or `..`, and
    /// [`HermesRecoveryError::InvalidTtyDevice`] for an unusable device name.
    pub fn new(
        configured_home: impl AsRef<Path>,
        tty_device: &str,
    ) -> Result<Self, HermesRecoveryError> {
        let normalized = normalize_and_validate_hermes_home(configured_home.as_ref())?;
        Ok(Self {
            root: root_of(normalized),
            key: tty_breadcrumb_key(tty_device)?,
            max_bytes: MAX_BREADCRUMB_BYTES,
            cache: ProfileCache::default(),
        })
    }

    /// Returns the Hermes home root that is searched.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns the breadcrumb file name of the terminal device.
    #[must_use]
    pub fn key(&self) -> &str {
        &self.key
    }

    /// Lists the profiles that are searched: `default` first, then the named
    /// profiles in name order.
    ///
    /// Entries of `<root>/profiles` that are not directories, are symbolic
    /// links, are called `default`, or break the profile name rule are
    /// skipped, as is the whole directory when it is a symbolic link.
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::Io`] when the directory exists but
    /// cannot be listed.
    pub fn profiles(&self) -> Result<Vec<ProfileName>, HermesRecoveryError> {
        let mut all = vec![ProfileName::default_profile()];
        all.extend(self.list_named_profiles()?);
        Ok(all)
    }

    /// Returns the identity of the breadcrumb in `profile`, or `None` when
    /// there is no regular file with the key name.
    ///
    /// This is one `lstat`; it opens nothing.
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::Io`] on an unexpected file-system error.
    pub fn identity(
        &self,
        profile: &ProfileName,
    ) -> Result<Option<BreadcrumbIdentity>, HermesRecoveryError> {
        lstat_identity(&self.breadcrumb_path(profile), FileKind::Regular)
    }

    /// Records the identity of the breadcrumb in every searched profile.
    ///
    /// The profile list is read again only when `<root>/profiles` itself
    /// changed, so a call costs one `lstat` for that directory and one per
    /// profile.
    ///
    /// # Errors
    ///
    /// Returns [`HermesRecoveryError::Io`] on an unexpected file-system error.
    pub fn snapshot(&mut self) -> Result<BreadcrumbSnapshot, HermesRecoveryError> {
        let profiles_dir =
            lstat_identity(&self.root.join(PROFILES_DIR), FileKind::Directory)?;
        if !self.cache.listed || self.cache.profiles_dir != profiles_dir {
            let entries = self
                .profiles()?
                .into_iter()
                .map(|profile| {
                    let path = self.breadcrumb_path(&profile);
                    (profile, path)
                })
                .collect();
            self.cache = ProfileCache {
                listed: true,
                profiles_dir,
                entries,
            };
        }
        let mut snapshot = BreadcrumbSnapshot::new();
        for (profile, path) in &self.cache.entries {
            if let Some(identity) = lstat_identity(path, FileKind::Regular)? {
                snapshot.insert(profile.clone(), identity);
            }
        }
        Ok(snapshot)
    }

    /// Reads and validates the breadcrumb in `profile`, returning `Ok(None)`
    /// when there is none.
    ///
    /// # Errors
    ///
    /// Returns typed [`HermesRecoveryError`] variants for a symbolic link in
    /// the path, a file that is not regular or too large, malformed JSON, an
    /// invalid session id or directory, and I/O failures.
    pub fn read(
        &self,
        profile: &ProfileName,
    ) -> Result<Option<TtyBreadcrumb>, HermesRecoveryError> {
        let sessions_dir = self.sessions_dir(profile);
        if !verify_ancestor_chain(&sessions_dir)? {
            return Ok(None);
        }
        // Keep every directory from the root down open while the file is read,
        // and remember which directory each descriptor is.
        let mut opened = Vec::new();
        for dir in self.directory_chain(profile) {
            let Some(handle) = open_dir_nofollow(&dir)? else {
                return Ok(None);
            };
            let identity = dir_identity(&handle, &dir)?;
            opened.push((handle, dir, identity));
        }

        let path = sessions_dir.join(&self.key);
        let io_error = |source| HermesRecoveryError::Io {
            path: Some(path.clone()),
            source,
        };
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(HermesRecoveryError::SymlinkRejected { path: path.clone() });
            }
            Ok(meta) if !meta.file_type().is_file() => {
                return Err(HermesRecoveryError::BreadcrumbNotRegularFile {
                    path: path.clone(),
                });
            }
            Ok(_) => {}
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(io_error(source)),
        }
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
            .open(&path)
        {
            Ok(file) => file,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            Err(err) if err.raw_os_error() == Some(libc::ELOOP) => {
                return Err(HermesRecoveryError::SymlinkRejected { path: path.clone() });
            }
            Err(err)
                if matches!(err.raw_os_error(), Some(libc::EISDIR | libc::ENXIO)) =>
            {
                return Err(HermesRecoveryError::BreadcrumbNotRegularFile {
                    path: path.clone(),
                });
            }
            Err(source) => return Err(io_error(source)),
        };

        if !verify_ancestor_chain(&sessions_dir)? {
            return Ok(None);
        }
        for (_, dir, identity) in &opened {
            if !verify_dir_identity(dir, *identity)? {
                return Ok(None);
            }
        }

        let meta = file.metadata().map_err(io_error)?;
        if !meta.is_file() {
            return Err(HermesRecoveryError::BreadcrumbNotRegularFile {
                path: path.clone(),
            });
        }
        if meta.len() > self.max_bytes {
            return Err(HermesRecoveryError::BreadcrumbTooLarge {
                path: path.clone(),
                max_bytes: self.max_bytes,
            });
        }
        let mut buf = Vec::new();
        (&file)
            .take(self.max_bytes.saturating_add(1))
            .read_to_end(&mut buf)
            .map_err(io_error)?;
        if u64::try_from(buf.len()).unwrap_or(u64::MAX) > self.max_bytes {
            return Err(HermesRecoveryError::BreadcrumbTooLarge {
                path: path.clone(),
                max_bytes: self.max_bytes,
            });
        }
        drop(opened);

        let raw: RawTtyBreadcrumb = serde_json::from_slice(&buf).map_err(|e| {
            HermesRecoveryError::BreadcrumbMalformed {
                path: path.clone(),
                reason: e.to_string(),
            }
        })?;
        let session_id = SessionId::new(raw.session_id)?;
        let cwd = match raw.cwd {
            Some(dir) => Some(validate_resume_directory(Path::new(&dir))?),
            None => None,
        };
        Ok(Some(TtyBreadcrumb {
            session_id,
            cwd,
            profile: profile.clone(),
            identity: BreadcrumbIdentity::from_metadata(&meta),
        }))
    }

    fn profile_home(&self, profile: &ProfileName) -> PathBuf {
        if profile.is_default() {
            self.root.clone()
        } else {
            self.root.join(PROFILES_DIR).join(profile.as_str())
        }
    }

    fn sessions_dir(&self, profile: &ProfileName) -> PathBuf {
        self.profile_home(profile).join(TERMINAL_SESSIONS_DIR)
    }

    fn breadcrumb_path(&self, profile: &ProfileName) -> PathBuf {
        self.sessions_dir(profile).join(&self.key)
    }

    /// The directories between the root and the breadcrumb file, outermost first.
    fn directory_chain(&self, profile: &ProfileName) -> Vec<PathBuf> {
        let mut chain = vec![self.root.clone()];
        if !profile.is_default() {
            chain.push(self.root.join(PROFILES_DIR));
            chain.push(self.profile_home(profile));
        }
        chain.push(self.sessions_dir(profile));
        chain
    }

    fn list_named_profiles(&self) -> Result<Vec<ProfileName>, HermesRecoveryError> {
        let dir = self.root.join(PROFILES_DIR);
        if lstat_identity(&dir, FileKind::Directory)?.is_none() {
            return Ok(Vec::new());
        }
        let io_error = |source| HermesRecoveryError::Io {
            path: Some(dir.clone()),
            source,
        };
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) if is_absent(&err) => return Ok(Vec::new()),
            Err(source) => return Err(io_error(source)),
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.map_err(io_error)?;
            // `DirEntry::file_type` does not follow a symbolic link.
            if !entry.file_type().map_err(io_error)?.is_dir() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(ProfileName::new) else {
                continue;
            };
            if let Ok(profile) = name
                && !profile.is_default()
            {
                names.push(profile);
            }
        }
        names.sort();
        names.truncate(MAX_PROFILES);
        Ok(names)
    }
}

/// Maps a configured home that is a profile directory to the root above it.
fn root_of(home: PathBuf) -> PathBuf {
    let is_profile_dir = home
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| ProfileName::new(name).ok())
        .is_some_and(|name| !name.is_default())
        && home
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|parent| parent == PROFILES_DIR);
    if is_profile_dir && let Some(root) = home.parent().and_then(Path::parent) {
        return root.to_path_buf();
    }
    home
}

#[derive(Clone, Copy)]
enum FileKind {
    Regular,
    Directory,
}

/// One `lstat`: the identity of `path` when it is of the wanted kind.
fn lstat_identity(
    path: &Path,
    kind: FileKind,
) -> Result<Option<BreadcrumbIdentity>, HermesRecoveryError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            let wanted = match kind {
                FileKind::Regular => meta.file_type().is_file(),
                FileKind::Directory => meta.file_type().is_dir(),
            };
            Ok(wanted.then(|| BreadcrumbIdentity::from_metadata(&meta)))
        }
        Err(err) if is_absent(&err) => Ok(None),
        Err(source) => Err(HermesRecoveryError::Io {
            path: Some(path.to_path_buf()),
            source,
        }),
    }
}

/// A missing entry, or a path component that is not a directory.
fn is_absent(err: &std::io::Error) -> bool {
    matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}
