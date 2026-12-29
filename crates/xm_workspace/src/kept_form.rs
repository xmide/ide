//! The form of one that has a file of its own and its secrets in the keychain (`kept_secrets.rs`), in a
//! tab of its own: a connector (`connector_tab.rs`), for one. Here is how it is saved, compared with what
//! others made of it, and gone through with the keyboard: Tab and Shift-Tab go from one field, choice
//! or button to the next, as in the form of a role.
//!
//! What another window made of it meanwhile is taken, unless something was typed here: then the
//! user says when to load it.

use std::collections::HashMap;

use futures::channel::oneshot;
use gpui::{
    App, AppContext as _, ClickEvent, Context, Div, Entity, FocusHandle, KeyDownEvent,
    ScrollHandle, SharedString, Stateful, Subscription, Task, WeakEntity, Window, div, prelude::*,
    px, relative,
};
use xm_editor::{InsertTab, Outdent};

use crate::agents_tab::column;
use crate::go_to_file::check_box;
use crate::kept_secrets::{ASKING, Kept, MOMENT, Made, NotKept, Store, keep};
use crate::{CustomEditorData, CustomEditorView, EditorRequest, SessionStore, Workspace};

/// What became of the file since the form was opened, while something was typed.
#[derive(Debug, PartialEq)]
pub(crate) enum News<One> {
    Changed(Box<One>),
    Wrong(String),
}

type One<T> = <<T as KeptForm>::Files as Store>::One;

/// What every form has.
pub(crate) struct Sheet<S: Store> {
    workspace: WeakEntity<Workspace>,
    /// `None` until it is saved once.
    pub kept: Option<Kept<S>>,
    pub news: Option<News<S::One>>,
    pub problem: Option<String>,
    pub is_busy: bool,
    /// It takes so long that the system can be asking the user something.
    is_asking: bool,
    /// Those who asked to save.
    waiting: Vec<oneshot::Sender<bool>>,
    pub data: Entity<CustomEditorData>,
    pub focus: FocusHandle,
    pub draws: Draws,
    pub scroll: ScrollHandle,
    _reading: Task<()>,
    _moment: Task<()>,
    _subscriptions: Vec<Subscription>,
}

/// What the keyboard goes through.
#[derive(Default)]
pub(crate) struct Draws {
    handles: HashMap<SharedString, FocusHandle>,
    /// Those there are now, in their order, each with the section that it is in.
    pub stops: Vec<(FocusHandle, Option<usize>)>,
    /// The one that had the keyboard last.
    last: Option<FocusHandle>,
    /// The one that has it, if the form has it.
    focused: Option<FocusHandle>,
}

impl<S: Store> Sheet<S> {
    pub fn new<T: KeptForm<Files = S>>(
        workspace: WeakEntity<Workspace>,
        kept: Option<Kept<S>>,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Self {
        let tab = cx.weak_entity();
        let data = cx.new(|_| {
            CustomEditorData::new(move |request, cx| {
                let saving = |this: &mut T, cx: &mut Context<T>| match request {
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
        let focus = cx.focus_handle();
        let subscriptions = vec![
            // The workspace takes all for saved once a save is done. What was typed meanwhile is not.
            cx.observe(&data, |this, _, cx| this.tell_modified(cx)),
            cx.on_focus(&focus, window, |_, window, cx| {
                // Not while the window is drawn: it would not be drawn again for it.
                cx.defer_in(window, T::focus_last);
            }),
            // Another xmide may have changed it, or the user by hand.
            cx.on_focus_in(&focus, window, |this, _, cx| this.read(cx)),
        ];
        Self {
            workspace,
            kept,
            news: None,
            problem: None,
            is_busy: false,
            is_asking: false,
            waiting: Vec::new(),
            data,
            focus,
            draws: Draws::default(),
            scroll: ScrollHandle::new(),
            _reading: Task::ready(()),
            _moment: Task::ready(()),
            _subscriptions: subscriptions,
        }
    }
}

pub(crate) trait KeptForm: Render + Sized + 'static {
    type Files: Store;
    /// What is written in it, but for the secrets.
    type Typed: Clone + 'static;
    /// How what is drawn of it is called in tests.
    const DRAWN: &'static str;

    fn sheet(&self) -> &Sheet<Self::Files>;
    fn sheet_mut(&mut self) -> &mut Sheet<Self::Files>;
    fn title(&self) -> String;
    fn typed(&self) -> Self::Typed;
    fn typed_of(one: &One<Self>) -> Self::Typed;
    /// What it is compared with from now on, to know whether something was typed.
    fn set_given(&mut self, given: Self::Typed);
    /// Has `typed` in its fields, and as what is given.
    fn show(&mut self, typed: Self::Typed, cx: &mut Context<Self>);
    /// The secrets of the one that is kept. What was typed of them is gone.
    fn show_secrets(&mut self, cx: &mut Context<Self>);
    /// While it is kept nobody types a secret, which would be lost with those that were kept.
    fn lock_secrets(&self, is_locked: bool, cx: &mut Context<Self>);
    fn is_modified(&self, cx: &App) -> bool;

    /// What is to be kept, with the secrets that were typed.
    ///
    /// # Errors
    /// Why it cannot be, for the user.
    fn made(&mut self, cx: &App) -> Result<Made<Self::Files>, String>;

    /// All that are kept were read.
    fn learnt(&mut self, _: &[(String, Result<One<Self>, String>)]) {}

    /// Takes over what others made of it, if that takes nothing from what was typed here. Whether
    /// that is all there was.
    fn take(&mut self, _now: &One<Self>) -> bool {
        false
    }

    /// That the last save did not end, for the user.
    fn half_saved(&self) -> Option<String>;

    /// Something else to be said over it, with its name in tests.
    fn warning_over_it(&self) -> Option<(&'static str, String)> {
        None
    }

    /// What it comes to once it is saved.
    fn said(&self, cx: &App) -> Vec<String>;

    /// Its sections, in their order.
    fn sections(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<Div>;

    fn tell_modified(&self, cx: &mut Context<Self>) {
        let (is_modified, data) = (self.is_modified(cx), self.sheet().data.clone());
        data.update(cx, |data, cx| data.set_modified(is_modified, cx));
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.sheet_mut().problem = None;
        self.tell_modified(cx);
        cx.notify();
    }

    fn name_tab(&self, cx: &mut Context<Self>) {
        let (title, view) = (self.title(), cx.entity_id());
        let workspace = self.sheet().workspace.clone();
        // Later: the workspace may be the one that asks.
        cx.defer(move |cx| {
            let _ = workspace.update(cx, |it, cx| it.set_tab_title(view, title, cx));
        });
    }

    /// Reads what is kept: another window may have changed it.
    fn read(&mut self, cx: &mut Context<Self>) {
        let Some(sessions) = cx.try_global::<SessionStore>() else {
            return;
        };
        let kept = Self::Files::of(&sessions.0);
        let read = cx.background_spawn(async move { kept.all() });
        self.sheet_mut()._reading = cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| this.learn(read, cx));
        });
    }

    fn learn(&mut self, read: Vec<(String, Result<One<Self>, String>)>, cx: &mut Context<Self>) {
        cx.notify();
        self.learnt(&read);
        let sheet = self.sheet();
        let Some((id, was)) = &sheet.kept.clone().filter(|_| !sheet.is_busy) else {
            return;
        };
        let its = read.into_iter().find(|it| it.0 == *id);
        let news = match its.map(|it| it.1) {
            None => Some(News::Wrong(
                "It was removed, so nothing can be saved".into(),
            )),
            Some(Err(why)) => Some(News::Wrong(why)),
            Some(Ok(now)) if *was == now => None,
            Some(Ok(now)) if self.is_modified(cx) => match self.take(&now) {
                true => None,
                false => Some(News::Changed(Box::new(now))),
            },
            Some(Ok(now)) => return self.load(now, cx),
        };
        self.sheet_mut().news = news;
    }

    /// The form has `now`, and what was typed is lost.
    fn load(&mut self, now: One<Self>, cx: &mut Context<Self>) {
        let sheet = self.sheet_mut();
        let Some(kept) = &mut sheet.kept else { return };
        kept.1 = now.clone();
        sheet.news = None;
        self.show_secrets(cx);
        self.show(Self::typed_of(&now), cx);
        self.name_tab(cx);
    }

    /// Save, and Save when the tab is closed. The page says why it is not done, so the answer does
    /// not.
    fn save(&mut self, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        let (done, is_done) = oneshot::channel();
        self.sheet_mut().waiting.push(done);
        self.write(cx);
        cx.background_spawn(async move {
            match is_done.await {
                Ok(true) => Ok(()),
                _ => Err(String::new()),
            }
        })
    }

    fn answer(&mut self, is_done: bool) {
        for waiting in self.sheet_mut().waiting.drain(..) {
            let _ = waiting.send(is_done);
        }
    }

    /// It is kept with what was `typed`, or why it is not, with what the file has now if that is
    /// another.
    fn saved(
        &mut self,
        done: Result<Kept<Self::Files>, NotKept<Self::Files>>,
        typed: Self::Typed,
        cx: &mut Context<Self>,
    ) {
        let sheet = self.sheet_mut();
        (sheet.is_busy, sheet.is_asking) = (false, false);
        self.lock_secrets(false, cx);
        let problem = match done {
            Ok(kept) => {
                let sheet = self.sheet_mut();
                (sheet.kept, sheet.news) = (Some(kept), None);
                // Not what the form has now: something may have been typed meanwhile.
                self.set_given(typed);
                self.show_secrets(cx);
                None
            }
            Err((why, now)) => {
                if let Some(now) = now {
                    self.set_given(Self::typed_of(&now.1));
                    self.sheet_mut().kept = Some(*now);
                }
                Some(format!("Not saved: {}.", why.trim_end_matches('.')))
            }
        };
        let is_done = problem.is_none() && !self.is_modified(cx);
        self.sheet_mut().problem = problem;
        self.answer(is_done);
        self.tell_modified(cx);
        cx.notify();
    }

    fn write(&mut self, cx: &mut Context<Self>) {
        if self.sheet().is_busy {
            return;
        }
        if self.sheet().news.is_some() {
            // It is said over the form.
            return self.answer(false);
        }
        let (typed, was) = (self.typed(), self.sheet().kept.clone());
        let sessions = cx.try_global::<SessionStore>().map(|it| it.0.clone());
        let made = self.made(cx).and_then(|(one, secrets)| {
            let sessions = sessions.ok_or("nothing is kept now")?;
            Ok((Self::Files::of(&sessions), one, secrets))
        });
        let (files, one, secrets) = match made {
            Ok(made) => made,
            Err(why) => return self.saved(Err((why, None)), typed, cx),
        };
        self.lock_secrets(true, cx);
        let is_long = cx.background_executor().timer(MOMENT);
        let sheet = self.sheet_mut();
        sheet.is_busy = true;
        sheet._moment = cx.spawn(async move |this, cx| {
            is_long.await;
            let _ = this.update(cx, |this, cx| {
                let sheet = this.sheet_mut();
                sheet.is_asking = sheet.is_busy;
                cx.notify();
            });
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let done = keep(files, was, one, secrets, cx).await;
            let _ = this.update(cx, |this, cx| this.saved(done, typed, cx));
            let _ = cx.update(Self::Files::tell_changed);
        })
        .detach();
    }

    /// The handle of what the keyboard comes to next, in this section.
    fn stop(
        &mut self,
        id: &SharedString,
        at: Option<usize>,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        let draws = &mut self.sheet_mut().draws;
        let handle = draws.handles.entry(id.clone());
        let handle = handle.or_insert_with(|| cx.focus_handle()).clone();
        draws.stops.push((handle.clone(), at));
        handle
    }

    /// A button that `does` something, in the section `at`.
    fn press(
        &mut self,
        id: &str,
        label: impl Into<SharedString>,
        (is_main, at): (bool, Option<usize>),
        cx: &mut Context<Self>,
        does: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let id = SharedString::from(id.to_owned());
        let (handle, selector) = (self.stop(&id, at, cx), id.to_string());
        let has_keyboard = self.sheet().draws.focused.as_ref() == Some(&handle);
        xm_theme::button(is_main, cx)
            .id(id)
            .debug_selector(move || selector)
            .border_2()
            .border_color(match has_keyboard {
                true => xm_theme::colors(cx).text,
                false => gpui::transparent_black(),
            })
            .track_focus(&handle)
            .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                if click.click_count() < 2 {
                    does(this, window, cx);
                    cx.notify();
                }
            }))
            .child(label.into())
    }

    /// A line with a box to tick.
    fn render_box(
        &mut self,
        id: &str,
        label: impl Into<SharedString>,
        is_ticked: bool,
        at: usize,
        cx: &mut Context<Self>,
        does: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Div {
        let id = SharedString::from(id.to_owned());
        let (handle, selector) = (self.stop(&id, Some(at), cx), id.to_string());
        let has_keyboard = self.sheet().draws.focused.as_ref() == Some(&handle);
        let row = xm_theme::popup_row(has_keyboard, cx)
            .id(id)
            .debug_selector(move || selector)
            .track_focus(&handle)
            .min_h(px(28.0))
            .gap_2()
            .whitespace_normal()
            .child(check_box(if is_ticked { "\u{2713}" } else { "" }, cx))
            .child(div().min_w_0().child(label.into()))
            .on_click(cx.listener(move |this, _, _, cx| does(this, cx)));
        div().w_full().child(row)
    }

    /// Gives the keyboard to what had it last, or to the name.
    fn focus_last(&mut self, window: &mut Window, _: &mut Context<Self>) {
        let draws = &self.sheet().draws;
        let last = draws.last.as_ref();
        let mut stops = draws.stops.iter();
        let last = stops.find(|(it, _)| Some(it) == last);
        if let Some((handle, _)) = last.or(draws.stops.first()) {
            handle.focus(window);
        }
    }

    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let sheet = self.sheet();
        let stops = &sheet.draws.stops;
        let at = stops.iter().position(|(it, _)| it.is_focused(window));
        let next = match (at, forward) {
            (None, _) => 0,
            (Some(at), true) => (at + 1) % stops.len(),
            (Some(at), false) => (at + stops.len() - 1) % stops.len(),
        };
        if let Some((handle, place)) = stops.get(next) {
            handle.focus(window);
            place.iter().for_each(|it| sheet.scroll.scroll_to_item(*it));
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// What there is to know of a part, in the colour of a warning.
    fn warning(id: impl Into<String>, text: String, cx: &Context<Self>) -> Div {
        let (id, color) = (id.into(), xm_theme::colors(cx).notification_warning);
        div().debug_selector(|| id).text_color(color).child(text)
    }

    fn render_header(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = xm_theme::colors(cx);
        let id = |what: &str| format!("{}-{what}", Self::DRAWN);
        let news = self.sheet().news.as_ref().map(|it| match it {
            News::Changed(_) => {
                "It was changed in another window or by hand. Load it again to go on: \
                                 what you typed here is lost then."
                    .to_owned()
            }
            News::Wrong(why) => format!("{why}. Copy what you want to keep."),
        });
        let news = news.map(|it| Self::warning(id("news"), it, cx));
        let problem = self.sheet().problem.clone().map(|it| {
            let problem = div().debug_selector(|| id("problem"));
            problem.text_color(colors.notification_error).child(it)
        });
        // The save that is under way is said by its button, and one that just failed by itself.
        let is_said = self.sheet().is_busy || problem.is_some();
        let half_saved = self.half_saved().filter(|_| !is_said);
        let half_saved = half_saved.map(|it| Self::warning(id("half-saved"), it, cx));
        let other = self.warning_over_it();
        let other = other.map(|(id, it)| Self::warning(id, it, cx));
        let how = (true, None);
        let button = match &self.sheet().news {
            Some(News::Changed(now)) => {
                let now = One::<Self>::clone(now);
                let load = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                    this.load(now.clone(), cx);
                };
                Some(self.press(&id("load"), "Load It Again", how, cx, load))
            }
            Some(News::Wrong(_)) => None,
            None => {
                let label = if self.sheet().is_busy {
                    "Saving..."
                } else {
                    "Save"
                };
                Some(self.press(&id("save"), label, how, cx, |this, _, cx| this.write(cx)))
            }
        };
        let is_asking = self.sheet().is_asking;
        let asking = is_asking.then(|| Self::warning(id("asking"), ASKING.into(), cx));
        let said = self.said(cx).into_iter();
        column(8.0)
            .id(SharedString::from(id("header")))
            .flex_none()
            // In a low window something of the form stays in view.
            .max_h(relative(0.6))
            .overflow_y_scroll()
            .px(px(24.0))
            .pt(px(14.0))
            .pb(px(12.0))
            .children(news)
            .children(problem)
            .children(half_saved)
            .children(other)
            .child(div().flex().children(button))
            .children(asking)
            .children(said.map(|it| div().child(it)))
    }

    fn render_all(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let draws = &mut self.sheet_mut().draws;
        let is_first = draws.stops.is_empty();
        let stops = std::mem::take(&mut draws.stops);
        let focused = stops.into_iter().find(|(it, _)| it.is_focused(window));
        draws.focused = focused.map(|it| it.0);
        let sections = self.sections(window, cx);
        let form = div()
            .id(SharedString::from(format!("{}-form", Self::DRAWN)))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.sheet().scroll)
            .flex()
            .flex_col()
            .gap(px(18.0))
            .px(px(24.0))
            .pb(px(24.0))
            // They keep their height, so that the page scrolls.
            .children(sections.into_iter().map(|it| it.flex_none()));
        let header = self.render_header(cx);
        let sheet = self.sheet_mut();
        let mut stops = sheet.draws.stops.iter().filter(|it| it.1.is_some());
        if let Some((last, _)) = stops.find(|it| Some(&it.0) == sheet.draws.focused.as_ref()) {
            sheet.draws.last = Some(last.clone());
        }
        // The tab had the keyboard before there was anything to give it to, or what had it is gone,
        // as Save when there is something to load.
        let is_gone = |it: &FocusHandle| !sheet.draws.stops.iter().any(|stop| stop.0 == *it);
        let is_gone = sheet.draws.focused.as_ref().is_some_and(is_gone);
        if is_gone || (is_first && sheet.focus.contains_focused(window, cx)) {
            cx.defer_in(window, Self::focus_last);
        }
        let colors = xm_theme::colors(cx);
        let next = |this: &mut Self, _: &InsertTab, window: &mut Window, cx: &mut Context<Self>| {
            this.step(true, window, cx);
        };
        let previous =
            |this: &mut Self, _: &Outdent, window: &mut Window, cx: &mut Context<Self>| {
                this.step(false, window, cx);
            };
        let keys =
            |this: &mut Self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<_>| {
                let modifiers = event.keystroke.modifiers;
                // In a field it is an action of its editor.
                if event.keystroke.key == "tab" && !modifiers.control && !modifiers.alt {
                    this.step(!modifiers.shift, window, cx);
                }
            };
        div()
            .track_focus(&self.sheet().focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.editor_background)
            .text_color(colors.text)
            .text_size(px(13.0))
            // Before the field that has the keyboard, which would write it.
            .capture_action(cx.listener(next))
            .capture_action(cx.listener(previous))
            .on_key_down(cx.listener(keys))
            .child(header)
            .child(form)
    }
}

impl Workspace {
    /// Opens the form that `make` makes, or goes to that of the one with this `id` if it is open.
    /// `tabs` are those that were opened.
    pub(crate) fn open_kept_form<T: KeptForm + gpui::Focusable>(
        &mut self,
        id: Option<&str>,
        tabs: fn(&mut Self) -> &mut Vec<WeakEntity<T>>,
        make: impl FnOnce(&mut Window, &mut Context<T>) -> T,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tabs(self).retain(|it| it.upgrade().is_some());
        let open = tabs(self).iter().filter_map(WeakEntity::upgrade);
        let mut open = open.collect::<Vec<_>>().into_iter();
        let is_its = |it: &Entity<T>| {
            let kept = it.read(cx).sheet().kept.as_ref();
            kept.is_some_and(|it| Some(&*it.0) == id)
        };
        if let Some(tab) = open.find(is_its)
            && self.pane_of(tab.entity_id(), cx).is_some()
        {
            return self.show_tab(tab.entity_id(), window, cx);
        }
        let tab = cx.new(|cx| make(window, cx));
        tabs(self).push(tab.downgrade());
        let (title, data) = (tab.read(cx).title(), tab.read(cx).sheet().data.clone());
        let built = CustomEditorView::new(tab, cx).with_data(data);
        self.open_view_tab(title, built, window, cx);
    }
}
