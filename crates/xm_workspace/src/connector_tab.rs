//! The form of a connector, in a tab of its own (decision-148): a new one, or one that is there. The
//! list of them is in `agents_tab/connectors.rs`.
//!
//! Saving is at once: who gets it, what will be started and where is over the form all the time,
//! beside the button. What is known now of why it would not be given is said too. Nothing is started
//! or asked to try it, so nothing says that it works.
//!
//! What another window made of it meanwhile is taken, unless something was typed here: then the
//! user says when to load it. Which agents have it is taken in any case, as from the switches on their
//! pages.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::PathBuf;

use futures::channel::oneshot;
use gpui::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, PathPromptOptions, ScrollHandle,
    Subscription, Task, WeakEntity, Window,
};
use xm_editor::{Editor, EditorEvent};
use xm_process::find_program;
use xm_project::{Connector, KeptConnectors, RealFolder, agent_in_file};

use crate::agent_chat::MOST_CONNECTORS;
use crate::agent_launch::read_program;
use crate::agent_messages::words;
use crate::agents::{Standing, shown_name};
use crate::agents_tab::connectors::ConnectorsChanged;
use crate::kept_secrets::MOMENT;
use crate::secrets::Secret;
use crate::{Agents, CustomEditorData, CustomEditorView, EditorRequest, SessionStore, Workspace};

mod draw;
mod form;
mod secrets;

use form::{Form, Kind, Part};

pub(crate) use draw::and;
pub(crate) use secrets::keep;

/// What became of the file since the form was opened, while something was typed.
#[derive(Debug, PartialEq)]
enum News {
    Changed(Box<Connector>),
    Wrong(String),
}

/// A connector as it is kept, by its id.
type Kept = (String, Connector);

/// What a new one is to start with, for the user to go on in the form.
pub(crate) struct Draft {
    pub connector: Connector,
    /// Its secrets, with those that are for the user to type.
    pub secrets: Vec<(String, Option<Secret>)>,
    /// What the user has to write something for, as `${NAME}`.
    pub to_fill: Vec<String>,
    /// Why it cannot be kept as it is.
    pub why: Option<String>,
}

pub(crate) struct ConnectorTab {
    workspace: WeakEntity<Workspace>,
    agents: Entity<Agents>,
    /// `None` until it is saved once.
    kept: Option<Kept>,
    /// What the form had when it was opened, saved or loaded.
    given: Form,
    form: Form,
    fields: Vec<(Part, Entity<Editor>)>,
    /// The agents that a new one was ticked for. Of those that come later it is for the user to say.
    offered: BTreeSet<String>,
    /// The folder of the window, as chats have it.
    here: Option<PathBuf>,
    /// Whether its program was found, when it was looked for last.
    program: Option<bool>,
    /// All that are kept, to count those that an agent has.
    all: Vec<Kept>,
    news: Option<News>,
    problem: Option<String>,
    /// See [`Draft`]. The reason is said until the first save.
    to_fill: Vec<String>,
    why_draft: Option<String>,
    secrets: Vec<secrets::Row>,
    is_busy: bool,
    /// It takes so long that the system can be asking the user something.
    is_asking: bool,
    /// Those who asked to save.
    waiting: Vec<oneshot::Sender<bool>>,
    data: Entity<CustomEditorData>,
    focus: FocusHandle,
    draws: draw::Draws,
    scroll: ScrollHandle,
    _reading: Task<()>,
    _looking: Task<()>,
    _moment: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for ConnectorTab {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ConnectorTab {
    fn new(
        workspace: WeakEntity<Workspace>,
        kept: Option<Kept>,
        folder: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let agents = Agents::global(cx);
        let mut subscriptions = vec![
            cx.observe(&agents, |this, _, cx| this.offer(cx)),
            cx.observe_global::<ConnectorsChanged>(Self::read),
        ];
        let fields = Part::ALL.map(|part| {
            let editor = cx.new(|cx| {
                let mut editor = match part {
                    Part::Args | Part::Env => Editor::text_box(window, cx),
                    _ => Editor::single_line(window, cx),
                };
                editor.set_placeholder(draw::placeholder(part));
                editor
            });
            subscriptions.push(cx.subscribe(&editor, move |this, editor, event, cx| {
                if matches!(event, EditorEvent::Edited) {
                    let text = editor.read(cx).document().read(cx).buffer().text();
                    this.form.texts.insert(part, text);
                    this.changed(cx);
                    this.name_tab(cx);
                    this.look_for_program(cx);
                }
            }));
            (part, editor)
        });
        let tab = cx.weak_entity();
        let data = cx.new(|_| {
            CustomEditorData::new(move |request, cx| {
                let saving = |this: &mut Self, cx: &mut Context<Self>| match request {
                    EditorRequest::Save => this.save(cx),
                    // Each field has its own, and the file is read again by itself.
                    EditorRequest::Undo | EditorRequest::Redo | EditorRequest::Reload => {
                        Task::ready(Ok(()))
                    }
                };
                let gone = |_| Task::ready(Err(String::new()));
                tab.update(cx, saving).unwrap_or_else(gone)
            })
        });
        // The workspace takes all for saved once a save is done. What was typed meanwhile is not.
        subscriptions.push(cx.observe(&data, |this, data, cx| {
            let is_modified = this.is_modified(cx);
            data.update(cx, |data, cx| data.set_modified(is_modified, cx));
        }));
        let focus = cx.focus_handle();
        subscriptions.push(cx.on_focus(&focus, window, |_, window, cx| {
            // Not while the window is drawn: it would not be drawn again for it.
            cx.defer_in(window, Self::focus_last);
        }));
        // Another xmide may have changed it, or the user by hand.
        subscriptions.push(cx.on_focus_in(&focus, window, |this, _, cx| this.read(cx)));
        let form = kept.as_ref().map_or_else(Form::new, |it| Form::of(&it.1));
        let mut this = Self {
            workspace,
            agents,
            kept,
            given: form.clone(),
            form,
            fields: fields.into(),
            offered: BTreeSet::new(),
            here: None,
            program: None,
            all: Vec::new(),
            news: None,
            problem: None,
            to_fill: Vec::new(),
            why_draft: None,
            secrets: Vec::new(),
            is_busy: false,
            is_asking: false,
            waiting: Vec::new(),
            data,
            focus,
            draws: draw::Draws::default(),
            scroll: ScrollHandle::new(),
            _reading: Task::ready(()),
            _looking: Task::ready(()),
            _moment: Task::ready(()),
            _subscriptions: subscriptions,
        };
        this.show_secrets();
        this.show_form(cx);
        this.offer(cx);
        this.read(cx);
        if let Some(folder) = folder {
            let real = cx.background_spawn(async move { RealFolder::of(&folder) });
            cx.spawn(async move |this, cx| {
                let real = real.await.ok().map(|it| it.path().to_path_buf());
                let _ = this.update(cx, |this, cx| {
                    this.here = real;
                    cx.notify();
                });
            })
            .detach();
        }
        this
    }

    /// What was typed is lost, but for the agents.
    fn start_with(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        let agents = std::mem::take(&mut self.form.agents);
        self.form = Form {
            agents,
            ..Form::of(&draft.connector)
        };
        self.secrets.clear();
        for (name, value) in &draft.secrets {
            self.push_secret(name, value.as_ref(), window, cx);
        }
        self.to_fill = draft.to_fill;
        self.show_form(cx);
        self.name_tab(cx);
        self.why_draft = draft.why;
    }

    /// The first `${NAME}` that the user wrote nothing for. Not in an argument of a program that is
    /// given that variable: some fill it in by themselves.
    fn left_to_fill(&self, cx: &App) -> Option<&String> {
        let mut own: Vec<_> = self.form.variables().into_keys().collect();
        own.extend(self.secret_names(cx));
        self.to_fill.iter().find(|it| {
            let is_own = own.iter().any(|own| ***it == format!("${{{own}}}"));
            let mut texts = self.form.texts.iter();
            texts.any(|(part, text)| text.contains(&***it) && !(is_own && *part == Part::Args))
        })
    }

    /// The fields have what the form has.
    fn show_form(&mut self, cx: &mut Context<Self>) {
        for (part, editor) in &self.fields {
            let document = editor.read(cx).document().clone();
            let text = self.form.texts[part].clone();
            document.update(cx, |document, cx| document.reload(&text, cx));
        }
        self.changed(cx);
        self.look_for_program(cx);
    }

    fn is_modified(&self, cx: &App) -> bool {
        self.form != self.given || self.are_secrets_changed(cx)
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.problem = None;
        let is_modified = self.is_modified(cx);
        self.data
            .update(cx, |data, cx| data.set_modified(is_modified, cx));
        cx.notify();
    }

    /// The agents of this machine, and whether each is one: those that are gone are in the file and
    /// not here. One that was ticked stays in view, so that it can be ticked again.
    fn agents(&self, cx: &App) -> Vec<(String, String)> {
        let listed = self.agents.read(cx).listed().into_iter();
        let all = listed.filter_map(|(standing, it)| {
            let id = agent_in_file(&it.key.owner, &it.key.id);
            let is_here = matches!(standing, Standing::Ready | Standing::Incomplete);
            let is_its = self.form.agents.contains(&id) || self.given.agents.contains(&id);
            (is_here || is_its).then(|| (id, shown_name(&it.name)))
        });
        all.collect()
    }

    /// Ticks a new connector for the agents that are found. It is not a change of the user.
    fn offer(&mut self, cx: &mut Context<Self>) {
        if self.kept.is_none() {
            for (id, _) in agents_here(self.agents.read(cx)) {
                if self.offered.insert(id.clone()) {
                    self.given.agents.insert(id.clone());
                    self.form.agents.insert(id);
                }
            }
        }
        // Where programs are is known only once they were looked for.
        self.look_for_program(cx);
        cx.notify();
    }

    fn look_for_program(&mut self, cx: &mut Context<Self>) {
        let command = read_program(self.form.text(Part::Command), true);
        // As the chats look for it: a `PATH` among the variables is the one that counts.
        let path = self.form.variables().get("PATH").map(OsString::from);
        let path = path.or_else(|| Some(self.agents.read(cx).path()?.folders.clone()));
        // What was found before stays until then, or a warning would go and come with each letter.
        let (Ok(Some(command)), Some(path)) = (command, path) else {
            self.program = None;
            self._looking = Task::ready(());
            return;
        };
        let found = cx.background_spawn(async move { find_program(&command, &path).is_some() });
        self._looking = cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                this.program = Some(found);
                cx.notify();
            });
        });
    }

    /// Why a chat of this agent would not be given it, as far as that is known.
    fn why_not(&self, agent: &str, cx: &App) -> Option<String> {
        let agents = self.agents.read(cx);
        let mut listed = agents.listed().into_iter().map(|it| &it.1.key);
        let key = listed.find(|it| agent_in_file(&it.owner, &it.id) == agent)?;
        if self.form.kind != Kind::Program && agents.takes_addresses(key) == Some(false) {
            return Some(
                "It takes no connector with an address: its chats start without it.".into(),
            );
        }
        // The oldest come first.
        let id = self.kept.as_ref().map(|it| &it.0);
        let before = self.all.iter().take_while(|it| Some(&it.0) != id);
        let counts = |it: &&Kept| {
            let (one, other) = (&it.1.folder, &self.form.folder);
            it.1.agents.contains(agent) && (one.is_none() || other.is_none() || one == other)
        };
        let before = before.filter(counts).count();
        (before >= MOST_CONNECTORS).then(|| {
            format!(
                "It has {before} before this one, and a chat is given {MOST_CONNECTORS} at most."
            )
        })
    }

    /// Reads what is kept: another window may have changed it.
    fn read(&mut self, cx: &mut Context<Self>) {
        let Some(sessions) = cx.try_global::<SessionStore>() else {
            return;
        };
        let kept = KeptConnectors::new(&sessions.0);
        let read = cx.background_spawn(async move { kept.all() });
        self._reading = cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| this.learn(read, cx));
        });
    }

    fn learn(&mut self, read: Vec<(String, Result<Connector, String>)>, cx: &mut Context<Self>) {
        cx.notify();
        let all = read
            .iter()
            .filter_map(|(id, it)| Some((id.clone(), it.clone().ok()?)));
        self.all = all.collect();
        let Some((id, was)) = &self.kept.clone().filter(|_| !self.is_busy) else {
            return;
        };
        let its = read.into_iter().find(|it| it.0 == *id);
        self.news = match its.map(|it| it.1) {
            None => Some(News::Wrong(
                "It was removed, so nothing can be saved".into(),
            )),
            Some(Err(why)) => Some(News::Wrong(why)),
            Some(Ok(now)) if *was == now => None,
            Some(Ok(now)) if self.is_modified(cx) => match self.take_agents(&now) {
                true => None,
                false => Some(News::Changed(Box::new(now))),
            },
            Some(Ok(now)) => return self.load(now, cx),
        };
    }

    /// Takes over which agents have it `now`, if nothing else of it is another: what was typed stays,
    /// and what was ticked here. Whether that is all there was.
    fn take_agents(&mut self, now: &Connector) -> bool {
        let Some((_, was)) = &mut self.kept else {
            return false;
        };
        let agents = was.agents.clone();
        if *was
            != (Connector {
                agents,
                ..now.clone()
            })
        {
            return false;
        }
        was.agents.clone_from(&now.agents);
        let ticked = &self.form.agents - &self.given.agents;
        let left = &self.given.agents - &self.form.agents;
        self.form.agents = &(&now.agents | &ticked) - &left;
        self.given.agents.clone_from(&now.agents);
        true
    }

    /// The form has `now`, and what was typed is lost.
    fn load(&mut self, now: Connector, cx: &mut Context<Self>) {
        let Some(kept) = &mut self.kept else { return };
        (self.form, self.news) = (Form::of(&now), None);
        self.given = self.form.clone();
        kept.1 = now;
        self.show_secrets();
        self.show_form(cx);
        self.name_tab(cx);
    }

    pub(crate) fn title(&self) -> String {
        match words(self.form.text(Part::Name), 40) {
            name if name.is_empty() => "New Connector".into(),
            name => format!("Connector: {name}"),
        }
    }

    fn name_tab(&self, cx: &mut Context<Self>) {
        let (title, view) = (self.title(), cx.entity_id());
        let workspace = self.workspace.clone();
        // Later: the workspace may be the one that asks.
        cx.defer(move |cx| {
            let _ = workspace.update(cx, |it, cx| it.set_tab_title(view, title, cx));
        });
    }

    /// Save, and Save when the tab is closed. The page says why it is not done, so the answer does
    /// not.
    fn save(&mut self, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        let (done, is_done) = oneshot::channel();
        self.waiting.push(done);
        self.write(cx);
        cx.background_spawn(async move {
            match is_done.await {
                Ok(true) => Ok(()),
                _ => Err(String::new()),
            }
        })
    }

    fn answer(&mut self, is_done: bool) {
        for waiting in self.waiting.drain(..) {
            let _ = waiting.send(is_done);
        }
    }

    /// It is kept with what `form` had, or why it is not, with what the file has now if that is
    /// another.
    fn saved(
        &mut self,
        done: Result<Kept, (String, Option<Box<Kept>>)>,
        form: Form,
        cx: &mut Context<Self>,
    ) {
        (self.is_busy, self.is_asking) = (false, false);
        self.lock_secrets(false, cx);
        self.problem = match done {
            Ok(kept) => {
                // Not what the form has now: something may have been typed meanwhile.
                (self.kept, self.given, self.news) = (Some(kept), form, None);
                self.show_secrets();
                None
            }
            Err((why, now)) => {
                if let Some(now) = now {
                    (self.given, self.kept) = (Form::of(&now.1), Some(*now));
                }
                Some(format!("Not saved: {}.", why.trim_end_matches('.')))
            }
        };
        self.answer(self.problem.is_none() && !self.is_modified(cx));
        let is_modified = self.is_modified(cx);
        self.data
            .update(cx, |data, cx| data.set_modified(is_modified, cx));
        cx.notify();
    }

    fn write(&mut self, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        self.why_draft = None;
        if self.news.is_some() {
            // It is said over the form.
            return self.answer(false);
        }
        let form = self.form.clone();
        let was = self.kept.clone();
        let sessions = cx.try_global::<SessionStore>().map(|it| it.0.clone());
        let made = self.typed_secrets(cx).and_then(|typed| {
            if let Some(it) = self.left_to_fill(cx) {
                return Err(format!("write what belongs in place of {it}"));
            }
            let names = self.secret_names(cx);
            let connector = form.connector(names).map_err(|why| {
                let taken = form.taken_for_secrets().into_iter();
                let mut boxes = taken.filter(|(it, is_none)| it.can_be_overruled && !is_none);
                match boxes.next() {
                    Some(_) if why.contains("looks like a secret") => {
                        format!("{why}. If it is no secret, tick the box that says so")
                    }
                    _ => why,
                }
            })?;
            let sessions = sessions.ok_or("nothing is kept now")?;
            Ok((KeptConnectors::new(&sessions), connector, typed))
        });
        let (files, connector, typed) = match made {
            Ok(made) => made,
            Err(why) => return self.saved(Err((why, None)), form, cx),
        };
        self.is_busy = true;
        self.lock_secrets(true, cx);
        let is_long = cx.background_executor().timer(MOMENT);
        self._moment = cx.spawn(async move |this, cx| {
            is_long.await;
            let _ = this.update(cx, |this, cx| {
                this.is_asking = this.is_busy;
                cx.notify();
            });
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let done = secrets::keep(files, was, connector, typed, cx).await;
            let _ = this.update(cx, |this, cx| this.saved(done, form, cx));
            let _ = cx.update(|cx| cx.set_global(ConnectorsChanged));
        })
        .detach();
    }

    fn choose_folder(&mut self, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = answer.await else {
                return;
            };
            let Some(folder) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| this.take_folder(folder, cx));
        })
        .detach();
    }

    /// Only chats in `folder` are given it, without a link on the way there: chats have it so.
    fn take_folder(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        let real = cx.background_spawn(async move { RealFolder::of(&folder) });
        cx.spawn(async move |this, cx| {
            let real = real.await;
            let _ = this.update(cx, |this, cx| {
                match real {
                    Ok(real) => {
                        this.form.folder = Some(real.path().to_path_buf());
                        this.changed(cx);
                    }
                    Err(why) => {
                        this.problem = Some(format!("That folder cannot be used: {why}."));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// The agents that this machine has, as files have them and by name: a new connector is for them.
pub(crate) fn agents_here(agents: &Agents) -> Vec<(String, String)> {
    let listed = agents.listed().into_iter();
    let here = listed.filter(|it| matches!(it.0, Standing::Ready | Standing::Incomplete));
    let its = here.map(|(_, it)| {
        let id = agent_in_file(&it.key.owner, &it.key.id);
        (id, shown_name(&it.name))
    });
    its.collect()
}

/// Whether the form can have all of `connector`. One that it cannot have is changed in its file.
pub(crate) fn has_form(connector: &Connector) -> bool {
    Form::can_have(connector)
}

/// Whether nothing of `connector` is lost in the form, which has a line for each argument.
pub(crate) fn fits_form(connector: &Connector) -> bool {
    Form::fits(connector)
}

impl Workspace {
    /// Opens the form of a new connector that has what is in `draft`.
    pub(crate) fn open_draft(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        self.open_connector(None, window, cx);
        if let Some(tab) = self.connector_tabs.last().and_then(WeakEntity::upgrade) {
            tab.update(cx, |it, cx| it.start_with(draft, window, cx));
        }
    }

    /// Opens the form of a connector, or goes to it if it is open; of a new one without `kept`.
    pub(crate) fn open_connector(
        &mut self,
        kept: Option<Kept>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.connector_tabs.retain(|it| it.upgrade().is_some());
        if let Some((id, _)) = &kept {
            let mut open = self.connector_tabs.iter().filter_map(WeakEntity::upgrade);
            let is_its = |it: &Entity<ConnectorTab>| {
                let kept = it.read(cx).kept.as_ref();
                kept.is_some_and(|it| it.0 == *id)
            };
            if let Some(tab) = open.find(is_its)
                && self.pane_of(tab.entity_id(), cx).is_some()
            {
                return self.show_tab(tab.entity_id(), window, cx);
            }
        }
        let folder = self.project().filter(|_| self.machine().is_none());
        let folder = folder.map(|it| it.entry(it.root()).path().to_path_buf());
        let workspace = cx.weak_entity();
        let tab = cx.new(|cx| ConnectorTab::new(workspace, kept, folder, window, cx));
        self.connector_tabs.push(tab.downgrade());
        let (title, data) = (tab.read(cx).title(), tab.read(cx).data.clone());
        let built = CustomEditorView::new(tab, cx).with_data(data);
        self.open_view_tab(title, built, window, cx);
    }
}

#[cfg(all(test, unix))]
pub(crate) mod tests;
