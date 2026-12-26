//! What a manifest says of the roles of an agent, as the list of them takes it (decision-128).

use xm_plugin_api::{AgentRoleFormat, AgentRoleId, AgentRoleOwner, AgentRolesContribution};
use xm_workspace::{RoleFormat, RoleId, RoleRules};

pub(crate) fn rules(its: &AgentRolesContribution) -> RoleRules {
    RoleRules {
        format: match its.format {
            AgentRoleFormat::Markdown => RoleFormat::Markdown,
            AgentRoleFormat::Toml => RoleFormat::Toml,
        },
        user: its.user.clone(),
        user_variable: its.user_variable.clone(),
        project: its.project.clone(),
        id: match its.id {
            AgentRoleId::Name => RoleId::Name,
            AgentRoleId::Path => RoleId::Path,
            AgentRoleId::NameOrPath => RoleId::NameOrPath,
        },
        name_key: its.keys.name.clone(),
        instructions_key: its.keys.instructions.clone(),
        new: its.new.clone().into_iter().collect(),
        path_separator: its.path_separator.clone(),
        endings: its.endings.clone(),
        is_user_first: its.first == AgentRoleOwner::User,
    }
}
