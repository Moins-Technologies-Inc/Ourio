//! Default Ourio + Zellij + Atuin stack launcher with plain-shell recovery
//! and zero silent migration of pre-existing user configuration.

pub mod config;
pub mod paths;
pub mod plan;

pub use config::{
    StackConfig, StackError, StackMode, StackSection, load_stack_config,
    load_stack_config_or_default, parse_stack_config,
};
pub use paths::{
    ATUIN_DEFAULT_CONFIG, FISH_ATUIN_HOOK, ManagedPaths, STACK_DEFAULT_CONFIG,
    ZELLIJ_DEFAULT_CONFIG, materialize_defaults, resolve_ourio_config_dir,
};
pub use plan::{
    BinaryProbe, EffectiveStackMode, LaunchEnv, LaunchPlan, PathBinaryProbe,
    StackWarning, fallback_plain_plan, resolve_launch_plan,
};
