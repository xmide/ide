//! What the user is asked before a folder or a window is closed, or the application quits: about the
//! texts with unsaved changes, one after the other (`close.rs`), and then once about all agents
//! that would be ended at work (decision-140). Closing one asks as leaving one chat does. Another
//! folder in place of the one that is open ends them too, and the tabs stay: only they are asked about.
//!
//! The agents are last: how they go is another in a moment, and what is saved before stays saved
//! whatever the user says then. If they get idle while it is asked, the question goes and nothing is
//! closed: nobody said so, and their last answer is to be read. Only xmide quits then, as the user
//! wanted (decided by them).

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use async_channel::Receiver;
use gpui::{
    App, AsyncApp, Context, Entity, EntityId, Global, SharedString, Task, WeakEntity, Window,
    WindowHandle,
};
use xm_ssh::QuestionKind;

use crate::Workspace;
use crate::agent_chat::ChatState;
use crate::agent_chats::AgentChats;
use crate::close::asked_to_quit_in;
use crate::folder_window::workspaces;
use crate::shown_folder::folder_name;
use crate::ssh_question::{AskedBy, Words, ask_in, say_instead, withdraw_unheard};

/// For how long no agent is at work before xmide quits by itself. One can go on with what its subagent
/// brought, or with what it waited for, and says nothing until its first word, which can take long.
const AT_REST: Duration = Duration::from_secs(15);
/// Said meanwhile, in place of how many are at work. They may have failed or been stopped.
const QUITS_SOON: &str = "No agent is at work any more. xmide quits in a moment.";
const QUIT: &str = "Quit xmide?";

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
    /// What it says.
    text: SharedString,
    answered: Receiver<Option<String>>,
    /// Whether it went because no agent is at work any more, and xmide quits.
    is_at_rest: Rc<Cell<bool>>,
    /// Waits for that, while none is at work.
    rests: Option<Task<()>>,
}

impl Global for Asked {}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Answer {
    No,
    Yes,
    /// Nobody said so, but there is nothing to ask about any more.
    AtRest,
}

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
    fn of(workspace: &Workspace, closing: Closing, cx: &App) -> Option<Self> {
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
        // A terminal stays when only the folder is another.
        if matches!(closing, Closing::Window | Closing::Application) {
            let there = chats.in_terminals(cx);
            all.at_work += there;
            all.is_known &= there == 0;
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
        Closing::Application => (QUIT, "Quitting"),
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

/// Asks about the agents of these windows, if some are at work or need the user; it is a yes if none
/// is. While the same is asked already nothing more is, and the answer to
/// this is no; what is closed last is what is asked about. Another folder is never the same: the one
/// chosen last is what the user wants.
fn ask_about_agents(closing: Closing, of: &[Entity<Workspace>], cx: &mut App) -> Task<Answer> {
    let its = |it: &Entity<Workspace>| Some((it.clone(), Going::of(it.read(cx), closing, cx)?));
    let (going, all): (Vec<_>, Vec<_>) = of.iter().filter_map(its).unzip();
    let Some(over) = going.first() else {
        return Task::ready(Answer::Yes);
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
            return Task::ready(Answer::No);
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
    let text = words.text.clone();
    let yes = match closing {
        Closing::Folder => "Close Folder",
        Closing::ForAnother => "Open Folder",
        Closing::Window => "Close Window",
        Closing::Application => "Quit",
    };
    let (kind, buttons) = (QuestionKind::YesOrNo, ["Cancel", yes]);
    let answered = ask_in(over, words, kind, buttons, AskedBy::Xmide, cx);
    let is_at_rest = Rc::<Cell<bool>>::default();
    cx.set_global(Asked {
        closing,
        of: weak(),
        over: over.downgrade(),
        text,
        answered: answered.clone(),
        is_at_rest: is_at_rest.clone(),
        rests: None,
    });
    let main = over.read(cx).main_area().window.downcast();
    if let Some(its) = main.filter(|_| closing == Closing::Application) {
        let _ = its.update(cx, |_, window, cx| asked_to_quit_in(its, window, cx));
    }
    cx.spawn(async move |_| {
        // What the user said is heard also if the question is closed since.
        match answered.recv().await {
            Ok(answer) if answer.as_deref() == Some("yes") => Answer::Yes,
            Err(_) if is_at_rest.get() => Answer::AtRest,
            _ => Answer::No,
        }
    })
}

/// A chat goes on otherwise: takes the question about the agents back if none of them is at work or
/// needs the user any more. The one to quit only once it is so for a while.
pub(crate) fn look_at_question(cx: &mut App) {
    let Some(asked) = cx
        .try_global::<Asked>()
        .filter(|it| !it.answered.is_closed())
    else {
        return;
    };
    let mut of = asked.of.iter().filter_map(WeakEntity::upgrade);
    if of.any(|it| Going::of(it.read(cx), asked.closing, cx).is_some()) {
        // What it said is so again.
        let text = asked.text.clone();
        if cx.global_mut::<Asked>().rests.take().is_some() {
            say_instead(QUIT, &text, cx);
        }
    } else if asked.closing != Closing::Application {
        asked.answered.close();
        withdraw_unheard(cx);
    } else if asked.rests.is_none() {
        let (answered, is_at_rest) = (asked.answered.clone(), asked.is_at_rest.clone());
        let rest = asked.text.split_once("\n\n").unwrap_or_default().1;
        let text = format!("{QUITS_SOON}\n\n{rest}").into();
        let rests = cx.spawn(async move |cx| {
            cx.background_executor().timer(AT_REST).await;
            // Only if this is what closes it: an answer that is there already is heard, and none
            // comes after it.
            is_at_rest.set(answered.close());
            let _ = cx.update(withdraw_unheard);
        });
        cx.global_mut::<Asked>().rests = Some(rests);
        say_instead(QUIT, &text, cx);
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
        let (mut before, mut answer) = (None, Answer::No);
        loop {
            let Ok((windows, its)) = cx.update(|cx| {
                let windows = now(cx);
                let its = changes(&windows, cx);
                (windows, its)
            }) else {
                return false;
            };
            // The user may have gone on writing behind the question.
            if before != Some(its) && !ask_about_texts(closing, &windows, cx).await {
                return false;
            }
            if answer == Answer::Yes {
                return true;
            }
            // At rest it is looked at again: one may go on since.
            let asking = cx.update(|cx| {
                let now = now(cx);
                // The one in use is the first.
                let mut of = workspaces(cx);
                of.retain(|(it, _)| {
                    let main = it.read(cx).main_area().window;
                    now.iter().any(|it| main == (*it).into())
                });
                let of: Vec<_> = of.into_iter().map(|it| it.0).collect();
                (changes(&windows, cx), ask_about_agents(closing, &of, cx))
            });
            let Ok((its, asking)) = asking else {
                return false;
            };
            before = Some(its);
            answer = asking.await;
            if answer == Answer::No {
                return false;
            }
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
        if !folder.is_dir() || Going::of(self, Closing::ForAnother, cx).is_none() {
            return open(self, window, cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            // Not in the window: the question looks at all there are.
            let asking = AsyncApp::update(cx, |cx| {
                let it = this.upgrade()?;
                Some(ask_about_agents(Closing::ForAnother, &[it], cx))
            });
            if let Ok(Some(asking)) = asking
                && asking.await == Answer::Yes
            {
                let _ = this.update_in(cx, open);
            }
        })
        .detach();
    }

    /// Whether something would be lost with the window that the user is asked about.
    pub(crate) fn asks_before_closing(&self, cx: &App) -> bool {
        !self.modified_views(cx).is_empty() || Going::of(self, Closing::Window, cx).is_some()
    }
}
