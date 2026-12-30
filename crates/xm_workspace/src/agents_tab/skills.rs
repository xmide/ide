//! The skills of the chosen agent in the Agents tab, under its roles, with a search. One opens in the
//! editor. What the rows say is in `agent_skills.rs`.

use std::ops::Range;

use gpui::{
    App, Context, Div, Entity, Focusable, FontWeight, KeyDownEvent, ScrollStrategy, SharedString,
    Stateful, Subscription, UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use xm_editor::{Editor, EditorEvent};
use xm_theme::OneLine;

use super::roles::{PLACINGS, ROW_HEIGHT, next_row};
use super::{AgentsTab, Held, column, section, small};
use crate::agent_skills::{FoundSkills, SkillRow, others_in_words, rows_of};
use crate::agents_panel::role::GUESS;
use crate::icon_button::Tooltip;
use crate::shown_folder::seen;
use crate::{DeclaredAgent, NoRoles, Workspace, recent_folder_label};

pub(crate) struct SkillsPart {
    query: Entity<Editor>,
    pub(super) held: Held<FoundSkills>,
    pub(crate) rows: Vec<SkillRow>,
    /// The row that Enter opens.
    chosen: usize,
    /// Why it is not known of some whether they count.
    doubts: Vec<String>,
    /// The search gets the keyboard once there is a list.
    to_focus: bool,
    /// In how many of the next frames the page still goes to the search.
    to_place: u8,
    scroll: UniformListScrollHandle,
    _edited: Subscription,
}

impl SkillsPart {
    pub(super) fn new(window: &mut Window, cx: &mut Context<AgentsTab>) -> Self {
        let query = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder("Search skills");
            editor
        });
        let edited = cx.subscribe(&query, |this: &mut AgentsTab, _, event, cx| {
            if matches!(event, EditorEvent::Edited) {
                // Enter opens the first of what is found.
                this.skills.go_to_first();
                this.list_skills(cx);
            }
        });
        Self {
            query,
            held: None,
            rows: Vec::new(),
            chosen: 0,
            doubts: Vec::new(),
            to_focus: false,
            to_place: 0,
            scroll: UniformListScrollHandle::new(),
            _edited: edited,
        }
    }

    pub(super) fn go_to_first(&mut self) {
        self.rows.clear();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    /// The row of the chosen skill, and those of what it has.
    fn chosen_whole(&self) -> &[SkillRow] {
        let all = self.rows.get(self.chosen..).unwrap_or_default();
        let is_its = |it: &SkillRow| matches!(it, SkillRow::Key(..) | SkillRow::More(_));
        let its = all.iter().skip(1).take_while(|it| is_its(it)).count();
        let is_one = matches!(all.first(), Some(SkillRow::Skill { .. }));
        &all[..if is_one { 1 + its } else { 0 }]
    }

    /// Whether the keys go to this list.
    pub(super) fn has_keys(&self, window: &Window, cx: &App) -> bool {
        self.query.focus_handle(cx).is_focused(window)
    }
}

impl AgentsTab {
    /// Makes the rows, from what was found and what is searched.
    pub(super) fn list_skills(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let part = &mut self.skills;
        let key_of = |row: &SkillRow| match row {
            SkillRow::Skill { root, path, .. } => Some((root.clone(), path.clone())),
            _ => None,
        };
        let chosen = part.rows.get(part.chosen).and_then(key_of);
        (part.rows, part.doubts) = Default::default();
        let Some(held) = &part.held else { return };
        let rules = self.agents.read(cx).agent(&held.0);
        let rules = rules.and_then(|it| it.skills.clone());
        if let (Some(rules), Some(Ok(list))) = (rules, held.1.read(cx).found()) {
            let query = part.query.read(cx).buffer().text();
            (part.rows, part.doubts) = rows_of(list, &rules, &query);
        }
        // The same also when others came or went over it, or else the first.
        let mut skills = (0..part.rows.len()).filter(|at| key_of(&part.rows[*at]).is_some());
        let first = skills.clone().next();
        let is_same = |at: &usize| key_of(&part.rows[*at]) == chosen;
        let same = skills.find(is_same);
        if let Some(at) = same.filter(|at| *at != part.chosen) {
            part.scroll.scroll_to_item(at, ScrollStrategy::Top);
        }
        part.chosen = same.or(first).unwrap_or(0);
    }

    fn step_skill(&mut self, forward: bool, cx: &mut Context<Self>) {
        let part = &mut self.skills;
        let is_one = |at: usize| matches!(part.rows[at], SkillRow::Skill { .. });
        if let Some(next) = next_row(part.rows.len(), part.chosen, forward, is_one) {
            part.chosen = next;
            part.scroll.scroll_to_item(next, ScrollStrategy::Top);
            cx.notify();
        }
    }

    fn open_skill(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(SkillRow::Skill {
            path,
            can_open: true,
            ..
        }) = self.skills.rows.get(at)
        {
            let open = |it: &mut Workspace, cx: &mut Context<_>| it.open_file(path, window, cx);
            let _ = self.workspace.update(cx, open);
        }
    }

    fn render_skill_row(
        &self,
        index: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let colors = xm_theme::colors(cx);
        let part = &self.skills;
        let row = part.rows.get(index)?;
        let is_chosen = index == part.chosen
            && matches!(row, SkillRow::Skill { .. })
            && part.has_keys(window, cx);
        let line = xm_theme::popup_row(is_chosen, cx)
            .id(("agents-skill", index))
            .h(px(ROW_HEIGHT))
            .w_full()
            .gap_2();
        let mut whole = row.whole();
        if matches!(row, SkillRow::Key(_, true)) {
            whole = format!("{whole}\n{GUESS}");
        }
        let whole = SharedString::from(whole);
        let line = line.tooltip(move |_, cx| cx.new(|_| Tooltip(whole.clone())).into());
        // Under the name of the skill it is of.
        let under = |line: Stateful<Div>| line.cursor_default().pl(px(28.0)).text_size(px(12.0));
        let text = |text: &String| div().min_w_0().one_line(text.clone());
        Some(match row {
            SkillRow::Folder(whose) => line
                .cursor_default()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.text_muted)
                .child(text(whose)),
            SkillRow::Note(note) => {
                let line = line.cursor_default().text_color(colors.text_muted);
                line.child(text(note))
            }
            SkillRow::More(more) => under(line).text_color(colors.text_muted).child(text(more)),
            SkillRow::Key((key, value, left), seems) => under(line)
                .when(*seems, |it| it.text_color(colors.notification_warning))
                .child(div().min_w_0().one_line(format!("{key} {value}")))
                .children(
                    left.as_ref()
                        .map(|left| small(cx).flex_none().child(left.clone())),
                ),
            SkillRow::Skill {
                name,
                what,
                is_wrong,
                can_open,
                note,
                ..
            } => {
                let selector = format!("agents-skill-{name}");
                let color = match is_wrong {
                    true => colors.notification_error,
                    false => colors.text_muted,
                };
                let its = div().flex_1().min_w_0();
                let its = its.text_size(px(12.0)).text_color(color);
                let note = note.as_ref().map(|note| {
                    let note = small(cx).one_line(note.clone());
                    note.flex_none().max_w(gpui::relative(0.5))
                });
                line.debug_selector(move || selector)
                    .when(!can_open, |it| it.cursor_default())
                    .child(text(name).flex_none().max_w(gpui::relative(0.5)))
                    .child(its.one_line(what.clone()))
                    .children(note)
                    .on_click(cx.listener(move |this: &mut Self, _, window, cx| {
                        this.skills.chosen = index;
                        this.open_skill(index, window, cx);
                    }))
            }
        })
    }

    /// The skills of `agent`, if its plugin says where they are.
    pub(super) fn render_skills(
        &mut self,
        agent: &DeclaredAgent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let rules = agent.skills.as_ref()?;
        let held = self.skills.held.as_ref();
        let held = held.filter(|it| it.0 == agent.key)?;
        let all = section(
            "Skills",
            "Instructions, often with scripts, that the agent uses by itself or when you ask. It may \
             have more: from folders above the project, from plugins and its own. Others may have \
             written those of the project, so what is in their headers is shown as it is written. \
             Open one to read what it tells the agent.",
            cx,
        )
        .debug_selector(|| "agents-skills".into())
        .children(others_in_words(rules).map(|it| {
            let others = small(cx).debug_selector(|| "agents-skills-others".into());
            others.child(it)
        }));
        match held.1.read(cx).found() {
            None => return Some(all.child(small(cx).child("Looking for them..."))),
            Some(Err(NoRoles::Elsewhere(why))) => {
                return Some(all.child(small(cx).child(why.clone())));
            }
            Some(Err(NoRoles::Gone | NoRoles::HasNone)) => return None,
            Some(Ok(_)) => {}
        }
        if std::mem::take(&mut self.skills.to_focus) {
            let search = self.skills.query.focus_handle(cx);
            window.defer(cx, move |window, _| search.focus(window));
            self.skills.to_place = PLACINGS;
        }
        let to_top = self.put_in_page(true, |it| &mut it.skills.to_place, cx);
        let keys =
            |this: &mut Self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<_>| {
                match event.keystroke.key.as_str() {
                    "down" => this.step_skill(true, cx),
                    "up" => this.step_skill(false, cx),
                    "enter" => this.open_skill(this.skills.chosen, window, cx),
                    _ => {}
                }
            };
        let search = xm_theme::field(cx)
            .debug_selector(|| "agents-skills-search".into())
            .on_key_down(cx.listener(keys))
            .child(self.skills.query.clone());
        let count = self.skills.rows.len();
        let nothing = (count == 0).then(|| small(cx).child("No skills found"));
        let rows = cx.processor(|this: &mut Self, range: Range<usize>, window, cx| {
            let rows = range.filter_map(|at| this.render_skill_row(at, window, cx));
            rows.collect::<Vec<_>>()
        });
        let rows = uniform_list("agents-skills", count, rows)
            .track_scroll(self.skills.scroll.clone())
            .h(self.list_height(count));
        let doubts = self.skills.doubts.iter().take(3).map(|why| {
            let warning = xm_theme::colors(cx).notification_warning;
            let text = format!("Some skills may not be used: {why}.");
            div().text_color(warning).child(text)
        });
        // The chosen one whole, as the rows cut what they have.
        let colors = xm_theme::colors(cx);
        let mut lines = Vec::new();
        for row in self.skills.chosen_whole() {
            let seems = matches!(row, SkillRow::Key(_, true));
            let line = div().child(row.whole());
            lines.push(line.when(seems, |it| it.text_color(colors.notification_warning)));
        }
        if let Some(SkillRow::Skill { path, command, .. }) = self.skills.chosen_whole().first() {
            lines.extend(command.as_ref().map(|it| {
                let asked = "in a chat to have it used, if the agent lists it there.";
                div().child(format!("Write {it} {asked}"))
            }));
            lines.push(div().child(seen(&recent_folder_label(path))));
        }
        let chosen = (!lines.is_empty()).then(|| {
            let all = small(cx).id("agents-skills-chosen").max_h(px(180.0));
            let all = all.debug_selector(|| "agents-skills-chosen".into());
            all.overflow_y_scroll().children(lines)
        });
        Some(
            all.child(search.relative().children(to_top))
                .children(nothing)
                .child(rows)
                .children(chosen)
                .child(column(4.0).children(doubts)),
        )
    }
}

impl Workspace {
    /// Agents: Search Skills. Goes to the Agents tab, and to the search over the skills of the agent
    /// that is chosen there.
    pub fn search_agent_skills(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_agents(window, cx);
        let tab = self.agents_tab.as_ref().and_then(|it| it.upgrade());
        if let Some(tab) = tab {
            tab.update(cx, |tab, cx| {
                tab.skills.to_focus = true;
                cx.notify();
            });
        }
    }
}

#[cfg(all(test, unix))]
mod tests;
