//! The plugin-facing API of xmide: what a plugin declares about itself, the WIT interfaces it
//! implements, and (behind the `guest` feature) the Rust bindings to write one.
//!
//! Every plugin is a folder with an `xmide-plugin.toml` [`Manifest`] next to its WebAssembly
//! component, which implements the `plugin` world of the WIT package in this crate's `wit/`
//! folder. See `backlog/decisions` for both and the rules for changing them.

#[cfg(any(feature = "guest", test))]
mod collect;
#[cfg(feature = "guest")]
pub mod guest;
mod manifest;

/// Exports a type implementing [`guest::Plugin`] as the plugin of this component. Use it once,
/// in the plugin crate's `lib.rs`: `xm_plugin_api::export_plugin!(MyPlugin);`
#[cfg(feature = "guest")]
pub use guest::bindings::export_plugin;
pub use manifest::{
    API_VERSION, ATTACH_VARIABLES, AgentAdapterContribution, AgentContribution, AgentHowToInstall,
    AgentInstructionsContribution, AgentLeaveOut, AgentMcpJsonContribution,
    AgentProjectCommandsContribution, AgentProjectRulesContribution, AgentProviderContribution,
    AgentProviderVariables, AgentRoleColours, AgentRoleEmptyTools, AgentRoleFormat, AgentRoleId,
    AgentRoleKeys, AgentRoleOwner, AgentRolesContribution, AgentSkillsContribution,
    AgentSkillsFirst, AgentUpdatesContribution, AgentUserVariables, AttachFields,
    CONFIGURATION_VARIABLES, Capability, CommandContribution, DebugAdapterContribution,
    DebugConfiguration, DebugRequest, DebuggerContribution, EditorContribution, EditorPriority,
    ExcludesContribution, GrammarContribution, ICONS, LanguageContribution,
    LanguageServerContribution, LaunchFields, MANIFEST_FILE, MAX_VIEW_BUTTONS, Manifest,
    ManifestError, PROBLEM_PARTS, ProblemSeverity, ProblemsContribution, ProfileMeasure,
    ProfilerContribution, ProjectContribution, ScmAction, ScmActionOn, ScmContribution, ScmName,
    SettingContribution, SettingKind, SettingValue, SuggestionsContribution, ViewButton,
    ViewContribution, ViewLocation,
};
