//! The form of a connector, in a tab of its own (decision-148): a new one, or one that is there. The
//! list of them is in `agents_tab/connectors.rs`.
//!
//! Saving is at once: who gets it, what will be started and where is over the form all the time,
//! beside the button. What is known now of why it would not be given is said too. Nothing is started
//! or asked to try it, so nothing says that it works.
//!
//! How it is saved and gone through is in `kept_form.rs`. What another window made of it meanwhile is
//! taken there; which agents have it in any case, as from the switches on their pages.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::PathBuf;

use gpui::{
    App, AppContext, Context, Div, Entity, FocusHandle, Focusable, PathPromptOptions, Subscription,
    Task, WeakEntity, Window,
};
use xm_editor::{Editor, EditorEvent};
use xm_process::find_program;
use xm_project::{Connector, KeptConnectors, RealFolder, agent_in_file};

use crate::agent_chat::MOST_CONNECTORS;
use crate::agent_launch::read_program;
use crate::agent_messages::words;
use crate::agents::{Standing, shown_name};
use crate::agents_tab::connectors::ConnectorsChanged;
use crate::kept_form::{KeptForm, Sheet};
use crate::kept_secrets;
use crate::secrets::Secret;
use crate::{Agents, DeclaredAgent, Workspace};

mod draw;
mod form;
mod secrets;

use form::{Form, Kind, Part};

pub(crate) use draw::and;
pub(crate) use secrets::held;

/// A connector as it is kept, by its id.
type Kept = kept_secrets::Kept<KeptConnectors>;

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
    sheet: Sheet<KeptConnectors>,
    agents: Entity<Agents>,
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
    /// See [`Draft`]. The reason is said until the first save.
    to_fill: Vec<String>,
    why_draft: Option<String>,
    secrets: Vec<secrets::Row>,
    _looking: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for ConnectorTab {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.sheet.focus.clone()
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
            cx.observe_global::<ConnectorsChanged>(<Self as KeptForm>::read),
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
        let form = kept.as_ref().map_or_else(Form::new, |it| Form::of(&it.1));
        let mut this = Self {
            sheet: Sheet::new(workspace, kept, window, cx),
            agents,
            given: form.clone(),
            form,
            fields: fields.into(),
            offered: BTreeSet::new(),
            here: None,
            program: None,
            all: Vec::new(),
            to_fill: Vec::new(),
            why_draft: None,
            secrets: Vec::new(),
            _looking: Task::ready(()),
            _subscriptions: subscriptions,
        };
        this.show_secrets(cx);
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
        if self.sheet.kept.is_none() {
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

    /// One of this computer, by what it is in files.
    fn declared<'a>(&self, agent: &str, cx: &'a App) -> Option<&'a DeclaredAgent> {
        let mut listed = self.agents.read(cx).listed().into_iter().map(|it| it.1);
        listed.find(|it| agent_in_file(&it.key.owner, &it.key.id) == agent)
    }

    /// Why a chat of this agent would not be given it, as far as that is known.
    fn why_not(&self, agent: &str, cx: &App) -> Option<String> {
        let agents = self.agents.read(cx);
        let its = self.declared(agent, cx)?;
        let key = &its.key;
        if its.takes_connectors == Some(false) {
            return Some("It takes no connectors: its chats start without it.".into());
        }
        if self.form.kind != Kind::Program && agents.takes_addresses(key) == Some(false) {
            return Some(
                "It takes no connector with an address: its chats start without it.".into(),
            );
        }
        // The oldest come first.
        let id = self.sheet.kept.as_ref().map(|it| &it.0);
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

    /// Of the agents that are ticked, those that cannot sign in to a service, and those of which that
    /// is not known, once it is of any. Nothing if it has a secret, as a token, or for one that takes
    /// no address or no connector, which is said at its box.
    fn no_sign_in(&self, cx: &App) -> [Option<String>; 2] {
        if self.form.kind == Kind::Program || !self.secret_names(cx).is_empty() {
            return [None, None];
        }
        let agents = self.agents.read(cx);
        let listed: Vec<_> = agents.listed().into_iter().map(|it| it.1).collect();
        // As long as no plugin says it, that not every agent can is all there is to say.
        let is_said = listed.iter().any(|it| it.connector_sign_in.is_some());
        let its = listed.into_iter().filter(|it| {
            let id = agent_in_file(&it.key.owner, &it.key.id);
            self.form.agents.contains(&id)
                && it.takes_connectors != Some(false)
                && agents.takes_addresses(&it.key) != Some(false)
        });
        let its: Vec<_> = its.collect();
        let who = |says: Option<bool>| {
            let its = its.iter().filter(|it| it.connector_sign_in == says);
            let names: Vec<_> = its.map(|it| shown_name(&it.name)).collect();
            (!names.is_empty()).then(|| draw::and(&names))
        };
        let cannot = who(Some(false)).map(|who| {
            format!(
                "{who} cannot sign in. If the service wants that, get a token on its website and add \
                 it as a secret."
            )
        });
        let not_known = who(None).filter(|_| is_said);
        let not_known = not_known.map(|who| format!("Whether {who} can sign in is not known."));
        [cannot, not_known]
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
                        this.sheet.problem = Some(format!("That folder cannot be used: {why}."));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl KeptForm for ConnectorTab {
    type Files = KeptConnectors;
    type Typed = Form;
    const DRAWN: &'static str = "connector";

    fn sheet(&self) -> &Sheet<KeptConnectors> {
        &self.sheet
    }

    fn sheet_mut(&mut self) -> &mut Sheet<KeptConnectors> {
        &mut self.sheet
    }

    fn title(&self) -> String {
        match words(self.form.text(Part::Name), 40) {
            name if name.is_empty() => "New Connector".into(),
            name => format!("Connector: {name}"),
        }
    }

    fn typed(&self) -> Form {
        self.form.clone()
    }

    fn typed_of(one: &Connector) -> Form {
        Form::of(one)
    }

    fn set_given(&mut self, given: Form) {
        self.given = given;
    }

    fn show(&mut self, typed: Form, cx: &mut Context<Self>) {
        (self.form, self.given) = (typed.clone(), typed);
        self.show_form(cx);
    }

    fn show_secrets(&mut self, _: &mut Context<Self>) {
        self.list_secrets();
    }

    fn lock_secrets(&self, is_locked: bool, cx: &mut Context<Self>) {
        self.set_secrets_locked(is_locked, cx);
    }

    fn is_modified(&self, cx: &App) -> bool {
        self.form != self.given || self.are_secrets_changed(cx)
    }

    fn made(&mut self, cx: &App) -> Result<(Connector, Vec<(String, Secret)>), String> {
        self.why_draft = None;
        let typed = self.typed_secrets(cx)?;
        if let Some(it) = self.left_to_fill(cx) {
            return Err(format!("write what belongs in place of {it}"));
        }
        let connector = self.form.connector(self.secret_names(cx));
        let connector = connector.map_err(|why| {
            let taken = self.form.taken_for_secrets().into_iter();
            let mut boxes = taken.filter(|(it, is_none)| it.can_be_overruled && !is_none);
            match boxes.next() {
                Some(_) if why.contains("looks like a secret") => {
                    format!("{why}. If it is no secret, tick the box that says so")
                }
                _ => why,
            }
        })?;
        Ok((connector, typed))
    }

    fn learnt(&mut self, read: &[(String, Result<Connector, String>)]) {
        let all = read
            .iter()
            .filter_map(|(id, it)| Some((id.clone(), it.clone().ok()?)));
        self.all = all.collect();
    }

    /// Which agents have it `now`, if nothing else of it is another: what was typed stays, and
    /// what was ticked here.
    fn take(&mut self, now: &Connector) -> bool {
        let Some((_, was)) = &mut self.sheet.kept else {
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

    fn half_saved(&self) -> Option<String> {
        self.half_saved_in_words()
    }

    fn warning_over_it(&self) -> Option<(&'static str, String)> {
        Some(("connector-draft", self.why_draft.clone()?))
    }

    fn said(&self, cx: &App) -> Vec<String> {
        self.comes_to(cx)
    }

    fn sections(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<Div> {
        self.render_sections(window, cx)
    }
}

/// The agents that this machine has, as files have them and by name, but for those that take no
/// connectors: a new one is for them.
pub(crate) fn agents_here(agents: &Agents) -> Vec<(String, String)> {
    let listed = agents.listed().into_iter();
    let here = listed.filter(|it| matches!(it.0, Standing::Ready | Standing::Incomplete));
    let its = here.filter(|it| it.1.takes_connectors != Some(false));
    let its = its.map(|(_, it)| {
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
        let folder = self.project().filter(|_| self.machine().is_none());
        let folder = folder.map(|it| it.entry(it.root()).path().to_path_buf());
        let workspace = cx.weak_entity();
        let id = kept.as_ref().map(|it| it.0.clone());
        let make = |window: &mut Window, cx: &mut Context<_>| {
            ConnectorTab::new(workspace, kept, folder, window, cx)
        };
        self.open_kept_form(id.as_deref(), Self::connector_tabs, make, window, cx);
    }

    fn connector_tabs(&mut self) -> &mut Vec<WeakEntity<ConnectorTab>> {
        &mut self.connector_tabs
    }
}

#[cfg(all(test, unix))]
pub(crate) mod tests;
