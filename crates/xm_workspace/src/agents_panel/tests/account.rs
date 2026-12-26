//! Signing in to the agent of a chat, with the fake agent and an account that is a file.

use std::fs;

use xm_agents::SignedIn;

use super::install::with_terminals;
use super::*;
use crate::AgentTrust;
use crate::agent_chat::{AgentChat, Login};
use crate::tests::told;

const HALF_SECOND: Duration = Duration::from_millis(500);
/// The ways of the fake agent: it itself, and its program.
const ITSELF: &str = "agent-way-0";
const PROGRAM: &str = "agent-way-1";

/// A chat with a user who is not signed in, whose account is this file.
fn open_signed_out<'a>(
    name: &str,
    args: &[&str],
    cx: &'a mut TestAppContext,
) -> (Room<'a>, PathBuf) {
    let account = format!("xm-account-{name}-{}", std::process::id());
    let account = std::env::temp_dir().join(account);
    let _ = fs::remove_file(&account);
    let its = format!("--account={}", account.display());
    let mut room = open(name, &[&[&*its], args].concat(), cx);
    with_terminals("/bin/cat".into(), &mut room);
    room.trust();
    room.click("agent-acme-fake");
    (room, account)
}

impl Room<'_> {
    /// How many ways to sign in are offered now, if the account is shown.
    fn ways(&mut self) -> Option<usize> {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, _| {
            it.account.shown.as_ref().map(|(_, _, ways)| ways.len())
        })
    }

    fn signed_in(&mut self) -> SignedIn {
        self.chat(|it| it.auth().unwrap().said()).unwrap()
    }

    /// Waits until this is so of the chat.
    fn until_chat(&mut self, what: &str, is_so: impl Fn(&Chat) -> bool) {
        let panel = self.panel.clone();
        wait_until(&self.workspace, what, self.cx, &|cx| {
            let chat = panel.read_with(cx, |it, _| it.chat.clone());
            chat.read_with(cx, |it, _| it.chat().is_some_and(&is_so))
        });
    }

    fn until_login(&mut self, login: Login) {
        self.until_chat("the login", |it| it.login() == login);
    }

    fn until_one_waits(&mut self) {
        self.until_chat("a question", |it| it.waiting() == 1);
    }

    /// Clicks on something of the account, once it was there for a moment.
    fn choose(&mut self, name: &'static str) {
        self.cx.run_until_parked();
        self.cx.executor().advance_clock(HALF_SECOND);
        self.click(name);
    }

    /// Runs the login program, and writes `keys` in its terminal.
    fn log_in(&mut self, keys: &str) {
        self.choose(PROGRAM);
        self.answer("ssh-yes");
        self.until_printed("the fake agent signs in");
        self.type_in_terminal(keys);
    }

    fn type_in_terminal(&mut self, keys: &str) {
        let panel = self.terminals();
        self.cx.update(|window, cx| {
            TerminalPanel::focus()(&panel.into(), window, cx);
        });
        self.cx.simulate_keystrokes(keys);
    }

    fn terminals(&mut self) -> Entity<TerminalPanel> {
        let panel = |it: &Workspace, _: &App| it.terminal_panel().unwrap();
        self.workspace.read_with(self.cx, panel)
    }

    fn number(&mut self) -> u64 {
        self.chat(|it| it.number).unwrap()
    }
}

#[gpui::test]
fn the_agent_signs_the_user_in(cx: &mut TestAppContext) {
    let (mut room, account) = open_signed_out("sign-in", &[], cx);
    room.until(ChatState::Over);
    assert!(room.problem().ends_with("Sign in to it first."));
    let process = room.process();
    // Not at once, nor by a click that went down then or brings the window to the front, nor by
    // the rest of a double click: each was for something else.
    room.click(ITSELF);
    let at = room.cx.debug_bounds(ITSELF).unwrap().center();
    let left = MouseButton::Left;
    room.cx.simulate_mouse_down(at, left, Modifiers::default());
    room.cx.executor().advance_clock(HALF_SECOND);
    room.cx.simulate_mouse_up(at, left, Modifiers::default());
    for (first_mouse, click_count) in [(true, 1), (false, 2)] {
        room.cx.simulate_event(gpui::MouseDownEvent {
            position: at,
            click_count,
            first_mouse,
            ..Default::default()
        });
        room.cx.simulate_event(gpui::MouseUpEvent {
            position: at,
            click_count,
            ..Default::default()
        });
    }
    room.cx.run_until_parked();
    assert_eq!(room.chat(Chat::is_signing_in), Some(false));
    assert!(!account.exists());
    room.choose(ITSELF);
    room.until(ChatState::Ready);
    assert!(account.exists());
    assert_eq!(room.process(), process, "on the same connection");
    assert_eq!((room.problem(), room.ways()), (String::new(), None));

    // What the agent refuses later can be sent again after signing in, before what was written.
    fs::remove_file(&account).unwrap();
    room.click("agent-prompt");
    room.send("say hello");
    room.until_chat("the no", |it| {
        it.auth().unwrap().said() == SignedIn::No && it.state() == ChatState::Ready
    });
    assert_eq!((room.written(), room.ways()), (String::new(), Some(2)));
    room.cx.simulate_input("more");
    room.choose(ITSELF);
    room.until_chat("the account", |it| {
        it.auth().unwrap().said() == SignedIn::Yes
    });
    room.cx.run_until_parked();
    assert_eq!(room.written(), "say hello\n\nmore");
    // It can be hidden and shown.
    assert_eq!(room.ways(), None);
    room.click("agent-account");
    assert_eq!(room.ways(), Some(2));
    room.click("agent-account");
    assert_eq!(room.ways(), None);
    fs::remove_file(&account).unwrap();
}

#[gpui::test]
fn what_the_agent_asks_while_it_signs_in_is_answered_over_the_prompt(cx: &mut TestAppContext) {
    let (mut room, account) = open_signed_out("sign-in-asks", &["--authenticate=ask"], cx);
    room.until(ChatState::Over);
    room.choose(ITSELF);
    room.until_one_waits();
    room.cx.run_until_parked();
    assert!(room.cx.debug_bounds("agent-status").is_some());
    // Stopped, which takes the question away.
    assert_eq!(room.ways(), Some(0));
    room.choose("agent-stop-sign-in");
    assert_eq!(room.chat(Chat::waiting), Some(0));
    assert!(room.panel.read_with(room.cx, |it, _| it.question.is_none()));
    assert_eq!((room.ways(), room.number()), (Some(2), 1));
    // Not opened, which the agent tells.
    room.choose(ITSELF);
    room.until_one_waits();
    room.choose("agent-answer-0");
    room.until_chat("the no", |it| it.auth().unwrap().failure().is_some());
    assert_eq!((room.ways(), room.cx.opened_url()), (Some(2), None));
    // Left, and there is nobody to answer.
    room.choose(ITSELF);
    room.until_one_waits();
    room.click("agent-leave");
    assert!(room.panel.read_with(room.cx, |it, _| it.question.is_none()));
    room.click("agent-acme-fake");
    room.until(ChatState::Over);

    room.choose(ITSELF);
    room.until_one_waits();
    room.choose("agent-answer-2");
    let opened = room.cx.opened_url();
    assert_eq!(opened.as_deref(), Some("https://example.com/in"));
    room.until(ChatState::Ready);
    assert!(account.exists());
    fs::remove_file(&account).unwrap();

    // Nothing is asked for an agent that may not work there any more.
    room.click("agent-account");
    room.choose(ITSELF);
    room.until_one_waits();
    let folder = room.work();
    room.cx
        .update(|_, cx| crate::agent_trust::stop_trusting(folder, cx));
    room.until_chat("the end", |it| {
        let is_over = it.state() == ChatState::Over;
        assert!(!is_over || (it.waiting() == 0 && !it.is_signing_in()));
        is_over
    });
}

#[gpui::test]
fn a_form_asked_while_signing_in_is_filled_in_and_leaves_the_keyboard_to_nothing(
    cx: &mut TestAppContext,
) {
    let (mut room, account) = open_signed_out("sign-in-form", &["--authenticate=form"], cx);
    room.until(ChatState::Over);
    let start_to_fill = |room: &mut Room| {
        room.choose(ITSELF);
        room.until_one_waits();
        room.choose("agent-field-0");
        room.cx.simulate_input("red");
    };
    // What is typed on when it goes is for nobody.
    let is_for_nobody = |room: &mut Room| {
        room.cx.run_until_parked();
        assert!(room.panel.read_with(room.cx, |it, _| it.question.is_none()));
        room.cx.simulate_input("more");
        assert_eq!(room.written(), "");
        let has_it = |it: &mut AgentsPanel, window: &mut Window, _: &mut Context<AgentsPanel>| {
            it.focus_handle.is_focused(window)
        };
        assert!(room.panel.update_in(room.cx, has_it));
    };
    start_to_fill(&mut room);
    // In a low window too, all of what stops it is in view, over the form.
    room.cx.simulate_resize(gpui::size(px(1200.0), px(460.0)));
    room.cx.run_until_parked();
    let mut bounds = |name| room.cx.debug_bounds(name).unwrap();
    let (stop, block) = (bounds("agent-stop-sign-in"), bounds("agent-account-block"));
    assert!(block.top() <= stop.top() && stop.bottom() <= block.bottom());
    assert!(block.bottom() <= bounds("agent-question").top());
    assert!(bounds("agent-question-answers").bottom() <= bounds("agent-question").bottom());
    room.choose("agent-stop-sign-in");
    is_for_nobody(&mut room);
    assert_eq!((room.ways(), account.exists()), (Some(2), false));
    room.cx.simulate_resize(gpui::size(px(1200.0), px(800.0)));
    // Closed without an answer, which the agent tells.
    room.choose(ITSELF);
    room.until_one_waits();
    room.choose("agent-answer-1");
    room.until_chat("the no", |it| it.auth().unwrap().failure().is_some());

    start_to_fill(&mut room);
    room.choose("agent-answer-2");
    room.until(ChatState::Ready);
    assert!(account.exists());
    fs::remove_file(&account).unwrap();

    room.click("agent-account");
    start_to_fill(&mut room);
    // At once, and not when the agent has ended.
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| {
        let number = it.chat().unwrap().number;
        it.keep_if_trusted(number, &AgentTrust::No, cx);
        let chat = it.chat().unwrap();
        assert_eq!((chat.waiting(), chat.is_signing_in()), (0, false));
    });
    is_for_nobody(&mut room);
}

#[gpui::test]
fn the_program_of_the_agent_signs_in_in_a_terminal_and_it_is_connected_again(
    cx: &mut TestAppContext,
) {
    let (mut room, account) = open_signed_out("login", &["--late-refusal"], cx);
    room.until(ChatState::Ready);
    room.send("say hello");
    room.until_chat("the no", |it| it.auth().unwrap().said() == SignedIn::No);
    let (first, process) = (room.number(), room.process());

    // All that is run is shown first, and a no runs nothing.
    room.choose(PROGRAM);
    let (command, text) = room.asked_over().unwrap();
    let args = format!("--account={} --late-refusal login", account.display());
    // A space where a line is broken has a mark, and where that is depends on the folder.
    let command = command.replace('\u{2423}', " ");
    assert_eq!(command, format!("{} {args}", fake_agent().display()));
    assert!(text.contains("The fake"), "{text}");
    room.answer("ssh-no");
    room.until_login(Login::None);
    assert!(room.terminal(|_| ()).is_none());

    // One that does not end well, or whose terminal is closed, is told, and nothing else is.
    room.log_in("n o enter");
    let titles = room.terminal(TerminalPanel::titles).unwrap();
    assert_eq!(titles, ["Signing in to The fake"]);
    room.until_login(Login::Failed);
    room.choose(PROGRAM);
    room.answer("ssh-yes");
    room.until_printed("the fake agent signs in");
    room.until_login(Login::Going);
    let terminals = room.terminals();
    terminals.update(room.cx, |it, cx| it.close(it.active(), cx));
    room.until_login(Login::Failed);
    assert_eq!((room.number(), room.signed_in()), (first, SignedIn::No));

    room.log_in("o k enter");
    room.until_chat("another chat", |it| it.number != first);
    room.until(ChatState::Ready);
    room.until_gone(process);
    assert_eq!((room.number(), room.ways()), (first + 1, None));
    // What was refused is there to be sent.
    assert_eq!(room.written(), "say hello");
    room.click("agent-prompt");
    room.cx.simulate_keystrokes("enter");
    room.until_chat("the answer", |it| {
        it.session().is_some_and(|it| it.last_answer().is_some())
    });

    // One that has said something is not taken away from the user.
    let second = room.number();
    room.click("agent-account");
    room.log_in("o k enter");
    room.until_login(Login::Done);
    assert_eq!(room.number(), second);
    assert!(room.copy_all().ends_with("hello"));
    room.choose("agent-account-again");
    assert_ne!(room.number(), second);
    room.until(ChatState::Ready);
    fs::remove_file(&account).unwrap();
}

#[gpui::test]
fn a_refused_prompt_is_written_again_also_when_the_chat_holds_more(cx: &mut TestAppContext) {
    let (mut room, account) = open_signed_out("login-more", &["--late-refusal"], cx);
    room.until(ChatState::Ready);
    let refuse = |room: &mut Room, count: usize| {
        room.send("say hello");
        room.until_chat("the no", |it| {
            let its = it.session().unwrap();
            let entries = its.conversation().entries().len();
            entries == count && matches!(its.last_answer(), Some(Err(_)))
        });
        assert_eq!(room.written(), "");
    };
    // The login program is of the chat before, and ends while the ways of this one are in view.
    room.click("agent-account");
    room.choose(PROGRAM);
    room.answer("ssh-yes");
    room.until_printed("the fake agent signs in");
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, AgentChat::start_again);
    room.until(ChatState::Ready);
    room.click("agent-prompt");
    refuse(&mut room, 1);
    refuse(&mut room, 2);
    assert_eq!(room.ways(), Some(2));
    room.cx.executor().advance_clock(HALF_SECOND);
    let number = room.number();
    room.type_in_terminal("o k enter");
    room.until_login(Login::Done);
    room.cx.run_until_parked();
    assert_eq!(
        (room.written(), room.number()),
        ("say hello".into(), number)
    );
    // What starts it again has just come under the pointer.
    room.click("agent-account-again");
    assert_eq!(room.number(), number);
    room.choose("agent-account-again");
    assert_eq!(room.number(), number + 1);
    room.until(ChatState::Ready);
    assert_eq!(room.written(), "say hello");

    // After something that was answered.
    room.click("agent-prompt");
    room.cx.simulate_keystrokes("enter");
    room.until_chat("the answer", |it| {
        it.session()
            .is_some_and(|it| matches!(it.last_answer(), Some(Ok(_))))
    });
    fs::remove_file(&account).unwrap();
    let count = room.chat(|it| it.session().unwrap().conversation().entries().len());
    refuse(&mut room, count.unwrap() + 1);
    room.log_in("o k enter");
    room.until_login(Login::Done);
    room.cx.run_until_parked();
    assert_eq!(room.written(), "say hello");
    // The user goes on with it, and signs in once more: it is there already.
    let prompt = room.panel.read_with(room.cx, |it, _| it.prompt.clone());
    prompt.update(room.cx, |it, cx| {
        let document = it.document().clone();
        document.update(cx, |it, cx| it.reload("say helloX", cx));
    });
    room.log_in("o k enter");
    room.until_chat("the login", |it| it.login() == Login::Done);
    room.cx.run_until_parked();
    assert_eq!(room.written(), "say helloX");
    fs::remove_file(&account).unwrap();
}

#[gpui::test]
fn the_button_of_the_account_fits_in_a_narrow_panel(cx: &mut TestAppContext) {
    let (mut room, _) = open_signed_out("narrow", &[], cx);
    room.until(ChatState::Over);
    room.workspace.update(room.cx, |it, cx| {
        it.secondary_dock.resize(px(220.0));
        cx.notify();
    });
    room.cx.run_until_parked();
    let mut bounds = |name| room.cx.debug_bounds(name).unwrap();
    let (panel, button) = (bounds("agent-messages"), bounds("agent-account"));
    let last = bounds("agent-leave");
    assert!(panel.size.width <= px(220.0));
    assert!(button.right() <= last.left() && last.right() <= panel.right());
    // With room for the start of the name of the agent.
    assert!(button.left() - panel.left() >= px(60.0), "{button:?}");
}

#[gpui::test]
fn one_login_program_of_an_agent_runs_at_a_time_and_is_of_the_chat_there_is(
    cx: &mut TestAppContext,
) {
    let (mut room, account) = open_signed_out("login-once", &[], cx);
    room.until(ChatState::Over);
    room.choose(PROGRAM);
    assert!(room.asked_over().is_some());
    assert_eq!(room.ways(), Some(0));
    // The chat is another, as in another window, and the question is still there.
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, AgentChat::start_again);
    room.until(ChatState::Over);
    let sign_in = |room: &mut Room| {
        chat.update_in(room.cx, |it, window, cx| it.sign_in("shell", window, cx));
    };
    sign_in(&mut room);
    let told = told(room.cx).concat();
    assert!(told.contains("signing in to The fake already"), "{told}");
    assert_eq!(room.chat(Chat::login), Some(Login::None));
    let number = room.number();
    room.answer("ssh-yes");
    room.until_printed("the fake agent signs in");
    room.type_in_terminal("o k enter");
    // It was refused too, and is connected again.
    room.until(ChatState::Ready);
    assert_eq!(room.number(), number + 1);
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    assert!(agents.read_with(room.cx, |it, _| it.signing_in.is_empty()));
    fs::remove_file(&account).unwrap();
}

/// The folder is not trusted any more, while the user is asked about the login program or while
/// it runs.
fn take_back_trust(name: &str, is_running: bool, cx: &mut TestAppContext) {
    let (mut room, _) = open_signed_out(name, &[], cx);
    room.until(ChatState::Over);
    room.choose(PROGRAM);
    if is_running {
        room.answer("ssh-yes");
        room.until_printed("the fake agent signs in");
    }
    let folder = room.work();
    room.cx
        .update(|_, cx| crate::agent_trust::stop_trusting(folder, cx));
    if is_running {
        room.until_login(Login::Failed);
        assert_eq!(room.terminal(TerminalPanel::agents_at_work), Some(0));
    } else {
        room.answer("ssh-yes");
        room.until_login(Login::None);
        assert!(room.terminal(|_| ()).is_none());
        assert!(told(room.cx).concat().contains("was not opened"));
    }
}

#[gpui::test]
fn the_login_program_is_not_run_in_a_folder_that_is_not_trusted_any_more(cx: &mut TestAppContext) {
    take_back_trust("login-refused", false, cx);
}

#[gpui::test]
fn the_login_program_is_ended_when_the_folder_is_not_trusted_any_more(cx: &mut TestAppContext) {
    take_back_trust("login-ended", true, cx);
}
