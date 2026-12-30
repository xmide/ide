//! The secrets of a connector in its form, and what it is while they change. How it is kept with them
//! is in `kept_secrets.rs`.

use std::collections::BTreeSet;

use gpui::{App, AppContext as _, Context, Div, Entity, Focusable, Window, div, prelude::*, px};
use xm_editor::{Editor, EditorEvent};
use xm_project::{Connector, Server};

use super::ConnectorTab;
use super::form::{Kind, Part};
use crate::agent_chat::{ADDRESS_SECRET, check_secret, secret_names, secrets_saved_for};
use crate::agents_tab::{column, section, small};
use crate::kept_form::KeptForm;
use crate::secret_field::{KEPT, REPLACED, SecretField, SecretTyped};
use crate::secrets::Secret;

/// A secret in the form.
pub(super) struct Row {
    name: Name,
    /// Its value, where one is typed.
    pub typed: Option<Entity<SecretField>>,
    /// It goes when the form is saved.
    is_removed: bool,
}

enum Name {
    /// Of one that is in the keychain.
    Kept(String),
    New(Entity<Editor>),
    /// The address, which was none before.
    Address,
}

impl Row {
    fn name(&self, cx: &App) -> String {
        match &self.name {
            Name::Kept(name) => name.clone(),
            Name::Address => ADDRESS_SECRET.to_owned(),
            Name::New(it) => {
                let text = it.read(cx).document().read(cx).buffer().text();
                text.trim().to_owned()
            }
        }
    }

    fn is_typed(&self, cx: &App) -> bool {
        self.typed
            .as_ref()
            .is_some_and(|it| !it.read(cx).is_empty())
    }

    fn is_changed(&self, cx: &App) -> bool {
        let is_named = matches!(self.name, Name::New(_)) && !self.name(cx).is_empty();
        self.is_removed || is_named || self.is_typed(cx)
    }
}

impl ConnectorTab {
    /// The secrets of the connector as it is kept. What was typed is gone.
    pub(super) fn list_secrets(&mut self) {
        let names = self.sheet.kept.as_ref().map(|it| secret_names(&it.1));
        let rows = names.unwrap_or_default().into_iter().map(|name| Row {
            name: Name::Kept(name),
            typed: None,
            is_removed: false,
        });
        self.secrets = rows.collect();
    }

    pub(super) fn are_secrets_changed(&self, cx: &App) -> bool {
        self.secrets.iter().any(|it| it.is_changed(cx))
    }

    /// The names that it has once it is saved.
    pub(super) fn secret_names(&self, cx: &App) -> Vec<String> {
        let names = self.counting(cx).map(|it| self.name_of(it, cx));
        names.filter(|it| !it.is_empty()).collect()
    }

    /// Those that are kept and go to another address than before once this is saved.
    pub(super) fn going_along(&self, cx: &App) -> Vec<String> {
        let Some((_, was)) = &self.sheet.kept else {
            return Vec::new();
        };
        // One that cannot be saved goes nowhere.
        let Ok(now) = self.form.connector(secret_names(was)) else {
            return Vec::new();
        };
        // One that is a secret itself is not in what the others were saved for.
        let mut all = self.counting(cx);
        let is_typed = all.any(|it| it.name(cx) == ADDRESS_SECRET && it.is_typed(cx));
        if !is_typed && secrets_saved_for(was) == secrets_saved_for(&now) {
            return Vec::new();
        }
        let kept = self.counting(cx);
        let kept = kept.filter(|it| matches!(it.name, Name::Kept(_)) && !it.is_typed(cx));
        kept.map(|it| it.name(cx)).collect()
    }

    /// The name that `row` is kept by. A header that takes the place of one with the same name in
    /// another case is that one: to the service the two are the same.
    fn name_of(&self, row: &Row, cx: &App) -> String {
        let name = row.name(cx);
        if self.form.kind == Kind::Program {
            return name;
        }
        let before = self.secrets.iter().filter(|it| it.is_removed);
        let mut before = before.map(|it| it.name(cx));
        let its = before.find(|it| it.eq_ignore_ascii_case(&name));
        its.unwrap_or(name)
    }

    /// Whether an address was typed as a secret that others can read on the way.
    pub(super) fn is_secret_address_open(&self, cx: &App) -> bool {
        let mut rows = self.secrets.iter();
        let row = rows.find(|it| it.name(cx) == ADDRESS_SECRET);
        let typed = row.and_then(|it| it.typed.as_ref());
        typed.is_some_and(|it| is_open_address(it.read(cx).secret().expose()))
    }

    /// Without those that go. A program has no address, which can be there of before it was one.
    fn counting(&self, cx: &App) -> impl Iterator<Item = &Row> {
        let is_program = self.form.kind == Kind::Program;
        let all = self.secrets.iter().filter(|it| !it.is_removed);
        all.filter(move |it| !is_program || it.name(cx) != ADDRESS_SECRET)
    }

    /// Whether the address is a secret from now on.
    fn set_address_secret(&mut self, is_secret: bool, cx: &mut Context<Self>) {
        if self.sheet.is_busy {
            return;
        }
        self.form.is_address_secret = is_secret;
        let is_its = |it: &Row| matches!(&it.name, Name::Kept(name) if name == ADDRESS_SECRET);
        self.secrets.retain(|it| !matches!(it.name, Name::Address));
        if let Some(row) = self.secrets.iter_mut().find(|it| is_its(it)) {
            (row.typed, row.is_removed) = (None, !is_secret);
        } else if is_secret {
            self.secrets.push(Row {
                name: Name::Address,
                typed: Some(Self::secret_field(cx)),
                is_removed: false,
            });
        }
        if is_secret {
            // It may be there already as what it is not to be.
            self.form.texts.insert(Part::Url, String::new());
        } else {
            // The one in the file, if it was ticked by mistake.
            let url = self.given.texts[&Part::Url].clone();
            self.form.texts.insert(Part::Url, url);
        }
        self.show_form(cx);
    }

    /// What was typed, each with its name.
    ///
    /// # Errors
    /// Why one cannot be kept, without its value.
    pub(super) fn typed_secrets(&self, cx: &App) -> Result<Vec<(String, Secret)>, String> {
        let is_program = self.form.kind == Kind::Program;
        let mut names = BTreeSet::new();
        let mut typed = Vec::new();
        for row in self.counting(cx) {
            let name = self.name_of(row, cx);
            let field = row.typed.as_ref().filter(|_| row.is_typed(cx));
            let is_new = !matches!(row.name, Name::Kept(_));
            match field {
                None if is_new && name.is_empty() => continue,
                None if is_new => return Err(format!("{name} has no value")),
                Some(_) if name.is_empty() => return Err("a secret has no name".into()),
                None => {}
                Some(field) => {
                    let secret = field.read(cx).secret();
                    check_secret(&name, &secret, is_program)?;
                    typed.push((name.clone(), secret));
                }
            }
            // The case counts in the name of a variable, and not in that of a header.
            let as_known = if is_program {
                name.clone()
            } else {
                name.to_lowercase()
            };
            if !names.insert(as_known) {
                return Err(format!("{name} is there twice"));
            }
        }
        Ok(typed)
    }

    /// While it is kept nobody types a secret, which would be lost with those that were kept.
    pub(super) fn set_secrets_locked(&self, is_locked: bool, cx: &mut Context<Self>) {
        for row in &self.secrets {
            if let Some(typed) = &row.typed {
                typed.update(cx, |it, _| it.is_locked = is_locked);
            }
            if let Name::New(name) = &row.name {
                name.update(cx, |it, _| it.set_read_only(is_locked));
            }
        }
    }

    fn add_secret(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.push_secret("", None, window, cx);
        if let Some(Name::New(name)) = self.secrets.last().map(|it| &it.name) {
            name.focus_handle(cx).focus(window);
        }
        self.changed(cx);
    }

    /// One more that is not kept yet.
    pub(super) fn push_secret(
        &mut self,
        its_name: &str,
        value: Option<&Secret>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let typed = Self::secret_field(cx);
        if let Some(value) = value {
            typed.update(cx, |it, _| it.set(value));
        }
        if its_name == ADDRESS_SECRET {
            return self.secrets.push(Row {
                name: Name::Address,
                typed: Some(typed),
                is_removed: false,
            });
        }
        let name = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder("Its name");
            editor
        });
        let document = name.read(cx).document().clone();
        document.update(cx, |document, cx| document.reload(its_name, cx));
        let edited = |this: &mut Self, _, event: &EditorEvent, cx: &mut Context<Self>| {
            if matches!(event, EditorEvent::Edited) {
                this.changed(cx);
            }
        };
        cx.subscribe(&name, edited).detach();
        self.secrets.push(Row {
            name: Name::New(name),
            typed: Some(typed),
            is_removed: false,
        });
    }

    fn secret_field(cx: &mut Context<Self>) -> Entity<SecretField> {
        let field = cx.new(SecretField::new);
        let typed = |this: &mut Self, _, _: &SecretTyped, cx: &mut Context<Self>| this.changed(cx);
        cx.subscribe(&field, typed).detach();
        field
    }

    /// Changes the secret in this place, unless they are being kept.
    fn change_secret(&mut self, nth: usize, change: impl FnOnce(&mut Row), cx: &mut Context<Self>) {
        if let Some(row) = self.secrets.get_mut(nth).filter(|_| !self.sheet.is_busy) {
            change(row);
            self.changed(cx);
        }
    }

    pub(super) fn render_secrets(&mut self, at: usize, cx: &mut Context<Self>) -> Div {
        let what = match self.form.kind {
            Kind::Program => {
                "Tokens, passwords and keys, each a variable of the program. They are kept in the \
                 system's keychain and in no file. A value is not shown again. After an update of \
                 xmide the system can ask you to allow it again."
            }
            Kind::Http | Kind::Sse => {
                "Tokens, passwords and keys, each a header. Often the name is Authorization, and the \
                 value is Bearer, a space and the token. They are kept in the system's keychain and in \
                 no file. A value is not shown again. After an update of xmide the system can ask you \
                 to allow it again."
            }
        };
        let mut rows = Vec::new();
        for nth in 0..self.secrets.len() {
            if self.secrets[nth].name(cx) != ADDRESS_SECRET {
                rows.push(self.render_secret(nth, at, cx));
            }
        }
        let add = self.press(
            "connector-secret-add",
            "Add Secret",
            (false, Some(at)),
            cx,
            {
                |this, window, cx| {
                    if !this.sheet.is_busy {
                        this.add_secret(window, cx);
                    }
                }
            },
        );
        let all = section("Secrets", what, cx).children(rows);
        all.child(div().flex().child(add))
    }

    /// Whether the address is a secret, and what there is of it then.
    pub(super) fn render_secret_address(&mut self, at: usize, cx: &mut Context<Self>) -> Div {
        let is_secret = self.form.is_address_secret;
        let label = "It has a key in it, as some services give it: keep it in the keychain";
        let tick = self.render_box("connector-address-secret", label, is_secret, at, cx, {
            move |this, cx| this.set_address_secret(!is_secret, cx)
        });
        let nth = (0..self.secrets.len()).find(|it| self.secrets[*it].name(cx) == ADDRESS_SECRET);
        let nth = nth.filter(|_| is_secret);
        let its = nth.map(|nth| self.render_secret(nth, at, cx));
        // Of one that is kept already it is not known without asking the system for it.
        let is_open = is_secret && self.is_secret_address_open(cx);
        let is_open = is_open.then(|| Self::warn_of_http(cx));
        column(8.0).child(tick).children(its).children(is_open)
    }

    fn render_secret(&mut self, nth: usize, at: usize, cx: &mut Context<Self>) -> Div {
        let row = &self.secrets[nth];
        let (is_removed, is_replaced) = (row.is_removed, row.typed.is_some());
        let (name, is_kept) = match &row.name {
            Name::Kept(it) if it == ADDRESS_SECRET => (div(), true),
            Name::Kept(it) => (div().child(it.clone()), true),
            Name::Address => (div(), false),
            Name::New(it) => {
                self.sheet.draws.stops.push((it.focus_handle(cx), Some(at)));
                let field = xm_theme::field(cx).w_full();
                let field = field.debug_selector(move || format!("connector-secret-{nth}-name"));
                (div().w_full().child(field.child(it.clone())), false)
            }
        };
        // The box over it says whether it is one.
        let can_go = row.name(cx) != ADDRESS_SECRET;
        let typed = row.typed.clone().filter(|_| !is_removed);
        if let Some(typed) = &typed {
            self.sheet
                .draws
                .stops
                .push((typed.focus_handle(cx), Some(at)));
        }
        let state = match (is_kept, is_removed, is_replaced) {
            (false, ..) => None,
            (_, true, _) => Some("It is taken out of the keychain when you save."),
            (_, _, true) => Some(REPLACED),
            _ => Some(KEPT),
        };
        let how = (false, Some(at));
        let mut buttons = Vec::new();
        let id = |what: &str| format!("connector-secret-{nth}-{what}");
        if is_kept && (is_removed || is_replaced) {
            buttons.push(self.press(
                &id("keep"),
                "Keep It as It Was",
                how,
                cx,
                move |this, _, cx| {
                    let keep = |it: &mut Row| (it.typed, it.is_removed) = (None, false);
                    this.change_secret(nth, keep, cx);
                },
            ));
        } else if is_kept {
            buttons.push(self.press(
                &id("replace"),
                "Replace...",
                how,
                cx,
                move |this, window, cx| {
                    let field = Self::secret_field(cx);
                    field.focus_handle(cx).focus(window);
                    this.change_secret(nth, |it| it.typed = Some(field), cx);
                },
            ));
        }
        if can_go && !is_removed && !(is_kept && is_replaced) {
            buttons.push(
                self.press(&id("remove"), "Remove", how, cx, move |this, _, cx| {
                    if is_kept {
                        this.change_secret(nth, |it| it.is_removed = true, cx);
                    } else if !this.sheet.is_busy {
                        this.secrets.remove(nth);
                        this.changed(cx);
                    }
                }),
            );
        }
        let typed = typed.map(|it| {
            let field = div().w_full().child(it);
            field.debug_selector(move || format!("connector-secret-{nth}-value"))
        });
        column(6.0)
            .child(name)
            .children(state.map(|it| small(cx).child(it)))
            .children(typed)
            .child(div().flex().flex_wrap().gap(px(6.0)).children(buttons))
    }
}

/// Whether all that is sent to this address can be read on the way.
pub(super) fn is_open_address(address: &str) -> bool {
    let start = address.trim_start().get(..7);
    start.is_some_and(|it| it.eq_ignore_ascii_case("http://"))
}

/// What a connector is while these secrets are `changed`: no chat is given it, or one that starts
/// then would send a secret of now where the one of before went. It has the names of all that can be
/// in the keychain, so that it can be saved again or removed whatever happens.
pub(crate) fn held(
    mut connector: Connector,
    was: Option<&Connector>,
    changed: Vec<String>,
) -> Connector {
    connector.half_saved = changed.into_iter().collect();
    // Also those of a save before this one that did not end.
    let before = was.iter().flat_map(|it| it.half_saved.iter().cloned());
    connector.half_saved.extend(before);
    match (&mut connector.server, was.map(|it| &it.server)) {
        (
            Server::Program {
                env,
                env_in_keychain,
                ..
            },
            Some(Server::Program {
                env_in_keychain: before,
                ..
            }),
        ) => {
            env_in_keychain.extend(before.iter().cloned());
            env.retain(|name, _| !env_in_keychain.contains(name));
        }
        (
            Server::Http(now) | Server::Sse(now),
            Some(Server::Http(before) | Server::Sse(before)),
        ) => {
            now.headers_in_keychain
                .extend(before.headers_in_keychain.iter().cloned());
            if before.url.is_none() {
                now.url = None;
                now.url_in_keychain.clone_from(&before.url_in_keychain);
            }
        }
        _ => {}
    }
    // As it is read again, or it would be taken for a change of somebody else.
    connector.tidied()
}
