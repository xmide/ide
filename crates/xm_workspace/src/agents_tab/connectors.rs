//! The page of the Agents tab with the user's connectors, which are servers of tools (MCP): all there
//! are, whichever agents have them, in place of the chosen agent. Up and down go through them,
//! Enter opens the form of one (`connector_tab.rs`), Backspace removes it
//! after a question, and Escape closes the page. Tab goes to New Connector, to Import from a File and
//! back. The page of that file is in `connectors/import.rs`.
//!
//! They are read again when the user comes back to the tab or to the window: a file that is wrong is
//! mended by hand, and another window or another xmide can change them.
//!
//! Nothing here says that one works: xmide starts none and asks none, the agents do.
//!
//! One is removed with its secrets, and those go first: only its file knows their names. If the
//! system does not take one away the file stays, to try again.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use gpui::{
    AnyElement, AsyncApp, Context, Div, FocusHandle, FontWeight, Global, KeyDownEvent, PromptLevel,
    ScrollHandle, Stateful, Subscription, Task, Window, div, point, prelude::*, px,
};
use url::{Position, Url};
use xm_project::{Connector, KeptConnectors, Server};

use self::import::FromFile;
use super::roles::next_row;
use super::{AgentsTab, button, column, small};
use crate::agent_chat::{secret_names, secret_owner};
use crate::agents::shown_name;
use crate::connector_tab::has_form;
use crate::secrets::{SecretError, Secrets};
use crate::shown_folder::{folder_name, seen, shortened};
use crate::{Agents, SessionStore, Workspace};

mod import;

/// How wide the reason is at most why one cannot be used, and the names of its secrets: they are as
/// the file has them.
const LONGEST_REASON: usize = 600;

/// How long the system may take before it is said that it can be asking the user something.
pub(crate) const MOMENT: Duration = Duration::from_secs(1);

pub(crate) const ASKING: &str = "Waiting for the system's keychain. It may be asking you, in a window of its \
                      own.";

/// Set when the files of the connectors were changed from here: the pages read them again.
pub(crate) struct ConnectorsChanged;

impl Global for ConnectorsChanged {}

pub(super) type Kept = (String, Result<Connector, String>);

static CHANGING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Had while a connector is saved or removed, by one window at a time: the keychain can take minutes, and
/// another save in between would say that its secrets are right when some are not yet.
pub(crate) struct Changing(String);

impl Changing {
    /// # Errors
    /// That another has it, for the user.
    pub fn of(id: &str) -> Result<Self, String> {
        let mut all = CHANGING.lock().unwrap_or_else(PoisonError::into_inner);
        match all.insert(id.to_owned()) {
            true => Ok(Self(id.to_owned())),
            false => Err("it is being saved or removed in another window".into()),
        }
    }
}

impl Drop for Changing {
    fn drop(&mut self) {
        let mut all = CHANGING.lock().unwrap_or_else(PoisonError::into_inner);
        all.remove(&self.0);
    }
}

pub(super) struct ConnectorsPart {
    pub focus: FocusHandle,
    /// Of New Connector, and of Import from a File.
    buttons: [FocusHandle; 2],
    /// The file whose servers are shown in place of the list.
    from_file: Option<FromFile>,
    /// How many files were shown.
    files: usize,
    pub is_open: bool,
    /// `None` until they were read.
    pub(super) kept: Option<Vec<Kept>>,
    chosen: usize,
    /// The one that is being removed, and whether that takes long.
    removing: Option<(String, bool)>,
    /// Which one was not removed, and why.
    problem: Option<(String, String)>,
    scroll: ScrollHandle,
    _reading: Task<()>,
    _back: [Subscription; 2],
}

impl ConnectorsPart {
    /// `search` has the keyboard when the user comes back to the tab.
    pub fn new(search: &FocusHandle, window: &mut Window, cx: &mut Context<AgentsTab>) -> Self {
        cx.observe_global::<ConnectorsChanged>(AgentsTab::read_connectors)
            .detach();
        let focus = cx.focus_handle();
        let back = [search, &focus].map(|it| {
            cx.on_focus_in(it, window, |this: &mut AgentsTab, _, cx| {
                this.read_connectors(cx);
            })
        });
        Self {
            focus,
            buttons: [cx.focus_handle(), cx.focus_handle()],
            from_file: None,
            files: 0,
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
}

/// What runs it, or whom it asks: without its arguments, which can be long.
pub(super) fn what_it_is(server: &Server) -> String {
    match server {
        Server::Program { command, .. } => format!("Program: {}", folder_name(command)),
        Server::Http(address) | Server::Sse(address) => {
            match (&address.url, &address.url_in_keychain) {
                (Some(url), _) => {
                    // Not its path, which can have a key.
                    let url = Url::parse(url).ok();
                    let host = url.as_ref();
                    let host = host.map(|it| &it[Position::BeforeHost..Position::AfterPort]);
                    format!("Address: {}", host.unwrap_or_default())
                }
                (None, word) => {
                    let word = word.as_deref().filter(|it| !it.is_empty());
                    let word = word.map(|it| format!(" ({it})")).unwrap_or_default();
                    format!("Address: in the system's keychain{word}")
                }
            }
        }
    }
}

/// The agents it is given to, by the names of those there are.
fn given_to(connector: &Connector, agents: &Agents) -> String {
    let its = agents
        .agents()
        .filter(|it| connector.is_for(&it.key.owner, &it.key.id));
    let names: Vec<_> = its.map(|it| shown_name(&it.name)).collect();
    let gone = match connector.agents.len() - names.len() {
        0 => None,
        1 => Some("1 agent that xmide cannot find now".to_owned()),
        gone => Some(format!("{gone} agents that xmide cannot find now")),
    };
    match (names.join(", "), gone) {
        (names, None) if names.is_empty() => "Given to no agent".into(),
        (names, None) => format!("Given to {names}"),
        (names, Some(gone)) if names.is_empty() => format!("Given only to {gone}"),
        (names, Some(gone)) => format!("Given to {names}, and to {gone}"),
    }
}

pub(super) fn counts_in(folder: Option<&Path>) -> String {
    match folder {
        None => "In every folder".into(),
        Some(folder) => format!(
            "Only in {}, and not in folders inside it",
            folder_name(folder)
        ),
    }
}

pub(crate) fn in_words(names: &[String]) -> String {
    shortened(&seen(&names.join(", ")), LONGEST_REASON)
}

/// Which secrets are still there, and why.
fn not_deleted(left: Vec<(String, SecretError)>) -> String {
    let why = left.first().map(|(_, why)| why.to_string());
    let names: Vec<_> = left.into_iter().map(|(name, _)| name).collect();
    let its = match names.len() {
        1 => format!("the secret {} is", in_words(&names)),
        _ => format!("these secrets {} are", in_words(&names)),
    };
    format!(
        "Not removed: {its} still in the system's keychain. {} Remove it again to try once more. \
         Until then it can lack its other secrets, and is then left out of chats.",
        why.unwrap_or_default()
    )
}

/// Takes away the secrets of a connector, and then its file. Neither if it is not what it `was`: there
/// could be a secret in it that nobody would know of any more. As the system can take long, that is
/// looked at again before the file goes.
async fn remove(
    kept: KeptConnectors,
    id: String,
    was: Result<Connector, String>,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    let _alone = Changing::of(&id).map_err(|why| format!("Not removed: {why}."))?;
    let (files, its, before) = (kept.clone(), id.clone(), was.clone());
    let is_another = cx.background_spawn(async move { files.is_another(&its, &before) });
    if is_another.await {
        return Err("Not removed: it was changed meanwhile. Look at it again.".into());
    }
    let names = was.as_ref().map(secret_names).unwrap_or_default();
    if !names.is_empty() {
        let deleted = cx.update(|cx| Secrets::delete(&secret_owner(&id), names.clone(), cx));
        let deleted = deleted.map_err(|_| String::new())?;
        deleted.await.map_err(not_deleted)?;
    }
    let removed = cx.background_spawn(async move { kept.remove_unchanged(&id, &was) });
    let removed = removed.await;
    removed.map_err(|why| match names.is_empty() {
        true => format!("Not removed: {why}."),
        false => format!(
            "Not removed: {why}. These secrets of it are gone from the system's keychain already: {}.",
            in_words(&names)
        ),
    })
}

impl AgentsTab {
    pub(super) fn read_connectors(&mut self, cx: &mut Context<Self>) {
        let Some(sessions) = cx.try_global::<SessionStore>() else {
            return;
        };
        let kept = KeptConnectors::new(&sessions.0);
        let read = cx.background_spawn(async move { kept.all() });
        self.connectors._reading = cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                let part = &mut this.connectors;
                // The same one stays chosen, or else the one that took its place.
                let its = part.kept.as_ref().and_then(|it| it.get(part.chosen));
                let its = its.and_then(|its| read.iter().position(|it| it.0 == its.0));
                part.chosen = its.unwrap_or(part.chosen.min(read.len().saturating_sub(1)));
                part.kept = Some(read);
                this.look_for_programs(cx);
                cx.notify();
            });
        });
    }

    pub(super) fn render_connectors_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let shown = button("agents-connectors", "Connectors", cx);
        shown.on_click(cx.listener(|this, _, window, cx| this.open_connectors(window, cx)))
    }

    pub(super) fn open_connectors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_leave(cx) {
            return;
        }
        self.drop_fields();
        (self.problem, self.import) = (None, None);
        (self.connectors.is_open, self.connectors.problem) = (true, None);
        self.connectors.from_file = None;
        self.connectors.focus.focus(window);
        self.read_connectors(cx);
    }

    pub(super) fn connectors_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.connectors.from_file.is_some() {
            return self.key_in_file(event, window, cx);
        }
        let (key, modifiers) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        let part = &mut self.connectors;
        let [new, import] = &part.buttons;
        let stops = [&part.focus, new, import];
        let at = stops.iter().position(|it| it.is_focused(window));
        let at = at.unwrap_or(0);
        if key == "tab" && !modifiers.control && !modifiers.alt && !modifiers.platform {
            let step = if modifiers.shift { 2 } else { 1 };
            let next = (at + step) % 3;
            stops[next].focus(window);
            if next > 0 {
                // The buttons are over the first.
                part.scroll.set_offset(point(px(0.0), px(0.0)));
            }
            cx.stop_propagation();
            return cx.notify();
        }
        if modifiers.modified() || (at > 0 && key != "escape") {
            return;
        }
        let count = part.kept.as_ref().map_or(0, Vec::len);
        let forward = match key {
            "down" => true,
            "up" => false,
            "escape" => {
                part.is_open = false;
                return cx.notify();
            }
            "enter" if !event.is_held => {
                let at = part.chosen;
                return self.edit_connector(at, window, cx);
            }
            "backspace" | "delete" if !event.is_held => {
                let at = part.chosen;
                return self.ask_to_remove_connector(at, window, cx);
            }
            _ => return,
        };
        if let Some(next) = next_row(count, part.chosen, forward, |_| true) {
            part.chosen = next;
            // After the words over them.
            part.scroll.scroll_to_item(next + 1);
            cx.notify();
        } else if !forward {
            part.scroll.set_offset(point(px(0.0), px(0.0)));
            cx.notify();
        }
    }

    fn edit_connector(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let kept = self.connectors.kept.as_ref().and_then(|it| it.get(at));
        if let Some((id, Ok(connector))) =
            kept.cloned().filter(|it| it.1.as_ref().is_ok_and(has_form))
        {
            let open = |it: &mut Workspace, cx: &mut Context<_>| {
                it.open_connector(Some((id, connector)), window, cx);
            };
            let _ = self.workspace.update(cx, open);
        }
    }

    fn ask_to_remove_connector(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let kept = self.connectors.kept.as_ref().and_then(|it| it.get(at));
        let Some((id, its)) = kept.filter(|it| !it.0.is_empty()).cloned() else {
            return;
        };
        if self.connectors.removing.is_some() {
            return;
        }
        let (question, detail) = match &its {
            Ok(it) => {
                let secrets = match secret_names(it) {
                    names if names.is_empty() => String::new(),
                    names => format!(
                        "First its secrets are taken out of the system's keychain: {}. ",
                        in_words(&names)
                    ),
                };
                let detail = format!(
                    "{secrets}This cannot be undone. The program or the service itself stays as \
                     it is, and a chat that has the connector keeps it until it ends."
                );
                (format!("Remove the connector {}?", it.name), detail)
            }
            Err(_) => {
                let detail = format!(
                    "Its file cannot be used, so xmide does not know which secrets it has. If it has \
                     some, they stay in the system's keychain, with names that start with \
                     xmide://connector/{}: mend the file first to have them removed too. This cannot \
                     be undone.",
                    seen(&id)
                );
                ("Remove the file of this connector?".into(), detail)
            }
        };
        let buttons = &["Remove", "Cancel"];
        let answer = window.prompt(PromptLevel::Warning, &question, Some(&detail), buttons, cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| this.remove_connector(id, its, cx));
            }
        })
        .detach();
    }

    /// Takes its secrets away and then its file, also if the tab is closed meanwhile.
    fn remove_connector(
        &mut self,
        id: String,
        was: Result<Connector, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(sessions) = cx.try_global::<SessionStore>() else {
            return;
        };
        let kept = KeptConnectors::new(&sessions.0);
        self.connectors.removing = Some((id.clone(), false));
        let of = id.clone();
        self.connectors.problem = None;
        let (is_long, its) = (cx.background_executor().timer(MOMENT), id.clone());
        cx.spawn(async move |this, cx| {
            is_long.await;
            let _ = this.update(cx, |this, cx| {
                if let Some((id, is_long)) = &mut this.connectors.removing {
                    *is_long |= *id == its;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let removed = remove(kept, id, was, cx).await;
            let _ = this.update(cx, |this, cx| {
                let problem = removed.err().map(|why| (of, why));
                (this.connectors.removing, this.connectors.problem) = (None, problem);
                cx.notify();
            });
            let _ = cx.update(|cx| cx.set_global(ConnectorsChanged));
        })
        .detach();
        cx.notify();
    }

    fn render_connector(
        &self,
        at: usize,
        (id, its): &Kept,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = xm_theme::colors(cx);
        let part = &self.connectors;
        let is_chosen = at == part.chosen && part.focus.is_focused(window);
        let words = |text: String| small(cx).w_full().child(text);
        let (name, words) = match its {
            Ok(it) => {
                let agents = self.agents.read(cx);
                let all = [
                    what_it_is(&it.server),
                    counts_in(it.folder.as_deref()),
                    given_to(it, agents),
                ];
                let half_saved = (!it.half_saved.is_empty()).then(|| {
                    let half_saved = div().w_full().text_color(colors.notification_warning);
                    half_saved
                        .debug_selector(move || format!("agents-connector-{at}-half-saved"))
                        .child(
                            "It is being saved, or a save of it did not end. No chat is given it \
                             until it is saved again.",
                        )
                });
                let all = all.map(words).into_iter().chain(half_saved);
                (it.name.clone(), all.collect())
            }
            Err(it) => {
                let why = div().w_full().text_color(colors.notification_error);
                (
                    "Cannot be used".to_owned(),
                    vec![why.child(format!("{}.", shortened(&seen(it), LONGEST_REASON)))],
                )
            }
        };
        let removing = part.removing.as_ref().filter(|it| it.0 == *id);
        let removing =
            removing.map(|(_, is_long)| if *is_long { ASKING } else { "Removing it..." });
        let has_form = its.as_ref().is_ok_and(has_form);
        let problem = part.problem.as_ref().filter(|it| it.0 == *id);
        let problem = problem.map(|(_, why)| {
            div()
                .debug_selector(|| "agents-connectors-problem".into())
                .w_full()
                .text_color(colors.notification_error)
                .child(why.clone())
        });
        // In a window of another machine that path would be looked for there.
        let is_here = |it: &Workspace| it.machine_name().is_none();
        let is_here = self.workspace.read_with(cx, |it, _| is_here(it));
        let open = (!has_form && is_here.unwrap_or(false)).then(|| {
            let id = id.clone();
            let open = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                let sessions = cx.try_global::<SessionStore>();
                if let Some(file) = sessions.map(|it| KeptConnectors::new(&it.0).file(&id)) {
                    let open = |it: &mut Workspace, cx: &mut Context<_>| {
                        it.open_file(file, window, cx);
                    };
                    let _ = this.workspace.update(cx, open);
                }
            };
            button("agents-connector-open", "Open File", cx)
                .id(("agents-connector-open", at))
                .debug_selector(move || format!("agents-connector-{at}-open"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    // The row would take the keyboard back from the file.
                    cx.stop_propagation();
                    open(this, window, cx);
                }))
        });
        let open = open.filter(|_| !id.is_empty());
        let edit = has_form.then(|| {
            button("agents-connector-edit", "Edit", cx)
                .id(("agents-connector-edit", at))
                .debug_selector(move || format!("agents-connector-{at}-edit"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.connectors.chosen = at;
                    this.edit_connector(at, window, cx);
                }))
        });
        let remove = (!id.is_empty() && part.removing.is_none()).then(|| {
            button("agents-connector-remove", "Remove...", cx)
                .id(("agents-connector-remove", at))
                .debug_selector(move || format!("agents-connector-{at}-remove"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.connectors.chosen = at;
                    this.ask_to_remove_connector(at, window, cx);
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
            .id(("agents-connector", at))
            .debug_selector(move || format!("agents-connector-{at}"))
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
                    .debug_selector(|| "agents-connector-wait".into())
                    .child(it)
            }))
            .children(problem)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.connectors.chosen = at;
                this.connectors.focus.focus(window);
                cx.notify();
            }))
    }

    pub(super) fn render_connectors(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = xm_theme::colors(cx);
        let part = &self.connectors;
        let close = button("agents-connectors-close", "Done", cx).on_click(cx.listener(
            |this, _, _, cx| {
                this.connectors.is_open = false;
                cx.notify();
            },
        ));
        if let Some(from) = &part.from_file {
            let shown = self.render_from_file(from, window, cx);
            return self.render_in_page(from.scroll(), shown, cx);
        }
        let with_keyboard = |button: Stateful<Div>, focus: &FocusHandle| {
            let color = match focus.is_focused(window) {
                true => colors.text,
                false => gpui::transparent_black(),
            };
            button.track_focus(focus).border_2().border_color(color)
        };
        let import = button("agents-connector-import", "Import from a File...", cx);
        let import = with_keyboard(import, &part.buttons[1]);
        let import = import.on_click(cx.listener(|this, _, window, cx| {
            this.ask_for_connectors(window, cx);
        }));
        let new = xm_theme::button(true, cx)
            .id("agents-connector-new")
            .debug_selector(|| "agents-connector-new".into());
        let new = with_keyboard(new, &part.buttons[0])
            .on_click(cx.listener(|this, _, window, cx| {
                let open = |it: &mut Workspace, cx: &mut Context<_>| {
                    it.open_connector(None, window, cx);
                };
                let _ = this.workspace.update(cx, open);
            }))
            .child("New Connector");
        let title = div()
            .text_size(px(18.0))
            .font_weight(FontWeight::BOLD)
            .child("Connectors");
        let head = column(10.0)
            .child(title)
            .child(
                "A connector gives your agents the tools of another program or service, such as \
                 GitHub or a database. Elsewhere it is called an MCP server. You have it once here, for \
                 the agents that you choose.",
            )
            .child(small(cx).child(
                "Each agent also has a list of its own, which xmide does not read: what is in both \
                 can be there twice. A change here is for the chats started or opened from then on.",
            ))
            .child(div().flex().flex_wrap().gap_2().children([new, import, close]));
        let none = match &part.kept {
            None => Some("Reading them..."),
            Some(kept) if kept.is_empty() => Some("You have none yet."),
            _ => None,
        };
        let none = none.map(|it| {
            let none = div().debug_selector(|| "agents-connectors-none".into());
            none.text_color(colors.text_muted).child(it)
        });
        let kept = part.kept.iter().flatten().enumerate();
        let rows: Vec<_> = kept
            .map(|(at, its)| self.render_connector(at, its, window, cx))
            .collect();
        let head = head.pb(px(14.0)).into_any_element();
        let rows = rows.into_iter().map(IntoElement::into_any_element);
        let none = none.map(IntoElement::into_any_element);
        let all: Vec<_> = [head].into_iter().chain(rows).chain(none).collect();
        self.render_in_page(&part.scroll, all, cx)
    }

    fn render_in_page<E: IntoElement>(
        &self,
        scroll: &ScrollHandle,
        all: Vec<E>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id("agents-connectors-page")
            .debug_selector(|| "agents-connectors-page".into())
            .track_focus(&self.connectors.focus)
            .on_key_down(cx.listener(Self::connectors_key))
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

impl Workspace {
    /// Agents: Open Connectors. Goes to the Agents tab, and shows them there.
    pub fn open_connectors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_agents(window, cx);
        if let Some(tab) = self.agents_tab.as_ref().and_then(|it| it.upgrade()) {
            tab.update(cx, |tab, cx| tab.open_connectors(window, cx));
        }
    }
}

#[cfg(all(test, unix))]
pub(crate) mod tests;
