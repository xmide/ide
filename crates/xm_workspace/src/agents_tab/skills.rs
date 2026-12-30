//! The skills of the chosen agent in the Agents tab, under its roles. One opens in the editor. What the
//! rows say is in `agent_skills.rs`.

use std::ops::Range;

use gpui::{
    Context, Div, FontWeight, ScrollStrategy, SharedString, Stateful, UniformListScrollHandle,
    Window, div, prelude::*, px, uniform_list,
};
use xm_agents::SkillList;
use xm_theme::OneLine;

use super::roles::ROW_HEIGHT;
use super::{AgentsTab, Held, column, section, small};
use crate::agent_skills::{SkillRow, rows_of};
use crate::icon_button::Tooltip;
use crate::{DeclaredAgent, NoRoles, Workspace};

pub(crate) struct SkillsPart {
    pub(super) held: Held<SkillList>,
    pub(crate) rows: Vec<SkillRow>,
    /// Why it is not known of some whether they count.
    doubts: Vec<String>,
    scroll: UniformListScrollHandle,
}

impl SkillsPart {
    pub(super) fn new() -> Self {
        Self {
            held: None,
            rows: Vec::new(),
            doubts: Vec::new(),
            scroll: UniformListScrollHandle::new(),
        }
    }

    pub(super) fn go_to_first(&mut self) {
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }
}

impl AgentsTab {
    /// Makes the rows, from what was found.
    pub(super) fn list_skills(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let part = &mut self.skills;
        (part.rows, part.doubts) = Default::default();
        let Some(held) = &part.held else { return };
        let rules = self.agents.read(cx).agent(&held.0);
        let rules = rules.and_then(|it| it.skills.clone());
        if let (Some(rules), Some(Ok(list))) = (rules, held.1.read(cx).found()) {
            (part.rows, part.doubts) = rows_of(list, &rules);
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

    fn render_skill_row(&self, index: usize, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let colors = xm_theme::colors(cx);
        let row = self.skills.rows.get(index)?;
        let line = xm_theme::popup_row(false, cx)
            .id(("agents-skill", index))
            .h(px(ROW_HEIGHT))
            .w_full()
            .gap_2();
        let whole = SharedString::from(row.whole());
        let line = line.tooltip(move |_, cx| cx.new(|_| Tooltip(whole.clone())).into());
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
                        this.open_skill(index, window, cx);
                    }))
            }
        })
    }

    /// The skills of `agent`, if its plugin says where they are.
    pub(super) fn render_skills(
        &self,
        agent: &DeclaredAgent,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        agent.skills.as_ref()?;
        let held = self.skills.held.as_ref();
        let held = held.filter(|it| it.0 == agent.key)?;
        let all = section(
            "Skills",
            "Instructions, often with scripts, that the agent uses by itself or when you ask. It may \
             have more: from folders above the project, from plugins and its own.",
            cx,
        )
        .debug_selector(|| "agents-skills".into());
        match held.1.read(cx).found() {
            None => return Some(all.child(small(cx).child("Looking for them..."))),
            Some(Err(NoRoles::Elsewhere(why))) => {
                return Some(all.child(small(cx).child(why.clone())));
            }
            Some(Err(NoRoles::Gone | NoRoles::HasNone)) => return None,
            Some(Ok(_)) => {}
        }
        let count = self.skills.rows.len();
        let rows = cx.processor(|this: &mut Self, range: Range<usize>, _, cx| {
            let rows = range.filter_map(|at| this.render_skill_row(at, cx));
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
        Some(all.child(rows).child(column(4.0).children(doubts)))
    }
}

#[cfg(all(test, unix))]
mod tests;
