//! What a role of the project has, over the buttons of the options when the chat works as one
//! (`agent_chosen_role.rs`, decision-128). Nothing is asked: the trust of the folder covers its roles.
//!
//! - Which option takes a role is said by the plugin of the agent. All files are read anew for it.
//! - It is said once for a value: when the user chose it, when it became another by itself, and when
//!   a chat begins with it.
//! - It is there until a prompt is sent or the user puts it away, as what is said of the options.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::SystemTime;

use gpui::{Context, Div, Global, Stateful, Task, Window, div, prelude::*, px};
use xm_agents::{OptionId, Options, RoleList};
use xm_icons::Icon;
use xm_theme::ThemeColors;

use super::AgentsPanel;
use crate::agent_chat::ChatState;
use crate::agent_chosen_role::{Told, Wanted};
use crate::agents::shown_name;
use crate::icon_button::{Tooltip, row_button};
use crate::{AgentKey, AgentRoles, Agents, DeclaredAgent};

/// What is beside the pointer at a key in the colour of a warning.
pub(crate) const GUESS: &str = "By its words this may do things without asking, or start programs. xmide only \
                     guesses that, and can miss others";

/// What was said at the beginning of a chat with no role of the project, but something wrong there
/// that may be it: of which agent, folder and value, and why. Until xmide quits it is said once, or
/// each chat would begin with it for one broken file.
#[derive(Default)]
struct Doubts(HashSet<(AgentKey, PathBuf, String, Vec<String>)>);

impl Global for Doubts {}

/// The role that the chat works as, as far as it was looked at.
#[derive(Default)]
pub(super) struct ChosenRole {
    chat: Option<Began>,
    /// The value of the option that was looked at last.
    value: Option<String>,
    was_working: bool,
    told: Option<Told>,
    looking: Option<Task<()>>,
}

/// A chat, and when it was first seen: before its agent read any file.
#[derive(Clone, Copy)]
struct Began {
    number: u64,
    at: SystemTime,
}

/// What the agent calls the role that its session works as, if its plugin says which option that is.
pub(super) fn role_in(options: &Options, agent: &DeclaredAgent) -> Option<String> {
    let option = agent.roles.as_ref()?.session_option.clone()?;
    Some(options.get(&OptionId::Config(option))?.current.clone())
}

impl AgentsPanel {
    /// Looks at the role that the chat works as, if it is another than before.
    pub(super) fn follow_role(&mut self, cx: &mut Context<Self>) {
        let agents = Agents::global(cx);
        let Some(chat) = self.chat.read(cx).chat() else {
            self.role = ChosenRole::default();
            return;
        };
        let began = self.role.chat.filter(|it| it.number == chat.number);
        let began = began.unwrap_or_else(|| {
            self.role = ChosenRole::default();
            Began {
                number: chat.number,
                at: SystemTime::now(),
            }
        });
        self.role.chat = Some(began);
        // A prompt was sent.
        let is_working = chat.state() == ChatState::Working;
        if is_working && !std::mem::replace(&mut self.role.was_working, is_working) {
            self.role.told = None;
        }
        self.role.was_working = is_working;
        let Some(options) = chat.options() else {
            return;
        };
        let agent = agents.read(cx).agent(&chat.agent);
        let value = agent.and_then(|it| role_in(options, it));
        if value == self.role.value {
            return;
        }
        let was = std::mem::replace(&mut self.role.value, value.clone());
        (self.role.told, self.role.looking) = (None, None);
        let Some(id) = value else {
            return;
        };
        let wanted = Wanted {
            root: chat.folder.clone(),
            id,
            agent: shown_name(&chat.name),
            began: began.at,
            is_first: was.is_none(),
        };
        let (key, folder) = (chat.agent.clone(), chat.folder.clone());
        let of = was
            .is_none()
            .then(|| (key.clone(), folder.clone(), wanted.id.clone()));
        let then = move |list: &RoleList, its: &DeclaredAgent| {
            let rules = its.roles.as_ref()?;
            wanted.told(list, rules)
        };
        let looked = AgentRoles::look_once(&key, &self.workspace, folder, then, cx);
        self.role.looking = Some(cx.spawn(async move |this, cx| {
            let told = looked.await;
            let _ = this.update(cx, |this, cx| {
                this.role.told = told.filter(|told| match of.filter(|_| told.is_doubt) {
                    None => true,
                    Some((key, folder, id)) => {
                        let doubt = (key, folder, id, told.notes.clone());
                        cx.default_global::<Doubts>().0.insert(doubt)
                    }
                });
                cx.notify();
            });
        }));
    }

    pub(super) fn render_role(
        &self,
        colors: &ThemeColors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let told = self.role.told.as_ref().filter(|_| !self.is_tight(window))?;
        self.chat.read(cx).chat()?.options()?;
        let note = |it: &String| div().text_color(colors.text_muted).child(it.clone());
        let files = told.files.iter().enumerate().map(|(at, file)| {
            let keys = file.keys.iter().enumerate();
            let keys = keys.map(|(row, ((key, value, left), seems))| {
                let row = div().id(("agent-role-key", row)).flex().flex_wrap();
                row.gap_x_1()
                    .font_family(self.code_font.clone())
                    .when(*seems, |it| {
                        let it = it.text_color(colors.notification_warning);
                        it.tooltip(|_, cx| cx.new(|_| Tooltip(GUESS.into())).into())
                    })
                    .child(div().max_w_full().child(format!("{key} {value}")))
                    .children(left.as_ref().map(note))
            });
            let path = file.path.clone();
            let open = div()
                .id(("agent-role-open", at))
                .debug_selector(move || format!("agent-role-open-{at}"))
                .flex_none()
                .cursor_pointer()
                .text_color(colors.accent)
                .hover(|it| it.underline())
                .child("Open File")
                .on_click(cx.listener(move |this, _, _, cx| {
                    let path = path.clone();
                    this.in_main_window(cx, move |it, window, cx| it.open_file(path, window, cx));
                }));
            // Before the keys, to be in view when not all is. Which file it is, only of several.
            let shown = (told.files.len() > 1).then(|| {
                let shown = div().max_w_full().font_family(self.code_font.clone());
                let shown = shown.text_color(colors.text_muted);
                shown.child(file.shown.clone())
            });
            let place = div()
                .flex()
                .flex_wrap()
                .gap_x_2()
                .children(shown)
                .child(open);
            let place = div().child(place);
            place.children(keys).children(file.notes.iter().map(note))
        });
        // In a low window the box and the buttons stay in view.
        let height = (window.viewport_size().height * 0.2).clamp(px(60.0), px(180.0));
        let lines = div()
            .id("agent-role-lines")
            .max_h(height)
            .overflow_y_scroll()
            .pr(px(24.0))
            .child(self.sentence(told.says.iter().cloned()))
            .children(files)
            .children(told.notes.iter().map(note));
        let hide = row_button("agent-role-seen".into(), "Hide This".into(), Icon::X, cx);
        let hide = hide.on_click(cx.listener(|this, _, _, cx| {
            this.role.told = None;
            cx.notify();
        }));
        let block = div()
            .id("agent-role")
            .debug_selector(|| "agent-role".into());
        // The keyboard stays where the user writes.
        let block = block.on_any_mouse_down(|_, window, _| window.prevent_default());
        let hide = div().absolute().top_0().right_0().child(hide);
        Some(block.relative().child(lines).child(hide))
    }

    #[cfg(test)]
    pub(super) fn role_in_words(&self) -> Vec<String> {
        self.role.told.as_ref().map_or(Vec::new(), Told::lines)
    }
}
