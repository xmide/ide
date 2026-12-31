//! The Agents tab: the coding agents there are, those this machine has first, and of the
//! chosen one what is known of it and how it is started, which the user can change. What is
//! typed is taken when its field is left, as in the Settings tab.
//!
//! The agents are looked for when the tab is opened: that runs the user's shell and asks the
//! programs found for their versions, but not those of the agents the user wrote
//! ([`Agents::look`]). No agent is started here, but in a terminal when the user asks for it.
//!
//! What is only of the user's own agents is in `agents_tab/own.rs`, and the page that imports
//! some from a file in `agents_tab/import.rs`. The page of the connectors is in
//! `agents_tab/connectors.rs`, and that of the providers of models in `agents_tab/providers.rs`.

use std::collections::HashMap;
use std::ops::Range;

use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, FontWeight, KeyDownEvent,
    Pixels, ScrollStrategy, SharedString, Stateful, Subscription, UniformListScrollHandle,
    WeakEntity, Window, canvas, div, prelude::*, px, relative, uniform_list,
};
use xm_agents::{Installed, Version};
use xm_editor::{Editor, EditorEvent};
use xm_project::{AgentOptions, KeptConnectors, KeptProviders};
use xm_text::Selection;
use xm_theme::OneLine;

use crate::agent_install::{how_to_install, install_brings, install_button, install_line};
use crate::agent_launch::Part;
use crate::agent_roles::AgentLook;
use crate::agents::{Standing, shown_name};
use crate::agents_panel::{accounts_in_words, signed_in_in_words};
use crate::custom_editors::CustomEditorView;
use crate::owner_icons::render_icon;
use crate::recent_folders::recent_folder_label;
use crate::{AgentFiles, AgentKey, Agents, DeclaredAgent, Workspace};

pub(crate) mod connectors;
mod given;
mod import;
pub(crate) mod instructions;
mod kept_list;
mod own;
pub(crate) mod payer;
pub(crate) mod providers;
pub(crate) mod roles;
pub(crate) mod skills;
mod tools;

pub(crate) use own::button;

/// A tab narrower than this has the list over what is shown of an agent, and not beside it.
const NARROW: Pixels = px(480.0);

/// A line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    /// What the agents after it are, and how many.
    Heading(&'static str, usize),
    Agent(AgentKey),
}

/// A text field.
struct Field {
    editor: Entity<Editor>,
    /// The text it was given. `None` to give it again: what is typed is dropped.
    given: Option<String>,
    _blur: Subscription,
}

pub(crate) struct AgentsTab {
    pub(crate) workspace: WeakEntity<Workspace>,
    pub(crate) agents: Entity<Agents>,
    query: Entity<Editor>,
    chosen: Option<AgentKey>,
    /// Those of the chosen agent, once it was drawn.
    fields: HashMap<Part, Field>,
    /// Why what is in a field was not taken.
    refused: HashMap<Part, String>,
    /// The user tried to leave the agent with something refused, and is still there to see it.
    is_held: bool,
    /// Why what was asked of an agent as a whole was not done.
    problem: Option<String>,
    scroll: UniformListScrollHandle,
    /// The chosen agent was just made: the list goes to where it is once it was looked for.
    is_new: bool,
    /// It has no name of the user's yet: its field gets the keyboard when it is drawn.
    to_name: bool,
    /// See [`NARROW`].
    is_narrow: bool,
    /// The roles of the chosen agent. See `agents_tab/roles.rs`.
    pub(crate) roles: roles::RolesPart,
    /// Its skills. See `agents_tab/skills.rs`.
    pub(crate) skills: skills::SkillsPart,
    /// Its instruction files. See `agents_tab/instructions.rs`.
    pub(crate) instructions: instructions::InstructionsPart,
    /// What xmide lends it. See `agents_tab/tools.rs`.
    tools: tools::ToolsPart,
    /// Which connectors it is given. See `agents_tab/given.rs`.
    given: given::GivenPart,
    /// What its chats are paid by. See `agents_tab/payer.rs`.
    payer: payer::PayerPart,
    /// The file whose agents are shown in place of the chosen agent.
    import: Option<import::Import>,
    /// Of its page.
    import_focus: FocusHandle,
    /// The servers of tools that the agents share. See `agents_tab/connectors.rs`.
    connectors: connectors::ConnectorsPart,
    /// The keys that agents can use. See `agents_tab/providers.rs`.
    providers: providers::ProvidersPart,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for AgentsTab {
    /// The search field has the keyboard.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.query.focus_handle(cx)
    }
}

/// The files of a kind of the agent that is shown, looked for while the tab is in view.
type Held<L> = Option<(AgentKey, Entity<AgentFiles<L>>, Subscription)>;

impl AgentsTab {
    /// Looks for the files of `agent` from now on, if it is another than before.
    fn hold_files(&mut self, agent: &DeclaredAgent, window: &mut Window, cx: &mut Context<Self>) {
        fn is_other<L: AgentLook>(held: &Held<L>, agent: &DeclaredAgent) -> bool {
            let its = L::is_declared(agent).then_some(&agent.key);
            held.as_ref().map(|it| &it.0) != its
        }
        fn see<L: AgentLook>(held: &Held<L>, cx: &mut App) {
            if let Some((_, files, _)) = held {
                files.update(cx, AgentFiles::is_seen);
            }
        }
        if !is_other(&self.roles.held, agent)
            && !is_other(&self.skills.held, agent)
            && !is_other(&self.instructions.held, agent)
        {
            see(&self.roles.held, cx);
            see(&self.skills.held, cx);
            see(&self.instructions.held, cx);
            return;
        }
        // Not while something is drawn, or the workspace opens this tab.
        let (this, agent) = (cx.entity(), agent.clone());
        window.defer(cx, move |_, cx| {
            this.update(cx, |this, cx| {
                if is_other(&this.roles.held, &agent) {
                    let held = this.hold(&agent, Self::list_roles, cx);
                    let is_new = held.is_some() || this.roles.held.is_some();
                    this.roles.held = held;
                    this.roles.go_to_first();
                    // Not drawn again for nothing: that would come here again.
                    if is_new {
                        this.list_roles(cx);
                    }
                }
                if is_other(&this.skills.held, &agent) {
                    let held = this.hold(&agent, Self::list_skills, cx);
                    let is_new = held.is_some() || this.skills.held.is_some();
                    this.skills.held = held;
                    this.skills.go_to_first();
                    if is_new {
                        this.list_skills(cx);
                    }
                }
                if is_other(&this.instructions.held, &agent) {
                    let held = this.hold(&agent, Self::list_instructions, cx);
                    let is_new = held.is_some() || this.instructions.held.is_some();
                    this.instructions.held = held;
                    if is_new {
                        this.list_instructions(cx);
                    }
                }
            });
        });
    }

    fn hold<L: AgentLook>(
        &self,
        agent: &DeclaredAgent,
        list: fn(&mut Self, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> Held<L> {
        if !L::is_declared(agent) {
            return None;
        }
        let (key, tab) = (agent.key.clone(), cx.entity_id());
        let hold = |it: &mut Workspace, cx: &mut Context<_>| it.agent_files(&key, Some(tab), cx);
        let files = self.workspace.update(cx, hold).ok()?;
        let watch = cx.observe(&files, move |this, _, cx| list(this, cx));
        Some((key, files, watch))
    }

    fn new(workspace: WeakEntity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder("Search agents");
            editor
        });
        let edited = cx.subscribe(&query, |_, _, event, cx| {
            if matches!(event, EditorEvent::Edited) {
                cx.notify();
            }
        });
        let agents = Agents::global(cx);
        let learnt = cx.observe(&agents, |this: &mut Self, _, cx| this.learn(cx));
        agents.update(cx, Agents::look);
        let search = query.focus_handle(cx);
        let mut this = Self {
            workspace,
            agents,
            query,
            chosen: None,
            fields: HashMap::new(),
            refused: HashMap::new(),
            is_held: false,
            problem: None,
            scroll: UniformListScrollHandle::new(),
            is_new: false,
            to_name: false,
            is_narrow: false,
            roles: roles::RolesPart::new(window, cx),
            skills: skills::SkillsPart::new(window, cx),
            instructions: instructions::InstructionsPart::new(cx),
            tools: tools::ToolsPart::new(cx),
            given: given::GivenPart::new(window, cx),
            payer: payer::PayerPart::new(cx),
            import: None,
            import_focus: cx.focus_handle(),
            connectors: connectors::ConnectorsPart::new(&search, window, cx),
            providers: providers::ProvidersPart::new(&search, window, cx),
            _subscriptions: vec![edited, learnt],
        };
        this.learn(cx);
        this.read_kept::<KeptConnectors>(cx);
        this.read_kept::<KeptProviders>(cx);
        this
    }

    /// The agents changed. The first is chosen until the user chooses: when it is known which
    /// that is, as those found go before the others.
    fn learn(&mut self, cx: &mut Context<Self>) {
        self.look_for_programs(cx);
        let agents = self.agents.read(cx);
        let is_there = |key: &AgentKey| {
            agents.agent(key).is_some() || agents.unusable().any(|(it, ..)| it == key)
        };
        if !self.chosen.as_ref().is_some_and(is_there) {
            self.chosen = None;
            self.drop_fields();
            if !self.agents.read(cx).is_looking() {
                let first = self.rows(cx).into_iter().find_map(|row| match row {
                    Row::Agent(key) => Some(key),
                    Row::Heading(..) => None,
                });
                self.chosen = first;
            }
        }
        if self.is_new && !self.agents.read(cx).is_looking() {
            self.is_new = false;
            self.scroll_to_chosen(cx);
        }
        cx.notify();
    }

    fn drop_fields(&mut self) {
        self.fields.clear();
        self.refused.clear();
        (self.tools.problem, self.given.problem) = (None, None);
        self.is_held = false;
    }

    /// The agents with every word of what is searched, in the order of [`Agents::listed`], and
    /// the user's own that cannot be used.
    pub(crate) fn rows(&self, cx: &App) -> Vec<Row> {
        let query = self.query.read(cx).buffer().text().to_lowercase();
        let agents = self.agents.read(cx);
        let is_searched = |agent: &DeclaredAgent| {
            let (id, program) = (&agent.key.id, &agent.program);
            let text = format!("{} {id} {program} {}", agent.name, agent.owner_name);
            let text = text.to_lowercase();
            query.split_whitespace().all(|word| text.contains(word))
        };
        let mut found = agents.listed();
        found.retain(|(_, agent)| is_searched(agent));
        let title = |standing| match standing {
            Standing::Ready | Standing::Incomplete => "Installed",
            Standing::Absent => "Available",
            Standing::Unknown => "Being looked for",
        };
        let mut rows = Vec::new();
        for its in found.chunk_by(|(one, _), (next, _)| title(*one) == title(*next)) {
            rows.push(Row::Heading(title(its[0].0), its.len()));
            rows.extend(its.iter().map(|(_, agent)| Row::Agent(agent.key.clone())));
        }
        let is_searched = |name: &str| {
            let name = name.to_lowercase();
            query.split_whitespace().all(|word| name.contains(word))
        };
        let unusable = agents.unusable().filter(|(_, name, _)| is_searched(name));
        let unusable: Vec<_> = unusable.map(|(key, ..)| Row::Agent(key.clone())).collect();
        if !unusable.is_empty() {
            rows.push(Row::Heading("Cannot be used", unusable.len()));
            rows.extend(unusable);
        }
        rows
    }

    /// Shows another agent. What was typed is taken first. If something is refused the first try
    /// goes nowhere, for the user to see why before it is lost.
    pub(crate) fn choose(&mut self, key: AgentKey, cx: &mut Context<Self>) {
        self.problem = None;
        self.import = None;
        self.close_lists();
        if self.chosen.as_ref() != Some(&key) && self.may_leave(cx) {
            self.show(key);
        }
        cx.notify();
    }

    fn show(&mut self, key: AgentKey) {
        self.chosen = Some(key);
        (self.is_new, self.to_name) = (false, false);
        self.problem = None;
        self.import = None;
        self.close_lists();
        self.drop_fields();
    }

    /// Closes the pages that are in the place of an agent's.
    fn close_lists(&mut self) {
        self.connectors.list.is_open = false;
        self.providers.list.is_open = false;
    }

    /// Takes what was typed. Whether the chosen agent may be left: see [`Self::choose`].
    pub(crate) fn may_leave(&mut self, cx: &mut Context<Self>) -> bool {
        for part in Part::ALL {
            self.take_typed(part, cx);
        }
        let may = self.refused.is_empty() || self.is_held;
        self.is_held = !may;
        cx.notify();
        may
    }

    /// Chooses the agent after the chosen one in the list, or the one before.
    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let keys = self.rows(cx).into_iter().filter_map(|row| match row {
            Row::Agent(key) => Some(key),
            Row::Heading(..) => None,
        });
        let keys: Vec<_> = keys.collect();
        let at = keys.iter().position(|it| Some(it) == self.chosen.as_ref());
        let next = match (at, forward) {
            (None, _) => Some(0),
            (Some(at), true) => Some(at + 1),
            (Some(at), false) => at.checked_sub(1),
        };
        if let Some(key) = next.and_then(|at| keys.get(at)) {
            self.choose(key.clone(), cx);
        }
        self.scroll_to_chosen(cx);
    }

    fn scroll_to_chosen(&self, cx: &App) {
        // Where it is with the headings.
        let is_chosen =
            |row: &Row| matches!(row, Row::Agent(key) if Some(key) == self.chosen.as_ref());
        if let Some(at) = self.rows(cx).iter().position(is_chosen) {
            self.scroll.scroll_to_item(at, ScrollStrategy::Top);
        }
    }

    /// The chosen agent, with what the user changed of it once that was read.
    fn shown(&self, cx: &App) -> Option<(DeclaredAgent, Option<Result<AgentOptions, String>>)> {
        let (agents, key) = (self.agents.read(cx), self.chosen.as_ref()?);
        Some((agents.agent(key)?.clone(), agents.options(key).cloned()))
    }

    /// Changes `part` of the chosen agent to the `text` the user wrote or, with `None`, puts it
    /// back. What is refused says why under its field.
    fn change(&mut self, part: Part, text: Option<&str>, cx: &mut Context<Self>) {
        let Some(key) = self.chosen.clone() else {
            return;
        };
        let changed = self.agents.update(cx, |agents, cx| {
            if let (Part::Name, Some(name)) = (part, text) {
                return agents.rename(&key, name, cx);
            }
            let change = |agent: &DeclaredAgent, options: &mut _| part.change(text, agent, options);
            agents.change_options(&key, change, cx)
        });
        match changed {
            Ok(()) => self.give_back(part),
            // It cannot be used any more, which the page says now, without fields.
            Err(_) if self.agents.read(cx).agent(&key).is_none() => self.drop_fields(),
            Err(why) => {
                let before = self.refused.insert(part, why);
                self.is_held &= before.as_ref() == self.refused.get(&part);
            }
        }
        cx.notify();
    }

    /// The field of `part` has again what is kept.
    fn give_back(&mut self, part: Part) {
        self.refused.remove(&part);
        if let Some(field) = self.fields.get_mut(&part) {
            field.given = None;
        }
    }

    /// Takes what was typed in a field, if anything was.
    pub(crate) fn take_typed(&mut self, part: Part, cx: &mut Context<Self>) {
        let Some(field) = self.fields.get(&part) else {
            return;
        };
        let text = field.editor.read(cx).buffer().text();
        if field.given.as_ref().is_none_or(|given| *given == text) {
            // It may have been written back by hand.
            self.refused.remove(&part);
            return;
        }
        self.change(part, Some(&text), cx);
    }

    /// Takes away all that is kept of the chosen agent, also what cannot be read.
    fn put_all_back(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.chosen.clone() else {
            return;
        };
        let changed = self.agents.update(cx, |it, cx| it.forget_options(&key, cx));
        self.drop_fields();
        if let Err(why) = changed {
            self.refused.insert(Part::Command, why);
        }
        cx.notify();
    }

    /// Gives each field of `agent` its text when what is kept is another than it was.
    fn update_fields(
        &mut self,
        agent: &DeclaredAgent,
        options: &AgentOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_custom = agent.key.is_custom();
        let parts = Part::ALL.into_iter().filter(|part| match part {
            Part::Name => agent.key.is_own(),
            Part::Adapter => agent.adapter.is_some(),
            _ => true,
        });
        for part in parts {
            let field = self.fields.entry(part).or_insert_with(|| {
                let editor = cx.new(|cx| {
                    let (mut editor, placeholder) = match part {
                        Part::Name => (Editor::single_line(window, cx), "What you call it"),
                        Part::Command if is_custom => (
                            Editor::single_line(window, cx),
                            "The whole path of a program, or its name",
                        ),
                        Part::Command | Part::Adapter => (
                            Editor::single_line(window, cx),
                            "The whole path of another program",
                        ),
                        Part::Args => (Editor::text_box(window, cx), "No arguments"),
                        Part::Env => (Editor::text_box(window, cx), "NAME=value"),
                    };
                    editor.set_placeholder(placeholder);
                    editor
                });
                let left = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                    this.take_typed(part, cx);
                };
                Field {
                    _blur: cx.on_blur(&editor.focus_handle(cx), window, left),
                    editor,
                    given: None,
                }
            });
            let text = part.text(agent, options);
            if field.given.as_ref() != Some(&text) {
                let document = field.editor.read(cx).document().clone();
                document.update(cx, |document, cx| document.reload(&text, cx));
                field.given = Some(text);
                // What it was about is not there.
                self.refused.remove(&part);
            }
            if part == Part::Name && std::mem::take(&mut self.to_name) {
                // Later: the editor hears then that it was given its text.
                let editor = field.editor.clone();
                window.defer(cx, move |window, cx| {
                    editor.update(cx, |editor, cx| {
                        let all = Selection::new(0, editor.buffer().len());
                        editor.set_selections(all.into(), cx);
                    });
                    editor.focus_handle(cx).focus(window);
                });
            }
        }
    }

    /// The field of `part`, with what is typed in it but not taken, and what puts it back.
    fn render_field(
        &self,
        part: Part,
        options: &AgentOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = xm_theme::colors(cx);
        let Some(field) = self.fields.get(&part) else {
            return div();
        };
        let is_line = matches!(part, Part::Name | Part::Command | Part::Adapter);
        let typed =
            move |this: &mut Self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                match event.keystroke.key.as_str() {
                    "enter" if is_line => this.take_typed(part, cx),
                    // Back to what is kept.
                    "escape" => {
                        this.give_back(part);
                        cx.notify();
                    }
                    _ => {}
                }
            };
        let shown = xm_theme::field(cx)
            .debug_selector(move || format!("agent-field-{part:?}"))
            .w_full()
            .on_key_down(cx.listener(typed))
            .child(field.editor.clone());
        let shown = match is_line {
            true => shown,
            false => {
                let height = field.editor.update(cx, |editor, _| {
                    let lines = editor.rows_drawn(window).clamp(2, 12);
                    let height = editor.options().line_height * lines as f32;
                    editor.set_height(height);
                    height
                });
                shown.items_start().h(height + px(10.0)).py(px(4.0))
            }
        };
        let refused = self.refused.get(&part).map(|why| {
            div()
                .debug_selector(move || format!("agent-refused-{part:?}"))
                .text_color(colors.notification_error)
                .child(format!("Not changed: {why}."))
        });
        // Of a custom one all is the user's: there is nothing to go back to.
        let is_custom = self.chosen.as_ref().is_some_and(AgentKey::is_custom);
        let put_back = (part.is_changed(options) && !is_custom).then(|| {
            let click = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                this.change(part, None, cx);
            });
            small(cx).flex().gap_2().child("Changed.").child(
                link(format!("agent-put-back-{part:?}"), cx)
                    .on_click(click)
                    .child("Put Back"),
            )
        });
        column(5.0)
            .child(shown)
            .children(refused)
            .children(put_back)
    }

    /// One of the programs of an agent: where it is, or how to get it, and the field for
    /// another.
    fn render_program(
        &self,
        part: Part,
        agent: &DeclaredAgent,
        options: &AgentOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = xm_theme::colors(cx);
        let installed = self.agents.read(cx).installed(&agent.key);
        let (title, what, declared, install, found) = match (part, &agent.adapter) {
            (Part::Adapter, Some(adapter)) => (
                "Adapter",
                "The program that xmide talks to, which runs the command.",
                &adapter.program,
                &adapter.install,
                installed.and_then(|it| it.adapter.as_ref()),
            ),
            _ => (
                "Command",
                "The agent's own program.",
                &agent.program,
                &agent.install,
                installed.map(|it| &it.command),
            ),
        };
        let state = div().debug_selector(move || format!("agent-state-{part:?}"));
        let state = match found {
            None => state
                .text_color(colors.text_muted)
                .child("Looking for it..."),
            Some(Installed::Found { path, version }) => {
                let version = match version {
                    Version::Asking => "Asking for its version...".into(),
                    Version::NotAsked => {
                        "Its version is not asked: it runs only when you start the agent".into()
                    }
                    Version::Known(version) => format!("Version {version}"),
                    Version::Unknown => "It does not say its version".into(),
                };
                state
                    .child(recent_folder_label(path))
                    .child(small(cx).child(version))
            }
            Some(Installed::NotFound) if declared.is_empty() => state
                .text_color(colors.notification_warning)
                .child("It has no program yet: say which one below."),
            Some(Installed::NotFound) => {
                let warning = colors.notification_warning;
                let is_chosen = part.is_changed(options) && !agent.key.is_custom();
                let install = install.as_ref().filter(|_| !is_chosen).map(|line| {
                    let workspace = self.workspace.clone();
                    let agents = self.agents.read(cx);
                    let button = install_button(agents, &agent.key, declared, line, workspace, cx);
                    let brings = install_brings(agent, line);
                    let line = install_line(line)
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .bg(colors.input_background);
                    column(4.0)
                        .child("This gets it, in a terminal:")
                        .child(line)
                        .children(brings)
                        .child(button)
                });
                let how = (!is_chosen).then(|| how_to_install(agent, declared, false, cx));
                let what = match is_chosen {
                    // It is that one or none: another of the name is not used in its place.
                    true => "Not found: there is no program at the path you gave.".to_owned(),
                    false => format!("Not found: {declared}"),
                };
                let what = div().text_color(warning).child(what);
                let how = install.or(how.flatten());
                state.child(column(6.0).child(what).children(how))
            }
        };
        section(title, what, cx)
            .child(state)
            .child(self.render_field(part, options, window, cx))
    }

    fn render_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = xm_theme::colors(cx);
        if let Some(unusable) = self.render_unusable(cx) {
            return unusable;
        }
        let Some((agent, options)) = self.shown(cx) else {
            let is_looking = self.agents.read(cx).is_looking();
            let text = match is_looking {
                true => "Looking for the agents of this machine...",
                false => "No agents. A plugin brings them, or you add your own.",
            };
            let nothing = div().text_color(colors.text_muted).child(text);
            return nothing.into_any_element();
        };
        let icon = self.agents.read(cx).icon(&agent.key);
        let title = div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(render_icon(
                icon,
                &agent.name,
                px(32.0),
                colors.text_muted,
                cx,
            ))
            .child(
                div()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(18.0))
                            .font_weight(FontWeight::BOLD)
                            .child(agent.name.clone()),
                    )
                    .child(small(cx).child(self.whose(&agent, cx))),
            );
        let all = column(20.0).child(title);
        let (options, other) = match options {
            None => return all.child("Reading what you changed...").into_any_element(),
            Some(Ok(mut options)) => {
                let other = agent.take_out_others(&mut options);
                (options, other)
            }
            Some(Err(why)) => {
                // Not started as its plugin says: the user said something else.
                let why = format!(
                    "What you changed of it cannot be used, so it is not started, and gets no \
                     tools from xmide: {why}."
                );
                let why = div()
                    .debug_selector(|| "agent-unreadable".into())
                    .text_color(colors.notification_error)
                    .child(why);
                let put_back = xm_theme::button(false, cx)
                    .id("agent-put-all-back")
                    .debug_selector(|| "agent-put-all-back".into())
                    .on_click(cx.listener(|this, _, _, cx| this.put_all_back(cx)))
                    .child("Put All Back");
                // It cannot be read what they said no to: that is said before they press it.
                let also = "It is then as if you had changed nothing. If you had switched off tools \
                            from xmide, they are on again. If you had chosen a key, it has its \
                            own sign-in again.";
                let put_back = column(6.0)
                    .child(div().flex().child(put_back))
                    .child(small(cx).child(also));
                let refused = self.refused.get(&Part::Command);
                let refused = refused.map(|why| format!("Not put back: {why}."));
                let all = all.child(why).child(put_back).children(refused);
                return all.into_any_element();
            }
        };
        self.hold_files(&agent, window, cx);
        self.update_fields(&agent, &options, window, cx);
        let name = agent.key.is_own().then(|| {
            section("Name", "", cx).child(self.render_field(Part::Name, &options, window, cx))
        });
        let other = other.map(|other| {
            let speaker = agent.speaker();
            let text = format!(
                "The arguments and variables you gave were for {other}, and are not used: \
                 it is {speaker} that is started now. What you write below takes their place."
            );
            let forget = link("agent-forget-others".into(), cx)
                .on_click(cx.listener(|this, _, _, cx| this.change(Part::Args, None, cx)))
                .child("Forget Them");
            let text = div().text_color(colors.notification_warning).child(text);
            column(4.0).child(text).child(div().flex().child(forget))
        });
        let agents = self.agents.read(cx);
        let (signed_in, accounts) = (agents.signed_in(&agent.key), agents.accounts(&agent.key));
        let accounts = accounts.map(|it| {
            let lines = accounts_in_words(&it).into_iter().map(|it| div().child(it));
            let block = column(2.0).debug_selector(|| "agent-signed-in-as".into());
            let block = block.px(px(8.0)).py(px(4.0)).rounded(px(5.0));
            block.bg(colors.input_background).children(lines)
        });
        let adapter = agent.adapter.is_some();
        let adapter =
            adapter.then(|| self.render_program(Part::Adapter, &agent, &options, window, cx));
        let to = match adapter.is_some() {
            true => "the adapter",
            false => "the command",
        };
        let args = format!("Given to {to}, one on each line, as they are: no shell reads them.");
        let env = format!(
            "Added to the environment of {to}, as NAME=value, one on each line. Not for keys: \
             those go to the system's keychain, and xmide cannot fill a variable from there yet."
        );
        all.child(self.render_whole_actions(&agent, cx))
            .children(name)
            .child(
                section("Without asking you", "", cx)
                    .debug_selector(|| "agent-unasked".into())
                    .child(agent.unasked_in_words())
                    .child(small(cx).child(
                        "As it comes. Its own settings, a file of the project and what you choose in \
                         a chat can change it.",
                    )),
            )
            .children(self.render_instructions(&agent, window, cx))
            .children(self.render_roles(&agent, window, cx))
            .children(self.render_skills(&agent, window, cx))
            .child(self.render_tools(&agent, &options, window, cx))
            .child(self.render_given(&agent, window, cx))
            .child(self.render_program(Part::Command, &agent, &options, window, cx))
            .children(adapter)
            .child(
                section("Sign-in", "", cx)
                    .debug_selector(|| "agent-sign-in".into())
                    .child(signed_in_in_words(signed_in, &shown_name(&agent.name)))
                    .children(accounts)
                    .child(small(cx).child(
                        "An agent can say it only while it runs. You sign in, and out, in a chat \
                         with it, if it lets you.",
                    )),
            )
            .children(self.render_payers(&agent, window, cx))
            .children(other)
            .child(section("Arguments", args, cx).child(self.render_field(
                Part::Args,
                &options,
                window,
                cx,
            )))
            .child(section("Environment", env, cx).child(self.render_field(
                Part::Env,
                &options,
                window,
                cx,
            )))
            .children(self.render_own_interface(&agent, cx))
            .child(small(cx).child(
                "What you change is for the sessions started from then on; only tools are switched \
                 off at once. It is kept on this machine only, and the settings of a project cannot \
                 change it.",
            ))
            .into_any_element()
    }

    /// The chosen agent, in a page that scrolls.
    fn render_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let border = xm_theme::colors(cx).surface_border;
        let is_narrow = self.is_narrow;
        let chosen = self.render_chosen(window, cx);
        div()
            .id("agents-chosen")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.roles.page)
            .when(is_narrow, |page| page.border_t_1().border_color(border))
            .px(px(24.0))
            .pt(px(if is_narrow { 14.0 } else { 4.0 }))
            .pb(px(24.0))
            .child(chosen)
            .into_any_element()
    }

    fn render_header(&self, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let agents = self.agents.read(cx);
        let is_looking = agents.is_looking();
        let problem = agents.path().and_then(|path| path.problem.clone());
        let problem = problem.map(|why| {
            div()
                .debug_selector(|| "agents-problem".into())
                .text_color(colors.notification_warning)
                .child(format!(
                    "Some agents may be missing here: your shell {why}."
                ))
        });
        let keys =
            |this: &mut Self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<_>| {
                match event.keystroke.key.as_str() {
                    // The search has the keyboard when the user comes back to the tab, and
                    // choosing an agent closes the page of the import.
                    "down" | "up" | "escape" if this.import.is_some() => {
                        this.import_focus.focus(window);
                        this.import_key(event, window, cx);
                    }
                    "down" | "up" | "escape" if this.connectors.list.is_open => {
                        this.connectors.list.focus.focus(window);
                        this.connectors_key(event, window, cx);
                    }
                    "down" | "up" | "escape" if this.providers.list.is_open => {
                        this.providers.list.focus.focus(window);
                        this.providers_key(event, window, cx);
                    }
                    "down" => this.step(true, cx),
                    "up" => this.step(false, cx),
                    _ => {}
                }
            };
        let look = xm_theme::button(false, cx)
            .id("agents-look-again")
            .debug_selector(|| "agents-look-again".into())
            .on_click(cx.listener(|this, _, _, cx| {
                this.agents.update(cx, Agents::look_again);
                this.read_kept::<KeptConnectors>(cx);
                this.read_kept::<KeptProviders>(cx);
            }))
            .child(if is_looking {
                "Looking..."
            } else {
                "Look Again"
            });
        let problem = problem.into_iter().chain(self.problem.as_ref().map(|why| {
            div()
                .debug_selector(|| "agents-not-done".into())
                .text_color(colors.notification_error)
                .child(format!("Not done: {why}."))
        }));
        let search = xm_theme::field(cx)
            .debug_selector(|| "agents-search".into())
            .flex_1()
            // Its words can be read, and what has no room beside it goes under it.
            .min_w(px(125.0))
            .on_key_down(cx.listener(keys))
            .child(self.query.clone());
        column(10.0)
            .flex_none()
            .px(px(24.0))
            .pt(px(16.0))
            .pb(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(search)
                    .child(self.render_add(cx))
                    .child(self.render_import_button(cx))
                    .child(self.render_connectors_button(cx))
                    .child(self.render_providers_button(cx))
                    .child(look),
            )
            .children(problem)
    }

    fn render_row(&self, index: usize, row: &Row, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = xm_theme::colors(cx);
        let line = |chosen, cx: &App| {
            xm_theme::popup_row(chosen, cx)
                .id(("agents-row", index))
                .h(px(30.0))
                .w_full()
                .gap_2()
        };
        let key = match row {
            Row::Heading(title, count) => {
                return line(false, cx)
                    .cursor_default()
                    .text_color(colors.text_muted)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{title} ({count})"));
            }
            Row::Agent(key) => key.clone(),
        };
        let agents = self.agents.read(cx);
        // Not while another page is in the place of its own.
        let has_list = self.connectors.list.is_open || self.providers.list.is_open;
        let is_shown = self.import.is_none() && !has_list;
        let line = line(is_shown && self.chosen.as_ref() == Some(&key), cx);
        let Some(agent) = agents.agent(&key) else {
            let its = agents.unusable().find(|(it, ..)| **it == key);
            let name = its.map(|(_, name, _)| name).unwrap_or_default();
            return line
                .debug_selector(|| format!("agents-row-{}-{}", key.owner, key.id))
                .text_color(colors.text_muted)
                .child(div().flex_1().min_w_0().one_line(name))
                .on_click(cx.listener(move |this, _, _, cx| this.choose(key.clone(), cx)));
        };
        let found = agents.installed(&key);
        let version = found.and_then(|it| it.command.version());
        // Its command is there, and what speaks the protocol for it is not.
        let lacks_adapter = found.is_some_and(|it| {
            it.command.path().is_some() && it.adapter == Some(Installed::NotFound)
        });
        let (note, color) = match lacks_adapter {
            true => ("no adapter".to_owned(), colors.notification_warning),
            false => (version.unwrap_or_default().to_owned(), colors.text_muted),
        };
        let icon = agents.icon(&key);
        line.debug_selector(|| format!("agents-row-{}-{}", key.owner, key.id))
            .child(render_icon(
                icon,
                &agent.name,
                px(16.0),
                colors.text_muted,
                cx,
            ))
            .child(div().flex_1().min_w_0().one_line(agent.name.clone()))
            .child(
                div()
                    .flex_none()
                    .max_w(relative(0.4))
                    .text_size(px(12.0))
                    .text_color(color)
                    .one_line(note),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.choose(key.clone(), cx)))
    }
}

/// Things under each other, with `gap` between them.
pub(crate) fn column(gap: f32) -> Div {
    div().flex().flex_col().min_w_0().gap(px(gap))
}

pub(crate) fn small(cx: &App) -> Div {
    let muted = xm_theme::colors(cx).text_muted;
    div().text_size(px(12.0)).text_color(muted)
}

fn link(id: String, cx: &App) -> Stateful<Div> {
    let selector = id.clone();
    div()
        .id(SharedString::from(id))
        .debug_selector(move || selector)
        .text_color(xm_theme::colors(cx).accent)
        .cursor_pointer()
}

/// A part of what is shown of an agent, with a few words on `what` it is.
pub(crate) fn section(title: &'static str, what: impl Into<SharedString>, cx: &App) -> Div {
    let what = Some(what.into()).filter(|what| !what.is_empty());
    let title = div().font_weight(FontWeight::SEMIBOLD).child(title);
    column(6.0)
        .child(title)
        .children(what.map(|what| small(cx).child(what)))
}

impl Render for AgentsTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        // The page that had the keyboard was closed. First: who else asks for it gets it.
        let is_closed = |this: &Self| {
            (this.import.is_none() && this.import_focus.is_focused(window))
                || this.connectors.list.is_left(window)
                || this.providers.list.is_left(window)
        };
        if is_closed(self) {
            let search = self.query.focus_handle(cx);
            window.defer(cx, move |window, _| search.focus(window));
        }
        let rows = self.rows(cx);
        let nothing = rows.is_empty().then(|| {
            let nothing = div().px(px(10.0)).py_2().text_color(colors.text_muted);
            nothing.child("No agents found")
        });
        let count = rows.len();
        let rows = cx.processor(move |this: &mut Self, range: Range<usize>, _, cx| {
            let shown = range.filter_map(|index| Some((index, rows.get(index)?)));
            let shown = shown.map(|(index, row)| this.render_row(index, row, cx));
            shown.collect::<Vec<_>>()
        });
        // How wide the tab is is known only when it is laid out.
        let this = cx.entity();
        let measure = canvas(
            move |bounds, _, cx| {
                let id = this.entity_id();
                this.update(cx, |this, cx| {
                    let is_narrow = bounds.size.width < NARROW;
                    if this.is_narrow != is_narrow {
                        this.is_narrow = is_narrow;
                        // While the window is drawn a notify asks for no other frame.
                        cx.defer(move |cx| cx.notify(id));
                    }
                });
            },
            |_, (), _, _| {},
        );
        let is_narrow = self.is_narrow;
        let list = div()
            .map(|list| match is_narrow {
                true => list.w_full().h(relative(0.35)).min_h_0().pr(px(14.0)),
                false => list.flex_none().w(relative(0.36)).max_w(px(280.0)).h_full(),
            })
            .pl(px(14.0))
            .flex()
            .flex_col()
            .children(nothing)
            .child(
                uniform_list("agents-rows", count, rows)
                    .track_scroll(self.scroll.clone())
                    .flex_1(),
            );
        let chosen = match self.import.take() {
            Some(import) => {
                let page = self.render_import(&import, window, cx);
                self.import = Some(import);
                page
            }
            None if self.connectors.list.is_open => self.render_connectors(window, cx),
            None if self.providers.list.is_open => self.render_providers(window, cx),
            None => self.render_page(window, cx),
        };
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.editor_background)
            .text_color(colors.text)
            .text_size(px(13.0))
            .child(measure.absolute().size_full())
            .child(self.render_header(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(is_narrow, |body| body.flex_col())
                    .child(list)
                    // In a low window the list gives way: a search in the page stays in view.
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .min_h(px(64.0))
                            .child(chosen),
                    ),
            )
    }
}

impl Workspace {
    /// Agents: Open Agents. Goes to the tab, opened first if there is none.
    pub fn open_agents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.agents_tab.as_ref().and_then(WeakEntity::upgrade);
        let open = open.map(|tab| tab.entity_id());
        if let Some(view) = open.filter(|view| self.pane_of(*view, cx).is_some()) {
            return self.show_tab(view, window, cx);
        }
        let workspace = cx.weak_entity();
        let tab = cx.new(|cx| AgentsTab::new(workspace, window, cx));
        self.agents_tab = Some(tab.downgrade());
        let built = CustomEditorView::new(tab, cx);
        self.open_view_tab("Agents", built, window, cx);
    }
}

#[cfg(all(test, unix))]
pub(crate) mod tests {
    use std::fs;
    use std::path::Path;

    use gpui::{Modifiers, TestAppContext, VisualTestContext, size};

    use super::*;
    use crate::agents::tests::{
        agent, agents_of, key, machine, remove_machine, wait_for_the_look, write_program,
    };
    use crate::tests::open_workspace;
    use crate::{OpenAgents, SessionStore};

    /// Opens the tab, in a window with `agents` and what the machine in `folder` has of them.
    pub(super) fn open<'a>(
        folder: &Path,
        declared: Vec<DeclaredAgent>,
        cx: &'a mut TestAppContext,
    ) -> (Entity<AgentsTab>, &'a mut VisualTestContext) {
        open_in(px(2200.0), folder, declared, cx)
    }

    /// The same in a window this high.
    fn open_in<'a>(
        height: Pixels,
        folder: &Path,
        declared: Vec<DeclaredAgent>,
        cx: &'a mut TestAppContext,
    ) -> (Entity<AgentsTab>, &'a mut VisualTestContext) {
        let agents = agents_of(folder, cx);
        cx.update(|cx| cx.set_global(SessionStore(folder.join("sessions"))));
        agents.update(cx, |it, cx| {
            for agent in declared {
                it.register(agent, cx);
            }
        });
        let (workspace, cx) = open_workspace(cx);
        cx.simulate_resize(size(px(1000.0), height));
        // A field of a window that is not in use is never left.
        cx.update(|window, _| window.activate_window());
        cx.dispatch_action(OpenAgents);
        wait_for_the_look(&agents, cx);
        let tab = workspace.read_with(cx, |it, _| it.agents_tab.clone());
        (tab.unwrap().upgrade().unwrap(), cx)
    }

    pub(crate) fn click(selector: &'static str, cx: &mut VisualTestContext) {
        let bounds = cx.debug_bounds(selector).expect(selector);
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
    }

    /// Types in a field in place of what it has.
    pub(crate) fn write(field: &'static str, text: &str, cx: &mut VisualTestContext) {
        click(field, cx);
        cx.simulate_keystrokes("cmd-a backspace");
        for (at, line) in text.split('\n').enumerate() {
            if at > 0 {
                cx.simulate_keystrokes("enter");
            }
            cx.simulate_input(line);
        }
        cx.run_until_parked();
    }

    /// What is kept of the agent `id`.
    fn kept(tab: &Entity<AgentsTab>, id: &str, cx: &mut VisualTestContext) -> AgentOptions {
        tab.read_with(cx, |tab, cx| {
            let options = tab.agents.read(cx).options(&key("acme", id));
            options.unwrap().clone().unwrap()
        })
    }

    pub(super) fn refused(
        tab: &Entity<AgentsTab>,
        part: Part,
        cx: &mut VisualTestContext,
    ) -> String {
        tab.read_with(cx, |tab, _| tab.refused.get(&part).cloned())
            .unwrap_or_default()
    }

    pub(super) fn chosen(tab: &Entity<AgentsTab>, cx: &mut VisualTestContext) -> String {
        tab.read_with(cx, |tab, _| tab.chosen.as_ref().unwrap().id.to_string())
    }

    #[gpui::test]
    fn the_installed_agents_go_first_and_only_what_is_seen_is_drawn(cx: &mut TestAppContext) {
        let folder = machine("tab-list");
        write_program(&folder.join("zed"), "echo 1.2.3");
        let mut all: Vec<_> = (10..70)
            .map(|at| agent("acme", &format!("a{at}")))
            .collect();
        all.push(agent("acme", "zed"));
        let (tab, cx) = open_in(px(1800.0), &folder, all, cx);
        let rows = tab.read_with(cx, |tab, cx| tab.rows(cx));
        assert_eq!(rows.len(), 63);
        let of = |id: &str| Row::Agent(key("acme", id));
        let first = [
            Row::Heading("Installed", 1),
            of("zed"),
            Row::Heading("Available", 60),
            of("a10"),
        ];
        assert_eq!(rows[..4], first);
        assert_eq!(chosen(&tab, cx), "zed");
        assert!(cx.debug_bounds("agents-row-acme-a10").is_some());
        assert!(cx.debug_bounds("agents-row-acme-a69").is_none());

        // Searched by any words of its name or its plugin's, and chosen with the keys.
        cx.simulate_input("ACME a69");
        let rows = tab.read_with(cx, |tab, cx| tab.rows(cx));
        assert_eq!(rows, [Row::Heading("Available", 1), of("a69")]);
        assert_eq!(
            chosen(&tab, cx),
            "zed",
            "it stays while another is searched"
        );
        cx.simulate_keystrokes("down");
        assert_eq!(chosen(&tab, cx), "a69");

        // Installed meanwhile: found by looking again.
        write_program(&folder.join("a69"), "echo 1.0.0");
        click("agents-look-again", cx);
        let agents = tab.read_with(cx, |tab, _| tab.agents.clone());
        wait_for_the_look(&agents, cx);
        let rows = tab.read_with(cx, |tab, cx| tab.rows(cx));
        assert_eq!(rows[0], Row::Heading("Installed", 1));
        remove_machine(&folder);
    }

    #[gpui::test]
    fn what_an_agent_lacks_is_installed_from_its_page_after_a_question(cx: &mut TestAppContext) {
        let folder = machine("tab-install");
        let mut one = agent("acme", "one");
        one.install = Some("get  one".into());
        one.unasked = Some("Runs commands.\nIt asks *before* the \u{201c}rest\u{201d}.".into());
        one.install_brings = Some("A program\nfor \u{201c}documents\u{201d}. ".repeat(7));
        let (tab, cx) = open(&folder, vec![one], cx);
        // What it does without asking is over the button, and in the question.
        let said = cx.debug_bounds("agent-unasked").unwrap();
        assert!(said.bottom() < cx.debug_bounds("agent-install-one").unwrap().top());
        // And what the command brings besides is between it and the button.
        let brings = cx.debug_bounds("agent-install-brings").unwrap();
        let line = cx.debug_bounds("get\u{2423}\u{2423}one").unwrap();
        assert!(line.bottom() <= brings.top());
        assert!(brings.bottom() <= cx.debug_bounds("agent-install-one").unwrap().top());
        click("agent-install-one", cx);
        let workspace = tab.read_with(cx, |tab, _| tab.workspace.upgrade().unwrap());
        workspace.read_with(cx, |it, _| {
            let command = it.question_folder_shown().concat();
            assert_eq!(command, "get\u{2423}\u{2423}one");
            let (text, _) = it.ssh_question_shown().unwrap();
            // Each part under what it is, in quotation marks that nothing in it ends. What the command
            // brings is the first of all.
            let brings = "A program\u{fffd}for \"documents\". ".repeat(7);
            let whole = format!(
                "What the command also installs or changes:\n\u{201c}{brings}\u{201d}\n\n\
                 The command can do anything you can do on this computer. It runs in a terminal, where \
                 you can stop it.\n\n\
                 What one does without asking you:\n\
                 \u{201c}Runs commands.\u{fffd}It asks *before* the \"rest\".\u{201d}\n\n\
                 The command and the words in quotation marks are from the plugin acme. xmide has not \
                 checked them."
            );
            assert_eq!(text, whole);
        });
        // All of it is in view over the buttons, and nothing says that there is more.
        let end = cx.debug_bounds("ssh-question-end").unwrap();
        assert!(end.bottom() <= cx.debug_bounds("ssh-yes").unwrap().top());
        assert!(cx.debug_bounds("ssh-question-more").is_none());
        assert!(cx.debug_bounds("get\u{2423}\u{2423}one").is_some());
        let agents = tab.read_with(cx, |tab, _| tab.agents.clone());
        assert!(agents.read_with(cx, |it, _| it.installing.contains_key(&key("acme", "one"))));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(agents.read_with(cx, |it, _| it.installing.is_empty()));
        remove_machine(&folder);
    }

    /// Whether it is drawn, and not only was: what is there is as wide as the window leaves it.
    fn is_drawn_now(selector: &'static str, cx: &mut VisualTestContext) -> bool {
        let mut left = |width: f32| {
            cx.simulate_resize(size(px(width), px(2200.0)));
            cx.run_until_parked();
            cx.debug_bounds(selector).map(|it| it.size.width)
        };
        let [first, second, third] = [700.0, 650.0, 600.0].map(&mut left);
        left(1000.0);
        third.is_some() && first != second && second != third && first != third
    }

    /// Of an adapter it is what its own command brings, and nothing is said where the plugin is silent.
    #[gpui::test]
    fn what_a_command_brings_is_said_of_that_command_only(cx: &mut TestAppContext) {
        let folder = machine("tab-brings");
        let mut one = agent("acme", "one");
        one.install = Some("get one".into());
        one.adapter = Some(crate::DeclaredAdapter {
            program: "one-acp".into(),
            args: Vec::new(),
            env: Default::default(),
            command_env: "ONE".into(),
            install: Some("get one-acp".into()),
            install_brings: Some("Another program.".into()),
        });
        let (tab, cx) = open(&folder, vec![one], cx);
        let workspace = tab.read_with(cx, |tab, _| tab.workspace.upgrade().unwrap());
        let mut asked = |button: &'static str| {
            click(button, cx);
            let (text, _) = workspace.read_with(cx, |it, _| it.ssh_question_shown().unwrap());
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            text
        };
        // The title says what it gets. Nothing is quoted, and what is not known is said.
        assert_eq!(
            asked("agent-install-one"),
            "The command can do anything you can do on this computer. It runs in a terminal, where you \
             can stop it.\n\n\
             What one does without asking you:\n\
             Its plugin does not say. The agent may run commands and change files.\n\n\
             The command is from the plugin acme. xmide has not checked it."
        );
        let said = asked("agent-install-one-acp");
        let adapter = "\u{201c}Another program.\u{201d}\n\nThe command is meant to get one-acp, which \
                       one needs. The command can do";
        assert!(said.contains(adapter), "{said}");
        assert!(said.contains("in quotation marks are from the plugin acme."));
        remove_machine(&folder);
    }

    /// With the longest texts and command that a plugin can have.
    #[gpui::test]
    fn what_a_command_brings_is_in_view_and_that_there_is_more_is_said(cx: &mut TestAppContext) {
        let folder = machine("tab-longest");
        let words = |count: usize| "seven77 ".repeat(count / 8 + 1)[..count - 1].to_owned() + ".";
        let mut one = agent("acme", "one");
        one.install = Some(format!("get {}", words(196)));
        one.install_brings = Some(words(300));
        one.unasked = Some(words(500));
        let (tab, cx) = open(&folder, vec![one], cx);
        click("agent-install-one", cx);
        let bounds =
            |what: &'static str, cx: &mut VisualTestContext| cx.debug_bounds(what).unwrap();
        for height in [800.0, 600.0, 320.0] {
            cx.simulate_resize(size(px(1200.0), px(height)));
            cx.run_until_parked();
            let words = bounds("ssh-question-words", cx);
            let yes = bounds("ssh-yes", cx);
            assert!(words.bottom() <= yes.top() && yes.bottom() < px(height));
            let is_whole = bounds("ssh-question-end", cx).bottom() <= words.bottom() + px(1.0);
            assert_eq!(is_whole, height == 800.0, "{height}");
        }
        assert!(bounds("ssh-question-more", cx).right() <= bounds("ssh-no", cx).left());
        // To the end of it, and there is no more.
        let at = bounds("ssh-question-words", cx).center();
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: at,
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(-2000.0))),
            ..Default::default()
        });
        cx.run_until_parked();
        let end = bounds("ssh-question-end", cx).bottom();
        assert!(end <= bounds("ssh-question-words", cx).bottom() + px(1.0));
        let workspace = tab.read_with(cx, |tab, _| tab.workspace.upgrade().unwrap());
        assert!(!workspace.read_with(cx, |it, _| it.question_has_more()));
        remove_machine(&folder);
    }

    #[gpui::test]
    fn without_a_command_the_plugin_says_how_and_a_click_opens_the_page(cx: &mut TestAppContext) {
        let folder = machine("tab-how");
        let page = format!("https://example.com/{}", "install/".repeat(22));
        let mut one = agent("acme", "one");
        one.how_to_install = Some(crate::HowToInstall {
            says: "By a \u{201c}script\u{201d}.".into(),
            page: Some(page.clone()),
        });
        let mut two = agent("acme", "two");
        two.how_to_install = Some(crate::HowToInstall {
            says: "Nobody knows.".into(),
            page: None,
        });
        let (tab, cx) = open(&folder, vec![one, two, agent("acme", "three")], cx);
        let how = cx.debug_bounds("agent-how-to-install").unwrap();
        // All of a long address is in the page, in several lines.
        let link = cx.debug_bounds("agent-how-page").unwrap();
        assert!(link.size.height > px(30.0) && link.right() <= how.right());
        assert!(cx.debug_bounds("agent-install-one").is_none());
        // Neither is it opened by what is beside it, nor by a key.
        cx.simulate_click(
            how.origin + gpui::point(px(3.0), px(3.0)),
            Modifiers::default(),
        );
        cx.simulate_keystrokes("enter");
        assert_eq!(cx.opened_url(), None);
        click("agent-how-page", cx);
        assert_eq!(cx.opened_url(), Some(page));

        click("agents-row-acme-two", cx);
        assert!(is_drawn_now("agent-how-to-install", cx));
        assert!(!is_drawn_now("agent-how-page", cx));
        click("agents-row-acme-three", cx);
        assert!(!is_drawn_now("agent-how-to-install", cx));

        // The user chose another program: the plugin says nothing of that one.
        click("agents-row-acme-one", cx);
        assert!(is_drawn_now("agent-how-page", cx));
        write("agent-field-Command", "/nowhere/one", cx);
        click("agent-field-Env", cx);
        let agents = tab.read_with(cx, |tab, _| tab.agents.clone());
        wait_for_the_look(&agents, cx);
        assert!(!is_drawn_now("agent-how-to-install", cx));
        remove_machine(&folder);
    }

    #[gpui::test]
    fn what_is_typed_is_kept_for_its_agent_and_put_back(cx: &mut TestAppContext) {
        let folder = machine("tab-change");
        write_program(&folder.join("one"), "echo 1.0.0");
        write_program(&folder.join("mine"), "echo 2.0.0");
        let mut one = agent("acme", "one");
        one.args = vec!["acp".into()];
        let (tab, cx) = open(&folder, vec![one, agent("acme", "two")], cx);
        let agents = tab.read_with(cx, |tab, _| tab.agents.clone());

        // Taken when another field gets the keyboard.
        write("agent-field-Args", "acp\n--say\na b", cx);
        click("agent-field-Env", cx);
        let args = ["acp", "--say", "a b"].map(str::to_owned);
        assert_eq!(kept(&tab, "one", cx).args.as_deref(), Some(&args[..]));

        // A secret is not kept, nor lost before the user was told.
        write("agent-field-Env", "MY_TOKEN=hush", cx);
        click("agents-row-acme-two", cx);
        assert_eq!(chosen(&tab, cx), "one");
        assert!(refused(&tab, Part::Env, cx).contains("keychain"));
        assert!(cx.debug_bounds("agent-refused-Env").is_some());
        assert_eq!(kept(&tab, "one", cx).env, None);
        for file in fs::read_dir(folder.join("sessions/agents")).unwrap() {
            let text = fs::read_to_string(file.unwrap().path()).unwrap();
            assert!(!text.contains("hush"), "{text}");
        }
        // The second time it is left.
        click("agents-row-acme-two", cx);
        assert_eq!(chosen(&tab, cx), "two");
        click("agents-row-acme-one", cx);
        write("agent-field-Env", "MY_TOKEN=hush", cx);
        click("agent-field-Args", cx);
        assert!(refused(&tab, Part::Env, cx).contains("keychain"));
        click("agent-field-Env", cx);
        cx.simulate_keystrokes("escape");
        assert_eq!(refused(&tab, Part::Env, cx), "");
        for (text, is_refused) in [("MY_TOKEN=hush", true), ("", false)] {
            write("agent-field-Env", text, cx);
            click("agent-field-Args", cx);
            assert_eq!(!refused(&tab, Part::Env, cx).is_empty(), is_refused);
        }

        // What is typed is of the agent it was typed for, also if another is chosen at once.
        write("agent-field-Env", "LOG=1", cx);
        click("agents-row-acme-two", cx);
        assert_eq!(chosen(&tab, cx), "two");
        let env = [("LOG".to_owned(), "1".to_owned())].into();
        assert_eq!(kept(&tab, "one", cx).env, Some(env));
        assert_eq!(kept(&tab, "two", cx), AgentOptions::default());
        click("agents-row-acme-one", cx);

        // Another program: it is looked for, and is that one or none.
        let version = |cx: &mut VisualTestContext| {
            wait_for_the_look(&agents, cx);
            agents.read_with(cx, |it, _| {
                let found = it.installed(&key("acme", "one")).unwrap();
                found.command.version().map(str::to_owned)
            })
        };
        let mine = folder.join("mine").display().to_string();
        write("agent-field-Command", &mine, cx);
        cx.simulate_keystrokes("enter");
        assert_eq!(version(cx).as_deref(), Some("2.0.0"));
        write("agent-field-Command", "one", cx);
        cx.simulate_keystrokes("enter");
        assert!(refused(&tab, Part::Command, cx).contains("whole path"));
        fs::remove_file(folder.join("mine")).unwrap();
        click("agents-look-again", cx);
        assert_eq!(version(cx), None);

        click("agent-put-back-Command", cx);
        assert_eq!(version(cx).as_deref(), Some("1.0.0"));
        assert_eq!(refused(&tab, Part::Command, cx), "");
        click("agent-put-back-Args", cx);
        click("agent-put-back-Env", cx);
        assert_eq!(kept(&tab, "one", cx), AgentOptions::default());
        let files = fs::read_dir(folder.join("sessions/agents")).unwrap();
        assert_eq!(files.count(), 0);
        remove_machine(&folder);
    }

    #[gpui::test]
    fn the_list_goes_along_with_the_chosen_agent(cx: &mut TestAppContext) {
        let folder = machine("tab-low");
        // Some are installed, so there are two headings.
        for id in ["a12", "a14"] {
            write_program(&folder.join(id), "echo 1.0.0");
        }
        let ids = (10..50).map(|at| format!("a{at}"));
        let all = ids.map(|id| agent("acme", &id)).collect();
        let (tab, cx) = open_in(px(420.0), &folder, all, cx);
        // Whether the row of the chosen agent is whole in the list.
        let is_seen = |cx: &mut VisualTestContext| {
            tab.read_with(cx, |tab, cx| {
                let chosen = Row::Agent(tab.chosen.clone().unwrap());
                let at = tab.rows(cx).iter().position(|row| *row == chosen);
                let state = tab.scroll.0.borrow();
                let height = state.base_handle.bounds().size.height;
                let top = px(30.0) * at.unwrap() as f32 + state.base_handle.offset().y;
                assert!(height > px(30.0) && height < px(400.0), "{height}");
                top >= px(0.0) && top + px(30.0) <= height
            })
        };
        for (key, last) in [("down", "a49"), ("up", "a12")] {
            for _ in 0..45 {
                cx.simulate_keystrokes(key);
                cx.run_until_parked();
                assert!(is_seen(cx), "{key} to {}", chosen(&tab, cx));
            }
            assert_eq!(chosen(&tab, cx), last);
        }
        remove_machine(&folder);
    }

    #[gpui::test]
    fn what_another_ide_changed_stays_and_what_was_for_another_program_is_told(
        cx: &mut TestAppContext,
    ) {
        let folder = machine("tab-others");
        write_program(&folder.join("one"), "echo 1.0.0");
        let (tab, cx) = open(&folder, vec![agent("acme", "one")], cx);
        let store = xm_project::KeptAgentOptions::new(&folder.join("sessions"));
        let theirs = AgentOptions {
            env: Some([("LOG".to_owned(), "1".to_owned())].into()),
            given_to: Some("one".into()),
            ..AgentOptions::default()
        };
        store.write("acme", "one", &theirs).unwrap();
        write("agent-field-Args", "--mine", cx);
        click("agent-field-Command", cx);
        let both = AgentOptions {
            args: Some(vec!["--mine".into()]),
            ..theirs
        };
        assert_eq!(store.read("acme", "one"), Ok(both.clone()));
        assert_eq!(kept(&tab, "one", cx), both);

        // Its plugin has another program now.
        assert!(cx.debug_bounds("agent-forget-others").is_none());
        let agents = tab.read_with(cx, |tab, _| tab.agents.clone());
        let mut changed = agent("acme", "one");
        changed.program = "two".into();
        agents.update(cx, |it, cx| {
            it.unregister_owner("acme", cx);
            it.register(changed, cx);
        });
        wait_for_the_look(&agents, cx);
        assert_eq!(kept(&tab, "one", cx), both);
        click("agent-forget-others", cx);
        assert_eq!(kept(&tab, "one", cx), AgentOptions::default());
        remove_machine(&folder);
    }

    #[gpui::test]
    fn what_cannot_be_read_is_told_and_can_be_put_back(cx: &mut TestAppContext) {
        let folder = machine("tab-unreadable");
        let options = AgentOptions {
            args: Some(Vec::new()),
            ..AgentOptions::default()
        };
        let sessions = folder.join("sessions");
        let store = xm_project::KeptAgentOptions::new(&sessions);
        store.write("acme", "one", &options).unwrap();
        for file in fs::read_dir(sessions.join("agents")).unwrap() {
            fs::write(file.unwrap().path(), "?").unwrap();
        }
        let (tab, cx) = open(&folder, vec![agent("acme", "one")], cx);
        assert!(cx.debug_bounds("agent-unreadable").is_some());
        assert!(cx.debug_bounds("agent-field-Command").is_none());
        click("agent-put-all-back", cx);
        assert_eq!(kept(&tab, "one", cx), AgentOptions::default());
        assert!(cx.debug_bounds("agent-field-Command").is_some());
        assert_eq!(store.read("acme", "one"), Ok(AgentOptions::default()));
        remove_machine(&folder);
    }
}
