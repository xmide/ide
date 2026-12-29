//! What the agent was given, under the files that it edited and in the same list (decision-138): what
//! went with the user's prompts, the file of its role and the instruction files that there are for it.
//!
//! - What is not known is not there: a role without a file, one of an agent whose plugin does not say
//!   which option it is, anything of a subagent. The panel says the role by its name.
//! - Of an instruction file it is known that it is there and counts (decision-145), and not that the
//!   agent read it. What is in its context now is not said either.
//! - The role and the instruction files are looked for when the list opens, once, on another thread.
//!   They come after what went with the prompts: no row moves from under the pointer or the keys.

use std::ops::Range;
use std::path::{MAIN_SEPARATOR, Path, PathBuf};

use gpui::{
    AnyElement, Context, Div, Pixels, SharedString, Task, UniformListScrollHandle, Window, div,
    prelude::*, px, uniform_list,
};
use xm_agents::{InstructionList, InstructionRule, RoleList};
use xm_theme::{OneLine, ThemeColors};

use super::{AgentsPanel, Chosen, List, Whole, take_out};
use crate::agent_chat::{Chat, Sent};
use crate::agent_chosen_role::files_of;
use crate::agent_tool_parts::shown_path;
use crate::agents_panel::role::role_in;
use crate::agents_tab::instructions::{InstructionRow, row_of};
use crate::shown_folder::seen;
use crate::{AgentFiles, AgentRoles, Agents, DeclaredAgent, recent_folder_label};

pub(super) const ROW_HEIGHT: Pixels = px(24.0);
const READ_NOT_KNOWN: &str = "Whether it read the instructions is not known.";
const OF_BEFORE: &str = "The agent may not say all that went with the prompts of before.";

pub(in crate::agents_panel) struct Row {
    to: Sent,
    pub name: String,
    /// What it is, and that with more words beside the pointer.
    pub what: String,
    whole: &'static str,
    is_wrong: bool,
}

#[derive(Default)]
pub(in crate::agents_panel) struct Given {
    pub rows: Vec<Row>,
    pub notes: Vec<&'static str>,
    pub(super) scroll: UniformListScrollHandle,
    looking: Option<Task<()>>,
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
                is_wrong: false,
            }
        });
        Self {
            rows: rows.collect(),
            notes: Vec::from_iter(chat.is_of_before().then_some(OF_BEFORE)),
            ..Self::default()
        }
    }
}

fn of_roles(list: &RoleList, folder: &Path, id: &str) -> Vec<Row> {
    let (files, is_sure) = files_of(list, folder, id);
    let (what, whole) = match is_sure {
        true => ("role", "The role that it works as. A click opens it."),
        false => (
            "may be its role",
            "It works as a role of this name. That it is the one of this file is not known.",
        ),
    };
    let row = |path: PathBuf| Row {
        name: name_of(&path, folder),
        to: Sent::File(path),
        what: what.into(),
        whole,
        is_wrong: false,
    };
    files.into_iter().map(row).collect()
}

/// Those that count, or may.
fn of_instructions(list: &InstructionList) -> Vec<Row> {
    let all = list.places.iter();
    let all = all.flat_map(|place| place.files.iter().map(move |file| (place, file)));
    let counts = all.filter(|it| !matches!(it.1.rule, Some(InstructionRule::NotBeside(_))));
    let rows = counts.filter_map(|(place, file)| match row_of(file, place)? {
        InstructionRow::File {
            path,
            name,
            what,
            is_wrong,
            can_open: true,
        } => Some(Row {
            to: Sent::File(path),
            name,
            what: match (what.is_empty(), &place.root) {
                (false, _) => what,
                (true, Some(_)) => "instructions".into(),
                (true, None) => "your instructions".into(),
            },
            whole: "It is there for this agent, which reads such files by itself. That it read \
                    this one is not known. A click opens it.",
            is_wrong,
        }),
        _ => None,
    });
    rows.collect()
}

impl AgentsPanel {
    /// Looks for the role and the instruction files, for the list that was just opened.
    pub(super) fn look_for_given(&mut self, cx: &mut Context<Self>) {
        let agents = Agents::global(cx);
        let chat = self.chat.read(cx).chat();
        let Some(chat) = chat.filter(|it| it.open_subagent().is_none()) else {
            return;
        };
        let (key, folder) = (chat.agent.clone(), chat.folder.clone());
        let agent = agents.read(cx).agent(&key);
        let role = agent.and_then(|it| role_in(chat.options()?, it));
        let (workspace, root) = (self.workspace.clone(), folder.clone());
        let roles = role.map(|id| {
            let rows = move |list: &RoleList, _: &DeclaredAgent| Some(of_roles(list, &root, &id));
            AgentRoles::look_once(&key, &workspace, folder.clone(), rows, cx)
        });
        let rows = |list: &InstructionList, _: &DeclaredAgent| Some(of_instructions(list));
        let instructions = AgentFiles::look_once(&key, &workspace, folder, rows, cx);
        let looking = cx.spawn(async move |this, cx| {
            let roles = match roles {
                Some(roles) => roles.await,
                None => None,
            };
            let instructions = instructions.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if let Some(List { given, .. }) = &mut this.edited {
                    let are_there = !instructions.is_empty();
                    given.notes.extend(are_there.then_some(READ_NOT_KNOWN));
                    given.rows.extend(roles.unwrap_or_default());
                    given.rows.extend(instructions);
                    cx.notify();
                }
            });
        });
        if let Some(list) = &mut self.edited {
            list.given.looking = Some(looking);
        }
    }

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
                .text_color(match row.is_wrong {
                    true => colors.notification_warning,
                    false => colors.text_muted,
                })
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
