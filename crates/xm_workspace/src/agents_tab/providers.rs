//! The page of the Agents tab with the providers of models that the user has a key of (decision-150),
//! as `agents_tab/kept_list.rs` shows them: what each is called, whose key it is and which agents use
//! it. Which one an agent uses is kept with the agent, and only shown here. The form of one is in
//! `provider_tab.rs`.
//!
//! Nothing here says that a key works: xmide sends it to nobody but the agent.

use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, Context, Div, FocusHandle, FontWeight, Global, KeyDownEvent, Stateful, Window,
    div, prelude::*, px,
};
use url::{Position, Url};
use xm_project::{ApiKind, KeptProviders, ModelProvider};

use super::kept_list::{Kept, KeptList, Listed};
use super::{AgentsTab, button, column, small};
use crate::agent_chat::{KEY_SECRET, key_owner, key_saved_for};
use crate::agents::shown_name;
use crate::connector_tab::and;
use crate::kept_secrets::Store;
use crate::provider_tab::has_form;
use crate::secrets::{SavedFor, SecretError, SecretOwner};
use crate::shown_folder::seen;
use crate::{Agents, Workspace};

/// Set when the files of the providers were changed from here: the pages read them again.
pub(crate) struct ProvidersChanged;

impl Global for ProvidersChanged {}

pub(super) struct ProvidersPart {
    pub list: KeptList<KeptProviders>,
    /// Of New Provider.
    new: FocusHandle,
}

impl ProvidersPart {
    pub fn new(search: &FocusHandle, window: &mut Window, cx: &mut Context<AgentsTab>) -> Self {
        cx.observe_global::<ProvidersChanged>(AgentsTab::read_kept::<KeptProviders>)
            .detach();
        Self {
            list: KeptList::new(search, window, cx),
            new: cx.focus_handle(),
        }
    }
}

/// Whose this interface is, and where that service has it.
pub(crate) fn official(kind: ApiKind) -> (&'static str, &'static str) {
    match kind {
        ApiKind::Anthropic => ("Anthropic", "api.anthropic.com"),
        ApiKind::OpenaiResponses | ApiKind::OpenaiChat => ("OpenAI", "api.openai.com"),
    }
}

/// Who gets what is sent to `address`, with the port if it says one.
pub(crate) fn host_of(address: &str) -> Option<String> {
    let url = Url::parse(address).ok()?;
    Some(url[Position::BeforeHost..Position::AfterPort].to_owned())
}

/// Whose the interface at `address` is, and where that is.
pub(crate) fn what_it_is((kind, address): (&ApiKind, &String)) -> String {
    let ((whose, own), host) = (official(*kind), host_of(address).unwrap_or_default());
    let older = match kind {
        ApiKind::OpenaiChat => ", the older interface, which no agent takes from xmide",
        _ => "",
    };
    match host == own {
        true => format!("{whose}{older}, at {host}"),
        false => {
            format!("An address of your own for agents that work with {whose}{older}, at {host}")
        }
    }
}

/// The agents that the user chose the provider `id` for, by their names.
pub(crate) fn used_by(id: &str, agents: &Agents) -> Vec<String> {
    let its = agents.agents();
    let its = its.filter(|it| agents.provider(&it.key) == Some(id));
    its.map(|it| shown_name(&it.name)).collect()
}

/// The same as the user reads it.
pub(crate) fn used_in_words(id: &str, agents: &Agents) -> String {
    let is_known = agents.is_all_known() && !agents.are_plugins_loading();
    match &used_by(id, agents)[..] {
        [] if is_known => "No agent uses it".into(),
        [] => "Which agents use it is not known yet".into(),
        all => format!("Used by {}", and(all)),
    }
}

/// What becomes of the new chats of an agent whose provider is gone.
const WITHOUT_IT: &str = "each says why, and offers the agent's own sign-in for that chat alone.";

impl Store for KeptProviders {
    type One = ModelProvider;
    const CALLED: &'static str = "provider";

    fn of(sessions: &Path) -> Self {
        Self::new(sessions)
    }

    fn file(&self, id: &str) -> PathBuf {
        self.file(id)
    }

    fn all(&self) -> Vec<Kept<Self>> {
        self.all()
    }

    fn add(&self, one: &ModelProvider) -> Result<String, String> {
        self.add(one)
    }

    fn write(&self, id: &str, was: &ModelProvider, one: &ModelProvider) -> Result<(), String> {
        self.write(id, was, one)
    }

    fn call(_: &str) -> String {
        "the key".into()
    }

    /// A key and an address that change together never go one without the other.
    fn held(one: ModelProvider, _: Option<&ModelProvider>, changed: Vec<String>) -> ModelProvider {
        ModelProvider {
            half_saved: !changed.is_empty(),
            ..one
        }
    }

    fn remove(&self, id: &str, was: &Result<ModelProvider, String>) -> Result<(), String> {
        self.remove(id, was)
    }

    fn owner(id: &str) -> SecretOwner {
        key_owner(id)
    }

    /// Always the one: a file that is wrong, or that somebody took the key out of by hand, does not
    /// say that there is none in the keychain.
    fn secrets(_: &Result<ModelProvider, String>) -> Vec<String> {
        vec![KEY_SECRET.into()]
    }

    fn saved_for(one: &ModelProvider) -> SavedFor {
        key_saved_for(one)
    }

    fn not_deleted(left: Vec<(String, SecretError)>) -> String {
        let why = left.first().map(|(_, why)| why.to_string());
        format!(
            "Not removed: the key is still in the system's keychain. {} Remove it again to try once \
             more.",
            why.unwrap_or_default()
        )
    }

    fn are_gone(_: &[String]) -> String {
        "Its key is gone from the system's keychain already.".into()
    }

    fn tell_changed(cx: &mut App) {
        cx.set_global(ProvidersChanged);
    }
}

impl Listed for KeptProviders {
    const DRAWN: &'static str = "agents-provider";

    fn list(tab: &AgentsTab) -> &KeptList<Self> {
        &tab.providers.list
    }

    fn list_mut(tab: &mut AgentsTab) -> &mut KeptList<Self> {
        &mut tab.providers.list
    }

    fn learnt(tab: &mut AgentsTab, cx: &mut Context<AgentsTab>) {
        tab.read_choice(cx);
    }

    fn edit(tab: &mut AgentsTab, at: usize, window: &mut Window, cx: &mut Context<AgentsTab>) {
        let kept = Self::list(tab).kept.as_ref().and_then(|it| it.get(at));
        if let Some((id, Ok(it))) = kept.cloned().filter(|it| it.1.as_ref().is_ok_and(has_form)) {
            let open = |workspace: &mut Workspace, cx: &mut Context<_>| {
                workspace.open_provider(Some((id, it)), window, cx);
            };
            let _ = tab.workspace.update(cx, open);
        }
    }

    fn question(tab: &AgentsTab, (id, its): &Kept<Self>, cx: &App) -> (String, String) {
        let question = match its {
            Ok(it) => format!("Remove the provider {}?", seen(&it.name)),
            Err(_) => "Remove the file of this provider?".into(),
        };
        let key = match its.as_ref().is_ok_and(|it| it.key.is_some()) {
            true => "First its key is taken out of the system's keychain.",
            false => "If the system's keychain has a key of it, that is taken out first.",
        };
        let agents = tab.agents.read(cx);
        let mut used = format!(" {}.", used_in_words(id, agents));
        if !used_by(id, agents).is_empty() {
            used += &format!(" Their new chats do not start then: {WITHOUT_IT}");
        }
        let detail = format!(
            "{key} This cannot be undone. The key itself still works until you take it back where you \
             got it, and a chat that has it keeps it until it ends.{used}"
        );
        (question, detail)
    }
}

impl AgentsTab {
    pub(super) fn render_providers_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let shown = button("agents-providers", "Providers", cx);
        shown.on_click(cx.listener(|this, _, window, cx| {
            this.open_list::<KeptProviders>(window, cx);
        }))
    }

    pub(super) fn providers_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let new = self.providers.new.clone();
        self.key_in_list::<KeptProviders>(&[new], event, window, cx);
    }

    fn render_provider(
        &self,
        at: usize,
        (id, its): &Kept<KeptProviders>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let said = its.as_ref().map(|it| {
            let agents = used_in_words(id, self.agents.read(cx));
            let no_key = it.key.is_none().then(|| {
                "It has no key, and xmide cannot give an agent one like that yet".to_owned()
            });
            let half_saved = it.half_saved.then(|| {
                let half_saved = div().w_full();
                half_saved
                    .debug_selector(move || format!("agents-provider-{at}-half-saved"))
                    .text_color(xm_theme::colors(cx).notification_warning)
                    .child(
                        "It is being saved, or a save of it did not end. No agent is given it \
                         until it is saved again.",
                    )
            });
            let all = it.ways.iter().map(what_it_is).chain(no_key).chain([agents]);
            let words = all.map(|text| small(cx).w_full().child(text));
            (seen(&it.name), words.chain(half_saved).collect())
        });
        let has_form = its.as_ref().is_ok_and(has_form);
        self.render_kept::<KeptProviders>(at, said.unwrap_or_default(), has_form, window, cx)
    }

    /// That agents have a provider which is not there, as when it was removed.
    fn render_without_provider(&self, cx: &App) -> Option<Div> {
        let kept = self.providers.list.kept.as_ref()?;
        // The folder cannot be read, which its row says: they can all be there.
        if kept.iter().any(|it| it.0.is_empty()) {
            return None;
        }
        let agents = self.agents.read(cx);
        let is_gone = |id: &str| !kept.iter().any(|it| it.0 == id);
        let its = agents.agents();
        let its = its.filter(|it| agents.provider(&it.key).is_some_and(is_gone));
        let its: Vec<_> = its.map(|it| shown_name(&it.name)).collect();
        let which = match &its[..] {
            [] => return None,
            [one] => format!("{one} is to use a provider that was removed. Its"),
            all => format!("{} are to use providers that were removed. Their", and(all)),
        };
        let warning = div()
            .debug_selector(|| "agents-providers-gone".into())
            .pt(px(10.0))
            .text_color(xm_theme::colors(cx).notification_warning);
        Some(warning.child(format!("{which} new chats do not start: {WITHOUT_IT}")))
    }

    pub(super) fn render_providers(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let list = &self.providers.list;
        let close =
            button("agents-providers-close", "Done", cx).on_click(cx.listener(|this, _, _, cx| {
                this.providers.list.is_open = false;
                cx.notify();
            }));
        let new = xm_theme::button(true, cx)
            .id("agents-provider-new")
            .debug_selector(|| "agents-provider-new".into())
            .child("New Provider");
        let new = Self::with_keyboard(new, &self.providers.new, window, cx);
        let new = new.on_click(cx.listener(|this, _, window, cx| {
            let open = |it: &mut Workspace, cx: &mut Context<_>| {
                it.open_provider(None, window, cx);
            };
            let _ = this.workspace.update(cx, open);
        }));
        let title = div()
            .text_size(px(18.0))
            .font_weight(FontWeight::BOLD)
            .child("Model Providers");
        let head = column(10.0)
            .child(title)
            .child(
                "A key of Anthropic or OpenAI, or of a gateway or server of your own, for agents to \
                 use in place of their own sign-in. Its owner pays for each use, whatever \
                 subscription there is.",
            )
            .child(small(cx).child(
                "You choose one on the page of each agent, under Who Pays. An agent that you choose \
                 none for goes on with its own sign-in. The keys are in the \
                 system's keychain and are not shown again. xmide does not try whether one works.",
            ))
            .child(div().flex().flex_wrap().gap_2().children([new, close]));
        let none = match &list.kept {
            None => Some("Reading them..."),
            Some(kept) if kept.is_empty() => Some("You have none yet."),
            _ => None,
        };
        let none = none.map(|it| {
            let none = div().debug_selector(|| "agents-providers-none".into());
            let none = none.text_color(xm_theme::colors(cx).text_muted);
            none.child(it).into_any_element()
        });
        let kept = list.kept.iter().flatten().enumerate();
        let rows: Vec<_> = kept
            .map(|(at, its)| self.render_provider(at, its, window, cx))
            .map(IntoElement::into_any_element)
            .collect();
        let gone = self.render_without_provider(cx);
        let gone = gone.map(IntoElement::into_any_element);
        let head = head.pb(px(14.0)).into_any_element();
        let all = [head].into_iter().chain(rows).chain(none).chain(gone);
        let all: Vec<_> = all.collect();
        self.render_in_page::<KeptProviders, _>(&list.scroll, all, Self::providers_key, cx)
    }
}

impl Workspace {
    /// Agents: Open Model Providers. Goes to the Agents tab, and shows them there.
    pub fn open_providers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_agents(window, cx);
        if let Some(tab) = self.agents_tab.as_ref().and_then(|it| it.upgrade()) {
            tab.update(cx, |tab, cx| tab.open_list::<KeptProviders>(window, cx));
        }
    }
}

#[cfg(all(test, unix))]
pub(crate) mod tests;
