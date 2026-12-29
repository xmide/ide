//! The secrets of a connector in its form, and how it is kept with them. Its file is all that knows
//! their names, so it has each before the system's keychain has it, and until it is gone from there.

use std::collections::BTreeSet;

use gpui::{
    App, AppContext as _, AsyncApp, Context, Div, Entity, Focusable, Window, div, prelude::*, px,
};
use xm_editor::{Editor, EditorEvent};
use xm_project::{Connector, KeptConnectors, Server};

use super::form::{Kind, Part};
use super::{ConnectorTab, Kept};
use crate::agent_chat::{ADDRESS_SECRET, check_secret, secret_names, secret_owner};
use crate::agents_tab::connectors::Changing;
use crate::agents_tab::{column, section, small};
use crate::secret_field::{SecretField, SecretTyped};
use crate::secrets::{Secret, Secrets};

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
    pub(super) fn show_secrets(&mut self) {
        let names = self.kept.as_ref().map(|it| secret_names(&it.1));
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
        if self.is_busy {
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
    pub(super) fn lock_secrets(&self, is_locked: bool, cx: &mut Context<Self>) {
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
        if let Some(row) = self.secrets.get_mut(nth).filter(|_| !self.is_busy) {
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
                    if !this.is_busy {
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
                self.draws.stops.push((it.focus_handle(cx), Some(at)));
                let field = xm_theme::field(cx).w_full();
                let field = field.debug_selector(move || format!("connector-secret-{nth}-name"));
                (div().w_full().child(field.child(it.clone())), false)
            }
        };
        // The box over it says whether it is one.
        let can_go = row.name(cx) != ADDRESS_SECRET;
        let typed = row.typed.clone().filter(|_| !is_removed);
        if let Some(typed) = &typed {
            self.draws.stops.push((typed.focus_handle(cx), Some(at)));
        }
        let state = match (is_kept, is_removed, is_replaced) {
            (false, ..) => None,
            (_, true, _) => Some("It is taken out of the keychain when you save."),
            (_, _, true) => {
                Some("Type or paste the new value. The one of before is lost when you save.")
            }
            // As many for each: how long it is is not said.
            _ => Some("\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}"),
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
                    } else if !this.is_busy {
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
fn held(
    mut connector: Connector,
    was: Option<&Connector>,
    changed: impl Iterator<Item = String>,
) -> Connector {
    connector.half_saved = changed.collect();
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

async fn write(
    files: &KeptConnectors,
    was: Option<Kept>,
    now: Connector,
    cx: &AsyncApp,
) -> Result<Kept, String> {
    let files = files.clone();
    let written = cx.background_spawn(async move {
        let id = match was {
            None => files.add(&now)?,
            Some((id, was)) => files.write(&id, &was, &now).map(|()| id)?,
        };
        Ok((id, now))
    });
    written.await
}

/// Keeps `connector` with the secrets that were `typed`, and takes those out of the keychain that it
/// had and has not now.
///
/// # Errors
/// Why it is not done, and what is in the file now if that is not what `was`.
pub(crate) async fn keep(
    files: KeptConnectors,
    was: Option<Kept>,
    connector: Connector,
    typed: Vec<(String, Secret)>,
    cx: &AsyncApp,
) -> Result<Kept, (String, Option<Box<Kept>>)> {
    let names = secret_names(&connector);
    let mut gone = was
        .as_ref()
        .map(|it| secret_names(&it.1))
        .unwrap_or_default();
    gone.retain(|it| !names.contains(it));
    let not_written = |why| (why, None);
    let alone = was.as_ref().map(|it| Changing::of(&it.0)).transpose();
    let alone = alone.map_err(not_written)?;
    if typed.is_empty() && gone.is_empty() {
        return write(&files, was, connector, cx).await.map_err(not_written);
    }
    let changed = typed.iter().map(|it| &it.0).chain(&gone).cloned();
    let between = held(connector.clone(), was.as_ref().map(|it| &it.1), changed);
    let between = write(&files, was.clone(), between, cx)
        .await
        .map_err(not_written)?;
    // A new one has its id only now.
    let _alone = alone.or_else(|| Changing::of(&between.0).ok());
    let owner = secret_owner(&between.0);
    let is_quitting = |_| {
        (
            "xmide is quitting".to_owned(),
            Some(Box::new(between.clone())),
        )
    };
    let (mut is_changed, mut not_done) = (false, None);
    for (name, secret) in typed {
        let written = cx.update(|cx| Secrets::write(&owner, &name, secret, cx));
        if let Err(why) = written.map_err(is_quitting)?.await {
            not_done = Some(format!("{name} was not kept. {why}"));
            break;
        }
        is_changed = true;
    }
    if not_done.is_none() && !gone.is_empty() {
        let count = gone.len();
        let deleted = cx.update(|cx| Secrets::delete(&owner, gone, cx));
        let deleted = deleted.map_err(is_quitting)?.await;
        is_changed |= deleted.as_ref().err().is_none_or(|left| left.len() < count);
        if let Err(left) = deleted {
            let left = left
                .iter()
                .map(|(name, why)| format!("{name} was not taken away. {why}"));
            not_done = Some(left.collect::<Vec<_>>().join(" "));
        }
    }
    let why = match not_done {
        Some(why) => why,
        None => match write(&files, Some(between.clone()), connector, cx).await {
            Ok(kept) => return Ok(kept),
            Err(why) => format!("{why}."),
        },
    };
    // Nothing is another in the keychain, so the file can be what it was.
    if !is_changed {
        let (between, files) = (between.clone(), files.clone());
        let back = match was {
            Some((_, was)) => write(&files, Some(between), was, cx).await.map(|_| ()),
            None => {
                let remove = async move { files.remove(&between.0) };
                cx.background_spawn(remove).await
            }
        };
        if back.is_ok() {
            return Err((why, None));
        }
    }
    let why = format!("{why} No agent is given this connector until you save it again");
    Err((why, Some(Box::new(between))))
}
