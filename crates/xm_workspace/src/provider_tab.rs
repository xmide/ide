//! The form of a new provider of models that the user has a key of (decision-150), in a tab of its
//! own. The list of them is in `agents_tab/providers.rs`; how it is saved and gone through in
//! `kept_form.rs`.
//!
//! The key is typed as dots and never shown again. xmide sends it to nobody but the agent, so nothing
//! here says that it works.

use gpui::{
    App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable, Subscription, WeakEntity,
    Window, div, prelude::*, px,
};
use xm_editor::{Editor, EditorEvent};
use xm_project::{ApiKind, KeptProviders, KeySent, ModelProvider};

use crate::Workspace;
use crate::agent_chat::{KEY_SECRET, check_key};
use crate::agent_messages::words;
use crate::agents_tab::providers::{ProvidersChanged, what_it_is};
use crate::agents_tab::{column, section, small};
use crate::kept_form::{KeptForm, Sheet};
use crate::kept_secrets::Kept;
use crate::secret_field::{KEPT, SecretField, SecretTyped};
use crate::secrets::Secret;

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

/// What is written in the form, but for the key.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Typed {
    name: String,
    /// Of a new one: which of [`SERVICES`]. None at first, or a key would go where it is not of.
    service: Option<usize>,
}

pub(crate) struct ProviderTab {
    sheet: Sheet<KeptProviders>,
    typed: Typed,
    given: Typed,
    name: Entity<Editor>,
    /// Where the key is typed: of a new one, or in place of the one that is kept.
    key: Option<Entity<SecretField>>,
    _subscriptions: [Subscription; 2],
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
        let name = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder("Work");
            editor
        });
        let edited = |this: &mut Self, name: Entity<Editor>, event: &_, cx: &mut Context<Self>| {
            if matches!(event, EditorEvent::Edited) {
                this.typed.name = name.read(cx).document().read(cx).buffer().text();
                this.changed(cx);
                this.name_tab(cx);
            }
        };
        let subscriptions = [
            cx.subscribe(&name, edited),
            cx.observe_global::<ProvidersChanged>(<Self as KeptForm>::read),
        ];
        let typed = kept.as_ref().map(|it| Self::typed_of(&it.1));
        let mut this = Self {
            sheet: Sheet::new(workspace, kept, window, cx),
            typed: Typed::default(),
            given: Typed::default(),
            name,
            key: None,
            _subscriptions: subscriptions,
        };
        this.show_secrets(cx);
        this.show(typed.unwrap_or_default(), cx);
        this.read(cx);
        this
    }

    /// Has a field for the key.
    fn ask_for_key(&mut self, cx: &mut Context<Self>) -> &Entity<SecretField> {
        let field = cx.new(SecretField::new);
        let typed = |this: &mut Self, _, _: &SecretTyped, cx: &mut Context<Self>| this.changed(cx);
        cx.subscribe(&field, typed).detach();
        self.key.insert(field)
    }

    /// Whether there is a key of it that counts, as far as is known.
    fn has_key(&self) -> bool {
        let kept = self.sheet.kept.as_ref();
        kept.is_some_and(|it| !it.1.half_saved)
    }

    fn render_name(&mut self, cx: &mut Context<Self>) -> Div {
        let stop = (self.name.focus_handle(cx), Some(0));
        self.sheet.draws.stops.push(stop);
        let field = xm_theme::field(cx).w_full();
        let field = field.debug_selector(|| "provider-name".into());
        let what = "What you call it. A chat says by this name all the time who is paid.";
        section("Name", what, cx).child(field.child(self.name.clone()))
    }

    /// Whose key it is. Of one that is kept it stays, as the key is of that one alone.
    fn render_service(&mut self, cx: &mut Context<Self>) -> Div {
        let title = "Whose Key It Is";
        if let Some((_, kept)) = &self.sheet.kept {
            let what = "A key is of one of the two, so this stays what it is. For the other, make a \
                        new provider.";
            let ways = kept.ways.iter().map(|it| div().child(what_it_is(it)));
            return section(title, what, cx).children(ways);
        }
        let what = "An agent is given the key for their address and for no other. Not every agent \
                    takes keys of both, or any: who made it says which.";
        let mut buttons = Vec::new();
        for (nth, (label, ..)) in SERVICES.into_iter().enumerate() {
            let how = (self.typed.service == Some(nth), Some(1));
            let id = format!("provider-service-{nth}");
            buttons.push(self.press(&id, label, how, cx, move |this, _, cx| {
                if !this.sheet.is_busy {
                    this.typed.service = Some(nth);
                    this.changed(cx);
                }
            }));
        }
        let buttons = div().flex().flex_wrap().gap(px(6.0)).children(buttons);
        section(title, what, cx).child(buttons)
    }

    fn render_key(&mut self, cx: &mut Context<Self>) -> Div {
        let what = "You get it where you have your account with them. It is kept in the system's \
                    keychain and in no file, and is not shown again. After an update of xmide the \
                    system can ask you to allow it again.";
        let state = self.has_key().then_some(KEPT);
        let field = self.key.clone().map(|it| {
            let stop = (it.focus_handle(cx), Some(2));
            self.sheet.draws.stops.push(stop);
            let field = div().w_full().child(it);
            field.debug_selector(|| "provider-key".into())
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
            service: None,
        }
    }

    fn set_given(&mut self, given: Typed) {
        self.given = given;
    }

    fn show(&mut self, typed: Typed, cx: &mut Context<Self>) {
        (self.typed, self.given) = (typed.clone(), typed);
        let document = self.name.read(cx).document().clone();
        document.update(cx, |document, cx| {
            document.reload(&self.typed.name, cx);
        });
        self.changed(cx);
    }

    fn show_secrets(&mut self, cx: &mut Context<Self>) {
        self.key = None;
        if !self.has_key() {
            self.ask_for_key(cx);
        }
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
        let one = match &self.sheet.kept {
            Some((_, was)) => ModelProvider {
                name,
                half_saved: false,
                ..was.clone()
            },
            None => {
                let service = self.typed.service.map(|it| SERVICES[it]);
                let (_, kind, address, sent) = service.ok_or("choose whose key it is")?;
                ModelProvider {
                    name,
                    key: Some(sent),
                    half_saved: false,
                    ways: [(kind, address.to_owned())].into(),
                }
            }
        };
        one.check()?;
        let typed = self.key.as_ref().map(|it| it.read(cx));
        let Some(typed) = typed.filter(|it| !it.is_empty()) else {
            return match self.has_key() {
                true => Ok((one, Vec::new())),
                false => Err("type or paste its key".into()),
            };
        };
        let key = typed.secret();
        check_key(&one, &key)?;
        Ok((one, vec![(KEY_SECRET.into(), key)]))
    }

    fn half_saved(&self) -> Option<String> {
        self.sheet.kept.as_ref().filter(|it| it.1.half_saved)?;
        Some(
            "A save of it did not end, or another xmide is saving it now, so no agent is given it. \
             Type its key again and save it."
                .into(),
        )
    }

    fn said(&self, _: &App) -> Vec<String> {
        vec!["xmide does not try whether the key works.".into()]
    }

    fn sections(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<Div> {
        vec![
            self.render_name(cx),
            self.render_service(cx),
            self.render_key(cx),
        ]
    }
}

impl Render for ProviderTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_all(window, cx)
    }
}

impl Workspace {
    /// Opens the form of a new provider.
    pub(crate) fn open_new_provider(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = cx.weak_entity();
        let make = |window: &mut Window, cx: &mut Context<_>| {
            ProviderTab::new(workspace, None, window, cx)
        };
        self.open_kept_form(None, Self::provider_tabs, make, window, cx);
    }

    fn provider_tabs(&mut self) -> &mut Vec<WeakEntity<ProviderTab>> {
        &mut self.provider_tabs
    }
}

#[cfg(all(test, unix))]
mod tests;
