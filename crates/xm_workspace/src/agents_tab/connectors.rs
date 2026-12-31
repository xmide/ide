//! The page of the Agents tab with the user's connectors, which are servers of tools (MCP): all there
//! are, whichever agents have them, as `agents_tab/kept_list.rs` shows them. The form of one is in
//! `connector_tab.rs`, and the page of a file that some are imported from in `connectors/import.rs`.
//!
//! Nothing here says that one works: xmide starts none and asks none, the agents do.
//!
//! The secrets of one that is removed go first, as only its file knows their names.

use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, Context, Div, FocusHandle, FontWeight, Global, KeyDownEvent, ScrollHandle,
    Stateful, Window, div, prelude::*, px,
};
use url::{Position, Url};
use xm_project::{Connector, KeptConnectors, Server};

use self::import::FromFile;
use super::kept_list::{Kept, KeptList, Listed};
use super::{AgentsTab, button, column, small};
use crate::agent_chat::{secret_names, secret_owner, secrets_saved_for};
use crate::agents::{DeclaredAgent, shown_name};
use crate::connector_tab::{and, has_form, held};
use crate::kept_secrets::{Store, in_words};
use crate::secrets::{SavedFor, SecretError, SecretOwner};
use crate::shown_folder::{folder_name, seen};
use crate::{Agents, Workspace};

mod import;

/// Set when the files of the connectors were changed from here: the pages read them again.
pub(crate) struct ConnectorsChanged;

impl Global for ConnectorsChanged {}

pub(super) struct ConnectorsPart {
    pub list: KeptList<KeptConnectors>,
    /// Of New Connector, and of Import from a File.
    buttons: [FocusHandle; 2],
    /// The file whose servers are shown in place of the list.
    from_file: Option<FromFile>,
    /// How many files were shown.
    files: usize,
}

impl ConnectorsPart {
    pub fn new(search: &FocusHandle, window: &mut Window, cx: &mut Context<AgentsTab>) -> Self {
        cx.observe_global::<ConnectorsChanged>(AgentsTab::read_kept::<KeptConnectors>)
            .detach();
        Self {
            list: KeptList::new(search, window, cx),
            buttons: [cx.focus_handle(), cx.focus_handle()],
            from_file: None,
            files: 0,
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

/// The agents it is given to, by the names of those there are, and those that are ticked and take none.
fn given_to(connector: &Connector, agents: &Agents) -> String {
    let its = agents
        .agents()
        .filter(|it| connector.is_for(&it.key.owner, &it.key.id));
    let (none, its): (Vec<_>, Vec<_>) = its.partition(|it| it.takes_connectors == Some(false));
    let names = |its: &[&DeclaredAgent]| {
        its.iter()
            .map(|it| shown_name(&it.name))
            .collect::<Vec<_>>()
    };
    let gone = match connector.agents.len() - its.len() - none.len() {
        0 => None,
        1 => Some("1 agent that xmide cannot find now".to_owned()),
        gone => Some(format!("{gone} agents that xmide cannot find now")),
    };
    let given = match (names(&its).join(", "), gone) {
        (names, None) if names.is_empty() => "Given to no agent".into(),
        (names, None) => format!("Given to {names}"),
        (names, Some(gone)) if names.is_empty() => format!("Given only to {gone}"),
        (names, Some(gone)) => format!("Given to {names}, and to {gone}"),
    };
    let which = match none.len() {
        0 => return given,
        1 => "takes",
        _ => "take",
    };
    let none = and(&names(&none));
    format!("{given}. Not to {none}, which {which} no connectors")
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

impl Store for KeptConnectors {
    type One = Connector;
    const CALLED: &'static str = "connector";

    fn of(sessions: &Path) -> Self {
        Self::new(sessions)
    }

    fn file(&self, id: &str) -> PathBuf {
        self.file(id)
    }

    fn all(&self) -> Vec<Kept<Self>> {
        self.all()
    }

    fn add(&self, one: &Connector) -> Result<String, String> {
        self.add(one)
    }

    fn write(&self, id: &str, was: &Connector, one: &Connector) -> Result<(), String> {
        self.write(id, was, one)
    }

    fn held(one: Connector, was: Option<&Connector>, changed: Vec<String>) -> Connector {
        held(one, was, changed)
    }

    fn remove(&self, id: &str, was: &Result<Connector, String>) -> Result<(), String> {
        self.remove_unchanged(id, was)
    }

    fn owner(id: &str) -> SecretOwner {
        secret_owner(id)
    }

    fn secrets(one: &Result<Connector, String>) -> Vec<String> {
        one.as_ref().map(secret_names).unwrap_or_default()
    }

    fn saved_for(one: &Connector) -> SavedFor {
        secrets_saved_for(one)
    }

    fn not_deleted(left: Vec<(String, SecretError)>) -> String {
        not_deleted(left)
    }

    fn are_gone(names: &[String]) -> String {
        let names = in_words(names);
        format!("These secrets of it are gone from the system's keychain already: {names}.")
    }

    fn tell_changed(cx: &mut App) {
        cx.set_global(ConnectorsChanged);
    }
}

impl Listed for KeptConnectors {
    const DRAWN: &'static str = "agents-connector";

    fn list(tab: &AgentsTab) -> &KeptList<Self> {
        &tab.connectors.list
    }

    fn list_mut(tab: &mut AgentsTab) -> &mut KeptList<Self> {
        &mut tab.connectors.list
    }

    fn learnt(tab: &mut AgentsTab, cx: &mut Context<AgentsTab>) {
        tab.look_for_programs(cx);
    }

    fn edit(tab: &mut AgentsTab, at: usize, window: &mut Window, cx: &mut Context<AgentsTab>) {
        let kept = Self::list(tab).kept.as_ref().and_then(|it| it.get(at));
        if let Some((id, Ok(connector))) =
            kept.cloned().filter(|it| it.1.as_ref().is_ok_and(has_form))
        {
            let open = |it: &mut Workspace, cx: &mut Context<_>| {
                it.open_connector(Some((id, connector)), window, cx);
            };
            let _ = tab.workspace.update(cx, open);
        }
    }

    fn question(_: &AgentsTab, (id, its): &Kept<Self>, _: &App) -> (String, String) {
        match its {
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
                    seen(id)
                );
                ("Remove the file of this connector?".into(), detail)
            }
        }
    }
}

impl AgentsTab {
    pub(super) fn render_connectors_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let shown = button("agents-connectors", "Connectors", cx);
        shown.on_click(cx.listener(|this, _, window, cx| this.open_connectors(window, cx)))
    }

    pub(super) fn open_connectors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_list::<KeptConnectors>(window, cx);
        if self.connectors.list.is_open {
            self.connectors.from_file = None;
        }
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
        let buttons = self.connectors.buttons.clone();
        self.key_in_list::<KeptConnectors>(&buttons, event, window, cx);
    }

    fn render_connector(
        &self,
        at: usize,
        (_, its): &Kept<KeptConnectors>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let words = |text: String| small(cx).w_full().child(text);
        let said = its.as_ref().map(|it| {
            let all = [
                what_it_is(&it.server),
                counts_in(it.folder.as_deref()),
                given_to(it, self.agents.read(cx)),
            ];
            let half_saved = (!it.half_saved.is_empty()).then(|| {
                let warning = xm_theme::colors(cx).notification_warning;
                let half_saved = div().w_full().text_color(warning);
                half_saved
                    .debug_selector(move || format!("agents-connector-{at}-half-saved"))
                    .child(
                        "It is being saved, or a save of it did not end. No chat is given it \
                         until it is saved again.",
                    )
            });
            let all = all.map(words).into_iter().chain(half_saved);
            (it.name.clone(), all.collect())
        });
        let has_form = its.as_ref().is_ok_and(has_form);
        let said = said.unwrap_or_default();
        self.render_kept::<KeptConnectors>(at, said, has_form, window, cx)
    }

    pub(super) fn render_connectors(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = xm_theme::colors(cx);
        let part = &self.connectors;
        let close = button("agents-connectors-close", "Done", cx).on_click(cx.listener(
            |this, _, _, cx| {
                this.connectors.list.is_open = false;
                cx.notify();
            },
        ));
        if let Some(from) = &part.from_file {
            let shown = self.render_from_file(from, window, cx);
            return self.render_connectors_page(from.scroll(), shown, cx);
        }
        let import = button("agents-connector-import", "Import from a File...", cx);
        let import = Self::with_keyboard(import, &part.buttons[1], window, cx);
        let import = import.on_click(cx.listener(|this, _, window, cx| {
            this.ask_for_connectors(window, cx);
        }));
        let new = xm_theme::button(true, cx)
            .id("agents-connector-new")
            .debug_selector(|| "agents-connector-new".into());
        let new = Self::with_keyboard(new, &part.buttons[0], window, cx)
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
        let none = match &part.list.kept {
            None => Some("Reading them..."),
            Some(kept) if kept.is_empty() => Some("You have none yet."),
            _ => None,
        };
        let none = none.map(|it| {
            let none = div().debug_selector(|| "agents-connectors-none".into());
            none.text_color(colors.text_muted).child(it)
        });
        let kept = part.list.kept.iter().flatten().enumerate();
        let rows: Vec<_> = kept
            .map(|(at, its)| self.render_connector(at, its, window, cx))
            .collect();
        let head = head.pb(px(14.0)).into_any_element();
        let rows = rows.into_iter().map(IntoElement::into_any_element);
        let none = none.map(IntoElement::into_any_element);
        let all: Vec<_> = [head].into_iter().chain(rows).chain(none).collect();
        self.render_connectors_page(&part.list.scroll, all, cx)
    }

    fn render_connectors_page<E: IntoElement>(
        &self,
        scroll: &ScrollHandle,
        all: Vec<E>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_in_page::<KeptConnectors, _>(scroll, all, Self::connectors_key, cx)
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
