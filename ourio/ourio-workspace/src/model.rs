//! Core typed workspace model structs.

use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize, Serializer};

use crate::error::WorkspaceError;
use crate::validation::{
    validate_appearance, validate_id, validate_layout, validate_name, validate_path,
};

/// Validated, unique workspace identifier.
///
/// Identifiers are ASCII slugs containing only letters, digits, `-`, or `_`
/// (1 to 64 bytes).
///
/// # Examples
///
/// ```
/// use ourio_workspace::WorkspaceId;
///
/// let id = WorkspaceId::new("work-main")?;
/// assert_eq!(id.as_str(), "work-main");
/// # Ok::<(), ourio_workspace::WorkspaceError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize)]
#[serde(try_from = "String")]
pub struct WorkspaceId(String);

impl Serialize for WorkspaceId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl TryFrom<String> for WorkspaceId {
    type Error = WorkspaceError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl WorkspaceId {
    /// Creates a validated workspace identifier.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::InvalidId`] if the identifier is empty,
    /// exceeds 64 bytes, or contains invalid or control characters.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::WorkspaceId;
    ///
    /// let id = WorkspaceId::new("dev_01")?;
    /// assert_eq!(id.to_string(), "dev_01");
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    pub fn new(value: impl Into<String>) -> Result<Self, WorkspaceError> {
        let raw = value.into();
        validate_id(&raw)?;
        Ok(Self(raw))
    }

    /// Returns the identifier as a string slice.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::WorkspaceId;
    ///
    /// let id = WorkspaceId::new("ops")?;
    /// assert_eq!(id.as_str(), "ops");
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Validates an identifier deserialized from external storage.
    pub(crate) fn validate(&self) -> Result<(), WorkspaceError> {
        validate_id(&self.0)
    }
}

impl fmt::Display for WorkspaceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for WorkspaceId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// Visual appearance metadata isolated to a single workspace.
///
/// # Examples
///
/// ```
/// use ourio_workspace::WorkspaceAppearance;
///
/// let appearance = WorkspaceAppearance {
///     icon: Some("terminal".to_owned()),
///     accent_color: Some("#3b82f6".to_owned()),
///     theme: Some("ouro-dark".to_owned()),
/// };
/// assert_eq!(appearance.theme.as_deref(), Some("ouro-dark"));
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceAppearance {
    /// Optional icon identifier or glyph.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Optional accent color in `#RRGGBB` or `#RRGGBBAA` hex format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_color: Option<String>,
    /// Optional theme name bound to this workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
}

impl WorkspaceAppearance {
    /// Validates all appearance fields.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::InvalidField`] if any field is empty,
    /// contains control characters, or has a malformed hex color.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::WorkspaceAppearance;
    ///
    /// let appearance = WorkspaceAppearance {
    ///     accent_color: Some("#10b981".to_owned()),
    ///     ..WorkspaceAppearance::default()
    /// };
    /// appearance.validate()?;
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    pub fn validate(&self) -> Result<(), WorkspaceError> {
        validate_appearance(self)
    }
}

/// Session, layout, and working-directory metadata isolated to a single workspace.
///
/// # Examples
///
/// ```
/// use std::path::PathBuf;
/// use ourio_workspace::WorkspaceLayout;
///
/// let layout = WorkspaceLayout {
///     zellij_session: Some("work-main".to_owned()),
///     layout_file: None,
///     layout_preset: Some("dev".to_owned()),
///     default_cwd: Some(PathBuf::from("/srv/work")),
/// };
/// layout.validate()?;
/// # Ok::<(), ourio_workspace::WorkspaceError>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceLayout {
    /// Optional Zellij session name bound to this workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zellij_session: Option<String>,
    /// Optional absolute path to a layout file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_file: Option<PathBuf>,
    /// Optional named layout preset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_preset: Option<String>,
    /// Optional absolute default working directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_cwd: Option<PathBuf>,
}

impl WorkspaceLayout {
    /// Validates all layout fields and paths.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::InvalidField`] or [`WorkspaceError::InvalidPath`]
    /// if any session/preset name or path fails validation.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::WorkspaceLayout;
    ///
    /// let layout = WorkspaceLayout::default();
    /// layout.validate()?;
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    pub fn validate(&self) -> Result<(), WorkspaceError> {
        validate_layout(self)
    }
}

/// A single customizable Ourio workspace with isolated appearance and layout metadata.
///
/// # Examples
///
/// ```
/// use ourio_workspace::{Workspace, WorkspaceId};
///
/// let ws = Workspace::new(WorkspaceId::new("work")?, "Work")?;
/// assert_eq!(ws.id().as_str(), "work");
/// assert_eq!(ws.name(), "Work");
/// # Ok::<(), ourio_workspace::WorkspaceError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "WorkspaceWire")]
pub struct Workspace {
    id: WorkspaceId,
    name: String,
    #[serde(default)]
    appearance: WorkspaceAppearance,
    #[serde(default)]
    layout: WorkspaceLayout,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkspaceWire {
    id: String,
    name: String,
    #[serde(default)]
    appearance: WorkspaceAppearance,
    #[serde(default)]
    layout: WorkspaceLayout,
}

impl TryFrom<WorkspaceWire> for Workspace {
    type Error = WorkspaceError;

    fn try_from(wire: WorkspaceWire) -> Result<Self, Self::Error> {
        let id = WorkspaceId::new(wire.id)?;
        Self::new(id, wire.name)?
            .with_appearance(wire.appearance)?
            .with_layout(wire.layout)
    }
}

impl Workspace {
    /// Creates a new validated workspace with default appearance and layout.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::InvalidId`] or [`WorkspaceError::InvalidName`]
    /// if validation fails.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{Workspace, WorkspaceId};
    ///
    /// let ws = Workspace::new(WorkspaceId::new("ops")?, "Operations")?;
    /// assert_eq!(ws.name(), "Operations");
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    pub fn new(id: WorkspaceId, name: impl Into<String>) -> Result<Self, WorkspaceError> {
        id.validate()?;
        let name = name.into();
        validate_name(&name)?;
        Ok(Self {
            id,
            name,
            appearance: WorkspaceAppearance::default(),
            layout: WorkspaceLayout::default(),
        })
    }

    /// Returns the workspace identifier.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{Workspace, WorkspaceId};
    ///
    /// let ws = Workspace::new(WorkspaceId::new("ops")?, "Operations")?;
    /// assert_eq!(ws.id().as_str(), "ops");
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    #[must_use]
    pub fn id(&self) -> &WorkspaceId {
        &self.id
    }

    /// Returns the workspace display name.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{Workspace, WorkspaceId};
    ///
    /// let ws = Workspace::new(WorkspaceId::new("ops")?, "Operations")?;
    /// assert_eq!(ws.name(), "Operations");
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the workspace appearance metadata.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{Workspace, WorkspaceId};
    ///
    /// let ws = Workspace::new(WorkspaceId::new("ops")?, "Operations")?;
    /// assert!(ws.appearance().theme.is_none());
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    #[must_use]
    pub fn appearance(&self) -> &WorkspaceAppearance {
        &self.appearance
    }

    /// Returns the workspace layout metadata.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{Workspace, WorkspaceId};
    ///
    /// let ws = Workspace::new(WorkspaceId::new("ops")?, "Operations")?;
    /// assert!(ws.layout().zellij_session.is_none());
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    #[must_use]
    pub fn layout(&self) -> &WorkspaceLayout {
        &self.layout
    }

    /// Returns a copy with updated validated appearance metadata.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::InvalidField`] if the appearance fails validation.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{Workspace, WorkspaceAppearance, WorkspaceId};
    ///
    /// let ws = Workspace::new(WorkspaceId::new("ops")?, "Operations")?
    ///     .with_appearance(WorkspaceAppearance {
    ///         accent_color: Some("#2563eb".to_owned()),
    ///         ..WorkspaceAppearance::default()
    ///     })?;
    /// assert_eq!(ws.appearance().accent_color.as_deref(), Some("#2563eb"));
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    pub fn with_appearance(
        mut self,
        appearance: WorkspaceAppearance,
    ) -> Result<Self, WorkspaceError> {
        appearance.validate()?;
        self.appearance = appearance;
        Ok(self)
    }

    /// Returns a copy with updated validated layout metadata.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::InvalidField`] or [`WorkspaceError::InvalidPath`]
    /// if the layout fails validation.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::path::PathBuf;
    /// use ourio_workspace::{Workspace, WorkspaceId, WorkspaceLayout};
    ///
    /// let ws = Workspace::new(WorkspaceId::new("ops")?, "Operations")?
    ///     .with_layout(WorkspaceLayout {
    ///         default_cwd: Some(PathBuf::from("/srv/ops")),
    ///         ..WorkspaceLayout::default()
    ///     })?;
    /// assert_eq!(
    ///     ws.layout().default_cwd.as_deref(),
    ///     Some(PathBuf::from("/srv/ops").as_path())
    /// );
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    pub fn with_layout(
        mut self,
        layout: WorkspaceLayout,
    ) -> Result<Self, WorkspaceError> {
        layout.validate()?;
        self.layout = layout;
        Ok(self)
    }

    /// Validates every field on this workspace.
    ///
    /// # Errors
    ///
    /// Returns a validation variant of [`WorkspaceError`] on any invalid field.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{Workspace, WorkspaceId};
    ///
    /// let ws = Workspace::new(WorkspaceId::new("ops")?, "Operations")?;
    /// ws.validate()?;
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    pub fn validate(&self) -> Result<(), WorkspaceError> {
        self.id.validate()?;
        validate_name(&self.name)?;
        self.appearance.validate()?;
        self.layout.validate()?;
        Ok(())
    }

    pub(crate) fn set_name_unchecked(&mut self, name: String) {
        self.name = name;
    }

    pub(crate) fn set_appearance_validated(
        &mut self,
        appearance: WorkspaceAppearance,
    ) -> Result<(), WorkspaceError> {
        appearance.validate()?;
        self.appearance = appearance;
        Ok(())
    }

    pub(crate) fn set_layout_validated(
        &mut self,
        layout: WorkspaceLayout,
    ) -> Result<(), WorkspaceError> {
        layout.validate()?;
        self.layout = layout;
        Ok(())
    }

    pub(crate) fn set_default_cwd_validated(
        &mut self,
        cwd: Option<PathBuf>,
    ) -> Result<(), WorkspaceError> {
        if let Some(path) = cwd.as_deref() {
            validate_path("default_cwd", path)?;
        }
        self.layout.default_cwd = cwd;
        Ok(())
    }
}
