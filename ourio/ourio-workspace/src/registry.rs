//! Ordered workspace registry with full CRUD, customization, and reorder APIs.

use std::collections::HashSet;
use std::path::PathBuf;

use crate::error::WorkspaceError;
use crate::model::{Workspace, WorkspaceAppearance, WorkspaceId, WorkspaceLayout};
use crate::validation::validate_name;

/// Ordered collection of validated workspaces with CRUD and reorder operations.
///
/// Each workspace in the registry has a unique [`WorkspaceId`] and a
/// case-insensitively unique display name.
///
/// # Examples
///
/// ```
/// use ourio_workspace::{Workspace, WorkspaceId, WorkspaceRegistry};
///
/// let mut registry = WorkspaceRegistry::new();
/// registry.create(Workspace::new(WorkspaceId::new("work")?, "Work")?)?;
/// assert_eq!(registry.len(), 1);
/// # Ok::<(), ourio_workspace::WorkspaceError>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceRegistry {
    workspaces: Vec<Workspace>,
}

impl WorkspaceRegistry {
    /// Creates an empty workspace registry.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::WorkspaceRegistry;
    ///
    /// let registry = WorkspaceRegistry::new();
    /// assert!(registry.is_empty());
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self {
            workspaces: Vec::new(),
        }
    }

    /// Builds a registry from a list of workspaces, enforcing validity and uniqueness.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::DuplicateId`], [`WorkspaceError::DuplicateName`],
    /// or a validation error if any workspace is invalid.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{Workspace, WorkspaceId, WorkspaceRegistry};
    ///
    /// let reg = WorkspaceRegistry::from_workspaces(vec![
    ///     Workspace::new(WorkspaceId::new("a")?, "Alpha")?,
    ///     Workspace::new(WorkspaceId::new("b")?, "Beta")?,
    /// ])?;
    /// assert_eq!(reg.len(), 2);
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    pub fn from_workspaces(workspaces: Vec<Workspace>) -> Result<Self, WorkspaceError> {
        let mut seen_ids = HashSet::with_capacity(workspaces.len());
        let mut seen_names = HashSet::with_capacity(workspaces.len());

        for ws in &workspaces {
            ws.validate()?;
            if !seen_ids.insert(ws.id().clone()) {
                return Err(WorkspaceError::DuplicateId {
                    id: ws.id().clone(),
                });
            }
            let normalized = ws.name().to_lowercase();
            if !seen_names.insert(normalized) {
                return Err(WorkspaceError::DuplicateName {
                    name: ws.name().to_owned(),
                });
            }
        }

        Ok(Self { workspaces })
    }

    /// Returns the number of registered workspaces.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::WorkspaceRegistry;
    ///
    /// assert_eq!(WorkspaceRegistry::new().len(), 0);
    /// ```
    #[must_use]
    pub fn len(&self) -> usize {
        self.workspaces.len()
    }

    /// Returns `true` when no workspaces are registered.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::WorkspaceRegistry;
    ///
    /// assert!(WorkspaceRegistry::new().is_empty());
    /// ```
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.workspaces.is_empty()
    }

    /// Lists all workspaces in their current display order.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{Workspace, WorkspaceId, WorkspaceRegistry};
    ///
    /// let mut reg = WorkspaceRegistry::new();
    /// reg.create(Workspace::new(WorkspaceId::new("w1")?, "One")?)?;
    /// assert_eq!(reg.list().len(), 1);
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    #[must_use]
    pub fn list(&self) -> &[Workspace] {
        &self.workspaces
    }

    /// Looks up a workspace by its unique identifier.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{Workspace, WorkspaceId, WorkspaceRegistry};
    ///
    /// let mut reg = WorkspaceRegistry::new();
    /// let id = WorkspaceId::new("w1")?;
    /// reg.create(Workspace::new(id.clone(), "One")?)?;
    /// assert_eq!(reg.get(&id).map(Workspace::name), Some("One"));
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    #[must_use]
    pub fn get(&self, id: &WorkspaceId) -> Option<&Workspace> {
        self.workspaces.iter().find(|ws| ws.id() == id)
    }

    /// Looks up a workspace by display name (case-insensitive).
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{Workspace, WorkspaceId, WorkspaceRegistry};
    ///
    /// let mut reg = WorkspaceRegistry::new();
    /// reg.create(Workspace::new(WorkspaceId::new("w1")?, "Alpha")?)?;
    /// assert!(reg.get_by_name("alpha").is_some());
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    #[must_use]
    pub fn get_by_name(&self, name: &str) -> Option<&Workspace> {
        let needle = name.to_lowercase();
        self.workspaces
            .iter()
            .find(|ws| ws.name().to_lowercase() == needle)
    }

    /// Adds a validated workspace to the end of the registry.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::DuplicateId`], [`WorkspaceError::DuplicateName`],
    /// or a validation error if the workspace is invalid.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{Workspace, WorkspaceId, WorkspaceRegistry};
    ///
    /// let mut reg = WorkspaceRegistry::new();
    /// let created = reg.create(Workspace::new(WorkspaceId::new("dev")?, "Dev")?)?;
    /// assert_eq!(created.name(), "Dev");
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    pub fn create(&mut self, workspace: Workspace) -> Result<&Workspace, WorkspaceError> {
        workspace.validate()?;
        if self.workspaces.iter().any(|ws| ws.id() == workspace.id()) {
            return Err(WorkspaceError::DuplicateId {
                id: workspace.id().clone(),
            });
        }
        let normalized = workspace.name().to_lowercase();
        if self
            .workspaces
            .iter()
            .any(|ws| ws.name().to_lowercase() == normalized)
        {
            return Err(WorkspaceError::DuplicateName {
                name: workspace.name().to_owned(),
            });
        }
        self.workspaces.push(workspace);
        self.workspaces
            .last()
            .ok_or(WorkspaceError::IndexOutOfBounds { index: 0, len: 0 })
    }

    /// Renames an existing workspace, rejecting collisions with other workspaces.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::NotFound`], [`WorkspaceError::InvalidName`], or
    /// [`WorkspaceError::DuplicateName`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{Workspace, WorkspaceId, WorkspaceRegistry};
    ///
    /// let mut reg = WorkspaceRegistry::new();
    /// let id = WorkspaceId::new("dev")?;
    /// reg.create(Workspace::new(id.clone(), "Dev")?)?;
    /// reg.rename(&id, "Development")?;
    /// assert_eq!(reg.get(&id).map(Workspace::name), Some("Development"));
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    pub fn rename(
        &mut self,
        id: &WorkspaceId,
        new_name: impl Into<String>,
    ) -> Result<&Workspace, WorkspaceError> {
        let new_name = new_name.into();
        validate_name(&new_name)?;

        let idx = self.index_of(id)?;
        let normalized = new_name.to_lowercase();
        let collides = self
            .workspaces
            .iter()
            .enumerate()
            .any(|(i, ws)| i != idx && ws.name().to_lowercase() == normalized);
        if collides {
            return Err(WorkspaceError::DuplicateName { name: new_name });
        }

        let ws = self
            .workspaces
            .get_mut(idx)
            .ok_or_else(|| WorkspaceError::NotFound { id: id.clone() })?;
        ws.set_name_unchecked(new_name);
        Ok(ws)
    }

    /// Replaces a workspace's appearance metadata.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::NotFound`] or [`WorkspaceError::InvalidField`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{Workspace, WorkspaceAppearance, WorkspaceId, WorkspaceRegistry};
    ///
    /// let mut reg = WorkspaceRegistry::new();
    /// let id = WorkspaceId::new("dev")?;
    /// reg.create(Workspace::new(id.clone(), "Dev")?)?;
    /// reg.update_appearance(
    ///     &id,
    ///     WorkspaceAppearance {
    ///         theme: Some("ouro-dark".to_owned()),
    ///         ..WorkspaceAppearance::default()
    ///     },
    /// )?;
    /// assert_eq!(reg.get(&id).and_then(|w| w.appearance().theme.as_deref()), Some("ouro-dark"));
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    pub fn update_appearance(
        &mut self,
        id: &WorkspaceId,
        appearance: WorkspaceAppearance,
    ) -> Result<&Workspace, WorkspaceError> {
        let idx = self.index_of(id)?;
        let ws = self
            .workspaces
            .get_mut(idx)
            .ok_or_else(|| WorkspaceError::NotFound { id: id.clone() })?;
        ws.set_appearance_validated(appearance)?;
        Ok(ws)
    }

    /// Replaces a workspace's layout and session metadata.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::NotFound`], [`WorkspaceError::InvalidField`], or
    /// [`WorkspaceError::InvalidPath`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{Workspace, WorkspaceId, WorkspaceLayout, WorkspaceRegistry};
    ///
    /// let mut reg = WorkspaceRegistry::new();
    /// let id = WorkspaceId::new("dev")?;
    /// reg.create(Workspace::new(id.clone(), "Dev")?)?;
    /// reg.update_layout(
    ///     &id,
    ///     WorkspaceLayout {
    ///         zellij_session: Some("dev-main".to_owned()),
    ///         ..WorkspaceLayout::default()
    ///     },
    /// )?;
    /// assert_eq!(
    ///     reg.get(&id).and_then(|w| w.layout().zellij_session.as_deref()),
    ///     Some("dev-main")
    /// );
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    pub fn update_layout(
        &mut self,
        id: &WorkspaceId,
        layout: WorkspaceLayout,
    ) -> Result<&Workspace, WorkspaceError> {
        let idx = self.index_of(id)?;
        let ws = self
            .workspaces
            .get_mut(idx)
            .ok_or_else(|| WorkspaceError::NotFound { id: id.clone() })?;
        ws.set_layout_validated(layout)?;
        Ok(ws)
    }

    /// Updates a workspace's default working directory.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::NotFound`] or [`WorkspaceError::InvalidPath`].
    ///
    /// # Examples
    ///
    /// ```
    /// use std::path::PathBuf;
    /// use ourio_workspace::{Workspace, WorkspaceId, WorkspaceRegistry};
    ///
    /// let mut reg = WorkspaceRegistry::new();
    /// let id = WorkspaceId::new("dev")?;
    /// reg.create(Workspace::new(id.clone(), "Dev")?)?;
    /// reg.set_default_cwd(&id, Some(PathBuf::from("/srv/dev")))?;
    /// assert_eq!(
    ///     reg.get(&id).and_then(|w| w.layout().default_cwd.as_deref()),
    ///     Some(PathBuf::from("/srv/dev").as_path())
    /// );
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    pub fn set_default_cwd(
        &mut self,
        id: &WorkspaceId,
        cwd: Option<PathBuf>,
    ) -> Result<&Workspace, WorkspaceError> {
        let idx = self.index_of(id)?;
        let ws = self
            .workspaces
            .get_mut(idx)
            .ok_or_else(|| WorkspaceError::NotFound { id: id.clone() })?;
        ws.set_default_cwd_validated(cwd)?;
        Ok(ws)
    }

    /// Moves a workspace to a zero-based target index, preserving relative order of others.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::NotFound`] or [`WorkspaceError::IndexOutOfBounds`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{Workspace, WorkspaceId, WorkspaceRegistry};
    ///
    /// let mut reg = WorkspaceRegistry::new();
    /// let a = WorkspaceId::new("a")?;
    /// let b = WorkspaceId::new("b")?;
    /// reg.create(Workspace::new(a.clone(), "A")?)?;
    /// reg.create(Workspace::new(b.clone(), "B")?)?;
    /// reg.move_to(&b, 0)?;
    /// assert_eq!(reg.list().first().map(|w| w.id().as_str()), Some("b"));
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    pub fn move_to(
        &mut self,
        id: &WorkspaceId,
        target_index: usize,
    ) -> Result<(), WorkspaceError> {
        let len = self.workspaces.len();
        if target_index >= len {
            return Err(WorkspaceError::IndexOutOfBounds {
                index: target_index,
                len,
            });
        }
        let current = self.index_of(id)?;
        if current == target_index {
            return Ok(());
        }
        let ws = self.workspaces.remove(current);
        self.workspaces.insert(target_index, ws);
        Ok(())
    }

    /// Swaps the positions of two workspaces identified by their IDs.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::NotFound`] if either identifier is missing.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{Workspace, WorkspaceId, WorkspaceRegistry};
    ///
    /// let mut reg = WorkspaceRegistry::new();
    /// let a = WorkspaceId::new("a")?;
    /// let b = WorkspaceId::new("b")?;
    /// reg.create(Workspace::new(a.clone(), "A")?)?;
    /// reg.create(Workspace::new(b.clone(), "B")?)?;
    /// reg.swap(&a, &b)?;
    /// assert_eq!(reg.list().first().map(|w| w.id().as_str()), Some("b"));
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    pub fn swap(
        &mut self,
        first: &WorkspaceId,
        second: &WorkspaceId,
    ) -> Result<(), WorkspaceError> {
        let first_idx = self.index_of(first)?;
        let second_idx = self.index_of(second)?;
        self.workspaces.swap(first_idx, second_idx);
        Ok(())
    }

    /// Swaps the positions of two workspaces by zero-based index.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::IndexOutOfBounds`] if either index is out of range.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{Workspace, WorkspaceId, WorkspaceRegistry};
    ///
    /// let mut reg = WorkspaceRegistry::new();
    /// reg.create(Workspace::new(WorkspaceId::new("a")?, "A")?)?;
    /// reg.create(Workspace::new(WorkspaceId::new("b")?, "B")?)?;
    /// reg.swap_indices(0, 1)?;
    /// assert_eq!(reg.list().first().map(|w| w.id().as_str()), Some("b"));
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    pub fn swap_indices(
        &mut self,
        first: usize,
        second: usize,
    ) -> Result<(), WorkspaceError> {
        let len = self.workspaces.len();
        if first >= len {
            return Err(WorkspaceError::IndexOutOfBounds { index: first, len });
        }
        if second >= len {
            return Err(WorkspaceError::IndexOutOfBounds { index: second, len });
        }
        self.workspaces.swap(first, second);
        Ok(())
    }

    /// Deletes a workspace by identifier and returns it.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::NotFound`] if the identifier does not exist.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_workspace::{Workspace, WorkspaceId, WorkspaceRegistry};
    ///
    /// let mut reg = WorkspaceRegistry::new();
    /// let id = WorkspaceId::new("a")?;
    /// reg.create(Workspace::new(id.clone(), "A")?)?;
    /// let removed = reg.delete(&id)?;
    /// assert_eq!(removed.id(), &id);
    /// assert!(reg.is_empty());
    /// # Ok::<(), ourio_workspace::WorkspaceError>(())
    /// ```
    pub fn delete(&mut self, id: &WorkspaceId) -> Result<Workspace, WorkspaceError> {
        let idx = self.index_of(id)?;
        Ok(self.workspaces.remove(idx))
    }

    fn index_of(&self, id: &WorkspaceId) -> Result<usize, WorkspaceError> {
        self.workspaces
            .iter()
            .position(|ws| ws.id() == id)
            .ok_or_else(|| WorkspaceError::NotFound { id: id.clone() })
    }
}
