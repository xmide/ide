//! The files with instructions of the chosen agent in the Agents tab, over its roles: those there
//! are of the user and in each folder of the project (decision-145). One opens in the editor.
//!
//! Nothing in them is looked at, and it is never said that the agent read one: only which are there,
//! and which it skips beside another by the rule its plugin says. Of those that are not there
//! nothing is said where there is one. Where the plugin names none that is said, as the agent may
//! have some all the same.

use std::path::{Path, PathBuf};

use gpui::{
    Context, Div, FocusHandle, Focusable, FontWeight, KeyDownEvent, Stateful, Window, div,
    prelude::*, px,
};
use xm_agents::{
    InstructionFile, InstructionList, InstructionPlace, InstructionRule, InstructionState,
};
use xm_theme::OneLine;

use super::roles::{PLACINGS, ROW_HEIGHT, folder_name, next_row};
use super::{AgentsTab, Held, column, section, small};
use crate::shown_folder::seen;
use crate::{DeclaredAgent, NoRoles, Workspace, recent_folder_label};

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum InstructionRow {
    /// Whose the files after it are.
    Place(String),
    /// There is none, or none is named.
    None(String),
    File {
        path: PathBuf,
        name: String,
        /// What there is to say of it, in a few words, if anything.
        what: String,
        is_wrong: bool,
        /// Not what is no file: opening a pipe waits for ever.
        can_open: bool,
    },
}

pub(crate) struct InstructionsPart {
    pub(super) held: Held<InstructionList>,
    pub(crate) rows: Vec<InstructionRow>,
    /// The row that Enter opens.
    chosen: usize,
    pub(super) focus: FocusHandle,
    /// The list gets the keyboard once it is there.
    to_focus: bool,
    /// In how many of the next frames the page still goes to the section, and then to the row that
    /// is chosen.
    to_place: u8,
    to_show: u8,
}

impl InstructionsPart {
    pub(super) fn new(cx: &mut Context<AgentsTab>) -> Self {
        Self {
            held: None,
            rows: Vec::new(),
            chosen: 0,
            focus: cx.focus_handle(),
            to_focus: false,
            to_place: 0,
            to_show: 0,
        }
    }

    /// The file of the row `at`, if it has one.
    fn file(&self, at: usize) -> Option<&Path> {
        match self.rows.get(at)? {
            InstructionRow::File { path, .. } => Some(path),
            InstructionRow::Place(_) | InstructionRow::None(_) => None,
        }
    }
}

/// What a file is called: in a folder of the project from there, and one of the user whole.
fn name_of(path: &Path, place: &InstructionPlace) -> String {
    let inside = place.root.as_ref().map(|root| path.strip_prefix(root));
    match inside {
        Some(Ok(inside)) => seen(&inside.to_string_lossy()),
        _ => seen(&recent_folder_label(path)),
    }
}

/// The row of a file, if there is one.
pub(crate) fn row_of(file: &InstructionFile, place: &InstructionPlace) -> Option<InstructionRow> {
    let what = match (&file.state, &file.rule) {
        (InstructionState::NotThere, _) => return None,
        (InstructionState::BrokenLink, _) => "a link to nothing".into(),
        (InstructionState::Outside(real), _) => {
            let real = seen(&recent_folder_label(real));
            format!("a link out of the project, to {real}")
        }
        (InstructionState::Wrong(why), _) => seen(why),
        (InstructionState::File { .. }, Some(InstructionRule::NotBeside(by))) => {
            format!("skipped while {} is there", name_of(by, place))
        }
        (InstructionState::File { .. }, Some(InstructionRule::NotKnown(by))) => {
            let is_empty = |it: &InstructionFile| {
                it.path == *by && matches!(it.state, InstructionState::File { .. })
            };
            let by = name_of(by, place);
            match place.files.iter().any(is_empty) {
                true => format!("may be skipped, as {by} is empty"),
                // What is the matter with that one is in its own row.
                false => format!("may be skipped because of {by}"),
            }
        }
        (InstructionState::File { size, real }, _) => {
            let mut before = place.files.iter().take_while(|it| it.path != file.path);
            let same = before.find(
                |it| matches!(&it.state, InstructionState::File { real: its, .. } if its == real),
            );
            match same {
                Some(same) => format!("same file as {}", name_of(&same.path, place)),
                None if *size == 0 => "empty".into(),
                None => String::new(),
            }
        }
    };
    Some(InstructionRow::File {
        path: file.path.clone(),
        name: name_of(&file.path, place),
        what,
        is_wrong: file.rule.is_none(),
        can_open: matches!(
            file.state,
            InstructionState::File { .. } | InstructionState::Outside(_)
        ),
    })
}

impl AgentsTab {
    /// Makes the rows, from what was found.
    pub(super) fn list_instructions(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let part = &mut self.instructions;
        let chosen = part.file(part.chosen).map(Path::to_path_buf);
        // One of the user is there twice if the project has the folder of the user.
        let over = (0..part.chosen).filter(|at| part.file(*at) == chosen.as_deref());
        let nth = over.count();
        part.rows = Vec::new();
        let found = part.held.as_ref().and_then(|it| it.1.read(cx).found());
        let Some(Ok(list)) = found else { return };
        for place in &list.places {
            part.rows.push(InstructionRow::Place(match &place.root {
                None => "Yours".into(),
                Some(root) => format!("Of the project {}", folder_name(root)),
            }));
            if place.files.is_empty() {
                let none = "The plugin names none, so xmide does not look for any.";
                part.rows.push(InstructionRow::None(none.into()));
                continue;
            }
            let mut rows = place.files.iter().filter_map(|it| row_of(it, place));
            let first = rows.next().unwrap_or_else(|| {
                let names = place.files.iter().map(|it| name_of(&it.path, place));
                let names: Vec<_> = names.collect();
                InstructionRow::None(format!("None. Looked for {}.", names.join(", ")))
            });
            part.rows.push(first);
            part.rows.extend(rows);
        }
        // The same file also when others came before it, or else the first one.
        let all = || (0..part.rows.len()).filter(|at| part.file(*at).is_some());
        let same = all().filter(|at| part.file(*at) == chosen.as_deref());
        let same = same.take(nth + 1).last();
        part.chosen = same.or_else(|| all().next()).unwrap_or(0);
    }

    fn step_instructions(&mut self, forward: bool, cx: &mut Context<Self>) {
        let part = &mut self.instructions;
        let is_one = |at| part.file(at).is_some();
        if let Some(next) = next_row(part.rows.len(), part.chosen, forward, is_one) {
            part.chosen = next;
            part.to_show = PLACINGS;
            cx.notify();
        }
    }

    fn open_instructions(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.instructions.rows.get(at);
        if let Some(InstructionRow::File { path, can_open, .. }) = row
            && *can_open
        {
            let open = |it: &mut Workspace, cx: &mut Context<_>| it.open_file(path, window, cx);
            let _ = self.workspace.update(cx, open);
        }
    }

    /// A row, with its words under the name: they are what the user wants to know, so none are cut.
    fn render_instruction_row(
        &self,
        index: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let colors = xm_theme::colors(cx);
        let part = &self.instructions;
        let row = part.rows.get(index)?;
        // Another list can have the keyboard, and only one shows where Enter goes.
        let is_file = part.file(index).is_some();
        let is_chosen = is_file && index == part.chosen && part.focus.is_focused(window);
        let line = xm_theme::popup_row(is_chosen, cx)
            .id(("agents-instructions", index))
            .flex_none()
            .flex_col()
            .items_start()
            .justify_center()
            .whitespace_normal()
            .relative()
            .min_h(px(ROW_HEIGHT))
            .py_0p5();
        let words = |line: Stateful<Div>, words: &str| {
            let line = line.cursor_default().text_color(colors.text_muted);
            line.child(div().w_full().child(words.to_owned()))
        };
        Some(match row {
            InstructionRow::Place(whose) => words(line, whose).font_weight(FontWeight::SEMIBOLD),
            InstructionRow::None(none) => words(line, none),
            InstructionRow::File {
                name,
                what,
                is_wrong,
                can_open,
                ..
            } => {
                let selector = format!("agents-instructions-{name}");
                let what = (!what.is_empty()).then(|| {
                    let what = small(cx).w_full().child(what.clone());
                    what.when(*is_wrong, |it| it.text_color(colors.notification_error))
                });
                line.debug_selector(move || selector)
                    .when(!can_open, |it| it.cursor_default())
                    .child(div().max_w_full().one_line(name.clone()))
                    .children(what)
                    .on_click(cx.listener(move |this: &mut Self, _, window, cx| {
                        this.instructions.chosen = index;
                        this.open_instructions(index, window, cx);
                    }))
            }
        })
    }

    /// There is no list: it gets no keyboard later, and one it had goes to the search.
    fn leave_instructions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.instructions.to_focus = false;
        if self.instructions.focus.is_focused(window) {
            let search = self.query.focus_handle(cx);
            window.defer(cx, move |window, _| search.focus(window));
        }
    }

    /// The instruction files of `agent`, if its plugin names them.
    pub(super) fn render_instructions(
        &mut self,
        agent: &DeclaredAgent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if agent.instructions.is_none() {
            self.leave_instructions(window, cx);
            return None;
        }
        let held = self.instructions.held.as_ref();
        let held = held.filter(|it| it.0 == agent.key)?;
        let all = section(
            "Instructions",
            "Files that tell the agent how to work. It may have more, as in the folders above, in \
             folders of rules or named in its settings: xmide does not look there.",
            cx,
        )
        .debug_selector(|| "agents-instructions".into());
        match held.1.read(cx).found() {
            None => return Some(all.child(small(cx).child("Looking for them..."))),
            Some(Err(NoRoles::Elsewhere(why))) => {
                let all = all.child(small(cx).child(why.clone()));
                self.leave_instructions(window, cx);
                return Some(all);
            }
            Some(Err(NoRoles::Gone | NoRoles::HasNone)) => return None,
            Some(Ok(_)) => {}
        }
        let part = &mut self.instructions;
        if std::mem::take(&mut part.to_focus) {
            let focus = part.focus.clone();
            window.defer(cx, move |window, _| focus.focus(window));
            (part.to_place, part.to_show) = (PLACINGS, PLACINGS);
        }
        // With what is said over the list, if the chosen row is in view then too.
        let to_top = self.put_in_page(true, |it| &mut it.instructions.to_place, cx);
        let mut to_show = None;
        if to_top.is_none() {
            to_show = self.put_in_page(false, |it| &mut it.instructions.to_show, cx);
        }
        let keys =
            |this: &mut Self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<_>| {
                match event.keystroke.key.as_str() {
                    "down" => this.step_instructions(true, cx),
                    "up" => this.step_instructions(false, cx),
                    "enter" => this.open_instructions(this.instructions.chosen, window, cx),
                    _ => {}
                }
            };
        let count = self.instructions.rows.len();
        let chosen = self.instructions.chosen;
        let rows = (0..count).filter_map(|at| {
            let row = self.render_instruction_row(at, window, cx)?;
            Some(row.children(to_show.take_if(|_| at == chosen)))
        });
        let rows: Vec<_> = rows.collect();
        // All of them, as the page goes along with the keys.
        let rows = column(0.0)
            .debug_selector(|| "agents-instructions-list".into())
            .track_focus(&self.instructions.focus)
            .on_key_down(cx.listener(keys))
            .children(rows);
        Some(all.relative().children(to_top).child(rows))
    }
}

impl Workspace {
    /// Agents: Go to Instruction Files. Goes to the Agents tab, and to those of the agent that is
    /// chosen there.
    pub fn go_to_agent_instructions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_agents(window, cx);
        let tab = self.agents_tab.as_ref().and_then(|it| it.upgrade());
        if let Some(tab) = tab {
            tab.update(cx, |tab, cx| {
                tab.instructions.to_focus = true;
                cx.notify();
            });
        }
    }
}

#[cfg(all(test, unix))]
mod tests;
