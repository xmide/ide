//! The Agents panel of the secondary side dock: a chat with one coding agent.
//!
//! It is on the other side of the code from the Explorer, where VS Code has its chat: a rail
//! panel (decision-39) would take the place of the files the agent works on. As the Outline, it
//! is shown when it is asked for (Show Agents), and nothing is looked for or started before.
//!
//! Without a chat it lists the agents to choose one, those that can be started first
//! (`agents_panel/offered.rs`), each with the way to its past chats (`agents_panel/past.rs`), and
//! has the way to the Agents screen for the others; the keyboard goes through all of that
//! (`agents_panel/choice.rs`). With one it
//! has the conversation (`agent_messages.rs`), what went wrong if something did, the ways to sign
//! in when the user has to (`agents_panel/account.rs`), its subagents
//! (`agents_panel/children.rs`), the files they edited (`agents_panel/edited.rs`), what the agent asks (`agent_question.rs`),
//! and the box the user writes in: Enter sends what is there, Shift-Enter makes a line. Under it
//! is what can be chosen in the session, as the model (`agent_options.rs`), with what a role of the
//! project has when one is (`agents_panel/role.rs`), and over it, while a
//! `/` is written at its start, the commands of the agent (`agent_commands.rs`), or the files of
//! the project while one is named with an `@`, which go with the prompt (`agent_files.rs`). What
//! is said while the agent works waits over the box (`agent_waiting.rs`). A message that was sent
//! can be edited, in a new chat (`agents_panel/edit.rs`). The chat itself (`agent_chat.rs`) goes on
//! while the panel is not in view. A window can have several, each with a panel as this
//! (`agent_chats.rs`).

use std::time::Instant;

use gpui::{
    AnyElement, AnyView, App, ClickEvent, Context, Div, Entity, EntityInputHandler, FocusHandle,
    Focusable, KeyDownEvent, KeyUpEvent, MouseButton, Pixels, Render, SharedString, Stateful,
    Subscription, WeakEntity, Window, canvas, div, list, prelude::*, px,
};
use xm_agents::{Content, SessionState};
use xm_editor::{Editor, EditorEvent, EditorOptions, MoveToBufferStart};
use xm_icons::Icon;
use xm_markdown::{CodeHighlighter, harmless};
use xm_theme::{OneLine, ThemeColors};

use crate::activity_bar::PanelDock;
use crate::agent_chat::{AgentChat, Aim, Chat, ChatState};
use crate::agent_chats::{AgentChats, new_chat_button};
use crate::agent_commands::Commands;
use crate::agent_files::PromptFiles;
use crate::agent_install::{how_to_install, install_brings, install_button, install_line};
use crate::agent_messages::Messages;
use crate::agent_options::Selectors;
use crate::agent_pictures::Pictures;
use crate::agent_prompt_pictures::{PromptPictures, with_text};
use crate::agent_question::Question;
use crate::agent_terminal::terminal_button;
use crate::agent_unsaved::BeforePrompt;
use crate::agent_waiting::Waiting;
use crate::agents_tab::providers::ProvidersChanged;
use crate::icon_button::row_button;
use crate::owner_icons::render_icon;
use crate::shown_folder::{folder_name, shortened};
use crate::{
    AgentKey, Agents, CloseActiveTab, DeclaredAgent, NoLaunch, SendPrompt, SourceControl, Workspace,
};

mod account;
mod away;
mod children;
mod choice;
mod edit;
mod edited;
mod new_version;
mod offered;
mod opened;
mod paid_by;
mod past;
pub(crate) mod role;
mod rules;
pub(crate) mod skill;

use choice::{Choice, link, marked};
use skill::SkillCommands;

pub(crate) use account::{accounts_in_words, signed_in_in_words};
pub(crate) use children::{
    NEEDS_YOU, State, Whole, asking_and_others, how_they_go, in_states, in_words, name_in_line,
    not_there, plan_beside, state_in_count, state_in_word,
};
pub(crate) use edit::EDIT;

/// How many lines of a prompt are shown; with more it scrolls.
const MOST_LINES: usize = 10;
/// How many of the last lines an agent printed are shown when it fails.
const PRINTED_LINES: usize = 12;
/// And how much of each, in letters.
const PRINTED_LENGTH: usize = 300;
/// How much of what went wrong is shown, in letters.
const PROBLEM_LENGTH: usize = 600;
/// How high that is at most, with what the agent said and printed: with more it scrolls.
const PROBLEM_HEIGHT: Pixels = px(220.0);
/// How much of what the agent does without asking is in view, at least, if the user can have read it.
const READABLE: Pixels = px(48.0);

const TEXT: Pixels = px(12.0);

pub struct AgentsPanel {
    pub(crate) workspace: WeakEntity<Workspace>,
    pub(crate) chat: Entity<AgentChat>,
    pub(crate) messages: Messages,
    pub(crate) prompt: Entity<Editor>,
    pub(crate) unsaved: BeforePrompt,
    pub(crate) waiting: Waiting,
    pub(crate) pictures: Pictures,
    /// The pictures that go with what is written.
    pub(crate) attached: PromptPictures,
    offered: offered::Offered,
    choices: choice::Choices,
    account: account::Account,
    children: children::Children,
    edits: edit::Edits,
    edited: Option<edited::List>,
    past: past::Past,
    paid_by: paid_by::Choice,
    payers: paid_by::Payers,
    role: role::ChosenRole,
    pub(crate) focus_handle: FocusHandle,
    /// What the agent asks, as it is drawn, and how many were so far.
    pub(crate) question: Option<Question>,
    pub(crate) questions: usize,
    pub(crate) question_focus: FocusHandle,
    /// What can be chosen in the session.
    pub(crate) selectors: Selectors,
    /// The commands of the agent, or files, while one is written.
    pub(crate) commands: Commands,
    /// Whose skills they are.
    pub(crate) skills: SkillCommands,
    /// Whether how full the context is, and the cost, are shown in a line.
    pub(crate) is_usage_open: bool,
    /// The files that go with what is written.
    pub(crate) files: PromptFiles,
    /// When Enter came last to a question, or again since, until it is up or another key is down.
    pub(crate) enter_down: Option<Instant>,
    /// When Enter came last, for whatever it was, until it is up or another key is down.
    pub(crate) enter_last: Option<Instant>,
    /// The font of code, as of this draw.
    pub(crate) code_font: SharedString,
    _changed: [Subscription; 8],
}

impl AgentsPanel {
    /// The id the panel is registered under.
    pub const ID: &'static str = "agents";

    /// What the keys that apply only while the keyboard is in the panel are bound in, also in a box
    /// of it: with less, the keys that apply everywhere come first there.
    pub const KEY_CONTEXT: &'static str = "Agents || (Agents > Editor)";
    /// And those only while a prompt is written.
    pub const PROMPT_KEY_CONTEXT: &'static str = "AgentPrompt > Editor";

    /// What to give [`SecondarySidePanelRegistry`](crate::SecondarySidePanelRegistry)'s
    /// `register`.
    pub fn build() -> impl Fn(WeakEntity<Workspace>, &mut Window, &mut App) -> AnyView + 'static {
        |workspace, window, cx| {
            let its = workspace.clone();
            let chats = cx.new(|cx| AgentChats::new(its, window, cx));
            // The window ends the agents when it closes, and says when one waits for an answer. It
            // is being updated now.
            let of_window = chats.clone();
            cx.defer(move |cx| {
                let _ = workspace.update(cx, |it, _| it.agent_chats = Some(of_window));
            });
            chats.into()
        }
    }

    /// What to give [`SecondarySidePanelRegistry`](crate::SecondarySidePanelRegistry)'s
    /// `set_focus`.
    pub fn focus() -> impl Fn(&AnyView, &mut Window, &mut App) + 'static {
        |view, window, cx| {
            if let Ok(chats) = view.clone().downcast::<AgentChats>() {
                let handle = chats.read(cx).focus_handle(cx);
                window.focus(&handle);
            }
        }
    }

    pub(crate) fn new(
        workspace: WeakEntity<Workspace>,
        chat: Entity<AgentChat>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let prompt = cx.new(|cx| Editor::text_box(window, cx));
        prompt.update(cx, |it, _| it.set_placeholder("Ask, or say what to do"));
        let agents = Agents::global(cx);
        let this = cx.weak_entity();
        // Only the last key that went down is repeated.
        let keys = cx.intercept_keystrokes(move |event, _, cx| {
            let is_enter = event.keystroke.key == "enter";
            let now = cx.background_executor().now();
            let _ = this.update(cx, |it, _| {
                it.enter_last = is_enter.then_some(now);
                it.enter_down = it.enter_down.filter(|_| is_enter);
            });
        });
        let mut this = Self {
            workspace,
            messages: Messages::new(cx),
            focus_handle: cx.focus_handle(),
            question: None,
            questions: 0,
            question_focus: cx.focus_handle(),
            selectors: Selectors::default(),
            commands: Commands::default(),
            skills: SkillCommands::default(),
            is_usage_open: false,
            files: PromptFiles::default(),
            enter_down: None,
            enter_last: None,
            code_font: SharedString::default(),
            _changed: [
                cx.observe(&chat, |this: &mut Self, _, cx| {
                    this.follow_waiting(cx);
                    this.follow_role(cx);
                    this.follow_edit(cx);
                    this.payers
                        .put_back(this.chat.update(cx, |it, _| it.not_begun.take()));
                    // Before what that puts in the box, which the box has only later.
                    let this = cx.weak_entity();
                    cx.defer(move |cx| {
                        let _ = this.update(cx, Self::write_unsent);
                    });
                    cx.notify();
                }),
                cx.observe(&agents, |_, _, cx| cx.notify()),
                cx.observe_global::<SourceControl>(Self::look_beside),
                cx.observe_global::<ProvidersChanged>(Self::read_payers),
                // It may be higher now.
                cx.observe(&prompt, |_, _, cx| cx.notify()),
                cx.subscribe(&prompt, |this, _, event, cx| {
                    if matches!(event, EditorEvent::Edited) {
                        this.command_written(cx);
                    }
                }),
                cx.observe_global::<CodeHighlighter>(|this, cx| {
                    this.read_again();
                    cx.notify();
                }),
                keys,
            ],
            chat,
            prompt,
            unsaved: BeforePrompt::default(),
            waiting: Waiting::default(),
            pictures: Pictures::default(),
            attached: PromptPictures::default(),
            offered: offered::Offered::default(),
            choices: choice::Choices::default(),
            account: account::Account::default(),
            children: children::Children::default(),
            edits: edit::Edits::default(),
            edited: None,
            past: past::Past::new(cx),
            paid_by: paid_by::Choice::default(),
            payers: paid_by::Payers::default(),
            role: role::ChosenRole::default(),
        };
        this.read_payers(cx);
        this
    }

    /// Sends `text`, which is written there, with the files and pictures that go with it.
    pub(crate) fn send_text(&mut self, text: String, others: Vec<Content>, cx: &mut Context<Self>) {
        let content = with_text(&text, others.clone());
        let sending = self.chat.update(cx, |chat, cx| chat.send(content, cx));
        self.waiting.is_sending = true;
        let of = self.messages.of();
        cx.spawn(async move |this, cx| {
            let is_sent = sending.await;
            let _ = this.update(cx, |this, cx| {
                this.waiting.is_sending = false;
                if !is_sent {
                    return;
                }
                this.attached.were_sent(&others);
                // A subagent may be read by now.
                if let Some(messages) = this.messages_of(of) {
                    messages.go_to_end();
                }
                this.prompt.update(cx, |prompt, cx| {
                    // What was typed meanwhile is of the next one.
                    if prompt.buffer().text() == text {
                        let document = prompt.document().clone();
                        document.update(cx, |document, cx| document.reload("", cx));
                    }
                });
            });
            // The agent may have refused it already: into the box that is empty now.
            let _ = this.update(cx, Self::write_unsent);
        })
        .detach();
    }

    fn start(&mut self, agent: AgentKey, aim: Aim, window: &mut Window, cx: &mut Context<Self>) {
        // It is so again when the chat is left.
        self.choices.last = Some(match aim {
            Aim::New => Choice::Agent(agent.clone()),
            _ => Choice::Past(agent.clone()),
        });
        let payer = self.payers.take_next(&agent);
        let (own, chat) = (self.chat.entity_id(), self.chat.read(cx));
        let list = chat.list_beside(own, &agent, cx);
        if let Some(list) = list.filter(|_| aim == Aim::Past && payer.is_none()) {
            // It is asked for again as it is shown.
            return self.go_to_open(list.entity_id(), window, cx);
        }
        self.begin(window, cx, |chat, cx| match payer {
            Some(it) => chat.start_paid_by(agent, aim, it.as_deref(), cx),
            None => chat.start(agent, aim, cx),
        });
    }

    fn begin(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        start: impl FnOnce(&mut AgentChat, &mut Context<AgentChat>),
    ) {
        // It was of the agent before.
        self.attached.problem = None;
        self.chat.update(cx, start);
        // The question about the folder takes the keyboard, and gives it back.
        window.focus(&self.focus_handle(cx));
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();
        // It looks at this panel, which is being updated.
        window.defer(cx, move |window, cx| {
            let _ = workspace.update(cx, |it, cx| it.leave_agent_chat(window, cx));
        });
    }

    /// Does `then` in the main window, where the tabs open: the panel can be out of it.
    fn in_main_window(
        &self,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
    ) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let main = workspace.read(cx).main_window;
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, window, cx| {
                window.activate_window();
                workspace.update(cx, |it, cx| then(it, window, cx));
            });
        });
    }

    /// Why no agent can be chosen in this window, if so.
    fn not_offered(&self, cx: &App) -> Option<String> {
        let workspace = self.workspace.upgrade()?;
        let workspace = workspace.read(cx);
        if let Some(why) = workspace.not_here("Working with agents") {
            return Some(why);
        }
        let none = "Open a folder to work with an agent in it.";
        workspace.project().is_none().then(|| none.into())
    }

    /// The agents there are, to choose one.
    fn render_agents(&mut self, colors: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let root = div().flex_1().min_h_0().p_3().flex().flex_col().gap_2();
        if let Some(why) = self.not_offered(cx) {
            return root
                .text_color(colors.text_muted)
                .child(why)
                .into_any_element();
        }
        let agents = Agents::global(cx);
        // Later: it tells who observes it, as this panel does.
        let looking = agents.clone();
        cx.defer(move |cx| looking.update(cx, |it, cx| it.look(cx)));
        let agents = agents.read(cx);
        self.offered.update(agents, cx);
        let workspace = self.workspace.upgrade();
        let folder = workspace.and_then(|it| {
            let project = it.read(cx).project()?;
            Some(folder_name(project.entry(project.root()).path()))
        });
        let now = cx.background_executor().now();
        self.choices
            .update(&self.offered, &self.payers, agents, folder.clone(), now);
        let rows = self.offered.rows.iter().filter_map(|(key, missing)| {
            let (agent, missing) = (agents.agent(key)?, missing.clone());
            let installed = agents.installed(&agent.key);
            let version = installed.and_then(|it| it.command.version());
            Some(self.render_agent(agent, version, missing, agents, colors, cx))
        });
        let rows: Vec<_> = rows.collect();
        let problem = agents.path().and_then(|it| it.problem.clone());
        // It is asked for as this is drawn, and is on its way then.
        let is_looking = agents.is_looking() || !agents.is_all_known();
        let others = self.offered.others_in_words();
        // Beside agents to choose it is quiet, and without them it is what there is to do.
        let color = match rows.is_empty() {
            true => colors.accent,
            false => colors.text_muted,
        };
        let to_screen = |text: String| {
            let link = link(self.is_chosen(&Choice::Others), colors);
            link.id("agents-others")
                .debug_selector(|| "agents-others".into())
                .text_color(color)
                .cursor_pointer()
                .hover(|it| it.underline())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.in_main_window(cx, Workspace::open_agents);
                }))
                .child(text)
        };
        if self.offered.is_nothing(agents) {
            let none = "There are no agents. They come with plugins, or you add your own in the \
                        Agents screen.";
            let none = div().debug_selector(|| "agents-none".into()).child(none);
            return root
                .text_color(colors.text_muted)
                .child(none)
                .child(to_screen("Open the Agents screen".into()))
                .into_any_element();
        }
        let notice = self.chat.read(cx).notice.clone();
        let warning = |text: String| div().text_color(colors.notification_warning).child(text);
        let look = link(self.is_chosen(&Choice::Look), colors)
            .id("agents-look-again")
            .debug_selector(|| "agents-look-again".into())
            .text_color(colors.text_muted)
            .child(match is_looking {
                true => "Looking for the agents of this machine\u{2026}",
                false => "Look for them again",
            })
            .when(!is_looking, |it| {
                it.cursor_pointer()
                    .hover(|it| it.underline())
                    .on_click(|_, _, cx| {
                        Agents::global(cx).update(cx, |it, cx| it.look_again(cx));
                    })
            });
        let others = others.map(to_screen);
        let heading = self.offered.heading(folder, is_looking);
        let before = usize::from(notice.is_some()) + usize::from(heading.is_some());
        self.choices.show(&self.offered, before);
        root.id("agents-list")
            .overflow_y_scroll()
            .track_scroll(&self.choices.scroll)
            // Before what is under it hears of the button.
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                if this.offered.is_new(cx) {
                    cx.stop_propagation();
                }
            }))
            .children(notice.map(warning))
            .children(heading)
            .children(rows)
            .children(others)
            .children(problem.map(|it| warning(format!("Some may be missing. {it}"))))
            .child(look)
            .into_any_element()
    }

    fn render_agent(
        &self,
        agent: &DeclaredAgent,
        version: Option<&str>,
        missing: Option<NoLaunch>,
        agents: &Agents,
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let is_there = missing.is_none();
        let color = if is_there {
            colors.text
        } else {
            colors.text_muted
        };
        let name = div().flex_1().min_w_0().one_line(agent.name.clone());
        let icon = agents.icon(&agent.key);
        let is_chosen = |it: fn(AgentKey) -> Choice| self.is_chosen(&it(agent.key.clone()));
        let terminal = terminal_button(agents, &agent.key, self.workspace.clone(), cx);
        let terminal = terminal.map(|it| marked(it, is_chosen(Choice::Terminal), colors));
        let line = div()
            .flex()
            .items_center()
            .gap_2()
            .child(render_icon(icon, &agent.name, px(16.0), color, cx))
            .child(name)
            .children(version.map(|it| {
                let version = SharedString::from(it.to_owned());
                div().text_color(colors.text_muted).child(version)
            }))
            .children(terminal);
        // What is missing, and how to get it.
        let missing = missing.and_then(|missing| {
            let (what, program, install) = match missing {
                NoLaunch::NotFound { program, install } => {
                    (format!("Not found: {program}"), program, install)
                }
                NoLaunch::Options(why) => {
                    (format!("It cannot be started: {why}"), String::new(), None)
                }
                // Said once for all of them.
                NoLaunch::NotLooked | NoLaunch::Gone => return None,
            };
            let page = agent.how_to_get(&program).and_then(|it| it.page.clone());
            let page = page.map(|it| Choice::Page(agent.key.clone(), it));
            let is_page_chosen = page.is_some_and(|it| self.is_chosen(&it));
            let without = how_to_install(agent, &program, is_page_chosen, cx);
            let without = without.filter(|_| install.is_none());
            let how = install.map(|install| {
                let line = install_line(&install).font_family(self.code_font.clone());
                let workspace = self.workspace.clone();
                let button = install_button(agents, &agent.key, &program, &install, workspace, cx);
                let its = Choice::Install(agent.key.clone(), program, install.clone());
                let button = link(self.is_chosen(&its), colors).child(button);
                let button = div().flex().child(button);
                let brings = install_brings(agent, &install);
                let how = div().child("Get it with:").child(line);
                how.children(brings).child(button)
            });
            Some(div().pl(px(24.0)).child(what).children(how.or(without)))
        });
        let id = format!("agent-{}-{}", agent.key.owner, agent.key.id);
        let key = agent.key.clone();
        marked(div(), is_chosen(Choice::Agent), colors)
            .id(SharedString::from(id.clone()))
            .debug_selector(|| id)
            // The line is as wide as the row then, and its button at the end.
            .flex()
            .flex_col()
            .px_2()
            .py(px(6.0))
            .border_1()
            .border_color(match is_chosen(Choice::Agent) {
                true => colors.accent,
                false => colors.border,
            })
            .text_color(color)
            .child(line)
            .children(missing)
            .children(is_there.then(|| {
                let payer = self.render_payer_link(&agent.key, agents, cx);
                self.render_past_link(&agent.key, cx).children(payer)
            }))
            .children(self.render_payers(&agent.key, agents, colors, cx))
            .when(is_there, |it| {
                let hovered = colors.list_selection_background;
                it.cursor_pointer()
                    .hover(move |it| it.bg(hovered))
                    .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                        // The second one can be for who pays, which was here until the first.
                        if click.click_count() == 1 {
                            this.start(key.clone(), Aim::New, window, cx);
                        }
                    }))
            })
    }

    /// Has the messages as they are in the conversation that is seen.
    fn follow_messages(&mut self, cx: &mut Context<Self>) {
        let chat = self.chat.clone();
        chat.update(cx, |chat, cx| {
            if let Some((chat, session)) = chat.chat().and_then(|it| Some((it, it.seen()?))) {
                let of = (chat.number, chat.open_subagent().map(|it| it.key));
                self.messages.follow(of, session.conversation(), cx);
                let is_noted = chat.are_connectors_said()
                    && chat.open_subagent().is_none()
                    && chat.has_connectors_to_say();
                self.messages.set_noted(is_noted);
                let from = chat.new_from_terminal();
                let from = from.filter(|_| chat.open_subagent().is_none());
                self.messages.set_from_terminal(from);
                let back = chat.set_back().filter(|_| chat.open_subagent().is_none());
                self.messages.set_set_back(back.map(|it| it.1));
            }
        });
    }

    /// The conversation, and what is under it.
    fn render_chat(
        &mut self,
        colors: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.follow_messages(cx);
        self.work_out_tools(cx);
        self.follow_things(window, cx);
        let rows = cx.processor(|this, index, window, cx| this.render_message(index, window, cx));
        let messages = div()
            .debug_selector(|| "agent-messages".into())
            .track_focus(self.messages.focus())
            .flex_1()
            .min_h_0()
            // Over a tool call, a margin or outside, too.
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.messages.stop_selecting()),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.messages.stop_selecting()),
            )
            .on_scroll_wheel(cx.listener(|this, _, _, _| this.messages.things.scrolled()))
            .on_key_up(cx.listener(Self::thing_key_up))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if !event.keystroke.modifiers.secondary() {
                    return this.thing_key(event, window, cx);
                }
                match event.keystroke.key.as_str() {
                    "c" => this.copy_messages(cx),
                    "a" => this.select_all_messages(cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            // The Edit menu, which is not a key.
            .on_action(cx.listener(|this, _: &xm_editor::Copy, _, cx| this.copy_messages(cx)))
            .on_action(cx.listener(|this, _: &xm_editor::SelectAll, _, cx| {
                this.select_all_messages(cx);
            }))
            .child(list(self.messages.list(), rows).size_full());
        let Some((name, agent, icon, state)) = self.chat.read_with(cx, |it, _| {
            let icon = |it: &Chat| it.icon().cloned();
            it.chat()
                .map(|it| (it.name.clone(), it.agent.clone(), icon(it), it.state()))
        }) else {
            return div();
        };
        let agents = Agents::global(cx);
        let is_away = self
            .chat
            .read(cx)
            .chat()
            .is_some_and(|it| it.away().is_some());
        let has_answer = self.chat.read(cx).chat().is_some_and(Chat::has_answer);
        let terminal = match has_answer {
            false => terminal_button(agents.read(cx), &agent, self.workspace.clone(), cx),
            // Over a subagent it would seem to be about that.
            true if self.is_reading() => None,
            true => self.render_go_there(cx),
        };
        // With several it is in the line over this.
        let chats = self.workspace.upgrade();
        let chats = chats.and_then(|it| it.read(cx).agent_chats.clone());
        let new = chats.filter(|it| it.read(cx).is_only_one());
        let new = new.map(|_| new_chat_button(self.workspace.clone(), cx));
        let header = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py(px(6.0))
            .child(render_icon(icon.as_ref(), &name, px(16.0), colors.text, cx))
            .child(div().flex_1().min_w_0().one_line(name.clone()))
            .children((!is_away).then(|| self.render_account_button(cx)).flatten())
            .children(terminal)
            .children(new)
            // Over a subagent it would seem to close only that.
            .children((!self.is_reading()).then(|| {
                row_button("agent-leave".into(), "Leave this Chat".into(), Icon::X, cx)
                    .on_click(cx.listener(|this, _, window, cx| this.leave(window, cx)))
            }));
        let header = div()
            .flex_none()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(colors.border)
            .child(header)
            .children(self.render_paid_by(colors, cx));
        let root = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(header)
            .children(self.render_subagents(colors, window, cx));
        if self.is_listing(cx) {
            return root
                .children(self.render_past(colors, cx))
                .children(self.render_problem(colors, cx))
                .children(self.render_key_choice(colors, cx))
                .children(self.render_gone(colors, cx))
                .children(self.render_account(colors, cx))
                .children(self.render_question(&name, colors, window, cx));
        }
        let lacks_history = self.chat.read(cx).chat().is_some_and(Chat::lacks_history);
        let root = root
            .children(lacks_history.then(|| {
                let text = format!(
                    "The conversation until now is not shown: {name} knows it, and does not say it \
                     again."
                );
                let note = div().debug_selector(|| "agent-lacks-history".into());
                let note = note.flex_none().px_3().pt_2().text_color(colors.text_muted);
                note.child(text)
            }))
            .children(self.render_plan_line(colors, window, cx))
            .child(messages)
            .children(self.render_things_line(&name, colors, cx));
        // Nothing there that seems to be for the subagent, or to be asked by it.
        if let Some(reading) = self.render_reading(&name, colors, cx) {
            let account = self.render_account(colors, cx);
            return root.children(account).child(reading);
        }
        // After that they are where the conversation starts.
        if let Some(away) = self.render_away(colors, cx) {
            return root.children(self.render_problem(colors, cx)).child(away);
        }
        let is_said = self
            .chat
            .read(cx)
            .chat()
            .is_none_or(Chat::are_connectors_said);
        let connectors = (!is_said)
            .then(|| self.render_connectors(colors, cx))
            .flatten();
        // No higher than it may be, as a problem: what is under it stays in view.
        let connectors = connectors.map(|it| {
            it.id("agent-connectors")
                .max_h(PROBLEM_HEIGHT)
                .min_h_0()
                .overflow_y_scroll()
        });
        let root = root
            .children(self.render_problem(colors, cx))
            .children(self.render_key_choice(colors, cx))
            .children(self.render_gone(colors, cx))
            .children(self.render_account(colors, cx))
            .children(self.render_question(&name, colors, window, cx))
            .children(self.render_due(colors, cx))
            .children(self.render_waiting(&name, state, colors, window, cx))
            .children(self.render_unsaved(colors, cx))
            .children(self.render_unasked(colors, cx))
            .children(self.render_rules(colors, cx))
            .children(connectors)
            .children(self.render_begins_from(colors, cx))
            .children(self.render_came_back(colors, cx))
            .children(self.render_beside(colors, cx))
            .children(self.render_new_version(colors, cx))
            .children(self.render_without_tools(colors, cx))
            .child(self.render_prompt(&name, state, colors, window, cx));
        self.take_files(root, &name, colors, cx)
    }

    /// What went wrong, with what the agent said of it, and printed last if it failed or does
    /// not answer. No higher than it may be: what is under it stays in view.
    fn render_problem(&self, colors: &ThemeColors, cx: &App) -> Option<Stateful<Div>> {
        // What is asked to sign the user in needs the room, and is about that.
        let is_asked = |it: &&Chat| it.is_at_account() && it.waiting() > 0;
        let chat = self.chat.read(cx).chat().filter(|it| !is_asked(it))?;
        let problem = chat.problem()?;
        // The path of a program can be in it.
        let text = shortened(&harmless(&problem.text), PROBLEM_LENGTH);
        let session = chat.session().map(|it| it.state());
        let is_printed = match chat.state() {
            ChatState::Over => session != Some(SessionState::Ended),
            state => state == ChatState::Starting,
        };
        let printed = is_printed.then(|| last_lines(&chat.printed()));
        let of_agent = |name: &'static str, text: String| {
            div()
                .debug_selector(|| name.into())
                .mt_1()
                .p_2()
                .rounded(xm_theme::CONTROL_RADIUS)
                .bg(colors.input_background)
                .text_color(colors.text_muted)
                .font_family(self.code_font.clone())
                .text_size(px(11.0))
                .child(text)
        };
        let printed = printed.filter(|it| !it.is_empty());
        let problem = div()
            .id("agent-problem")
            .debug_selector(|| "agent-problem".into())
            .max_h(PROBLEM_HEIGHT)
            .min_h_0()
            .overflow_y_scroll()
            .px_3()
            .pt_2()
            .text_color(match chat.is_wrong() {
                true => colors.notification_error,
                false => colors.text_muted,
            })
            .child(text)
            .children(problem.said.map(|it| of_agent("agent-said", it)))
            .children(printed.map(|it| of_agent("agent-printed", it)));
        Some(problem)
    }

    /// The connectors that the agent was given, and those that it was not and why: over the prompt, or
    /// where the conversation starts.
    pub(crate) fn render_connectors(&self, colors: &ThemeColors, cx: &App) -> Option<Div> {
        let chat = self.chat.read(cx).chat()?;
        let given = chat.given_in_words().map(|it| {
            div()
                .debug_selector(|| "agent-given-connectors".into())
                .child(it)
        });
        let left_out = chat.left_out();
        let left_out = (!left_out.is_empty()).then(|| {
            // The path of a file can be in it. Where the conversation starts there is room for all.
            let most = match chat.are_connectors_said() {
                true => usize::MAX,
                false => PROBLEM_LENGTH,
            };
            let said = left_out.iter();
            let said = said.map(|it| div().child(shortened(&harmless(it), most)));
            div()
                .debug_selector(|| "agent-left-out".into())
                .children(said)
        });
        let note = div().px_3().pt_2().text_color(colors.text_muted);
        (given.is_some() || left_out.is_some()).then(|| note.children(given).children(left_out))
    }

    /// That something the user said yes to waits for the agent.
    fn render_due(&self, colors: &ThemeColors, cx: &Context<Self>) -> Option<Div> {
        let said = self.chat.read(cx).chat()?.is_due_in_words()?;
        let note = div().debug_selector(|| "agent-due".into());
        let note = note.flex_none().px_3().pt_2().text_color(colors.text_muted);
        let undo = link(false, colors)
            .id("agent-due-undo")
            .debug_selector(|| "agent-due-undo".into())
            .text_color(colors.text)
            .cursor_pointer()
            .hover(|it| it.underline())
            .child("Take it back")
            // The keyboard stays where the user writes.
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _, _, cx| {
                this.chat.update(cx, AgentChat::take_back_due);
            }));
        let note = note.flex().flex_col().items_start();
        Some(note.child(said).child(undo))
    }

    /// What the agent does without asking, before the first message that the user sends it. No higher
    /// than it may be, as a problem, and not where the user signs in, which needs the room.
    fn render_unasked(&self, colors: &ThemeColors, cx: &mut App) -> Option<Stateful<Div>> {
        let agents = Agents::global(cx);
        let chat = self.chat.read(cx).chat()?;
        let is_free = chat.is_to_tell_unasked() && !self.account.is_shown();
        let said = agents.read(cx).unasked_to_tell(&chat.agent);
        let said = said.filter(|_| is_free)?;
        let chat = self.chat.clone();
        // In a low panel little or nothing is left of it, which is known only here.
        let look = canvas(
            move |_, window, cx| {
                if window.content_mask().bounds.size.height >= READABLE {
                    chat.update(cx, |it, _| it.shows_unasked());
                }
            },
            |_, (), _, _| {},
        );
        let note = div()
            .id("agent-unasked")
            .debug_selector(|| "agent-unasked".into())
            .max_h(PROBLEM_HEIGHT)
            .min_h_0()
            .overflow_y_scroll();
        let after = "You read this here until your first message to it, and then on its page in the \
                     Agents screen.";
        let after = div().pt_1().text_size(px(11.0)).child(after);
        let note = note.px_3().pt_2().text_color(colors.text);
        let note = note.child(look.absolute().size_0()).child(said);
        Some(note.child(after.text_color(colors.text_muted)))
    }

    /// That its agent is not in the list any more.
    fn render_gone(&self, colors: &ThemeColors, cx: &App) -> Option<Div> {
        let said = self.chat.read(cx).chat()?.gone()?;
        let note = div().debug_selector(|| "agent-gone".into());
        let note = note.flex_none().px_3().pt_2().text_color(colors.text_muted);
        Some(note.child(said))
    }

    /// That another chat is at work in the folder too. Nothing is asked by it.
    fn render_beside(&self, colors: &ThemeColors, cx: &App) -> Option<Div> {
        let said = self.chat.read(cx).chat()?.beside()?.to_owned();
        let note = div().debug_selector(|| "agent-beside".into());
        let note = note.flex_none().px_3().pt_2().text_color(colors.text_muted);
        Some(note.child(said))
    }

    /// That the agent did not start the program for the tools of xmide by its first answer, until the
    /// next prompt. Only of one that is known to start it by itself: another may not have needed it.
    fn without_tools(&self, cx: &mut App) -> Option<String> {
        let agents = Agents::global(cx);
        let chat = self.chat.read(cx).chat()?;
        let starts = agents.read(cx).starts_tools(&chat.agent);
        let session = chat.session().filter(|_| starts == Some(true))?;
        session.has_answered_without_tools().then(|| {
            format!(
                "{} has not started the program for the tools of xmide in this chat, though it did \
                 so in another one. It can work without them.",
                chat.name
            )
        })
    }

    fn render_without_tools(&self, colors: &ThemeColors, cx: &mut App) -> Option<Div> {
        let said = self.without_tools(cx)?;
        let note = div().debug_selector(|| "agent-without-tools".into());
        let note = note.flex_none().px_3().pt_2().text_color(colors.text_muted);
        Some(note.child(said))
    }

    /// The box the user writes in, with how the chat is going and what can be done with it.
    fn render_prompt(
        &mut self,
        name: &SharedString,
        state: ChatState,
        colors: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let share = match self.is_usage_in_the_way(window, cx) {
            true => 0.2,
            false => 0.3,
        };
        let height = self.prompt.update(cx, |prompt, _| {
            // In a low window less, so that what is under it stays in view.
            let line_height = prompt.options().line_height;
            let room = window.viewport_size().height * share / line_height;
            let most = (room as usize).clamp(1, MOST_LINES);
            let lines = prompt.rows_drawn(window).clamp(1, most);
            let height = line_height * lines as f32;
            prompt.set_height(height);
            height
        });
        let has_keyboard = self.prompt.focus_handle(cx).is_focused(window);
        let commands = self.render_commands(colors, window, cx);
        let field = Self::command_keys(div(), cx)
            .debug_selector(|| "agent-prompt".into())
            .relative()
            .children(commands)
            .key_context("AgentPrompt")
            // Before the box, which knows of text only.
            .capture_action(cx.listener(|this, _: &xm_editor::Paste, _, cx| {
                if this.paste_picture(cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &xm_editor::DeleteBackward, _, cx| {
                this.delete_before_text(cx);
            }))
            // To the start, where the cursor is already, and not in what is being composed.
            .capture_action(cx.listener(|this, _: &MoveToBufferStart, window, cx| {
                let is_there = this.prompt.update(cx, |it, cx| {
                    let is_composed = it.marked_text_range(window, cx).is_some();
                    !is_composed && it.selection().range() == (0..0)
                });
                if is_there {
                    this.go_to_things(window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &SendPrompt, window, cx| {
                if !this.is_enter_held(cx) && !this.enter_command(window, cx) {
                    this.send(window, cx);
                    if this.waiting.message.is_some() {
                        // Held on, it does not send what comes back to the box.
                        this.enter_down = Some(cx.background_executor().now());
                    }
                }
            }))
            .px_2()
            .py(px(6.0))
            .rounded(xm_theme::CONTROL_RADIUS)
            .border_1()
            .border_color(match has_keyboard {
                true => colors.accent,
                false => colors.surface_border,
            })
            .bg(colors.input_background)
            // In a row: in a column it had no width beside some of what can be above it.
            .flex()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(height)
                    .child(self.prompt.clone()),
            )
            .items_end()
            .child(self.render_add_pictures(cx));
        let is_empty = self.has_nothing_to_send(cx) || self.attached.is_reading();
        let chat = self.chat.read(cx).chat();
        let (is_of_before, is_gone, is_full) = (
            // Begun again it is the same copy, while nothing was said in it.
            chat.is_some_and(|it| it.is_of_before() && it.begins_from().is_none()),
            chat.is_some_and(Chat::is_agent_gone),
            chat.is_some_and(Chat::is_full),
        );
        let can_wait = state == ChatState::Working && !is_empty && self.question.is_none();
        let said = match state {
            ChatState::Asking => "Waiting for your answer".into(),
            ChatState::Starting => chat
                .map(|it| edit::starting_in_words(it, name))
                .unwrap_or_default(),
            ChatState::Working if self.question.is_some() => "Waiting for your answer".into(),
            // As Enter does. Stop says that the agent works too.
            ChatState::Working if can_wait => "Send later".into(),
            ChatState::Working => "Working\u{2026}".into(),
            ChatState::Stopping => "Stopping\u{2026}".into(),
            ChatState::Ready if self.has_subagents_at_work(cx) => "Subagents at work".into(),
            // The agent does not say when that ends.
            ChatState::Ready if self.may_go_on(cx) => "May be at work".into(),
            // Stop is there for them.
            ChatState::Ready if self.can_stop_subagents(cx) => "Subagents may be at work".into(),
            ChatState::Ready | ChatState::Over => String::new(),
        };
        let button = |id: &'static str, title: &'static str, is_used: bool| {
            let button = div()
                .id(id)
                .debug_selector(|| id.into())
                .flex_none()
                .px_3()
                .py(px(3.0))
                .rounded(xm_theme::CONTROL_RADIUS)
                .bg(colors.button_background)
                .text_color(colors.button_foreground)
                .child(title);
            match is_used {
                true => button.cursor_pointer().hover(|it| it.opacity(0.85)),
                false => button.opacity(0.5),
            }
        };
        let stop = |is_used| {
            button("agent-stop", "Stop", is_used).on_click(cx.listener(|this, _, _, cx| {
                this.chat.update(cx, AgentChat::stop);
            }))
        };
        // Beside Send, which is where Stop was until the prompt was answered.
        let stop_subagents = self.can_stop_subagents(cx).then(|| stop(true));
        // To start again is over the box then.
        let is_chosen_above = state == ChatState::Over && chat.is_some_and(Chat::is_stopped_by_key);
        let button = match state {
            ChatState::Working | ChatState::Stopping => stop(state == ChatState::Working),
            ChatState::Over => {
                let title = match is_of_before {
                    true => "Past Chats",
                    false => "Start Again",
                };
                button("agent-start-again", title, !is_gone).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.chat.update(cx, AgentChat::start_again);
                        window.focus(&this.focus_handle(cx));
                    },
                ))
            }
            _ if self.is_looking_long(cx) => button("agent-stop-looking", "Stop", true)
                .on_click(cx.listener(|this, _, _, cx| this.stop_looking(cx))),
            _ => {
                let is_used = state == ChatState::Ready && !is_empty && !is_full;
                button("agent-send", "Send", is_used)
                    .on_click(cx.listener(|this, _, window, cx| this.click_send(window, cx)))
            }
        };
        let state = div()
            .id("agent-state")
            .debug_selector(|| "agent-state".into())
            .flex_1()
            .min_w_0()
            .text_color(colors.text_muted)
            .when(can_wait, |it| {
                it.cursor_pointer()
                    .hover(|it| it.underline())
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
            })
            .one_line(said);
        let news = self.render_option_news(name, colors, window, cx);
        let role = self.render_role(colors, window, cx);
        let skill = self.render_skill(colors, window, cx);
        let [first, others] = self.render_options(name, colors, window, cx);
        let (usage, usage_line) = match self.is_tight(window) {
            true => (None, None),
            false => self.render_usage(colors, window, cx),
        };
        // Not in the row of Send: the mode is there, which is to be read.
        let others = (others.is_some() || usage.is_some()).then(|| {
            let others = div().flex_1().min_w_0().children(others);
            let row = div().flex().items_center().gap_2();
            row.child(others).children(usage)
        });
        let last = div()
            .flex()
            .items_center()
            .gap_2()
            .children(first)
            // It has what those leave it: Stop says that the agent works too.
            .child(state)
            .children(stop_subagents)
            .children((!is_chosen_above).then_some(button));
        // As wide as the panel and no more: else a note of two lines over this has the sentence of
        // the role laid out for another width than it has, and over what is under it.
        let root = div().flex_none().w_full().min_w_0();
        let root = root.p_3().pt_2().flex().flex_col().gap_2();
        root.children(self.render_attached(name, colors, window, cx))
            .child(field)
            .children(self.render_files(height, colors, window, cx))
            // The nearest to what is written.
            .children(skill)
            .children(news)
            .children(role)
            .children(others)
            .children(usage_line)
            .child(last)
    }
}

/// The last lines of what an agent printed, which can be anything. Long ones are cut.
fn last_lines(printed: &str) -> String {
    let lines: Vec<&str> = printed.lines().collect();
    let last = &lines[lines.len().saturating_sub(PRINTED_LINES)..];
    let last = last
        .iter()
        .map(|it| shortened(&harmless(it), PRINTED_LENGTH));
    last.collect::<Vec<_>>().join("\n")
}

impl Focusable for AgentsPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.chat.read(cx).chat() {
            Some(chat) if chat.waiting() > 0 => self.question_focus.clone(),
            Some(chat) if chat.is_listing() => self.past.focus.clone(),
            // The box is not there.
            Some(chat) if chat.away().is_some() => self.focus_handle.clone(),
            Some(_) => self.prompt.focus_handle(cx),
            None => self.focus_handle.clone(),
        }
    }
}

impl Render for AgentsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let window_id = window.window_handle().window_id();
        self.code_font = EditorOptions::of_window(window_id, None, cx).font_family;
        self.follow_question(window, cx);
        self.follow_subagents(window, cx);
        self.follow_edited(window, cx);
        self.follow_past(window, cx);
        self.follow_choice(window, cx);
        self.follow_large_picture(window, cx);
        self.follow_pictures(cx);
        self.follow_options(window, cx);
        self.follow_files(cx);
        self.follow_commands(window, cx);
        self.follow_skills(cx);
        let content: AnyElement = match self.chat.read(cx).chat().is_some() {
            true => self.render_chat(&colors, window, cx).into_any_element(),
            false => self.render_agents(&colors, cx),
        };
        div()
            .track_focus(&self.focus_handle)
            // First, as it is over the others.
            .on_key_down(cx.listener(Self::large_picture_key))
            // It is what is in front, and not the tab behind it.
            .when(self.pictures.large.is_some(), |it| {
                it.on_action(cx.listener(|this, _: &CloseActiveTab, window, cx| {
                    this.close_large_picture(window, cx);
                }))
            })
            .capture_key_up(cx.listener(Self::large_picture_key_up))
            .on_key_down(cx.listener(Self::reading_key))
            .on_key_down(cx.listener(Self::choice_key))
            .capture_key_up(cx.listener(|this, event: &KeyUpEvent, _, _| {
                match event.keystroke.key.as_str() {
                    "enter" => (this.enter_down, this.enter_last) = (None, None),
                    "backspace" => this.attached.backspace_is_up(),
                    _ => {}
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .text_size(TEXT)
            .child(content)
            .child(self.render_click_over(cx))
            .children(self.render_large_picture(window, cx))
    }
}

impl Workspace {
    /// Shows the Agents panel, and the secondary side dock it is in if that was hidden, and
    /// gives it the keyboard.
    pub fn show_agents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = SharedString::from(AgentsPanel::ID);
        let panels = self.panels_here(PanelDock::Secondary, cx);
        let Some(panel) = panels.into_iter().find(|it| it.id == id) else {
            return;
        };
        self.select_secondary_panel(&id, cx);
        // In the window it is in, if that is another.
        let show = |it: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            it.show_agents(window, cx);
        };
        if self.in_dock_window(PanelDock::Secondary, window, cx, show) {
            return;
        }
        let view = self.dock_panel_view(PanelDock::Secondary, window, cx);
        if let (Some(view), Some(focus)) = (view, panel.focus_view) {
            focus(&view, window, cx);
        }
    }
}

#[cfg(test)]
mod tests;
