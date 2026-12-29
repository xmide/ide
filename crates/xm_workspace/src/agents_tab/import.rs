//! The page of the Agents tab that shows the agents of a file the user chose, with all that each
//! one runs, and keeps those the user takes, one by one, as custom agents (decision-129). What
//! of it is the file's is in the font of code, so that it is not taken for words of xmide.
//! What takes an agent is under all there is to read of it.
//!
//! With the keyboard nothing is marked at first, and no key counts in the first half second but
//! Escape: the Enter that chose the file takes no agent. Enter takes the marked one only when
//! its end is in the page, and goes on down until then; not in the half second after that, for
//! what came into the page was not read yet.
//!
//! One that was imported can be taken back while the page is there: only as it was kept, so one
//! that somebody changed since stays, and none that has a chat. xmide does not remember it
//! after that: then it is removed on its own page.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, FontWeight, KeyDownEvent, PathPromptOptions, Pixels,
    ScrollHandle, SharedString, Stateful, Task, Window, div, point, prelude::*, px,
};
use xm_editor::EditorOptions;
use xm_project::OwnAgent;

use super::{AgentsTab, button, column, small};
use crate::agent_import::{AgentsFile, Importable, has_signs, other_letters, read_file};
use crate::agent_request::is_turned;
use crate::folder_window::workspaces;
use crate::shown_folder::folder_name;
use crate::{AgentKey, Agents, Workspace};

/// How long a click takes no agent after they came: it was for what was there before.
pub(super) const NOT_YET: Duration = Duration::from_millis(500);

/// What is between an agent and the next one.
const BETWEEN: Pixels = px(12.0);

/// A file that agents are imported from.
pub(crate) struct Import {
    /// As it is shown.
    file: String,
    /// Or why there are none. `None` until it was read.
    found: Option<Result<AgentsFile, String>>,
    /// Those the user took, by where they are in the file, each as it was kept.
    taken: HashMap<usize, (AgentKey, OwnAgent)>,
    not_done: Option<NotDone>,
    /// Enter takes the marked one.
    place: Place,
    _reading: Task<()>,
}

/// Where the user is in the page of a file that has a number of things under some words over all of
/// them. Nothing is done with one by a key before all of it was in the page for a moment, as
/// somebody else may have written the file.
#[derive(Default)]
pub(super) struct Place {
    /// The one that the keys are for.
    pub marked: Option<usize>,
    /// When they came.
    since: Option<Instant>,
    /// When a key last went to another place of the page.
    moved: Option<Instant>,
    /// Of this file: another one is seen from its start.
    pub scroll: ScrollHandle,
}

/// Why an agent of the file was not imported, or not taken back.
struct NotDone {
    index: usize,
    is_undo: bool,
    why: String,
}

/// Something to know of what is imported. The names are the file's.
pub(super) struct Note {
    pub id: &'static str,
    pub says: String,
    pub names: String,
    pub is_warning: bool,
}

impl AgentsTab {
    pub(super) fn render_import_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        button("agents-import", "Import...", cx).on_click(cx.listener(
            |this, click: &ClickEvent, window, cx| {
                if is_meant(click) {
                    this.ask_for_file(window, cx);
                }
            },
        ))
    }

    /// Whether the agent that is shown may be left for a file. What was refused, and the user
    /// leaves all the same, is not told once more after the dialog; but it stays until a file is
    /// chosen, as the dialog can be cancelled.
    fn may_ask(&mut self, cx: &mut Context<Self>) -> bool {
        let may = self.may_leave(cx);
        if may && !self.refused.is_empty() {
            self.is_held = true;
        }
        may
    }

    fn ask_for_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_ask(cx) {
            return;
        }
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Show Its Agents".into()),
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
                let _ = this.update_in(cx, |this, window, cx| this.show_file(path, window, cx));
            }
        })
        .detach();
    }

    /// Reads the agents of `file` on another thread, and shows them. Nothing is kept yet.
    pub(crate) fn show_file(&mut self, file: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // What was typed while the dialog was there.
        if !self.may_leave(cx) {
            return;
        }
        let name = folder_name(&file);
        let read = cx.background_spawn(async move { read_file(&file) });
        let reading = cx.spawn(async move |this, cx| {
            let found = read.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(import) = &mut this.import {
                    import.found = Some(found);
                    import.place.came(cx);
                }
                cx.notify();
            });
        });
        self.drop_fields();
        self.connectors.is_open = false;
        self.problem = None;
        self.import_focus.focus(window);
        self.import = Some(Import {
            file: name,
            found: None,
            taken: HashMap::new(),
            not_done: None,
            place: Place::default(),
            _reading: reading,
        });
        cx.notify();
    }

    /// Keeps the agent at `index` of the file, as it was shown.
    fn take_one(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(import) = &mut self.import else {
            return;
        };
        // A double click is not for two.
        if import.kept(index, self.agents.read(cx)).is_some() {
            return;
        }
        let Some(agent) = import.agent(index).map(|it| it.agent.clone()) else {
            return;
        };
        let added = self.agents.update(cx, |agents, cx| {
            let key = agents.add_own(agent, cx)?;
            let its = agents.own(&key).cloned().unwrap_or_default();
            Ok::<_, String>((key, its))
        });
        import.not_done = match added {
            Ok((key, its)) => {
                // Where the user goes when this is closed, and the list once it was looked for.
                (self.chosen, self.is_new) = (Some(key.clone()), true);
                import.taken.insert(index, (key, its));
                None
            }
            Err(why) => Some(NotDone {
                index,
                is_undo: false,
                why: format!("Not imported: {why}."),
            }),
        };
        cx.notify();
    }

    /// Takes back the agent that was made of the one at `index`, if it is still there.
    fn undo_one(&mut self, index: usize, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        // Later: while a window handles a key or a click its chat cannot be asked for.
        cx.defer(move |cx| {
            let _ = this.update(cx, |this, cx| {
                let Some(import) = &mut this.import else {
                    return;
                };
                let is_there = import.kept(index, this.agents.read(cx)).is_some();
                let taken = import.taken.get(&index).filter(|_| is_there);
                let Some((key, its)) = taken else {
                    return;
                };
                let undone = match has_chat(key, cx) {
                    true => Err("there is a chat with it. Leave that first".into()),
                    false => this.agents.update(cx, |it, cx| it.undo_add(key, its, cx)),
                };
                import.not_done = undone.err().map(|why: String| NotDone {
                    index,
                    is_undo: true,
                    why: format!("Not undone: {why}."),
                });
                cx.notify();
            });
        });
    }

    /// A key for the page: see the start of this file.
    pub(super) fn import_key(
        &mut self,
        event: &KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let is_ours = matches!(key, "up" | "down" | "enter" | "backspace" | "escape");
        let Some(import) = &mut self.import else {
            return;
        };
        if !is_ours || event.keystroke.modifiers.modified() {
            return;
        }
        cx.notify();
        if key == "escape" {
            self.import = None;
            return;
        }
        let Some(Ok(file)) = &import.found else {
            return;
        };
        let last = file.agents.len() - 1;
        // One that is held was for something else, or for the one before. macOS says it of
        // Enter; of Backspace it does not, and a second one finds nothing to undo.
        if import.place.goes(key, last, cx) || event.is_held {
            return;
        }
        match (key, import.place.goes_to_end(cx)) {
            ("enter", Some(at)) => self.take_one(at, cx),
            ("backspace", Some(at)) => self.undo_one(at, cx),
            _ => {}
        }
    }

    pub(super) fn render_import(
        &self,
        import: &Import,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = xm_theme::colors(cx);
        let close =
            button("agents-import-close", "Done", cx).on_click(cx.listener(|this, _, _, cx| {
                this.import = None;
                cx.notify();
            }));
        let title = div()
            .text_size(px(18.0))
            .font_weight(FontWeight::BOLD)
            .child("Import agents");
        let font = EditorOptions::of_window(window.window_handle().window_id(), None, cx);
        let font = font.font_family;
        let head = column(10.0).child(title).child(
            in_code(&font)
                .debug_selector(|| "agents-import-file".into())
                .child(import.file.clone()),
        );
        let (head, agents) = match &import.found {
            None => (head.child("Reading it..."), &[][..]),
            Some(Err(why)) => {
                let why = div()
                    .debug_selector(|| "agents-import-problem".into())
                    .text_color(colors.notification_error)
                    .child(format!("No agents can be imported from this file: {why}."));
                (head.child(why), &[][..])
            }
            Some(Ok(file)) => {
                let head = head
                    .child(
                        "Look at what each one runs, which is in this font as the file has it: \
                         it can do all that you can on this computer. Importing starts nothing. \
                         It copies the agent, with its arguments and the values of the variables \
                         that are named, into a file of xmide on this computer that is not \
                         encrypted: leave out one that has a key in them.",
                    )
                    .child(small(cx).child(
                        "Up and down mark an agent. Enter goes on to its end and then imports \
                         it, Backspace undoes that, and Escape closes.",
                    ))
                    .children(
                        not_taken(&file.unknown).map(|it| render_note("head", &it, &font, cx)),
                    );
                (head, &file.agents[..])
            }
        };
        let agents: Vec<_> = agents
            .iter()
            .enumerate()
            .map(|(index, it)| {
                let name = div()
                    .font_family(font.clone())
                    .font_weight(FontWeight::SEMIBOLD)
                    .debug_selector(move || format!("agents-import-{index}-name"))
                    .child(it.name.clone());
                let block = column(8.0)
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(match import.place.marked == Some(index) {
                        true => colors.accent,
                        false => colors.surface_border,
                    })
                    .debug_selector(move || format!("agents-import-{index}-block"))
                    .child(name);
                let block = match &it.agent {
                    Ok(agent) => self.render_found(block, index, agent, import, &font, cx),
                    Err(why) => {
                        let why = format!("Cannot be imported: {why}.");
                        let why = div().text_color(colors.notification_error).child(why);
                        let selector = move || format!("agents-import-{index}-refused");
                        block.child(why.debug_selector(selector))
                    }
                };
                div().pb(BETWEEN).child(block)
            })
            .collect();
        div()
            .id("agents-import-page")
            .debug_selector(|| "agents-import-page".into())
            .track_focus(&self.import_focus)
            .on_key_down(cx.listener(Self::import_key))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&import.place.scroll)
            .when(self.is_narrow, |page| {
                page.border_t_1().border_color(colors.surface_border)
            })
            .px(px(24.0))
            .pt(px(if self.is_narrow { 14.0 } else { 4.0 }))
            .pb(px(24.0))
            .child(head.pb(px(16.0)))
            .children(agents)
            .child(div().flex().child(close))
            .into_any_element()
    }

    /// What there is to know of an agent, and under all of it what takes it.
    fn render_found(
        &self,
        block: Div,
        index: usize,
        agent: &Importable,
        import: &Import,
        font: &SharedString,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = xm_theme::colors(cx);
        let agents = self.agents.read(cx);
        let kept = import.kept(index, agents).and_then(|it| agents.agent(it));
        let does = match kept {
            Some(kept) => column(6.0)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .debug_selector(move || format!("agents-import-{index}-done"))
                        .child("Imported as")
                        .child(
                            in_code(font)
                                .debug_selector(move || format!("agents-import-{index}-done-name"))
                                .child(kept.name.clone()),
                        )
                        .child(
                            button("agents-import-undo", "Undo", cx)
                                .id(("agents-import-undo", index))
                                .debug_selector(move || format!("agents-import-{index}-undo"))
                                .on_click(cx.listener(move |this, click: &ClickEvent, _, cx| {
                                    if is_meant(click) {
                                        this.undo_one(index, cx);
                                    }
                                })),
                        ),
                )
                .child(
                    small(cx)
                        .debug_selector(move || format!("agents-import-{index}-undo-what"))
                        .child(
                            "Undo deletes this agent from xmide, with what was copied of it. The \
                             file you chose and the programs stay.",
                        ),
                ),
            None => div().flex().child(
                button("agents-import-one", "Import", cx)
                    .id(("agents-import-one", index))
                    .debug_selector(move || format!("agents-import-{index}"))
                    .on_click(cx.listener(move |this, click: &ClickEvent, _, cx| {
                        let import = this.import.as_ref();
                        if is_meant(click) && import.is_some_and(|it| it.place.is_still(cx)) {
                            this.take_one(index, cx);
                        }
                    })),
            ),
        };
        let not_done = import.not_done(index, agents).map(|why| {
            div()
                .debug_selector(move || format!("agents-import-{index}-not-done"))
                .text_color(colors.notification_error)
                .child(why.to_owned())
        });
        let prefix = index.to_string();
        let mut notes = notes(agent);
        notes.extend(import.there_already(index, agents));
        let notes = notes.iter().map(|it| render_note(&prefix, it, font, cx));
        block
            .child(render_command(
                &format!("agents-import-{index}"),
                agent.command(),
                font,
                cx,
            ))
            .children(notes)
            .children(not_done)
            .child(does)
    }
}

impl Import {
    fn agent(&self, index: usize) -> Option<&Importable> {
        let file = self.found.as_ref()?.as_ref().ok()?;
        file.agents.get(index)?.agent.as_ref().ok()
    }

    /// The agent that was made of the one at `index`, if it is still there.
    fn kept(&self, index: usize, agents: &Agents) -> Option<&AgentKey> {
        let (key, _) = self.taken.get(&index)?;
        agents.own(key).map(|_| key)
    }

    /// Why the last thing asked of the one at `index` was not done. Of an undo only while its
    /// agent is there: it can be removed elsewhere after that.
    fn not_done(&self, index: usize, agents: &Agents) -> Option<&str> {
        let is_kept = self.kept(index, agents).is_some();
        let last = self.not_done.as_ref();
        let last = last.filter(|it| it.index == index && it.is_undo == is_kept);
        last.map(|it| &*it.why)
    }

    /// What there is already of the agent at `index`, if it was not imported.
    fn there_already(&self, index: usize, agents: &Agents) -> Vec<Note> {
        let agent = self.agent(index).map(|it| &it.agent);
        let agent = agent.filter(|_| self.kept(index, agents).is_none());
        agent.map_or_else(Vec::new, |it| there_already(it, agents))
    }
}

impl Place {
    /// What is in the file is there now.
    pub fn came(&mut self, cx: &App) {
        self.since = Some(cx.background_executor().now());
    }

    /// Whether what is in the page was there for a moment, for the user to have seen it.
    pub fn is_still(&self, cx: &App) -> bool {
        let now = cx.background_executor().now();
        let is_past = |it: Instant| now.duration_since(it) >= NOT_YET;
        self.since.is_some_and(is_past) && self.moved.is_none_or(is_past)
    }

    /// Up and down, in a page whose last one is at `last`. Whether `key` is one of them, or nothing
    /// is for a key yet.
    pub fn goes(&mut self, key: &str, last: usize, cx: &App) -> bool {
        let now = cx.background_executor().now();
        if self.since.is_none_or(|it| now.duration_since(it) < NOT_YET) {
            return true;
        }
        let before = self.scroll.offset();
        match (key, self.marked) {
            ("down", at) => self.mark(at.map_or(0, |at| last.min(at + 1))),
            ("up", Some(at)) if at > 0 => self.mark(at - 1),
            // The words over them.
            ("up", _) => self.scroll.set_offset(point(px(0.0), px(0.0))),
            _ => return false,
        }
        if self.scroll.offset() != before {
            self.moved = Some(now);
        }
        true
    }

    /// Marks the one at `index`, and goes to where it starts.
    fn mark(&mut self, index: usize) {
        self.marked = Some(index);
        // After the words over all of them.
        if let Some(its) = self.scroll.bounds_for_item(index + 1) {
            let up = self.scroll.bounds().top() - its.top();
            self.scroll.set_offset(point(px(0.0), up));
        }
    }

    /// The marked one, if its end is in the page and was for a moment. If it is not, goes on down to
    /// it, or back to its start if the user scrolled past it.
    pub fn goes_to_end(&mut self, cx: &App) -> Option<usize> {
        let index = self.marked?;
        let its = self.scroll.bounds_for_item(index + 1)?;
        let (page, offset) = (self.scroll.bounds(), self.scroll.offset());
        // Without what is between it and the next one.
        let end = its.bottom() - BETWEEN + offset.y;
        let below = end - page.bottom();
        if end <= page.top() {
            self.mark(index);
        } else if below > px(1.0) {
            let step = below.min(page.size.height * 0.8);
            self.scroll.set_offset(point(offset.x, offset.y - step));
        } else {
            return self.is_still(cx).then_some(index);
        }
        if self.scroll.offset() != offset {
            self.moved = Some(cx.background_executor().now());
        }
        None
    }
}

/// Whether a window has a chat with an agent.
fn has_chat(key: &AgentKey, cx: &App) -> bool {
    workspaces(cx).iter().any(|(it, _)| {
        let mut chats = it.read(cx).all_agent_chats(cx);
        chats.any(|it| it.read(cx).chat().is_some_and(|it| it.agent == *key))
    })
}

/// Whether a click is for what is there: not the rest of a double click, nor the one that
/// brings the window to the front.
pub(super) fn is_meant(click: &ClickEvent) -> bool {
    click.click_count() == 1 && !click.first_focus()
}

/// For what is the file's.
pub(super) fn in_code(font: &SharedString) -> Div {
    div().font_family(font.clone()).text_size(px(12.0))
}

pub(super) fn render_note(of: &str, note: &Note, font: &SharedString, cx: &App) -> Div {
    let selector = format!("agents-import-{of}-{}", note.id);
    let names = format!("{selector}-names");
    let names = (!note.names.is_empty()).then(|| {
        in_code(font)
            .debug_selector(move || names)
            .child(note.names.clone())
    });
    let says = div().debug_selector(move || selector);
    let warning = xm_theme::colors(cx).notification_warning;
    small(cx)
        .when(note.is_warning, |it| it.text_color(warning))
        .child(says.child(note.says.clone()))
        .children(names)
}

/// The whole of what is run: the program, and each argument under it with its number, so that a
/// space in one, or a line that goes on under itself, is not taken for the start of another.
pub(super) fn render_command(
    prefix: &str,
    lines: Vec<String>,
    font: &SharedString,
    cx: &App,
) -> Div {
    let colors = xm_theme::colors(cx);
    let lines = lines.into_iter().enumerate().map(|(at, text)| {
        let selector = format!("{prefix}-line-{at}");
        let number = (at > 0).then(|| {
            div()
                .flex_none()
                .w(px(20.0))
                .text_color(colors.text_muted)
                .child(at.to_string())
        });
        let text = div()
            .flex_1()
            .min_w_0()
            .debug_selector(move || selector)
            .child(text);
        div().flex().gap_2().children(number).child(text)
    });
    div()
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(5.0))
        .bg(colors.input_background)
        .child(in_code(font).flex().flex_col().gap(px(2.0)).children(lines))
}

/// What else there is to know of it before it is imported.
fn notes(agent: &Importable) -> Vec<Note> {
    let note = |id, is_warning, says: &str, names: &[String]| Note {
        id,
        says: says.into(),
        names: names.join(", "),
        is_warning,
    };
    let variables = agent.variables();
    let variables = (!variables.is_empty()).then(|| {
        let says = "Variables it is given. They can change which programs run and where what they \
                    send goes. Their values are in the file, and on its page once it is imported:";
        note("variables", false, says, &variables)
    });
    let secrets = (!agent.secrets.is_empty()).then(|| {
        let says = "Variables that are not copied, as they look like secrets. It may not work \
                    without them. They go to the system's keychain, which xmide cannot use yet:";
        note("secrets", false, says, &agent.secrets)
    });
    let unknown = not_taken(&agent.unknown);
    let all = [variables, secrets, unknown].into_iter().flatten();
    all.chain(letter_notes(&agent.texts())).collect()
}

/// What there is to know of the letters in the `texts` that are shown.
pub(super) fn letter_notes(texts: &str) -> impl Iterator<Item = Note> {
    let note = |id, says: &str, names: &[String]| Note {
        id,
        says: says.into(),
        names: names.join(", "),
        is_warning: true,
    };
    let letters = other_letters(texts);
    let signs = has_signs(texts).then(|| {
        let says = "Has characters that are not seen, or spaces in a row. Each has a sign here:";
        let signs = ["\u{fffd}", "\u{2423}"].map(str::to_owned);
        note("signs", says, &signs)
    });
    let letters = (!letters.is_empty()).then(|| {
        let says = "Has letters that can look like others:";
        note("letters", says, &letters)
    });
    let turned = is_turned(texts).then(|| {
        let says = "Has letters that are written from right to left, which can change the order \
                    in which it is seen.";
        note("turned", says, &[])
    });
    [signs, letters, turned].into_iter().flatten()
}

/// What there is already of `agent`, which was not imported.
fn there_already(agent: &OwnAgent, agents: &Agents) -> Vec<Note> {
    let (same, free) = (agents.same_as(agent), agents.free_name(&agent.name));
    let alike = agents.alike(&agent.name);
    let taken = (free != agent.name).then_some(free);
    let note = |id, says: &str, names: Vec<String>| {
        (!names.is_empty()).then(|| Note {
            id,
            says: says.into(),
            names: names.join(", "),
            is_warning: true,
        })
    };
    let same = note(
        "same",
        "Once imported it has the same command, arguments and variables as:",
        same,
    );
    let taken = note(
        "taken",
        "An agent of this name is there already. If you import this one, it is called:",
        taken.into_iter().collect(),
    );
    let alike = note("alike", "Its name looks like that of another agent:", alike);
    [same, taken, alike].into_iter().flatten().collect()
}

fn not_taken(names: &[String]) -> Option<Note> {
    let is_mcp = names.iter().any(|it| it.to_lowercase().contains("mcp"));
    let says = match is_mcp {
        true => {
            "Not taken, as xmide does not use it. No MCP server is taken from this file either:"
        }
        false => "Not taken, as xmide does not use it:",
    };
    (!names.is_empty()).then(|| Note {
        id: "unknown",
        says: says.into(),
        names: names.join(", "),
        is_warning: false,
    })
}

impl Workspace {
    /// Agents: Import Agents from a File. Goes to the Agents tab, and asks for the file.
    pub fn import_agents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_agents(window, cx);
        if let Some(tab) = self.agents_tab.as_ref().and_then(|it| it.upgrade()) {
            tab.update(cx, |tab, cx| tab.ask_for_file(window, cx));
        }
    }
}

#[cfg(all(test, unix))]
mod tests;
