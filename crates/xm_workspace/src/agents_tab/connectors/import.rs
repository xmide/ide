//! The page that shows the servers of a file the user chose (`connector_import.rs`), and makes
//! connectors of those they tick. Nothing is ticked at first, nothing is made before the user says
//! so, and nothing is started or asked: the agents do that, with the chats that start later.
//!
//! What is made is a copy: a later change of the file changes nothing, and the file stays as it is.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use gpui::{
    ClickEvent, Context, Div, FontWeight, KeyDownEvent, PathPromptOptions, ScrollHandle,
    SharedString, Task, Window, div, prelude::*, px,
};
use xm_editor::EditorOptions;
use xm_project::{Connector, KeptConnectors, Server, is_same_name};

use super::super::import::{
    Note, Place, in_code, is_meant, letter_notes, render_command, render_note,
};
use super::super::{AgentsTab, button, column, small};
use super::ConnectorsChanged;
use crate::connector_import::{ConnectorsFile, Importable, read_file};
use crate::connector_tab::{Draft, agents_here, and, fits_form};
use crate::go_to_file::check_box;
use crate::kept_secrets::{ASKING, MOMENT, keep};
use crate::secrets::Secret;
use crate::shown_folder::folder_name;
use crate::{SessionStore, Workspace};

/// A file that connectors are imported from.
pub(super) struct FromFile {
    /// Which one of those that were shown in this tab.
    number: usize,
    /// As it is shown.
    file: String,
    /// Or why there are none. `None` until it was read.
    found: Option<Result<ConnectorsFile, String>>,
    /// Those that the user wants, by where they are in the file.
    ticked: BTreeSet<usize>,
    /// What became of those that were taken.
    done: HashMap<usize, Result<(), String>>,
    /// The folder they are for, or all.
    folder: Option<PathBuf>,
    is_busy: bool,
    /// It takes so long that the system can be asking the user something.
    is_asking: bool,
    place: Place,
    _reading: Task<()>,
}

impl FromFile {
    fn server(&self, index: usize) -> Option<&Importable> {
        let file = self.found.as_ref()?.as_ref().ok()?;
        file.servers.get(index)?.server.as_ref().ok()
    }

    fn count(&self) -> usize {
        let file = self.found.as_ref().and_then(|it| it.as_ref().ok());
        file.map_or(0, |it| it.servers.len())
    }

    /// Why the one at `index` cannot be taken as it is, beside those that are `kept`.
    fn why_not(&self, index: usize, kept: &[super::Kept<KeptConnectors>]) -> Option<String> {
        let its = self.server(index)?;
        let name = &its.connector.name;
        let mut kept = kept.iter().filter_map(|it| it.1.as_ref().ok());
        if let Some(other) = kept.find(|it| is_same_name(&it.name, name)) {
            return Some(format!(
                "there is a connector called {} already",
                other.name
            ));
        }
        let mut before = (0..index).filter_map(|it| self.server(it));
        if before.any(|it| is_same_name(&it.connector.name, name)) {
            return Some("one before it in the file has this name too".into());
        }
        its.why_not()
    }
}

impl AgentsTab {
    pub(super) fn ask_for_connectors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Show Its Servers".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let paths = match answer.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Err(why)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.problem = Some(format!("no file can be asked for: {why}"));
                        cx.notify();
                    });
                    return;
                }
                _ => return,
            };
            if let Some(path) = paths.into_iter().next() {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.show_connectors_of(path, window, cx);
                });
            }
        })
        .detach();
    }

    /// Reads the servers of `file` on another thread, and shows them. Nothing is made yet.
    pub(super) fn show_connectors_of(
        &mut self,
        file: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The user went elsewhere while the dialog was there.
        if !self.connectors.list.is_open {
            return;
        }
        let here = self.workspace.read_with(cx, |it, _| {
            let folder = it.project().filter(|_| it.machine().is_none())?;
            Some(folder.entry(folder.root()).path().to_path_buf())
        });
        let here = here.ok().flatten();
        let name = folder_name(&file);
        let read = cx.background_spawn(async move { read_file(&file, here.as_deref()) });
        let reading = cx.spawn(async move |this, cx| {
            let found = read.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(from) = &mut this.connectors.from_file {
                    from.folder = found.as_ref().ok().and_then(|it| it.folder.clone());
                    from.found = Some(found);
                    from.place.came(cx);
                }
                cx.notify();
            });
        });
        self.connectors.files += 1;
        self.problem = None;
        self.connectors.from_file = Some(FromFile {
            number: self.connectors.files,
            file: name,
            found: None,
            ticked: BTreeSet::new(),
            done: HashMap::new(),
            folder: None,
            is_busy: false,
            is_asking: false,
            place: Place::default(),
            _reading: reading,
        });
        self.connectors.list.focus.focus(window);
        cx.notify();
    }

    fn tick_server(&mut self, index: usize, cx: &mut Context<Self>) {
        let kept = self.connectors.list.kept.as_deref().unwrap_or_default();
        let Some(from) = &mut self.connectors.from_file else {
            return;
        };
        let is_taken = matches!(from.done.get(&index), Some(Ok(())));
        if from.is_busy || is_taken || from.server(index).is_none() {
            return;
        }
        if !from.ticked.remove(&index) && from.why_not(index, kept).is_none() {
            from.ticked.insert(index);
        }
        cx.notify();
    }

    /// Makes connectors of those that are ticked, one after the other: the system can ask the user
    /// about each secret. They are made also if the page is closed meanwhile, and which were not is
    /// said in the tab then.
    fn take_servers(&mut self, cx: &mut Context<Self>) {
        let agents = agents_here(self.agents.read(cx)).into_iter();
        let agents: BTreeSet<_> = agents.map(|it| it.0).collect();
        let sessions = cx.try_global::<SessionStore>().map(|it| it.0.clone());
        let (Some(from), Some(sessions)) = (&mut self.connectors.from_file, sessions) else {
            return;
        };
        if from.is_busy || from.ticked.is_empty() {
            return;
        }
        let ticked = std::mem::take(&mut from.ticked);
        let its = ticked.into_iter().filter_map(|index| {
            let its = from.server(index)?;
            let connector = Connector {
                agents: agents.clone(),
                folder: from.folder.clone(),
                ..its.connector.clone()
            };
            // A copy, to try again with if it is not done.
            let secrets = its.secrets.iter().filter_map(|(name, value)| {
                let value = Secret::new(value.as_ref()?.expose().to_owned());
                Some((name.clone(), value))
            });
            Some((index, connector, secrets.collect::<Vec<_>>()))
        });
        let its: Vec<_> = its.collect();
        let number = from.number;
        (from.is_busy, from.is_asking) = (true, false);
        let files = KeptConnectors::new(&sessions);
        let is_long = cx.background_executor().timer(MOMENT);
        cx.spawn(async move |this, cx| {
            is_long.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(from) = this.shown_file(number) {
                    from.is_asking = from.is_busy;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let mut untold = Vec::new();
            for (index, connector, secrets) in its {
                let name = connector.name.clone();
                let done = keep(files.clone(), None, connector, secrets, cx).await;
                let done = done.map(|_| ()).map_err(|(why, _)| why);
                let _ = this.update(cx, |this, cx| {
                    if let Some(from) = this.shown_file(number) {
                        from.done.insert(index, done);
                        cx.notify();
                    } else if let Err(why) = done {
                        untold.push(format!("{name} was not imported: {why}"));
                    }
                });
            }
            let _ = this.update(cx, |this, cx| {
                if !untold.is_empty() {
                    this.problem = Some(untold.join("\n"));
                    cx.notify();
                }
                if let Some(from) = this.shown_file(number) {
                    (from.is_busy, from.is_asking) = (false, false);
                    cx.notify();
                }
            });
            let _ = cx.update(|cx| cx.set_global(ConnectorsChanged));
        })
        .detach();
        cx.notify();
    }

    /// Opens the form of a new connector with what the one at `index` has, for the user to go on.
    fn open_in_form(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let kept = self.connectors.list.kept.as_deref().unwrap_or_default();
        let Some(from) = &mut self.connectors.from_file else {
            return;
        };
        let why = from.why_not(index, kept);
        let is_done = matches!(from.done.get(&index), Some(Ok(())));
        let its = from.server(index).filter(|it| fits_form(&it.connector));
        let Some(its) = its.filter(|_| !is_done && !from.is_busy) else {
            return;
        };
        let secrets = its.secrets.iter().map(|(name, value)| {
            let value = value.as_ref().map(|it| Secret::new(it.expose().to_owned()));
            (name.clone(), value)
        });
        let draft = Draft {
            connector: Connector {
                folder: from.folder.clone(),
                ..its.connector.clone()
            },
            secrets: secrets.collect(),
            to_fill: its.to_fill.clone(),
            why: why.map(|it| format!("Not saved yet: {}.", it.trim_end_matches('.'))),
        };
        // It is made there, or not at all.
        from.ticked.remove(&index);
        let open = |it: &mut Workspace, cx: &mut Context<_>| it.open_draft(draft, window, cx);
        let _ = self.workspace.update(cx, open);
    }

    fn shown_file(&mut self, number: usize) -> Option<&mut FromFile> {
        let from = self.connectors.from_file.as_mut();
        from.filter(|it| it.number == number)
    }

    /// A key for the page of the file.
    pub(super) fn key_in_file(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(from) = &mut self.connectors.from_file else {
            return;
        };
        if event.keystroke.modifiers.modified() {
            return;
        }
        cx.notify();
        let key = event.keystroke.key.as_str();
        if key == "escape" {
            self.connectors.from_file = None;
            return;
        }
        let Some(last) = from.count().checked_sub(1) else {
            return;
        };
        if from.place.goes(key, last, cx) || event.is_held {
            return;
        }
        match key {
            "space" | "o" => match from.place.goes_to_end(cx) {
                Some(at) if key == "o" => self.open_in_form(at, window, cx),
                Some(at) => self.tick_server(at, cx),
                None => {}
            },
            "enter" => self.take_servers(cx),
            _ => {}
        }
    }

    pub(super) fn render_from_file(
        &self,
        from: &FromFile,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let colors = xm_theme::colors(cx);
        let font = EditorOptions::of_window(window.window_handle().window_id(), None, cx);
        let font = font.font_family;
        let title = div()
            .text_size(px(18.0))
            .font_weight(FontWeight::BOLD)
            .child("Import connectors");
        let file = in_code(&font).debug_selector(|| "connectors-import-file".into());
        let head = column(10.0)
            .child(title)
            .child(file.child(from.file.clone()));
        let done = button("connectors-import-close", "Done", cx).on_click(cx.listener(
            |this, _, _, cx| {
                this.connectors.from_file = None;
                cx.notify();
            },
        ));
        let done = div().flex().flex_wrap().gap_2().child(done);
        let file = match &from.found {
            None => return vec![head.child("Reading it..."), done],
            Some(Err(why)) => {
                let why = div()
                    .debug_selector(|| "connectors-import-problem".into())
                    .text_color(colors.notification_error)
                    .child(format!(
                        "No connectors can be imported from this file: {why}."
                    ));
                return vec![head.child(why), done];
            }
            Some(Ok(file)) => file,
        };
        let has_secrets = |it: &Importable| it.secrets.iter().any(|it| it.1.is_some());
        let servers = file.servers.iter().filter_map(|it| it.server.as_ref().ok());
        let stays = servers.into_iter().any(has_secrets).then(|| {
            div()
                .debug_selector(|| "connectors-import-stays".into())
                .text_color(colors.notification_warning)
                .child(
                    "The secrets that go to the keychain are in this file as plain text, and stay \
                     there: xmide does not change it.",
                )
        });
        let unknown = not_taken(&file.unknown);
        let head = head
            .child(
                "Tick those that you want. What is in this font is as the file has it: a program can \
                 do all that you can on this computer. Importing starts nothing. It makes a copy, so \
                 a later change of the file changes nothing here.",
            )
            .children(stays)
            .child(self.render_whom(from, file.folder.as_ref(), cx))
            .child(small(cx).child(
                "Up and down go through them. Space goes on to the end of one and then ticks it, O does \
                 so and opens it in the form of a new connector, to change it first. Enter imports \
                 those that are ticked, and Escape closes.",
            ))
            .children(unknown.map(|it| render_note("connectors-head", &it, &font, cx)));
        let count = from.ticked.len();
        let label = match (from.is_busy, count) {
            (true, _) => "Importing...".into(),
            (_, 0) => "Import".into(),
            _ => format!("Import {count}"),
        };
        let take = xm_theme::button(count > 0, cx)
            .id("connectors-import-take")
            .debug_selector(|| "connectors-import-take".into())
            .on_click(cx.listener(|this, click: &ClickEvent, _, cx| {
                if is_meant(click) {
                    this.take_servers(cx);
                }
            }))
            .child(label);
        let asking = from.is_asking.then(|| {
            let asking = div().text_color(colors.notification_warning);
            asking.child(ASKING)
        });
        let mut all = vec![head.pb(px(16.0))];
        for (index, it) in file.servers.iter().enumerate() {
            let name = in_code(&font)
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .debug_selector(move || format!("connectors-import-{index}-name"))
                .child(it.name.clone());
            let block = column(8.0)
                .p(px(12.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(match from.place.marked == Some(index) {
                    true => colors.accent,
                    false => colors.surface_border,
                })
                .child(name);
            let block = match &it.server {
                Ok(its) => self.render_server(block, index, its, from, &font, cx),
                Err(why) => block.child(
                    div()
                        .debug_selector(move || format!("connectors-import-{index}-refused"))
                        .text_color(colors.notification_error)
                        .child(format!("Cannot be imported: {why}.")),
                ),
            };
            all.push(div().pb(px(12.0)).child(block));
        }
        let buttons = div().flex().flex_wrap().gap_2().child(take).child(done);
        all.push(column(8.0).children(asking).child(buttons));
        all
    }

    /// Who will have them, and in which folder.
    fn render_whom(
        &self,
        from: &FromFile,
        folder: Option<&PathBuf>,
        cx: &mut Context<Self>,
    ) -> Div {
        let agents = agents_here(self.agents.read(cx)).into_iter();
        let agents: Vec<_> = agents.map(|it| it.1).collect();
        let who = match agents.is_empty() {
            true => {
                "No agent of this computer takes them, so none has them until you tick one".into()
            }
            false => format!("They are for the agents of this computer: {}", and(&agents)),
        };
        let place = match &from.folder {
            Some(it) => format!(
                "only for chats in {}, not in folders inside it",
                folder_name(it)
            ),
            None => "for chats in every folder".into(),
        };
        let said = format!("{who}, and {place}. Change it later with Edit, for each.");
        let choice = |(nth, its): (usize, Option<PathBuf>)| {
            let label = its.as_deref().map_or("Every Folder".into(), folder_name);
            xm_theme::button(from.folder == its, cx)
                .id(("connectors-import-folder", nth))
                .debug_selector(move || format!("connectors-import-folder-{nth}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let from = this.connectors.from_file.as_mut();
                    if let Some(from) = from.filter(|it| !it.is_busy) {
                        from.folder.clone_from(&its);
                    }
                    cx.notify();
                }))
                .child(label)
        };
        let folders = folder.map(|it| [None, Some(it.clone())]);
        let folders = folders.into_iter().flatten().enumerate().map(choice);
        let folders: Vec<_> = folders.collect();
        let folders = div().flex().flex_wrap().gap_2().children(folders);
        column(8.0)
            .child(said)
            .when(folder.is_some(), |it| it.child(folders))
    }

    /// What there is to know of a server, and under all of it whether it is taken.
    fn render_server(
        &self,
        block: Div,
        index: usize,
        its: &Importable,
        from: &FromFile,
        font: &SharedString,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = xm_theme::colors(cx);
        let prefix = format!("connectors-{index}");
        let lines = match &its.address {
            Some(address) => vec![address.clone()],
            None => its.command(),
        };
        let notes = notes(its);
        let notes = notes.iter().map(|it| render_note(&prefix, it, font, cx));
        let block = block
            .child(render_command(
                &format!("connectors-import-{index}"),
                lines,
                font,
                cx,
            ))
            .children(notes);
        let kept = self.connectors.list.kept.as_deref().unwrap_or_default();
        let says = |id: &'static str, color, text: String| {
            let says = div().debug_selector(move || format!("connectors-import-{index}-{id}"));
            says.text_color(color).child(text)
        };
        let failed = match from.done.get(&index) {
            Some(Ok(())) => {
                return block.child(says("done", colors.text, "Imported.".into()));
            }
            Some(Err(why)) => Some(says(
                "not-done",
                colors.notification_error,
                format!("Not imported: {}.", why.trim_end_matches('.')),
            )),
            None => None,
        };
        let block = block.children(failed);
        let open = fits_form(&its.connector).then(|| {
            let open = button("connectors-import-open", "Open in the Form...", cx)
                .id(("connectors-import-open", index))
                .debug_selector(move || format!("connectors-import-{index}-open"))
                .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                    if is_meant(click) {
                        this.open_in_form(index, window, cx);
                    }
                }));
            div().flex().child(open)
        });
        if let Some(why) = from.why_not(index, kept) {
            let why = format!(
                "It cannot be imported as it is: {}.",
                why.trim_end_matches('.')
            );
            let why = says("why-not", colors.notification_warning, why);
            return block.child(why).children(open);
        }
        let is_ticked = from.ticked.contains(&index);
        let tick = xm_theme::popup_row(false, cx)
            .id(("connectors-import", index))
            .debug_selector(move || format!("connectors-import-{index}"))
            .gap_2()
            .child(check_box(if is_ticked { "\u{2713}" } else { "" }, cx))
            .child("Import this one")
            .on_click(cx.listener(move |this, click: &ClickEvent, _, cx| {
                let from = this.connectors.from_file.as_ref();
                if is_meant(click) && from.is_some_and(|it| it.place.is_still(cx)) {
                    this.tick_server(index, cx);
                }
            }));
        block.child(tick).children(open)
    }
}

impl FromFile {
    pub(super) fn scroll(&self) -> &ScrollHandle {
        &self.place.scroll
    }
}

fn not_taken(names: &[String]) -> Option<Note> {
    (!names.is_empty()).then(|| Note {
        id: "unknown",
        says: "Not taken, as xmide does not know it. It may be needed:".into(),
        names: names.join(", "),
        is_warning: true,
    })
}

/// What else there is to know of a server before it is taken.
fn notes(its: &Importable) -> Vec<Note> {
    let note = |id, says: &str, names: Vec<String>| {
        (!names.is_empty()).then(|| Note {
            id,
            says: says.into(),
            names: names.join(", "),
            is_warning: false,
        })
    };
    let (address, is_old) = match &its.connector.server {
        Server::Program { .. } => (None, false),
        Server::Http(it) => (it.url.as_ref(), false),
        Server::Sse(it) => (it.url.as_ref(), true),
    };
    let is_open = its
        .address
        .as_ref()
        .is_some_and(|it| it.starts_with("http://"));
    let says = |id, is_warning, is_so: bool, says: &str| {
        is_so.then(|| Note {
            id,
            says: says.into(),
            names: String::new(),
            is_warning,
        })
    };
    let all = [
        note(
            "variables",
            "Variables, kept in a file as plain text. They can change what is started, and where what it \
             sends goes:",
            its.variables(),
        ),
        note(
            "secrets",
            "Kept in the system's keychain and in no file, as it is or looks like a secret:",
            its.secret_names(),
        ),
        says(
            "address",
            true,
            address.is_some(),
            "The address is kept in a file as plain text. If it has a key in it, open it in the form \
             and say so there.",
        ),
        says(
            "open",
            true,
            is_open,
            "With http:// all that is sent can be read on the way, also secrets. That is right only \
             for a service on this computer.",
        ),
        says(
            "old",
            false,
            is_old,
            "It is a service in the older way (SSE), which few agents take.",
        ),
        note(
            "filled",
            "Variables of the computer that uses the file. xmide does not look at yours, and took what \
             the file says for when there are none:",
            its.filled.clone(),
        ),
        note(
            "stay",
            "Variables of its own that an argument has as ${NAME}. That is given as it is written, \
             for the program to fill in, and not every one does:",
            its.stay.clone(),
        ),
        not_taken(&its.unknown),
    ];
    let all = all.into_iter().flatten();
    all.chain(letter_notes(&its.texts())).collect()
}

#[cfg(all(test, unix))]
mod tests;
