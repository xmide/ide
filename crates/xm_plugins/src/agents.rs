//! The coding agents of plugins, declared to the workspace (decision-122).

use std::path::Path;

use gpui::App;
use xm_plugin_api::{
    AgentContribution, AgentProjectCommandsContribution, AgentProjectRulesContribution,
    AgentProviderContribution, AgentProviderVariables, Manifest,
};
use xm_plugin_host::PluginIcon;
use xm_workspace::{
    AgentKey, Agents, DeclaredAdapter, DeclaredAgent, DeclaredInterface, HowToInstall,
    InstructionRules, KindVariables, LeaveOut, McpJsonRules, OwnerIcon, ProjectCommands,
    ProjectRules, ProviderKind, ProviderVariables, UpdateRules,
};

use crate::render_image;

fn key(plugin_id: &str, agent_id: &str) -> AgentKey {
    AgentKey {
        owner: plugin_id.into(),
        id: agent_id.into(),
    }
}

/// Declares the agents of a plugin in `folder` that was just activated. They are only looked
/// for on this machine if something needs to know.
pub(crate) fn register(manifest: &Manifest, folder: &Path, cx: &mut App) {
    if manifest.agents.is_empty() {
        return;
    }
    let declared = |agent: &AgentContribution| {
        let program = agent.program_path(folder);
        DeclaredAgent {
            key: key(&manifest.id, &agent.id),
            owner_name: manifest.name.clone().into(),
            name: agent.name.clone().into(),
            program: program.to_string_lossy().into_owned(),
            args: agent.args.clone(),
            env: agent.env.clone(),
            roles: agent.roles.as_ref().map(crate::agent_roles::rules),
            instructions: agent.instructions.as_ref().map(|its| InstructionRules {
                reads_first: its.reads_first,
                user: its.user.clone(),
                user_fallback: its.user_fallback.clone(),
                user_variables: crate::agent_roles::variables(
                    its.user.first(),
                    its.user_variables.as_ref(),
                ),
                project: its.project.clone(),
                project_fallback: its.project_fallback.clone(),
            }),
            skills: agent.skills.as_ref().map(crate::agent_roles::skill_rules),
            connector_sign_in: agent.connector_sign_in,
            takes_connectors: agent.takes_connectors,
            reads_mcp_json: agent.reads_mcp_json,
            mcp_json: agent.mcp_json.as_ref().map(|its| McpJsonRules {
                above: its.above,
                own_yes: its.own_yes,
                leave_out: its.leave_out.as_ref().map(|its| LeaveOut {
                    meta: its.meta.clone(),
                    by: its.by.clone(),
                    from: its.from.clone(),
                }),
            }),
            project_commands: agent.project_commands.iter().map(commands).collect(),
            project_rules: agent.project_rules.iter().map(rules).collect(),
            provider: agent.provider.as_ref().map(variables),
            unasked: agent.unasked.clone(),
            updates: agent.updates.as_ref().map(|its| UpdateRules {
                package: its.npm.clone(),
                channel: its.channel.clone(),
                run: its.run.clone(),
                blocked_by: its.blocked_by.clone(),
            }),
            install: agent.install.clone(),
            install_brings: agent.install_brings.clone(),
            how_to_install: agent.how_to_install.as_ref().map(|its| HowToInstall {
                says: its.says.clone(),
                page: its.page.clone(),
            }),
            adapter: agent.adapter.as_ref().map(|adapter| DeclaredAdapter {
                program: adapter.program_path(folder).to_string_lossy().into_owned(),
                args: adapter.args.clone(),
                env: adapter.env.clone(),
                command_env: adapter.command_env.clone(),
                install: adapter.install.clone(),
                install_brings: adapter.install_brings.clone(),
            }),
            own_interface: agent.own_interface.as_ref().map(|its| {
                let program = its.program_path(folder);
                DeclaredInterface {
                    program: program.map(|it| it.to_string_lossy().into_owned()),
                    args: its.args.clone(),
                    resume: its.resume.clone(),
                }
            }),
        }
    };
    Agents::global(cx).update(cx, |agents, cx| {
        for agent in &manifest.agents {
            agents.register(declared(agent), cx);
        }
    });
}

fn commands(its: &AgentProjectCommandsContribution) -> ProjectCommands {
    ProjectCommands {
        file: its.file.clone(),
        commands: its.commands.clone(),
        variables: its.variables.clone(),
        without_asking: its.without_asking.clone(),
        repository: its.repository,
    }
}

fn rules(its: &AgentProjectRulesContribution) -> ProjectRules {
    ProjectRules {
        file: its.file.clone(),
        rules: its.rules.clone(),
        repository: its.repository,
    }
}

fn variables(its: &AgentProviderContribution) -> ProviderVariables {
    let of = |its: &AgentProviderVariables| KindVariables {
        address: its.address.clone(),
        key: its.key.clone(),
        bearer_key: its.bearer_key.clone(),
        model: its.model.clone(),
        env: its.env.clone(),
    };
    // As the ways of a provider are gone through.
    let all = [
        (ProviderKind::Anthropic, &its.anthropic),
        (ProviderKind::OpenAi, &its.openai_responses),
        (ProviderKind::OpenAiChat, &its.openai_chat),
    ];
    let kinds = all
        .into_iter()
        .filter_map(|(kind, its)| Some((kind, of(its.as_ref()?))));
    ProviderVariables {
        kinds: kinds.collect(),
        without: its.without.clone(),
    }
}

/// Gives the agents of a plugin their icons, by the agent's id.
pub(crate) fn set_icons(plugin_id: &str, icons: Vec<(String, PluginIcon)>, cx: &mut App) {
    Agents::global(cx).update(cx, |agents, cx| {
        for (id, icon) in icons {
            let icon = OwnerIcon {
                light: render_image(icon.light),
                dark: render_image(icon.dark),
            };
            agents.set_icon(key(plugin_id, &id), icon, cx);
        }
    });
}

/// Says whether plugins are being loaded, which may have agents.
pub(crate) fn set_loading(are_loading: bool, cx: &mut App) {
    Agents::global(cx).update(cx, |it, cx| it.set_plugins_loading(are_loading, cx));
}

/// Takes out the agents of a plugin that is unloaded.
pub(crate) fn unregister(manifest: &Manifest, cx: &mut App) {
    if !manifest.agents.is_empty() {
        Agents::global(cx).update(cx, |agents, cx| agents.unregister_owner(&manifest.id, cx));
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use gpui::{BorrowAppContext, TestAppContext};
    use xm_actions::{ActionRegistry, Keymap};
    use xm_plugin_api::MANIFEST_FILE;
    use xm_plugin_host::{IconImage, PluginEvent};

    use xm_workspace::UserVariables;

    use super::*;
    use crate::Plugins;

    #[gpui::test]
    fn the_agents_of_a_plugin_are_there_with_their_icons_while_it_is_active(
        cx: &mut TestAppContext,
    ) {
        let manifest = r#"
            name = "Agents"
            version = "1.0.0"
            api_version = "0.1"
            capabilities = ["process"]

            [[contributes.agents]]
            id = "claude"
            name = "Claude Agent"
            icon = "claude.svg"
            program = "claude"
            install = "get claude"

            [contributes.agents.adapter]
            program = "bin/claude-acp"
            args = ["--quiet"]
            env = { LOG = "1" }
            command-env = "CLAUDE"

            [contributes.agents.roles]
            format = "markdown"
            user = ".claude/agents"
            subfolders = false
            id = "name-or-path"
            first = "user"
            session-option = "agent"
            keys = { name = "title", tools = "tools" }
            empty-tools = "all"

            [contributes.agents.instructions]
            user = [".claude/A.md"]
            user-fallback = [".claude/B.md"]
            user-variable = "CLAUDE_HOME"
            project = ["C.md"]
            project-fallback = ["D.md"]

            [contributes.agents.skills]
            user = [".claude/skills"]
            user-variable = { "~" = "ALL_HOME" }
            project = [".claude/skills", ".all/skills"]
            id = "name-or-path"
            first = "user"
            order-known = false
            others = "every folder with a dot"
            command = "/{id}"

            [contributes.agents.updates]
            npm = "@acme/claude"
            channel = "stable"
            run = ["update"]
            blocked-by = "NO_UPDATES"

            [[contributes.agents]]
            id = "opencode"
            name = "OpenCode"
            program = "opencode"
            args = ["acp"]
            terminal = ["bin/open", "chat"]
            terminal-resume = ["chat", "{id}"]
            connector-sign-in = false
            takes-connectors = false
            reads-mcp-json = true

            [contributes.agents.mcp-json]
            above = true
            leave-out = { meta = ["a", "b"], by = "open", from = "1.2.3" }

            [[contributes.agents.project-commands]]
            file = "a.json"
            commands = ["hooks.*"]
            variables = ["env.*"]
            without-asking = { mode = ["never"] }
            repository = true

            [[contributes.agents.project-rules]]
            file = "b.json"
            rules = ["allow.*"]
            repository = true

            [contributes.agents.provider]
            without = ["OPEN_HEADERS"]

            [contributes.agents.provider.openai-chat]
            address = "OPEN_URL"
            key = "OPEN_KEY"
            bearer-key = "OPEN_TOKEN"
            model = "OPEN_MODEL"
            env = { OPEN_TYPE = "openai" }

            [contributes.agents.provider.anthropic]
            address = "OPEN_HOST"
            key = "OPEN_KEY"

            [contributes.agents.instructions]
            reads = "first"
            project = ["C.md", "D.md"]
        "#;
        cx.update(|cx| {
            xm_theme::init(cx);
            cx.set_global(ActionRegistry::new());
            cx.set_global(Keymap::new());
            cx.set_global(Plugins::default());
        });
        let apply = |event, cx: &mut TestAppContext| {
            cx.update(|cx| cx.update_global::<Plugins, _>(|plugins, cx| plugins.apply(event, cx)));
        };
        let load = |id: &str, cx: &mut TestAppContext| {
            let image = IconImage {
                size: 1,
                rgba: vec![255, 0, 0, 255],
            };
            let icon = PluginIcon {
                light: image.clone(),
                dark: image,
            };
            let plugin_id = id.to_owned();
            let icons = vec![("claude".into(), icon)];
            apply(PluginEvent::AgentIcons { plugin_id, icons }, cx);
            let manifest = Manifest::parse(&format!("id = \"{id}\"\n{manifest}")).unwrap();
            let activated = PluginEvent::Activated {
                manifest: Box::new(manifest),
                folder: PathBuf::from("/plugins").join(id),
                icon: None,
            };
            apply(activated, cx);
        };
        load("acme.agents", cx);
        load("other.agents", cx);

        let agents = cx.update(Agents::global);
        agents.read_with(cx, |agents, _| {
            let keys: Vec<_> = agents.agents().map(|it| it.key.clone()).collect();
            let [ours, open, theirs, _] = &keys[..] else {
                panic!("{keys:?}");
            };
            // The same agent of two plugins is two.
            assert_eq!(ours, &key("acme.agents", "claude"));
            assert_eq!(theirs, &key("other.agents", "claude"));
            assert!(agents.icon(ours).is_some() && agents.icon(theirs).is_some());
            assert!(agents.icon(open).is_none());

            let claude = agents.agent(ours).unwrap();
            assert_eq!(claude.name, "Claude Agent");
            assert_eq!(claude.owner_name, "Agents");
            assert_eq!(claude.program, "claude");
            assert_eq!(claude.install.as_deref(), Some("get claude"));
            let adapter = claude.adapter.as_ref().unwrap();
            assert_eq!(adapter.program, "/plugins/acme.agents/bin/claude-acp");
            assert_eq!(adapter.args, ["--quiet"]);
            assert_eq!(adapter.env["LOG"], "1");
            assert_eq!(adapter.command_env, "CLAUDE");
            // Its folders are not of the plugin, and here nobody said where the user's are.
            assert!(agents.surroundings().is_none());
            let roles = claude.roles.as_ref().unwrap();
            assert_eq!(roles.user.as_deref(), Some(".claude/agents"));
            assert_eq!(roles.endings, [".md"]);
            assert_eq!(roles.name_key.as_deref(), Some("title"));
            assert!(roles.is_user_first && !roles.has_subfolders);
            assert_eq!(roles.session_option.as_deref(), Some("agent"));
            let all = Some(xm_workspace::EmptyTools::AllTools);
            assert_eq!(roles.keys.empty_tools, all);
            let its = claude.instructions.as_ref().unwrap();
            assert!(!its.reads_first);
            assert_eq!(its.user, [".claude/A.md"]);
            assert_eq!(its.user_fallback, [".claude/B.md"]);
            let home = UserVariables::beside(".claude/A.md", "CLAUDE_HOME");
            assert_eq!(its.user_variables, home);
            assert_eq!(its.project, ["C.md"]);
            assert_eq!(its.project_fallback, ["D.md"]);
            let its = xm_workspace::SkillRules {
                user: vec![".claude/skills".into()],
                user_variables: UserVariables::new([("~".into(), "ALL_HOME".into())]),
                project: vec![".claude/skills".into(), ".all/skills".into()],
                id: xm_workspace::RoleId::NameOrPath,
                first: Some(xm_workspace::SkillFirst::User),
                is_order_known: false,
                others: Some("every folder with a dot".into()),
                command: Some("/{id}".into()),
            };
            assert_eq!(claude.skills, Some(its));
            let open = agents.agent(open).unwrap();
            assert_eq!(open.args, ["acp"]);
            assert_eq!(open.connector_sign_in, Some(false));
            assert_eq!(claude.connector_sign_in, None);
            assert_eq!(open.takes_connectors, Some(false));
            assert_eq!(claude.takes_connectors, None);
            assert_eq!(open.reads_mcp_json, Some(true));
            let leave_out = LeaveOut {
                meta: vec!["a".into(), "b".into()],
                by: "open".into(),
                from: "1.2.3".into(),
            };
            let rules = McpJsonRules {
                above: true,
                own_yes: false,
                leave_out: Some(leave_out),
            };
            assert_eq!(open.mcp_json, Some(rules));
            assert_eq!(claude.mcp_json, None);
            let commands = ProjectCommands {
                file: "a.json".into(),
                commands: vec!["hooks.*".into()],
                variables: vec!["env.*".into()],
                without_asking: [("mode".into(), vec!["never".into()])].into(),
                repository: true,
            };
            assert_eq!(open.project_commands, [commands]);
            let its = ProjectRules {
                file: "b.json".into(),
                rules: vec!["allow.*".into()],
                repository: true,
            };
            assert_eq!(open.project_rules, [its]);
            assert!(claude.project_commands.is_empty() && claude.project_rules.is_empty());
            assert_eq!(claude.reads_mcp_json, None);
            assert_eq!(claude.provider, None);
            let its = open.provider.as_ref().unwrap();
            assert_eq!(its.without, ["OPEN_HEADERS"]);
            let kinds: Vec<_> = its.kinds.iter().map(|it| (it.0, &*it.1.address)).collect();
            let anthropic = (ProviderKind::Anthropic, "OPEN_HOST");
            assert_eq!(kinds, [anthropic, (ProviderKind::OpenAiChat, "OPEN_URL")]);
            let older = &its.kinds[1].1;
            assert_eq!(older.key, "OPEN_KEY");
            assert_eq!(older.bearer_key.as_deref(), Some("OPEN_TOKEN"));
            assert_eq!(older.model.as_deref(), Some("OPEN_MODEL"));
            assert_eq!(older.env["OPEN_TYPE"], "openai");
            let its = UpdateRules {
                package: "@acme/claude".into(),
                channel: "stable".into(),
                run: vec!["update".into()],
                blocked_by: Some("NO_UPDATES".into()),
            };
            assert_eq!((&claude.updates, &open.updates), (&Some(its), &None));
            assert!(open.instructions.as_ref().unwrap().reads_first);
            assert!(open.skills.is_none());
            assert!(open.adapter.is_none());
            let its = open.own_interface.as_ref().unwrap();
            assert_eq!(its.resume.as_ref().unwrap(), &["chat", "{id}"]);
            assert_eq!(
                its.program.as_deref(),
                Some("/plugins/acme.agents/bin/open")
            );
            assert_eq!(its.args, ["chat"]);
            let command = Some(DeclaredInterface::default());
            assert_eq!(claude.own_interface, command);

            // Nobody needed to know, so nothing was run.
            assert!(!agents.is_looking());
            assert_eq!(agents.path(), None);
            assert_eq!(agents.installed(ours), None);
        });

        let plugin_id = "acme.agents".to_owned();
        apply(PluginEvent::Unloaded { plugin_id }, cx);
        agents.read_with(cx, |agents, _| {
            let gone = key("acme.agents", "claude");
            assert!(agents.agent(&gone).is_none() && agents.icon(&gone).is_none());
            let owners = agents.agents().map(|it| &*it.key.owner);
            assert_eq!(owners.collect::<Vec<_>>(), ["other.agents"; 2]);
            assert!(agents.icon(&key("other.agents", "claude")).is_some());
        });
    }

    #[gpui::test]
    fn it_is_known_when_no_more_agents_come(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("xm-plugins-come-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        for (name, manifest) in [
            (
                "acme.agents",
                "id = \"acme.agents\"\nname = \"Agents\"\nversion = \"1.0.0\"\n\
                 api_version = \"0.1\"\ncapabilities = [\"process\"]\n\
                 [[contributes.agents]]\nid = \"one\"\nname = \"One\"\nprogram = \"one\"\n",
            ),
            ("wrong", "?"),
        ] {
            fs::create_dir_all(folder.join(name)).unwrap();
            fs::write(folder.join(name).join(MANIFEST_FILE), manifest).unwrap();
        }
        cx.update(|cx| {
            xm_theme::init(cx);
            cx.set_global(ActionRegistry::new());
            cx.set_global(Keymap::new());
            // Without a folder of plugins there is nothing to wait for.
            crate::init_in(None, cx);
            assert!(!Agents::global(cx).read(cx).is_looking());
        });
        cx.run_until_parked();
        cx.update(|cx| crate::init_in(Some(folder.clone()), cx));
        let agents = cx.update(Agents::global);
        let is_waiting = |cx: &mut TestAppContext| agents.read_with(cx, |it, _| it.is_looking());
        let until_known = |cx: &mut TestAppContext| {
            let start = Instant::now();
            while is_waiting(cx) {
                assert!(
                    start.elapsed() < Duration::from_secs(60),
                    "it waits for ever"
                );
                std::thread::sleep(Duration::from_millis(5));
                cx.run_until_parked();
            }
            // One is there, and the other has a problem.
            assert_eq!(agents.read_with(cx, |it, _| it.agents().count()), 1);
            assert_eq!(cx.read(|cx| cx.global::<Plugins>().problems().len()), 1);
        };
        assert!(is_waiting(cx));
        until_known(cx);
        // Loaded again, one after the other.
        cx.update(crate::manage::reload);
        assert!(is_waiting(cx));
        until_known(cx);
        // The thread of the plugins ends before it answers.
        cx.update(crate::manage::reload);
        cx.update(|cx| cx.update_global::<Plugins, _>(Plugins::stopped));
        assert!(!is_waiting(cx));
        fs::remove_dir_all(&folder).unwrap();
    }
}
