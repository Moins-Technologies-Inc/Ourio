//! Schema descriptors for Atuin, Automation, OuroWarden, Recording, and Links sections.

use super::{
    ApplyScope, BREADCRUMB_ATUIN, BREADCRUMB_AUTOMATION, BREADCRUMB_LINKS,
    BREADCRUMB_OUROWARDEN, BREADCRUMB_RECORDING, Constraint, DescSpec, SecurityImpact,
    SettingValue, ValueType, enum_vec,
};

pub(super) fn descriptors() -> Vec<DescSpec> {
    let mut specs = atuin_descriptors();
    specs.extend(automation_descriptors());
    specs.extend(ourowarden_and_recording_descriptors());
    specs.extend(links_descriptors());
    specs
}

fn atuin_descriptors() -> Vec<DescSpec> {
    let history_scopes = enum_vec(&["workspace", "combined", "global", "session"]);
    let query_backends = enum_vec(&["sqlite", "cli", "daemon"]);
    vec![
        DescSpec {
            key: "terminal.ourio.atuin.enabled",
            breadcrumb: BREADCRUMB_ATUIN,
            value_type: ValueType::Bool,
            default_value: SettingValue::Bool(true),
            constraint: Constraint::None,
            description: "Enable Atuin shell history integration.",
            sensitive: false,
            apply_scope: ApplyScope::NextSession,
            security_impact: SecurityImpact::None,
        },
        DescSpec {
            key: "terminal.ourio.atuin.local_only_lock",
            breadcrumb: BREADCRUMB_ATUIN,
            value_type: ValueType::Bool,
            default_value: SettingValue::Bool(true),
            constraint: Constraint::None,
            description: "Enforce OD-5 local-only history policy preventing remote sync.",
            sensitive: false,
            apply_scope: ApplyScope::Live,
            security_impact: SecurityImpact::Elevated,
        },
        DescSpec {
            key: "terminal.ourio.atuin.auto_sync",
            breadcrumb: BREADCRUMB_ATUIN,
            value_type: ValueType::Bool,
            default_value: SettingValue::Bool(false),
            constraint: Constraint::None,
            description: "Enable Atuin automatic remote synchronization (blocked when local_only_lock is true).",
            sensitive: false,
            apply_scope: ApplyScope::NextSession,
            security_impact: SecurityImpact::Elevated,
        },
        DescSpec {
            key: "terminal.ourio.atuin.update_check",
            breadcrumb: BREADCRUMB_ATUIN,
            value_type: ValueType::Bool,
            default_value: SettingValue::Bool(false),
            constraint: Constraint::None,
            description: "Allow Atuin to check upstream servers for updates.",
            sensitive: false,
            apply_scope: ApplyScope::NextSession,
            security_impact: SecurityImpact::Low,
        },
        DescSpec {
            key: "terminal.ourio.atuin.secrets_filter",
            breadcrumb: BREADCRUMB_ATUIN,
            value_type: ValueType::Bool,
            default_value: SettingValue::Bool(true),
            constraint: Constraint::None,
            description: "Filter likely secrets from recorded shell history.",
            sensitive: false,
            // Q6: stored only; wired later together with a confirmation path.
            apply_scope: ApplyScope::NextSession,
            security_impact: SecurityImpact::Elevated,
        },
        DescSpec {
            key: "terminal.ourio.atuin.disable_up_arrow",
            breadcrumb: BREADCRUMB_ATUIN,
            value_type: ValueType::Bool,
            default_value: SettingValue::Bool(true),
            constraint: Constraint::None,
            description: "Disable Atuin interception of the shell up-arrow key.",
            sensitive: false,
            apply_scope: ApplyScope::NextSession,
            security_impact: SecurityImpact::None,
        },
        DescSpec {
            key: "terminal.ourio.atuin.history_scope",
            breadcrumb: BREADCRUMB_ATUIN,
            value_type: ValueType::Enum(history_scopes.clone()),
            default_value: SettingValue::String("workspace".to_owned()),
            constraint: Constraint::OneOf(history_scopes),
            description: "Default Atuin history lookup scope (workspace, combined, global, or session).",
            sensitive: false,
            apply_scope: ApplyScope::Live,
            security_impact: SecurityImpact::None,
        },
        DescSpec {
            key: "terminal.ourio.atuin.sidecar_correlation",
            breadcrumb: BREADCRUMB_ATUIN,
            value_type: ValueType::Bool,
            default_value: SettingValue::Bool(true),
            constraint: Constraint::None,
            description: "Correlate Atuin command history with Ourio workspace sidecar metadata.",
            sensitive: false,
            apply_scope: ApplyScope::Live,
            security_impact: SecurityImpact::None,
        },
        DescSpec {
            key: "terminal.ourio.atuin.output_enabled",
            breadcrumb: BREADCRUMB_ATUIN,
            value_type: ValueType::Bool,
            default_value: SettingValue::Bool(false),
            constraint: Constraint::None,
            description: "Enable Atuin command output capture (opt-in).",
            sensitive: false,
            apply_scope: ApplyScope::NextSession,
            security_impact: SecurityImpact::Low,
        },
        DescSpec {
            key: "terminal.ourio.atuin.threads_enabled",
            breadcrumb: BREADCRUMB_ATUIN,
            value_type: ValueType::Bool,
            default_value: SettingValue::Bool(false),
            constraint: Constraint::None,
            description: "Enable Atuin command thread grouping (opt-in).",
            sensitive: false,
            apply_scope: ApplyScope::NextSession,
            security_impact: SecurityImpact::None,
        },
        DescSpec {
            key: "terminal.ourio.atuin.sync_address",
            breadcrumb: BREADCRUMB_ATUIN,
            value_type: ValueType::OptionalString,
            default_value: SettingValue::OptionalString(None),
            constraint: Constraint::None,
            description: "Optional remote Atuin sync server address (ignored while local_only_lock is true).",
            sensitive: false,
            apply_scope: ApplyScope::Live,
            security_impact: SecurityImpact::Low,
        },
        DescSpec {
            key: "terminal.ourio.atuin.query_backend",
            breadcrumb: BREADCRUMB_ATUIN,
            value_type: ValueType::Enum(query_backends.clone()),
            default_value: SettingValue::String("sqlite".to_owned()),
            constraint: Constraint::OneOf(query_backends),
            description: "Backend used to query Atuin command history (sqlite, cli, or daemon).",
            sensitive: false,
            apply_scope: ApplyScope::NextSession,
            security_impact: SecurityImpact::None,
        },
        DescSpec {
            key: "terminal.ourio.atuin.sync_token",
            breadcrumb: BREADCRUMB_ATUIN,
            value_type: ValueType::OptionalString,
            default_value: SettingValue::OptionalString(None),
            constraint: Constraint::None,
            description: "Optional Atuin sync credential token (always redacted in exports).",
            sensitive: true,
            apply_scope: ApplyScope::Live,
            security_impact: SecurityImpact::Elevated,
        },
    ]
}

fn automation_descriptors() -> Vec<DescSpec> {
    vec![
        DescSpec {
            key: "terminal.ourio.automation.enabled",
            breadcrumb: BREADCRUMB_AUTOMATION,
            value_type: ValueType::Bool,
            default_value: SettingValue::Bool(false),
            constraint: Constraint::None,
            description: "Enable Ourio automation IPC endpoint (OD-8 fail-closed default: false).",
            sensitive: false,
            apply_scope: ApplyScope::NextSession,
            security_impact: SecurityImpact::Elevated,
        },
        DescSpec {
            key: "terminal.ourio.automation.allow_control",
            breadcrumb: BREADCRUMB_AUTOMATION,
            value_type: ValueType::Bool,
            default_value: SettingValue::Bool(false),
            constraint: Constraint::None,
            description: "Allow mutating control commands over automation IPC (requires enabled = true).",
            sensitive: false,
            apply_scope: ApplyScope::NextSession,
            security_impact: SecurityImpact::Elevated,
        },
        DescSpec {
            key: "terminal.ourio.automation.max_frame_bytes",
            breadcrumb: BREADCRUMB_AUTOMATION,
            value_type: ValueType::Integer,
            default_value: SettingValue::Integer(65_536),
            constraint: Constraint::IntRange {
                min: 1_024,
                max: 16_777_216,
            },
            description: "Maximum allowed automation IPC frame size in bytes.",
            sensitive: false,
            apply_scope: ApplyScope::NextSession,
            security_impact: SecurityImpact::Low,
        },
        DescSpec {
            key: "terminal.ourio.automation.io_timeout_ms",
            breadcrumb: BREADCRUMB_AUTOMATION,
            value_type: ValueType::Integer,
            default_value: SettingValue::Integer(5_000),
            constraint: Constraint::IntRange {
                min: 100,
                max: 300_000,
            },
            description: "Automation IPC I/O timeout in milliseconds.",
            sensitive: false,
            apply_scope: ApplyScope::Live,
            security_impact: SecurityImpact::Low,
        },
        DescSpec {
            key: "terminal.ourio.automation.max_connections",
            breadcrumb: BREADCRUMB_AUTOMATION,
            value_type: ValueType::Integer,
            default_value: SettingValue::Integer(16),
            constraint: Constraint::IntRange { min: 1, max: 256 },
            description: "Maximum concurrent automation IPC client connections.",
            sensitive: false,
            apply_scope: ApplyScope::NextSession,
            security_impact: SecurityImpact::Low,
        },
    ]
}

fn ourowarden_and_recording_descriptors() -> Vec<DescSpec> {
    vec![
        DescSpec {
            key: "terminal.ourio.ourowarden.ipc_enabled",
            breadcrumb: BREADCRUMB_OUROWARDEN,
            value_type: ValueType::Bool,
            default_value: SettingValue::Bool(false),
            constraint: Constraint::None,
            description: "Enable OuroWarden security IPC bridge (fail-closed default: false).",
            sensitive: false,
            apply_scope: ApplyScope::NextSession,
            security_impact: SecurityImpact::Elevated,
        },
        DescSpec {
            key: "terminal.ourio.recording.enabled",
            breadcrumb: BREADCRUMB_RECORDING,
            value_type: ValueType::Bool,
            default_value: SettingValue::Bool(false),
            constraint: Constraint::None,
            description: "Enable terminal session recording (fail-closed default: false).",
            sensitive: false,
            apply_scope: ApplyScope::Live,
            security_impact: SecurityImpact::Low,
        },
    ]
}

fn links_descriptors() -> Vec<DescSpec> {
    vec![
        DescSpec {
            key: "terminal.ourio.links.enable_ourio_scheme",
            breadcrumb: BREADCRUMB_LINKS,
            value_type: ValueType::Bool,
            default_value: SettingValue::Bool(true),
            constraint: Constraint::None,
            description: "Enable handling of the ourio:// URI scheme.",
            sensitive: false,
            apply_scope: ApplyScope::Live,
            security_impact: SecurityImpact::Low,
        },
        DescSpec {
            key: "terminal.ourio.links.enable_rio_compat_scheme",
            breadcrumb: BREADCRUMB_LINKS,
            value_type: ValueType::Bool,
            default_value: SettingValue::Bool(false),
            constraint: Constraint::None,
            description: "Enable legacy compatibility handling for the rio:// URI scheme.",
            sensitive: false,
            apply_scope: ApplyScope::Live,
            security_impact: SecurityImpact::Low,
        },
        DescSpec {
            key: "terminal.ourio.links.max_uri_bytes",
            breadcrumb: BREADCRUMB_LINKS,
            value_type: ValueType::Integer,
            default_value: SettingValue::Integer(512),
            constraint: Constraint::IntRange {
                min: 256,
                max: 65_536,
            },
            description: "Maximum accepted URI length in bytes for link handlers.",
            sensitive: false,
            apply_scope: ApplyScope::Live,
            security_impact: SecurityImpact::Low,
        },
    ]
}
