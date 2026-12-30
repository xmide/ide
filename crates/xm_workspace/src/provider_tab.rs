//! The form of a provider of models that the user has a key of (decision-150), in a tab of its own: a
//! new one, or one that is there. The list of them is in `agents_tab/providers.rs`; how it is saved
//! and gone through in `kept_form.rs`.
//!
//! The address is that of Anthropic or OpenAI, or one of the user's own: the gateway of a firm, or a
//! server on this computer, with one for each interface that it has. The key goes with it: whoever
//! changes the address types the key again, or the old one would go to the new address.
//!
//! The key is typed as dots and never shown again: it is replaced, or goes with the provider. xmide
//! sends it to nobody but the agent, so nothing here says that it works. Which agents use it is only
//! shown: that is chosen where the agent is.

use std::collections::BTreeMap;

use gpui::{
    App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable, Subscription, WeakEntity,
    Window, div, prelude::*, px,
};
use xm_editor::{Editor, EditorEvent};
use xm_project::{ApiKind, KeptProviders, KeySent, ModelProvider};

use crate::agent_chat::{KEY_SECRET, NO_KEY_AND_FAR, check_key, offered};
use crate::agent_messages::words;
use crate::agents::shown_name;
use crate::agents_tab::providers::{
    ProvidersChanged, host_of, official, used_in_words, what_it_is,
};
use crate::agents_tab::{column, section, small};
use crate::connector_tab::and;
use crate::kept_form::{KeptForm, Sheet};
use crate::kept_secrets::Kept;
use crate::secret_field::{KEPT, REPLACED, SecretField, SecretTyped};
use crate::secrets::Secret;
use crate::{Agents, Workspace};

/// Those that the user can have a key of: what is read for each, its interface, its address as the
/// agents want it, and how it wants the key.
const SERVICES: [(&str, ApiKind, &str, KeySent); 2] = [
    (
        "Anthropic",
        ApiKind::Anthropic,
        "https://api.anthropic.com",
        KeySent::XApiKey,
    ),
    (
        "OpenAI",
        ApiKind::OpenaiResponses,
        "https://api.openai.com/v1",
        KeySent::Bearer,
    ),
];

/// The addresses of one's own: for which interface, what is read over the field, and what is in it
/// while it is empty.
const OWN: [(ApiKind, &str, &str); 3] = [
    (
        ApiKind::Anthropic,
        "For agents that work with Anthropic, as Claude",
        "https://gateway.example",
    ),
    (
        ApiKind::OpenaiResponses,
        "For agents that work with OpenAI, as Codex",
        "https://gateway.example/v1",
    ),
    (
        ApiKind::OpenaiChat,
        "For agents that work with its older interface (Chat Completions)",
        "https://gateway.example/v1",
    ),
];

/// What to know of an address that is not of the service whose interface it has.
fn of_somebody_else((kind, address): (&ApiKind, &String), has_key: bool) -> Option<String> {
    let ((whose, own), host) = (official(*kind), host_of(address)?);
    // Its letters can look like those of another name, and are not shown as they are.
    let looks = match host.split('.').any(|it| it.starts_with("xn--")) {
        true => " Its name has letters that can be taken for others.",
        false => "",
    };
    let here = match address.get(..5) {
        Some(it) if it.eq_ignore_ascii_case("http:") => {
            " On this computer that is any program that got there first."
        }
        _ => "",
    };
    if !has_key {
        return Some(format!(
            "Any program on this computer can answer at {host}, and gets all that you and the agent \
             write. xmide does not know which one does."
        ));
    }
    (host != own).then(|| {
        format!(
            "This is not the address of {whose}, which is {own}. Whoever answers at {host} gets your key, and \
             all that you and the agent write.{looks}{here} If you do not know who that is, type no key here."
        )
    })
}

/// What is written in the form, but for the key.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Typed {
    name: String,
    /// None at first of a new one, or a key would go where it is not of.
    whose: Option<Whose>,
    model: String,
}

/// What can be typed, but for the key.
#[derive(Clone, Copy)]
enum Field {
    Name,
    /// Which of [`OWN`].
    Address(usize),
    Model,
}

#[derive(Clone, PartialEq, Eq)]
enum Whose {
    /// Which of [`SERVICES`].
    Service(usize),
    /// At the addresses in the fields, as many as [`OWN`], and how the key is sent there, if there is
    /// one.
    Own([String; OWN.len()], Option<KeySent>),
}

impl Whose {
    fn of(one: &ModelProvider) -> Self {
        let is_it = |(_, kind, address, sent): &(_, _, &str, _)| {
            let ways = [(*kind, (*address).to_owned())];
            one.ways == ways.into() && one.key == Some(*sent)
        };
        SERVICES.iter().position(is_it).map_or_else(
            || {
                let its =
                    |(kind, ..): (ApiKind, _, _)| one.ways.get(&kind).cloned().unwrap_or_default();
                Self::Own(OWN.map(its), one.key)
            },
            Self::Service,
        )
    }

    fn ways(&self) -> BTreeMap<ApiKind, String> {
        match self {
            Self::Service(nth) => [(SERVICES[*nth].1, SERVICES[*nth].2.to_owned())].into(),
            Self::Own(all, _) => {
                let all = OWN.iter().zip(all).map(|(it, typed)| (it.0, typed.trim()));
                let all = all.filter(|it| !it.1.is_empty());
                all.map(|(kind, typed)| (kind, typed.to_owned())).collect()
            }
        }
    }

    fn sent(&self) -> Option<KeySent> {
        match self {
            Self::Service(nth) => Some(SERVICES[*nth].3),
            Self::Own(_, sent) => *sent,
        }
    }
}

pub(crate) struct ProviderTab {
    sheet: Sheet<KeptProviders>,
    agents: Entity<Agents>,
    typed: Typed,
    given: Typed,
    name: Entity<Editor>,
    /// As many as [`OWN`].
    addresses: [Entity<Editor>; OWN.len()],
    model: Entity<Editor>,
    /// Where the key is typed: of a new one, or in place of the one that is kept.
    key: Option<Entity<SecretField>>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for ProviderTab {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.sheet.focus.clone()
    }
}

impl ProviderTab {
    fn new(
        workspace: WeakEntity<Workspace>,
        kept: Option<Kept<KeptProviders>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let agents = Agents::global(cx);
        let mut subscriptions = vec![
            cx.observe(&agents, |_, _, cx| cx.notify()),
            cx.observe_global::<ProvidersChanged>(<Self as KeptForm>::read),
        ];
        let mut field = |placeholder: &'static str, which: Field| {
            let editor = cx.new(|cx| {
                let mut editor = Editor::single_line(window, cx);
                editor.set_placeholder(placeholder);
                editor
            });
            subscriptions.push(
                cx.subscribe(&editor, move |this: &mut Self, editor, event, cx| {
                    if matches!(event, EditorEvent::Edited) {
                        let text = editor.read(cx).document().read(cx).buffer().text();
                        this.edited(which, text, cx);
                    }
                }),
            );
            editor
        };
        let name = field("Work", Field::Name);
        let addresses = std::array::from_fn(|nth| field(OWN[nth].2, Field::Address(nth)));
        let model = field("None", Field::Model);
        let typed = kept.as_ref().map(|it| Self::typed_of(&it.1));
        let mut this = Self {
            sheet: Sheet::new(workspace, kept, window, cx),
            agents,
            typed: Typed::default(),
            given: Typed::default(),
            name,
            addresses,
            model,
            key: None,
            _subscriptions: subscriptions,
        };
        this.show(typed.unwrap_or_default(), cx);
        this.read(cx);
        this
    }

    /// The field `which` has this `text` now.
    fn edited(&mut self, which: Field, text: String, cx: &mut Context<Self>) {
        match (which, &mut self.typed.whose) {
            (Field::Name, _) => self.typed.name = text,
            (Field::Model, _) => self.typed.model = text,
            (Field::Address(nth), Some(Whose::Own(all, _))) => all[nth] = text,
            _ => return,
        }
        self.ask_if_lacking(cx);
        self.changed(cx);
        self.name_tab(cx);
    }

    /// The addresses that it is to have.
    fn ways(&self) -> BTreeMap<ApiKind, String> {
        let whose = self.typed.whose.as_ref();
        whose.map_or_else(BTreeMap::new, Whose::ways)
    }

    /// Whether it is one on this computer that has no key.
    fn is_without(&self) -> bool {
        matches!(self.typed.whose, Some(Whose::Own(_, None)))
    }

    /// Has a field for the key if there is to be one, and none that counts.
    fn ask_if_lacking(&mut self, cx: &mut Context<Self>) {
        if self.is_without() {
            self.key = None;
        } else if self.key.is_none() && !self.has_key() {
            self.ask_for_key(cx);
        }
    }

    /// Whether the key that is kept is for other addresses than those.
    fn is_moved(&self) -> bool {
        let kept = self.sheet.kept.as_ref();
        kept.is_some_and(|it| it.1.ways != self.ways())
    }

    /// Has a field for the key.
    fn ask_for_key(&mut self, cx: &mut Context<Self>) -> &Entity<SecretField> {
        let field = cx.new(SecretField::new);
        let typed = |this: &mut Self, _, _: &SecretTyped, cx: &mut Context<Self>| this.changed(cx);
        cx.subscribe(&field, typed).detach();
        self.key.insert(field)
    }

    /// Whether there is a key of it that counts, as far as is known, and is for its addresses.
    fn has_key(&self) -> bool {
        let kept = self.sheet.kept.as_ref();
        kept.is_some_and(|it| !it.1.half_saved) && !self.is_moved()
    }

    /// The agents that it was chosen for, by their names: those that get it, and those that the user is
    /// to say yes for once more.
    fn users(&self, cx: &App) -> [Vec<String>; 2] {
        // It is given to nobody then, or is not what is here any more.
        let is_given = |it: &&Kept<KeptProviders>| !it.1.half_saved && self.sheet.news.is_none();
        let kept = self.sheet.kept.as_ref().filter(is_given);
        let Some((id, kept)) = kept else {
            return Default::default();
        };
        let agents = self.agents.read(cx);
        let its = agents.agents().map(|it| (&it.key, shown_name(&it.name)));
        let its = its.filter(|it| agents.provider(it.0) == Some(id));
        let (yes, no): (Vec<_>, Vec<_>) = its.partition(|it| {
            let now = offered(kept, agents.is_in_variables(it.0));
            let accepted = agents.accepted(it.0);
            now.is_ok_and(|now| accepted.is_some_and(|it| it.allows(&now)))
        });
        [yes, no].map(|all| all.into_iter().map(|it| it.1).collect())
    }

    fn render_name(&mut self, cx: &mut Context<Self>) -> Div {
        let stop = (self.name.focus_handle(cx), Some(0));
        self.sheet.draws.stops.push(stop);
        let field = xm_theme::field(cx).w_full();
        let field = field.debug_selector(|| "provider-name".into());
        let what = "What you call it. A chat says by this name all the time who is paid.";
        section("Name", what, cx).child(field.child(self.name.clone()))
    }

    /// Whose key it is. Of one that is kept it stays, but for the addresses of the user's own.
    fn render_service(&mut self, cx: &mut Context<Self>) -> Div {
        let is_own = matches!(self.typed.whose, Some(Whose::Own(..)));
        let title = match self.sheet.kept.is_some() && self.is_without() {
            true => "Where It Is",
            false => "Whose Key It Is",
        };
        if self.sheet.kept.is_some() {
            let what = match is_own {
                true if self.is_without() => {
                    "It is at an address on this computer and has no key. For one with a key, make a \
                     new provider."
                }
                true => {
                    "It is of an address of your own. If you change that, you type the key again."
                }
                false => "This stays what it is. For another address, make a new provider.",
            };
            let ways = self.ways();
            let ways = ways.iter().filter(|_| !is_own);
            let ways: Vec<_> = ways.map(|it| div().child(what_it_is(it))).collect();
            let page = section(title, what, cx).children(ways);
            return page.children(is_own.then(|| self.render_own(cx)));
        }
        let what = "An agent is given the key for this address and for no other. Not every agent \
                    takes keys of both, or any: who made it says which.";
        let all = ["Anthropic", "OpenAI", "Another Address"]
            .into_iter()
            .enumerate();
        let mut buttons = Vec::new();
        for (nth, label) in all {
            let whose = match nth {
                2 => Whose::Own(Default::default(), Some(KeySent::Bearer)),
                _ => Whose::Service(nth),
            };
            let is_it = match &self.typed.whose {
                Some(Whose::Service(its)) => *its == nth,
                Some(Whose::Own(..)) => nth == 2,
                None => false,
            };
            let id = format!("provider-service-{nth}");
            let how = (is_it, Some(1));
            buttons.push(self.press(&id, label, how, cx, move |this, _, cx| {
                if !this.sheet.is_busy && !is_it {
                    this.typed.whose = Some(whose.clone());
                    this.show_addresses(cx);
                    this.ask_if_lacking(cx);
                    this.changed(cx);
                }
            }));
        }
        let buttons = div().flex().flex_wrap().gap(px(6.0)).children(buttons);
        let page = section(title, what, cx).child(buttons);
        page.children(is_own.then(|| self.render_own(cx)))
    }

    /// The fields for the addresses of the user's own, and how the key is sent there.
    fn render_own(&mut self, cx: &mut Context<Self>) -> Div {
        let (ways, sent) = match &self.typed.whose {
            Some(whose) => (whose.ways(), whose.sent()),
            None => return div(),
        };
        let what = "The gateway of a firm, or a server on this computer: who runs it says the address. \
                    One is enough. An agent is given the one that it works with. It begins with \
                    https://, or with http:// on this computer.";
        let mut page = column(8.0).child(small(cx).child(what));
        for (nth, (kind, label, _)) in OWN.into_iter().enumerate() {
            let editor = self.addresses[nth].clone();
            self.sheet
                .draws
                .stops
                .push((editor.focus_handle(cx), Some(1)));
            let field = xm_theme::field(cx).w_full().child(editor);
            let field = field.debug_selector(move || format!("provider-address-{nth}"));
            let other = ways
                .get_key_value(&kind)
                .and_then(|it| of_somebody_else(it, sent.is_some()));
            let other = other.map(|it| Self::warning("provider-somebody-else", it, cx));
            page = page.child(column(4.0).child(label).child(field).children(other));
        }
        let all = [
            ("Authorization: Bearer", Some(KeySent::Bearer)),
            ("x-api-key", Some(KeySent::XApiKey)),
            ("No Key", None),
        ];
        // One that is kept has its key in the keychain, or none at all: that stays.
        let has_key = self.sheet.kept.as_ref().map(|it| it.1.key.is_some());
        let all = all
            .into_iter()
            .filter(|it| has_key.is_none_or(|has| it.1.is_some() == has));
        let mut buttons = Vec::new();
        for (label, how) in all {
            let id = format!("provider-sent-{label}");
            buttons.push(self.press(
                &id,
                label,
                (sent == how, Some(1)),
                cx,
                move |this, _, cx| {
                    let is_busy = this.sheet.is_busy;
                    if let Some(Whose::Own(_, sent)) =
                        this.typed.whose.as_mut().filter(|_| !is_busy)
                    {
                        *sent = how;
                        this.ask_if_lacking(cx);
                        this.changed(cx);
                    }
                },
            ));
        }
        let buttons = div().flex().flex_wrap().gap(px(6.0)).children(buttons);
        // By what the programs for Claude and Codex do (decision-150).
        let (title, on) = match sent {
            Some(_) => (
                "The key is sent as",
                "If the address sends the agent on to another one, a key that is sent as x-api-key can go \
                 along.",
            ),
            None => (
                "The key",
                "Only for an address on this computer. The agent is given a word that is no key, so that \
                 it does not send its own login there.",
            ),
        };
        let sent = column(4.0).child(title).child(buttons);
        page.child(sent.child(small(cx).child(on)))
    }

    fn render_model(&mut self, cx: &mut Context<Self>) -> Div {
        let stop = (self.model.focus_handle(cx), Some(1));
        self.sheet.draws.stops.push(stop);
        let field = xm_theme::field(cx).w_full();
        let field = field.debug_selector(|| "provider-model".into());
        let what = "Only for agents that have to be told one before they start, which their page says \
                    then. Write it as whoever has the address calls it. For the others leave it empty: \
                    you choose the model in the chat.";
        section("Model", what, cx).child(field.child(self.model.clone()))
    }

    /// Has what is typed in the fields of the addresses.
    fn show_addresses(&mut self, cx: &mut Context<Self>) {
        let all = match &self.typed.whose {
            Some(Whose::Own(all, _)) => all.clone(),
            _ => Default::default(),
        };
        for (editor, text) in self.addresses.iter().zip(all) {
            let document = editor.read(cx).document().clone();
            document.update(cx, |document, cx| document.reload(&text, cx));
        }
    }

    fn render_key(&mut self, cx: &mut Context<Self>) -> Div {
        let what = "You get it from whoever has the address. It is kept in the system's \
                    keychain and in no file, and is not shown again. After an update of xmide the \
                    system can ask you to allow it again.";
        let (has_key, how) = (self.has_key(), (false, Some(2)));
        let state = match &self.key {
            _ if self.is_moved() => Some(MOVED),
            _ if !has_key => None,
            None => Some(KEPT),
            Some(_) => Some(REPLACED),
        };
        let field = self.key.clone().map(|it| {
            let stop = (it.focus_handle(cx), Some(2));
            self.sheet.draws.stops.push(stop);
            let field = div().w_full().child(it);
            field.debug_selector(|| "provider-key".into())
        });
        let button = has_key.then(|| match &self.key {
            None => self.press(
                "provider-key-replace",
                "Replace...",
                how,
                cx,
                |this, window, cx| {
                    if !this.sheet.is_busy {
                        let field = this.ask_for_key(cx).focus_handle(cx);
                        field.focus(window);
                    }
                },
            ),
            Some(_) => {
                let label = "Keep It as It Was";
                self.press("provider-key-keep", label, how, cx, |this, _, cx| {
                    if !this.sheet.is_busy {
                        this.key = None;
                        this.changed(cx);
                    }
                })
            }
        });
        let known = [
            "The agent that uses it can read it, and so can all that the agent runs: commands, \
             hooks, connectors.",
            "Use one that has a limit, and that you can take back.",
            "Its owner pays for each use.",
        ];
        let known = known.map(|it| div().child(format!("\u{2022} {it}")));
        section("Key", what, cx)
            .children(state.map(|it| small(cx).child(it)))
            .children(field)
            .child(div().flex().children(button))
            .child(column(3.0).children(known))
    }
}

impl KeptForm for ProviderTab {
    type Files = KeptProviders;
    type Typed = Typed;
    const DRAWN: &'static str = "provider";

    fn sheet(&self) -> &Sheet<KeptProviders> {
        &self.sheet
    }

    fn sheet_mut(&mut self) -> &mut Sheet<KeptProviders> {
        &mut self.sheet
    }

    fn title(&self) -> String {
        match words(&self.typed.name, 40) {
            name if name.is_empty() => "New Provider".into(),
            name => format!("Provider: {name}"),
        }
    }

    fn typed(&self) -> Typed {
        self.typed.clone()
    }

    fn typed_of(one: &ModelProvider) -> Typed {
        Typed {
            name: one.name.clone(),
            whose: Some(Whose::of(one)),
            model: one.model.clone().unwrap_or_default(),
        }
    }

    fn set_given(&mut self, given: Typed) {
        self.given = given;
    }

    fn show(&mut self, typed: Typed, cx: &mut Context<Self>) {
        (self.typed, self.given) = (typed.clone(), typed);
        for (editor, text) in [
            (&self.name, &self.typed.name),
            (&self.model, &self.typed.model),
        ] {
            let document = editor.read(cx).document().clone();
            document.update(cx, |document, cx| document.reload(text, cx));
        }
        self.show_addresses(cx);
        self.show_secrets(cx);
        self.changed(cx);
    }

    fn show_secrets(&mut self, cx: &mut Context<Self>) {
        self.key = None;
        self.ask_if_lacking(cx);
    }

    fn lock_secrets(&self, is_locked: bool, cx: &mut Context<Self>) {
        if let Some(key) = &self.key {
            key.update(cx, |it, _| it.is_locked = is_locked);
        }
    }

    fn is_modified(&self, cx: &App) -> bool {
        let is_typed = |it: &Entity<SecretField>| !it.read(cx).is_empty();
        self.typed != self.given || self.key.as_ref().is_some_and(is_typed)
    }

    fn made(&mut self, cx: &App) -> Result<(ModelProvider, Vec<(String, Secret)>), String> {
        let name = self.typed.name.trim().to_owned();
        let whose = self.typed.whose.as_ref();
        let sent = whose.ok_or("choose whose key it is")?.sent();
        let kept = self.sheet.kept.as_ref();
        let one = ModelProvider {
            name,
            key: sent,
            half_saved: false,
            key_saved: kept.and_then(|it| it.1.key_saved.clone()),
            model: Some(self.typed.model.trim().to_owned()).filter(|it| !it.is_empty()),
            ways: self.ways(),
        };
        one.check()?;
        if one.key.is_none() {
            return match one.is_on_this_computer() {
                true => Ok((one, Vec::new())),
                false => Err(NO_KEY_AND_FAR.into()),
            };
        }
        let typed = self.key.as_ref().map(|it| it.read(cx));
        let Some(typed) = typed.filter(|it| !it.is_empty()) else {
            return match self.has_key() {
                true => Ok((one, Vec::new())),
                false if self.is_moved() => Err(MOVED.trim_end_matches('.').into()),
                false => Err("type or paste its key".into()),
            };
        };
        let key = typed.secret();
        check_key(&one, &key)?;
        Ok((one.with_new_key(), vec![(KEY_SECRET.into(), key)]))
    }

    fn half_saved(&self) -> Option<String> {
        self.sheet.kept.as_ref().filter(|it| it.1.half_saved)?;
        Some(
            "A save of it did not end, or another xmide is saving it now, so no agent is given it. \
             Type its key again and save it."
                .into(),
        )
    }

    fn said(&self, cx: &App) -> Vec<String> {
        let not_tried = match self.is_without() {
            true => "xmide does not try whether something answers there.",
            false => "xmide does not try whether the key works.",
        };
        let not_tried = not_tried.to_owned();
        let kept = self.sheet.kept.as_ref();
        let ways = kept.map(|it| it.1.ways.iter().map(what_it_is).collect::<Vec<_>>());
        let [yes, no] = self.users(cx);
        let what = match self.is_without() {
            true => ("this", "Once an address is another"),
            false => ("this key", "Once it is replaced"),
        };
        let yes = (!yes.is_empty()).then(|| {
            format!(
                "New chats of {} use {}, and all that is said in them goes to: {}. {} they do not \
                 start until you choose it again, under Who Pays on the page of the agent.",
                and(&yes),
                what.0,
                ways.unwrap_or_default().join("; "),
                what.1
            )
        });
        let no = (!no.is_empty()).then(|| {
            format!(
                "New chats of {} do not start until you choose {} again, under Who Pays on the \
                 page of the agent.",
                and(&no),
                what.0
            )
        });
        yes.into_iter().chain(no).chain([not_tried]).collect()
    }

    fn sections(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<Div> {
        let mut all = vec![
            self.render_name(cx),
            self.render_service(cx),
            self.render_model(cx),
        ];
        if !self.is_without() {
            all.push(self.render_key(cx));
        }
        if let Some((id, _)) = &self.sheet.kept {
            let used = used_in_words(id, self.agents.read(cx));
            all.push(section("Agents", "", cx).child(format!("{used}.")));
        }
        all
    }
}

impl Render for ProviderTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_all(window, cx)
    }
}

/// Of a key that is kept, once an address is another.
const MOVED: &str =
    "The key that is kept is for the address of before: type it again for this one.";

impl Workspace {
    /// Opens the form of a provider, or goes to it if it is open; of a new one without `kept`.
    pub(crate) fn open_provider(
        &mut self,
        kept: Option<Kept<KeptProviders>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (workspace, id) = (cx.weak_entity(), kept.as_ref().map(|it| it.0.clone()));
        let make = |window: &mut Window, cx: &mut Context<_>| {
            ProviderTab::new(workspace, kept, window, cx)
        };
        self.open_kept_form(id.as_deref(), Self::provider_tabs, make, window, cx);
    }

    fn provider_tabs(&mut self) -> &mut Vec<WeakEntity<ProviderTab>> {
        &mut self.provider_tabs
    }
}

#[cfg(all(test, unix))]
mod tests;
