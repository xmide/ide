//! What a manifest says of the roles of an agent, and of its skills, as the lists of them take it
//! (decision-128 and decision-153).

use xm_plugin_api::{
    AgentRoleColours, AgentRoleEmptyTools, AgentRoleFormat, AgentRoleId, AgentRoleOwner,
    AgentRolesContribution, AgentSkillsContribution, AgentSkillsFirst, AgentUserVariables,
};
use xm_workspace::{
    EmptyTools, RoleFormat, RoleId, RoleKeys, RoleRules, SkillFirst, SkillRules, UserVariables,
};

fn id(its: AgentRoleId) -> RoleId {
    match its {
        AgentRoleId::Name => RoleId::Name,
        AgentRoleId::Path => RoleId::Path,
        AgentRoleId::NameOrPath => RoleId::NameOrPath,
    }
}

/// What moves those of the user, of which this is the `first`.
pub(crate) fn variables(first: Option<&String>, its: Option<&AgentUserVariables>) -> UserVariables {
    match (its, first) {
        (Some(AgentUserVariables::First(name)), Some(first)) => UserVariables::beside(first, name),
        (Some(AgentUserVariables::Folders(all)), _) => UserVariables::new(all.clone()),
        _ => UserVariables::default(),
    }
}

pub(crate) fn skill_rules(its: &AgentSkillsContribution) -> SkillRules {
    SkillRules {
        user: its.user.clone(),
        user_variables: variables(its.user.first(), its.user_variables.as_ref()),
        project: its.project.clone(),
        id: id(its.id),
        first: its.first.map(|it| match it {
            AgentSkillsFirst::User => SkillFirst::User,
            AgentSkillsFirst::Project => SkillFirst::Project,
            AgentSkillsFirst::Both => SkillFirst::Both,
        }),
        is_order_known: its.is_order_known,
        others: its.others.clone(),
        command: its.command.clone(),
    }
}

pub(crate) fn rules(its: &AgentRolesContribution) -> RoleRules {
    RoleRules {
        format: match its.format {
            AgentRoleFormat::Markdown => RoleFormat::Markdown,
            AgentRoleFormat::Toml => RoleFormat::Toml,
        },
        user: its.user.clone(),
        user_variables: variables(its.user.as_ref(), its.user_variables.as_ref()),
        project: its.project.clone(),
        has_subfolders: its.subfolders,
        id: id(its.id),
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
