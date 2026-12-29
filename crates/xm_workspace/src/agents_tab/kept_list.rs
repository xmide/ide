//! A page of the Agents tab with all that the user has of a kind (`kept_secrets.rs`), in place of the
//! chosen agent. Up and down go through them, Enter opens the form of one, Backspace removes it
//! after a question, and Escape closes the page. Tab goes to the buttons over them and back.
//!
//! They are read again when the user comes back to the tab or to the window: a file that is wrong is
//! mended by hand, and another window or another xmide can change them.

use gpui::{
    AnyElement, App, Context, Div, FocusHandle, FontWeight, KeyDownEvent, PromptLevel,
    ScrollHandle, Stateful, Subscription, Task, Window, div, point, prelude::*, px,
};

use super::roles::next_row;
use super::{AgentsTab, button, small};
use crate::kept_secrets::{ASKING, LONGEST_REASON, MOMENT, Store, remove};
use crate::shown_folder::{seen, shortened};
use crate::{SessionStore, Workspace};

/// One with its id, or why its file cannot be used.
pub(super) type Kept<S> = (String, Result<<S as Store>::One, String>);

pub(super) struct KeptList<S: Store> {
    pub focus: FocusHandle,
    pub is_open: bool,
    /// `None` until they were read.
    pub kept: Option<Vec<Kept<S>>>,
    pub chosen: usize,
    /// The one that is being removed, and whether that takes long.
    pub removing: Option<(String, bool)>,
    /// Which one was not removed, and why.
    pub problem: Option<(String, String)>,
    pub scroll: ScrollHandle,
    _reading: Task<()>,
    _back: [Subscription; 2],
}

/// Those that have a page.
pub(super) trait Listed: Store {
    /// How what is drawn of one is called in tests.
    const DRAWN: &'static str;

    fn list(tab: &AgentsTab) -> &KeptList<Self>;
    fn list_mut(tab: &mut AgentsTab) -> &mut KeptList<Self>;

    /// They were read.
    fn learnt(_: &mut AgentsTab, _: &mut Context<AgentsTab>) {}

    /// Opens the form of the one in this place, if it can have one.
    fn edit(tab: &mut AgentsTab, at: usize, window: &mut Window, cx: &mut Context<AgentsTab>);

    /// What the user is asked before it is removed, and what is said with that.
    fn question(tab: &AgentsTab, kept: &Kept<Self>, cx: &App) -> (String, String);
}

impl<S: Listed> KeptList<S> {
    /// `search` has the keyboard when the user comes back to the tab.
    pub fn new(search: &FocusHandle, window: &mut Window, cx: &mut Context<AgentsTab>) -> Self {
        let focus = cx.focus_handle();
        let back = [search, &focus].map(|it| {
            cx.on_focus_in(it, window, |this: &mut AgentsTab, _, cx| {
                this.read_kept::<S>(cx);
            })
        });
        Self {
            focus,
            is_open: false,
            kept: None,
            chosen: 0,
            removing: None,
            problem: None,
            scroll: ScrollHandle::new(),
            _reading: Task::ready(()),
            _back: back,
        }
    }

    /// Whether it was closed while it had the keyboard.
    pub fn is_left(&self, window: &Window) -> bool {
        !self.is_open && self.focus.is_focused(window)
    }
}

impl AgentsTab {
    pub(super) fn read_kept<S: Listed>(&mut self, cx: &mut Context<Self>) {
        let Some(sessions) = cx.try_global::<SessionStore>() else {
            return;
        };
        let kept = S::of(&sessions.0);
        let read = cx.background_spawn(async move { kept.all() });
        S::list_mut(self)._reading = cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                let list = S::list_mut(this);
                // The same one stays chosen, or else the one that took its place.
                let its = list.kept.as_ref().and_then(|it| it.get(list.chosen));
                let its = its.and_then(|its| read.iter().position(|it| it.0 == its.0));
                list.chosen = its.unwrap_or(list.chosen.min(read.len().saturating_sub(1)));
                list.kept = Some(read);
                S::learnt(this, cx);
                cx.notify();
            });
        });
    }

    /// Shows them, unless something in the page of the agent is to be seen first.
    pub(super) fn open_list<S: Listed>(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_leave(cx) {
            return;
        }
        self.drop_fields();
        (self.problem, self.import) = (None, None);
        self.close_lists();
        let list = S::list_mut(self);
        (list.is_open, list.problem) = (true, None);
        list.focus.focus(window);
        self.read_kept::<S>(cx);
    }

    /// A key in the page, where Tab goes to `buttons` too.
    pub(super) fn key_in_list<S: Listed>(
        &mut self,
        buttons: &[FocusHandle],
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (key, modifiers) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        let list = S::list_mut(self);
        let stops: Vec<_> = [&list.focus].into_iter().chain(buttons).collect();
        let at = stops.iter().position(|it| it.is_focused(window));
        let at = at.unwrap_or(0);
        if key == "tab" && !modifiers.control && !modifiers.alt && !modifiers.platform {
            let step = if modifiers.shift { stops.len() - 1 } else { 1 };
            let next = (at + step) % stops.len();
            stops[next].focus(window);
            if next > 0 {
                // The buttons are over the first.
                list.scroll.set_offset(point(px(0.0), px(0.0)));
            }
            cx.stop_propagation();
            return cx.notify();
        }
        if modifiers.modified() || (at > 0 && key != "escape") {
            return;
        }
        let count = list.kept.as_ref().map_or(0, Vec::len);
        let forward = match key {
            "down" => true,
            "up" => false,
            "escape" => {
                // From a button too, which is gone then: the search has the keyboard after it.
                list.focus.focus(window);
                list.is_open = false;
                return cx.notify();
            }
            "enter" if !event.is_held => {
                let at = list.chosen;
                return S::edit(self, at, window, cx);
            }
            "backspace" | "delete" if !event.is_held => {
                let at = list.chosen;
                return self.ask_to_remove_kept::<S>(at, window, cx);
            }
            _ => return,
        };
        if let Some(next) = next_row(count, list.chosen, forward, |_| true) {
            list.chosen = next;
            // After the words over them.
            list.scroll.scroll_to_item(next + 1);
            cx.notify();
        } else if !forward {
            list.scroll.set_offset(point(px(0.0), px(0.0)));
            cx.notify();
        }
    }

    fn ask_to_remove_kept<S: Listed>(
        &mut self,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let list = S::list(self);
        let kept = list.kept.as_ref().and_then(|it| it.get(at));
        let Some(kept) = kept.filter(|it| !it.0.is_empty()).cloned() else {
            return;
        };
        if list.removing.is_some() {
            return;
        }
        let (question, detail) = S::question(self, &kept, cx);
        let buttons = &["Remove", "Cancel"];
        let answer = window.prompt(PromptLevel::Warning, &question, Some(&detail), buttons, cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| this.remove_kept::<S>(kept, cx));
            }
        })
        .detach();
    }

    /// Takes its secrets away and then its file, also if the tab is closed meanwhile.
    fn remove_kept<S: Listed>(&mut self, (id, was): Kept<S>, cx: &mut Context<Self>) {
        let Some(sessions) = cx.try_global::<SessionStore>() else {
            return;
        };
        let kept = S::of(&sessions.0);
        let list = S::list_mut(self);
        list.removing = Some((id.clone(), false));
        let of = id.clone();
        list.problem = None;
        let (is_long, its) = (cx.background_executor().timer(MOMENT), id.clone());
        cx.spawn(async move |this, cx| {
            is_long.await;
            let _ = this.update(cx, |this, cx| {
                if let Some((id, is_long)) = &mut S::list_mut(this).removing {
                    *is_long |= *id == its;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let removed = remove(kept, id, was, cx).await;
            let _ = this.update(cx, |this, cx| {
                let list = S::list_mut(this);
                (list.removing, list.problem) = (None, removed.err().map(|why| (of, why)));
                cx.notify();
            });
            let _ = cx.update(S::tell_changed);
        })
        .detach();
        cx.notify();
    }

    /// The one in this place, with its `name` and what is said of it. One that has a form is edited
    /// there, and any other in its file.
    pub(super) fn render_kept<S: Listed>(
        &self,
        at: usize,
        (name, words): (String, Vec<Div>),
        has_form: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = xm_theme::colors(cx);
        let (list, drawn) = (S::list(self), S::DRAWN);
        let Some((id, its)) = list.kept.as_ref().and_then(|it| it.get(at)) else {
            return div().id("none");
        };
        let is_chosen = at == list.chosen && list.focus.is_focused(window);
        let (name, words) = match its {
            Ok(_) => (name, words),
            Err(it) => {
                let why = div().w_full().text_color(colors.notification_error);
                let why = why.child(format!("{}.", shortened(&seen(it), LONGEST_REASON)));
                ("Cannot be used".to_owned(), vec![why])
            }
        };
        let removing = list.removing.as_ref().filter(|it| it.0 == *id);
        let removing =
            removing.map(|(_, is_long)| if *is_long { ASKING } else { "Removing it..." });
        let problem = list.problem.as_ref().filter(|it| it.0 == *id);
        let problem = problem.map(|(_, why)| {
            div()
                .debug_selector(move || format!("{drawn}s-problem"))
                .w_full()
                .text_color(colors.notification_error)
                .child(why.clone())
        });
        // In a window of another machine that path would be looked for there.
        let is_here = |it: &Workspace| it.machine_name().is_none();
        let is_here = self.workspace.read_with(cx, |it, _| is_here(it));
        // The row would take the keyboard back from what these open.
        let press = |what: &'static str, label: &'static str, cx: &mut Context<Self>| {
            button(what, label, cx)
                .id((what, at))
                .debug_selector(move || format!("{drawn}-{at}-{what}"))
        };
        let open = (!has_form && is_here.unwrap_or(false) && !id.is_empty()).then(|| {
            let id = id.clone();
            let open = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                let sessions = cx.try_global::<SessionStore>();
                if let Some(file) = sessions.map(|it| S::of(&it.0).file(&id)) {
                    let open = |it: &mut Workspace, cx: &mut Context<_>| {
                        it.open_file(file, window, cx);
                    };
                    let _ = this.workspace.update(cx, open);
                }
            };
            let button = press("open", "Open File", cx);
            button.on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                open(this, window, cx);
            }))
        });
        let edit = has_form.then(|| {
            let button = press("edit", "Edit", cx);
            button.on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                S::list_mut(this).chosen = at;
                S::edit(this, at, window, cx);
            }))
        });
        let remove = (!id.is_empty() && list.removing.is_none()).then(|| {
            let button = press("remove", "Remove...", cx);
            button.on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                S::list_mut(this).chosen = at;
                this.ask_to_remove_kept::<S>(at, window, cx);
            }))
        });
        let buttons = div().flex().flex_none().ml_auto().gap_2();
        let buttons = buttons.children(edit).children(open).children(remove);
        // The buttons go under the name where there is no room for both.
        let head = div().flex().flex_wrap().items_center().w_full().gap_2();
        let name = div()
            .flex_1()
            .flex_basis(px(200.0))
            .min_w_0()
            .font_weight(FontWeight::SEMIBOLD)
            .child(name);
        xm_theme::popup_row(is_chosen, cx)
            .id((drawn, at))
            .debug_selector(move || format!("{drawn}-{at}"))
            .flex_none()
            .flex_col()
            .items_start()
            .whitespace_normal()
            .cursor_default()
            .py(px(6.0))
            .child(head.child(name).child(buttons))
            .children(words)
            .children(removing.map(|it| {
                small(cx)
                    .debug_selector(move || format!("{drawn}-wait"))
                    .child(it)
            }))
            .children(problem)
            .on_click(cx.listener(move |this, _, window, cx| {
                let list = S::list_mut(this);
                list.chosen = at;
                list.focus.focus(window);
                cx.notify();
            }))
    }

    /// A button over them, that shows when it has the keyboard.
    pub(super) fn with_keyboard(
        button: Stateful<Div>,
        focus: &FocusHandle,
        window: &Window,
        cx: &App,
    ) -> Stateful<Div> {
        let color = match focus.is_focused(window) {
            true => xm_theme::colors(cx).text,
            false => gpui::transparent_black(),
        };
        button.track_focus(focus).border_2().border_color(color)
    }

    /// The page, with `key` for its keys.
    pub(super) fn render_in_page<S: Listed, E: IntoElement>(
        &self,
        scroll: &ScrollHandle,
        all: Vec<E>,
        key: fn(&mut Self, &KeyDownEvent, &mut Window, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(S::DRAWN)
            .debug_selector(|| format!("{}s-page", S::DRAWN))
            .track_focus(&S::list(self).focus)
            .on_key_down(cx.listener(key))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .when(self.is_narrow, |page| {
                page.border_t_1()
                    .border_color(xm_theme::colors(cx).surface_border)
            })
            .px(px(24.0))
            .pt(px(if self.is_narrow { 14.0 } else { 4.0 }))
            .pb(px(24.0))
            .children(all)
            .into_any_element()
    }
}
