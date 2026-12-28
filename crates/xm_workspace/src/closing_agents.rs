//! What the user is asked before a folder or a window is closed, or the application quits: about the
//! texts with unsaved changes, one after the other (`close.rs`), and then once about all agents
//! that would be ended at work (decision-140). Closing one asks as leaving one chat does. Another
//! folder in place of the one that is open ends them too, and the tabs stay: only they are asked about.
//!
//! The agents are last: how they go is another in a moment, and what is saved before stays saved
//! whatever the user says then. If they get idle while it is asked, the question goes and nothing is
//! closed: nobody said so.

use std::path::Path;

use async_channel::Receiver;
use gpui::{
    App, AsyncApp, Context, Entity, EntityId, Global, Task, WeakEntity, Window, WindowHandle,
};
use xm_ssh::QuestionKind;

use crate::Workspace;
use crate::agent_chat::ChatState;
use crate::agent_chats::AgentChats;
use crate::close::asked_to_quit_in;
use crate::folder_window::workspaces;
use crate::shown_folder::folder_name;
use crate::ssh_question::{AskedBy, Words, ask_in, withdraw_unheard};

/// What is closed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Closing {
    Folder,
    /// The folder, for another one that opens in its place.
    ForAnother,
    Window,
    Application,
}

/// The question about the agents. There is one, for all windows; closed, it is asked no more.
struct Asked {
    closing: Closing,
    of: Vec<WeakEntity<Workspace>>,
    over: WeakEntity<Workspace>,
    answered: Receiver<Option<String>>,
}

impl Global for Asked {}

/// The chats of a window that would be ended at work, or while they need the user.
struct Going {
    folder: String,
    at_work: usize,
    /// Whether it is known that those are at work.
    is_known: bool,
    needs: usize,
    has_message: bool,
    can_be_opened: bool,
}

impl Going {
    fn of(workspace: &Workspace, cx: &App) -> Option<Self> {
        let chats = workspace.agent_chats.as_ref()?.read(cx);
        let mut all = Self {
            folder: String::new(),
            at_work: 0,
            is_known: true,
            needs: 0,
            has_message: false,
            can_be_opened: true,
        };
        for (chat, needs, has_message) in chats.going(cx) {
            if needs > 0 {
                all.needs += 1;
            } else {
                all.at_work += 1;
                all.is_known &= chat.state() == ChatState::Working || chat.has_subagents_at_work();
            }
            all.has_message |= has_message;
            all.can_be_opened &= chat.can_be_opened_again();
        }
        let project = workspace.project();
        let path = project.map(|it| it.entry(it.root()).path().to_owned());
        all.folder = path.map(|it| folder_name(&it)).unwrap_or_default();
        (all.at_work + all.needs > 0).then_some(all)
    }

    fn in_words(&self) -> String {
        let chats = |count: usize| match count {
            1 => "1 chat".to_owned(),
            _ => format!("{count} chats"),
        };
        let at_work = match (self.is_known, self.at_work) {
            (true, 1) => "is at work",
            (true, _) => "are at work",
            (false, _) => "may be at work",
        };
        let waits = if self.needs == 1 { "waits" } else { "wait" };
        let waits = format!("{waits} for your answer");
        match (self.at_work, self.needs) {
            (0, needs) => format!("{} {waits}.", chats(needs)),
            (count, 0) => format!("{} {at_work}.", chats(count)),
            (count, needs) => format!("{} {at_work}, and {needs} more {waits}.", chats(count)),
        }
    }
}

/// `is_one_window` is whether it is clear without its name which folder it is about.
fn in_words(closing: Closing, all: &[Going], is_one_window: bool) -> Words {
    let (title, ends) = match closing {
        Closing::Folder => ("Close this folder?", "Closing it"),
        Closing::ForAnother => ("Open another folder?", "Opening another folder here"),
        Closing::Window => ("Close this window?", "Closing it"),
        Closing::Application => ("Quit xmide?", "Quitting"),
    };
    let lines = all.iter().map(|it| match is_one_window {
        true => it.in_words(),
        false => format!("\u{201c}{}\u{201d}: {}", it.folder, it.in_words()),
    });
    let mut text = lines.collect::<Vec<_>>().join("\n");
    let count: usize = all.iter().map(|it| it.at_work + it.needs).sum();
    let agents = match count {
        1 => "its agent and all under it",
        _ => "their agents and all under them",
    };
    text += &format!(
        "\n\n{ends} ends {agents}. Work that is not finished can be lost. Files stay as they are \
         now."
    );
    if all.iter().any(|it| it.has_message) {
        text += " Messages that wait are not sent.";
    }
    if all.iter().all(|it| it.can_be_opened) {
        text += match count {
            1 => {
                "\n\nIts agent says that it keeps its chats: this one can be opened again from its \
                 past chats."
            }
            _ => {
                "\n\nTheir agents say that they keep their chats: these can be opened again from \
                 the past chats."
            }
        };
    }
    Words {
        title: title.into(),
        folder: None,
        is_for_good: true,
        text: text.into(),
    }
}

/// Asks about the agents of these windows, if some are at work or need the user. The answer is
/// whether they can be ended. While the same is asked already nothing more is, and the answer to
/// this is no; what is closed last is what is asked about. Another folder is never the same: the one
/// chosen last is what the user wants.
fn ask_about_agents(closing: Closing, of: &[Entity<Workspace>], cx: &mut App) -> Task<bool> {
    let its = |it: &Entity<Workspace>| Some((it.clone(), Going::of(it.read(cx), cx)?));
    let (going, all): (Vec<_>, Vec<_>) = of.iter().filter_map(its).unzip();
    let Some(over) = going.first() else {
        return Task::ready(true);
    };
    let weak = || of.iter().map(Entity::downgrade).collect::<Vec<_>>();
    if let Some(asked) = cx
        .try_global::<Asked>()
        .filter(|it| !it.answered.is_closed())
    {
        let is_same = asked.closing == closing && asked.of == weak();
        if is_same && closing != Closing::ForAnother {
            if let Some(over) = asked.over.upgrade() {
                let main = over.read(cx).main_area().window;
                let _ = main.update(cx, |_, window, _| window.activate_window());
            }
            return Task::ready(false);
        }
        asked.answered.close();
    }
    // Whether to leave one of them is not the question any more.
    for it in of {
        if let Some(chats) = it.read(cx).agent_chats.clone() {
            chats.update(cx, AgentChats::ask_no_more);
        }
    }
    withdraw_unheard(cx);
    let words = in_words(closing, &all, of.len() == 1);
    let yes = match closing {
        Closing::Folder => "Close Folder",
        Closing::ForAnother => "Open Folder",
        Closing::Window => "Close Window",
        Closing::Application => "Quit",
    };
    let (kind, buttons) = (QuestionKind::YesOrNo, ["Cancel", yes]);
    let answered = ask_in(over, words, kind, buttons, AskedBy::Xmide, cx);
    cx.set_global(Asked {
        closing,
        of: weak(),
        over: over.downgrade(),
        answered: answered.clone(),
    });
    let main = over.read(cx).main_area().window.downcast();
    if let Some(its) = main.filter(|_| closing == Closing::Application) {
        let _ = its.update(cx, |_, window, cx| asked_to_quit_in(its, window, cx));
    }
    cx.spawn(async move |_| {
        let answer = answered.recv().await.ok().flatten();
        answer.as_deref() == Some("yes")
    })
}

/// A chat goes on otherwise: takes the question about the agents back if none of them is at work or
/// needs the user any more.
pub(crate) fn look_at_question(cx: &mut App) {
    let Some(asked) = cx
        .try_global::<Asked>()
        .filter(|it| !it.answered.is_closed())
    else {
        return;
    };
    let mut of = asked.of.iter().filter_map(WeakEntity::upgrade);
    if !of.any(|it| Going::of(it.read(cx), cx).is_some()) {
        asked.answered.close();
        withdraw_unheard(cx);
    }
}

/// The texts with unsaved changes in these windows, as they are now.
fn changes(windows: &[WindowHandle<Workspace>], cx: &App) -> Vec<(EntityId, Option<u64>)> {
    let its = windows.iter().filter_map(|it| it.read(cx).ok());
    let its = its.flat_map(|it| {
        let views = it.modified_views(cx).into_iter();
        let version = |view| Some(it.view_document(view, cx)?.read(cx).version());
        views.map(move |view| (view, version(view)))
    });
    its.collect()
}

async fn ask_about_texts(
    closing: Closing,
    windows: &[WindowHandle<Workspace>],
    cx: &mut AsyncApp,
) -> bool {
    loop {
        let mut let_go = Vec::new();
        for &its in windows {
            let Ok(asking) = its.update(cx, |workspace, window, cx| {
                if closing == Closing::Application && !workspace.modified_views(cx).is_empty() {
                    asked_to_quit_in(its, window, cx);
                }
                workspace.ask_about_changes(window, cx)
            }) else {
                // The window is gone already.
                continue;
            };
            // Or it is gone since: closing it, the user said what is to be done with its texts.
            if !asking.await && its.update(cx, |_, _, _| ()).is_ok() {
                return false;
            }
            let_go.extend(cx.update(|cx| changes(&[its], cx)).unwrap_or_default());
        }
        // The user may have gone on writing in one while asked in the next.
        let now = cx.update(|cx| changes(windows, cx)).unwrap_or_default();
        if now.iter().all(|it| let_go.contains(it)) {
            return true;
        }
    }
}

/// All windows there are now, for the application.
pub(crate) fn all_windows(cx: &App) -> Vec<WindowHandle<Workspace>> {
    let all = cx.windows().into_iter();
    all.filter_map(|it| it.downcast()).collect()
}

/// Asks about all that would be lost with this window, or what is in it, or without one with all
/// there are. The answer is whether that can be closed.
pub(crate) fn ask_before_closing(
    closing: Closing,
    window: Option<WindowHandle<Workspace>>,
    cx: &mut App,
) -> Task<bool> {
    // Looked for again after a question: another can be opened behind it.
    let now = move |cx: &App| window.map_or_else(|| all_windows(cx), |it| vec![it]);
    cx.spawn(async move |cx| {
        let Ok(asked) = cx.update(|cx| now(cx)) else {
            return false;
        };
        if !ask_about_texts(closing, &asked, cx).await {
            return false;
        }
        let asking = cx.update(|cx| {
            let windows = now(cx);
            // The one in use is the first.
            let mut of = workspaces(cx);
            of.retain(|(it, _)| {
                let main = it.read(cx).main_area().window;
                windows.iter().any(|it| main == (*it).into())
            });
            let of: Vec<_> = of.into_iter().map(|it| it.0).collect();
            (changes(&asked, cx), ask_about_agents(closing, &of, cx))
        });
        let Ok((before, asking)) = asking else {
            return false;
        };
        if !asking.await {
            return false;
        }
        // The user may have gone on writing behind the question.
        let is_same = |cx: &mut App| {
            let windows = now(cx);
            (changes(&windows, cx) == before, windows)
        };
        match cx.update(is_same) {
            Ok((true, _)) => true,
            Ok((false, windows)) => ask_about_texts(closing, &windows, cx).await,
            Err(_) => false,
        }
    })
}

impl Workspace {
    /// [`ask_before_closing`], of this window.
    pub(crate) fn ask_before_closing(
        &self,
        closing: Closing,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let Some(main) = self.main_area().window.downcast::<Self>() else {
            return Task::ready(true);
        };
        ask_before_closing(closing, Some(main), cx)
    }

    /// Does `open`, which opens `folder` of this machine in place of the one that is open. If that
    /// ends agents at work the user is asked first, and after a no nothing is done. One that is not
    /// there is not asked about: it cannot be opened, and `open` says so. Nothing is done for the one
    /// that is open already.
    #[allow(
        clippy::disallowed_methods,
        reason = "only for a folder of this machine"
    )]
    pub(crate) fn open_in_place(
        &mut self,
        folder: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
        open: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let its = self.project().map(|it| it.entry(it.root()).path());
        let its = its.and_then(|it| it.canonicalize().ok());
        if its.is_some() && its == folder.canonicalize().ok() {
            return;
        }
        if !folder.is_dir() || Going::of(self, cx).is_none() {
            return open(self, window, cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            // Not in the window: the question looks at all there are.
            let asking = AsyncApp::update(cx, |cx| {
                let it = this.upgrade()?;
                Some(ask_about_agents(Closing::ForAnother, &[it], cx))
            });
            if let Ok(Some(asking)) = asking
                && asking.await
            {
                let _ = this.update_in(cx, open);
            }
        })
        .detach();
    }

    /// Whether something would be lost with it that the user is asked about.
    pub(crate) fn asks_before_closing(&self, cx: &App) -> bool {
        !self.modified_views(cx).is_empty() || Going::of(self, cx).is_some()
    }
}
