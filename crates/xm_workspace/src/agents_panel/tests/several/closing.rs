//! What is asked before a folder or a window is closed, or the application quits, with agents at work
//! (`closing_agents.rs`).

use std::cell::Cell;
use std::io::Write as _;
use std::rc::Rc;
use std::sync::mpsc::RecvTimeoutError;

use super::stopping::able;
use super::*;
use crate::close::{ask_before_quitting, is_quitting};
use crate::closing_agents::{Closing, ask_before_closing};
use crate::folder_window::{FolderToOpen, FolderWindow, open_folder_in};
use crate::tests::{TestFolder, open_new_window, told};
use crate::{MoveTabToNewWindow, NewTab, OpenRecent, quit};

const YES: &str = "ssh-yes";
const NO: &str = "ssh-no";
const KEEPS: &str = "can be opened again";
const DONT: &str = "Don't Save";
/// For how long no agent is at work before xmide quits by itself.
const REST: Duration = Duration::from_secs(15);
const SOON: &str = "No agent is at work any more. xmide quits in a moment.\n\nQuitting ends";
const MOMENT: Duration = Duration::from_millis(100);

/// Ends the tests and says which it was if one goes on for ever, as if the same is asked again and again.
struct Limit {
    _is_done: std::sync::mpsc::Sender<()>,
}

impl Limit {
    fn new() -> Self {
        let (is_done, done) = std::sync::mpsc::channel();
        let test = std::thread::current().name().map(str::to_owned);
        std::thread::spawn(move || {
            if done.recv_timeout(Duration::from_secs(120)) == Err(RecvTimeoutError::Timeout) {
                // Not `eprintln`, which the test keeps for itself.
                let _ = writeln!(std::io::stderr(), "{test:?} goes on for ever");
                std::process::abort();
            }
        });
        Self { _is_done: is_done }
    }
}

/// Whether it can be closed, once that is known.
type Known = Rc<Cell<Option<bool>>>;

/// Opens the folder with this name.
type Way<'a> = &'a dyn Fn(&mut Room, &str);

impl Room<'_> {
    fn closes_folder(&mut self) {
        self.workspace
            .update_in(self.cx, |it, window, cx| it.close_folder(window, cx));
        self.cx.run_until_parked();
    }

    fn has_folder(&mut self) -> bool {
        self.cx.run_until_parked();
        self.workspace
            .read_with(self.cx, |it, _| it.project().is_some())
    }

    /// The name of the folder that is open.
    fn folder(&mut self) -> String {
        self.cx.run_until_parked();
        let name = |it: &Workspace, _: &App| it.project_name().unwrap_or_default().to_owned();
        self.workspace.read_with(self.cx, name)
    }

    /// As the command to quit does, but for the end, which a test cannot see.
    fn quits(&mut self) -> Known {
        let known = Known::default();
        let its = known.clone();
        self.cx.update(|_, cx| {
            let asking = ask_before_closing(Closing::Application, None, cx);
            cx.spawn(async move |_| its.set(Some(asking.await)))
                .detach();
        });
        self.cx.run_until_parked();
        known
    }

    fn asked_words(&mut self) -> String {
        self.asked_over().expect("it is asked").1
    }

    fn gets_idle(&mut self, panel: &Entity<AgentsPanel>) {
        let chat = panel.read_with(self.cx, |it, _| it.chat.clone());
        chat.update(self.cx, |it, cx| it.stop(cx));
        self.of(panel, |room| room.until(ChatState::Ready));
        self.cx.run_until_parked();
    }

    /// Its agent gets the answer that it waits for, and ends its turn.
    fn gets_answer(&mut self, panel: &Entity<AgentsPanel>) {
        let chat = panel.read_with(self.cx, |it, _| it.chat.clone());
        chat.update(self.cx, |it, cx| {
            let session = it.chat().unwrap().session().unwrap();
            it.answer(session.permissions()[0].id, 0, cx);
        });
        self.cx.run_until_parked();
    }

    /// Tells its agent this behind the question.
    fn says_behind(&mut self, panel: &Entity<AgentsPanel>, script: &str, until: ChatState) {
        let chat = panel.read_with(self.cx, |it, _| it.chat.clone());
        let content = vec![Content::Text(script.into())];
        let count = |it: &AgentChat, _: &App| {
            let session = it.chat().unwrap().session().unwrap();
            session.conversation().entries().len()
        };
        let before = chat.read_with(self.cx, count);
        chat.update(self.cx, |it, cx| it.send(content, cx)).detach();
        // It is ready until this is on its way.
        wait_until(&self.workspace, "the turn", self.cx, &|cx| {
            let state = chat.read_with(cx, |it, _| it.chat().unwrap().state());
            chat.read_with(cx, count) > before && state == until
        });
    }

    /// Writes in the text of the main area, which has unsaved changes then.
    fn writes_text(&mut self, text: &str) {
        self.workspace.update_in(self.cx, |it, window, cx| {
            let editor = it.active_editor(cx).unwrap();
            let document = editor.read(cx).document().clone();
            document.update(cx, |it, cx| it.replace(&[(0..0, text)], cx));
            window.focus(&editor.focus_handle(cx));
        });
        self.cx.run_until_parked();
    }

    fn answers_prompt(&mut self, button: &str) {
        self.cx.run_until_parked();
        assert!(self.cx.has_pending_prompt());
        self.cx.simulate_prompt_answer(button);
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn it_is_asked_once_for_all_chats_and_only_if_one_is_at_work(cx: &mut TestAppContext) {
    let mut room = open_chat("closing-which", &["--stay"], cx);
    let all = room.chats(4);
    let its = all.iter().map(|it| room.of(it, |room| room.process()));
    let processes = Processes(its.collect());
    // Idle, also with a draft: nothing is asked.
    room.click("agent-prompt");
    room.cx.simulate_input("a draft");
    let known = room.quits();
    assert_eq!((known.get(), room.asked_over()), (Some(true), None));

    room.works(&all[0], "");
    room.closes_folder();
    let asked = room.asked_words();
    assert!(asked.starts_with("1 chat is at work."), "{asked}");
    assert!(asked.contains("this one can be opened again"), "{asked}");
    room.answer(NO);
    assert!(room.has_folder() && room.asked_over().is_none());
    // One needs the user, and of one only a subagent goes on.
    room.asks_in(&all[1]);
    room.does_in(&all[2], &able("fake-1", "a", "running"));
    assert!(!room.cx.simulate_close());
    let asked = room.asked_words();
    let says = "2 chats are at work, and 1 more waits for your answer.\n\nClosing it ends \
                their agents";
    assert!(asked.starts_with(says), "{asked}");
    assert!(
        asked.contains(KEEPS) && !asked.contains("Messages"),
        "{asked}"
    );
    room.answer(NO);
    let states = ["Running", "Needs you", "Running", "Idle"];
    assert_eq!(room.states(), states);
    // Nothing of the window was ended.
    assert!(processes.0.iter().all(|it| is_there(*it)));
    let known = room.quits();
    assert!(room.asked_words().contains("Quitting ends"));
    room.answer(YES);
    assert_eq!(known.get(), Some(true));
    room.closes_folder();
    room.answer(YES);
    assert!(!room.has_folder());
    for process in &processes.0 {
        room.until_gone(*process);
    }
}

#[gpui::test]
fn it_is_said_that_messages_that_wait_are_not_sent(cx: &mut TestAppContext) {
    let mut room = open_chat("closing-message", &["--no-past"], cx);
    room.say_and_leave("hold");
    room.until(ChatState::Working);
    room.click("agent-prompt");
    room.say_meanwhile("say later");
    room.closes_folder();
    let asked = room.asked_words();
    assert!(
        asked.contains("Messages that wait are not sent."),
        "{asked}"
    );
    // Its agent does not say that it keeps the chat.
    assert!(!asked.contains(KEEPS), "{asked}");
}

#[gpui::test]
fn the_texts_are_asked_about_first_and_what_is_written_meanwhile_again(cx: &mut TestAppContext) {
    let mut room = open_chat("closing-texts", &[], cx);
    let own = room.panel.clone();
    room.works(&own, "");
    room.writes_text("one");
    assert!(!room.cx.simulate_close());
    room.answers_prompt("Cancel");
    assert_eq!(room.asked_over(), None);
    let known = room.quits();
    assert_eq!(room.asked_over(), None);
    room.answers_prompt(DONT);
    assert!(room.asked_words().contains("at work"));
    // What the user let go is not asked about again, but what is new since is.
    room.answer(YES);
    assert_eq!(known.get(), Some(true));
    let known = room.quits();
    room.answers_prompt(DONT);
    room.writes_text("two");
    room.answer(YES);
    assert_eq!(known.get(), None);
    room.answers_prompt("Cancel");
    assert_eq!(known.get(), Some(false));
    assert_eq!(room.how(&own), "Running");
}

#[gpui::test]
fn it_goes_when_none_is_at_work_and_nothing_is_closed(cx: &mut TestAppContext) {
    let mut room = open_chat("closing-idle", &[], cx);
    let all = room.chats(2);
    room.works(&all[0], "");
    room.works(&all[1], "");
    assert!(!room.cx.simulate_close());
    room.gets_idle(&all[0]);
    assert!(room.asked_over().is_some());
    room.gets_idle(&all[1]);
    assert_eq!(room.asked_over(), None);
    room.go_by(REST * 2);
    assert!(room.has_folder());
    assert_eq!(room.states(), ["Idle", "Idle"]);
    // Nor for the folder, or another one.
    let other = TestFolder::new("closing-idle-other", &["a"]);
    let recent = OpenRecent(other.0.canonicalize().unwrap().into());
    for is_closed in [true, false] {
        room.works(&all[0], "");
        match is_closed {
            true => room.closes_folder(),
            false => room.cx.dispatch_action(recent.clone()),
        }
        assert!(room.asked_over().is_some());
        room.gets_idle(&all[0]);
        assert_eq!(room.asked_over(), None);
        room.go_by(REST * 2);
        assert_eq!(room.folder(), "work");
        assert_eq!(room.states(), ["Idle", "Idle"]);
    }
    // The next time nothing is asked.
    assert!(room.cx.simulate_close());
}

#[gpui::test]
fn nothing_meant_for_something_else_closes_it(cx: &mut TestAppContext) {
    let mut room = open_chat("closing-guards", &[], cx);
    let own = room.panel.clone();
    room.works(&own, "");
    let first = room.quits();
    // At once, and with any key. The same again is the same question, whose half second is over.
    room.click(YES);
    room.go_by(HALF_SECOND);
    room.cx.simulate_keystrokes("enter space y cmd-q");
    let again = room.quits();
    assert_eq!((first.get(), again.get()), (None, Some(false)));
    room.click(YES);
    assert_eq!(first.get(), Some(true));
    // Another one takes its place, also of whether to leave the chat.
    room.click("agent-leave");
    assert!(!room.asked_words().contains("Quitting"));
    let known = room.quits();
    assert!(room.asked_words().contains("Quitting"));
    room.closes_folder();
    assert_eq!(known.get(), Some(false));
    assert!(room.asked_words().contains("Closing it"));
    // Escape is a no.
    room.go_by(HALF_SECOND);
    room.cx.simulate_keystrokes("escape");
    assert_eq!(room.asked_over(), None);
    assert!(room.has_folder());
    assert_eq!(room.how(&own), "Running");
}

#[gpui::test]
fn quitting_asks_once_for_all_windows(cx: &mut TestAppContext) {
    let mut room = open_chat("closing-windows", &[], cx);
    let own = room.panel.clone();
    room.works(&own, "");
    let main = room.cx.update(|window, _| window.window_handle());
    // One without an agent, in which the user is, and a tab in a window of its own.
    room.cx.dispatch_action(MoveTabToNewWindow);
    let mut app = room.cx.cx.clone();
    let (other, other_cx) = open_new_window(&mut app);
    let other_window = other_cx.update(|window, _| {
        window.activate_window();
        window.window_handle()
    });
    let active = |room: &mut Room| room.cx.update(|_, cx| cx.active_window());
    assert!(active(&mut room) == Some(other_window));
    let known = room.quits();
    let asked = room.asked_words();
    let says = "/work\u{201d}: 1 chat is at work.\n";
    assert!(asked.contains(says), "{asked}");
    let is_asked = |it: &Workspace, _: &App| it.ssh_question_shown().is_some();
    assert!(!other.read_with(room.cx, is_asked));
    assert!(active(&mut room) == Some(main));
    // The other window is closed meanwhile: it is asked still, for what is left.
    let _ = other_window.update(room.cx, |_, window, _| window.remove_window());
    room.cx.run_until_parked();
    assert!(room.asked_over().is_some());
    assert_eq!(known.get(), None);
    room.answer(YES);
    assert_eq!(known.get(), Some(true));

    // The command itself, and the window of the question closed under it: nothing is quit.
    room.cx.update(|_, cx| quit(cx));
    assert!(room.asked_over().is_some());
    let known = room.quits();
    assert_eq!(known.get(), Some(false));
    assert!(!room.cx.simulate_close());
    assert!(room.asked_words().contains("Closing it"));
}

/// The user can go on in other windows for as long as it is asked, and open some.
#[gpui::test]
fn a_text_in_a_window_opened_behind_the_question_is_asked_about(cx: &mut TestAppContext) {
    let mut room = open_chat("closing-opened", &[], cx);
    let own = room.panel.clone();
    room.works(&own, "");
    let known = room.quits();
    let mut app = room.cx.cx.clone();
    let (other, other_cx) = open_new_window(&mut app);
    other_cx.dispatch_action(NewTab);
    other.update(other_cx, |it, cx| {
        let editor = it.active_editor(cx).unwrap();
        let document = editor.read(cx).document().clone();
        document.update(cx, |it, cx| it.replace(&[(0..0, "new")], cx));
    });
    room.answer(YES);
    assert_eq!(known.get(), None);
    room.answers_prompt("Cancel");
    assert_eq!(known.get(), Some(false));
    assert_eq!(room.how(&own), "Running");
}

/// What ssh asks is answered first: it is not in a window that is behind another.
#[gpui::test]
fn it_waits_for_another_question_which_comes_in_view(cx: &mut TestAppContext) {
    let mut room = open_chat("closing-ssh", &[], cx);
    let own = room.panel.clone();
    room.works(&own, "");
    let main = room.cx.update(|window, _| window.window_handle());
    let question = xm_ssh::Question {
        text: "a password: ".into(),
        machine: xm_ssh::Destination::parse("ana@build").unwrap(),
        kind: xm_ssh::QuestionKind::Secret,
    };
    let _answered = room
        .workspace
        .update_in(room.cx, |it, window, cx| it.ask_ssh(question, window, cx));
    let mut app = room.cx.cx.clone();
    let (_, other_cx) = open_new_window(&mut app);
    other_cx.update(|window, _| window.activate_window());
    let known = room.quits();
    let active = room.cx.update(|_, cx| cx.active_window());
    assert!(active == Some(main));
    assert!(room.asked_words().contains("password"));
    room.cx.simulate_keystrokes("escape");
    room.go_by(HALF_SECOND * 20);
    assert!(room.asked_words().contains("Quitting"));
    room.answer(YES);
    assert_eq!(known.get(), Some(true));
}

/// Each way another folder opens in place of the one of the window, and what is said if it cannot be.
#[gpui::test]
fn another_folder_in_its_place_asks_first(cx: &mut TestAppContext) {
    let others = TestFolder::new("closing-others", &["one/a", "two/b", "gone/c"]);
    let others = others.0.canonicalize().unwrap();
    let mut room = open_chat("closing-another", &["--stay"], cx);
    let own = room.panel.clone();
    let process = room.process();
    room.works(&own, "");
    room.writes_text("mine");
    // With the dialog of the system, which a test does not have.
    let chooses = |room: &mut Room, name: &str| {
        let folder = others.join(name);
        room.workspace.update_in(room.cx, |it, window, cx| {
            it.open_chosen_folder(folder, window, cx);
        });
    };
    let recent = |room: &mut Room, name: &str| {
        let folder = OpenRecent(others.join(name).into());
        room.cx.dispatch_action(folder);
    };
    let plugin = |room: &mut Room, name: &str| {
        let what = FolderToOpen {
            folder: others.join(name),
            root: None,
            window: FolderWindow::This,
            owner: "acme.demo".into(),
            source: "Demo".into(),
        };
        room.cx.update(|_, cx| open_folder_in(what, cx));
    };
    let ways: [Way; 3] = [&chooses, &recent, &plugin];
    for way in ways {
        way(&mut room, "one");
        // Only the agents: the text stays in its tab.
        assert!(!room.cx.has_pending_prompt());
        let asked = room.asked_words();
        let says = "1 chat is at work.\n\nOpening another folder here ends its agent and all";
        assert!(asked.starts_with(says), "{asked}");
        room.answer(NO);
        assert_eq!(room.folder(), "work");
        assert_eq!(room.how(&own), "Running");
        // What cannot be opened ends nothing, so nothing is asked.
        way(&mut room, "none");
        room.cx.run_until_parked();
        assert_eq!(room.asked_over(), None);
        assert_eq!(room.folder(), "work");
    }
    let said = told(room.cx);
    assert_eq!(said.len(), 2, "{said:?}");
    // It goes away behind the question: the chats stay, as the folder does.
    plugin(&mut room, "gone");
    std::fs::remove_dir_all(others.join("gone")).unwrap();
    room.answer(YES);
    assert_eq!(room.folder(), "work");
    assert_eq!(room.how(&own), "Running");
    assert!(told(room.cx).iter().any(|it| it.contains("gone cannot")));
    assert!(is_there(process));

    // The one chosen last is opened, and the first not after it.
    recent(&mut room, "one");
    recent(&mut room, "two");
    room.answer(YES);
    assert_eq!(room.folder(), "two");
    assert_eq!(room.asked_over(), None);
    room.until_gone(process);
    let text = room.workspace.read_with(room.cx, |it, cx| {
        let editor = it.active_editor(cx).unwrap();
        assert!(!it.modified_views(cx).is_empty());
        editor.read(cx).buffer().text().to_string()
    });
    assert!(text.starts_with("mine"));
    // With nothing at work it opens at once.
    recent(&mut room, "one");
    assert_eq!(room.folder(), "one");
}

/// One of another machine never opens in place of a folder, so whether it can be reached or not, the
/// chats go on. Nor does one that is dropped on the window.
#[gpui::test]
fn a_folder_that_opens_elsewhere_or_not_at_all_asks_nothing(cx: &mut TestAppContext) {
    let mut room = open_chat("closing-elsewhere", &[], cx);
    let own = room.panel.clone();
    room.works(&own, "");
    let there = crate::remote_folder_argument("ssh://nobody/work").unwrap();
    room.cx.dispatch_action(OpenRecent(there));
    room.cx.run_until_parked();
    assert_eq!(room.asked_over(), None);
    let other = TestFolder::new("closing-dropped", &["a"]);
    room.workspace.update_in(room.cx, |it, window, cx| {
        let pane = it.area.pane.clone();
        it.drop_paths(vec![other.0.clone()], &pane, None, window, cx);
    });
    room.answers_prompt("Ok");
    assert_eq!(room.asked_over(), None);
    assert_eq!(room.folder(), "work");
    assert_eq!(room.how(&own), "Running");
}

/// Texts are not asked about, so none may be lost, also if the other folder had the same file open.
#[gpui::test]
fn what_is_written_stays_when_another_folder_opens(cx: &mut TestAppContext) {
    let others = TestFolder::new("closing-written", &["one/a"]);
    let one = others.0.canonicalize().unwrap().join("one");
    let mut room = open_chat("closing-written", &[], cx);
    let (own, work) = (room.panel.clone(), room.work());
    let opens = |room: &mut Room, folder: &Path| {
        room.workspace.update_in(room.cx, |it, window, cx| {
            it.open_chosen_folder(folder.to_owned(), window, cx);
        });
        room.cx.run_until_parked();
    };
    let opens_file = |room: &mut Room, file: PathBuf| {
        let open = |it: &mut Workspace, window: &mut Window, cx: &mut Context<_>| {
            it.open_file(&file, window, cx);
        };
        room.workspace.update_in(room.cx, open);
        room.cx.run_until_parked();
    };
    opens(&mut room, &one);
    opens_file(&mut room, work.join("a.txt"));
    opens(&mut room, &work);
    room.cx.dispatch_action(NewTab);
    room.writes_text("without a name");
    opens_file(&mut room, work.join("a.txt"));
    room.writes_text("in both");

    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room.works(&own, "");
    // The one that is open is no other: its chat goes on, and nothing is asked.
    opens(&mut room, &work);
    assert_eq!(room.asked_over(), None);
    assert_eq!(room.how(&own), "Running");
    opens(&mut room, &one);
    room.answer(YES);
    assert_eq!(room.folder(), "one");
    let mut written = room.workspace.read_with(room.cx, |it, cx| {
        let text = |view| {
            let document = it.view_document(view, cx).unwrap().read(cx);
            document.buffer().text().to_string()
        };
        let all = it.modified_views(cx).into_iter().map(text);
        all.collect::<Vec<_>>()
    });
    written.sort();
    assert_eq!(written, ["in both", "without a name"]);
    // Quitting right after asks about each.
    let known = room.quits();
    room.answers_prompt(DONT);
    assert_eq!(known.get(), None);
    room.answers_prompt(DONT);
    assert_eq!(known.get(), Some(true));
}

#[gpui::test]
fn xmide_quits_once_all_agents_are_at_rest(cx: &mut TestAppContext) {
    let _limit = Limit::new();
    let mut room = open_chat("closing-rest", &[], cx);
    let all = room.chats(2);
    room.works(&all[0], "");
    room.asks_in(&all[1]);
    // One window more, whose agents are none, and who asks twice.
    let mut app = room.cx.cx.clone();
    open_new_window(&mut app);
    room.cx.update(|_, cx| quit(cx));
    let known = Known::default();
    let its = known.clone();
    room.cx.update(|_, cx| {
        let asking = ask_before_quitting(cx);
        cx.spawn(async move |_| its.set(Some(asking.await)))
            .detach();
    });
    assert!(room.asked_words().contains("Quitting"));
    room.gets_idle(&all[0]);
    room.go_by(REST * 2);
    assert!(room.asked_over().is_some(), "one waits for an answer");
    room.gets_answer(&all[1]);
    room.of(&all[1], |room| room.until(ChatState::Ready));
    room.cx.run_until_parked();
    assert!(room.asked_words().starts_with(SOON));
    room.go_by(REST - MOMENT);
    assert!(room.asked_over().is_some() && !is_quitting());
    room.go_by(MOMENT);
    assert_eq!(room.asked_over(), None);
    assert_eq!((known.get(), is_quitting()), (Some(true), true));
}

/// Between two turns nothing says that the agent goes on.
#[gpui::test]
fn it_is_not_at_rest_if_one_goes_on_after_a_moment(cx: &mut TestAppContext) {
    let _limit = Limit::new();
    let mut room = open_chat("closing-moment", &[], cx);
    let own = room.panel.clone();
    // What waits is sent when the turn ends.
    room.asks_in(&own);
    room.click("agent-prompt");
    room.say_meanwhile("hold");
    let known = room.quits();
    room.gets_answer(&own);
    room.of(&own, |room| {
        wait_until(&room.workspace, "the message", room.cx, &|cx| {
            own.read_with(cx, |it, _| it.waiting.message.is_none())
        });
        room.until(ChatState::Working);
    });
    room.go_by(REST * 2);
    assert_eq!(known.get(), None);
    // Only a subagent goes on, and the agent after it.
    let before = room.asked_words();
    room.gets_idle(&own);
    room.go_by(REST - MOMENT);
    assert!(room.asked_words().starts_with(SOON));
    let goes_on = able("fake-1", "a", "running");
    room.says_behind(&own, goes_on.trim_end(), ChatState::Ready);
    room.cx.run_until_parked();
    assert_eq!(room.asked_words(), before, "what it said is so again");
    room.go_by(REST * 2);
    assert_eq!(known.get(), None);
    let is_done = able("fake-1", "a", "idle");
    room.says_behind(&own, is_done.trim_end(), ChatState::Ready);
    room.go_by(REST - MOMENT);
    room.says_behind(&own, "hold", ChatState::Working);
    // The time starts again.
    room.gets_idle(&own);
    room.go_by(REST - MOMENT);
    assert_eq!(known.get(), None);
    assert!(room.asked_over().is_some());
    room.go_by(MOMENT);
    assert_eq!(known.get(), Some(true));
}

#[gpui::test]
fn at_rest_the_texts_are_asked_about_and_then_the_agents_again(cx: &mut TestAppContext) {
    let _limit = Limit::new();
    let mut room = open_chat("closing-rest-texts", &[], cx);
    let own = room.panel.clone();
    let rests = |room: &mut Room| {
        room.works(&own, "");
        let known = room.quits();
        // What is let go is not asked about again.
        if room.cx.has_pending_prompt() {
            room.answers_prompt(DONT);
        }
        assert!(room.asked_over().is_some());
        known
    };
    let known = rests(&mut room);
    room.writes_text("one");
    room.gets_idle(&own);
    room.go_by(REST);
    assert_eq!((known.get(), room.asked_over()), (None, None));
    room.answers_prompt("Cancel");
    room.go_by(REST * 2);
    assert_eq!(known.get(), Some(false));

    let known = rests(&mut room);
    room.gets_idle(&own);
    room.go_by(REST);
    assert_eq!(known.get(), Some(true));

    let known = rests(&mut room);
    room.writes_text("two");
    room.gets_idle(&own);
    room.go_by(REST);
    // It goes on while a text is asked about.
    room.says_behind(&own, "hold", ChatState::Working);
    room.answers_prompt(DONT);
    assert_eq!(known.get(), None);
    assert!(room.asked_words().contains("Quitting"));
    room.answer(NO);
    assert_eq!(known.get(), Some(false));
}

#[gpui::test]
fn a_question_to_quit_that_goes_otherwise_is_a_no(cx: &mut TestAppContext) {
    let _limit = Limit::new();
    let mut room = open_chat("closing-rest-no", &[], cx);
    let own = room.panel.clone();
    // The user says no in the last moment.
    room.works(&own, "");
    let known = room.quits();
    room.gets_idle(&own);
    room.go_by(REST - MOMENT);
    room.click(NO);
    room.go_by(REST * 2);
    assert_eq!(known.get(), Some(false));
    // Another question takes its place.
    room.works(&own, "");
    let known = room.quits();
    room.closes_folder();
    room.gets_idle(&own);
    room.go_by(REST * 2);
    assert_eq!(known.get(), Some(false));
    assert!(room.has_folder());
    // Its window is gone, and there is another one.
    let mut app = room.cx.cx.clone();
    open_new_window(&mut app);
    room.works(&own, "");
    let known = room.quits();
    room.gets_idle(&own);
    room.go_by(REST - MOMENT);
    room.cx.update(|window, _| window.remove_window());
    app.executor().advance_clock(REST * 2);
    app.run_until_parked();
    assert_eq!(known.get(), Some(false));
}
