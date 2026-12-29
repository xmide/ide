//! The form of a connector, in a tab of its own (decision-148). The list of them is in
//! `agents_tab/connectors.rs`.
//!
//! Saving is at once: who gets it, what will be started and where is over the form all the time,
//! beside the button. Nothing is started or asked to try it, so nothing says that it works.
//!
//! What another window made of it meanwhile is taken, unless something was typed here: then the
//! user says when to load it.

use std::path::PathBuf;

use futures::channel::oneshot;
use gpui::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, PathPromptOptions, ScrollHandle,
    Subscription, Task, WeakEntity, Window,
};
use xm_editor::{Editor, EditorEvent};
use xm_project::{Connector, KeptConnectors, RealFolder, agent_in_file};

use crate::agent_messages::words;
use crate::agents::Standing;
use crate::agents_tab::connectors::ConnectorsChanged;
use crate::{Agents, CustomEditorData, CustomEditorView, EditorRequest, SessionStore, Workspace};

mod draw;
mod form;

use form::{Form, Part};

/// What became of the file since the form was opened, while something was typed.
#[derive(Debug, PartialEq)]
enum News {
    Changed(Box<Connector>),
    Wrong(String),
}

/// A connector as it is kept, by its id.
type Kept = (String, Connector);

pub(crate) struct ConnectorTab {
    workspace: WeakEntity<Workspace>,
    agents: Entity<Agents>,
    kept: Kept,
    /// What the form had when it was opened, saved or loaded.
    given: Form,
    form: Form,
    fields: Vec<(Part, Entity<Editor>)>,
    /// The folder of the window, as chats have it.
    here: Option<PathBuf>,
    news: Option<News>,
    problem: Option<String>,
    is_busy: bool,
    /// Those who asked to save.
    waiting: Vec<oneshot::Sender<bool>>,
    data: Entity<CustomEditorData>,
    focus: FocusHandle,
    draws: draw::Draws,
    scroll: ScrollHandle,
    _reading: Task<()>,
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
        kept: Kept,
        folder: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let agents = Agents::global(cx);
        let mut subscriptions = vec![
            cx.observe(&agents, |_, _, cx| cx.notify()),
            cx.observe_global::<ConnectorsChanged>(Self::read),
        ];
        let fields = Part::ALL.map(|part| {
            let editor = cx.new(|cx| {
                let mut editor = Editor::single_line(window, cx);
                editor.set_placeholder(draw::placeholder(part));
                editor
            });
            subscriptions.push(cx.subscribe(&editor, move |this, editor, event, cx| {
                if matches!(event, EditorEvent::Edited) {
                    let text = editor.read(cx).document().read(cx).buffer().text();
                    this.form.texts.insert(part, text);
                    this.changed(cx);
                    this.name_tab(cx);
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
            let is_modified = this.is_modified();
            data.update(cx, |data, cx| data.set_modified(is_modified, cx));
        }));
        let focus = cx.focus_handle();
        subscriptions.push(cx.on_focus(&focus, window, |_, window, cx| {
            // Not while the window is drawn: it would not be drawn again for it.
            cx.defer_in(window, Self::focus_last);
        }));
        let form = Form::of(&kept.1);
        let mut this = Self {
            workspace,
            agents,
            kept,
            given: form.clone(),
            form,
            fields: fields.into(),
            here: None,
            news: None,
            problem: None,
            is_busy: false,
            waiting: Vec::new(),
            data,
            focus,
            draws: draw::Draws::default(),
            scroll: ScrollHandle::new(),
            _reading: Task::ready(()),
            _subscriptions: subscriptions,
        };
        this.show_form(cx);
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

    /// The fields have what the form has.
    fn show_form(&mut self, cx: &mut Context<Self>) {
        for (part, editor) in &self.fields {
            let document = editor.read(cx).document().clone();
            let text = self.form.texts[part].clone();
            document.update(cx, |document, cx| document.reload(&text, cx));
        }
        self.changed(cx);
    }

    fn is_modified(&self) -> bool {
        self.form != self.given
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.problem = None;
        let is_modified = self.is_modified();
        self.data
            .update(cx, |data, cx| data.set_modified(is_modified, cx));
        cx.notify();
    }

    /// The agents of this machine, and whether each is one: those that are gone are in the file and
    /// not here.
    fn agents(&self, cx: &App) -> Vec<(String, String)> {
        let listed = self.agents.read(cx).listed().into_iter();
        let all = listed.filter_map(|(standing, it)| {
            let id = agent_in_file(&it.key.owner, &it.key.id);
            let is_here = matches!(standing, Standing::Ready | Standing::Incomplete);
            (is_here || self.form.agents.contains(&id)).then(|| (id, it.name.to_string()))
        });
        all.collect()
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
        if self.is_busy {
            return;
        }
        let its = read.into_iter().find(|it| it.0 == self.kept.0);
        self.news = match its.map(|it| it.1) {
            None => Some(News::Wrong(
                "It was removed, so nothing can be saved".into(),
            )),
            Some(Err(why)) => Some(News::Wrong(why)),
            Some(Ok(now)) if self.kept.1 == now => None,
            Some(Ok(now)) if self.is_modified() => Some(News::Changed(Box::new(now))),
            Some(Ok(now)) => return self.load(now, cx),
        };
    }

    /// The form has `now`, and what was typed is lost.
    fn load(&mut self, now: Connector, cx: &mut Context<Self>) {
        (self.form, self.news) = (Form::of(&now), None);
        self.given = self.form.clone();
        self.kept.1 = now;
        self.show_form(cx);
        self.name_tab(cx);
    }

    fn title(&self) -> String {
        format!("Connector: {}", words(self.form.text(Part::Name), 40))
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

    fn saved(&mut self, done: Result<Kept, String>, form: Form, cx: &mut Context<Self>) {
        self.is_busy = false;
        self.problem = match done {
            Ok(kept) => {
                // Not what the form has now: something may have been typed meanwhile.
                (self.kept, self.given, self.news) = (kept, form, None);
                None
            }
            Err(why) => Some(format!("Not saved: {}.", why.trim_end_matches('.'))),
        };
        self.answer(self.problem.is_none() && !self.is_modified());
        let is_modified = self.is_modified();
        self.data
            .update(cx, |data, cx| data.set_modified(is_modified, cx));
        cx.notify();
    }

    fn write(&mut self, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        if self.news.is_some() {
            // It is said over the form.
            return self.answer(false);
        }
        let form = self.form.clone();
        let (id, was) = self.kept.clone();
        let sessions = cx.try_global::<SessionStore>().map(|it| it.0.clone());
        let connector = form.connector(&self.kept.1);
        let (connector, sessions) = match (connector, sessions) {
            (Ok(connector), Some(sessions)) => (connector, sessions),
            (Err(why), _) => return self.saved(Err(why), form, cx),
            (_, None) => return self.saved(Err("nothing is kept now".into()), form, cx),
        };
        self.is_busy = true;
        cx.notify();
        let written = cx.background_spawn(async move {
            let kept = KeptConnectors::new(&sessions);
            kept.write(&id, &was, &connector)?;
            Ok((id, connector))
        });
        cx.spawn(async move |this, cx| {
            let written = written.await;
            let _ = this.update(cx, |this, cx| this.saved(written, form, cx));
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

impl Workspace {
    /// Opens the form of a connector, or goes to it if it is open.
    pub(crate) fn open_connector(
        &mut self,
        kept: Kept,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.connector_tabs.retain(|it| it.upgrade().is_some());
        let mut open = self.connector_tabs.iter().filter_map(WeakEntity::upgrade);
        if let Some(tab) = open.find(|it| it.read(cx).kept.0 == kept.0)
            && self.pane_of(tab.entity_id(), cx).is_some()
        {
            return self.show_tab(tab.entity_id(), window, cx);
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
mod tests;
