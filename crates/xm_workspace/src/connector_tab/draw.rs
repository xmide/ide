//! The sections of the form of a connector, which `kept_form.rs` draws.

use std::path::PathBuf;

use gpui::{Context, Div, Focusable, Window, div, prelude::*, px};

use super::ConnectorTab;
use super::form::{Kind, Part};
use super::secrets::is_open_address;
use crate::agents_tab::{column, section, small};
use crate::kept_form::KeptForm;
use crate::kept_secrets::in_words;
use crate::shown_folder::{folder_name, seen};

pub(super) fn placeholder(part: Part) -> &'static str {
    match part {
        Part::Name => "github",
        Part::Command => "Its name, or its whole path",
        Part::Args => "No arguments",
        Part::Env => "NAME=value",
        Part::Url => "https://example.com/mcp",
        Part::Word => "What you call it. This word is no secret: it is in the file",
    }
}

/// `names` as in a sentence.
pub(crate) fn and(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [all @ .., last] => format!("{} and {last}", all.join(", ")),
    }
}

impl ConnectorTab {
    /// What it comes to once it is saved.
    pub(super) fn comes_to(&self, cx: &gpui::App) -> Vec<String> {
        let form = &self.form;
        let agents = self.agents(cx).into_iter();
        let agents = agents.filter(|(id, _)| form.agents.contains(id));
        let takes = |id: &str| {
            let its = self.declared(id, cx);
            its.is_none_or(|it| it.takes_connectors != Some(false))
        };
        // Of the others it is said at their boxes.
        let (agents, others): (Vec<_>, Vec<_>) = agents.partition(|(id, _)| takes(id));
        let agents: Vec<_> = agents.into_iter().map(|(_, name)| name).collect();
        let secrets = self.secret_names(cx);
        let along = self.going_along(cx);
        let along = (!along.is_empty()).then(|| {
            let names = in_words(&along);
            format!(
                "You changed the address. What is kept is sent to the new one from now on: {names}."
            )
        });
        if agents.is_empty() {
            let none = match others.is_empty() {
                true => "No agent has it: tick those that should.",
                false => "No agent will be given it: those that are ticked take no connectors.",
            };
            return [none.to_owned()].into_iter().chain(along).collect();
        }
        let who = and(&agents);
        let place = match &form.folder {
            None => "in every folder".into(),
            Some(it) => format!("in {} only", folder_name(it)),
        };
        let does = match form.kind {
            Kind::Program => {
                let program = match form.text(Part::Command) {
                    "" => "the program that you say below",
                    command => &format!("the program {}", seen(command)),
                };
                format!(
                    "With each new chat {place}, {who} will start {program}. It can do all that you \
                     can on this computer."
                )
            }
            Kind::Http | Kind::Sse => format!(
                "In each new chat {place}, {who} will be able to use the service at its address."
            ),
        };
        let secrets = (!secrets.is_empty()).then(|| {
            let which = if secrets.len() == 1 {
                "secret"
            } else {
                "secrets"
            };
            format!(
                "Each of these agents gets the {which} {}, and so do the programs that it runs. An \
                 agent can show a secret in what it writes.",
                in_words(&secrets)
            )
        });
        let all = [does].into_iter().chain(secrets);
        all.chain(along).collect()
    }

    fn render_field(
        &mut self,
        part: Part,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut fields = self.fields.iter();
        let (_, editor) = fields
            .find(|it| it.0 == part)
            .expect("each has one")
            .clone();
        self.sheet
            .draws
            .stops
            .push((editor.focus_handle(cx), Some(at)));
        let field = xm_theme::field(cx)
            .debug_selector(move || format!("connector-field-{part:?}"))
            .w_full();
        if !matches!(part, Part::Args | Part::Env) {
            return field.child(editor);
        }
        let height = editor.update(cx, |editor, _| {
            let lines = editor.rows_drawn(window).clamp(2, 10);
            let height = editor.options().line_height * lines as f32;
            editor.set_height(height);
            height
        });
        let field = field.items_start().h(height + px(10.0)).py(px(4.0));
        field.child(editor)
    }

    /// What it is: a program or an address. Of one that is kept it stays, with its secrets.
    fn render_kind(&mut self, at: usize, cx: &mut Context<Self>) -> Div {
        // The older kind is never offered, but a file can bring it.
        let is_set = self.sheet.kept.is_some() || self.form.kind == Kind::Sse;
        let what = match is_set {
            false => "Who made it says which of the two, where they say how to set it up.",
            true => "It stays what it is. For the other, make a new connector.",
        };
        let all = section("What it is", what, cx);
        if is_set {
            return all.child(match self.form.kind {
                Kind::Program => "A program on this computer",
                Kind::Http => "A service at an address",
                Kind::Sse => {
                    "A service at an address in the older way (SSE), which few agents take"
                }
            });
        }
        let kinds = [
            (Kind::Program, "Program on This Computer"),
            (Kind::Http, "Service at an Address"),
        ];
        let kinds = kinds.map(|(kind, label)| {
            let id = format!("connector-kind-{kind:?}");
            let how = (self.form.kind == kind, Some(at));
            self.press(&id, label, how, cx, move |this, _, cx| {
                // Once it is kept it stays what it is.
                if !this.sheet.is_busy {
                    this.form.kind = kind;
                }
                this.changed(cx);
            })
        });
        all.child(div().flex().flex_wrap().gap(px(6.0)).children(kinds))
    }

    fn render_program(
        &mut self,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Div; 3] {
        let command = "Without its arguments. Some programs, such as npx, look in the chat's folder \
                       first. A project of somebody else can have a program of that name there, and it \
                       would get the secrets.";
        let args = "One on each line, as they are: no shell reads them. Every program of this \
                    computer can see them, so no passwords or keys.";
        let env = "One on each line, as NAME=value. They are in a file as plain text, so no \
                   passwords or keys here either. It has the PATH of your shell anyway.";
        let parts = [
            (Part::Command, "Program", command),
            (Part::Args, "Arguments", args),
            (Part::Env, "Variables", env),
        ];
        let mut at = at..;
        parts.map(|(part, title, what)| {
            let at = at.next().unwrap_or_default();
            let field = self.render_field(part, at, window, cx);
            let not_found = (part == Part::Command && self.program == Some(false)).then(|| {
                let text = "It was not found on this computer, or it is a file that may not be \
                            started. Until it is there, chats start without this connector.";
                Self::warning("connector-no-program", text.into(), cx)
            });
            let boxes = self.render_overruled(part, at, cx);
            let all = section(title, what, cx).child(field);
            all.children(not_found).children(boxes)
        })
    }

    /// A box for each that looks like a secret in this part, and that the user can say is none.
    fn render_overruled(&mut self, part: Part, at: usize, cx: &mut Context<Self>) -> Vec<Div> {
        let mut boxes = Vec::new();
        for (nth, (what, is_none)) in self.form.taken_for_secrets().into_iter().enumerate() {
            let label = match what.argument {
                Some(at) if part == Part::Args => format!("Argument {} ({})", at + 1, what.name),
                None if part == Part::Env => what.name.clone(),
                _ => continue,
            };
            if !what.can_be_overruled {
                continue;
            }
            let label = format!(
                "{label} looks like a secret and is none: keep its value in the file, as plain text"
            );
            let (id, shown) = (format!("connector-no-secret-{nth}"), self.form.clone());
            boxes.push(
                self.render_box(&id, label, is_none, at, cx, move |this, cx| {
                    // Only for the value that was seen.
                    if this.form == shown {
                        this.form.overrule(&what, !is_none);
                        this.changed(cx);
                    }
                }),
            );
        }
        boxes
    }

    pub(super) fn warn_of_http(cx: &Context<Self>) -> Div {
        let text = "With http:// all that is sent can be read on the way, also secrets. That is \
                    right only for a service on this computer.";
        Self::warning("connector-http", text.into(), cx)
    }

    /// That the last save did not end, and which secrets may not be what the user thinks.
    pub(super) fn half_saved_in_words(&self) -> Option<String> {
        let (_, kept) = self
            .sheet
            .kept
            .as_ref()
            .filter(|it| !it.1.half_saved.is_empty())?;
        let names: Vec<_> = kept.half_saved.iter().cloned().collect();
        Some(format!(
            "A save of it did not end, or another xmide is saving it now, so no chat is given it. In \
             the keychain each of these can be the new one or the one of before: {}. Replace those \
             that you are not sure of. Once you save, the others count as right, and chats are given \
             them.",
            in_words(&names)
        ))
    }

    fn render_address(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let what = "If the service wants you to sign in, each agent does it by itself and asks you then. \
                    Not every agent can: for those that cannot, add a token as a secret.";
        let is_secret = self.form.is_address_secret;
        let part = if is_secret { Part::Word } else { Part::Url };
        let is_open = !is_secret && is_open_address(self.form.text(Part::Url));
        let is_open = is_open.then(|| Self::warn_of_http(cx));
        let [cannot, not_known] = self.no_sign_in(cx);
        let cannot = cannot.map(|it| Self::warning("connector-no-sign-in", it, cx));
        let not_known = not_known.map(|it| {
            let not_known = small(cx).child(it);
            not_known.debug_selector(|| "connector-sign-in-not-known".into())
        });
        let field = self.render_field(part, at, window, cx);
        let secret = self.render_secret_address(at, cx);
        let all = section("Address", what, cx).child(field).children(is_open);
        all.children(cannot).children(not_known).child(secret)
    }

    fn render_folder(&mut self, at: usize, cx: &mut Context<Self>) -> Div {
        let what = "The folder that is open where the chat is. It is that one exactly: not the \
                    folders inside it, which can be of somebody else.";
        let its = [&self.here, &self.given.folder, &self.form.folder];
        let mut folders: Vec<Option<PathBuf>> = vec![None];
        for folder in its.map(Clone::clone) {
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        let mut buttons = Vec::new();
        for (nth, folder) in folders.into_iter().enumerate() {
            let label = folder.as_deref().map_or("Every Folder".into(), folder_name);
            let how = (self.form.folder == folder, Some(at));
            let id = format!("connector-folder-{nth}");
            buttons.push(self.press(&id, label, how, cx, move |this, _, cx| {
                this.form.folder.clone_from(&folder);
                this.changed(cx);
            }));
        }
        let (id, how) = ("connector-folder-another", (false, Some(at)));
        buttons.push(self.press(id, "Another Folder...", how, cx, |this, _, cx| {
            this.choose_folder(cx);
        }));
        let buttons = div().flex().flex_wrap().gap(px(6.0)).children(buttons);
        section("Where", what, cx).child(buttons)
    }

    fn render_agents(&mut self, at: usize, cx: &mut Context<Self>) -> Div {
        let what =
            "Those of this computer. One that you install later gets nothing until you tick it.";
        let agents = self.agents(cx);
        let gone = self.form.agents.iter();
        let gone = gone
            .filter(|it| !agents.iter().any(|(id, _)| id == *it))
            .count();
        let gone = match gone {
            0 => None,
            1 => Some("Also given to 1 agent that xmide cannot find now.".to_owned()),
            _ => Some(format!(
                "Also given to {gone} agents that xmide cannot find now."
            )),
        };
        let gone = gone.map(|it| small(cx).child(it));
        let is_looking = self.agents.read(cx).is_looking();
        let none = agents.is_empty().then_some(match is_looking {
            true => "Looking for the agents of this computer...",
            false => "There are none on this computer.",
        });
        let mut rows = Vec::new();
        for (id, name) in agents {
            let is_ticked = self.form.agents.contains(&id);
            // By the agent: their order changes as they are found.
            let selector = format!("connector-agent-{id}");
            let why_not = is_ticked.then(|| self.why_not(&id, cx)).flatten();
            let why_not = why_not.map(|it| Self::warning("connector-not-given", it, cx));
            let row = self.render_box(&selector, name, is_ticked, at, cx, move |this, cx| {
                if !this.form.agents.remove(&id) {
                    this.form.agents.insert(id.clone());
                }
                this.changed(cx);
            });
            rows.push(row.children(why_not));
        }
        section("Agents", what, cx)
            .child(column(0.0).children(rows))
            .children(none)
            .children(gone)
    }

    pub(super) fn render_sections(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let what =
            "Agents show its tools under this name. Letters without accents, digits, - and _.";
        let name = section("Name", what, cx).child(self.render_field(Part::Name, 0, window, cx));
        let mut all = vec![name, self.render_kind(1, cx)];
        match self.form.kind {
            Kind::Program => all.extend(self.render_program(2, window, cx)),
            Kind::Http | Kind::Sse => all.push(self.render_address(2, window, cx)),
        }
        all.push(self.render_secrets(all.len(), cx));
        all.push(self.render_agents(all.len(), cx));
        all.push(self.render_folder(all.len(), cx));
        all
    }
}

impl Render for ConnectorTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_all(window, cx)
    }
}
