//! The page of the Agents tab that shows the agents of a file the user chose, with all that each
//! one runs, and keeps those the user takes, one by one, as custom agents (decision-129). What
//! of it is the file's is in the font of code, so that it is not taken for words of xmide.
//! What takes an agent is under all there is to read of it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Focusable, FontWeight, PathPromptOptions,
    ScrollHandle, SharedString, Stateful, Task, Window, div, prelude::*, px,
};
use xm_editor::EditorOptions;

use super::{AgentsTab, button, column, small};
use crate::agent_import::{AgentsFile, FoundAgent, Importable, read_file};
use crate::shown_folder::folder_name;

/// How long a click takes no agent after they came: it was for what was there before.
const NOT_YET: Duration = Duration::from_millis(500);

/// A file that agents are imported from.
pub(crate) struct Import {
    /// As it is shown.
    file: String,
    /// Or why there are none. `None` until it was read.
    found: Option<Result<AgentsFile, String>>,
    /// What became of those the user took, by where they are in the file: what each is called
    /// now, or why it was not kept.
    taken: HashMap<usize, Result<SharedString, String>>,
    /// When its agents came.
    since: Option<Instant>,
    /// Of this file: another one is seen from its start.
    scroll: ScrollHandle,
    _reading: Task<()>,
}

/// Something to know of what is imported. The names are the file's.
struct Note {
    id: &'static str,
    says: String,
    names: String,
    is_warning: bool,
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
                    import.since = Some(cx.background_executor().now());
                }
                cx.notify();
            });
        });
        self.drop_fields();
        self.problem = None;
        self.query.focus_handle(cx).focus(window);
        self.import = Some(Import {
            file: name,
            found: None,
            taken: HashMap::new(),
            since: None,
            scroll: ScrollHandle::new(),
            _reading: reading,
        });
        cx.notify();
    }

    /// Keeps the agent at `index` of the file, as it was shown.
    fn take_one(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(Import {
            found: Some(Ok(file)),
            taken,
            ..
        }) = &mut self.import
        else {
            return;
        };
        // A double click is not for two.
        if matches!(taken.get(&index), Some(Ok(_))) {
            return;
        }
        let Some(FoundAgent { agent: Ok(its), .. }) = file.agents.get(index) else {
            return;
        };
        let added = self.agents.update(cx, |agents, cx| {
            let key = agents.add_own(its.agent.clone(), cx)?;
            let name = agents.agent(&key).map(|it| it.name.clone());
            // Where the user goes when this is closed.
            self.chosen = Some(key);
            Ok(name.unwrap_or_default())
        });
        taken.insert(index, added);
        cx.notify();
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
                    .border_color(colors.surface_border)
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
                div().pb(px(12.0)).child(block)
            })
            .collect();
        div()
            .id("agents-import-page")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&import.scroll)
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
        let taken = import.taken.get(&index);
        let does = match taken {
            Some(Ok(name)) => div()
                .flex()
                .flex_wrap()
                .gap_2()
                .debug_selector(move || format!("agents-import-{index}-done"))
                .child("Imported as")
                .child(
                    in_code(font)
                        .debug_selector(move || format!("agents-import-{index}-done-name"))
                        .child(name.clone()),
                ),
            _ => div().flex().child(
                button("agents-import-one", "Import", cx)
                    .id(("agents-import-one", index))
                    .debug_selector(move || format!("agents-import-{index}"))
                    .on_click(cx.listener(move |this, click: &ClickEvent, _, cx| {
                        let since = this.import.as_ref().and_then(|it| it.since);
                        let now = cx.background_executor().now();
                        let is_new = since.is_none_or(|it| now.duration_since(it) < NOT_YET);
                        if is_meant(click) && !is_new {
                            this.take_one(index, cx);
                        }
                    })),
            ),
        };
        let refused = taken.and_then(|it| it.as_ref().err());
        let refused = refused.map(|why| {
            div()
                .debug_selector(move || format!("agents-import-{index}-not-kept"))
                .text_color(colors.notification_error)
                .child(format!("Not imported: {why}."))
        });
        let prefix = index.to_string();
        let notes = notes(agent);
        let notes = notes.iter().map(|it| render_note(&prefix, it, font, cx));
        block
            .child(render_command(index, agent, font, cx))
            .children(notes)
            .children(refused)
            .child(does)
    }
}

/// Whether a click is for what is there: not the rest of a double click, nor the one that
/// brings the window to the front.
fn is_meant(click: &ClickEvent) -> bool {
    click.click_count() == 1 && !click.first_focus()
}

/// For what is the file's.
fn in_code(font: &SharedString) -> Div {
    div().font_family(font.clone()).text_size(px(12.0))
}

fn render_note(of: &str, note: &Note, font: &SharedString, cx: &App) -> Div {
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
fn render_command(index: usize, agent: &Importable, font: &SharedString, cx: &App) -> Div {
    let colors = xm_theme::colors(cx);
    let lines = agent.command().into_iter().enumerate().map(|(at, text)| {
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
            .debug_selector(move || format!("agents-import-{index}-line-{at}"))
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
    let (variables, letters) = (agent.variables(), agent.other_letters());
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
    let signs = agent.has_signs().then(|| {
        let says = "Has characters that are not seen, or spaces in a row. Each has a sign here:";
        let signs = ["\u{fffd}", "\u{2423}"].map(str::to_owned);
        note("signs", true, says, &signs)
    });
    let letters = (!letters.is_empty()).then(|| {
        let says = "Has letters that can look like others:";
        note("letters", true, says, &letters)
    });
    let turned = agent.is_turned().then(|| {
        let says = "Has letters that are written from right to left, which can change the order \
                    in which it is seen.";
        note("turned", true, says, &[])
    });
    let unknown = not_taken(&agent.unknown);
    let all = [variables, secrets, unknown, signs, letters, turned];
    all.into_iter().flatten().collect()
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

#[cfg(all(test, unix))]
mod tests;
