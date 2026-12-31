//! The form of a role of a coding agent, in a tab of its own (decision-128): one that is there,
//! which is changed, renamed, duplicated or removed, or a new one.
//!
//! Typing writes nothing. Saving first shows the file, or what changes in it, and that is written
//! once the user says so there: also when it is saved because its tab is closed. A file that was
//! changed outside meanwhile is not written before the user says which of the two stays.
//!
//! What has no field in the form stays in the file as it is, and is shown as it is written. Whoever
//! wrote the project wrote its roles, so what cannot be seen in one is said.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use gpui::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, ScrollHandle, Subscription, Task,
    WeakEntity, Window,
};
use xm_agents::{FolderState, RoleFile, RoleList, RolePlan, RoleRules, RoleStart, RoleWriteError};
use xm_editor::{DecorationOwner, Document, Editor, EditorEvent, RangeDecoration, RangeStyle};
use xm_text::{Buffer, Selection};
use xm_theme::Color;

use crate::agent_messages::words;
use crate::agents_tab::roles::folder_name;
use crate::compared_text::{ComparedText, LineKind};
use crate::shown_folder::seen;
use crate::{
    AgentKey, AgentRoles, Agents, CustomEditorData, CustomEditorView, EditorRequest, NoRoles,
    Workspace,
};

mod copy;
mod draw;
mod empty;
mod shared;
mod template;
mod values;
mod whole;

pub(crate) use draw::{NO_TOOLS, Other};
pub(crate) use empty::said as empty_tools_said;
pub(crate) use values::shown as shown_value;
use values::{Given, Part};

/// A button that takes something from the user does nothing so long after it came: the click was for
/// what was there before.
const NOT_YET: Duration = Duration::from_millis(500);

/// How the code of a character that is not seen is drawn, so that it is not taken for typed text.
const CODE: RangeStyle = RangeStyle {
    foreground: Some(Color::Warning),
    background: Some(Color::Rgba(0xd2992240)),
    underline: None,
    struck: false,
    line_background: None,
};

/// What a button of the form does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Press {
    /// Shows what will be written.
    LookOver,
    OpenFile,
    Duplicate,
    /// Shows the agents it can be copied to.
    CopyTo,
    /// Opens the copy for the chosen one.
    CopyOver,
    Remove,
    /// Writes what is shown.
    Write,
    /// Back to the form.
    Back,
    /// What the file has now takes the place of what was typed.
    LoadAgain,
    /// What was typed is for the file as it is now.
    KeepMine,
}

/// What happened to the file outside the form while something was typed in it.
#[derive(Debug, PartialEq)]
enum News {
    /// It has something else now.
    Changed(Box<RoleStart>),
    /// It cannot be read, or is not looked for where it is: what is so.
    Wrong(String),
    /// Its folder was looked at whole, and does not have it.
    Gone,
}

/// What will be written, while it is shown.
struct Review {
    plan: RolePlan,
    /// What the form had when that was made. It may have something else by now.
    texts: HashMap<Part, String>,
    has_tools: bool,
    /// What is done, and what is to be known of it.
    said: String,
    warnings: Vec<String>,
}

pub(crate) struct RoleTab {
    workspace: WeakEntity<Workspace>,
    key: AgentKey,
    agent: String,
    roles: Entity<AgentRoles>,
    rules: RoleRules,
    start: RoleStart,
    given: Given,
    fields: Vec<(Part, Entity<Editor>)>,
    has_tools: bool,
    /// Which template a new role was started from: 0 is none, and the first is 1.
    template: usize,
    /// The words a template gave each part last. A part that has others is the user's.
    from_templates: HashMap<Part, &'static str>,
    /// The file, once there is one.
    path: Option<PathBuf>,
    /// The text that was written last from here.
    written: Option<String>,
    news: Option<News>,
    /// Why nothing can be written, whatever is typed.
    barred: Option<String>,
    /// Why what was asked for was not done.
    problem: Option<String>,
    review: Option<Review>,
    /// Shows what will be written.
    shown: Entity<Editor>,
    /// The disk, or what will be written, is waited for.
    is_busy: bool,
    /// What was found when the last file was written, which can be from before it.
    before: Option<Arc<RoleList>>,
    /// Those who asked to save, told once the user wrote it or went back.
    waiting: Vec<oneshot::Sender<bool>>,
    data: Entity<CustomEditorData>,
    whole: whole::Whole,
    /// While the user chooses which agent it is copied to.
    picking: Option<copy::Picking>,
    /// If it is a new one that was copied from another agent.
    copied: Option<copy::Copied>,
    focus: FocusHandle,
    /// Of the buttons and of the parts with choices.
    presses: HashMap<Press, FocusHandle>,
    choices: HashMap<Part, FocusHandle>,
    /// The buttons that were drawn last, and since when it is those.
    drawn: (Vec<Press>, Instant),
    /// The field that had the keyboard last.
    last: Option<FocusHandle>,
    /// That one, or what is shown, gets the keyboard when it is drawn.
    to_focus: bool,
    scroll: ScrollHandle,
    _doing: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for RoleTab {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl RoleTab {
    fn new(
        workspace: WeakEntity<Workspace>,
        (key, agent, rules): (AgentKey, String, RoleRules),
        roles: Entity<AgentRoles>,
        start: RoleStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subscriptions = vec![cx.observe(&roles, |this, _, cx| this.learn(cx))];
        let given = Given::read(&rules, &start);
        let mut fields = Vec::new();
        // Also of what the agent does not have: its plugin can say something else later.
        for part in Part::ALL {
            let editor = cx.new(|cx| {
                let mut editor = match part {
                    Part::Name | Part::Model | Part::Colour => Editor::single_line(window, cx),
                    _ => Editor::text_box(window, cx),
                };
                editor.set_placeholder(draw::placeholder(part));
                editor
            });
            subscriptions.push(cx.subscribe(&editor, move |this, _, event, cx| {
                if matches!(event, EditorEvent::Edited) {
                    this.problem = None;
                    this.typed(cx);
                    if part == Part::Name && this.start.role().is_none() {
                        this.name_tab(cx);
                    }
                }
            }));
            fields.push((part, editor));
        }
        let shown = cx.new(|cx| {
            let mut editor = Editor::new(Buffer::new(), window, cx);
            editor.set_read_only(true);
            editor.show_only_text();
            if !editor.options().word_wrap {
                editor.toggle_word_wrap(cx);
            }
            editor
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
        let focused = cx.on_focus(&focus, window, |_, window, cx| {
            // Not while the window is drawn: it would not be drawn again for it.
            cx.defer_in(window, Self::focus_last);
        });
        subscriptions.push(focused);
        let mut this = Self {
            workspace,
            key,
            agent,
            roles,
            rules,
            path: start.role().map(|it| it.path.clone()),
            has_tools: given.has_tools,
            template: 0,
            from_templates: HashMap::new(),
            start,
            given,
            fields,
            written: None,
            news: None,
            barred: None,
            problem: None,
            review: None,
            shown,
            is_busy: false,
            before: None,
            waiting: Vec::new(),
            data,
            whole: whole::Whole::default(),
            picking: None,
            copied: None,
            focus,
            presses: HashMap::new(),
            choices: HashMap::new(),
            drawn: (Vec::new(), cx.background_executor().now()),
            last: None,
            to_focus: true,
            scroll: ScrollHandle::new(),
            _doing: Task::ready(()),
            _subscriptions: subscriptions,
        };
        this.give_back(cx);
        this
    }

    fn field(&self, part: Part) -> Option<&Entity<Editor>> {
        let mut fields = self.fields.iter();
        let (_, editor) = fields.find(|(it, _)| *it == part)?;
        self.given.texts.contains_key(&part).then_some(editor)
    }

    fn text(&self, part: Part, cx: &App) -> String {
        // Of the document: the editor hears later that it was given another text.
        let field = self.field(part).map(|it| it.read(cx).document());
        field.map_or_else(String::new, |it| it.read(cx).buffer().text())
    }

    fn write_in(&self, part: Part, text: &str, cx: &mut Context<Self>) {
        if let Some(editor) = self.field(part) {
            let document = editor.read(cx).document().clone();
            document.update(cx, |document: &mut Document, cx| document.reload(text, cx));
        }
    }

    /// The fields have what the file has.
    fn give_back(&mut self, cx: &mut Context<Self>) {
        for (part, text) in self.given.texts.clone() {
            self.write_in(part, &text, cx);
        }
        self.has_tools = self.given.has_tools;
        self.typed(cx);
    }

    fn is_modified(&self, cx: &App) -> bool {
        Part::ALL.into_iter().any(|part| self.is_typed(part, cx))
    }

    /// Whether the user made it another in the form.
    fn is_typed(&self, part: Part, cx: &App) -> bool {
        let Some(given) = self.given.texts.get(&part) else {
            return false;
        };
        let is_other = self.text(part, cx) != *given;
        match part {
            // Without a list its names are not in the form.
            Part::Tools => self.has_tools != self.given.has_tools || (self.has_tools && is_other),
            _ => is_other,
        }
    }

    /// The first part that was typed in and would have no field with these rules and this file.
    fn typed_and_gone(&self, rules: &RoleRules, start: &RoleStart, cx: &App) -> Option<Part> {
        let given = Given::read(rules, start);
        let mut gone = Part::ALL.into_iter();
        gone.find(|part| !given.texts.contains_key(part) && self.is_typed(*part, cx))
    }

    /// The form has something else than it had.
    fn typed(&mut self, cx: &mut Context<Self>) {
        let is_modified = self.is_modified(cx);
        self.data
            .update(cx, |data, cx| data.set_modified(is_modified, cx));
        cx.notify();
    }

    /// The roles were looked at: the file may be another now.
    fn learn(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let list = match self.roles.read(cx).found() {
            None => return,
            Some(Err(NoRoles::Elsewhere(why))) => return self.barred = Some(why.clone()),
            Some(Err(NoRoles::Gone | NoRoles::HasNone)) => {
                let why = format!("{} has no roles any more.", seen(&self.agent));
                return self.barred = Some(why);
            }
            Some(Ok(list)) => list.clone(),
        };
        self.barred = None;
        let Some(path) = &self.path else {
            return;
        };
        let mut all = list
            .folders
            .iter()
            .flat_map(|it| it.roles.iter().map(move |role| (it, role)));
        let Some((folder, role)) = all.find(|(_, role)| role.path == *path) else {
            let is_before = |it: &Arc<RoleList>| Arc::ptr_eq(it, &list);
            if !self.before.as_ref().is_some_and(is_before) {
                self.news = Some(unfound(&list, path));
            }
            return;
        };
        let start = match (&role.problem, &role.file) {
            (None, Some(_)) => RoleStart::Kept(folder.clone(), role.clone()),
            (why, _) => {
                let why = why.as_ref().map(ToString::to_string).unwrap_or_default();
                let what = format!("The file cannot be read now: it {}.", seen(&why));
                self.news = Some(News::Wrong(what));
                return;
            }
        };
        let text = |start: &RoleStart| start.file().map(|it| it.text().to_owned());
        let now = text(&start);
        let its = self.start.role();
        if its.is_some_and(|it| it.path == *path) && now == text(&self.start) {
            (self.start, self.news) = (start, None);
        // Only its name is another, or it was written from here.
        } else if (its.is_some() && now == text(&self.start))
            || now == self.written
            || !self.is_modified(cx)
        {
            self.take(start, cx);
        } else {
            self.news = Some(News::Changed(Box::new(start)));
        }
    }

    /// The form is of `start` from now on, by the rules it has. What was typed in it stays, and
    /// nothing else that it had.
    fn take(&mut self, start: RoleStart, cx: &mut Context<Self>) {
        let mut typed = Part::ALL.to_vec();
        typed.retain(|it| self.is_typed(*it, cx));
        self.given = Given::read(&self.rules, &start);
        if start.role().is_none() {
            // That of a copy is for the user to give.
            self.given.texts.insert(Part::Name, String::new());
        }
        for (part, text) in self.given.texts.clone() {
            // Also one that had no field before, and whose field has nothing.
            if !typed.contains(&part) && self.text(part, cx) != text {
                self.write_in(part, &text, cx);
            }
        }
        if !typed.contains(&Part::Tools) {
            self.has_tools = self.given.has_tools;
        }
        (self.start, self.news) = (start, None);
        self.typed(cx);
        self.name_tab(cx);
    }

    fn name(&self) -> &str {
        &self.given.texts[&Part::Name]
    }

    fn title(&self, cx: &App) -> String {
        let name = match self.start.role() {
            Some(_) => format!("Role: {}", words(self.name(), 24)),
            None => match words(&self.text(Part::Name, cx), 24) {
                name if name.is_empty() => "New Role".into(),
                name => format!("New Role: {name}"),
            },
        };
        match &self.start.folder().root {
            None => name,
            // The user can have one with the same name.
            Some(root) => format!("{name} ({})", folder_name(root)),
        }
    }

    fn name_tab(&self, cx: &mut Context<Self>) {
        let (title, view) = (self.title(cx), cx.entity_id());
        let workspace = self.workspace.clone();
        // Later: the workspace may be the one that asks.
        cx.defer(move |cx| {
            let _ = workspace.update(cx, |it, cx| it.set_tab_title(view, title, cx));
        });
    }

    /// Save, and Save when the tab is closed. The answer comes when the user has written what is
    /// shown to them, or went back. The page says why it is not done, so the answer does not.
    fn save(&mut self, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        let (done, is_done) = oneshot::channel();
        self.waiting.push(done);
        self.look_over(cx);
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

    /// It is not done, and why.
    fn refuse(&mut self, why: String, cx: &mut Context<Self>) {
        self.problem = Some(why);
        self.answer(false);
        cx.notify();
    }

    /// Shows what will be written.
    fn look_over(&mut self, cx: &mut Context<Self>) {
        if self.is_busy || self.review.is_some() {
            return;
        }
        self.picking = None;
        if self.barred.is_some() || self.news.is_some() {
            // It is said over the form.
            self.answer(false);
            return;
        }
        // The plugin can say something else than when the form was opened.
        let rules = Agents::global(cx).read(cx).agent(&self.key);
        if let Some(rules) = rules.and_then(|it| it.roles.clone())
            && rules != self.rules
        {
            if let Some(part) = self.typed_and_gone(&rules, &self.start, cx) {
                let how = "To save the rest, undo what you changed in that field. Copy it first \
                           if you want to keep it.";
                let why = format!("the agent has no part '{}' any more", part.title());
                return self.refuse(format!("Not saved: {why}. {how}"), cx);
            }
            self.rules = rules;
            self.take(self.start.clone(), cx);
        }
        let now = self.given.texts.keys();
        let now: HashMap<_, _> = now.map(|part| (*part, self.text(*part, cx))).collect();
        let asked = self
            .given
            .asked(&self.rules, &self.start, &now, self.has_tools);
        let (name, fields, words) = match asked {
            Ok(asked) => asked,
            Err(why) => return self.refuse(format!("Not saved: {why}."), cx),
        };
        if let Some(why) = self.empty_tools_refused(cx) {
            return self.refuse(why, cx);
        }
        let list = self.roles.read(cx).found().cloned();
        let warnings = self.has_lost_tools().then(|| draw::NO_TOOLS.to_owned());
        let (rules, start) = (self.rules.clone(), self.start.clone());
        let (has_tools, agent) = (self.has_tools, self.agent.clone());
        let (copy_warnings, left) = (self.copy_warnings(), self.left_behind());
        self.is_busy = true;
        let planning = move |others: Vec<_>| {
            let plan = rules.plan(start, name.as_deref(), &fields, words.as_deref())?;
            // Writing refuses it too, but only after all of it was read.
            if plan.is_taken() {
                return Err(RoleWriteError::Taken(plan.path().to_path_buf()));
            }
            let list = list.and_then(Result::ok);
            let twin = list.and_then(|it| twin(&it, &plan, name.as_deref()?));
            let compared = compared(&plan, &rules);
            let ends = changes_line_ends(&plan).then(|| draw::LINE_ENDS.to_owned());
            // Of all of it: what changes is not all that is shown, and less than what is written.
            let unseen = draw::unseen("This file", &draw::parts_of(plan.file(), &rules));
            let warnings = unseen.into_iter().chain(warnings);
            let mut review = Review {
                said: said(&plan),
                warnings: warnings.chain(twin).chain(ends).collect(),
                plan,
                texts: now,
                has_tools,
            };
            for (told, is_here) in shared::written(&others, &review.plan) {
                match is_here {
                    true => review.warnings.push(told),
                    false => review.said += &format!("\n{told}"),
                }
            }
            review.say_empty_tools(&rules, &agent);
            review.warnings.splice(0..0, copy_warnings);
            review.said.extend(left.map(|it| format!("\n{it}")));
            Ok((review, compared))
        };
        self._doing = cx.spawn(async move |this, cx| {
            // Later: the workspace may be the one that asks.
            let others = this.update(cx, |this, cx| {
                AgentRoles::others(&this.key, &this.workspace, cx)
            });
            let others = others.unwrap_or_default();
            let planned = cx.background_spawn(async move { planning(others) });
            let planned: Result<_, RoleWriteError> = planned.await;
            let _ = this.update(cx, |this, cx| {
                this.is_busy = false;
                match planned {
                    Err(RoleWriteError::Taken(path)) => this.refuse(taken(&path), cx),
                    Err(why) => this.refuse(format!("Not saved: it {why}."), cx),
                    Ok((review, _)) if review.plan.is_same() => {
                        // As a space after the model: there is nothing to write.
                        for (part, text) in &review.texts {
                            // The part may have no field any more, if the file changed meanwhile.
                            let its = this.given.texts.get(part).cloned();
                            if let Some(its) = its.filter(|_| this.text(*part, cx) == *text) {
                                this.write_in(*part, &its, cx);
                            }
                        }
                        if this.has_tools == review.has_tools {
                            this.has_tools = this.given.has_tools;
                        }
                        this.problem = None;
                        this.typed(cx);
                        this.answer(!this.is_modified(cx));
                    }
                    Ok((review, compared)) => this.show(review, &compared, cx),
                }
            });
        });
        cx.notify();
    }

    fn show(&mut self, review: Review, compared: &ComparedText, cx: &mut Context<Self>) {
        self.shown.update(cx, |editor, cx| {
            let document = editor.document().clone();
            document.update(cx, |document, cx| {
                // Before the text: they do not have to follow it.
                ComparedText::default().decorate(document, cx);
                document.reload(&compared.text, cx);
                compared.decorate(document, cx);
                let owner = DecorationOwner {
                    order: 1,
                    name: "unseen".into(),
                };
                let codes = compared.spans.iter().map(|span| RangeDecoration {
                    range: span.range.clone(),
                    style: CODE,
                    hover: None,
                });
                document.set_range_decorations(owner, codes.collect(), cx);
            });
            editor.set_line_labels(Some(compared.labels()), cx);
            editor.set_selections(Selection::new(0, 0).into(), cx);
        });
        self.review = Some(review);
        (self.problem, self.to_focus) = (None, true);
        cx.notify();
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        (self.review, self.picking) = (None, None);
        self.to_focus = true;
        self.answer(false);
        cx.notify();
    }

    /// Writes what is shown.
    fn write(&mut self, cx: &mut Context<Self>) {
        let Some(review) = self.review.take() else {
            return;
        };
        (self.is_busy, self.to_focus) = (true, true);
        let text = review.plan.file().text().to_owned();
        let (plan, shown_with) = (review.plan, self.rules.clone());
        let write = move |rules: &RoleRules| match *rules == shown_with {
            true => rules.carry_out(&plan),
            // The plugin says something else now, so what was said of the file may not be so.
            false => Err(RoleWriteError::Changed),
        };
        let writing = self.roles.update(cx, |it, cx| it.write(write, cx));
        self._doing = cx.spawn(async move |this, cx| {
            let done = writing.await;
            let _ = this.update(cx, |this, cx| {
                this.is_busy = false;
                let found = this.roles.read(cx).found().cloned();
                this.before = found.and_then(Result::ok);
                match done {
                    Err(why) => {
                        let why = match why {
                            RoleWriteError::Taken(path) => return this.refuse(taken(&path), cx),
                            RoleWriteError::Renamed(ref path, _) => {
                                // The form goes on with it. What it has is learnt in the next look.
                                (this.path, this.news) = (Some(path.clone()), None);
                                this.learn(cx);
                                format!("it {why}")
                            }
                            why => why.to_string(),
                        };
                        this.refuse(format!("Not saved: {why}."), cx);
                    }
                    Ok(path) => {
                        (this.path, this.problem) = (Some(path), None);
                        this.written = Some(text);
                        // What was looked at meanwhile may be from before it.
                        this.news = None;
                        // Not what the form has now: something may have been typed meanwhile.
                        (this.given.texts, this.given.has_tools) = (review.texts, review.has_tools);
                        this.typed(cx);
                        this.learn(cx);
                        this.answer(!this.is_modified(cx));
                    }
                }
            });
        });
        cx.notify();
    }

    /// Whether the user took the list of tools away.
    fn has_lost_tools(&self) -> bool {
        self.given.has_tools && !self.has_tools
    }

    fn press(&mut self, press: Press, window: &mut Window, cx: &mut Context<Self>) {
        match press {
            Press::LookOver => self.look_over(cx),
            Press::Write => self.write(cx),
            Press::Back => self.back(cx),
            Press::OpenFile => {
                if let Some(path) = self.path.clone() {
                    let open = |it: &mut Workspace, cx: &mut Context<_>| {
                        it.open_file(path, window, cx);
                    };
                    let _ = self.workspace.update(cx, open);
                }
            }
            Press::Duplicate => self.duplicate(window, cx),
            Press::CopyTo => self.pick_agent(cx),
            Press::CopyOver => self.copy_over(window, cx),
            Press::Remove => self.ask_to_remove(window, cx),
            Press::LoadAgain | Press::KeepMine => {
                let Some(News::Changed(start)) = &self.news else {
                    return;
                };
                let start = RoleStart::clone(start);
                if press == Press::LoadAgain {
                    self.give_back(cx);
                } else if let Some(part) = self.typed_and_gone(&self.rules, &start, cx) {
                    let why = "has a value in the file now that cannot be changed here";
                    let how = "Copy what you typed there if you want it, and load the file again";
                    return self.refuse(format!("'{}' {why}. {how}.", part.title()), cx);
                }
                self.take(start, cx);
                (self.problem, self.to_focus) = (None, true);
            }
        }
    }
}

fn taken(path: &Path) -> String {
    let path = seen(&path.display().to_string());
    format!("Not saved: there is something at {path} already. Give it another name.")
}

/// What will be done with the file, for the user.
fn said(plan: &RolePlan) -> String {
    let shown = |path: &Path| seen(&crate::recent_folder_label(path));
    let path = shown(plan.path());
    let (text, from) = match plan.before() {
        None => return format!("This file will be made: {path}"),
        Some(before) => before,
    };
    let left = plan.left_name().map(|file| {
        let file = seen(file);
        format!(
            "\nIts file is still {file}: an agent that goes by that does not find the new name."
        )
    });
    let left = left.unwrap_or_default();
    let link = plan.leads_to();
    let link = link.map(|real| format!(" It is a link: {} is changed.", shown(&real)));
    let link = link.unwrap_or_default();
    match from {
        None => format!("Changes to {path}.{link}{left}"),
        Some(from) if text == plan.file().text() => {
            format!("{} gets another name: {path}. Its text stays.", shown(from))
        }
        Some(from) => format!(
            "{} gets another name: {path}. And this changes in it.{link}",
            shown(from)
        ),
    }
}

/// What is so of a file that was not found.
fn unfound(list: &RoleList, path: &Path) -> News {
    let mut folders = list.folders.iter();
    let Some(folder) = folders.find(|it| path.starts_with(&it.path)) else {
        let what = "The folder of this file is not one that the agent has roles in now, as when \
                    another project is open.";
        return News::Wrong(format!("{what} Nothing is saved until it is again."));
    };
    match &folder.state {
        FolderState::Looked | FolderState::NotThere => News::Gone,
        FolderState::InPart(why) | FolderState::Wrong(why) => {
            let why = seen(why);
            let what = "The file was not found, and its folder was not looked at whole";
            News::Wrong(format!("{what}: {why}."))
        }
    }
}

/// Whether a line that stays ends in another way in what is written, as when the lines of a file do
/// not all end the same. That is not seen in the text.
fn changes_line_ends(plan: &RolePlan) -> bool {
    /// How many of each line end with `\r\n`, and how many with `\n`.
    fn ends(text: &str) -> HashMap<&str, (usize, usize)> {
        let mut all = HashMap::<_, (usize, usize)>::new();
        for line in text.split_inclusive('\n') {
            if let Some(line) = line.strip_suffix("\r\n") {
                all.entry(line).or_default().0 += 1;
            } else if let Some(line) = line.strip_suffix('\n') {
                all.entry(line).or_default().1 += 1;
            }
        }
        all
    }
    let Some((before, _)) = plan.before() else {
        return false;
    };
    let (before, now) = (ends(before), ends(plan.file().text()));
    before.iter().any(|(line, old)| {
        let new = now.get(line);
        new.is_some_and(|new| (new.0 > old.0 && new.1 < old.1) || (new.0 < old.0 && new.1 > old.1))
    })
}

/// What to know if another role of the folder will have the same name.
fn twin(list: &RoleList, plan: &RolePlan, name: &str) -> Option<String> {
    let its = |path: &Path| path == plan.path() || plan.before().and_then(|it| it.1) == Some(path);
    let mut folders = list.folders.iter();
    let folder = folders.find(|it| plan.path().starts_with(&it.path))?;
    let mut all = folder.roles.iter();
    let other = all.find(|it| it.id.as_deref() == Some(name) && !its(&it.path))?;
    let path = seen(&other.path.display().to_string());
    Some(format!(
        "Another role of this folder has this name: {path}. Which one is used then is not known."
    ))
}

/// What changes in the file, or all of a new one.
fn compared(plan: &RolePlan, rules: &RoleRules) -> ComparedText {
    let now = draw::all_seen(&draw::parts_of(plan.file(), rules));
    let Some((before, _)) = plan.before() else {
        return ComparedText::of_one(&now, LineKind::Added);
    };
    // It was read before, so it can be again.
    let before = match RoleFile::parse(before.to_owned(), rules.format) {
        Ok(file) => draw::all_seen(&draw::parts_of(&file, rules)),
        Err(_) => draw::all_seen(&[(draw::Kind::Command, before)]),
    };
    ComparedText::new(&before, &now)
}

impl Workspace {
    /// Opens the form of a role of an agent, or goes to it if it is open. `None` if the agent has
    /// no roles any more.
    pub(crate) fn open_role(
        &mut self,
        key: &AgentKey,
        start: RoleStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<RoleTab>> {
        self.role_tabs.retain(|it| it.upgrade().is_some());
        if let Some(role) = start.role() {
            let mut open = self.role_tabs.iter().filter_map(WeakEntity::upgrade);
            let its = |tab: &Entity<RoleTab>| {
                let tab = tab.read(cx);
                tab.path.as_ref() == Some(&role.path) && tab.key == *key
            };
            if let Some(tab) = open.find(its)
                && self.pane_of(tab.entity_id(), cx).is_some()
            {
                self.show_tab(tab.entity_id(), window, cx);
                return Some(tab);
            }
        }
        let agents = Agents::global(cx);
        let agent = agents.read(cx).agent(key);
        let (name, rules) = agent.and_then(|it| Some((it.name.to_string(), it.roles.clone()?)))?;
        let (roles, workspace) = (self.agent_roles(key, cx), cx.weak_entity());
        let its = (key.clone(), name, rules);
        let tab = cx.new(|cx| RoleTab::new(workspace, its, roles, start, window, cx));
        self.role_tabs.push(tab.downgrade());
        let (title, data) = (tab.read(cx).title(cx), tab.read(cx).data.clone());
        let built = CustomEditorView::new(tab.clone(), cx).with_data(data);
        self.open_view_tab(title, built, window, cx);
        Some(tab)
    }
}

#[cfg(all(test, unix))]
mod tests;
