//! The checks of the language servers, run again after another program changed files: a coding
//! agent, git, a tool in a terminal.
//!
//! A server is told of files that change on disk (`workspace/didChangeWatchedFiles`), but one
//! that runs a compiler, as rust-analyzer does, runs it only when a file is saved in the editor.
//! The protocol has no way to ask for it, so the plugin names the server's own notification
//! (`check-again` in the manifest); a server without one is not asked. It is never told that a
//! document is saved when none was: rust-analyzer then checks only what that document is for. Of
//! a `main.rs` that is the one program, and what was wrong elsewhere is gone, mended or not.
//!
//! It is asked once the writing has been still for a moment. A check can take long, and can
//! write files itself. So no other is asked for while the server is at work, and the pause
//! from the end of each gets longer while files go on changing. The end of an agent's turn ends
//! the pause.

use std::path::Path;
use std::time::{Duration, Instant};

use gpui::Context;

use crate::Workspace;
use crate::agent_chat::{Chat, ChatState};
use crate::language_servers::Running;

/// How long nothing has changed when a check is asked for.
pub(crate) const STILL: Duration = Duration::from_secs(3);
/// The pause after a check that was asked for, and how long it can get.
pub(crate) const PAUSE: Duration = Duration::from_secs(10);
const LONGEST_PAUSE: Duration = Duration::from_secs(600);

/// What changed on disk since a server was last asked for its checks.
#[derive(Default)]
pub(crate) struct CheckAgain {
    /// When another program last changed something.
    changed: Option<Instant>,
    /// When a check was last asked for here, or was still at work, and the pause after it.
    asked: Option<(Instant, Duration)>,
}

impl CheckAgain {
    fn is_due(&self, now: Instant) -> bool {
        let is_past = |since: Instant, time| now.duration_since(since) >= time;
        let is_still = self.changed.is_some_and(|at| is_past(at, STILL));
        is_still && self.asked.is_none_or(|(at, pause)| is_past(at, pause))
    }

    /// The server is at work. If it is since it was asked, that is the check, and the pause is
    /// still to begin: else one that takes a minute would be followed by the next at once.
    fn goes_on(&mut self, now: Instant) {
        if let Some((at, _)) = &mut self.asked
            && now.duration_since(*at) < STILL
        {
            *at = now;
        }
    }

    fn asked(&mut self, now: Instant) {
        // It goes on if the last was not long ago.
        let last = self
            .asked
            .filter(|(at, pause)| now.duration_since(*at) < *pause * 2);
        let pause = last.map_or(PAUSE, |(_, pause)| (pause * 2).min(LONGEST_PAUSE));
        (self.changed, self.asked) = (None, Some((now, pause)));
    }
}

impl Running {
    /// Another program changed files that matter to the server.
    pub(crate) fn note_change(&mut self, now: Instant) {
        if self.declared.check_again.is_some() {
            self.check_again.changed = Some(now);
        }
    }

    /// Whether its checks are of before the last change, and it is still to be asked for them.
    pub(crate) fn is_to_check_again(&self) -> bool {
        self.check_again.changed.is_some()
    }
}

impl Workspace {
    /// Another program wrote the file at `path`, which is open.
    pub(crate) fn note_written_by_others(&mut self, path: &Path, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        for running in &mut self.language_servers {
            if running.documents.iter().any(|it| it.path == path) {
                running.note_change(now);
            }
        }
    }

    /// Asks each server for which it is time to run its checks again. Called every moment, once
    /// what changed on disk is known.
    pub(crate) fn ask_checks_again(&mut self, cx: &mut Context<Self>) {
        let is_at_work = |it: &Chat| {
            let is_its_turn = matches!(it.state(), ChatState::Working | ChatState::Stopping);
            is_its_turn || it.has_subagents_at_work()
        };
        let mut chats = self.all_agent_chats(cx);
        let is_at_work = chats.any(|it| it.read(cx).chat().is_some_and(is_at_work));
        let has_ended = std::mem::replace(&mut self.is_agent_at_work, is_at_work) && !is_at_work;
        let now = cx.background_executor().now();
        for running in &mut self.language_servers {
            if has_ended {
                running.check_again.asked = None;
            }
            let (Some(server), Some(method)) = (&running.server, &running.declared.check_again)
            else {
                continue;
            };
            if running.is_at_work(cx) {
                running.check_again.goes_on(now);
            } else if running.check_again.is_due(now) {
                server.notify(method, serde_json::json!({}));
                running.check_again.asked(now);
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use gpui::{Entity, TestAppContext, VisualTestContext};
    use xm_editor::Editor;

    use super::*;
    use crate::tests::{TestFolder, open_cards, wait_until};

    #[test]
    fn the_pause_gets_longer_while_files_go_on_changing() {
        let start = Instant::now();
        let mut again = CheckAgain::default();
        let mut asked = Vec::new();
        // A file is written every 5 s for half an hour.
        for second in 0..1800 {
            let now = start + Duration::from_secs(second);
            if second % 5 == 0 {
                again.changed = Some(now);
            }
            if again.is_due(now) {
                again.asked(now);
                asked.push(second);
            }
        }
        assert_eq!(asked, [3, 13, 33, 73, 153, 313, 633, 1233]);
        // After as long without one it is the first again.
        let later = start + Duration::from_secs(1233) + LONGEST_PAUSE * 2;
        again.asked(later);
        assert_eq!(again.asked, Some((later, PAUSE)));
    }

    #[test]
    fn the_pause_is_from_the_end_of_a_check_that_takes_long() {
        let start = Instant::now();
        let mut again = CheckAgain::default();
        let mut asked = Vec::new();
        // Each takes a minute.
        for second in 0..600 {
            let now = start + Duration::from_secs(second);
            if second % 5 == 0 {
                again.changed = Some(now);
            }
            if asked.last().is_some_and(|it| second - it < 60) {
                again.goes_on(now);
            } else if again.is_due(now) {
                again.asked(now);
                asked.push(second);
            }
        }
        assert_eq!(asked, [3, 73, 153, 253, 393]);
        // Work that began later is not the check.
        let at = again.asked;
        again.goes_on(start + Duration::from_secs(600));
        assert_eq!(again.asked, at);
    }

    /// A project with `a.card` open, and a server that writes down what it is told.
    struct Desk<'a> {
        workspace: Entity<Workspace>,
        editor: Entity<Editor>,
        cx: &'a mut VisualTestContext,
        folder: TestFolder,
        log: PathBuf,
        marks: usize,
    }

    const SAVED: &str = "textDocument/didSave";
    const CHECK: &str = crate::tests::CHECK_AGAIN;

    impl<'a> Desk<'a> {
        fn new(name: &str, more: &[&str], cx: &'a mut TestAppContext) -> Self {
            let log = format!("xmide-{name}-{}.log", std::process::id());
            let log = std::env::temp_dir().join(log);
            let _ = fs::remove_file(&log);
            let log_arg = format!("--log={}", log.display());
            let args: Vec<&str> = more.iter().copied().chain([log_arg.as_str()]).collect();
            let (folder, workspace, editor, cx) = open_cards(name, &args, cx);
            Self {
                workspace,
                editor,
                cx,
                folder,
                log,
                marks: 0,
            }
        }

        /// The files were only just made, and the watch tells of that when it does. From here on
        /// only what the test notes has changed.
        fn without_the_watch(mut self) -> Self {
            self.workspace.update(self.cx, |it, _| it.file_index = None);
            self.again(|it| *it = CheckAgain::default());
            self
        }

        fn again<R>(&mut self, change: impl FnOnce(&mut CheckAgain) -> R) -> R {
            self.workspace.update(self.cx, |it, _| {
                change(&mut it.language_servers[0].check_again)
            })
        }

        /// Another program wrote a file, as the window hears of it.
        fn note(&mut self) {
            let now = self.cx.executor().now();
            self.workspace
                .update(self.cx, |it, _| it.language_servers[0].note_change(now));
        }

        fn wait(&mut self, time: Duration) {
            self.cx.executor().advance_clock(time);
            self.workspace.update(self.cx, |it, cx| {
                it.sync_documents(cx);
                it.ask_checks_again(cx);
            });
        }

        /// What the server wrote down so far: how often it was told `method`.
        fn told(&mut self, method: &str) -> usize {
            self.workspace.update(self.cx, |it, _| {
                let server = it.language_servers[0].server.as_ref().unwrap();
                server.notify("workspace/mark", serde_json::json!({}));
            });
            self.marks += 1;
            let count = |method: &str| {
                let log = fs::read_to_string(&self.log).unwrap_or_default();
                log.matches(&format!("\"{method}\"")).count()
            };
            wait_until(&self.workspace, "the server", self.cx, &|_| {
                count("workspace/mark") == self.marks
            });
            count(method)
        }

        fn checks_after(&mut self, time: Duration) -> usize {
            self.wait(time);
            self.told(CHECK)
        }

        fn type_in(&mut self, text: &str) {
            self.editor.update(self.cx, |it, cx| {
                let document = it.document().clone();
                document.update(cx, |it, cx| it.replace(&[(0..0, text)], cx));
            });
        }
    }

    impl Drop for Desk<'_> {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.log);
        }
    }

    const SECOND: Duration = Duration::from_secs(1);

    #[gpui::test]
    fn a_check_is_asked_for_once_when_the_writing_is_still(cx: &mut TestAppContext) {
        let mut desk = Desk::new("again-still", &[], cx).without_the_watch();
        assert_eq!(desk.checks_after(PAUSE), 0);
        for _ in 0..4 {
            desk.note();
            assert_eq!(desk.checks_after(STILL - SECOND), 0);
        }
        assert_eq!(desk.checks_after(SECOND), 1);
        assert_eq!(desk.checks_after(PAUSE), 1);
        // Not again before the pause is over, but at once when an agent is done.
        desk.note();
        assert_eq!(desk.checks_after(STILL), 2);
        desk.note();
        assert_eq!(desk.checks_after(STILL), 2);
        desk.workspace
            .update(desk.cx, |it, _| it.is_agent_at_work = true);
        assert_eq!(desk.checks_after(Duration::ZERO), 3);
    }

    #[gpui::test]
    fn it_is_asked_whatever_is_open_and_told_of_no_save(cx: &mut TestAppContext) {
        let mut desk = Desk::new("again-unsaved", &[], cx).without_the_watch();
        desk.type_in("!");
        desk.note();
        assert_eq!(desk.checks_after(STILL), 1);
        assert_eq!(desk.told(SAVED), 0);
        // One whose plugin names no notification is not asked, and nothing waits for it.
        desk.workspace.update(desk.cx, |it, _| {
            it.language_servers[0].declared.check_again = None;
        });
        desk.note();
        assert!(!desk.again(|it| it.changed.is_some()));
    }

    #[gpui::test]
    fn no_check_is_asked_for_while_the_server_is_at_work(cx: &mut TestAppContext) {
        let mut desk = Desk::new("again-at-work", &["--work"], cx).without_the_watch();
        let of = desk.workspace.clone();
        wait_until(&desk.workspace, "its work", desk.cx, &|cx| {
            of.update(cx, |it, _| it.language_servers[0].work.is_begun())
        });
        let now = desk.cx.executor().now();
        desk.again(|it| it.asked = Some((now, PAUSE)));
        desk.note();
        assert_eq!(desk.checks_after(PAUSE), 0);
        desk.type_in("!");
        desk.cx.simulate_keystrokes("cmd-z");
        desk.wait(Duration::ZERO);
        wait_until(&desk.workspace, "the end of it", desk.cx, &|cx| {
            of.update(cx, |it, _| !it.language_servers[0].work.is_begun())
        });
        // Work since the last was asked for is that check: the pause begins with its end.
        assert_eq!(desk.checks_after(STILL), 0);
        assert_eq!(desk.checks_after(PAUSE), 1);
    }

    #[gpui::test]
    fn a_file_that_is_not_open_is_heard_of_also_by_a_server_that_watches_none(
        cx: &mut TestAppContext,
    ) {
        let desk = Desk::new("again-no-watch", &[], cx);
        let of = desk.workspace.clone();
        let is_listed = |it: &Workspace| it.file_index.as_ref().is_some_and(|it| it.version() > 0);
        wait_until(&of, "the list of files", desk.cx, &|cx| {
            of.read_with(cx, |it, _| is_listed(it))
        });
        fs::write(desk.folder.0.join("app/b.card"), "two\n").unwrap();
        wait_until(&of, "the closed file", desk.cx, &|cx| {
            of.read_with(cx, |it, _| it.language_servers[0].is_to_check_again())
        });
    }

    /// The real watch, whose notices come when they come.
    #[gpui::test]
    fn files_that_are_written_on_disk_are_heard_of(cx: &mut TestAppContext) {
        let mut desk = Desk::new("again-disk", &["--watch"], cx);
        let of = desk.workspace.clone();
        let wait_for = |what: &str, desk: &mut Desk, done: &dyn Fn(&Workspace) -> bool| {
            wait_until(&of, what, desk.cx, &|cx| {
                of.update_in(cx, |it, window, cx| it.check_open_files(window, cx));
                of.read_with(cx, |it, _| done(it))
            });
        };
        wait_for("the registration", &mut desk, &|it| {
            it.language_servers[0].watches()
        });
        let app = desk.folder.0.join("app");
        let is_noted = |it: &Workspace| it.language_servers[0].is_to_check_again();
        let is_heard_of = |what: &str, desk: &mut Desk| {
            wait_for(what, desk, &is_noted);
            desk.again(|it| it.changed = None);
        };
        // One that is not open, one that is, and one that goes.
        fs::write(app.join("b.card"), "two\n").unwrap();
        is_heard_of("the closed file", &mut desk);
        fs::write(app.join("a.card"), "one\nmore\n").unwrap();
        is_heard_of("the open file", &mut desk);
        fs::remove_file(app.join("b.card")).unwrap();
        is_heard_of("the file that goes", &mut desk);
        // In no language of the server, which asked to hear of it.
        fs::write(app.join("cards.toml"), "\n").unwrap();
        is_heard_of("the file of the project", &mut desk);

        // The user's own save is not of another program, nor is a file that no server is for.
        desk.type_in("!");
        desk.cx.simulate_keystrokes("cmd-s");
        assert_eq!(desk.told(SAVED), 1);
        let heard = |it: &Workspace| it.file_index.as_ref().unwrap().changed();
        let before = of.read_with(desk.cx, |it, _| heard(it));
        fs::write(app.join("notes.txt"), "").unwrap();
        wait_for("the notes", &mut desk, &|it| heard(it) > before);
        desk.wait(Duration::ZERO);
        assert!(!desk.again(|it| it.changed.is_some()));
        // One that is open is not written when it goes.
        fs::remove_file(app.join("a.card")).unwrap();
        is_heard_of("the open file that goes", &mut desk);
    }
}
