//! What the agent was given, under the files that it edited and in the same list (decision-138): what
//! went with the user's prompts. What is not known is not there, as anything of a subagent, and what
//! is in its context now is not said either.
//!
//! The rows are made when the list opens, and others are only added after them: none moves from under
//! the pointer or the keys.

use std::ops::Range;
use std::path::{MAIN_SEPARATOR, Path};

use gpui::{
    AnyElement, Context, Div, Pixels, SharedString, UniformListScrollHandle, Window, div,
    prelude::*, px, uniform_list,
};
use xm_theme::{OneLine, ThemeColors};

use super::{AgentsPanel, Chosen, List, Whole, take_out};
use crate::agent_chat::{Chat, Sent};
use crate::agent_tool_parts::shown_path;
use crate::recent_folder_label;
use crate::shown_folder::seen;

pub(super) const ROW_HEIGHT: Pixels = px(24.0);
const OF_BEFORE: &str = "The agent may not say all that went with the prompts of before.";

pub(in crate::agents_panel) struct Row {
    to: Sent,
    pub name: String,
    /// What it is, and that with more words beside the pointer.
    pub what: String,
    whole: &'static str,
}

#[derive(Default)]
pub(in crate::agents_panel) struct Given {
    pub rows: Vec<Row>,
    pub notes: Vec<&'static str>,
    pub(super) scroll: UniformListScrollHandle,
}

/// A path, from the folder of the chat or else from that of the user.
fn name_of(path: &Path, folder: &Path) -> String {
    match path.starts_with(folder) {
        true => shown_path(path, folder),
        false => seen(&recent_folder_label(path)),
    }
}

impl Given {
    /// What went with the prompts until now.
    pub(super) fn of(chat: &Chat) -> Self {
        let mut pictures = 0;
        let rows = chat.sent_files().iter().map(|sent| {
            let (name, whole) = match sent {
                Sent::File(path) => (
                    name_of(path, &chat.folder),
                    "It went with a prompt. A click opens it.",
                ),
                Sent::Picture(..) => {
                    pictures += 1;
                    let whole = "A click goes to the prompt that it went with.";
                    (format!("Picture {pictures}"), whole)
                }
            };
            Row {
                to: sent.clone(),
                name,
                what: "in a prompt".into(),
                whole,
            }
        });
        Self {
            rows: rows.collect(),
            notes: Vec::from_iter(chat.is_of_before().then_some(OF_BEFORE)),
            ..Self::default()
        }
    }
}

impl AgentsPanel {
    pub(super) fn open_given(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.edited.as_ref().and_then(|it| it.given.rows.get(at));
        match row.map(|it| it.to.clone()) {
            None => {}
            Some(Sent::Picture(session, entry)) => self.go_to_edit((session, entry), window, cx),
            Some(Sent::File(path)) => {
                self.close_list(take_out, window, cx);
                self.in_main_window(cx, move |it, window, cx| it.open_file(path, window, cx));
            }
        }
    }

    /// The part of the list, with its heading if there is something over it.
    pub(super) fn render_given(
        &self,
        given: &Given,
        height: Pixels,
        has_heading: bool,
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let rows = cx.processor(|this, range, _, cx| this.render_given_rows(range, cx));
        let rows = uniform_list("agent-given-rows", given.rows.len(), rows);
        let rows = rows.track_scroll(given.scroll.clone()).h(height);
        let part = div().debug_selector(|| "agent-given".into());
        let part = part.text_color(colors.text_muted).when(has_heading, |it| {
            let heading = div().px(px(10.0)).pt_1().child("Given");
            it.mt_1()
                .border_t_1()
                .border_color(colors.border)
                .child(heading)
        });
        let notes = div().px(px(10.0)).pt_1().children(given.notes.clone());
        let part = part.child(div().text_color(colors.text).child(rows));
        (!given.rows.is_empty()).then(|| part.child(notes))
    }

    fn render_given_rows(&self, range: Range<usize>, cx: &Context<Self>) -> Vec<AnyElement> {
        let colors = xm_theme::colors(cx);
        let Some(List { given, chosen, .. }) = &self.edited else {
            return Vec::new();
        };
        let row = |at: usize| {
            let row = given.rows.get(at)?;
            let path = row.name.rsplit_once(MAIN_SEPARATOR);
            let (folder, name) = path.unwrap_or(("", &row.name));
            let whole = Whole::of(&row.name, row.whole.into(), &self.code_font);
            // It is cut before the name.
            let mut folder = div().min_w_0().one_line(folder.to_owned());
            folder.style().flex_shrink = Some(1000.0);
            let place = div().flex_1().min_w_0().flex().items_center().gap_2();
            let place = place
                .font_family(self.code_font.clone())
                .child(div().min_w_0().one_line(name.to_owned()))
                .child(folder.text_size(px(11.0)).text_color(colors.text_muted));
            let what = div().max_w(gpui::relative(0.6)).flex_none();
            let what = what
                .text_size(px(11.0))
                .text_color(colors.text_muted)
                .one_line(row.what.clone());
            let row = xm_theme::popup_row(*chosen == Chosen::Given(at), cx)
                .id(SharedString::from(format!("given-{at}")))
                .debug_selector(|| format!("agent-given-{at}"))
                .w_full()
                .h(ROW_HEIGHT)
                .px(px(10.0))
                .gap_2()
                .child(place)
                .child(what)
                .tooltip(move |_, cx| cx.new(|_| whole.clone()).into())
                .on_click(cx.listener(move |this, _, window, cx| this.open_given(at, window, cx)));
            Some(row.into_any_element())
        };
        range.filter_map(row).collect()
    }
}
