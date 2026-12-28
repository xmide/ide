//! What a manifest says of the roles of an agent, as the list of them takes it (decision-128).

use xm_plugin_api::{
    AgentRoleColours, AgentRoleEmptyTools, AgentRoleFormat, AgentRoleId, AgentRoleOwner,
    AgentRolesContribution,
};
use xm_workspace::{EmptyTools, RoleFormat, RoleId, RoleKeys, RoleRules};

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
        keys: RoleKeys {
            description: its.keys.description.clone(),
            tools: its.keys.tools.clone(),
            empty_tools: its.empty_tools.map(|it| match it {
                AgentRoleEmptyTools::All => EmptyTools::AllTools,
                AgentRoleEmptyTools::None => EmptyTools::NoTools,
            }),
            model: its.keys.model.clone(),
            colour: its.keys.colour.clone(),
            colours: match &its.colours {
                Some(AgentRoleColours::Names(names)) => names.clone(),
                Some(AgentRoleColours::Hex) | None => Vec::new(),
            },
        },
        new: its.new.clone().into_iter().collect(),
        path_separator: its.path_separator.clone(),
        endings: its.endings.clone(),
        is_user_first: its.first == AgentRoleOwner::User,
        session_option: its.session_option.clone(),
    }
}
