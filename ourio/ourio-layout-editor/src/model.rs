//! Visual layout authoring document model for Zellij KDL layouts and Ourio workspaces.

use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_NODE_ID: AtomicU64 = AtomicU64::new(1);

/// Allocates a monotonically increasing unique identifier for tabs, panes, and floating panes.
#[must_use]
pub fn next_node_id() -> u64 {
    NEXT_NODE_ID.fetch_add(1, Ordering::Relaxed)
}

/// Direction in which a container pane splits its child panes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SplitDirection {
    /// Children are arranged top-to-bottom.
    Horizontal,
    /// Children are arranged left-to-right.
    Vertical,
}

impl SplitDirection {
    /// Returns the Zellij KDL string representation (`"horizontal"` or `"vertical"`).
    #[must_use]
    pub const fn as_kdl_str(self) -> &'static str {
        match self {
            Self::Horizontal => "horizontal",
            Self::Vertical => "vertical",
        }
    }

    /// Parses a Zellij KDL `split_direction` value.
    #[must_use]
    pub fn from_kdl_str(value: &str) -> Option<Self> {
        match value {
            "horizontal" => Some(Self::Horizontal),
            "vertical" => Some(Self::Vertical),
            _ => None,
        }
    }
}

/// Size specification for a tiled pane inside a split container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaneSize {
    /// Percentage of the parent container (`1..=100`).
    Percent(u8),
    /// Fixed number of rows or columns (`>= 1`).
    Fixed(u16),
}

/// Position or size specification for a floating pane (`x`, `y`, `width`, `height`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaneDimension {
    /// Percentage of the viewport (`0..=100` for `x`/`y`, `1..=100` for `width`/`height`).
    Percent(u8),
    /// Fixed cell coordinate or cell count.
    Fixed(u16),
}

/// A tiled pane node (either a leaf terminal pane or a split container holding child panes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneNode {
    /// Unique identifier used by the visual editor to address this node.
    pub id: u64,
    /// Optional pane display name (`name="..."`).
    pub name: Option<String>,
    /// Optional reference to a named `pane_template` defined in the document.
    pub template: Option<String>,
    /// Optional size inside its parent split container.
    pub size: Option<PaneSize>,
    /// Optional split direction when this pane contains child panes.
    pub split_direction: Option<SplitDirection>,
    /// Optional command to launch inside this pane.
    pub command: Option<String>,
    /// Command arguments passed to `command`.
    pub args: Vec<String>,
    /// Optional working directory for this pane.
    pub cwd: Option<String>,
    /// Whether the pane border is hidden (`borderless=true`).
    pub borderless: bool,
    /// Whether this pane starts focused (`focus=true`).
    pub focus: bool,
    /// Whether the command waits for user confirmation before starting (`start_suspended=true`).
    pub start_suspended: bool,
    /// Child panes when this node acts as a split container.
    pub children: Vec<PaneNode>,
}

impl PaneNode {
    /// Creates an empty leaf pane with a fresh unique identifier.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_layout_editor::{PaneNode, PaneSize};
    ///
    /// let pane = PaneNode::leaf()
    ///     .with_name("editor")
    ///     .with_size(PaneSize::Percent(60));
    /// assert_eq!(pane.name.as_deref(), Some("editor"));
    /// assert_eq!(pane.size, Some(PaneSize::Percent(60)));
    /// ```
    #[must_use]
    pub fn leaf() -> Self {
        Self {
            id: next_node_id(),
            name: None,
            template: None,
            size: None,
            split_direction: None,
            command: None,
            args: Vec::new(),
            cwd: None,
            borderless: false,
            focus: false,
            start_suspended: false,
            children: Vec::new(),
        }
    }

    /// Sets the optional pane name and returns `self`.
    #[must_use]
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Sets the optional pane size and returns `self`.
    #[must_use]
    pub const fn with_size(mut self, size: PaneSize) -> Self {
        self.size = Some(size);
        self
    }

    /// Sets the optional pane template reference and returns `self`.
    #[must_use]
    pub fn with_template(mut self, template: impl Into<String>) -> Self {
        self.template = Some(template.into());
        self
    }

    /// Sets the command and arguments for this pane and returns `self`.
    #[must_use]
    pub fn with_command(mut self, command: impl Into<String>, args: Vec<String>) -> Self {
        self.command = Some(command.into());
        self.args = args;
        self
    }

    /// Sets the working directory for this pane and returns `self`.
    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Finds a mutable reference to the pane with `target_id` in this subtree.
    pub fn find_mut(&mut self, target_id: u64) -> Option<&mut PaneNode> {
        if self.id == target_id {
            return Some(self);
        }
        for child in &mut self.children {
            if let Some(found) = child.find_mut(target_id) {
                return Some(found);
            }
        }
        None
    }

    /// Removes a direct or nested descendant with `target_id`. Returns `true` if removed.
    pub fn remove_descendant(&mut self, target_id: u64) -> bool {
        if let Some(pos) = self.children.iter().position(|child| child.id == target_id) {
            self.children.remove(pos);
            if self.children.is_empty() {
                self.split_direction = None;
            }
            return true;
        }
        for child in &mut self.children {
            if child.remove_descendant(target_id) {
                return true;
            }
        }
        false
    }
}

/// A floating pane overlaid on a tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FloatingPane {
    /// Unique identifier used by the visual editor.
    pub id: u64,
    /// Optional floating pane name.
    pub name: Option<String>,
    /// Optional reference to a named `pane_template`.
    pub template: Option<String>,
    /// Horizontal offset from the left edge.
    pub x: PaneDimension,
    /// Vertical offset from the top edge.
    pub y: PaneDimension,
    /// Floating pane width.
    pub width: PaneDimension,
    /// Floating pane height.
    pub height: PaneDimension,
    /// Optional command to run in the floating pane.
    pub command: Option<String>,
    /// Arguments passed to `command`.
    pub args: Vec<String>,
    /// Optional working directory for the floating pane.
    pub cwd: Option<String>,
    /// Whether the floating pane border is hidden.
    pub borderless: bool,
    /// Whether the floating pane starts suspended.
    pub start_suspended: bool,
}

impl FloatingPane {
    /// Creates a new floating pane with explicit geometry and a fresh unique identifier.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_layout_editor::{FloatingPane, PaneDimension};
    ///
    /// let fp = FloatingPane::new(
    ///     PaneDimension::Percent(10),
    ///     PaneDimension::Percent(10),
    ///     PaneDimension::Percent(80),
    ///     PaneDimension::Percent(80),
    /// );
    /// assert_eq!(fp.width, PaneDimension::Percent(80));
    /// ```
    #[must_use]
    pub fn new(
        x: PaneDimension,
        y: PaneDimension,
        width: PaneDimension,
        height: PaneDimension,
    ) -> Self {
        Self {
            id: next_node_id(),
            name: None,
            template: None,
            x,
            y,
            width,
            height,
            command: None,
            args: Vec::new(),
            cwd: None,
            borderless: false,
            start_suspended: false,
        }
    }

    /// Sets the optional floating pane name and returns `self`.
    #[must_use]
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Sets the command and arguments for this floating pane and returns `self`.
    #[must_use]
    pub fn with_command(mut self, command: impl Into<String>, args: Vec<String>) -> Self {
        self.command = Some(command.into());
        self.args = args;
        self
    }

    /// Sets the working directory for this floating pane and returns `self`.
    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }
}

/// An element inside a `default_tab_template` or named `tab_template`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateElement {
    /// A static pane defined by the template (for example a status bar or header pane).
    Pane(PaneNode),
    /// The `children` placeholder where the tab's own panes are injected.
    Children,
}

/// A reusable tab template (`default_tab_template` or `tab_template name="..."`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabTemplate {
    /// Template name (empty for `default_tab_template`).
    pub name: String,
    /// Ordered child elements inside the template block.
    pub elements: Vec<TemplateElement>,
}

impl TabTemplate {
    /// Creates a named tab template containing a single `children` placeholder.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_layout_editor::{TabTemplate, TemplateElement};
    ///
    /// let tpl = TabTemplate::new("dev_tab");
    /// assert_eq!(tpl.name, "dev_tab");
    /// assert_eq!(tpl.elements, vec![TemplateElement::Children]);
    /// ```
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            elements: vec![TemplateElement::Children],
        }
    }

    /// Creates a `default_tab_template` containing a single `children` placeholder.
    #[must_use]
    pub fn default_template() -> Self {
        Self {
            name: String::new(),
            elements: vec![TemplateElement::Children],
        }
    }
}

/// A reusable pane template (`pane_template name="..."`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneTemplate {
    /// Template name referenced by panes.
    pub name: String,
    /// Optional command run by panes instantiated from this template.
    pub command: Option<String>,
    /// Arguments passed to `command`.
    pub args: Vec<String>,
    /// Optional working directory.
    pub cwd: Option<String>,
    /// Optional default size.
    pub size: Option<PaneSize>,
    /// Whether panes from this template are borderless.
    pub borderless: bool,
    /// Whether panes from this template start suspended.
    pub start_suspended: bool,
}

impl PaneTemplate {
    /// Creates a named pane template with default empty settings.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_layout_editor::PaneTemplate;
    ///
    /// let tpl = PaneTemplate::new("shell_pane").with_command("bash", vec!["-l".to_owned()]);
    /// assert_eq!(tpl.name, "shell_pane");
    /// assert_eq!(tpl.command.as_deref(), Some("bash"));
    /// ```
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            command: None,
            args: Vec::new(),
            cwd: None,
            size: None,
            borderless: false,
            start_suspended: false,
        }
    }

    /// Sets the command and arguments for this pane template and returns `self`.
    #[must_use]
    pub fn with_command(mut self, command: impl Into<String>, args: Vec<String>) -> Self {
        self.command = Some(command.into());
        self.args = args;
        self
    }

    /// Sets the working directory for this pane template and returns `self`.
    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }
}

/// A tab inside a [`LayoutDocument`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabNode {
    /// Unique identifier used by the visual editor.
    pub id: u64,
    /// Display name of the tab (`name="..."`).
    pub name: String,
    /// Optional named `tab_template` used to render this tab.
    pub template: Option<String>,
    /// Whether this tab is initially focused (`focus=true`).
    pub focus: bool,
    /// Optional working directory for this tab.
    pub cwd: Option<String>,
    /// Optional split direction applied directly on the tab node.
    pub split_direction: Option<SplitDirection>,
    /// Whether floating panes start hidden (`hide_floating_panes=true`).
    pub hide_floating_panes: bool,
    /// Root pane tree for this tab.
    pub root: PaneNode,
    /// Floating panes attached to this tab.
    pub floating_panes: Vec<FloatingPane>,
}

impl TabNode {
    /// Creates a new tab with the given name and a single default leaf pane.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_layout_editor::TabNode;
    ///
    /// let tab = TabNode::new("main");
    /// assert_eq!(tab.name, "main");
    /// assert!(tab.root.children.is_empty());
    /// ```
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: next_node_id(),
            name: name.into(),
            template: None,
            focus: false,
            cwd: None,
            split_direction: None,
            hide_floating_panes: false,
            root: PaneNode::leaf(),
            floating_panes: Vec::new(),
        }
    }
}

/// Complete authoring document representing a Zellij KDL layout and Ourio workspace layout.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LayoutDocument {
    /// Preserved top-level comments appearing before the `layout { ... }` block.
    pub leading_comments: Vec<String>,
    /// Preserved top-level comments appearing after the `layout { ... }` block.
    pub trailing_comments: Vec<String>,
    /// Optional layout-wide default working directory (`cwd "..."`).
    pub default_cwd: Option<String>,
    /// Optional layout-wide default command used by visual authoring defaults.
    pub default_command: Option<String>,
    /// Optional layout-wide default arguments paired with `default_command`.
    pub default_args: Vec<String>,
    /// Optional `default_tab_template` block.
    pub default_tab_template: Option<TabTemplate>,
    /// Named `tab_template` definitions.
    pub tab_templates: Vec<TabTemplate>,
    /// Named `pane_template` definitions.
    pub pane_templates: Vec<PaneTemplate>,
    /// Ordered tabs in this layout.
    pub tabs: Vec<TabNode>,
}

impl LayoutDocument {
    /// Creates an empty layout document.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_layout_editor::LayoutDocument;
    ///
    /// let doc = LayoutDocument::new();
    /// assert!(doc.tabs.is_empty());
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Finds a mutable reference to the tab with `tab_id`.
    pub fn tab_mut(&mut self, tab_id: u64) -> Option<&mut TabNode> {
        self.tabs.iter_mut().find(|tab| tab.id == tab_id)
    }

    /// Finds an immutable reference to the tab with `tab_id`.
    #[must_use]
    pub fn tab(&self, tab_id: u64) -> Option<&TabNode> {
        self.tabs.iter().find(|tab| tab.id == tab_id)
    }
}
