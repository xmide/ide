//! The form of a connector, in a tab of its own (decision-148). The list of them is in
//! `agents_tab/connectors.rs`.
//!
//! Saving is at once: who gets it, what will be started and where is over the form all the time,
//! beside the button. Nothing is started or asked to try it, so nothing says that it works.

use futures::channel::oneshot;
use gpui::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, ScrollHandle, Subscription, Task,
    WeakEntity, Window,
};
use xm_editor::{Editor, EditorEvent};
use xm_project::{Connector, KeptConnectors, agent_in_file};

use crate::agent_messages::words;
use crate::agents::Standing;
use crate::agents_tab::connectors::ConnectorsChanged;
use crate::{Agents, CustomEditorData, CustomEditorView, EditorRequest, SessionStore, Workspace};

mod draw;
mod form;

use form::{Form, Part};

/// A connector as it is kept, by its id.
type Kept = (String, Connector);

pub(crate) struct ConnectorTab {
    workspace: WeakEntity<Workspace>,
    agents: Entity<Agents>,
    kept: Kept,
    /// What the form had when it was opened or saved.
    given: Form,
    form: Form,
    fields: Vec<(Part, Entity<Editor>)>,
    problem: Option<String>,
    is_busy: bool,
    /// Those who asked to save.
    waiting: Vec<oneshot::Sender<bool>>,
    data: Entity<CustomEditorData>,
    focus: FocusHandle,
    scroll: ScrollHandle,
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let agents = Agents::global(cx);
        let mut subscriptions = vec![cx.observe(&agents, |_, _, cx| cx.notify())];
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
                    // Each field has its own.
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
            cx.defer_in(window, |this, window, cx| {
                this.fields[0].1.focus_handle(cx).focus(window);
            });
        }));
        let form = Form::of(&kept.1);
        let mut this = Self {
            workspace,
            agents,
            kept,
            given: form.clone(),
            form,
            fields: fields.into(),
            problem: None,
            is_busy: false,
            waiting: Vec::new(),
            data,
            focus,
            scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        };
        this.show_form(cx);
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
                (self.kept, self.given) = (kept, form);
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
        let workspace = cx.weak_entity();
        let tab = cx.new(|cx| ConnectorTab::new(workspace, kept, window, cx));
        self.connector_tabs.push(tab.downgrade());
        let (title, data) = (tab.read(cx).title(), tab.read(cx).data.clone());
        let built = CustomEditorView::new(tab, cx).with_data(data);
        self.open_view_tab(title, built, window, cx);
    }
}

#[cfg(all(test, unix))]
mod tests;
