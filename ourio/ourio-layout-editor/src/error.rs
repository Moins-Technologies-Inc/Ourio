//! Typed error and live-validation diagnostic types for `ourio-layout-editor`.

use std::fmt;
use std::path::PathBuf;

use thiserror::Error;

/// Default maximum nesting depth for pane split trees.
pub const DEFAULT_MAX_DEPTH: usize = 32;

/// Default maximum total pane and floating-pane nodes across a layout document.
pub const DEFAULT_MAX_NODES: usize = 512;

/// Default maximum number of tabs in a layout document.
pub const DEFAULT_MAX_TABS: usize = 64;

/// Default maximum number of floating panes per tab.
pub const DEFAULT_MAX_FLOATING_PANES_PER_TAB: usize = 64;

/// Configurable structural bounds enforced by the live validator and KDL parser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationLimits {
    /// Maximum nesting depth of pane split trees inside any tab or template.
    pub max_depth: usize,
    /// Maximum total pane + floating-pane count across the document.
    pub max_nodes: usize,
    /// Maximum number of tabs in the document.
    pub max_tabs: usize,
    /// Maximum number of floating panes allowed in a single tab.
    pub max_floating_panes_per_tab: usize,
}

impl Default for ValidationLimits {
    fn default() -> Self {
        Self {
            max_depth: DEFAULT_MAX_DEPTH,
            max_nodes: DEFAULT_MAX_NODES,
            max_tabs: DEFAULT_MAX_TABS,
            max_floating_panes_per_tab: DEFAULT_MAX_FLOATING_PANES_PER_TAB,
        }
    }
}

/// Machine-readable category for a live validation issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ValidationCode {
    /// A split proportion percentage is outside `1..=100` or a fixed size is `0`.
    InvalidSplitProportion,
    /// Sibling percentage sizes in a split container sum to more than `100%`.
    SplitPercentOverflow,
    /// Floating pane coordinates or dimensions are zero, >100%, or overflow `100%`.
    InvalidFloatingGeometry,
    /// A tab references a `tab_template` name that is not defined in the document.
    MissingTabTemplate,
    /// A pane references a `pane_template` name that is not defined in the document.
    MissingPaneTemplate,
    /// Two or more tabs share the same non-empty name.
    DuplicateTabName,
    /// Two or more tab or pane templates share the same name.
    DuplicateTemplateName,
    /// A string field contains ASCII control characters or NUL bytes.
    UnsafeControlChar,
    /// A working directory path contains parent-directory (`..`) traversal components.
    PathTraversal,
    /// Pane split nesting exceeds `ValidationLimits::max_depth`.
    DepthLimitExceeded,
    /// Total node count exceeds `ValidationLimits::max_nodes`.
    NodeCountLimitExceeded,
    /// Tab count exceeds `ValidationLimits::max_tabs`.
    TabCountLimitExceeded,
    /// Floating pane count in a tab exceeds `ValidationLimits::max_floating_panes_per_tab`.
    FloatingPaneLimitExceeded,
    /// A required identifier (such as a template name) is empty.
    EmptyIdentifier,
    /// A template identifier is not a valid bare KDL identifier or is a Zellij reserved keyword.
    InvalidIdentifier,
    /// A top-level comment does not start with `//` or contains forbidden control characters.
    InvalidComment,
    /// A split container pane also sets leaf-only properties (`command`, `args`, or `template`).
    InvalidContainerPane,
    /// Command arguments were provided without a command or pane template.
    ArgsWithoutCommand,
    /// A tab template does not contain exactly one `children` placeholder.
    InvalidTabTemplate,
}

/// A single live-validation diagnostic with a structured code, path, and human message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationIssue {
    /// Machine-readable diagnostic category.
    pub code: ValidationCode,
    /// Logical location inside the document (for example `tabs[0].root.children[1]`).
    pub location: String,
    /// Human-readable description of the problem.
    pub message: String,
}

impl fmt::Display for ValidationIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{:?}] {}: {}", self.code, self.location, self.message)
    }
}

/// Result of running the live validator over a [`crate::LayoutDocument`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ValidationReport {
    /// All validation issues found; empty when the document is valid.
    pub issues: Vec<ValidationIssue>,
}

impl ValidationReport {
    /// Returns `true` when no validation issues were recorded.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.issues.is_empty()
    }

    /// Returns `true` if any recorded issue matches `code`.
    #[must_use]
    pub fn has_code(&self, code: ValidationCode) -> bool {
        self.issues.iter().any(|issue| issue.code == code)
    }

    /// Appends a new validation issue to this report.
    pub fn push(
        &mut self,
        code: ValidationCode,
        location: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.issues.push(ValidationIssue {
            code,
            location: location.into(),
            message: message.into(),
        });
    }
}

/// Typed error enum returned by layout editing, KDL parsing/export, and safe persistence.
#[derive(Debug, Error)]
pub enum LayoutError {
    /// Referenced tab identifier does not exist in the document.
    #[error("tab not found: {0}")]
    TabNotFound(u64),

    /// Referenced pane identifier does not exist inside the target tab.
    #[error("pane not found: {0}")]
    PaneNotFound(u64),

    /// Referenced floating pane identifier does not exist inside the target tab.
    #[error("floating pane not found: {0}")]
    FloatingPaneNotFound(u64),

    /// Cannot remove the root pane of a tab directly.
    #[error("cannot remove root pane {0} of a tab")]
    CannotRemoveRootPane(u64),

    /// Cannot split a pane that is already a split container with child panes.
    #[error("pane {0} is already a split container")]
    PaneAlreadySplit(u64),

    /// KDL parsing failed at a specific 1-based line and column.
    #[error("KDL parse error at line {line}, column {column}: {message}")]
    KdlParse {
        /// 1-based line number where the error occurred.
        line: usize,
        /// 1-based column number where the error occurred.
        column: usize,
        /// Human-readable parse failure description.
        message: String,
    },

    /// Document failed live validation before export or save.
    #[error("layout validation failed with {} issue(s)", .0.issues.len())]
    ValidationFailed(ValidationReport),

    /// Target save path is empty, a directory, or contains parent-traversal components.
    #[error("unsafe target path: {0}")]
    UnsafePath(PathBuf),

    /// Target file or one of its existing parent directories is a symlink.
    #[error("refusing to follow symlink at path: {0}")]
    SymlinkRefused(PathBuf),

    /// Target file already exists and `OverwritePolicy::Confirmed` was not provided.
    #[error("layout file already exists (overwrite not confirmed): {0}")]
    AlreadyExists(PathBuf),

    /// Underlying filesystem I/O failure.
    #[error("I/O error at {path}: {source}")]
    Io {
        /// Path associated with the I/O failure.
        path: PathBuf,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },
}
