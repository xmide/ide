//! The page that shows the servers of a file the user chose (`connector_import.rs`). Nothing is made
//! or started, and the file stays as it is.

use std::path::PathBuf;

use gpui::{
    App, Context, Div, FontWeight, KeyDownEvent, PathPromptOptions, ScrollHandle, SharedString,
    Task, Window, div, prelude::*, px,
};
use xm_editor::EditorOptions;

use super::super::import::{Place, in_code, render_command};
use super::super::{AgentsTab, button, column, small};
use crate::connector_import::{ConnectorsFile, Importable, read_file};
use crate::shown_folder::folder_name;

/// A file that connectors are imported from.
pub(super) struct FromFile {
    /// As it is shown.
    file: String,
    /// Or why there are none. `None` until it was read.
    found: Option<Result<ConnectorsFile, String>>,
    place: Place,
    _reading: Task<()>,
}

impl FromFile {
    fn count(&self) -> usize {
        let file = self.found.as_ref().and_then(|it| it.as_ref().ok());
        file.map_or(0, |it| it.servers.len())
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
        if !self.connectors.is_open {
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
                    from.found = Some(found);
                    from.place.came(cx);
                }
                cx.notify();
            });
        });
        self.problem = None;
        self.connectors.from_file = Some(FromFile {
            file: name,
            found: None,
            place: Place::default(),
            _reading: reading,
        });
        self.connectors.focus.focus(window);
        cx.notify();
    }

    /// A key for the page of the file.
    pub(super) fn key_in_file(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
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
        } else if let Some(last) = from.count().checked_sub(1) {
            from.place.goes(key, last, cx);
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
        let head = head
            .child(
                "What is in this font is as the file has it: a program can \
                 do all that you can on this computer. Importing starts nothing. It makes a copy, so \
                 a later change of the file changes nothing here.",
            )
            .child(small(cx).child(
                "Up and down go through them, and Escape closes.",
            ));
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
                Ok(its) => block.child(render_server(index, its, &font, cx)),
                Err(why) => block.child(
                    div()
                        .debug_selector(move || format!("connectors-import-{index}-refused"))
                        .text_color(colors.notification_error)
                        .child(format!("Cannot be imported: {why}.")),
                ),
            };
            all.push(div().pb(px(12.0)).child(block));
        }
        all.push(done);
        all
    }
}

/// What a server is: the program with its arguments, or the address.
fn render_server(index: usize, its: &Importable, font: &SharedString, cx: &App) -> Div {
    let lines = match &its.address {
        Some(address) => vec![address.clone()],
        None => its.command(),
    };
    render_command(&format!("connectors-import-{index}"), lines, font, cx)
}

impl FromFile {
    pub(super) fn scroll(&self) -> &ScrollHandle {
        &self.place.scroll
    }
}

#[cfg(all(test, unix))]
mod tests;
