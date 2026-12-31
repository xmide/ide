//! Before a prompt is sent: the files of the agent's folder with unsaved changes.
//!
//! An agent reads what is on disk, so it does not see them, and would change the file under them
//! (TASK-171). The setting `agents.unsaved_files` says what is done: the user is asked, they are
//! saved as Save does, or the prompt is sent as it is. The question is in the panel, over the
//! box of the prompt: it does not take the keyboard, and Enter does not answer it. The prompt
//! stays in the box until it is sent.
//!
//! What was changed on disk too, by the agent before, is never saved for the setting alone:
//! see `disk_changes.rs`, which also has what happens to open files while the agent works.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{
    App, AsyncApp, Context, Div, EntityId, Focusable, SharedString, Task, WeakEntity, Window, div,
    prelude::*, px,
};
use xm_agents::Content;
use xm_markdown::harmless;
use xm_settings::{Kind, RegisterError, Setting, Settings, SettingsRegistry, Value};
use xm_theme::{OneLine, ThemeColors};

use crate::agent_chat::{Chat, ChatState};
use crate::agent_files::links_to;
use crate::agent_prompt_pictures::Attached;
use crate::disk_changes::Differs;
use crate::folder_window::workspaces;
use crate::go_to_file::check_box;
use crate::{AgentsPanel, Notification, NotificationLevel, Workspace};

const UNSAVED_KEY: &str = "agents.unsaved_files";
/// What it can be: the first is its default.
const WAYS: [&str; 3] = ["ask", "save", "send"];

/// After how long it is said that a prompt waits for the disk.
const LONG: Duration = Duration::from_millis(300);

/// How many files the question names.
const NAMED: usize = 6;

/// Registers the settings of the chats with agents.
///
/// # Errors
/// If one of their keys is taken.
pub fn register_agent_settings(registry: &mut SettingsRegistry) -> Result<(), RegisterError> {
    registry.register(Setting {
        key: UNSAVED_KEY.into(),
        kind: Kind::Choice(WAYS.map(Into::into).to_vec()),
        default: Value::Text(WAYS[0].into()),
        description: "What is done before a prompt is sent to a coding agent if files of the \
                      folder it works in have unsaved changes, which it does not see: ask; save \
                      saves them first; send leaves them as they are. A file that another \
                      program changed too is asked about before it is saved."
            .into(),
        per_language: false,
    })?;
    registry.register(crate::agent_updates::setting())
}

/// What is done with the files before a prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    Ask,
    Save,
    Send,
}

impl Way {
    fn of_setting(project: Option<&Path>, cx: &App) -> Self {
        let settings = Settings::global(cx);
        let way = settings.and_then(|it| it.read(cx).get::<String>(UNSAVED_KEY, project));
        match way.as_deref() {
            Some("save") => Self::Save,
            Some("send") => Self::Send,
            _ => Self::Ask,
        }
    }
}

/// A file with unsaved changes in the folder of an agent.
#[derive(Clone)]
struct Unsaved {
    /// Of the window it is open in.
    workspace: WeakEntity<Workspace>,
    path: PathBuf,
    /// From the folder.
    name: SharedString,
    views: Vec<EntityId>,
    /// Whether what is on disk is of another program, and what the user said of it.
    differs: Option<Differs>,
}

impl Unsaved {
    /// What saving it does, if it is not only that.
    fn warning(&self) -> Option<&'static str> {
        Some(match self.differs? {
            Differs::Kept => "changed on disk too: saving replaces that",
            _ => "changed on disk too: you are asked before it is saved",
        })
    }
}

/// The files in `folder`, which is where it really is, with unsaved changes in any window. Not
/// one that is gone from disk, which saving would put back.
fn unsaved_in(folder: PathBuf, cx: &App) -> Task<Vec<Unsaved>> {
    let mut asked = Vec::new();
    for (workspace, _) in workspaces(cx) {
        let its = workspace.read(cx);
        // An agent works on this machine.
        if !its.files.is_local() {
            continue;
        }
        let modified = its.modified_views(cx);
        for file in &its.open_files {
            let views = file.views.iter().filter(|it| modified.contains(it));
            let unsaved = Unsaved {
                workspace: workspace.downgrade(),
                path: file.path.clone(),
                name: SharedString::default(),
                views: views.copied().collect(),
                differs: file.differs,
            };
            if !unsaved.views.is_empty() {
                asked.push((its.files.real_path(&file.path), unsaved));
            }
        }
    }
    cx.background_spawn(async move {
        let mut found = Vec::new();
        for (real, mut unsaved) in asked {
            if let Ok(real) = real.await
                && let Ok(inside) = real.strip_prefix(&folder)
            {
                unsaved.name = harmless(&inside.to_string_lossy()).into_owned().into();
                found.push(unsaved);
            }
        }
        found
    })
}

/// What is between a prompt that is written and one that is sent.
#[derive(Default)]
pub(crate) struct BeforePrompt {
    /// The chat whose files are being looked at or saved, by its number, and for which prompt.
    busy: Option<(u64, u64)>,
    /// How many there were.
    pub(crate) prompts: u64,
    /// Whether that takes long, and what waits until it does.
    is_long: bool,
    waiting: Option<Task<()>>,
    /// The files the user is asked about, in the chat with this number.
    asks: Option<(u64, Vec<Unsaved>)>,
    /// Whether the answer is to be remembered.
    remember: bool,
    /// Why the last prompt of the chat with this number was not sent.
    pub(crate) not_sent: Option<(u64, String)>,
}

impl AgentsPanel {
    /// The number of the chat, if it takes a prompt now, and where its agent works.
    fn chat_ready(&self, cx: &App) -> Option<(u64, PathBuf)> {
        let chat = self.chat.read(cx).chat();
        let ready = chat.filter(|it: &&Chat| it.state() == ChatState::Ready);
        ready.map(|it| (it.number, it.folder.clone()))
    }

    /// Sends what waits, or else what is written, once the unsaved files are seen to: as the user
    /// `said`, if the question was about all there are, or else as the setting says.
    pub(crate) fn look_before_sending(
        &mut self,
        said: Option<Way>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // What waits goes first: nothing in the box is sent while something does.
        let is_waiting = self.waiting.message.is_some();
        let offered = self.offered_files(cx);
        let (text, names, pictures) = if let Some(message) = &mut self.waiting.message {
            message.files.follow(message.text.clone(), offered);
            let names = message.files.names.clone();
            (message.text.clone(), names, message.pictures.clone())
        } else {
            // Those that are shown with it.
            self.follow_files(cx);
            let text = self.prompt.read(cx).buffer().text();
            // One that is being read would be left behind.
            if self.attached.is_reading() {
                return;
            }
            (text, self.files.names.clone(), self.attached.made.clone())
        };
        let Some((number, folder)) = self.chat_ready(cx) else {
            return;
        };
        let is_empty = text.trim().is_empty() && pictures.is_empty();
        if is_empty || self.unsaved.busy.is_some_and(|it| it.0 == number) {
            return;
        }
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        if let Some(why) = self.takes_no_pictures(cx).filter(|_| !pictures.is_empty()) {
            let why = format!("Not sent: {why}. Remove them to send.");
            return self.is_not_sent(number, why, cx);
        }
        let on_disk = workspace.read(cx).files.clone();
        self.unsaved.prompts += 1;
        let its = (number, self.unsaved.prompts);
        (self.unsaved.busy, self.unsaved.not_sent) = (Some(its), None);
        self.attached.problem = None;
        self.unsaved.is_long = false;
        self.unsaved.waiting = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LONG).await;
            let _ = this.update(cx, |this, cx| {
                this.unsaved.is_long = true;
                cx.notify();
            });
        }));
        cx.spawn_in(window, async move |this, cx| {
            // Not in an update of this window, which is one of those that are looked at.
            let looking = AsyncApp::update(cx, |cx| unsaved_in(folder.clone(), cx));
            let Ok(looking) = looking else {
                return;
            };
            let files = looking.await;
            // What is asked through a window that was closed fails, and the panel may be in another
            // by now: without it, then.
            let to_save = this.update(&mut AsyncApp::clone(cx), |this, cx| {
                this.decide(its, said, files, cx)
            });
            let Ok(Some(files)) = to_save else {
                return;
            };
            for file in files {
                if !crate::message_action::save(&file.workspace, file.views, cx).await {
                    let _ = this.update(&mut AsyncApp::clone(cx), |this, cx| {
                        if this.done_looking(its) {
                            let why = format!("Not sent: {} is not saved.", file.name);
                            this.is_not_sent(number, why, cx);
                        }
                    });
                    return;
                }
            }
            let looking = cx.background_spawn(links_to(on_disk, folder, names));
            let links = looking.await;
            let _ = this.update(&mut AsyncApp::clone(cx), |this, cx| {
                if !this.done_looking(its) {
                    return;
                }
                let mut others = match links {
                    Ok(links) => links,
                    Err(why) => return this.is_not_sent(number, why, cx),
                };
                // One that was removed since the user sent it does not go.
                let still = |it: &Attached| is_waiting || this.attached.has(it);
                let pictures = pictures.into_iter().filter(still);
                others.extend(pictures.map(|it| Content::Picture(it.picture)));
                if text.trim().is_empty() && others.is_empty() {
                    return;
                }
                // It may have been left meanwhile, for another.
                if this.chat_ready(cx).is_some_and(|(it, _)| it == number) {
                    match is_waiting {
                        true => this.send_waiting(others, cx),
                        false => this.send_text(text, others, cx),
                    }
                }
            });
        })
        .detach();
    }

    /// Says why the prompt was not sent. It is in the box, or is put back there.
    fn is_not_sent(&mut self, number: u64, why: String, cx: &mut Context<Self>) {
        self.unsaved.not_sent = Some((number, why.clone()));
        self.put_back(Some(why), cx);
        cx.notify();
    }

    /// Whether the user is asked about unsaved files.
    pub(crate) fn is_asking(&self) -> bool {
        self.unsaved.asks.is_some()
    }

    pub(crate) fn is_looking_or_asking(&self) -> bool {
        self.unsaved.busy.is_some() || self.is_asking()
    }

    /// What was looked at, or asked about, is not sent for that.
    pub(crate) fn forget_looking(&mut self) {
        (self.unsaved.busy, self.unsaved.asks) = (None, None);
    }

    /// The names of the files the user is asked about, and why the last prompt was not sent.
    #[cfg(test)]
    pub(crate) fn unsaved_shown(&self, cx: &App) -> (Vec<SharedString>, Option<String>) {
        let number = self.chat_ready(cx).map(|it| it.0);
        let asks = self.unsaved.asks.iter().filter(|it| Some(it.0) == number);
        let names = asks.flat_map(|it| &it.1).map(|it| it.name.clone());
        let number = self.chat.read(cx).chat().map(|it| it.number);
        let not_sent = self.unsaved.not_sent.as_ref();
        let not_sent = not_sent.filter(|it| Some(it.0) == number);
        (names.collect(), not_sent.map(|it| it.1.clone()))
    }

    /// What is said of those files, but for their names.
    #[cfg(test)]
    pub(crate) fn unsaved_warnings(&self) -> Vec<&'static str> {
        let files = self.unsaved.asks.iter().flat_map(|it| &it.1);
        files.filter_map(Unsaved::warning).collect()
    }

    /// Whether that prompt was still to be sent.
    fn done_looking(&mut self, its: (u64, u64)) -> bool {
        self.unsaved.busy.take_if(|it| *it == its).is_some()
    }

    /// What waits for the disk is not sent: it stays where it was written.
    pub(crate) fn stop_looking(&mut self, cx: &mut Context<Self>) {
        self.unsaved.busy = None;
        self.put_back(None, cx);
        cx.notify();
    }

    /// Whether what was sent waits for the disk, for so long that it is said.
    pub(crate) fn is_looking_long(&self, cx: &App) -> bool {
        let number = self.chat_ready(cx).map(|it| it.0);
        self.unsaved.is_long && number.is_some() && self.unsaved.busy.map(|it| it.0) == number
    }

    /// Which of `files` are saved before the prompt is sent. `None` if it is not sent now: the
    /// user is asked, or left the chat.
    fn decide(
        &mut self,
        its: (u64, u64),
        said: Option<Way>,
        files: Vec<Unsaved>,
        cx: &mut Context<Self>,
    ) -> Option<Vec<Unsaved>> {
        cx.notify();
        if self.unsaved.busy != Some(its) {
            return None;
        }
        let number = its.0;
        let asked = self.unsaved.asks.take().map(|(_, files)| files);
        self.tell_asked(cx);
        if self.chat_ready(cx).is_none_or(|(it, _)| it != number) {
            self.done_looking(its);
            return None;
        }
        // What was changed on disk since the question says more than it did.
        let was_asked = |file: &Unsaved| {
            let mut asked = asked.iter().flatten();
            asked.any(|it| {
                it.path == file.path && (file.differs.is_none() || it.differs == file.differs)
            })
        };
        let way = match said {
            Some(said) if files.iter().all(was_asked) => said,
            Some(_) => Way::Ask,
            None => {
                let workspace = self.workspace.upgrade()?;
                match Way::of_setting(workspace.read(cx).settings_project.as_deref(), cx) {
                    Way::Save if files.iter().any(|it| it.differs.is_some()) => Way::Ask,
                    way => way,
                }
            }
        };
        match way {
            _ if files.is_empty() => Some(files),
            Way::Save => Some(files),
            Way::Send => Some(Vec::new()),
            Way::Ask => {
                self.done_looking(its);
                self.unsaved.asks = Some((number, files));
                self.tell_asked(cx);
                None
            }
        }
    }

    /// The user answered the question. With [`Way::Ask`], they go back to the prompt.
    fn answer_unsaved(&mut self, way: Way, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.prompt.focus_handle(cx));
        let remember = std::mem::take(&mut self.unsaved.remember);
        cx.notify();
        let value = match way {
            Way::Ask => {
                self.unsaved.asks = None;
                return self.put_back(None, cx);
            }
            Way::Save => WAYS[1],
            Way::Send => WAYS[2],
        };
        if let Some(settings) = Settings::global(cx).filter(|_| remember) {
            let value = Value::Text(value.into());
            let set = settings.update(cx, |it, cx| it.set(UNSAVED_KEY, Some(&value), None, cx));
            if let Err(reason) = set {
                let text = format!("The answer was not written to the settings: {reason}.");
                let warning = NotificationLevel::Warning;
                crate::notify(Notification::new(warning, "Agents", text), cx);
            }
        }
        self.look_before_sending(Some(way), window, cx);
    }

    /// The question about the unsaved files, or why the prompt was not sent.
    pub(crate) fn render_unsaved(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let number = self.chat.read(cx).chat()?.number;
        let is_ready = self.chat_ready(cx).is_some();
        let root = div().flex_none().px_3().pt_2();
        let asks = self.unsaved.asks.as_ref();
        let Some((_, files)) = asks.filter(|it| is_ready && it.0 == number) else {
            let not_sent = self.unsaved.not_sent.as_ref().filter(|it| it.0 == number);
            return not_sent.map(|(_, why)| {
                root.debug_selector(|| "agent-not-sent".into())
                    .text_color(colors.notification_warning)
                    .child(why.clone())
            });
        };
        let asks = match files.len() {
            1 => "A file has unsaved changes, which the agent does not see.".into(),
            count => format!("{count} files have unsaved changes, which the agent does not see."),
        };
        // Those that are not as the others first: they are to be seen.
        let (differ, same): (Vec<_>, Vec<_>) = files.iter().partition(|it| it.differs.is_some());
        let names = differ.iter().chain(&same).take(NAMED).map(|file| {
            let differs = file.warning().map(|warning| {
                let color = colors.notification_warning;
                div().pl_2().text_color(color).child(warning)
            });
            let name = div().w_full().one_line(file.name.clone());
            div().child(name).children(differs)
        });
        let more = files.len().saturating_sub(NAMED);
        let more = (more > 0).then(|| div().child(format!("and {more} more")));
        let names = div()
            .text_color(colors.text_muted)
            .children(names)
            .children(more);
        let remember = div()
            .id("agent-unsaved-remember")
            .debug_selector(|| "agent-unsaved-remember".into())
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_color(colors.text_muted)
            .on_click(cx.listener(|this, _, window, cx| {
                this.unsaved.remember = !this.unsaved.remember;
                window.focus(&this.prompt.focus_handle(cx));
                cx.notify();
            }))
            .child(check_box(if self.unsaved.remember { "✓" } else { "" }, cx))
            .child("Do the same from now on");
        let button = |id: &'static str, title: &'static str, way: Way| {
            xm_theme::button(way == Way::Save, cx)
                .id(id)
                .debug_selector(|| id.into())
                .hover(|it| it.opacity(0.85))
                .child(title)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.answer_unsaved(way, window, cx);
                }))
        };
        let buttons = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(button("agent-unsaved-save", "Save and Send", Way::Save))
            .child(button("agent-unsaved-send", "Send Anyway", Way::Send))
            .child(button("agent-unsaved-cancel", "Cancel", Way::Ask));
        let question = div()
            .debug_selector(|| "agent-unsaved".into())
            .p_2()
            .rounded(xm_theme::CONTROL_RADIUS)
            .border_1()
            .border_color(colors.border)
            .bg(colors.input_background)
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(asks)
            .child(names)
            .child(remember)
            .child(buttons);
        Some(root.child(question))
    }
}
