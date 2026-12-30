//! The files with instructions that a coding agent reads by itself, as they are on the disk
//! (decision-145): which there are, for whoever shows them. Nothing in them is read.
//!
//! They are looked for as the roles are ([`crate::AgentFiles`]), and only while the page of the
//! agent shows them (`agents_tab/instructions.rs`).
//!
//! A file is not of one agent: `AGENTS.md` is named by many, and each has it in its list. Which
//! others name it is in what their plugins say ([`DeclaredAgent::instructions`]).

use xm_agents::InstructionList;

use crate::DeclaredAgent;
use crate::agent_roles::{AgentLook, Asked};

impl AgentLook for InstructionList {
    fn is_declared(agent: &DeclaredAgent) -> bool {
        agent.instructions.is_some()
    }

    fn look(asked: &Asked, _: Option<&Self>) -> Option<Self> {
        let rules = asked.agent.instructions.as_ref()?;
        let set = asked.set(&rules.user_variables);
        Some(Self::look(rules, asked.home(), &set, &asked.roots))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::cell::Cell;
    use std::fs;
    use std::rc::Rc;

    use gpui::{Entity, TestAppContext, VisualTestContext};
    use xm_agents::{InstructionRule, InstructionRules, InstructionState, UserVariables};
    use xm_project::{AgentOptions, KeptAgentOptions};

    use super::*;
    use crate::agent_roles::tests::{at_home, next_look};
    use crate::agents::tests::{agent, key};
    use crate::tests::open_workspace;
    use crate::{AgentFiles, Agents, NoRoles};

    /// One no program has, as nothing here may be moved by what the tests are run with.
    const MOVED: &str = "XM_TEST_INSTRUCTIONS_OF_ONE";

    fn with_files(id: &str, project: [&str; 2]) -> DeclaredAgent {
        let mut agent = agent("acme", id);
        agent.instructions = Some(InstructionRules {
            user: vec![".one/A.md".into()],
            user_variables: UserVariables::beside(".one/A.md", MOVED),
            project: vec![project[0].into()],
            project_fallback: vec![project[1].into()],
            ..InstructionRules::default()
        });
        agent
    }

    /// The files that are there: the name of each, how long it is and whether it counts.
    fn there(
        its: &Entity<AgentFiles<InstructionList>>,
        cx: &mut VisualTestContext,
    ) -> Vec<(String, u64, bool)> {
        cx.run_until_parked();
        let list = its.read_with(cx, |it, _| it.found().unwrap().clone().unwrap());
        let files = list.places.iter().flat_map(|it| &it.files);
        let there = files.filter_map(|it| match it.state {
            InstructionState::File { size, .. } => {
                let name = it.path.file_name()?.to_string_lossy().into_owned();
                Some((name, size, it.rule == Some(InstructionRule::Counts)))
            }
            _ => None,
        });
        there.collect()
    }

    #[gpui::test]
    fn they_are_followed_while_somebody_shows_them(cx: &mut TestAppContext) {
        let folder = at_home("agent-instructions", cx);
        let at = |path: &str| folder.0.join(path);
        for (path, text) in [("home/.one", "mine"), ("moved", "other!")] {
            fs::create_dir_all(at(path)).unwrap();
            fs::write(at(path).join("A.md"), text).unwrap();
        }
        fs::write(at("site/AGENTS.md"), "all").unwrap();
        let (workspace, cx) = open_workspace(cx);
        let agents = cx.update(|_, cx| Agents::global(cx));
        agents.update(cx, |it, cx| {
            it.register(with_files("one", ["ONE.md", "AGENTS.md"]), cx);
            it.register(with_files("two", ["AGENTS.md", "ONE.md"]), cx);
            it.register(agent("acme", "none"), cx);
        });
        workspace.update_in(cx, |it, window, cx| {
            it.open_folder(at("site"), window, cx).unwrap();
        });
        let mut hold = |id: &str| {
            let key = key("acme", id);
            workspace.update(cx, |it, cx| it.agent_files(&key, None, cx))
        };
        let [one, two, none] = ["one", "two", "none"].map(&mut hold);
        let mine = || ("A.md".to_owned(), 4, true);
        let all = |counts| ("AGENTS.md".to_owned(), 3, counts);
        // One file is in the list of each agent that names it.
        assert_eq!(there(&one, cx), [mine(), all(true)]);
        assert_eq!(there(&two, cx), [mine(), all(true)]);
        none.read_with(cx, |it, _| {
            assert_eq!(it.found(), Some(&Err(NoRoles::HasNone)));
        });
        // Nobody was asked about the folder, and nothing was looked for or run.
        workspace.read_with(cx, |it, _| assert!(it.ssh_question_shown().is_none()));
        agents.read_with(cx, |it, _| assert!(it.path().is_none() && !it.is_looking()));

        // It is told only when something changed.
        let told = Rc::new(Cell::new(0));
        let count = told.clone();
        let _watch = cx.update(|_, cx| cx.observe(&one, move |_, _| count.set(count.get() + 1)));
        next_look(cx);
        assert_eq!(told.get(), 0);
        fs::write(at("site/ONE.md"), "1").unwrap();
        next_look(cx);
        let its = ("ONE.md".to_owned(), 1, true);
        assert_eq!(there(&one, cx), [mine(), its, all(false)]);
        assert_eq!(told.get(), 1);

        // The variable that the user gives the agent moves the user's.
        let moved = at("moved").display().to_string();
        let options = AgentOptions {
            env: Some([(MOVED.to_owned(), moved)].into()),
            given_to: Some("one".into()),
            ..AgentOptions::default()
        };
        let kept = KeptAgentOptions::new(&at("sessions"));
        kept.write("acme", "one", &options).unwrap();
        next_look(cx);
        assert_eq!(there(&one, cx)[0].1, 6);
        assert_eq!(there(&two, cx)[0].1, 4);

        // Nothing of this machine is said for a folder on another.
        workspace.update(cx, |it, cx| {
            it.machine = Some("there".into());
            cx.notify();
        });
        cx.run_until_parked();
        let found = one.read_with(cx, |it, _| it.found().cloned());
        assert!(matches!(found, Some(Err(NoRoles::Elsewhere(_)))));

        // It ends with who holds it.
        let gone = two.downgrade();
        drop(two);
        next_look(cx);
        assert!(gone.upgrade().is_none());
    }
}
