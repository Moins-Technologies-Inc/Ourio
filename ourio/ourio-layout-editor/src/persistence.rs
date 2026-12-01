//! Preview-first atomic `0600` symlink-safe persistence for Zellij KDL layouts.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use tracing::{debug, warn};

use crate::error::LayoutError;
use crate::kdl::export_kdl;
use crate::model::LayoutDocument;
use crate::validation::validate_document;

const MAX_TEMP_ATTEMPTS: usize = 16;

#[cfg(target_os = "linux")]
const O_NOFOLLOW: i32 = 0o400_000;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Policy controlling whether saving is allowed to replace an existing layout file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverwritePolicy {
    /// Refuse to overwrite an existing file (default safe mode).
    RefuseExisting,
    /// Explicitly confirmed by the user to overwrite an existing file.
    Confirmed,
}

/// Preview artifact produced before any bytes are written to disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavePreview {
    target_path: PathBuf,
    rendered_kdl: String,
    would_overwrite: bool,
}

impl SavePreview {
    /// Returns the destination path that will be written.
    #[must_use]
    pub fn target_path(&self) -> &Path {
        &self.target_path
    }

    /// Returns the validated Zellij KDL content that will be written verbatim.
    #[must_use]
    pub fn rendered_kdl(&self) -> &str {
        &self.rendered_kdl
    }

    /// Returns `true` if a regular file already exists at `target_path`.
    #[must_use]
    pub const fn would_overwrite(&self) -> bool {
        self.would_overwrite
    }
}

/// Result returned after an atomic `0600` save succeeds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveOutcome {
    /// Destination path written.
    pub target_path: PathBuf,
    /// Number of UTF-8 bytes written.
    pub bytes_written: usize,
    /// `true` if an existing file was replaced under [`OverwritePolicy::Confirmed`].
    pub overwrote_existing: bool,
}

/// Validates `doc`, renders its Zellij KDL, and checks `target_path` without modifying disk.
///
/// # Errors
///
/// Returns:
/// - [`LayoutError::ValidationFailed`] if live validation finds any issues.
/// - [`LayoutError::UnsafePath`] if `target_path` is empty, a bare relative filename, a
///   non-regular existing target, or contains `..` parent traversal.
/// - [`LayoutError::SymlinkRefused`] if `target_path` or any existing ancestor is a symlink.
/// - [`LayoutError::Io`] on unexpected filesystem metadata errors.
///
/// # Examples
///
/// ```
/// use ourio_layout_editor::{LayoutDocument, TabNode, preview_save};
///
/// let dir = tempfile::tempdir().expect("tempdir");
/// let target = dir.path().join("workspace.kdl");
/// let mut doc = LayoutDocument::new();
/// doc.tabs.push(TabNode::new("main"));
///
/// let preview = preview_save(&doc, &target)?;
/// assert!(!preview.would_overwrite());
/// assert_eq!(preview.target_path(), target.as_path());
/// assert!(preview.rendered_kdl().contains("tab name=\"main\""));
/// # Ok::<(), ourio_layout_editor::LayoutError>(())
/// ```
pub fn preview_save(doc: &LayoutDocument, target_path: &Path) -> Result<SavePreview, LayoutError> {
    let report = validate_document(doc);
    if !report.is_valid() {
        return Err(LayoutError::ValidationFailed(report));
    }

    validate_target_path(target_path)?;
    reject_symlinks_in_path(target_path)?;

    let would_overwrite = match fs::symlink_metadata(target_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(LayoutError::SymlinkRefused(target_path.to_path_buf()));
            }
            if !meta.file_type().is_file() {
                return Err(LayoutError::UnsafePath(target_path.to_path_buf()));
            }
            true
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => false,
        Err(source) => {
            return Err(LayoutError::Io {
                path: target_path.to_path_buf(),
                source,
            });
        }
    };

    let rendered_kdl = export_kdl(doc)?;
    Ok(SavePreview {
        target_path: target_path.to_path_buf(),
        rendered_kdl,
        would_overwrite,
    })
}

/// Atomically persists a [`SavePreview`] to disk with `0600` permissions and symlink protection.
///
/// Refuses to overwrite an existing file unless `policy` is [`OverwritePolicy::Confirmed`].
///
/// # Errors
///
/// Returns [`LayoutError::AlreadyExists`], [`LayoutError::SymlinkRefused`],
/// [`LayoutError::UnsafePath`], or [`LayoutError::Io`].
///
/// # Examples
///
/// ```
/// use ourio_layout_editor::{
///     LayoutDocument, OverwritePolicy, TabNode, preview_save, save_layout_atomic,
/// };
///
/// let dir = tempfile::tempdir().expect("tempdir");
/// let target = dir.path().join("workspace.kdl");
/// let mut doc = LayoutDocument::new();
/// doc.tabs.push(TabNode::new("main"));
///
/// let preview = preview_save(&doc, &target)?;
/// let outcome = save_layout_atomic(&preview, OverwritePolicy::RefuseExisting)?;
/// assert!(!outcome.overwrote_existing);
/// assert!(outcome.bytes_written > 0);
/// # Ok::<(), ourio_layout_editor::LayoutError>(())
/// ```
pub fn save_layout_atomic(
    preview: &SavePreview,
    policy: OverwritePolicy,
) -> Result<SaveOutcome, LayoutError> {
    let target = &preview.target_path;
    validate_target_path(target)?;
    reject_symlinks_in_path(target)?;

    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| LayoutError::UnsafePath(target.clone()))?;

    ensure_parent_dir_0700(parent)?;
    reject_symlinks_in_path(target)?;

    let existing = match fs::symlink_metadata(target) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(LayoutError::SymlinkRefused(target.clone()));
            }
            if !meta.file_type().is_file() {
                return Err(LayoutError::UnsafePath(target.clone()));
            }
            true
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => false,
        Err(source) => {
            return Err(LayoutError::Io {
                path: target.clone(),
                source,
            });
        }
    };

    if existing && policy == OverwritePolicy::RefuseExisting {
        warn!(path = %target.display(), "refused to overwrite existing layout without confirmation");
        return Err(LayoutError::AlreadyExists(target.clone()));
    }

    let (tmp_path, mut tmp_file) = create_private_temp_file(parent)?;
    let write_result = (|| -> io::Result<()> {
        tmp_file.write_all(preview.rendered_kdl.as_bytes())?;
        tmp_file.flush()?;
        tmp_file.sync_all()?;
        Ok(())
    })();

    if let Err(source) = write_result {
        drop(tmp_file);
        let _ = fs::remove_file(&tmp_path);
        return Err(LayoutError::Io {
            path: tmp_path,
            source,
        });
    }
    drop(tmp_file);

    // Re-check target immediately before commit to guard against symlink swap.
    if let Err(err) = reject_symlinks_in_path(target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    let overwrote_existing = match policy {
        OverwritePolicy::RefuseExisting => match fs::hard_link(&tmp_path, target) {
            Ok(()) => {
                let _ = fs::remove_file(&tmp_path);
                false
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                let _ = fs::remove_file(&tmp_path);
                return Err(LayoutError::AlreadyExists(target.clone()));
            }
            Err(source) => {
                let _ = fs::remove_file(&tmp_path);
                return Err(LayoutError::Io {
                    path: target.clone(),
                    source,
                });
            }
        },
        OverwritePolicy::Confirmed => {
            if let Err(source) = fs::rename(&tmp_path, target) {
                let _ = fs::remove_file(&tmp_path);
                return Err(LayoutError::Io {
                    path: target.clone(),
                    source,
                });
            }
            existing
        }
    };

    sync_parent_dir(parent)?;

    let bytes_written = preview.rendered_kdl.len();
    debug!(
        path = %target.display(),
        bytes = bytes_written,
        overwrote_existing,
        "saved Zellij KDL layout atomically with 0600 permissions"
    );
    Ok(SaveOutcome {
        target_path: target.clone(),
        bytes_written,
        overwrote_existing,
    })
}

fn validate_target_path(path: &Path) -> Result<(), LayoutError> {
    if path.as_os_str().is_empty() || path.file_name().is_none() {
        return Err(LayoutError::UnsafePath(path.to_path_buf()));
    }
    if path.parent().is_none_or(|p| p.as_os_str().is_empty()) {
        return Err(LayoutError::UnsafePath(path.to_path_buf()));
    }
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(LayoutError::UnsafePath(path.to_path_buf()));
    }
    Ok(())
}

fn sync_parent_dir(parent: &Path) -> Result<(), LayoutError> {
    let dir = fs::File::open(parent).map_err(|source| LayoutError::Io {
        path: parent.to_path_buf(),
        source,
    })?;
    dir.sync_all().map_err(|source| LayoutError::Io {
        path: parent.to_path_buf(),
        source,
    })
}

fn reject_symlinks_in_path(path: &Path) -> Result<(), LayoutError> {
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component.as_os_str());
        if matches!(component, Component::RootDir | Component::Prefix(_)) {
            continue;
        }
        match fs::symlink_metadata(&current) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(LayoutError::SymlinkRefused(current));
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(LayoutError::Io {
                    path: current,
                    source,
                });
            }
        }
    }
    Ok(())
}

fn ensure_parent_dir_0700(parent: &Path) -> Result<(), LayoutError> {
    if parent.exists() {
        return Ok(());
    }
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .map_err(|source| LayoutError::Io {
            path: parent.to_path_buf(),
            source,
        })
}

fn create_private_temp_file(parent: &Path) -> Result<(PathBuf, fs::File), LayoutError> {
    let pid = std::process::id();
    for _ in 0..MAX_TEMP_ATTEMPTS {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".ourio-layout-{pid}-{seq}.tmp"));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true).mode(0o600);
        #[cfg(target_os = "linux")]
        opts.custom_flags(O_NOFOLLOW);

        match opts.open(&candidate) {
            Ok(file) => return Ok((candidate, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(source) => {
                return Err(LayoutError::Io {
                    path: candidate,
                    source,
                });
            }
        }
    }
    Err(LayoutError::Io {
        path: parent.to_path_buf(),
        source: io::Error::new(
            io::ErrorKind::AlreadyExists,
            "failed to allocate unique temporary layout file",
        ),
    })
}
