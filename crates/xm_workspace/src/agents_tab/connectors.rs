//! The page of the Agents tab with the user's connectors, which are servers of tools (MCP): all there
//! are, whichever agents have them, in place of the chosen agent. Up and down go through them, and
//! Escape closes the page.
//!
//! They are read again when the user comes back to the tab or to the window: a file that is wrong is
//! mended by hand, and another window or another xmide can change them.
//!
//! Nothing here says that one works: xmide starts none and asks none, the agents do.

use std::path::Path;

use gpui::{
    AnyElement, Context, Div, FocusHandle, FontWeight, KeyDownEvent, ScrollHandle, Stateful,
    Subscription, Task, Window, div, point, prelude::*, px,
};
use url::{Position, Url};
use xm_project::{Connector, KeptConnectors, Server};

use super::roles::next_row;
use super::{AgentsTab, button, column, small};
use crate::agents::shown_name;
use crate::shown_folder::{folder_name, seen, shortened};
use crate::{Agents, SessionStore, Workspace};

/// How wide the reason is at most why one cannot be used: it can quote a name in the file.
const LONGEST_REASON: usize = 600;

type Kept = (String, Result<Connector, String>);

pub(super) struct ConnectorsPart {
    pub focus: FocusHandle,
    pub is_open: bool,
    /// `None` until they were read.
    kept: Option<Vec<Kept>>,
    chosen: usize,
    scroll: ScrollHandle,
    _reading: Task<()>,
    _back: [Subscription; 2],
}

impl ConnectorsPart {
    /// `search` has the keyboard when the user comes back to the tab.
    pub fn new(search: &FocusHandle, window: &mut Window, cx: &mut Context<AgentsTab>) -> Self {
        let focus = cx.focus_handle();
        let back = [search, &focus].map(|it| {
            cx.on_focus_in(it, window, |this: &mut AgentsTab, _, cx| {
                this.read_connectors(cx);
            })
        });
        Self {
            focus,
            is_open: false,
            kept: None,
            chosen: 0,
            scroll: ScrollHandle::new(),
            _reading: Task::ready(()),
            _back: back,
        }
    }
}

/// What runs it, or whom it asks: without its arguments, which can be long.
fn what_it_is(server: &Server) -> String {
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

fn counts_in(folder: Option<&Path>) -> String {
    match folder {
        None => "In every folder".into(),
        Some(folder) => format!(
            "Only in {}, and not in folders inside it",
            folder_name(folder)
        ),
    }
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
                cx.notify();
            });
        });
    }

    /// The button that shows them. Not while there are none, as one is made by hand until
    /// TASK-182.5 has its form.
    pub(super) fn render_connectors_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let kept = self.connectors.kept.as_ref()?;
        let shown = button("agents-connectors", "Connectors", cx);
        let shown = shown.on_click(cx.listener(|this, _, window, cx| {
            this.open_connectors(window, cx);
        }));
        (!kept.is_empty() || self.connectors.is_open).then_some(shown)
    }

    pub(super) fn open_connectors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_leave(cx) {
            return;
        }
        self.drop_fields();
        (self.problem, self.import) = (None, None);
        self.connectors.is_open = true;
        self.connectors.focus.focus(window);
        self.read_connectors(cx);
    }

    pub(super) fn connectors_key(
        &mut self,
        event: &KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let part = &mut self.connectors;
        let count = part.kept.as_ref().map_or(0, Vec::len);
        let forward = match event.keystroke.key.as_str() {
            "down" => true,
            "up" => false,
            "escape" => {
                part.is_open = false;
                return cx.notify();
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

    fn render_connector(
        &self,
        at: usize,
        (id, its): &Kept,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = xm_theme::colors(cx);
        let part = &self.connectors;
        let is_chosen = at == part.chosen && part.focus.contains_focused(window, cx);
        let words = |text: String| small(cx).w_full().child(text);
        let (name, words) = match its {
            Ok(it) => {
                let agents = self.agents.read(cx);
                let all = [
                    what_it_is(&it.server),
                    counts_in(it.folder.as_deref()),
                    given_to(it, agents),
                ];
                (it.name.clone(), all.map(words).into())
            }
            Err(it) => {
                let why = div().w_full().text_color(colors.notification_error);
                (
                    "Cannot be used".to_owned(),
                    vec![why.child(format!("{}.", shortened(&seen(it), LONGEST_REASON)))],
                )
            }
        };
        // In a window of another machine that path would be looked for there.
        let is_here = |it: &Workspace| it.machine_name().is_none();
        let is_here = self.workspace.read_with(cx, |it, _| is_here(it));
        let open = (its.is_err() && is_here.unwrap_or(false)).then(|| {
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
        let head = div().flex().items_center().w_full().gap_2();
        let name = div()
            .flex_1()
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
            .child(head.child(name).children(open))
            .children(words)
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
            .child(div().flex().child(close));
        let none = match &part.kept {
            None => Some("Reading them..."),
            Some(kept) if kept.is_empty() => Some("There are none."),
            _ => None,
        };
        let none = none.map(|it| div().text_color(colors.text_muted).child(it));
        let kept = part.kept.iter().flatten().enumerate();
        let rows: Vec<_> = kept
            .map(|(at, its)| self.render_connector(at, its, window, cx))
            .collect();
        div()
            .id("agents-connectors-page")
            .debug_selector(|| "agents-connectors-page".into())
            .track_focus(&part.focus)
            .on_key_down(cx.listener(Self::connectors_key))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&part.scroll)
            .when(self.is_narrow, |page| {
                page.border_t_1().border_color(colors.surface_border)
            })
            .px(px(24.0))
            .pt(px(if self.is_narrow { 14.0 } else { 4.0 }))
            .pb(px(24.0))
            .child(head.pb(px(14.0)))
            .children(rows)
            .children(none)
            .into_any_element()
    }
}

#[cfg(all(test, unix))]
mod tests;
