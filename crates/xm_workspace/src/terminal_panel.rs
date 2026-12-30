//! The Terminal panel of the bottom dock: the user's shell in the project's folder.
//!
//! The shell runs on an [`xm_terminal::Terminal`], started once the panel knows how many
//! cells fit in it. Each frame paints the terminal's screen, cell by cell. Keys that are not
//! text go through [`key_bytes`](crate::terminal_keys::key_bytes); text arrives the way it
//! does in the editor, from the system's text input (see `xm_editor`'s `input` module).
//!
//! The mouse selects text, and the wheel moves over the scrollback, unless the program in
//! the terminal asked for the mouse: then it is told instead, except while Shift is held.
//!
//! A program that rings the bell marks its terminal in the list until the user looks at it.
//! One that asks for the colours is told the theme's, and one can put text in the
//! clipboard, but not read it.
//!
//! A terminal can be of a coding agent, with the agent's own interface in place of a shell
//! (`agent_terminal.rs`), or of what installs one or signs the user in to it: a shell takes its
//! place when that is over (`agent_install.rs`).

use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, App, Bounds, ClipboardItem, Context, DispatchPhase, ElementInputHandler,
    EntityInputHandler, FocusHandle, Font, FontStyle, FontWeight, Hsla, KeyDownEvent, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render,
    ScrollWheelEvent, SharedString, StrikethroughStyle, Subscription, Task, TextRun,
    UTF16Selection, UnderlineStyle, WeakEntity, Window, canvas, div, fill, font, point, prelude::*,
    px, rgb, size,
};
use xm_editor::settings::observe_settings;
use xm_process::STOP_TIMEOUT;
use xm_terminal::{
    Cell, Color, DEFAULT_SCROLLBACK, MouseAction, MousePlace, Palette, Position, Screen,
    SelectionKind, Terminal, TerminalEvent, TerminalMouseButton, TerminalOptions,
};
use xm_theme::{ActiveTheme, ThemeColors};

use crate::agent_chat::{Ended, InTerminal, ended_by_force};
use crate::agent_install::Purpose;
use crate::agent_terminal::{AgentProgram, tell};
use crate::agent_trust::AgentsAsked;
use crate::owner_icons::render_icon;
use crate::terminal_settings::TerminalFont;
use crate::{AgentTrust, NotificationLevel, Workspace, terminal_keys::key_bytes};

/// Room between the panel's edge and the text, on each side.
const PADDING: Pixels = px(8.0);

/// How wide the list of terminals is.
const LIST_WIDTH: Pixels = px(160.0);

/// One terminal of the panel: a shell, from before it starts until its tab is closed.
/// Dropping it ends the shell.
struct Session {
    /// Tells the terminals apart: their places in the list change when one is closed.
    id: u64,
    /// `None` until the panel is first measured with this terminal shown, and while a shell
    /// could not be started.
    terminal: Option<Terminal>,
    /// How the shell ended, once it has: its exit code unless a signal ended it.
    ended: Option<Option<i32>>,
    /// Why no shell could be started.
    problem: Option<String>,
    /// The title the program in the terminal gave it.
    title: Option<String>,
    /// The machine it is a shell of, if another: its name until the program gives one.
    machine: Option<String>,
    /// Whether its program rang the bell since the user last looked at it.
    rang: bool,
    /// What runs in place of the shell, if it is an agent.
    agent: Option<AgentProgram>,
    /// Whether its tab was closed and is still there, as its program has a moment to end.
    is_leaving: bool,
    _events: Option<Task<()>>,
}

impl Session {
    fn new(id: u64, agent: Option<AgentProgram>) -> Self {
        Self {
            id,
            terminal: None,
            ended: None,
            problem: None,
            title: None,
            machine: None,
            rang: false,
            agent,
            is_leaving: false,
            _events: None,
        }
    }

    fn is_over(&self) -> bool {
        self.ended.is_some() || self.problem.is_some()
    }

    /// The agent that works here in its folder. Not what installs one.
    fn at_work(&self) -> Option<&AgentProgram> {
        let agent = self.agent.as_ref().filter(|_| !self.is_over())?;
        (!matches!(agent.purpose, Purpose::Install(_))).then_some(agent)
    }

    /// Whether it is the own interface of an agent, which is started again.
    fn is_interface(&self) -> bool {
        let mut agent = self.agent.iter();
        agent.any(|it| matches!(it.purpose, Purpose::Interface | Purpose::Chat(_)))
    }

    /// It is over: whoever waits for that is told.
    fn tell_over(&self, code: Option<i32>, cx: &mut App) {
        if let Some(agent) = &self.agent {
            agent.purpose.over(code, cx);
        }
    }

    /// The past chat that an agent goes on with here.
    fn chat(&self) -> Option<Rc<InTerminal>> {
        match &self.agent.as_ref()?.purpose {
            Purpose::Chat(it) => Some(it.clone()),
            Purpose::Interface | Purpose::SignIn(_) | Purpose::Install(_) => None,
        }
    }
}

/// What the mouse is doing while a button is held down after a press on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    Selecting,
    /// The program was told of the press, and is told of what follows.
    Reported(TerminalMouseButton),
}

pub struct TerminalPanel {
    workspace: WeakEntity<Workspace>,
    focus_handle: FocusHandle,
    /// What runs as the shell: the program and its arguments.
    shell: (String, Vec<String>),
    /// The terminals, in the order of their tabs. Never empty.
    sessions: Vec<Session>,
    /// Which of them is shown.
    active: usize,
    next_id: u64,
    /// How far the wheel has turned short of a whole line.
    wheel: Pixels,
    /// Where the screen is drawn and how big a cell is, as last measured: what turns a
    /// place under the pointer into a cell.
    origin: Point<Pixels>,
    cell: gpui::Size<Pixels>,
    held: Option<Held>,
    /// The cell the program was last told the pointer is on: it is told of moves from cell
    /// to cell, not of each one.
    told: Option<(usize, usize)>,
    /// The text an input method is composing, not yet sent to the shell.
    composing: Option<String>,
    _settings: [Option<Subscription>; 2],
}

impl TerminalPanel {
    /// The id the panel is registered under.
    pub const ID: &'static str = "terminal";

    /// What to give [`SidePanelRegistry::register`](crate::SidePanelRegistry::register).
    pub fn build() -> impl Fn(WeakEntity<Workspace>, &mut Window, &mut App) -> AnyView + 'static {
        |workspace, _window, cx| {
            let shell = xm_terminal::user_shell();
            cx.new(|cx| Self::new(workspace, shell, cx)).into()
        }
    }

    /// What to give [`SidePanelRegistry::set_focus`](crate::SidePanelRegistry::set_focus).
    pub fn focus() -> impl Fn(&AnyView, &mut Window, &mut App) + 'static {
        |view, window, cx| {
            if let Ok(panel) = view.clone().downcast::<Self>() {
                window.focus(&panel.read(cx).focus_handle);
            }
        }
    }

    /// A panel with one terminal. Its terminals run `shell`, a program and its arguments, in
    /// the folder open in `workspace`, or in the user's home folder while none is.
    pub fn new(
        workspace: WeakEntity<Workspace>,
        shell: (String, Vec<String>),
        cx: &mut Context<Self>,
    ) -> Self {
        let mut panel = Self {
            workspace,
            focus_handle: cx.focus_handle(),
            shell,
            sessions: Vec::new(),
            active: 0,
            next_id: 0,
            wheel: px(0.0),
            origin: Point::default(),
            cell: size(px(1.0), px(1.0)),
            held: None,
            told: None,
            composing: None,
            // Drawn with another font, the screen is measured again.
            _settings: observe_settings(cx, |_, cx| cx.notify()),
        };
        panel.new_terminal(cx);
        // Also the programs of terminals that are not shown may ask for the colours.
        cx.observe_global::<ActiveTheme>(|panel, cx| {
            let palette = palette(&xm_theme::colors(cx));
            let terminals = panel.sessions.iter().filter_map(|it| it.terminal.as_ref());
            terminals.for_each(|terminal| terminal.set_palette(palette));
        })
        .detach();
        // An answer about a folder is another.
        cx.observe_global::<AgentsAsked>(Self::look_at_trust)
            .detach();
        // Quitting drops nothing.
        cx.on_app_quit(|this, cx| {
            this.end_agents(cx);
            async {}
        })
        .detach();
        panel
    }

    /// Opens another terminal and shows it. Its shell starts when it is first drawn.
    pub fn new_terminal(&mut self, cx: &mut Context<Self>) {
        self.open(None, cx);
    }

    /// Opens another terminal and shows it, with `agent` or a shell.
    fn open(&mut self, agent: Option<AgentProgram>, cx: &mut Context<Self>) {
        self.sessions.push(Session::new(self.next_id, agent));
        self.next_id += 1;
        self.active = self.sessions.len() - 1;
        cx.notify();
    }

    /// Shows an agent in a terminal: the one with the id `again` if that is of an agent that is
    /// over, or another. Whether it may work in its folder was asked just before.
    pub(crate) fn open_agent(
        &mut self,
        agent: AgentProgram,
        again: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        match again {
            None => self.open(Some(agent), cx),
            Some(again) => {
                // It may have been closed meanwhile, or be there already.
                let its = |it: &Session| it.id == again && it.is_over();
                if let Some(at) = self.sessions.iter().position(its) {
                    self.sessions[at] = Session::new(again, Some(agent));
                    self.select(at, cx);
                } else if let Purpose::Chat(chat) = agent.purpose {
                    chat.over(Ended::Closed, cx);
                }
            }
        }
        // What was asked may be another since, and that was not heard for one not there yet.
        self.look_at_trust(cx);
    }

    /// Ends the agents: the window closes, or xmide quits. They have ended when it returns, but for
    /// their own interfaces: nobody waits for them here, and xmide does when it quits.
    pub(crate) fn end_agents(&mut self, cx: &mut Context<Self>) {
        for session in &mut self.sessions {
            let Some(agent) = session.at_work() else {
                continue;
            };
            // Without it, it would be started if it is drawn once more.
            session.problem = Some(format!("{} was stopped.", agent.name));
            if session.is_interface() && !session.is_leaving {
                Self::let_end(session, true, cx);
            }
            let terminal = session.terminal.take();
            if let Some(terminal) = terminal.filter(|_| !session.is_interface()) {
                terminal.end();
            }
        }
    }

    /// Tells an agent's own interface to end. It has a moment to write what it has, and is ended by
    /// force if it goes on, which is said. Then the chat that it has is free, as until then it may
    /// write in it, and its tab goes if that was closed.
    fn let_end(session: &Session, with_xmide: bool, cx: &mut Context<Self>) {
        let Some(agent) = &session.agent else {
            return;
        };
        let (id, name, chat) = (session.id, agent.name.clone(), session.chat());
        let (ended, told) = async_channel::bounded(1);
        if let Some(terminal) = &session.terminal {
            terminal.hang_up(move |by_force| _ = ended.try_send(by_force));
        } else {
            drop(ended);
        }
        if let Some(chat) = &chat {
            chat.leaves(cx);
        }
        cx.spawn(async move |this, cx| {
            // Nothing is said if it was just ending by itself.
            let by_force = told.recv().await == Ok(true);
            let _ = cx.update(|cx| {
                let says_it = chat.is_some_and(|chat| {
                    chat.over(
                        match by_force {
                            _ if with_xmide => Ended::WithXmide,
                            true => Ended::ByForce,
                            false => Ended::Closed,
                        },
                        cx,
                    );
                    chat.is_waited_for(cx)
                });
                if by_force && !says_it {
                    tell(NotificationLevel::Warning, ended_by_force(&name), cx);
                }
            });
            let _ = this.update(cx, |this, cx| {
                let is_it = |it: &Session| it.id == id && it.is_leaving;
                if let Some(at) = this.sessions.iter().position(is_it) {
                    this.remove(at, cx);
                }
            });
        })
        .detach();
    }

    /// How many agents are at work, or about to be.
    #[cfg(test)]
    pub(crate) fn agents_at_work(&self) -> usize {
        let agents = self.sessions.iter().filter(|it| it.agent.is_some());
        agents.filter(|it| !it.is_over()).count()
    }

    /// Ends the agents that may not work in their folder any more.
    fn look_at_trust(&mut self, cx: &mut Context<Self>) {
        let at_work = self.sessions.iter();
        let at_work = at_work.filter_map(|it| Some((it.id, it.at_work()?.folder.clone())));
        for (id, folder) in at_work.collect::<Vec<_>>() {
            let workspace = self.workspace.clone();
            cx.spawn(async move |this, cx| {
                let looked = workspace.read_with(cx, |it, cx| it.agent_trust(&folder, cx));
                let Ok(looked) = looked else { return };
                if looked.await == AgentTrust::Yes(folder) {
                    return;
                }
                let _ = this.update(cx, |this, cx| {
                    let mut sessions = this.sessions.iter_mut();
                    let session =
                        sessions.find(|it| it.id == id && !it.is_over() && !it.is_leaving);
                    if let Some(session) = session
                        && let Some(agent) = &session.agent
                    {
                        session.problem = Some(agent.not_trusted("stopped"));
                        match session.is_interface() {
                            true => Self::let_end(session, false, cx),
                            false => session.tell_over(None, cx),
                        }
                        session.terminal = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    fn place_of(&self, chat: &Rc<InTerminal>) -> Option<usize> {
        let is_it = |it: &Session| it.chat().is_some_and(|it| Rc::ptr_eq(&it, chat));
        self.sessions.iter().position(is_it)
    }

    /// Shows the terminal with this chat. Whether there is one.
    pub(crate) fn select_chat(&mut self, chat: &Rc<InTerminal>, cx: &mut Context<Self>) -> bool {
        let place = self.place_of(chat);
        place.inspect(|at| self.select(*at, cx)).is_some()
    }

    /// Closes the terminal with this chat. Whether there was one.
    pub(crate) fn close_chat(&mut self, chat: &Rc<InTerminal>, cx: &mut Context<Self>) -> bool {
        let place = self.place_of(chat);
        if let Some(at) = place.filter(|at| !self.sessions[*at].is_leaving) {
            self.close(at, cx);
        }
        place.is_some()
    }

    /// Shows the terminal at `index` in the list.
    pub fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.sessions.len() {
            self.active = index;
            cx.notify();
        }
    }

    /// Closes the terminal at `index` in the list, which ends its shell. The one shown stays
    /// shown, or the one after it if it was this one; after the last a new one opens. An
    /// agent's own interface stays until it has ended, for which it has a moment; closed again, it has
    /// none.
    pub fn close(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(session) = self.sessions.get_mut(index) else {
            return;
        };
        if session.is_interface() && !session.is_over() {
            if let Some(terminal) = &session.terminal {
                if std::mem::replace(&mut session.is_leaving, true) {
                    return terminal.end_now();
                }
                Self::let_end(session, false, cx);
                return cx.notify();
            }
            if let Some(chat) = session.chat() {
                chat.over(Ended::Closed, cx);
            }
        }
        self.remove(index, cx);
    }

    fn remove(&mut self, index: usize, cx: &mut Context<Self>) {
        self.sessions.remove(index);
        if index < self.active {
            self.active -= 1;
        }
        if self.sessions.is_empty() {
            self.new_terminal(cx);
        }
        self.active = self.active.min(self.sessions.len() - 1);
        cx.notify();
    }

    /// The titles of the terminals, in the order of their tabs: what the program in each
    /// called it, or else the shell's name. That of an agent has the agent's.
    pub fn titles(&self) -> Vec<String> {
        let shell = std::path::Path::new(&self.shell.0).file_name();
        let shell = shell.map(|name| name.to_string_lossy().into_owned());
        let shell = shell.unwrap_or_else(|| self.shell.0.clone());
        let title = |session: &Session| {
            if let Some(agent) = &session.agent {
                return agent.name.to_string();
            }
            let named = session.title.clone().or_else(|| session.machine.clone());
            named.unwrap_or_else(|| shell.clone())
        };
        self.sessions.iter().map(title).collect()
    }

    /// Which terminal is shown: its place in the list.
    pub fn active(&self) -> usize {
        self.active
    }

    fn session(&self) -> &Session {
        &self.sessions[self.active]
    }

    /// The text on the screen of the terminal shown, one line per line.
    pub fn text(&self) -> String {
        let screen = self.session().terminal.as_ref().map(Terminal::screen);
        screen.map(|screen| screen.text()).unwrap_or_default()
    }

    /// How the shell of the terminal shown ended, once it has: its exit code unless a signal
    /// ended it.
    pub fn ended(&self) -> Option<Option<i32>> {
        self.session().ended
    }

    /// Makes the terminals as big as the panel, starting the shell of the one shown if none
    /// runs yet.
    fn fit(&mut self, size: xm_terminal::Size, cx: &mut Context<Self>) {
        let terminals = self.sessions.iter().filter_map(|it| it.terminal.as_ref());
        terminals.for_each(|terminal| terminal.resize(size));
        let session = self.session();
        if session.terminal.is_none() && session.problem.is_none() {
            self.start(size, cx);
        }
    }

    fn start(&mut self, size: xm_terminal::Size, cx: &mut Context<Self>) {
        if let Some(agent) = &self.session().agent {
            let command = (agent.program.clone(), agent.args.clone());
            let (folder, environment) = (agent.folder.clone(), agent.env.clone());
            return self.run(command, folder, environment, size, cx);
        }
        let project = self.workspace.read_with(cx, |workspace, _| {
            let project = workspace.project()?;
            Some(project.entry(project.root()).path().to_path_buf())
        });
        let mut folder = project.ok().flatten().or_else(std::env::home_dir);
        let mut shell = self.shell.clone();
        // In a window that works on another machine the shell is one of that machine, in
        // the folder there: an ssh on the terminal of this one. Its own folder here does
        // not matter.
        let there = self.workspace.read_with(cx, |workspace, _| {
            let machine = workspace.machine()?.to_owned();
            let folder = folder.as_deref().filter(|_| workspace.project().is_some());
            Some(
                match (workspace.remote_terminal(folder), workspace.not_connected()) {
                    (_, Some(why)) => Err(why),
                    (Some(command), None) => Ok(command),
                    (None, None) if workspace.only_files("The terminal").is_some() => {
                        Err(workspace.only_files("The terminal").unwrap_or_default())
                    }
                    (None, None) => Err(format!(
                        "The terminal is not available yet for a folder on {machine}: \
                     it would run on this machine."
                    )),
                },
            )
        });
        match there.ok().flatten() {
            Some(Ok(command)) => {
                (shell, folder) = (command, std::env::home_dir());
                let machine = self
                    .workspace
                    .read_with(cx, |it, _| it.machine().map(str::to_owned));
                self.sessions[self.active].machine = machine.ok().flatten();
            }
            Some(Err(problem)) => {
                self.sessions[self.active].problem = Some(problem);
                return cx.notify();
            }
            None => {}
        }
        let folder = folder.unwrap_or_else(std::env::temp_dir);
        self.run(shell, folder, Vec::new(), size, cx);
    }

    /// Runs a program with its arguments in the terminal shown.
    fn run(
        &mut self,
        (program, arguments): (String, Vec<String>),
        folder: PathBuf,
        environment: Vec<(String, String)>,
        size: xm_terminal::Size,
        cx: &mut Context<Self>,
    ) {
        let options = TerminalOptions {
            program: program.clone(),
            arguments,
            folder,
            environment,
            size,
            palette: palette(&xm_theme::colors(cx)),
            scrollback: DEFAULT_SCROLLBACK,
            // One that ignores that its terminal is gone would work on in the folder.
            by_force: self.session().at_work().is_some(),
        };
        // The terminal reports on its own thread; the task below acts on it on this one.
        let (sender, events) = async_channel::unbounded();
        let started = Terminal::start(options, move |event| {
            let _ = sender.try_send(event);
        });
        let session = &mut self.sessions[self.active];
        let id = session.id;
        match started {
            Ok(terminal) => {
                session.terminal = Some(terminal);
                session._events = Some(cx.spawn(async move |this, cx| {
                    while let Ok(event) = events.recv().await {
                        if this
                            .update(cx, |this, cx| this.apply(id, event, cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                }));
            }
            Err(error) => {
                session.problem = Some(format!("{program} could not be started: {error}"));
                session.tell_over(None, cx);
            }
        }
        // This runs while a frame is drawn, when a notify is not heard.
        let id = cx.entity_id();
        cx.defer(move |cx| cx.notify(id));
    }

    /// Acts on what the terminal `id` reported, if it has not been closed since.
    fn apply(&mut self, id: u64, event: TerminalEvent, cx: &mut Context<Self>) {
        let Some(session) = self.sessions.iter_mut().find(|session| session.id == id) else {
            return;
        };
        match event {
            TerminalEvent::Changed => {}
            TerminalEvent::Exited(code) => {
                session.ended = Some(code);
                session.tell_over(code, cx);
            }
            TerminalEvent::Title(title) => session.title = title,
            // Taken back at the next frame, if this terminal is being looked at.
            TerminalEvent::Bell => session.rang = true,
            TerminalEvent::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
        }
        cx.notify();
    }

    /// Sends the shell what the user typed, and shows where it goes.
    fn send(&mut self, input: Vec<u8>, cx: &mut Context<Self>) {
        let session = self.session();
        if let Some(terminal) = session
            .terminal
            .as_ref()
            .filter(|_| session.ended.is_none())
        {
            terminal.scroll_to_end();
            terminal.write(input);
            cx.notify();
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let session = &mut self.sessions[self.active];
        // Enter starts the agent again, as a shell. It is asked for whether it may be, first.
        if let Some(agent) = &session.agent
            && session.is_interface()
            && session.is_over()
            && keystroke.key == "enter"
        {
            let (key, again) = (agent.key.clone(), (session.id, agent.folder.clone()));
            let chat = session.chat().map(|it| it.past.clone());
            // Held, it was for the program that has ended: it would take the chat out of the panel.
            if chat.is_some() && event.is_held {
                return cx.stop_propagation();
            }
            let _ = self.workspace.update(cx, |it, cx| match chat {
                Some(past) => it.open_past_interface(&key, past, Some(again.0), window, cx),
                None => it.open_agent_interface(&key, Some(again), window, cx),
            });
            return cx.stop_propagation();
        }
        let Some(terminal) = &session.terminal else {
            return;
        };
        if keystroke.modifiers.platform && keystroke.key == "c" {
            // Also of a shell that has ended: what it printed is still there to copy.
            if let Some(text) = terminal.selected_text() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            cx.stop_propagation();
        } else if session.ended.is_some() {
            // Enter starts another shell, at the next frame.
            if keystroke.key == "enter" {
                (session.terminal, session.ended, session.title) = (None, None, None);
                // What installed an agent, or signed in to it, is not run twice.
                session.agent = None;
                cx.stop_propagation();
                cx.notify();
            }
        } else if keystroke.modifiers.platform && keystroke.key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                terminal.scroll_to_end();
                terminal.paste(&text);
            }
            cx.stop_propagation();
            cx.notify();
        } else if let Some(bytes) = key_bytes(keystroke, terminal.application_cursor_keys()) {
            self.send(bytes, cx);
            cx.stop_propagation();
        }
    }

    /// The live terminal shown and where the pointer is on it, if its program is to be told
    /// of the mouse: it asked, and Shift, which leaves the mouse to the user, is not held.
    fn mouse_target(
        &self,
        position: Point<Pixels>,
        modifiers: &Modifiers,
    ) -> Option<(&Terminal, MousePlace)> {
        let session = self.session();
        let terminal = session.terminal.as_ref()?;
        let at = position_at(position - self.origin, self.cell);
        let place = MousePlace {
            line: at.line,
            column: at.column,
            alt: modifiers.alt,
            control: modifiers.control,
        };
        (session.ended.is_none() && !modifiers.shift && terminal.wants_mouse())
            .then_some((terminal, place))
    }

    /// A press is told to a program that asked for the mouse. Otherwise the left button
    /// starts a selection where the pointer is: of cells, of words with a double click, of
    /// lines with a triple one. It also takes away the selection there was.
    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle);
        let button = terminal_button(event.button);
        if let Some((terminal, place)) = self.mouse_target(event.position, &event.modifiers) {
            let Some(button) = button.filter(|_| self.held.is_none()) else {
                return;
            };
            terminal.clear_selection();
            terminal.mouse(MouseAction::Press(button), place);
            self.held = Some(Held::Reported(button));
            self.told = Some((place.line, place.column));
        } else if let Some(terminal) = &self.session().terminal
            && event.button == MouseButton::Left
        {
            let kind = match event.click_count {
                0 | 1 => SelectionKind::Cells,
                2 => SelectionKind::Words,
                _ => SelectionKind::Lines,
            };
            terminal.select(kind, position_at(event.position - self.origin, self.cell));
            self.held = Some(Held::Selecting);
        }
        cx.notify();
    }

    /// The mouse moved, anywhere in the window, while it was held down after a press here.
    /// A selection ends where the pointer is; above or below the screen the view moves a
    /// line that way, so that it can grow over the scrollback. A program that was told of
    /// the press is told where the pointer went.
    fn on_drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(terminal) = &self.sessions[self.active].terminal else {
            return;
        };
        let at = event.position - self.origin;
        let cell = position_at(at, self.cell);
        match self.held {
            // The button was released where we could not see it, outside the window.
            Some(_) if event.pressed_button.is_none() => self.release(event.position, cx),
            Some(Held::Selecting) => {
                if at.y < px(0.0) {
                    terminal.scroll(1);
                } else if at.y >= self.cell.height * terminal.size().lines as f32 {
                    terminal.scroll(-1);
                }
                terminal.extend_selection(cell);
                cx.notify();
            }
            Some(Held::Reported(button)) if self.told != Some((cell.line, cell.column)) => {
                let place = MousePlace {
                    line: cell.line,
                    column: cell.column,
                    alt: event.modifiers.alt,
                    control: event.modifiers.control,
                };
                terminal.mouse(MouseAction::Move(Some(button)), place);
                self.told = Some((cell.line, cell.column));
            }
            _ => {}
        }
    }

    /// The button that was held is up: a program that was told of the press is told.
    fn release(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let held = self.held.take();
        if let (Some(Held::Reported(button)), Some(terminal)) = (held, &self.session().terminal) {
            let at = position_at(position - self.origin, self.cell);
            let place = MousePlace {
                line: at.line,
                column: at.column,
                ..MousePlace::default()
            };
            terminal.mouse(MouseAction::Release(button), place);
        }
        cx.notify();
    }

    /// The pointer moved over the screen with no button held: a program that asked to hear
    /// of every move is told when it comes to another cell.
    fn on_hover(&mut self, event: &MouseMoveEvent, _: &mut Window, _: &mut Context<Self>) {
        if self.held.is_some() || event.pressed_button.is_some() {
            return;
        }
        let target = self.mouse_target(event.position, &event.modifiers);
        let Some((terminal, place)) = target else {
            return;
        };
        if self.told != Some((place.line, place.column)) {
            terminal.mouse(MouseAction::Move(None), place);
            self.told = Some((place.line, place.column));
        }
    }

    fn on_scroll_wheel(
        &mut self,
        event: &ScrollWheelEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Turning the wheel towards older lines gives a positive distance.
        let line_height = self.cell.height;
        self.wheel += event.delta.pixel_delta(line_height).y;
        let lines = (self.wheel / line_height).trunc();
        self.wheel -= line_height * lines;
        if lines == 0.0 {
            return;
        }
        // A program that asked for the mouse, or a full-screen one, gets the wheel.
        if let Some((terminal, place)) = self.mouse_target(event.position, &event.modifiers) {
            terminal.wheel(lines as i32, place);
        } else if let Some(terminal) = &self.session().terminal {
            let live = self.session().ended.is_none() && !event.modifiers.shift;
            let place = MousePlace::default();
            if live {
                terminal.wheel(lines as i32, place)
            } else {
                terminal.scroll(lines as i32)
            }
        }
        cx.notify();
    }

    /// The terminals as a list, each with a button to close it, under a button for a new one.
    /// A click there leaves the keyboard with the terminal.
    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = xm_theme::colors(cx);
        let button = |name: String| {
            let button = div()
                .id(SharedString::from(name.clone()))
                .px_1()
                .rounded_sm();
            button
                .debug_selector(move || name)
                .hover(|button| button.bg(colors.list_selection_background))
        };
        let rows = self.titles().into_iter().enumerate().map(|(index, title)| {
            let close = button(format!("terminal-close-{index}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.close(index, cx);
                }))
                .child("\u{d7}");
            div()
                .id(SharedString::from(format!("terminal-tab-{index}")))
                .debug_selector(move || format!("terminal-tab-{index}"))
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .py_0p5()
                .when(index == self.active, |row| {
                    row.bg(colors.list_selection_background)
                        .text_color(colors.text)
                })
                .hover(|row| row.bg(colors.list_selection_background))
                .on_click(cx.listener(move |this, _, _, cx| this.select(index, cx)))
                .when(self.sessions[index].rang, |row| {
                    let mark = div().flex_none().size(px(6.0)).rounded_full();
                    row.child(
                        mark.debug_selector(move || format!("terminal-bell-{index}"))
                            .bg(colors.accent),
                    )
                })
                .children(self.sessions[index].agent.as_ref().map(|agent| {
                    let icon = agent.icon.as_ref();
                    render_icon(icon, &agent.name, px(12.0), colors.text_muted, cx)
                        .debug_selector(move || format!("terminal-agent-{index}"))
                }))
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(title),
                )
                .child(close)
        });
        let new = button("terminal-new".to_owned())
            .on_click(cx.listener(|this, _, _, cx| this.new_terminal(cx)))
            .child("+ New Terminal");
        div()
            .id("terminal-list")
            .w(LIST_WIDTH)
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .border_l_1()
            .border_color(colors.border)
            .text_xs()
            .text_color(colors.text_muted)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, _| window.focus(&this.focus_handle)),
            )
            .child(div().flex().px_1().py_0p5().child(new))
            .children(rows)
            .into_any_element()
    }
}

impl Workspace {
    /// The New Terminal command: shows the Terminal panel with the keyboard, and opens
    /// another terminal in it unless the panel is new, with its first terminal still unused.
    pub fn new_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = SharedString::from(TerminalPanel::ID);
        let built = self.bottom_panel_views.contains_key(&id);
        self.show_bottom_panel(&id, window, cx);
        let view = self
            .bottom_panel_views
            .get(&id)
            .map(|(_, view)| view.clone());
        let panel = view.and_then(|view| view.downcast::<TerminalPanel>().ok());
        if let Some(panel) = panel.filter(|_| built) {
            panel.update(cx, |panel, cx| panel.new_terminal(cx));
        }
    }
}

/// The button as a program in the terminal knows it, if it is one it can be told about.
fn terminal_button(button: MouseButton) -> Option<TerminalMouseButton> {
    match button {
        MouseButton::Left => Some(TerminalMouseButton::Left),
        MouseButton::Middle => Some(TerminalMouseButton::Middle),
        MouseButton::Right => Some(TerminalMouseButton::Right),
        _ => None,
    }
}

/// The cell at a place, given from the corner of the screen. A place before the screen is
/// on its first line or column; one after it is brought back by the terminal.
fn position_at(at: Point<Pixels>, cell: gpui::Size<Pixels>) -> Position {
    let column = (at.x / cell.width).max(0.0);
    Position {
        line: (at.y / cell.height).max(0.0) as usize,
        column: column as usize,
        right_half: column.fract() >= 0.5,
    }
}

/// How many cells of `cell` fit in `area`: at least a few, so that a dock dragged nearly
/// shut does not ask the shell for a terminal of no size.
fn grid_size(area: gpui::Size<Pixels>, cell: gpui::Size<Pixels>) -> xm_terminal::Size {
    let count = |area: Pixels, cell: Pixels, least: f32| (area / cell).floor().clamp(least, 1000.0);
    xm_terminal::Size {
        columns: count(area.width, cell.width, 10.0) as u16,
        lines: count(area.height, cell.height, 2.0) as u16,
        cell_width: f32::from(cell.width).round() as u16,
        cell_height: f32::from(cell.height).round() as u16,
    }
}

/// The colour a program asked for, in the theme. Past the theme's 16 the palette is the
/// fixed one of xterm: a 6x6x6 colour cube, then 24 greys.
fn theme_color(color: Color, colors: &ThemeColors) -> Hsla {
    let level = |step: u8| if step == 0 { 0 } else { 55 + 40 * step as u32 };
    match color {
        Color::Foreground => colors.editor_foreground,
        Color::Background => colors.bottom_dock_background,
        Color::Indexed(index @ 0..16) => colors.terminal_ansi[index as usize],
        Color::Indexed(index @ 16..232) => {
            let index = index - 16;
            let (red, green, blue) = (index / 36, index / 6 % 6, index % 6);
            rgb(level(red) << 16 | level(green) << 8 | level(blue)).into()
        }
        Color::Indexed(index) => rgb((8 + 10 * (index as u32 - 232)) * 0x010101).into(),
        Color::Rgb(red, green, blue) => {
            rgb((red as u32) << 16 | (green as u32) << 8 | blue as u32).into()
        }
    }
}

/// The theme's colours, for the programs that ask for them.
fn palette(colors: &ThemeColors) -> Palette {
    let part = |part: f32| (part * 255.0).round() as u8;
    let parts = |color: Hsla| {
        let color = color.to_rgb();
        (part(color.r), part(color.g), part(color.b))
    };
    Palette {
        foreground: parts(theme_color(Color::Foreground, colors)),
        background: parts(theme_color(Color::Background, colors)),
        cursor: parts(colors.editor_cursor),
        indexed: std::array::from_fn(|index| {
            parts(theme_color(Color::Indexed(index as u8), colors))
        }),
    }
}

/// How a cell is painted: its text colour, its background if not the panel's, and its font.
#[derive(Clone, PartialEq)]
struct CellStyle {
    foreground: Hsla,
    background: Option<Hsla>,
    font: Font,
    underline: bool,
    strikethrough: bool,
}

/// `cursor` is whether the cursor is on the cell and, if so, whether the panel has the
/// keyboard: then the cell is a solid block, otherwise a faint one.
fn cell_style(
    cell: &Cell,
    cursor: Option<bool>,
    family: &SharedString,
    colors: &ThemeColors,
) -> CellStyle {
    let mut foreground = theme_color(cell.foreground, colors);
    let mut background =
        (cell.background != Color::Background).then(|| theme_color(cell.background, colors));
    if cell.inverse {
        let behind = background.unwrap_or(colors.bottom_dock_background);
        (foreground, background) = (behind, Some(foreground));
    }
    if cell.dim {
        foreground = foreground.opacity(0.6);
    }
    if cell.selected {
        background = Some(colors.editor_selection);
    }
    match cursor {
        Some(true) => {
            (foreground, background) = (colors.bottom_dock_background, Some(colors.editor_cursor));
        }
        Some(false) => background = Some(colors.editor_cursor.opacity(0.4)),
        None => {}
    }
    let mut font = font(family.clone());
    if cell.bold {
        font.weight = FontWeight::BOLD;
    }
    if cell.italic {
        font.style = FontStyle::Italic;
    }
    CellStyle {
        foreground,
        background,
        font,
        underline: cell.underline,
        strikethrough: cell.strikethrough,
    }
}

/// Cells next to each other on a line that are painted alike, as one piece of text.
struct Piece {
    column: usize,
    columns: usize,
    text: String,
    style: CellStyle,
}

/// Cuts a line into pieces. A character that is not ASCII is a piece of its own: its glyph
/// may be wider or narrower than its cells, and must not push its neighbours off theirs.
fn pieces(
    cells: &[Cell],
    cursor: Option<(usize, bool)>,
    family: &SharedString,
    colors: &ThemeColors,
) -> Vec<Piece> {
    let mut pieces: Vec<Piece> = Vec::new();
    let mut alone = false;
    for (column, cell) in cells.iter().enumerate().filter(|(_, cell)| cell.width > 0) {
        let on_cursor = cursor
            .filter(|(at, _)| *at == column)
            .map(|(_, focused)| focused);
        let style = cell_style(cell, on_cursor, family, colors);
        let character = if cell.hidden { ' ' } else { cell.character };
        let was_alone = std::mem::replace(&mut alone, !character.is_ascii() || on_cursor.is_some());
        let last = pieces
            .last_mut()
            .filter(|last| !alone && !was_alone && last.style == style);
        let piece = match last {
            Some(piece) => piece,
            None => {
                pieces.push(Piece {
                    column,
                    columns: 0,
                    text: String::new(),
                    style,
                });
                pieces.last_mut().expect("just pushed")
            }
        };
        piece.columns += cell.width as usize;
        piece.text.push(character);
        piece.text.extend(&cell.combining);
    }
    pieces
}

/// What a screen is painted with: the font, the size its cells have with it, and the colours.
struct Look {
    font: TerminalFont,
    cell: gpui::Size<Pixels>,
    colors: ThemeColors,
}

fn paint_screen(
    screen: &Screen,
    origin: Point<Pixels>,
    focused: bool,
    look: &Look,
    window: &mut Window,
    cx: &mut App,
) {
    let Look { font, cell, colors } = look;
    for (line, cells) in screen.lines.iter().enumerate() {
        let cursor = screen.cursor.filter(|cursor| cursor.line == line);
        let cursor = cursor.map(|cursor| (cursor.column, focused));
        for piece in pieces(cells, cursor, &font.family, colors) {
            let at = origin + point(cell.width * piece.column as f32, cell.height * line as f32);
            let style = piece.style;
            if let Some(background) = style.background {
                let area = size(cell.width * piece.columns as f32, cell.height);
                window.paint_quad(fill(Bounds::new(at, area), background));
            }
            if piece.text.trim().is_empty() && !style.underline && !style.strikethrough {
                continue;
            }
            let line_style = |thickness| (thickness, Some(style.foreground));
            let run = TextRun {
                len: piece.text.len(),
                font: style.font,
                color: style.foreground,
                background_color: None,
                underline: style.underline.then(|| {
                    let (thickness, color) = line_style(px(1.0));
                    UnderlineStyle {
                        thickness,
                        color,
                        wavy: false,
                    }
                }),
                strikethrough: style.strikethrough.then(|| {
                    let (thickness, color) = line_style(px(1.0));
                    StrikethroughStyle { thickness, color }
                }),
            };
            let text_system = window.text_system();
            let shaped = text_system.shape_line(piece.text.into(), font.size, &[run], None);
            let _ = shaped.paint(at, cell.height, window, cx);
        }
    }
}

/// Paints the text an input method is composing where the cursor is, underlined, over
/// what the screen has there.
fn paint_composition(
    text: &str,
    at: Point<Pixels>,
    look: &Look,
    window: &mut Window,
    cx: &mut App,
) {
    let Look { font, cell, colors } = look;
    let run = TextRun {
        len: text.len(),
        font: gpui::font(font.family.clone()),
        color: colors.editor_foreground,
        background_color: None,
        underline: Some(UnderlineStyle {
            thickness: px(1.0),
            color: Some(colors.editor_foreground),
            wavy: false,
        }),
        strikethrough: None,
    };
    let text_system = window.text_system();
    let shaped = text_system.shape_line(text.to_owned().into(), font.size, &[run], None);
    let area = Bounds::new(at, size(shaped.width, cell.height));
    window.paint_quad(fill(area, colors.bottom_dock_background));
    let _ = shaped.paint(at, cell.height, window, cx);
}

impl Render for TerminalPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Drawn in the window the user is in: the terminal shown is being looked at.
        if window.is_window_active() {
            self.sessions[self.active].rang = false;
        }
        let colors = xm_theme::colors(cx);
        // Width of one character, as the editor measures it: the font is monospace.
        let text_system = window.text_system();
        let terminal_font = TerminalFont::of_window(window.window_handle().window_id(), cx);
        let font_id = text_system.resolve_font(&font(terminal_font.family.clone()));
        let advance = text_system.ch_advance(font_id, terminal_font.size).ok();
        let cell = size(
            advance
                .filter(|width| *width > px(0.0))
                .unwrap_or(terminal_font.size * 0.6),
            terminal_font.line_height,
        );
        let look = Look {
            font: terminal_font,
            cell,
            colors,
        };

        let focus_handle = self.focus_handle.clone();
        let focused = focus_handle.is_focused(window);
        let (measured, painted) = (cx.entity(), cx.entity());
        // While dragging, the mouse is followed over the whole window: an element only hears
        // of it while the pointer is over it.
        let dragged = self.held.is_some().then(|| cx.entity());
        let composing = self.composing.clone();
        let screen = canvas(
            move |bounds, _, cx| {
                measured.update(cx, |this, cx| {
                    (this.origin, this.cell) = (bounds.origin, cell);
                    this.fit(grid_size(bounds.size, cell), cx);
                });
            },
            move |bounds, _, window, cx| {
                let input = ElementInputHandler::new(bounds, painted.clone());
                window.handle_input(&focus_handle, input, cx);
                // Read here, after the measure: the screen already has this frame's size.
                let screen = painted
                    .read(cx)
                    .session()
                    .terminal
                    .as_ref()
                    .map(Terminal::screen);
                if let Some(screen) = screen {
                    paint_screen(&screen, bounds.origin, focused, &look, window, cx);
                    if let (Some(text), Some(cursor)) = (&composing, screen.cursor) {
                        let at = point(
                            cell.width * cursor.column as f32,
                            cell.height * cursor.line as f32,
                        );
                        paint_composition(text, bounds.origin + at, &look, window, cx);
                    }
                }
                let Some(dragged) = dragged else { return };
                let released = dragged.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        dragged.update(cx, |this, cx| this.on_drag(event, cx));
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        released.update(cx, |this, cx| {
                            let button = terminal_button(event.button);
                            let held = match this.held {
                                Some(Held::Selecting) => event.button == MouseButton::Left,
                                Some(Held::Reported(held)) => button == Some(held),
                                None => false,
                            };
                            if held {
                                this.release(event.position, cx);
                            }
                        });
                    }
                });
            },
        );

        let session = self.session();
        let agent = session.agent.as_ref().map(|it| it.name.as_ref());
        let name = agent.unwrap_or("The shell");
        let ended = session.ended.map(|code| match code {
            Some(code) => format!("{name} has ended (exit code {code})."),
            None => format!("{name} was ended by a signal."),
        });
        let message = match (ended.or_else(|| session.problem.clone()), agent) {
            (None, Some(name)) if session.is_leaving => Some(format!(
                "{name} was told to end, and has {} seconds for it. Close this tab again to end it \
                 now by force: what it has not written yet is lost.",
                STOP_TIMEOUT.as_secs()
            )),
            (Some(message), _) if session.chat().is_some() => Some(format!(
                "{message} Press Enter to go on with this chat here, and not in the panel."
            )),
            (Some(message), _) if session.is_interface() => {
                Some(format!("{message} Press Enter to start it again."))
            }
            (Some(message), Some(_)) if session.ended.is_some() => {
                Some(format!("{message} Press Enter for a shell."))
            }
            (Some(message), None) if session.ended.is_some() => {
                Some(format!("{message} Press Enter to start another."))
            }
            (message, _) => message,
        };
        let message = message.map(|message| {
            let message_row = div()
                .flex_none()
                .py_1()
                .text_xs()
                .text_color(colors.text_muted);
            message_row
                .debug_selector(|| "terminal-message".into())
                .child(message)
        });

        let terminal = div()
            .id("terminal-panel")
            .debug_selector(|| "terminal-panel".into())
            .track_focus(&self.focus_handle)
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .p(PADDING)
            .on_any_mouse_down(cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_hover))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
            .child(div().flex_1().min_h_0().child(screen.size_full()))
            .children(message);
        div()
            .size_full()
            .flex()
            .child(terminal)
            .child(self.render_list(cx))
    }
}

/// Text from the system's text input goes to the shell as it is. The only text the panel
/// has to tell the system about is the one an input method is composing: it is kept here,
/// shown at the cursor, and sent to the shell once finished.
impl EntityInputHandler for TerminalPanel {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let composing = self.composing.as_ref()?;
        Some(0..composing.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.composing = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composing = None;
        self.send(text.as_bytes().to_vec(), cx);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Nobody hears its keys.
        xm_editor::LastWritten::now(cx);
        self.composing = (!text.is_empty()).then(|| text.to_owned());
        cx.notify();
    }

    /// Where the composition is: the cursor's cell, for the input method's own window.
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let cursor = self.session().terminal.as_ref()?.screen().cursor?;
        let at = point(
            self.cell.width * cursor.column as f32,
            self.cell.height * cursor.line as f32,
        );
        Some(Bounds::new(self.origin + at, self.cell))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::{Duration, Instant};

    use gpui::{Entity, TestAppContext, VisualTestContext};

    use super::*;

    fn panel<'a>(
        program: &str,
        script: &str,
        cx: &'a mut TestAppContext,
    ) -> (Entity<TerminalPanel>, &'a mut VisualTestContext) {
        cx.update(xm_theme::init);
        let shell = (program.to_owned(), vec!["-c".to_owned(), script.to_owned()]);
        let (panel, cx) =
            cx.add_window_view(|_, cx| TerminalPanel::new(WeakEntity::new_invalid(), shell, cx));
        cx.update(|window, cx| window.focus(&panel.read(cx).focus_handle));
        (panel, cx)
    }

    /// Lets the shell work until the panel is as asked.
    fn wait_for(
        panel: &Entity<TerminalPanel>,
        cx: &mut VisualTestContext,
        wanted: impl Fn(&TerminalPanel) -> bool,
    ) {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            if panel.read_with(cx, |panel, _| wanted(panel)) {
                return;
            }
            let text = panel.read_with(cx, |panel, _| panel.text());
            assert!(
                Instant::now() < end,
                "the panel never got there, it shows:\n{text}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[gpui::test]
    fn keys_text_and_pastes_reach_the_shell_and_its_end_is_told(cx: &mut TestAppContext) {
        let (panel, cx) = panel(
            "/bin/sh",
            "stty size; read a; read b; echo \"<$a|$b>\"; exit 4",
            cx,
        );
        // The shell was started at the size the panel measured, not a default one.
        wait_for(&panel, cx, |panel| panel.text().contains(' '));
        let size = panel.read_with(cx, |panel, _| panel.text());
        assert_ne!(size.lines().next(), Some("24 80"));

        cx.simulate_input("ab");
        cx.simulate_keystrokes("backspace enter");
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("pasted\n".into()));
        cx.simulate_keystrokes("cmd-v");
        wait_for(&panel, cx, |panel| panel.ended().is_some());
        panel.read_with(cx, |panel, _| {
            assert!(panel.text().contains("<a|pasted>"), "{}", panel.text());
            assert_eq!(panel.ended(), Some(Some(4)));
        });
        assert!(cx.debug_bounds("terminal-message").is_some());

        // Typing does nothing now; Enter starts the shell again.
        cx.simulate_input("x");
        cx.simulate_keystrokes("enter");
        wait_for(&panel, cx, |panel| {
            panel.ended().is_none() && !panel.text().is_empty()
        });
        cx.simulate_input("c");
        cx.simulate_keystrokes("enter");
        cx.simulate_input("d");
        cx.simulate_keystrokes("enter");
        wait_for(&panel, cx, |panel| panel.text().contains("<c|d>"));
    }

    #[gpui::test]
    fn every_terminal_follows_the_font_of_the_settings(cx: &mut TestAppContext) {
        use xm_settings::{READ_INTERVAL, Settings, SettingsRegistry};

        let file = std::env::temp_dir().join(format!("xm-terminal-font-{}", std::process::id()));
        std::fs::write(&file, "").unwrap();
        let mut registry = SettingsRegistry::default();
        xm_editor::register_settings(&mut registry).unwrap();
        crate::register_terminal_settings(&mut registry).unwrap();
        cx.update(|cx| Settings::init(registry, Some(file.clone()), cx));
        let (panel, cx) = panel("/bin/sh", "cat", cx);
        cx.run_until_parked();
        panel.update(cx, |panel, cx| panel.new_terminal(cx));
        let write = |text: &str, cx: &mut VisualTestContext| {
            std::fs::write(&file, text).unwrap();
            cx.executor().advance_clock(READ_INTERVAL);
            cx.run_until_parked();
            let window = cx.window_handle().window_id();
            let font = cx.update(|_, cx| TerminalFont::of_window(window, cx));
            let sizes = panel.read_with(cx, |panel, _| {
                assert_eq!(panel.cell.height, font.line_height);
                let terminals = panel.sessions.iter().map(|it| it.terminal.as_ref());
                let sizes = terminals.map(|it| it.unwrap().size());
                sizes.collect::<Vec<_>>()
            });
            assert_eq!(sizes[0], sizes[1], "the one that is not shown too");
            let (size, height) = (f32::from(font.size), f32::from(font.line_height));
            (font.family.to_string(), size, height, sizes[0])
        };
        let (family, size, height, before) = write("", cx);
        assert_eq!((family.as_str(), size, height), ("Menlo", 13.0, 20.0));

        // Those of the editor, until it has its own.
        let editor = "editor = { font_family = 'Courier', font_size = 26 }\n";
        let (family, size, height, large) = write(editor, cx);
        assert_eq!((family.as_str(), size, height), ("Courier", 26.0, 40.0));
        assert_eq!(large.lines, before.lines / 2);
        assert!(large.columns <= before.columns / 2 + 1);
        let own = format!("{editor}terminal = {{ font_family = 'Monaco', font_size = 13 }}");
        let (family, size, height, now) = write(&own, cx);
        assert_eq!((family.as_str(), size, height), ("Monaco", 13.0, 20.0));
        assert_eq!(now, before);

        // The height the editor is given counts here too, but not under the size of the font.
        for (text, expected) in [
            ("editor.line_height = 30", (13.0, 30.0)),
            (
                "editor.line_height = 30\nterminal.line_height = 25",
                (13.0, 25.0),
            ),
            (
                "terminal.font_size = 26\nterminal.line_height = 10",
                (26.0, 26.0),
            ),
            ("terminal.font_size = 1", (6.0, 9.0)),
        ] {
            let (_, size, height, _) = write(text, cx);
            assert_eq!((size, height), expected, "{text}");
        }
        let _ = std::fs::remove_file(&file);
    }

    #[gpui::test]
    fn terminals_are_opened_switched_and_closed_and_closing_ends_the_shell(
        cx: &mut TestAppContext,
    ) {
        // The first line each shell reads names its terminal; then it says which it is.
        let script = r"read name; printf '\033]0;%s\007' $name; echo $name is $$; cat";
        let (panel, cx) = panel("/bin/sh", script, cx);
        let click = |selector: &'static str, cx: &mut VisualTestContext| {
            let bounds = cx.debug_bounds(selector).expect(selector);
            cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        };
        let name = |name: &str, cx: &mut VisualTestContext| {
            cx.simulate_input(name);
            cx.simulate_keystrokes("enter");
        };
        let state = |cx: &mut VisualTestContext| {
            panel.read_with(cx, |panel, _| (panel.titles(), panel.active()))
        };
        // Until its program names it, a terminal is called as its shell.
        assert_eq!(state(cx), (vec!["sh".to_owned()], 0));
        name("one", cx);
        wait_for(&panel, cx, |panel| panel.text().contains("one is "));
        let pid = panel.read_with(cx, |panel, _| panel.text());
        let pid = pid
            .lines()
            .find_map(|line| line.strip_prefix("one is "))
            .unwrap()
            .to_owned();
        let alive = || {
            let kill = std::process::Command::new("kill")
                .args(["-0", &pid])
                .output();
            kill.expect("kill runs").status.success()
        };

        // The button opens another and shows it; what is typed goes to the one shown.
        click("terminal-new", cx);
        name("two", cx);
        // What it prints is on the screen before the panel is told the title.
        wait_for(&panel, cx, |panel| {
            panel.text().contains("two is ") && panel.titles() == ["one", "two"]
        });
        assert_eq!(state(cx).1, 1);
        assert!(!panel.read_with(cx, |panel, _| panel.text().contains("one")));

        // A click on a tab shows that terminal, as it was left.
        click("terminal-tab-0", cx);
        assert_eq!(state(cx).1, 0);
        assert!(panel.read_with(cx, |panel, _| panel.text().contains("one is ")));

        // Closing the one shown ends its shell and shows the next.
        assert!(alive());
        click("terminal-close-0", cx);
        assert_eq!(state(cx), (vec!["two".to_owned()], 0));
        assert!(panel.read_with(cx, |panel, _| panel.text().contains("two is ")));
        let end = Instant::now() + Duration::from_secs(10);
        while alive() {
            assert!(
                Instant::now() < end,
                "the closed terminal's shell is still running"
            );
            std::thread::sleep(Duration::from_millis(20));
        }

        // Closing one before the one shown keeps that one shown.
        click("terminal-new", cx);
        click("terminal-new", cx);
        name("four", cx);
        wait_for(&panel, cx, |panel| panel.text().contains("four is "));
        click("terminal-close-1", cx);
        assert_eq!(state(cx), (vec!["two".to_owned(), "four".to_owned()], 1));

        // After the last is closed there is a new one.
        click("terminal-close-0", cx);
        click("terminal-close-0", cx);
        assert_eq!(state(cx), (vec!["sh".to_owned()], 0));
        name("five", cx);
        wait_for(&panel, cx, |panel| panel.text().contains("five is "));
    }

    #[gpui::test]
    fn the_bell_marks_a_terminal_until_it_is_looked_at(cx: &mut TestAppContext) {
        let script = r"while read word; do printf '\007'; echo $word rang; done";
        let (panel, cx) = panel("/bin/sh", script, cx);
        cx.update(|window, _| window.activate_window());
        let rang = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            panel.read_with(cx, |panel, _| {
                let rang = panel.sessions.iter().map(|session| session.rang);
                rang.collect::<Vec<_>>()
            })
        };
        let ring = |word: &str, cx: &mut VisualTestContext| {
            // Straight to the first terminal, shown or not.
            let line = format!("{word}\r").into_bytes();
            panel.read_with(cx, |panel, _| {
                panel.sessions[0].terminal.as_ref().unwrap().write(line)
            });
            let heard = format!("{word} rang");
            wait_for(&panel, cx, move |panel| {
                let terminal = panel.sessions[0].terminal.as_ref().unwrap();
                terminal.screen().text().contains(&heard)
            });
        };

        // Of the terminal shown: it is being looked at.
        ring("one", cx);
        assert_eq!(rang(cx), [false]);

        // Of another: it is marked until it is shown.
        panel.update(cx, |panel, cx| panel.new_terminal(cx));
        ring("two", cx);
        assert_eq!(rang(cx), [true, false]);
        let mark = cx.debug_bounds("terminal-bell-0").expect("the mark");
        let tab = cx.debug_bounds("terminal-tab-0").expect("the tab");
        assert!(tab.contains(&mark.center()));
        cx.simulate_click(tab.center(), Modifiers::default());
        assert_eq!(rang(cx), [false, false]);

        // Of the one shown while the user is in another window: until they come back.
        cx.deactivate_window();
        ring("three", cx);
        assert_eq!(rang(cx), [true, false]);
        cx.update(|window, _| window.activate_window());
        assert_eq!(rang(cx), [false, false]);
    }

    #[gpui::test]
    fn a_program_is_told_the_themes_colours_and_can_set_the_clipboard(cx: &mut TestAppContext) {
        // `cat -v` shows the escape character as `^[`.
        let script = r"ask() { printf '\033]11;?\007'; }; ask; read go; ask; printf '\033]52;c;aGVsbG8=\007'; cat -v";
        let (panel, cx) = panel("/bin/sh", script, cx);
        let answer = |theme: xm_theme::Theme| {
            let (red, green, blue) = palette(&theme.colors).background;
            format!("^[]11;rgb:{red:02x}{red:02x}/{green:02x}{green:02x}/{blue:02x}{blue:02x}^G")
        };
        let (dark, light) = (
            answer(xm_theme::Theme::dark()),
            answer(xm_theme::Theme::light()),
        );
        assert_ne!(dark, light);
        wait_for(&panel, cx, |panel| panel.text().contains(&dark));

        cx.update(|_, cx| xm_theme::set_theme(xm_theme::Theme::light(), cx));
        cx.simulate_keystrokes("enter");
        wait_for(&panel, cx, |panel| panel.text().contains(&light));
        let end = Instant::now() + Duration::from_secs(10);
        let copied = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            cx.read_from_clipboard().and_then(|item| item.text())
        };
        while copied(cx).as_deref() != Some("hello") {
            assert!(Instant::now() < end, "the clipboard was not set");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[gpui::test]
    fn dragging_selects_text_and_it_is_copied(cx: &mut TestAppContext) {
        let (panel, cx) = panel("/bin/sh", "echo hello world; echo second line; cat", cx);
        wait_for(&panel, cx, |panel| panel.text().contains("second line"));
        // The middle of the left or right half of a cell.
        let place = |line: usize, column: usize, right: bool, cx: &mut VisualTestContext| {
            let (origin, cell) = panel.read_with(cx, |panel, _| (panel.origin, panel.cell));
            let across = column as f32 + if right { 0.75 } else { 0.25 };
            origin + point(cell.width * across, cell.height * (line as f32 + 0.5))
        };
        let copied = |cx: &mut VisualTestContext| {
            cx.simulate_keystrokes("cmd-c");
            cx.read_from_clipboard().and_then(|item| item.text())
        };
        let none = gpui::Modifiers::default();
        cx.write_to_clipboard(ClipboardItem::new_string("before".into()));

        // From the w of world to the d of second, also while the pointer is off the panel.
        let (from, to) = (place(0, 6, false, cx), place(1, 5, true, cx));
        cx.simulate_mouse_down(from, MouseButton::Left, none);
        cx.simulate_mouse_move(point(px(2.0), px(2.0)), MouseButton::Left, none);
        cx.simulate_mouse_move(to, MouseButton::Left, none);
        cx.simulate_mouse_up(to, MouseButton::Left, none);
        assert_eq!(copied(cx).as_deref(), Some("world\nsecond"));
        // Once released, the mouse no longer changes it.
        cx.simulate_mouse_move(from, None, none);
        assert_eq!(copied(cx).as_deref(), Some("world\nsecond"));

        // A double click takes the word, a triple one the line.
        let press = |position, click_count, cx: &mut VisualTestContext| {
            cx.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers: none,
                click_count,
                first_mouse: false,
            });
            cx.simulate_mouse_up(position, MouseButton::Left, none);
        };
        press(place(1, 8, false, cx), 2, cx);
        assert_eq!(copied(cx).as_deref(), Some("line"));
        press(place(0, 2, false, cx), 3, cx);
        assert_eq!(copied(cx).as_deref(), Some("hello world\n"));

        // A plain click selects nothing: there is nothing to copy, and the clipboard stays.
        press(place(0, 2, false, cx), 1, cx);
        assert_eq!(copied(cx).as_deref(), Some("hello world\n"));
        assert!(panel.read_with(cx, |panel, _| panel.held.is_none()));
    }

    #[gpui::test]
    fn the_mouse_and_the_wheel_go_to_a_program_that_asked_for_them(cx: &mut TestAppContext) {
        // The program asks for presses and drags, as numbers; `cat -v` shows what it is told.
        let script = r"printf '\033[?1002h\033[?1006hready\n'; cat -v";
        let (panel, cx) = panel("/bin/sh", script, cx);
        wait_for(&panel, cx, |panel| panel.text().contains("ready"));
        let place = |line: usize, column: usize, cx: &mut VisualTestContext| {
            let (origin, cell) = panel.read_with(cx, |panel, _| (panel.origin, panel.cell));
            let cells = point(cell.width * column as f32, cell.height * line as f32);
            origin + cells + point(cell.width / 2.0, cell.height / 2.0)
        };
        let wheel = |lines: f32, modifiers, cx: &mut VisualTestContext| {
            let position = place(1, 1, cx);
            cx.simulate_event(ScrollWheelEvent {
                position,
                delta: gpui::ScrollDelta::Lines(point(0.0, lines)),
                modifiers,
                touch_phase: gpui::TouchPhase::Moved,
            });
        };
        let none = Modifiers::default();
        let shift = Modifiers::shift();
        let told = |reports: &'static str, cx: &mut VisualTestContext| {
            cx.simulate_keystrokes("enter");
            wait_for(&panel, cx, move |panel| {
                panel.text().replace('\n', "").matches(reports).count() == 2
            });
        };

        // A press, a drag over two cells, of which the program hears once each, a release.
        let (from, to) = (place(2, 4, cx), place(3, 6, cx));
        cx.simulate_mouse_down(from, MouseButton::Left, none);
        cx.simulate_mouse_move(from, MouseButton::Left, none);
        cx.simulate_mouse_move(to, MouseButton::Left, none);
        cx.simulate_mouse_move(to, MouseButton::Left, none);
        cx.simulate_mouse_up(to, MouseButton::Left, none);
        // Moves with no button held were not asked for.
        cx.simulate_mouse_move(from, None, none);
        told("^[[<0;5;3M^[[<32;7;4M^[[<0;7;4m", cx);
        assert!(panel.read_with(cx, |panel, _| panel.held.is_none()));

        // The right button and the wheel, a line down.
        cx.simulate_mouse_down(from, MouseButton::Right, none);
        cx.simulate_mouse_up(from, MouseButton::Right, none);
        wheel(-1.0, none, cx);
        told("^[[<2;5;3M^[[<2;5;3m^[[<65;2;2M", cx);

        // With Shift the mouse selects, as it does when no program wants it.
        let (from, to) = (place(0, 0, cx), place(0, 5, cx));
        cx.simulate_mouse_down(from, MouseButton::Left, shift);
        cx.simulate_mouse_move(to, MouseButton::Left, shift);
        cx.simulate_mouse_up(to, MouseButton::Left, shift);
        cx.simulate_keystrokes("cmd-c");
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some("ready"));
    }

    #[gpui::test]
    fn the_wheel_sends_arrow_keys_to_a_full_screen_program(cx: &mut TestAppContext) {
        let script = r"printf '\033[?1049hfull\n'; cat -v";
        let (panel, cx) = panel("/bin/sh", script, cx);
        wait_for(&panel, cx, |panel| panel.text().contains("full"));
        let position = panel.read_with(cx, |panel, _| panel.origin + point(px(4.0), px(4.0)));
        cx.simulate_event(ScrollWheelEvent {
            position,
            delta: gpui::ScrollDelta::Lines(point(0.0, 2.0)),
            modifiers: Modifiers::default(),
            touch_phase: gpui::TouchPhase::Moved,
        });
        cx.simulate_keystrokes("enter");
        wait_for(&panel, cx, |panel| {
            panel.text().matches("^[[A^[[A").count() == 2
        });
    }

    #[gpui::test]
    fn text_being_composed_is_kept_at_the_cursor_until_it_is_finished(cx: &mut TestAppContext) {
        let (panel, cx) = panel(
            "/bin/sh",
            "echo ready; read word; echo \"<$word>\"; cat",
            cx,
        );
        wait_for(&panel, cx, |panel| panel.text().contains("ready"));
        let marked = |cx: &mut VisualTestContext| {
            panel.update_in(cx, |panel, window, cx| panel.marked_text_range(window, cx))
        };
        assert_eq!(marked(cx), None);

        // The input method shows what it has so far: the shell gets none of it.
        panel.update_in(cx, |panel, window, cx| {
            panel.replace_and_mark_text_in_range(None, "ni", None, window, cx);
            panel.replace_and_mark_text_in_range(None, "\u{306b}\u{307b}", None, window, cx);
        });
        assert_eq!(marked(cx), Some(0..2));
        // A question that comes now finds the user writing.
        let second = std::time::Duration::from_secs(1);
        assert!(cx.read(|cx| xm_editor::LastWritten::is_within(second, cx)));
        panel.update_in(cx, |panel, window, cx| {
            assert_eq!(panel.composing.as_deref(), Some("\u{306b}\u{307b}"));
            // The input method is told where: the cell of the cursor, under "ready".
            let area = Bounds::new(point(px(0.0), px(0.0)), size(px(1.0), px(1.0)));
            let at = panel.bounds_for_range(0..2, area, window, cx).unwrap();
            let line = point(px(0.0), panel.cell.height);
            assert_eq!(at, Bounds::new(panel.origin + line, panel.cell));
            assert!(!panel.text().contains('\u{306b}'));
        });

        // Once finished it goes to the shell, and nothing is being composed.
        panel.update_in(cx, |panel, window, cx| {
            panel.replace_text_in_range(None, "\u{65e5}\u{672c}", window, cx);
        });
        assert_eq!(marked(cx), None);
        cx.simulate_keystrokes("enter");
        wait_for(&panel, cx, |panel| {
            panel.text().contains("<\u{65e5}\u{672c}>")
        });

        // A composition given up leaves nothing behind.
        panel.update_in(cx, |panel, window, cx| {
            panel.replace_and_mark_text_in_range(None, "x", None, window, cx);
            panel.unmark_text(window, cx);
        });
        assert_eq!(marked(cx), None);
    }

    #[gpui::test]
    fn a_shell_that_cannot_start_is_told(cx: &mut TestAppContext) {
        let (panel, cx) = panel("/no/such/shell", "", cx);
        cx.run_until_parked();
        let problem = panel.read_with(cx, |panel, _| panel.session().problem.clone());
        assert!(problem.is_some_and(|problem| problem.starts_with("/no/such/shell could not")));
        assert!(cx.debug_bounds("terminal-message").is_some());
    }

    #[test]
    fn the_grid_is_what_fits_and_never_nothing() {
        let cell = size(px(8.0), px(20.0));
        let grid = grid_size(size(px(805.0), px(219.0)), cell);
        assert_eq!((grid.columns, grid.lines), (100, 10));
        assert_eq!((grid.cell_width, grid.cell_height), (8, 20));
        let grid = grid_size(size(px(0.0), px(-4.0)), cell);
        assert_eq!((grid.columns, grid.lines), (10, 2));
    }

    #[test]
    fn colours_come_from_the_theme_and_the_fixed_palette() {
        let colors = xm_theme::Theme::dark().colors;
        let hex = |color: u32| Hsla::from(rgb(color));
        assert_eq!(
            theme_color(Color::Foreground, &colors),
            colors.editor_foreground
        );
        assert_eq!(
            theme_color(Color::Indexed(1), &colors),
            colors.terminal_ansi[1]
        );
        assert_eq!(
            theme_color(Color::Indexed(15), &colors),
            colors.terminal_ansi[15]
        );
        assert_eq!(theme_color(Color::Indexed(16), &colors), hex(0x000000));
        assert_eq!(theme_color(Color::Indexed(196), &colors), hex(0xff0000));
        assert_eq!(theme_color(Color::Indexed(67), &colors), hex(0x5f87af));
        assert_eq!(theme_color(Color::Indexed(232), &colors), hex(0x080808));
        assert_eq!(theme_color(Color::Indexed(255), &colors), hex(0xeeeeee));
        assert_eq!(theme_color(Color::Rgb(1, 2, 3), &colors), hex(0x010203));
    }

    #[test]
    fn a_line_is_cut_where_its_look_changes_and_around_what_is_not_ascii() {
        let colors = xm_theme::Theme::dark().colors;
        let cell = |character, width| Cell {
            character,
            combining: Vec::new(),
            width,
            foreground: Color::Foreground,
            background: Color::Background,
            bold: false,
            dim: false,
            italic: false,
            underline: false,
            strikethrough: false,
            inverse: false,
            hidden: false,
            selected: false,
        };
        let mut cells = vec![
            cell('a', 1),
            cell('b', 1),
            cell('\u{4e2d}', 2),
            cell(' ', 0),
        ];
        cells.extend([cell('c', 1), cell('d', 1), cell('e', 1)]);
        cells[5].inverse = true;

        let cut = pieces(&cells, Some((6, true)), &"Menlo".into(), &colors);
        let texts: Vec<_> = cut
            .iter()
            .map(|piece| (piece.column, piece.columns, &*piece.text))
            .collect();
        assert_eq!(
            texts,
            [
                (0, 2, "ab"),
                (2, 2, "\u{4e2d}"),
                (4, 1, "c"),
                (5, 1, "d"),
                (6, 1, "e")
            ]
        );
        assert_eq!(cut[0].style.background, None);
        // Inverse swaps the colours; the cursor is a block with the text in the panel's colour.
        assert_eq!(cut[3].style.background, Some(colors.editor_foreground));
        assert_eq!(cut[3].style.foreground, colors.bottom_dock_background);
        assert_eq!(cut[4].style.background, Some(colors.editor_cursor));
    }
}
