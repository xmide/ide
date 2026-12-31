//! What there is already of an agent that is about to be added: one that runs the same, one of
//! its name, and one whose name looks like it. The user is told, and adds it all the same if
//! they want.

use std::path::Path;

use xm_project::OwnAgent;

use super::{Agents, DeclaredAgent, shown_name};

/// Letters that are drawn as one of ours, once all are small. Not all there are: those a name
/// of other words is usually written with.
const DRAWN_AS: [(char, &str); 20] = [
    ('a', "\u{430}\u{3b1}"),
    ('b', "\u{432}\u{3b2}"),
    ('c', "\u{441}\u{3f2}"),
    ('d', "\u{501}"),
    ('e', "\u{435}\u{3b5}"),
    ('h', "\u{43d}\u{4bb}\u{3b7}"),
    ('i', "\u{456}\u{3b9}"),
    ('j', "\u{458}"),
    ('k', "\u{43a}\u{3ba}"),
    ('l', "\u{4cf}"),
    ('m', "\u{43c}\u{3bc}"),
    ('n', "\u{3bd}"),
    ('o', "0\u{43e}\u{3bf}\u{585}"),
    ('p', "\u{440}\u{3c1}"),
    ('s', "5\u{455}"),
    ('t', "\u{442}\u{3c4}"),
    ('x', "\u{445}\u{3c7}"),
    ('y', "\u{443}\u{3c5}"),
    ('z', "2\u{3b6}"),
    ('q', "\u{51b}"),
];

/// `name` as it looks at a glance: the same for two that are easily taken for each other.
fn at_a_glance(name: &str) -> String {
    let small = name.chars().flat_map(|it| match it {
        // Drawn as a small L while they are large.
        'I' | '1' | '|' | '\u{406}' | '\u{399}' | '\u{4c0}' => 'l'.to_lowercase(),
        it => it.to_lowercase(),
    });
    let ours = small.filter(|it| it.is_alphanumeric()).map(|it| {
        let mut all = DRAWN_AS.iter();
        all.find(|(_, others)| others.contains(it))
            .map_or(it, |(ours, _)| *ours)
    });
    ours.collect()
}

impl Agents {
    /// What those that start the same program as `its`, with the same arguments and variables,
    /// are called. One with an adapter is started in another way.
    pub(crate) fn same_as(&self, its: &OwnAgent) -> Vec<String> {
        let Some(command) = &its.options.command else {
            return Vec::new();
        };
        let same = self.agents().filter(|it| self.runs(it, command, its));
        same.map(|it| shown_name(&it.name)).collect()
    }

    fn runs(&self, agent: &DeclaredAgent, command: &Path, its: &OwnAgent) -> bool {
        let Some(Ok(options)) = self.options(&agent.key) else {
            return false;
        };
        let mut options = options.clone();
        agent.take_out_others(&mut options);
        let args = options.args.as_deref().unwrap_or(agent.declared_args());
        let env = options.env.as_ref().unwrap_or(agent.declared_env());
        let is_same = args == its.options.args.as_deref().unwrap_or_default()
            && env.iter().eq(its.options.env.iter().flatten());
        // By its name, or by where that was found.
        let chosen = options.command.as_deref();
        let named = chosen.unwrap_or(Path::new(&agent.program));
        let found = self.installed(&agent.key).and_then(|it| it.command.path());
        agent.adapter.is_none() && is_same && (named == command || found == Some(command))
    }

    /// What those are called whose name is not `name`, and looks like it.
    pub(crate) fn alike(&self, name: &str) -> Vec<String> {
        let looks = at_a_glance(name);
        let names = self.names().map(|it| shown_name(&it));
        let mut alike: Vec<_> = names
            .filter(|it| at_a_glance(it) == looks && it.to_lowercase() != name.to_lowercase())
            .collect();
        alike.sort();
        alike.dedup();
        alike
    }
}

#[cfg(all(test, unix))]
mod tests {
    use gpui::TestAppContext;
    use xm_project::AgentOptions;

    use super::super::tests::{
        agent, agents_of, key, machine, remove_machine, wait_for_the_look, write_program,
    };
    use super::*;
    use crate::SessionStore;
    use crate::agent_launch::Part;

    #[test]
    fn names_that_are_taken_for_each_other_look_the_same() {
        let claude = at_a_glance("Claude Code");
        for name in [
            "\u{421}laude Code",
            "CIaude Code",
            "C1aude-C0de",
            "claudecode",
            "Cl\u{430}ude C\u{43e}de",
        ] {
            assert_eq!(at_a_glance(name), claude, "{name}");
        }
        for name in ["Claude", "Claude Code 2", "Clyde Code", "\u{4ed5}\u{4e8b}"] {
            assert_ne!(at_a_glance(name), claude, "{name}");
        }
    }

    #[gpui::test]
    fn one_that_cannot_be_started_is_not_the_same_and_has_its_name(cx: &mut TestAppContext) {
        let folder = machine("alike-unusable");
        let sessions = folder.join("sessions");
        cx.update(|cx| cx.set_global(SessionStore(sessions.clone())));
        // Its plugin is not there.
        let gone = OwnAgent {
            name: "Gone".into(),
            made_from: Some(xm_project::MadeFrom {
                plugin: "other".into(),
                agent: "x".into(),
            }),
            options: AgentOptions::default(),
        };
        xm_project::KeptOwnAgents::new(&sessions)
            .add(&gone)
            .unwrap();
        // What the user changed of this one cannot be read.
        let options = AgentOptions {
            args: Some(Vec::new()),
            ..AgentOptions::default()
        };
        let store = xm_project::KeptAgentOptions::new(&sessions);
        store.write("acme", "one", &options).unwrap();
        for file in std::fs::read_dir(sessions.join("agents")).unwrap() {
            std::fs::write(file.unwrap().path(), "?").unwrap();
        }
        let agents = agents_of(&folder, cx);
        agents.update(cx, |it, cx| {
            it.register(agent("acme", "one"), cx);
            it.look(cx);
        });
        wait_for_the_look(&agents, cx);
        agents.read_with(cx, |it, _| {
            assert!(matches!(it.options(&key("acme", "one")), Some(Err(_))));
            let same = OwnAgent {
                options: AgentOptions {
                    command: Some("one".into()),
                    ..AgentOptions::default()
                },
                ..OwnAgent::default()
            };
            assert!(it.same_as(&same).is_empty());
            assert_eq!(it.free_name("gone"), "gone 2");
            assert_eq!(it.alike("G0ne"), ["Gone"]);
        });
        remove_machine(&folder);
    }

    #[gpui::test]
    fn what_there_is_already_is_known_by_what_it_runs_and_by_its_name(cx: &mut TestAppContext) {
        let folder = machine("alike");
        write_program(&folder.join("one"), "echo 1.0.0");
        cx.update(|cx| cx.set_global(SessionStore(folder.join("sessions"))));
        let agents = agents_of(&folder, cx);
        let mut one = agent("acme", "one");
        one.args = vec!["acp".into()];
        one.env = [("LOG".to_owned(), "1".to_owned())].into();
        agents.update(cx, |it, cx| {
            it.register(one.clone(), cx);
            it.look(cx);
        });
        wait_for_the_look(&agents, cx);
        let of = |command: &Path, args: &[&str], env: &[(&str, &str)]| OwnAgent {
            name: "Mine".into(),
            made_from: None,
            options: AgentOptions {
                command: Some(command.into()),
                args: (!args.is_empty()).then(|| args.iter().map(|&it| it.into()).collect()),
                env: (!env.is_empty()).then(|| {
                    let env = env.iter();
                    env.map(|&(name, value)| (name.into(), value.into()))
                        .collect()
                }),
                ..AgentOptions::default()
            },
        };
        let (name, path) = (Path::new("one"), folder.join("one"));
        let log = [("LOG", "1")];
        agents.read_with(cx, |it, _| {
            assert_eq!(it.same_as(&of(name, &["acp"], &log)), ["one"]);
            assert_eq!(it.same_as(&of(&path, &["acp"], &log)), ["one"]);
            for other in [
                of(Path::new("two"), &["acp"], &log),
                of(name, &[], &log),
                of(name, &["acp"], &[]),
                of(name, &["acp"], &[("LOG", "2")]),
            ] {
                assert!(it.same_as(&other).is_empty(), "{other:?}");
            }
            assert_eq!(it.alike("0ne"), ["one"]);
            assert!(it.alike("One").is_empty() && it.alike("ones").is_empty());
        });

        // With what the user changed of it, and one of their own.
        let mine = of(name, &["mine"], &log);
        agents.update(cx, |it, cx| {
            let change =
                |agent: &DeclaredAgent, its: &mut _| Part::Args.change(Some("mine"), agent, its);
            it.change_options(&key("acme", "one"), change, cx).unwrap();
            it.add_own(mine.clone(), cx).unwrap();
        });
        wait_for_the_look(&agents, cx);
        agents.read_with(cx, |it, _| {
            assert_eq!(it.same_as(&mine), ["one", "Mine"]);
            assert!(it.same_as(&of(name, &["acp"], &log)).is_empty());
            assert_eq!(it.alike("M1ne"), Vec::<String>::new());
            assert_eq!(it.alike("Min\u{435}"), ["Mine"]);
        });

        // What was changed for another program is not used, so it does not count.
        let mut changed = one;
        changed.program = "three".into();
        agents.update(cx, |it, cx| {
            it.unregister_owner("acme", cx);
            it.register(changed, cx);
        });
        wait_for_the_look(&agents, cx);
        agents.read_with(cx, |it, _| {
            let three = Path::new("three");
            assert_eq!(it.same_as(&of(three, &["acp"], &log)), ["one"]);
            assert!(it.same_as(&of(three, &["mine"], &log)).is_empty());
        });

        // One with an adapter is started in another way.
        let mut two = agent("acme", "two");
        two.adapter = Some(super::super::DeclaredAdapter {
            program: "two-acp".into(),
            args: Vec::new(),
            env: Default::default(),
            command_env: "TWO".into(),
            install: None,
            install_brings: None,
        });
        agents.update(cx, |it, cx| it.register(two, cx));
        wait_for_the_look(&agents, cx);
        agents.read_with(cx, |it, _| {
            assert!(it.same_as(&of(Path::new("two"), &[], &[])).is_empty());
        });
        remove_machine(&folder);
    }
}
