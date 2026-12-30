//! That a command which is written in the prompt is a skill of the project, and what that has, under
//! the box and before it is sent (`agent_skill_commands.rs`, decision-156). Nothing is asked: the
//! trust of the folder covers its skills, and the agent can use one by itself.
//!
//! The files are read anew when a `/` is written at the start, when the agent has other commands, and
//! when the name of one is whole, and while it is written on as one can change meanwhile. Until that is
//! done nothing is said.

use std::time::{Duration, Instant};

use gpui::{Context, Div, FontWeight, Stateful, Task, Window, div, prelude::*, px};
use xm_theme::ThemeColors;

use super::AgentsPanel;
use super::role::GUESS;
use crate::Agents;
use crate::agent_chat::Chat;
use crate::agent_commands::first_word;
use crate::agent_options::{its, ours};
use crate::agent_roles::AgentFiles;
use crate::agent_skill_commands::{Whose, WhoseSkills, whose_all};
use crate::agent_skills::{FoundSkills, SkillRow};
use crate::icon_button::Tooltip;

/// How old what was read is at most when a letter is written.
const OLD: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(crate) struct SkillCommands {
    /// The chat and the revision of its commands that they were looked for with, and the one that is
    /// written.
    of: Option<(u64, u64, Option<String>)>,
    found: WhoseSkills,
    /// When the last look ended. `None` during one: a slow disk is not asked again meanwhile.
    at: Option<Instant>,
    looking: Option<Task<()>>,
}

impl SkillCommands {
    pub(crate) fn whose(&self, name: &str) -> Option<&Whose> {
        self.found.by_name.get(name)
    }

    /// Why nothing is known of other commands, if something in the project cannot be read.
    pub(crate) fn unread(&self) -> Option<String> {
        let why = self.found.unread.as_ref()?;
        Some(format!("Some may be skills of this project too: {why}"))
    }
}

impl AgentsPanel {
    /// Looks whose skills the commands are, if one is being written.
    pub(super) fn follow_skills(&mut self, cx: &mut Context<Self>) {
        let agents = Agents::global(cx);
        let text = self.prompt.read(cx).buffer().text();
        let word = first_word(&text).map(|it| it.0);
        let chat = self.chat.read(cx).chat();
        let Some((word, chat, commands)) = word
            .zip(chat)
            .and_then(|(word, chat)| Some((word, chat, Chat::commands(chat)?)))
        else {
            self.skills = SkillCommands::default();
            return;
        };
        let agent = agents.read(cx).agent(&chat.agent);
        if agent.is_none_or(|it| it.skills.is_none()) {
            self.skills = SkillCommands::default();
            return;
        }
        let list = commands.list();
        let written = list.iter().find(|it| it.name == word);
        let written = written.map(|it| it.name.clone());
        let of = Some((chat.number, commands.revision(), written));
        let now = cx.background_executor().now();
        let is_old = self.skills.at.is_some_and(|it| now - it >= OLD);
        if of == self.skills.of && !is_old {
            return;
        }
        let known = |it: &(u64, u64, _)| (it.0, it.1);
        if of.as_ref().map(known) != self.skills.of.as_ref().map(known) {
            self.skills.found = WhoseSkills::default();
        }
        (self.skills.of, self.skills.at) = (of, None);
        let commands = list.iter();
        let commands = commands.map(|it| (it.name.clone(), it.description.clone()));
        let commands: Vec<_> = commands.collect();
        let (key, folder) = (chat.agent.clone(), chat.folder.clone());
        let root = folder.clone();
        let looked = AgentFiles::<FoundSkills>::look_once(
            &key,
            &self.workspace,
            folder,
            move |found, its| Some(whose_all(found, its.skills.as_ref()?, &root, &commands)),
            cx,
        );
        self.skills.looking = Some(cx.spawn(async move |this, cx| {
            let found = looked.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.skills.at = Some(cx.background_executor().now());
                if this.skills.found != found {
                    this.skills.found = found;
                    cx.notify();
                }
            });
        }));
    }

    /// The command that is written, if it is or may be a skill of the project.
    fn written_skill(&self, cx: &gpui::App) -> Option<(String, &Whose)> {
        let text = self.prompt.read(cx).buffer().text();
        let name = first_word(&text)?.0;
        let its = self.skills.whose(name)?;
        (!its.files.is_empty() || its.may_be_of_project()).then(|| (name.to_owned(), its))
    }

    pub(super) fn render_skill(
        &self,
        colors: &ThemeColors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let (name, whose) = self.written_skill(cx).filter(|_| !self.is_tight(window))?;
        let note = |it: String| div().text_color(colors.text_muted).child(it);
        let is_several = whose.files.len() > 1;
        let files = whose.files.iter().enumerate().map(|(at, file)| {
            let has = file.has.iter().enumerate().map(|(row, it)| {
                let seems = matches!(it, SkillRow::Key(_, true));
                let is_key = matches!(it, SkillRow::Key(..));
                div()
                    .id(("agent-skill-has", (at << 16) | row))
                    .debug_selector(move || format!("agent-skill-has-{at}-{row}"))
                    .max_w_full()
                    .when(is_key, |it| it.font_family(self.code_font.clone()))
                    .when(!is_key, |it| it.text_color(colors.text_muted))
                    .when(seems, |it| {
                        let it = it.text_color(colors.notification_warning);
                        it.tooltip(|_, cx| cx.new(|_| Tooltip(GUESS.into())).into())
                    })
                    .child(it.whole())
            });
            let path = file.path.clone();
            let open = file.can_open.then(|| {
                div()
                    .id(("agent-skill-open", at))
                    .debug_selector(move || format!("agent-skill-open-{at}"))
                    .flex_none()
                    .cursor_pointer()
                    .text_color(colors.accent)
                    .hover(|it| it.underline())
                    .child("Open File")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let path = path.clone();
                        this.in_main_window(cx, move |it, window, cx| {
                            it.open_file(path, window, cx);
                        });
                    }))
            });
            let shown = note(file.shown.clone()).max_w_full();
            let place = div().flex().flex_wrap().gap_x_2();
            let place = place.child(shown.font_family(self.code_font.clone()));
            // What matters most is in view, also in a low window, but of several it is said first which
            // one it is of.
            let mut has = has.collect::<Vec<_>>().into_iter();
            let first = if is_several { None } else { has.next() };
            let block = div().children(first).child(place.children(open));
            block.children(has)
        });
        // In a low window the box and the buttons stay in view, and so does the first of what it has.
        let height = (window.viewport_size().height * 0.2).clamp(px(80.0), px(180.0));
        let says = [
            its(&format!("/{name}"), ""),
            ours(format!("{}.", whose.says)),
        ];
        let notes = whose.notes.iter().map(|it| note(format!("{it}.")));
        let block = div()
            .id("agent-skill")
            .debug_selector(|| "agent-skill".into())
            .max_h(height)
            .overflow_y_scroll()
            // The keyboard stays where the user writes.
            .on_any_mouse_down(|_, window, _| window.prevent_default());
        let says = self.sentence(says).font_weight(FontWeight::MEDIUM);
        Some(block.child(says).children(files).children(notes))
    }

    /// What is said of the command that is written, in lines.
    #[cfg(test)]
    pub(super) fn skill_in_words(&self, cx: &gpui::App) -> Vec<String> {
        let Some((name, whose)) = self.written_skill(cx) else {
            return Vec::new();
        };
        let mut lines = vec![format!("/{name} {}", whose.says)];
        for file in &whose.files {
            lines.push(file.shown.clone());
            lines.extend(file.has.iter().map(SkillRow::whole));
        }
        lines.extend(whose.notes.iter().cloned());
        lines
    }
}
