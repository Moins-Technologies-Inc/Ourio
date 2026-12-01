//! Fail-closed capability gating for `ourio-mcp`.

/// Capability tier required to invoke a specific MCP tool.
///
/// # Examples
///
/// ```
/// use ourio_mcp::ToolCapability;
///
/// assert_eq!(ToolCapability::Observe.as_str(), "observe");
/// assert_eq!(ToolCapability::Control.as_str(), "control");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolCapability {
    /// Read-only observation tools (always enabled by default).
    Observe,
    /// Layout and navigation control tools (`--enable-control`).
    Control,
    /// Raw text/keystroke injection (`--enable-send-input`).
    SendInput,
    /// Command execution in a terminal pane (`--enable-run-command`).
    RunCommand,
}

impl ToolCapability {
    /// Returns the canonical snake_case capability name for structured error reporting.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_mcp::ToolCapability;
    ///
    /// assert_eq!(ToolCapability::SendInput.as_str(), "send_input");
    /// assert_eq!(ToolCapability::RunCommand.as_str(), "run_command");
    /// ```
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Observe => "observe",
            Self::Control => "control",
            Self::SendInput => "send_input",
            Self::RunCommand => "run_command",
        }
    }
}

/// Explicit opt-in capability configuration for [`crate::McpServer`].
///
/// Defaults to fail-closed read-only observation: all mutating capabilities are `false`.
///
/// # Examples
///
/// ```
/// use ourio_mcp::{McpCapabilities, ToolCapability};
///
/// let caps = McpCapabilities::default();
/// assert!(caps.allows(ToolCapability::Observe));
/// assert!(!caps.allows(ToolCapability::Control));
/// assert!(!caps.allows(ToolCapability::SendInput));
/// assert!(!caps.allows(ToolCapability::RunCommand));
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct McpCapabilities {
    /// Enables layout and focus control tools (`ourio_open_workspace`, `ourio_switch_workspace`,
    /// `ourio_new_tab`, `ourio_split_pane`, `ourio_focus_pane`).
    pub control: bool,
    /// Enables raw input injection (`ourio_send_input`).
    pub send_input: bool,
    /// Enables command execution (`ourio_run_command`).
    pub run_command: bool,
}

impl McpCapabilities {
    /// Returns the default fail-closed read-only capability set.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_mcp::McpCapabilities;
    ///
    /// assert_eq!(McpCapabilities::read_only(), McpCapabilities::default());
    /// ```
    #[must_use]
    pub const fn read_only() -> Self {
        Self {
            control: false,
            send_input: false,
            run_command: false,
        }
    }

    /// Returns a capability set with all control, input, and command execution tools enabled.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_mcp::{McpCapabilities, ToolCapability};
    ///
    /// let caps = McpCapabilities::all();
    /// assert!(caps.allows(ToolCapability::Control));
    /// assert!(caps.allows(ToolCapability::SendInput));
    /// assert!(caps.allows(ToolCapability::RunCommand));
    /// ```
    #[must_use]
    pub const fn all() -> Self {
        Self {
            control: true,
            send_input: true,
            run_command: true,
        }
    }

    /// Returns `true` if `required` is granted by this capability configuration.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_mcp::{McpCapabilities, ToolCapability};
    ///
    /// let caps = McpCapabilities { control: true, ..McpCapabilities::read_only() };
    /// assert!(caps.allows(ToolCapability::Control));
    /// assert!(!caps.allows(ToolCapability::SendInput));
    /// ```
    #[must_use]
    pub const fn allows(&self, required: ToolCapability) -> bool {
        match required {
            ToolCapability::Observe => true,
            ToolCapability::Control => self.control,
            ToolCapability::SendInput => self.send_input,
            ToolCapability::RunCommand => self.run_command,
        }
    }

    /// Returns `true` if any mutating capability is enabled.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_mcp::McpCapabilities;
    ///
    /// assert!(!McpCapabilities::read_only().any_control_enabled());
    /// assert!(McpCapabilities::all().any_control_enabled());
    /// ```
    #[must_use]
    pub const fn any_control_enabled(&self) -> bool {
        self.control || self.send_input || self.run_command
    }
}
