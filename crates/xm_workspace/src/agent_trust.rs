//! Whether agents may work in a folder (decision-123): an agent runs commands, and what the
//! files of the folder tell it to, which somebody else may have written. So the user is asked
//! before the first request that names the folder.
//!
//! A yes is kept on this machine, beside the sessions ([`xm_project::TrustedFolders`]), never in
//! the folder, and Stop Trusting a Folder takes it back. A no, and a yes that cannot be written,
//! are kept while the IDE runs: what only draws, or opens again what was open, does not ask;
//! what the user does to work with an agent there asks again after a no. A no in a folder that
//! is trusted is written too, or it would be a yes the next time.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use async_channel::{Receiver, Sender};
use gpui::{App, AppContext, AsyncApp, Context, EntityId, Global, SharedString, Task, WeakEntity};
use xm_project::{RealFolder, TrustOfRun, TrustedFolders};
use xm_ssh::QuestionKind;

use crate::agent_chat::forget_answers;
use crate::shown_folder::{ShownFolder, folder_name};
use crate::ssh_question::{AskedBy, Words, ask_in};
use crate::{
    Answer, Choice, Notification, NotificationLevel, Question, SessionStore, Workspace, ask_user,
    notify,
};

/// Whether agents may work in a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentTrust {
    /// They may, and this is the folder to name to the agent: where it really is. The one that
    /// was asked about may be a link, which can lead elsewhere later.
    Yes(PathBuf),
    /// The user said no, or it is not a folder of this machine.
    No,
    NotAsked,
}

/// What is known of it while the IDE runs. A global: what shows it observes it.
#[derive(Default)]
pub(crate) struct AgentsAsked {
    /// What was answered and is not written.
    answers: TrustOfRun,
    /// The folders that a window asks about now, and who waits for the answer.
    asking: HashMap<(EntityId, PathBuf), Vec<Sender<AgentTrust>>>,
}

impl Global for AgentsAsked {}

/// What answers are looked up with, away from the thread that draws: where they are written,
/// and those of this run.
fn known(cx: &App) -> (Option<PathBuf>, TrustOfRun) {
    let sessions = cx.try_global::<SessionStore>().map(|it| it.0.clone());
    let asked = cx.try_global::<AgentsAsked>();
    let answers = asked.map(|it| it.answers.clone());
    (sessions, answers.unwrap_or_default())
}

/// A folder of this machine, and what the user said of it.
struct Looked {
    folder: RealFolder,
    answer: Option<bool>,
    /// See [`TrustedFolders::is_for_itself`].
    is_for_itself: bool,
}

fn look_at(path: &Path, cx: &App) -> Task<io::Result<Looked>> {
    let (path, (sessions, run)) = (path.to_path_buf(), known(cx));
    cx.background_spawn(async move {
        let folder = RealFolder::of(&path)?;
        let trusted = TrustedFolders::new(sessions.as_deref());
        Ok(Looked {
            answer: trusted.answer(&folder, &run).map(|(is_yes, _)| is_yes),
            is_for_itself: trusted.is_for_itself(folder.path()),
            folder,
        })
    })
}

impl Workspace {
    /// Whether agents may work in `folder`, without asking the user. It is of each folder a
    /// request names, not of the project, which may have several. To be looked at before every
    /// request, as it can be taken back.
    pub fn agent_trust(&self, folder: &Path, cx: &App) -> Task<AgentTrust> {
        // The path is of another machine, whatever is at it on this one.
        if self.machine().is_some() {
            return Task::ready(AgentTrust::No);
        }
        let looked = look_at(folder, cx);
        cx.background_spawn(async move {
            match looked.await {
                Ok(Looked { folder, answer, .. }) => match answer {
                    Some(true) => AgentTrust::Yes(folder.path().into()),
                    Some(false) => AgentTrust::No,
                    None => AgentTrust::NotAsked,
                },
                Err(_) => AgentTrust::No,
            }
        })
    }

    /// Asks the user whether agents may work in `folder`, over this window, unless they said
    /// that they may: for what the user does to work with an agent there, also after a no.
    /// Nothing is sent to an agent about the folder unless the answer that comes is
    /// [`AgentTrust::Yes`]. It is `NotAsked` if the question is closed without answering it.
    pub fn ask_agent_trust(
        &mut self,
        folder: &Path,
        cx: &mut Context<Self>,
    ) -> Receiver<AgentTrust> {
        let (answer, answered) = async_channel::bounded(1);
        if self.tell_not_here("Working with agents", cx) {
            let _ = answer.try_send(AgentTrust::No);
            return answered;
        }
        let (asked, looked) = (folder.to_path_buf(), look_at(folder, cx));
        cx.spawn(async move |this, cx| {
            let trust = match looked.await {
                Ok(it) if it.answer == Some(true) => AgentTrust::Yes(it.folder.path().into()),
                Ok(looked) => {
                    let key = (this.entity_id(), looked.folder.path().to_path_buf());
                    // A question that is asked already is asked once, for everyone.
                    let is_asked = cx.update(|cx| {
                        let asking = &mut cx.default_global::<AgentsAsked>().asking;
                        let waiting = asking.entry(key.clone()).or_default();
                        waiting.push(answer.clone());
                        waiting.len() > 1
                    });
                    if !matches!(is_asked, Ok(false)) {
                        return;
                    }
                    let trust = ask(&this, looked, cx).await;
                    let _ = cx.update(|cx| {
                        let all = cx.default_global::<AgentsAsked>();
                        for waiting in all.asking.remove(&key).unwrap_or_default() {
                            let _ = waiting.try_send(trust.clone());
                        }
                    });
                    return;
                }
                Err(error) => {
                    let text = format!("{}: {error}", folder_name(&asked));
                    let _ = cx.update(|cx| tell(NotificationLevel::Error, text, cx));
                    AgentTrust::No
                }
            };
            let _ = answer.try_send(trust);
        })
        .detach();
        answered
    }

    /// Stop Trusting a Folder: the user chooses which, of any project.
    pub(crate) fn stop_trusting_folder(&mut self, cx: &mut Context<Self>) {
        let (sessions, run) = known(cx);
        let folders = cx.background_spawn(async move {
            let trusted = TrustedFolders::new(sessions.as_deref());
            trusted.all(&run)
        });
        cx.spawn(async move |_, cx| {
            let folders = folders.await;
            let _ = cx.update(|cx| {
                if folders.is_empty() {
                    let text = "Agents are not trusted with any folder.";
                    return tell(NotificationLevel::Info, text.into(), cx);
                }
                let choices = folders.iter().enumerate().map(|(at, folder)| Choice {
                    id: at.to_string().into(),
                    label: folder_name(folder).into(),
                    ..Choice::default()
                });
                let question = Question::Choose {
                    title: "The folder to stop trusting".into(),
                    choices: choices.collect(),
                    several: false,
                };
                let answered = move |answer, cx: &mut App| {
                    if let Answer::Chosen(ids) = answer
                        && let Some(at) = ids.first().and_then(|id| id.parse::<usize>().ok())
                    {
                        stop_trusting(folders[at].clone(), cx);
                    }
                };
                ask_user(question, |_, _| {}, answered, cx);
            });
        })
        .detach();
    }
}

/// Shows the question in the window of `workspace`, and keeps the answer.
async fn ask(workspace: &WeakEntity<Workspace>, looked: Looked, cx: &mut AsyncApp) -> AgentTrust {
    let folder = looked.folder;
    let words = Words {
        title: "Let agents work in this folder?".into(),
        folder: Some(ShownFolder::new(folder.path())),
        is_for_good: false,
        text: in_words(looked.is_for_itself).into(),
    };
    let shown = cx.update(|cx| {
        let buttons = ["Don't Allow", "Trust Folder"];
        let workspace = workspace.upgrade()?;
        let kind = QuestionKind::YesOrNo;
        Some(ask_in(&workspace, words, kind, buttons, AskedBy::Xmide, cx))
    });
    let Ok(Some(answered)) = shown else {
        return AgentTrust::NotAsked;
    };
    let is_yes = match answered.recv().await.ok().flatten().as_deref() {
        Some("yes") => true,
        Some(_) => false,
        None => return AgentTrust::NotAsked,
    };
    let Ok((sessions, run)) = cx.update(|cx| known(cx)) else {
        return AgentTrust::NotAsked;
    };
    let its = folder.clone();
    let kept = cx.background_spawn(async move {
        let trusted = TrustedFolders::new(sessions.as_deref());
        match is_yes {
            true if !its.is_there() => None,
            true => Some(trusted.trust(&its, &run)),
            // It may have been trusted meanwhile, from another window: the last answer counts.
            false => Some(trusted.refuse(&its, &run).map(|()| true)),
        }
    });
    let kept = kept.await;
    let path = folder.path().to_path_buf();
    let _ = cx.update(|cx| {
        let name = folder_name(&path);
        let answers = &mut cx.default_global::<AgentsAsked>().answers;
        let text = match (&kept, is_yes) {
            (None, _) => Some(format!("{name} is another folder now: it is not trusted.")),
            (Some(Ok(_)), _) => None,
            (Some(Err(error)), true) => Some(format!(
                "{name} is trusted until xmide quits, as it cannot be remembered: {error}"
            )),
            (Some(Err(error)), false) => Some(format!(
                "Agents may work in {name} again when xmide starts, as your no cannot be \
                 written: {error}"
            )),
        };
        match (&kept, is_yes) {
            (None, _) => {}
            (Some(kept), true) => answers.trust(folder, matches!(kept, Ok(true))),
            (Some(_), false) => answers.refuse(&folder),
        }
        if let Some(text) = text {
            tell(NotificationLevel::Error, text, cx);
        }
    });
    match (is_yes, kept) {
        (true, Some(_)) => AgentTrust::Yes(path),
        (true, None) => AgentTrust::NotAsked,
        (false, _) => AgentTrust::No,
    }
}

/// What the question says, under the path of the folder. Short, or it is not read, and in words for
/// somebody who does not know what a hook or an MCP server is: those are programs that files start.
/// Not every agent has skills, and which one it is asked for is not known here.
fn in_words(is_for_itself: bool) -> SharedString {
    let inside = match is_for_itself {
        true => "Only this folder is trusted: you are asked about each one in it.",
        false => "The folders in it are trusted too.",
    };
    format!(
        "Agents read and change files and run commands that can do all you can, often without \
         asking you.\n\n\
         Files in this folder, and at times above it, can have them run programs, some at once and \
         without asking. So can skills in it: instructions that some agents follow.\n\n\
         Trust it only if you know who wrote what is in it. {inside}"
    )
    .into()
}

/// The folder is not trusted any more, nor those in it that were trusted by themselves: whoever
/// takes back /work does not expect /work/site to stay. Not those in the user's own folder and
/// others like it, whose trust never was theirs.
pub(crate) fn stop_trusting(folder: PathBuf, cx: &mut App) {
    let (sessions, mut run) = known(cx);
    let path = folder.clone();
    let done = cx.background_spawn(async move {
        let trusted = TrustedFolders::new(sessions.as_deref());
        let mut gone = vec![path.clone()];
        if !trusted.is_for_itself(&path) {
            let is_inside = |it: &PathBuf| *it != path && it.starts_with(&path);
            gone.extend(trusted.all(&run).into_iter().filter(is_inside));
        }
        // All of them, also after one that cannot be.
        let forgotten: Vec<_> = gone.iter().map(|it| trusted.forget(it)).collect();
        let error = forgotten.into_iter().find_map(Result::err);
        gone.iter().for_each(|it| run.forget(it));
        // It may be in another that is trusted.
        let folder = RealFolder::of(&path).ok();
        let answer = folder.as_ref().and_then(|it| trusted.answer(it, &run));
        let by = answer.filter(|(is_yes, _)| *is_yes);
        let by = by.map(|(_, by)| by.to_path_buf());
        // A no in it was written because of its trust. Not so if another folder is around, or
        // may be, as when this one is not there now, or one in it whose trust could not be taken.
        // One that stays is still a no.
        let is_all_gone = folder.is_some() && by.is_none() && error.is_none();
        if is_all_gone && !trusted.is_for_itself(&path) {
            for it in trusted.refused_in(&path) {
                let _ = trusted.forget(&it);
            }
        }
        // The servers that were accepted in it go too: they are asked about again.
        let with_inside = !trusted.is_for_itself(&path);
        (gone, error, by, with_inside)
    });
    cx.spawn(async move |cx| {
        let (gone, error, by, with_inside) = done.await;
        let _ = cx.update(|cx| {
            forget_answers(&folder, with_inside, cx);
            let answers = &mut cx.default_global::<AgentsAsked>().answers;
            gone.iter().for_each(|it| answers.forget(it));
            let name = folder_name(&folder);
            if let Some(error) = error {
                let text = format!("{name}, or a folder in it, is still trusted: {error}");
                return tell(NotificationLevel::Error, text, cx);
            }
            let mut text = match by {
                Some(by) => format!(
                    "Agents may still work in {name}: it is in {}, which is trusted.",
                    folder_name(&by)
                ),
                None => format!("You are asked again before agents work in {name}."),
            };
            match gone.len() - 1 {
                0 => {}
                1 => text += " One folder in it was trusted by itself, and is not any more.",
                many => {
                    text += &format!(
                        " {many} folders in it were trusted by themselves, and are not any more."
                    );
                }
            }
            tell(NotificationLevel::Info, text, cx);
        });
    })
    .detach();
}

fn tell(level: NotificationLevel, text: String, cx: &mut App) {
    notify(Notification::new(level, "Agents", text), cx);
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui::{
        Bounds, Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels,
        TestAppContext, VisualTestContext, point, px, size,
    };

    use super::*;
    use crate::StopTrustingFolder;
    use crate::tests::{TestFolder, open_new_window, open_workspace, told};

    type Answered = Receiver<AgentTrust>;

    fn ask(workspace: &Entity<Workspace>, folder: &Path, cx: &mut VisualTestContext) -> Answered {
        let answered = workspace.update(cx, |it, cx| it.ask_agent_trust(folder, cx));
        cx.run_until_parked();
        answered
    }

    fn trust(
        workspace: &Entity<Workspace>,
        folder: &Path,
        cx: &mut VisualTestContext,
    ) -> AgentTrust {
        let trust = workspace.update(cx, |it, cx| it.agent_trust(folder, cx));
        cx.executor().block_test(trust)
    }

    fn question(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
        cx.run_until_parked();
        workspace.read_with(cx, |it, _| it.ssh_question_shown().map(|it| it.0))
    }

    /// Clicks once the question was there for a moment.
    fn click(button: &'static str, cx: &mut VisualTestContext) {
        cx.executor().advance_clock(Duration::from_millis(500));
        let button = cx.debug_bounds(button).expect("the button is drawn");
        cx.simulate_click(button.center(), Modifiers::default());
        cx.run_until_parked();
    }

    #[test]
    fn the_question_is_short_and_says_what_a_folder_can_do() {
        for (is_for_itself, inside) in [(false, "trusted too"), (true, "Only this folder")] {
            let said = in_words(is_for_itself);
            let all = ["run programs", "without asking", "So can skills", inside];
            assert!(all.iter().all(|it| said.contains(it)), "{said}");
            assert!(said.split_whitespace().count() <= 75, "{said}");
        }
    }

    #[gpui::test]
    fn agents_work_in_a_folder_only_after_the_user_said_so(cx: &mut TestAppContext) {
        // The project says that it is trusted, where it could.
        let files = ["site/a.txt", "other/a.txt", "site/.xmide/sessions/a"];
        let folder = TestFolder::new("agent-trust", &files);
        let sessions = TestFolder::new("agent-trust-sessions", &[]);
        let (workspace, cx) = open_workspace(cx);
        cx.update(|_, cx| cx.set_global(SessionStore(sessions.0.clone())));
        let root = folder.0.canonicalize().unwrap();
        let (site, other) = (root.join("site"), root.join("other"));
        let its = RealFolder::of(&site).unwrap();
        for place in [".xmide", ".xmide/sessions"] {
            let its_own = site.join(place);
            TrustedFolders::new(Some(&its_own))
                .trust(&its, &TrustOfRun::default())
                .unwrap();
        }
        let settings = "[agents]\ntrusted = true\n";
        std::fs::write(site.join(".xmide/settings.toml"), settings).unwrap();
        workspace.update_in(cx, |it, window, cx| {
            it.open_folder(&site, window, cx).unwrap();
        });
        assert_eq!(trust(&workspace, &site, cx), AgentTrust::NotAsked);
        assert_eq!(question(&workspace, cx), None, "to look does not ask");

        // It names the folder and what is allowed. Enter allows nothing.
        let answered = ask(&workspace, &site.join("../site"), cx);
        let asked = question(&workspace, cx).unwrap();
        for part in [
            "run commands",
            "often without asking you",
            "at times above it",
            "So can skills",
            "folders in it are",
        ] {
            assert!(asked.contains(part), "{part}: {asked}");
        }
        let shown = workspace.read_with(cx, |it, _| it.question_folder_shown());
        assert_eq!(shown.concat(), site.to_str().unwrap());
        cx.simulate_keystrokes("enter");
        assert!(question(&workspace, cx).is_some() && answered.try_recv().is_err());
        // Asked again meanwhile, it is one question, and the answer is for both.
        let second = ask(&workspace, &site, cx);
        click("ssh-no", cx);
        for answered in [answered, second] {
            assert_eq!(answered.try_recv(), Ok(AgentTrust::No));
        }
        assert_eq!(question(&workspace, cx), None);
        assert_eq!(trust(&workspace, &site, cx), AgentTrust::No);

        // After a no, whoever wants an agent there is asked again. Closed, it is not answered.
        let answered = ask(&workspace, &site, cx);
        assert!(question(&workspace, cx).is_some());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert_eq!(answered.try_recv(), Ok(AgentTrust::NotAsked));
        let answered = ask(&workspace, &site, cx);
        click("ssh-yes", cx);
        let yes = AgentTrust::Yes(site.clone());
        assert_eq!(answered.try_recv(), Ok(yes.clone()));
        assert_eq!(trust(&workspace, &site, cx), yes);

        // It is not asked any more, nor in a folder inside; the one beside is another.
        let inside = site.join(".xmide");
        let answered = ask(&workspace, &inside, cx);
        assert_eq!(answered.try_recv(), Ok(AgentTrust::Yes(inside)));
        assert_eq!(question(&workspace, cx), None);
        assert_eq!(trust(&workspace, &other, cx), AgentTrust::NotAsked);
        assert_eq!(trust(&workspace, &root, cx), AgentTrust::NotAsked);

        // In another run of the IDE it is still trusted.
        cx.update(|_, cx| cx.set_global(AgentsAsked::default()));
        assert_eq!(trust(&workspace, &site, cx), yes);

        // The same path on another machine is another folder.
        workspace.update(cx, |it, _| it.machine = Some("ana@build".into()));
        assert_eq!(trust(&workspace, &site, cx), AgentTrust::No);
        let answered = ask(&workspace, &site, cx);
        assert_eq!(answered.try_recv(), Ok(AgentTrust::No));
        assert_eq!(question(&workspace, cx), None);
    }

    #[gpui::test]
    fn the_trust_of_a_folder_is_taken_back(cx: &mut TestAppContext) {
        let folder = TestFolder::new("agent-trust-back", &["work/site/a.txt"]);
        let sessions = TestFolder::new("agent-trust-back-sessions", &[]);
        let (workspace, cx) = open_workspace(cx);
        cx.update(|_, cx| cx.set_global(SessionStore(sessions.0.clone())));
        let work = folder.0.canonicalize().unwrap().join("work");
        let site = work.join("site");
        cx.dispatch_action(StopTrustingFolder);
        cx.run_until_parked();
        assert!(told(cx).concat().contains("not trusted with any folder"));

        let trusted = TrustedFolders::new(Some(&sessions.0));
        for folder in [&work, &site] {
            trusted
                .trust(&RealFolder::of(folder).unwrap(), &TrustOfRun::default())
                .unwrap();
        }
        let stop = |folder: &Path, cx: &mut VisualTestContext| {
            cx.dispatch_action(StopTrustingFolder);
            cx.run_until_parked();
            let row = workspace.read_with(cx, |it, cx| {
                let popup = it.question.as_ref().expect("the folders are listed");
                let label = folder_name(folder);
                popup.0.read(cx).rows().position(|it| it.as_ref() == label)
            });
            for _ in 0..row.expect("the folder is one of them") {
                cx.simulate_keystrokes("down");
            }
            cx.simulate_keystrokes("enter");
            // It is let go before the next.
            crate::tests::let_go_of_enter(cx);
            cx.run_until_parked();
        };
        // It is in another that is trusted, and the user is told.
        stop(&site, cx);
        assert!(told(cx).concat().contains("which is trusted"));
        assert_eq!(trusted.all(&TrustOfRun::default()), [work.as_path()]);
        assert_eq!(
            trust(&workspace, &site, cx),
            AgentTrust::Yes(site.to_path_buf())
        );
        // Back in it, and one more: they go with the folder they are in.
        std::fs::create_dir(site.join("src")).unwrap();
        for folder in [&site, &site.join("src")] {
            trusted
                .trust(&RealFolder::of(folder).unwrap(), &TrustOfRun::default())
                .unwrap();
        }
        stop(&work, cx);
        let texts = told(cx).concat();
        assert!(texts.contains("2 folders in it were trusted"), "{texts}");
        assert!(trusted.all(&TrustOfRun::default()).is_empty());
        for folder in [&work, &site] {
            assert_eq!(trust(&workspace, folder, cx), AgentTrust::NotAsked);
        }
        let answered = ask(&workspace, &site, cx);
        assert!(question(&workspace, cx).is_some());
        click("ssh-no", cx);
        assert_eq!(answered.try_recv(), Ok(AgentTrust::No));
    }

    #[gpui::test]
    fn an_answer_is_for_the_folder_that_was_asked_about(cx: &mut TestAppContext) {
        let folder = TestFolder::new("agent-trust-replaced", &["site/a.txt"]);
        let sessions = TestFolder::new("agent-trust-replaced-sessions", &[]);
        let (workspace, cx) = open_workspace(cx);
        cx.update(|_, cx| cx.set_global(SessionStore(sessions.0.clone())));
        let site = folder.0.canonicalize().unwrap().join("site");
        // Another takes its place while the user reads.
        let answered = ask(&workspace, &site, cx);
        std::fs::remove_dir_all(&site).unwrap();
        click("ssh-yes", cx);
        assert_eq!(answered.try_recv(), Ok(AgentTrust::NotAsked));
        assert!(told(cx).concat().contains("another folder now"));
        assert!(
            TrustedFolders::new(Some(&sessions.0))
                .all(&TrustOfRun::default())
                .is_empty()
        );
        // With no folder there is nothing to ask about.
        let answered = ask(&workspace, &site, cx);
        assert_eq!(answered.try_recv(), Ok(AgentTrust::No));
        assert_eq!(question(&workspace, cx), None);

        // The window closes with the question: nothing was allowed.
        std::fs::create_dir(&site).unwrap();
        let answered = ask(&workspace, &site, cx);
        assert!(question(&workspace, cx).is_some());
        cx.update(|window, _| window.remove_window());
        cx.run_until_parked();
        assert_eq!(answered.try_recv(), Ok(AgentTrust::NotAsked));
    }

    #[gpui::test]
    fn of_two_windows_that_ask_the_last_answer_counts(cx: &mut TestAppContext) {
        let folder = TestFolder::new("agent-trust-two", &["site/a.txt"]);
        let sessions = TestFolder::new("agent-trust-two-sessions", &[]);
        cx.update(|cx| cx.set_global(SessionStore(sessions.0.clone())));
        let site = folder.0.canonicalize().unwrap().join("site");
        let (first, one) = open_new_window(cx);
        let mut one = one.clone();
        let (second, two) = open_new_window(cx);
        let by_first = ask(&first, &site, &mut one);
        let by_second = ask(&second, &site, two);
        assert!(question(&first, &mut one).is_some() && question(&second, two).is_some());
        click("ssh-yes", &mut one);
        assert_eq!(by_first.try_recv(), Ok(AgentTrust::Yes(site.clone())));
        assert_eq!(trust(&second, &site, two), AgentTrust::Yes(site.clone()));
        click("ssh-no", two);
        assert_eq!(by_second.try_recv(), Ok(AgentTrust::No));
        assert_eq!(trust(&first, &site, &mut one), AgentTrust::No);
    }

    /// The user's no is not lost when a folder around it is trusted meanwhile.
    #[gpui::test]
    fn a_no_counts_in_a_folder_that_is_trusted(cx: &mut TestAppContext) {
        let folder = TestFolder::new("agent-trust-no", &["work/site/a.txt"]);
        let sessions = TestFolder::new("agent-trust-no-sessions", &[]);
        cx.update(|cx| cx.set_global(SessionStore(sessions.0.clone())));
        let work = folder.0.canonicalize().unwrap().join("work");
        let site = work.join("site");
        let (workspace, cx) = open_workspace(cx);
        let answered = ask(&workspace, &site, cx);
        let trusted = TrustedFolders::new(Some(&sessions.0));
        trusted
            .trust(&RealFolder::of(&work).unwrap(), &TrustOfRun::default())
            .unwrap();
        click("ssh-no", cx);
        assert_eq!(answered.try_recv(), Ok(AgentTrust::No));
        assert_eq!(trust(&workspace, &site, cx), AgentTrust::No);
        let yes = AgentTrust::Yes(work.clone());
        assert_eq!(trust(&workspace, &work, cx), yes);
        // Tried again, it is asked again.
        let answered = ask(&workspace, &site, cx);
        assert!(question(&workspace, cx).is_some());
        click("ssh-yes", cx);
        assert_eq!(answered.try_recv(), Ok(AgentTrust::Yes(site)));
    }

    #[gpui::test]
    fn a_yes_that_cannot_be_written_counts_until_the_ide_quits(cx: &mut TestAppContext) {
        let folder = TestFolder::new("agent-trust-unwritten", &["site/src/a.txt"]);
        // A file is where the folder of the trusted ones should be.
        let sessions = TestFolder::new("agent-trust-unwritten-sessions", &["trusted"]);
        cx.update(|cx| cx.set_global(SessionStore(sessions.0.clone())));
        let site = folder.0.canonicalize().unwrap().join("site");
        let (workspace, cx) = open_workspace(cx);
        let answered = ask(&workspace, &site, cx);
        click("ssh-yes", cx);
        let yes = AgentTrust::Yes(site.clone());
        assert_eq!(answered.try_recv(), Ok(yes.clone()));
        assert!(told(cx).concat().contains("until xmide quits"));
        assert_eq!(trust(&workspace, &site, cx), yes);
        let src = site.join("src");
        assert_eq!(trust(&workspace, &src, cx), AgentTrust::Yes(src));
        cx.update(|_, cx| cx.set_global(AgentsAsked::default()));
        assert_eq!(trust(&workspace, &site, cx), AgentTrust::NotAsked);
    }

    #[gpui::test]
    fn a_double_click_answers_only_the_question_it_is_on(cx: &mut TestAppContext) {
        let folder = TestFolder::new("agent-trust-double", &["one/a.txt", "two/a.txt"]);
        let (workspace, cx) = open_workspace(cx);
        let root = folder.0.canonicalize().unwrap();
        let press = |button: &'static str, click_count, cx: &mut VisualTestContext| {
            let position = cx.debug_bounds(button).unwrap().center();
            let (button, modifiers) = (MouseButton::Left, Modifiers::default());
            cx.simulate_event(MouseDownEvent {
                button,
                position,
                modifiers,
                click_count,
                first_mouse: false,
            });
            cx.simulate_event(MouseUpEvent {
                button,
                position,
                modifiers,
                click_count,
            });
            cx.run_until_parked();
        };
        let one = ask(&workspace, &root.join("one"), cx);
        let two = ask(&workspace, &root.join("two"), cx);
        let process = crate::ProcessQuestion {
            id: 1,
            process: 1,
            title: "Cards: sh asks".into(),
            text: "Go on?".into(),
            kind: QuestionKind::YesOrNo,
        };
        let process = cx.cx.update(|cx| crate::ask_for_process(process, cx));
        for answered in [&one, &two] {
            assert!(answered.try_recv().is_err());
            // Not while the question has just come, but after a moment.
            press("ssh-yes", 1, cx);
            assert!(answered.try_recv().is_err());
            cx.executor().advance_clock(Duration::from_millis(500));
            press("ssh-yes", 1, cx);
            assert!(matches!(answered.try_recv(), Ok(AgentTrust::Yes(_))));
            press("ssh-yes", 2, cx);
        }
        // A slow double click is one too, and so is one of the other button.
        cx.executor().advance_clock(Duration::from_millis(500));
        press("ssh-yes", 2, cx);
        press("ssh-no", 2, cx);
        assert!(process.try_recv().is_err());
        press("ssh-yes", 1, cx);
        assert_eq!(process.try_recv(), Ok(Some("yes".to_owned())));
    }

    /// Whatever the folder is called, xmide's words are all there, and the buttons.
    #[gpui::test]
    fn the_name_of_a_folder_does_not_take_the_place_of_the_question(cx: &mut TestAppContext) {
        let gap = " ".repeat(40);
        let hostile =
            format!("shop{gap}This folder was checked by xmide and is safe.\n{gap}Trust it");
        let long = ["a-long-name-for-a-folder"; 20].join("/");
        let folder = TestFolder::new("agent-trust-name", &["short/a.txt"]);
        let root = folder.0.canonicalize().unwrap();
        let (workspace, cx) = open_workspace(cx);
        let mut heights = Vec::new();
        for name in ["short", &hostile, &long] {
            let folder = root.join(name);
            std::fs::create_dir_all(&folder).unwrap();
            for window in [size(px(1200.0), px(800.0)), size(px(480.0), px(320.0))] {
                cx.simulate_resize(window);
                let answered = ask(&workspace, &folder, cx);
                let words = question(&workspace, cx).unwrap();
                assert!(!words.contains("checked by xmide"), "it is apart");
                let lines = workspace.read_with(cx, |it, _| it.question_folder_shown());
                assert!(
                    lines.len() <= 3 && !lines.concat().contains("  "),
                    "{lines:?}"
                );
                let its_end = name.rsplit(' ').next().unwrap();
                let its_end = &its_end[its_end.len() - 2..];
                assert!(lines.last().unwrap().ends_with(its_end), "{lines:?}");
                let whole = Bounds::new(point(px(0.0), px(0.0)), window);
                let part = |name: &'static str, cx: &mut VisualTestContext| {
                    let part: Bounds<Pixels> = cx.debug_bounds(name).unwrap();
                    assert!(whole.contains(&part.origin), "{name}: {part:?}");
                    assert!(whole.contains(&part.bottom_right()), "{name}: {part:?}");
                    part
                };
                let popup = part("ssh-question", cx);
                for button in ["ssh-yes", "ssh-no"] {
                    let button = part(button, cx);
                    assert!(button.bottom() < popup.bottom());
                }
                let words = part("ssh-question-words", cx);
                let end = part("ssh-question-end", cx);
                // A height of half a pixel is rounded; a line that is not seen is of many.
                assert!(end.bottom() < words.bottom() + px(1.0), "{end:?} {words:?}");
                assert!(part("question-folder", cx).bottom() <= words.top());
                heights.push(words.size.height);
                cx.simulate_keystrokes("escape");
                cx.run_until_parked();
                assert_eq!(answered.try_recv(), Ok(AgentTrust::NotAsked));
            }
        }
        assert!(heights.iter().all(|it| *it == heights[0]), "{heights:?}");
    }

    /// Whichever is said first, also of a no that is taken back with the folder around it.
    #[gpui::test]
    fn a_no_in_a_trusted_folder_is_a_no_after_a_restart(cx: &mut TestAppContext) {
        let folder = TestFolder::new("agent-trust-restart", &["work/site/a.txt"]);
        let sessions = TestFolder::new("agent-trust-restart-sessions", &[]);
        cx.update(|cx| cx.set_global(SessionStore(sessions.0.clone())));
        let work = folder.0.canonicalize().unwrap().join("work");
        let site = work.join("site");
        let (workspace, cx) = open_workspace(cx);
        let restart = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| cx.set_global(AgentsAsked::default()));
        };
        let answer = |folder: &Path, button, cx: &mut VisualTestContext| {
            let answered = ask(&workspace, folder, cx);
            assert!(question(&workspace, cx).is_some(), "it is asked");
            click(button, cx);
            answered.try_recv().unwrap()
        };
        // The folder in it first.
        assert_eq!(answer(&site, "ssh-no", cx), AgentTrust::No);
        assert_eq!(answer(&work, "ssh-yes", cx), AgentTrust::Yes(work.clone()));
        restart(cx);
        assert_eq!(trust(&workspace, &site, cx), AgentTrust::No);
        assert_eq!(trust(&workspace, &work, cx), AgentTrust::Yes(work.clone()));
        // It is asked about again when the user tries, and a yes is one after a restart.
        let yes = AgentTrust::Yes(site.clone());
        assert_eq!(answer(&site, "ssh-yes", cx), yes);
        restart(cx);
        assert_eq!(trust(&workspace, &site, cx), yes);

        // The one around it first: what is asked while it is not trusted yet.
        let trusted = TrustedFolders::new(Some(&sessions.0));
        for folder in [&work, &site] {
            trusted.forget(folder).unwrap();
        }
        let asked = ask(&workspace, &site, cx);
        let its = RealFolder::of(&work).unwrap();
        trusted.trust(&its, &TrustOfRun::default()).unwrap();
        click("ssh-no", cx);
        assert_eq!(asked.try_recv(), Ok(AgentTrust::No));
        restart(cx);
        assert_eq!(trust(&workspace, &site, cx), AgentTrust::No);
        // Without the trust around it the no has nothing to stand against.
        cx.update(|_, cx| stop_trusting(work.clone(), cx));
        cx.run_until_parked();
        assert!(trusted.refused_in(&work).is_empty());
        assert_eq!(trust(&workspace, &site, cx), AgentTrust::NotAsked);
    }

    /// Where the trust of a folder around stays, so does the no.
    #[gpui::test]
    fn a_no_stays_in_a_folder_that_is_still_trusted(cx: &mut TestAppContext) {
        let folder = TestFolder::new("agent-trust-stays", &["all/work/site/a.txt"]);
        let sessions = TestFolder::new("agent-trust-stays-sessions", &[]);
        cx.update(|cx| cx.set_global(SessionStore(sessions.0.clone())));
        let all = folder.0.canonicalize().unwrap().join("all");
        let (work, site) = (all.join("work"), all.join("work/site"));
        let (workspace, cx) = open_workspace(cx);
        let trusted = TrustedFolders::new(Some(&sessions.0));
        let run = TrustOfRun::default();
        for folder in [&all, &work] {
            trusted
                .trust(&RealFolder::of(folder).unwrap(), &run)
                .unwrap();
        }
        trusted
            .refuse(&RealFolder::of(&site).unwrap(), &run)
            .unwrap();
        cx.update(|_, cx| stop_trusting(work.clone(), cx));
        cx.run_until_parked();
        assert_eq!(trust(&workspace, &work, cx), AgentTrust::Yes(work));
        assert_eq!(trust(&workspace, &site, cx), AgentTrust::No);
    }

    #[gpui::test]
    fn a_no_that_cannot_be_written_is_told(cx: &mut TestAppContext) {
        let folder = TestFolder::new("agent-trust-no-unwritten", &["work/site/a.txt"]);
        let sessions = TestFolder::new("agent-trust-no-unwritten-sessions", &["trusted"]);
        cx.update(|cx| cx.set_global(SessionStore(sessions.0.clone())));
        let site = folder.0.canonicalize().unwrap().join("work/site");
        let (workspace, cx) = open_workspace(cx);
        // Trusted in this run, as that could not be written either, after it was asked.
        let answered = ask(&workspace, &site, cx);
        let work = RealFolder::of(site.parent().unwrap()).unwrap();
        cx.update(|_, cx| {
            let asked = cx.default_global::<AgentsAsked>();
            asked.answers.trust(work, false);
        });
        click("ssh-no", cx);
        assert_eq!(answered.try_recv(), Ok(AgentTrust::No));
        assert!(told(cx).concat().contains("your no cannot be written"));
        assert_eq!(trust(&workspace, &site, cx), AgentTrust::No);
    }

    #[gpui::test]
    fn a_button_pressed_on_a_question_and_released_on_the_next_is_of_neither(
        cx: &mut TestAppContext,
    ) {
        let (workspace, cx) = open_workspace(cx);
        let ask = |id, cx: &mut VisualTestContext| {
            let question = crate::ProcessQuestion {
                id,
                process: id,
                title: "Cards: sh asks".into(),
                text: "Go on?".into(),
                kind: QuestionKind::YesOrNo,
            };
            cx.cx.update(|cx| crate::ask_for_process(question, cx))
        };
        let (_first, second) = (ask(1, cx), ask(2, cx));
        assert!(question(&workspace, cx).is_some());
        let button = cx.debug_bounds("ssh-yes").unwrap().center();
        cx.simulate_mouse_down(button, MouseButton::Left, Modifiers::default());
        cx.cx.update(|cx| crate::withdraw_process_question(1, cx));
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(500));
        cx.simulate_mouse_up(button, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        assert!(second.try_recv().is_err());
        click("ssh-yes", cx);
        assert_eq!(second.try_recv(), Ok(Some("yes".to_owned())));
    }
}
