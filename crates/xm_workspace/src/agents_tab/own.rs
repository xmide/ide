//! What the Agents tab has for the agents that are the user's own: adding one, making one from
//! another, and removing it.

use gpui::{
    AnyElement, App, Context, Div, FontWeight, PromptLevel, Stateful, Window, div, prelude::*, px,
};
use xm_project::OwnAgent;

use super::{AgentsTab, column};
use crate::{AgentKey, Agents, DeclaredAgent};

pub(crate) fn button(id: &'static str, label: &'static str, cx: &App) -> Stateful<Div> {
    xm_theme::button(false, cx)
        .id(id)
        .debug_selector(move || id.into())
        .child(label)
}

impl AgentsTab {
    /// Whose an agent is, under its name.
    pub(super) fn whose(&self, agent: &DeclaredAgent, cx: &App) -> String {
        let agents = self.agents.read(cx);
        let from = agents.made_from(&agent.key);
        match from.and_then(|from| agents.agent(&from)) {
            Some(from) => format!(
                "Yours, made from {} of the plugin {}. What you do not change is as the plugin \
                 says, also when it changes.",
                from.name, from.owner_name
            ),
            None if agent.key.is_own() => "Yours".into(),
            None => format!("From the plugin {}", agent.owner_name),
        }
    }

    /// The button that brings another agent.
    pub(super) fn render_add(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        button("agents-add", "Add", cx).on_click(cx.listener(|this, _, _, cx| {
            let new = OwnAgent {
                name: "New agent".into(),
                ..OwnAgent::default()
            };
            this.make(|agents, cx| agents.add_own(new, cx), cx);
        }))
    }

    /// The buttons for an agent as a whole.
    pub(super) fn render_whole_actions(
        &self,
        agent: &DeclaredAgent,
        cx: &mut Context<Self>,
    ) -> Div {
        let key = agent.key.clone();
        let duplicate = button("agent-duplicate", "Duplicate", cx).on_click(cx.listener(
            move |this, _, _, cx| this.make(|agents, cx| agents.duplicate(&key, cx), cx),
        ));
        let remove = agent.key.is_own();
        let remove = remove.then(|| self.render_remove(&agent.key, agent.name.to_string(), cx));
        let open = self.render_open_interface(&agent.key, cx);
        let all = div().flex().flex_wrap().gap_2();
        all.children(open).child(duplicate).children(remove)
    }

    /// Has `make` make an agent, and shows it.
    fn make(
        &mut self,
        make: impl FnOnce(&mut Agents, &mut Context<Agents>) -> Result<AgentKey, String>,
        cx: &mut Context<Self>,
    ) {
        if !self.may_leave(cx) {
            return;
        }
        match self.agents.update(cx, make) {
            Ok(key) => {
                self.show(key);
                (self.is_new, self.to_name) = (true, true);
            }
            Err(why) => self.problem = Some(why),
        }
        cx.notify();
    }

    fn render_remove(&self, key: &AgentKey, name: String, cx: &mut Context<Self>) -> Stateful<Div> {
        let key = key.clone();
        let ask = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.ask_to_remove(key.clone(), &name, window, cx);
        };
        button("agent-remove", "Remove...", cx)
            .on_click(cx.listener(move |this, _, window, cx| ask(this, window, cx)))
    }

    fn ask_to_remove(
        &mut self,
        key: AgentKey,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let question = format!("Remove the agent {name}?");
        let detail = "Its name is deleted, with the program, arguments and variables you gave it. \
                      This cannot be undone. No program is removed from this machine and no other \
                      agent is changed. A session that runs goes on.";
        let buttons = &["Remove", "Cancel"];
        let level = PromptLevel::Warning;
        let answer = window.prompt(level, &question, Some(detail), buttons, cx);
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let removed = this.agents.update(cx, |it, cx| it.remove_own(&key, cx));
                this.problem = removed.err();
                cx.notify();
            });
        })
        .detach();
    }

    /// The chosen agent, if it is one of the user's own that cannot be used.
    pub(super) fn render_unusable(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let agents = self.agents.read(cx);
        let mut unusable = agents.unusable();
        let (key, name, why) = unusable.find(|(key, ..)| Some(*key) == self.chosen.as_ref())?;
        let key = key.clone();
        drop(unusable);
        let error = xm_theme::colors(cx).notification_error;
        let why = div()
            .debug_selector(|| "agent-unusable".into())
            .text_color(error)
            .child(format!("It cannot be used: {why}."));
        let title = div()
            .text_size(px(18.0))
            .font_weight(FontWeight::BOLD)
            .child(name.clone());
        let remove = self.render_remove(&key, name, cx);
        let remove = div().flex().child(remove);
        Some(
            column(20.0)
                .child(title)
                .child(why)
                .child(remove)
                .into_any_element(),
        )
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;

    use gpui::{Entity, TestAppContext, VisualTestContext};
    use xm_project::KeptOwnAgents;

    use super::super::tests::{chosen, click, open, refused, write};
    use super::*;
    use crate::agent_launch::Part;
    use crate::agents::tests::{agent, machine, wait_for_the_look, write_program};

    fn names(tab: &Entity<AgentsTab>, cx: &mut VisualTestContext) -> Vec<String> {
        tab.read_with(cx, |tab, cx| {
            let agents = tab.agents.read(cx).agents();
            agents.map(|it| it.name.to_string()).collect()
        })
    }

    #[gpui::test]
    fn the_list_goes_to_an_agent_that_was_made(cx: &mut TestAppContext) {
        let folder = machine("tab-own-list");
        let ids = (10..70).map(|at| format!("a{at}"));
        let all = ids.map(|id| agent("acme", &id)).collect();
        let (tab, cx) = open(&folder, all, cx);
        let agents = tab.read_with(cx, |tab, _| tab.agents.clone());
        cx.simulate_resize(gpui::size(px(1000.0), px(600.0)));
        cx.run_until_parked();
        click("agents-add", cx);
        wait_for_the_look(&agents, cx);
        // The last by name.
        let last = tab.read_with(cx, |tab, _| {
            let state = tab.scroll.0.borrow();
            state.base_handle.offset().y
        });
        assert!(last < px(-1000.0), "{last}");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[gpui::test]
    fn agents_are_added_duplicated_and_removed(cx: &mut TestAppContext) {
        let folder = machine("tab-own");
        write_program(&folder.join("one"), "echo 1.0.0");
        let (tab, cx) = open(&folder, vec![agent("acme", "one")], cx);
        let agents = tab.read_with(cx, |tab, _| tab.agents.clone());
        assert!(cx.debug_bounds("agent-field-Name").is_none());
        assert!(cx.debug_bounds("agent-remove").is_none());

        // What was typed is taken first, or the user is told why not.
        write("agent-field-Env", "MY_TOKEN=hush", cx);
        click("agent-duplicate", cx);
        assert_eq!(names(&tab, cx), ["one"]);
        assert!(refused(&tab, Part::Env, cx).contains("keychain"));
        write("agent-field-Env", "LOG=1", cx);
        click("agent-duplicate", cx);
        wait_for_the_look(&agents, cx);
        assert_eq!(names(&tab, cx), ["one", "one copy"]);
        write("agent-field-Name", "One", cx);
        cx.simulate_keystrokes("enter");
        assert!(refused(&tab, Part::Name, cx).contains("is called that"));
        write("agent-field-Name", "Work", cx);
        write("agent-field-Args", "--work", cx);
        click("agent-field-Name", cx);
        let kept = KeptOwnAgents::new(&folder.join("sessions"));
        let work = kept.all().remove(0).1.unwrap();
        assert_eq!(work.name, "Work");
        assert_eq!(work.options.args, Some(vec!["--work".into()]));
        assert_eq!(work.options.env.unwrap()["LOG"], "1");

        click("agents-add", cx);
        wait_for_the_look(&agents, cx);
        assert_eq!(names(&tab, cx), ["one", "Work", "New agent"]);
        // What is typed is its name, in place of the one it was given.
        cx.simulate_input("Mine");
        cx.simulate_keystrokes("enter");
        assert_eq!(names(&tab, cx), ["one", "Work", "Mine"]);
        write("agent-field-Command", "one", cx);
        cx.simulate_keystrokes("enter");
        wait_for_the_look(&agents, cx);
        assert!(cx.debug_bounds("agent-put-back-Command").is_none());
        let new = kept.all().remove(1);
        assert_eq!(new.1.unwrap().options.command, Some("one".into()));
        assert_eq!(chosen(&tab, cx), new.0);

        // Removed only if the user says so.
        for (answer, left) in [("Cancel", 3), ("Remove", 2)] {
            click("agent-remove", cx);
            cx.simulate_prompt_answer(answer);
            cx.run_until_parked();
            assert_eq!(names(&tab, cx).len(), left);
        }
        assert_eq!(chosen(&tab, cx), "one");

        // One that cannot be used is there with the reason, and can be removed.
        agents.update(cx, |it, cx| it.unregister_owner("acme", cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("agent-unusable").is_some());
        click("agent-remove", cx);
        cx.simulate_prompt_answer("Remove");
        cx.run_until_parked();
        tab.read_with(cx, |tab, _| assert_eq!(tab.chosen, None));
        assert_eq!(kept.all(), []);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[gpui::test]
    fn an_agent_that_became_another_kind_is_left_at_the_first_click(cx: &mut TestAppContext) {
        let folder = machine("tab-own-kind");
        let (tab, cx) = open(&folder, vec![agent("acme", "one")], cx);
        let agents = tab.read_with(cx, |tab, _| tab.agents.clone());
        click("agents-add", cx);
        wait_for_the_look(&agents, cx);
        let kept = KeptOwnAgents::new(&folder.join("sessions"));
        let (id, mut mine) = kept.all().remove(0);
        // By hand, or by another copy of the IDE.
        let from = xm_project::MadeFrom {
            plugin: "acme".into(),
            agent: "one".into(),
        };
        mine.as_mut().unwrap().made_from = Some(from);
        kept.write(&id, mine.as_ref().unwrap()).unwrap();
        write("agent-field-Name", "Work", cx);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(kept.read(&id), mine);
        assert!(cx.debug_bounds("agent-unusable").is_some());
        click("agents-row-acme-one", cx);
        assert_eq!(chosen(&tab, cx), "one");
        fs::remove_dir_all(&folder).unwrap();
    }
}
