//! The coding agents of plugins, declared to the workspace (decision-122).

use std::path::Path;

use gpui::App;
use xm_plugin_api::{AgentContribution, Manifest};
use xm_plugin_host::PluginIcon;
use xm_workspace::{AgentKey, Agents, DeclaredAdapter, DeclaredAgent, OwnerIcon};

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
            install: agent.install.clone(),
            has_own_interface: agent.has_own_interface(),
            adapter: agent.adapter.as_ref().map(|adapter| DeclaredAdapter {
                program: adapter.program_path(folder).to_string_lossy().into_owned(),
                args: adapter.args.clone(),
                env: adapter.env.clone(),
                command_env: adapter.command_env.clone(),
                install: adapter.install.clone(),
            }),
        }
    };
    Agents::global(cx).update(cx, |agents, cx| {
        for agent in &manifest.agents {
            agents.register(declared(agent), cx);
        }
    });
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

/// Takes out the agents of a plugin that is unloaded.
pub(crate) fn unregister(manifest: &Manifest, cx: &mut App) {
    if !manifest.agents.is_empty() {
        Agents::global(cx).update(cx, |agents, cx| agents.unregister_owner(&manifest.id, cx));
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use gpui::{BorrowAppContext, TestAppContext};
    use xm_actions::{ActionRegistry, Keymap};
    use xm_plugin_host::{IconImage, PluginEvent};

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

            [[contributes.agents]]
            id = "opencode"
            name = "OpenCode"
            program = "opencode"
            args = ["acp"]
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
            let open = agents.agent(open).unwrap();
            assert_eq!(open.args, ["acp"]);
            assert!(open.has_own_interface && open.adapter.is_none());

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
}
