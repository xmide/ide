//! Which of the user's connectors the chosen agent is given, in the Agents tab under the tools of xmide:
//! a switch for each, which writes the same file as the form of the connector (`connector_tab.rs`).
//!
//! An agent says only while it runs whether it takes one with an address. Of one that does not there is
//! the reason in the place of the switch, but if it is switched on: then it can be switched off.

use gpui::{Context, Div, FocusHandle, Focusable, KeyDownEvent, Window, div, prelude::*, px};
use xm_project::{Connector, KeptConnectors, Server, agent_in_file};

use super::connectors::{Changing, ConnectorsChanged, counts_in, in_words, what_it_is};
use super::roles::{PLACINGS, next_row};
use super::{AgentsTab, button, column, section, small};
use crate::agent_chat::secret_names;
use crate::agents::shown_name;
use crate::go_to_file::check_box;
use crate::{AgentKey, DeclaredAgent, SessionStore};

/// Of this the agent did not say anything that is kept.
const OLDER: &str =
    "It is of an older kind (SSE), which few agents take: a chat says if it was left out.";

pub(super) struct GivenPart {
    /// The id of the one that Enter switches. The first, if there is none of it.
    chosen: Option<String>,
    focus: FocusHandle,
    /// In how many of the next frames the page still goes to the chosen one.
    to_place: u8,
    /// One is being switched.
    is_writing: bool,
    /// Which one was not switched, and why.
    pub problem: Option<(String, String)>,
}

impl GivenPart {
    pub fn new(window: &mut Window, cx: &mut Context<AgentsTab>) -> Self {
        // One may have been changed by hand while another application was in front.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.read_connectors(cx);
            }
        })
        .detach();
        Self {
            chosen: None,
            focus: cx.focus_handle(),
            to_place: 0,
            is_writing: false,
            problem: None,
        }
    }
}

/// Why an agent that `takes` addresses, or not, has no use of a connector.
fn no_use(connector: &Connector, takes: Option<bool>, name: &str) -> Option<String> {
    let has_address = !matches!(connector.server, Server::Program { .. });
    (has_address && takes == Some(false))
        .then(|| format!("{name} says that it takes no connector with an address."))
}

impl AgentsTab {
    /// Those that can be used, in the order of their page.
    fn usable(&self) -> Vec<(String, Connector)> {
        let kept = self.connectors.kept.iter().flatten();
        let usable = kept.filter_map(|(id, it)| Some((id.clone(), it.clone().ok()?)));
        usable.collect()
    }

    /// Where the chosen one is among them.
    fn chosen_connector(&self, usable: &[(String, Connector)]) -> usize {
        let chosen = self.given.chosen.as_ref();
        let chosen = usable.iter().position(|it| Some(&it.0) == chosen);
        chosen.unwrap_or(0)
    }

    /// Gives the connector `id` to the chosen agent, or takes it from it: from what is shown. If it was
    /// changed meanwhile nothing is written.
    fn switch_connector(&mut self, id: &str, cx: &mut Context<Self>) {
        let its = self.usable().into_iter().find(|it| it.0 == id);
        let (Some(key), Some((id, was))) = (self.chosen.clone(), its) else {
            return;
        };
        let takes = self.agents.read(cx).takes_addresses(&key);
        let is_on = was.is_for(&key.owner, &key.id);
        let has_switch = is_on || no_use(&was, takes, "").is_none();
        let sessions = cx.try_global::<SessionStore>();
        let Some(sessions) = sessions.filter(|_| has_switch && !self.given.is_writing) else {
            return;
        };
        let kept = KeptConnectors::new(&sessions.0);
        let mut now = was.clone();
        let agent = agent_in_file(&key.owner, &key.id);
        match is_on {
            true => now.agents.remove(&agent),
            false => now.agents.insert(agent),
        };
        // A save or a removal that waits for the keychain has the file as it wrote it: with this in
        // between it would end half way.
        let alone = match Changing::of(&id) {
            Ok(alone) => alone,
            Err(why) => {
                self.given.problem = Some((id, why));
                return cx.notify();
            }
        };
        self.given.is_writing = true;
        let (its, next) = (id.clone(), now.clone());
        let written = cx.background_spawn(async move { kept.write(&its, &was, &next) });
        // The other pages hear of it also if the tab is closed meanwhile.
        cx.spawn(async move |this, cx| {
            let written = written.await;
            drop(alone);
            let _ = this.update(cx, |this, cx| {
                this.given.is_writing = false;
                this.given.problem = written.err().map(|why| (id.clone(), why));
                if this.given.problem.is_none() {
                    // Before they are read again: the next switch is from this.
                    let mut kept = this.connectors.kept.iter_mut().flatten();
                    if let Some(one) = kept.find(|it| it.0 == id) {
                        one.1 = Ok(now);
                    }
                }
                cx.notify();
            });
            let _ = cx.update(|cx| cx.set_global(ConnectorsChanged));
        })
        .detach();
    }

    fn given_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let usable = self.usable();
        let at = self.chosen_connector(&usable);
        let forward = match event.keystroke.key.as_str() {
            "down" => true,
            "up" => false,
            // One that is held down would switch it on and off.
            "enter" | "space" if !event.is_held => {
                if let Some((id, _)) = usable.get(at) {
                    self.switch_connector(id, cx);
                }
                return;
            }
            _ => return,
        };
        match next_row(usable.len(), at, forward, |_| true) {
            Some(next) => self.choose_connector(usable[next].0.clone(), window, cx),
            None if !forward => self.focus_tools(cx),
            None => {}
        }
    }

    fn choose_connector(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.given.chosen = Some(id);
        self.given.to_place = PLACINGS;
        self.given.focus.focus(window);
        cx.notify();
    }

    /// The keyboard comes from the tools over them, if there are any.
    pub(super) fn go_to_given(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((id, _)) = self.usable().into_iter().next() {
            self.choose_connector(id, window, cx);
        }
    }

    fn render_one_given(
        &mut self,
        at: usize,
        (id, connector): (String, Connector),
        (key, name, takes): (&AgentKey, &str, Option<bool>),
        is_chosen: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let is_on = connector.is_for(&key.owner, &key.id);
        let no_use = no_use(&connector, takes, name);
        let has_switch = is_on || no_use.is_none();
        let place = is_chosen.then(|| self.put_in_page(false, |it| &mut it.given.to_place, cx));
        let (mark, state) = match (is_on, has_switch) {
            (true, true) => ("\u{2713}", "on"),
            (false, true) => ("", "off"),
            (_, false) => ("", "none"),
        };
        let title = match has_switch {
            true => format!("{}: {state}", connector.name),
            false => connector.name.clone(),
        };
        let secrets = secret_names(&connector);
        let (which, them) = match secrets.len() {
            1 => ("secret", "it"),
            _ => ("secrets", "them"),
        };
        let secrets = (has_switch && !secrets.is_empty()).then(|| {
            format!(
                "With it {name} gets the {which} {}, and can show {them} in what it writes.",
                in_words(&secrets)
            )
        });
        let folder = connector.folder.as_deref().map(|it| counts_in(Some(it)));
        let is_older = has_switch && matches!(connector.server, Server::Sse(_));
        let older = is_older.then(|| OLDER.to_owned());
        // As its own page says it.
        let half_saved = (!connector.half_saved.is_empty()).then(|| {
            div()
                .debug_selector(move || format!("agents-given-{at}-half-saved"))
                .w_full()
                .pl(px(22.0))
                .text_color(xm_theme::colors(cx).notification_warning)
                .child(
                    "It is being saved, or a save of it did not end. No chat is given it until it \
                     is saved again.",
                )
        });
        let words = [
            Some(what_it_is(&connector.server)),
            folder,
            older,
            secrets,
            no_use,
        ];
        // Under the name, beside the box.
        let words = words.into_iter().flatten();
        let words: Vec<_> = words
            .map(|it| small(cx).w_full().pl(px(22.0)).child(it))
            .collect();
        let problem = self.given.problem.as_ref().filter(|it| it.0 == id);
        let problem = problem.map(|(_, why)| {
            div()
                .debug_selector(|| "agents-given-problem".into())
                .w_full()
                .pl(px(22.0))
                .text_color(xm_theme::colors(cx).notification_error)
                .child(format!("Not switched: {why}."))
        });
        let head = div().flex().items_center().gap_2();
        let head = head.when(!has_switch, |it| it.pl(px(22.0)));
        let head = head.children(has_switch.then(|| check_box(mark, cx)));
        xm_theme::popup_row(is_chosen, cx)
            .id(("agents-given", at))
            .debug_selector(move || format!("agents-given-{at}-{state}"))
            .relative()
            .flex_none()
            .flex_col()
            .items_start()
            .whitespace_normal()
            .when(!has_switch, |it| it.cursor_default())
            .py_1()
            .children(place.flatten())
            .child(head.child(title))
            .children(words)
            .children(half_saved)
            .children(problem)
            .on_click(cx.listener(move |this: &mut Self, _, window, cx| {
                this.given.chosen = Some(id.clone());
                this.given.focus.focus(window);
                this.switch_connector(&id, cx);
                cx.notify();
            }))
    }

    pub(super) fn render_given(
        &mut self,
        agent: &DeclaredAgent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let name = shown_name(&agent.name);
        let takes = self.agents.read(cx).takes_addresses(&agent.key);
        let usable = self.usable();
        let chosen = self.chosen_connector(&usable);
        let has_keyboard = self.given.focus.is_focused(window);
        if has_keyboard && usable.is_empty() {
            let search = self.query.focus_handle(cx);
            window.defer(cx, move |window, _| search.focus(window));
        }
        let what = "Programs and services whose tools you give to your agents (MCP servers). What \
                    you switch is for the chats started or opened from then on: a chat at work keeps \
                    what it was given.";
        let has_address = |it: &(String, Connector)| !matches!(it.1.server, Server::Program { .. });
        let is_not_known = takes.is_none() && usable.iter().any(has_address);
        let not_known = is_not_known.then(|| {
            let text = format!(
                "Not every agent takes one with an address. xmide knows whether {name} does once it \
                 has run."
            );
            small(cx)
                .debug_selector(|| "agents-given-not-known".into())
                .child(text)
        });
        let kept = self.connectors.kept.as_ref();
        let note = match (kept.map(|it| it.len() - usable.len()), usable.len()) {
            (None, _) => Some("Reading them...".to_owned()),
            (Some(0), 0) => Some("You have none yet.".into()),
            (Some(0), _) => None,
            (Some(1), _) => Some("1 more cannot be used: All Connectors says why.".into()),
            (Some(count), _) => Some(format!(
                "{count} more cannot be used: All Connectors says why."
            )),
        };
        let note = note.map(|it| {
            small(cx)
                .debug_selector(|| "agents-given-note".into())
                .child(it)
        });
        let rows = usable.into_iter().enumerate();
        let rows: Vec<_> = rows
            .map(|(at, its)| {
                let is_chosen = has_keyboard && at == chosen;
                self.render_one_given(at, its, (&agent.key, &name, takes), is_chosen, cx)
            })
            .collect();
        let rows = column(0.0)
            .track_focus(&self.given.focus)
            .on_key_down(cx.listener(Self::given_key))
            .children(rows);
        let all = button("agents-given-all", "All Connectors", cx);
        let all = all.on_click(cx.listener(|this, _, window, cx| this.open_connectors(window, cx)));
        section("Connectors", what, cx)
            .debug_selector(|| "agents-given".into())
            .child(rows)
            .children(not_known)
            .children(note)
            .child(div().flex().child(all))
    }
}

#[cfg(all(test, unix))]
mod tests;
