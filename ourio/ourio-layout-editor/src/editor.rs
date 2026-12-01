//! Stateful visual layout editor with bounded undo/redo history.

use std::collections::VecDeque;

use tracing::debug;

use crate::error::LayoutError;
use crate::model::{
    FloatingPane, LayoutDocument, PaneDimension, PaneNode, PaneSize, PaneTemplate, SplitDirection,
    TabNode, TabTemplate,
};

/// Default maximum number of undo snapshots retained in memory.
pub const DEFAULT_MAX_HISTORY: usize = 128;

/// Interactive visual layout editor wrapping a [`LayoutDocument`] with undo/redo stacks.
#[derive(Debug, Clone)]
pub struct LayoutEditor {
    document: LayoutDocument,
    undo_stack: VecDeque<LayoutDocument>,
    redo_stack: Vec<LayoutDocument>,
    max_history: usize,
}

impl LayoutEditor {
    /// Creates a new editor around `document` with [`DEFAULT_MAX_HISTORY`] undo depth.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_layout_editor::{LayoutDocument, LayoutEditor};
    ///
    /// let mut editor = LayoutEditor::new(LayoutDocument::new());
    /// let tab_id = editor.add_tab("main");
    /// assert_eq!(editor.document().tabs.len(), 1);
    /// assert!(editor.undo());
    /// assert!(editor.document().tabs.is_empty());
    /// assert!(editor.redo());
    /// assert_eq!(editor.document().tabs[0].id, tab_id);
    /// ```
    #[must_use]
    pub fn new(document: LayoutDocument) -> Self {
        Self::with_history_limit(document, DEFAULT_MAX_HISTORY)
    }

    /// Creates a new editor with a custom undo history capacity (minimum `1`).
    #[must_use]
    pub fn with_history_limit(document: LayoutDocument, max_history: usize) -> Self {
        Self {
            document,
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            max_history: max_history.max(1),
        }
    }

    /// Returns a shared reference to the current [`LayoutDocument`].
    #[must_use]
    pub const fn document(&self) -> &LayoutDocument {
        &self.document
    }

    /// Consumes the editor and returns the current [`LayoutDocument`].
    #[must_use]
    pub fn into_document(self) -> LayoutDocument {
        self.document
    }

    /// Returns `true` when at least one snapshot is available to undo.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Returns `true` when at least one snapshot is available to redo.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Reverts to the previous snapshot. Returns `true` if the state changed.
    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo_stack.pop_back() else {
            return false;
        };
        let current = std::mem::replace(&mut self.document, previous);
        self.redo_stack.push(current);
        debug!(
            undo_depth = self.undo_stack.len(),
            redo_depth = self.redo_stack.len(),
            "layout undo"
        );
        true
    }

    /// Re-applies the most recently undone snapshot. Returns `true` if the state changed.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        let current = std::mem::replace(&mut self.document, next);
        self.undo_stack.push_back(current);
        debug!(
            undo_depth = self.undo_stack.len(),
            redo_depth = self.redo_stack.len(),
            "layout redo"
        );
        true
    }

    fn record_snapshot(&mut self) {
        if self.undo_stack.len() >= self.max_history {
            let _ = self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(self.document.clone());
        self.redo_stack.clear();
    }

    fn new_leaf_pane(&self) -> PaneNode {
        let mut pane = PaneNode::leaf();
        if let Some(cmd) = &self.document.default_command {
            pane.command = Some(cmd.clone());
            pane.args = self.document.default_args.clone();
        }
        pane
    }

    /// Appends a new tab with `name` and returns its unique tab identifier.
    pub fn add_tab(&mut self, name: impl Into<String>) -> u64 {
        self.record_snapshot();
        let mut tab = TabNode::new(name);
        tab.root = self.new_leaf_pane();
        let id = tab.id;
        self.document.tabs.push(tab);
        debug!(tab_id = id, "added layout tab");
        id
    }

    /// Removes the tab matching `tab_id`.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::TabNotFound`] if no tab with `tab_id` exists.
    pub fn remove_tab(&mut self, tab_id: u64) -> Result<(), LayoutError> {
        let Some(pos) = self.document.tabs.iter().position(|tab| tab.id == tab_id) else {
            return Err(LayoutError::TabNotFound(tab_id));
        };
        self.record_snapshot();
        self.document.tabs.remove(pos);
        debug!(tab_id, "removed layout tab");
        Ok(())
    }

    /// Renames the tab matching `tab_id`.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::TabNotFound`] if no tab with `tab_id` exists.
    pub fn rename_tab(
        &mut self,
        tab_id: u64,
        new_name: impl Into<String>,
    ) -> Result<(), LayoutError> {
        if self.document.tab(tab_id).is_none() {
            return Err(LayoutError::TabNotFound(tab_id));
        }
        self.record_snapshot();
        if let Some(tab) = self.document.tab_mut(tab_id) {
            tab.name = new_name.into();
        }
        debug!(tab_id, "renamed layout tab");
        Ok(())
    }

    /// Marks `tab_id` as the sole focused tab in the document.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::TabNotFound`] if no tab with `tab_id` exists.
    pub fn focus_tab(&mut self, tab_id: u64) -> Result<(), LayoutError> {
        if self.document.tab(tab_id).is_none() {
            return Err(LayoutError::TabNotFound(tab_id));
        }
        self.record_snapshot();
        for tab in &mut self.document.tabs {
            tab.focus = tab.id == tab_id;
        }
        debug!(tab_id, "focused layout tab");
        Ok(())
    }

    /// Assigns or clears the `tab_template` reference on `tab_id`.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::TabNotFound`] if no tab with `tab_id` exists.
    pub fn set_tab_template(
        &mut self,
        tab_id: u64,
        template: Option<String>,
    ) -> Result<(), LayoutError> {
        if self.document.tab(tab_id).is_none() {
            return Err(LayoutError::TabNotFound(tab_id));
        }
        self.record_snapshot();
        if let Some(tab) = self.document.tab_mut(tab_id) {
            tab.template = template;
        }
        Ok(())
    }

    /// Splits a leaf `pane_id` inside `tab_id` into two child panes along `direction`.
    ///
    /// Moves the leaf pane's payload (`name`, `template`, `command`, `args`, `cwd`, `borderless`,
    /// `focus`, `start_suspended`) into the first child leaf (`first_size`) and resets `pane_id`
    /// into a pure split container. The second child leaf receives `second_size` and inherits the
    /// document's `default_command`/`default_args` when configured.
    ///
    /// Returns the `(first_child_id, second_child_id)` pair.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::TabNotFound`], [`LayoutError::PaneNotFound`], or
    /// [`LayoutError::PaneAlreadySplit`] when `pane_id` already has child panes.
    pub fn split_pane(
        &mut self,
        tab_id: u64,
        pane_id: u64,
        direction: SplitDirection,
        first_size: PaneSize,
        second_size: PaneSize,
    ) -> Result<(u64, u64), LayoutError> {
        let second = self.new_leaf_pane().with_size(second_size);
        let mut preview_doc = self.document.clone();
        let tab = preview_doc
            .tab_mut(tab_id)
            .ok_or(LayoutError::TabNotFound(tab_id))?;
        let target = tab
            .root
            .find_mut(pane_id)
            .ok_or(LayoutError::PaneNotFound(pane_id))?;

        if !target.children.is_empty() {
            return Err(LayoutError::PaneAlreadySplit(pane_id));
        }

        let mut first = PaneNode::leaf().with_size(first_size);
        first.name = target.name.take();
        first.template = target.template.take();
        first.command = target.command.take();
        first.args = std::mem::take(&mut target.args);
        first.cwd = target.cwd.take();
        first.borderless = std::mem::replace(&mut target.borderless, false);
        first.focus = std::mem::replace(&mut target.focus, false);
        first.start_suspended = std::mem::replace(&mut target.start_suspended, false);

        let ids = (first.id, second.id);
        target.split_direction = Some(direction);
        target.children.push(first);
        target.children.push(second);

        self.record_snapshot();
        self.document = preview_doc;
        debug!(tab_id, pane_id, first = ids.0, second = ids.1, "split pane");
        Ok(ids)
    }

    /// Resizes `pane_id` inside `tab_id`.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::TabNotFound`] or [`LayoutError::PaneNotFound`] when missing.
    pub fn resize_pane(
        &mut self,
        tab_id: u64,
        pane_id: u64,
        size: Option<PaneSize>,
    ) -> Result<(), LayoutError> {
        let mut preview_doc = self.document.clone();
        let tab = preview_doc
            .tab_mut(tab_id)
            .ok_or(LayoutError::TabNotFound(tab_id))?;
        let target = tab
            .root
            .find_mut(pane_id)
            .ok_or(LayoutError::PaneNotFound(pane_id))?;
        target.size = size;

        self.record_snapshot();
        self.document = preview_doc;
        debug!(tab_id, pane_id, "resized pane");
        Ok(())
    }

    /// Updates the command, arguments, and working directory of `pane_id` inside `tab_id`.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::TabNotFound`] or [`LayoutError::PaneNotFound`] when missing.
    pub fn set_pane_command(
        &mut self,
        tab_id: u64,
        pane_id: u64,
        command: Option<String>,
        args: Vec<String>,
        cwd: Option<String>,
    ) -> Result<(), LayoutError> {
        let mut preview_doc = self.document.clone();
        let tab = preview_doc
            .tab_mut(tab_id)
            .ok_or(LayoutError::TabNotFound(tab_id))?;
        let target = tab
            .root
            .find_mut(pane_id)
            .ok_or(LayoutError::PaneNotFound(pane_id))?;
        target.command = command;
        target.args = args;
        target.cwd = cwd;

        self.record_snapshot();
        self.document = preview_doc;
        debug!(tab_id, pane_id, "updated pane command");
        Ok(())
    }

    /// Removes a non-root pane `pane_id` from `tab_id`.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::TabNotFound`], [`LayoutError::CannotRemoveRootPane`], or
    /// [`LayoutError::PaneNotFound`].
    pub fn remove_pane(&mut self, tab_id: u64, pane_id: u64) -> Result<(), LayoutError> {
        let mut preview_doc = self.document.clone();
        let tab = preview_doc
            .tab_mut(tab_id)
            .ok_or(LayoutError::TabNotFound(tab_id))?;
        if tab.root.id == pane_id {
            return Err(LayoutError::CannotRemoveRootPane(pane_id));
        }
        if !tab.root.remove_descendant(pane_id) {
            return Err(LayoutError::PaneNotFound(pane_id));
        }

        self.record_snapshot();
        self.document = preview_doc;
        debug!(tab_id, pane_id, "removed pane");
        Ok(())
    }

    /// Adds a floating pane to `tab_id` and returns its unique floating-pane identifier.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::TabNotFound`] if `tab_id` does not exist.
    pub fn add_floating_pane(
        &mut self,
        tab_id: u64,
        pane: FloatingPane,
    ) -> Result<u64, LayoutError> {
        if self.document.tab(tab_id).is_none() {
            return Err(LayoutError::TabNotFound(tab_id));
        }
        let id = pane.id;
        self.record_snapshot();
        if let Some(tab) = self.document.tab_mut(tab_id) {
            tab.floating_panes.push(pane);
        }
        debug!(tab_id, floating_pane_id = id, "added floating pane");
        Ok(id)
    }

    /// Updates position and size geometry of `floating_pane_id` inside `tab_id`.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::TabNotFound`] or [`LayoutError::FloatingPaneNotFound`].
    pub fn update_floating_pane_geometry(
        &mut self,
        tab_id: u64,
        floating_pane_id: u64,
        x: PaneDimension,
        y: PaneDimension,
        width: PaneDimension,
        height: PaneDimension,
    ) -> Result<(), LayoutError> {
        let mut preview_doc = self.document.clone();
        let tab = preview_doc
            .tab_mut(tab_id)
            .ok_or(LayoutError::TabNotFound(tab_id))?;
        let fp = tab
            .floating_panes
            .iter_mut()
            .find(|pane| pane.id == floating_pane_id)
            .ok_or(LayoutError::FloatingPaneNotFound(floating_pane_id))?;
        fp.x = x;
        fp.y = y;
        fp.width = width;
        fp.height = height;

        self.record_snapshot();
        self.document = preview_doc;
        debug!(tab_id, floating_pane_id, "updated floating pane geometry");
        Ok(())
    }

    /// Removes `floating_pane_id` from `tab_id`.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::TabNotFound`] or [`LayoutError::FloatingPaneNotFound`].
    pub fn remove_floating_pane(
        &mut self,
        tab_id: u64,
        floating_pane_id: u64,
    ) -> Result<(), LayoutError> {
        let mut preview_doc = self.document.clone();
        let tab = preview_doc
            .tab_mut(tab_id)
            .ok_or(LayoutError::TabNotFound(tab_id))?;
        let Some(pos) = tab
            .floating_panes
            .iter()
            .position(|pane| pane.id == floating_pane_id)
        else {
            return Err(LayoutError::FloatingPaneNotFound(floating_pane_id));
        };
        tab.floating_panes.remove(pos);

        self.record_snapshot();
        self.document = preview_doc;
        debug!(tab_id, floating_pane_id, "removed floating pane");
        Ok(())
    }

    /// Adds a named [`TabTemplate`] to the document.
    pub fn add_tab_template(&mut self, template: TabTemplate) {
        self.record_snapshot();
        self.document.tab_templates.push(template);
    }

    /// Sets or clears the `default_tab_template` of the document.
    pub fn set_default_tab_template(&mut self, template: Option<TabTemplate>) {
        self.record_snapshot();
        self.document.default_tab_template = template;
    }

    /// Adds a named [`PaneTemplate`] to the document.
    pub fn add_pane_template(&mut self, template: PaneTemplate) {
        self.record_snapshot();
        self.document.pane_templates.push(template);
    }

    /// Sets or clears the layout-wide default working directory.
    pub fn set_default_cwd(&mut self, cwd: Option<String>) {
        self.record_snapshot();
        self.document.default_cwd = cwd;
    }

    /// Sets or clears the layout-wide default command and arguments applied to newly created panes.
    pub fn set_default_command(&mut self, command: Option<String>, args: Vec<String>) {
        self.record_snapshot();
        self.document.default_command = command;
        self.document.default_args = args;
    }

    /// Updates the command and arguments of `floating_pane_id` inside `tab_id`.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::TabNotFound`] or [`LayoutError::FloatingPaneNotFound`].
    pub fn set_floating_pane_command(
        &mut self,
        tab_id: u64,
        floating_pane_id: u64,
        command: Option<String>,
        args: Vec<String>,
    ) -> Result<(), LayoutError> {
        let mut preview_doc = self.document.clone();
        let tab = preview_doc
            .tab_mut(tab_id)
            .ok_or(LayoutError::TabNotFound(tab_id))?;
        let fp = tab
            .floating_panes
            .iter_mut()
            .find(|pane| pane.id == floating_pane_id)
            .ok_or(LayoutError::FloatingPaneNotFound(floating_pane_id))?;
        fp.command = command;
        fp.args = args;

        self.record_snapshot();
        self.document = preview_doc;
        debug!(tab_id, floating_pane_id, "updated floating pane command");
        Ok(())
    }

    /// Updates the working directory of `floating_pane_id` inside `tab_id`.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::TabNotFound`] or [`LayoutError::FloatingPaneNotFound`].
    pub fn set_floating_pane_cwd(
        &mut self,
        tab_id: u64,
        floating_pane_id: u64,
        cwd: Option<String>,
    ) -> Result<(), LayoutError> {
        let mut preview_doc = self.document.clone();
        let tab = preview_doc
            .tab_mut(tab_id)
            .ok_or(LayoutError::TabNotFound(tab_id))?;
        let fp = tab
            .floating_panes
            .iter_mut()
            .find(|pane| pane.id == floating_pane_id)
            .ok_or(LayoutError::FloatingPaneNotFound(floating_pane_id))?;
        fp.cwd = cwd;

        self.record_snapshot();
        self.document = preview_doc;
        debug!(tab_id, floating_pane_id, "updated floating pane cwd");
        Ok(())
    }

    /// Updates the display name of `floating_pane_id` inside `tab_id`.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutError::TabNotFound`] or [`LayoutError::FloatingPaneNotFound`].
    pub fn set_floating_pane_name(
        &mut self,
        tab_id: u64,
        floating_pane_id: u64,
        name: Option<String>,
    ) -> Result<(), LayoutError> {
        let mut preview_doc = self.document.clone();
        let tab = preview_doc
            .tab_mut(tab_id)
            .ok_or(LayoutError::TabNotFound(tab_id))?;
        let fp = tab
            .floating_panes
            .iter_mut()
            .find(|pane| pane.id == floating_pane_id)
            .ok_or(LayoutError::FloatingPaneNotFound(floating_pane_id))?;
        fp.name = name;

        self.record_snapshot();
        self.document = preview_doc;
        debug!(tab_id, floating_pane_id, "updated floating pane name");
        Ok(())
    }
}
