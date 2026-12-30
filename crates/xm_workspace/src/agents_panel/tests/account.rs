//! Signing in to the agent of a chat, with the fake agent and an account that is a file.

use std::fs;

use xm_agents::{AuthWork, Content, SignedIn};

use super::install::with_terminals;
use super::*;
use crate::AgentTrust;
use crate::agent_chat::{AgentChat, Login};
use crate::agent_launch::Part;
use crate::agents::tests::key;
use crate::agents_panel::account::{Account, accounts_in_words};
use crate::tests::told;

const HALF_SECOND: Duration = Duration::from_millis(500);
/// The ways of the fake agent: it itself, and its program.
const ITSELF: &str = "agent-way-0";
const PROGRAM: &str = "agent-way-1";

/// A chat with a user who is not signed in, whose account is this file.
pub(super) fn open_signed_out<'a>(
    name: &str,
    args: &[&str],
    cx: &'a mut TestAppContext,
) -> (Room<'a>, PathBuf) {
    open_account(name, args, false, cx)
}

/// The same, or one who is from before the agent is started.
fn open_account<'a>(
    name: &str,
    args: &[&str],
    is_in: bool,
    cx: &'a mut TestAppContext,
) -> (Room<'a>, PathBuf) {
    let account = format!("xm-account-{name}-{}", std::process::id());
    let account = std::env::temp_dir().join(account);
    let _ = fs::remove_file(&account);
    if is_in {
        fs::write(&account, "").unwrap();
    }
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
            it.account.shown.as_ref().map(|it| it.3.len())
        })
    }

    fn signed_in(&mut self) -> SignedIn {
        self.chat(|it| it.auth().unwrap().said()).unwrap()
    }

    /// Waits until this is so of the chat.
    pub(super) fn until_chat(&mut self, what: &str, is_so: impl Fn(&Chat) -> bool) {
        let panel = self.panel.clone();
        wait_until(&self.workspace, what, self.cx, &|cx| {
            let chat = panel.read_with(cx, |it, _| it.chat.clone());
            chat.read_with(cx, |it, _| it.chat().is_some_and(&is_so))
        });
    }

    fn until_login(&mut self, login: Login) {
        self.until_chat("the login", |it| it.login() == login);
    }

    pub(super) fn until_one_waits(&mut self) {
        self.until_chat("a question", |it| it.waiting() == 1);
    }

    /// Clicks on something of the account, once it was there for a moment.
    pub(super) fn choose(&mut self, name: &'static str) {
        self.cx.run_until_parked();
        self.cx.executor().advance_clock(HALF_SECOND);
        self.click(name);
    }

    /// Runs the login program, and writes `keys` in its terminal.
    pub(super) fn log_in(&mut self, keys: &str) {
        self.open_login();
        self.type_in_terminal(keys);
    }

    pub(super) fn open_login(&mut self) {
        self.choose(PROGRAM);
        self.answer("ssh-yes");
        self.until_printed("the fake agent signs in");
    }

    pub(super) fn type_in_terminal(&mut self, keys: &str) {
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

    pub(super) fn number(&mut self) -> u64 {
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
    assert_eq!(room.chat(Chat::is_at_account), Some(false));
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

/// Whether it is drawn now, and what it says.
fn replaced(room: &mut Room) -> Option<String> {
    let is_drawn = room.is_drawn_now("agent-login-replaced");
    let said = room.chat(Chat::login_replaced_in_words).flatten();
    assert_eq!(is_drawn, said.is_some());
    said
}

#[gpui::test]
fn who_is_signed_in_is_asked_before_another_login_takes_the_place(cx: &mut TestAppContext) {
    // It answers with an error, so what it was asked is seen.
    let args = ["--auth-status", "--authenticate=refuse"];
    let (mut room, account) = open_account("replaced", &args, true, cx);
    room.until(ChatState::Ready);
    room.click("agent-account");
    room.until_chat("what it says", |it| {
        it.auth().unwrap().said() == SignedIn::Yes
    });
    let line = "Signing in again can replace the login that The fake has, also outside xmide.";
    assert_eq!(replaced(&mut room).as_deref(), Some(line));
    let is_asked_to = |room: &mut Room| {
        room.lasts(Duration::from_millis(100));
        room.chat(|it| it.auth().unwrap().failure().is_some())
            .unwrap()
    };
    room.choose(ITSELF);
    let (way, asked) = room.asked_over().unwrap();
    assert!(!way.is_empty() && asked.starts_with(line), "{way} {asked}");
    room.cx.executor().advance_clock(HALF_SECOND);
    room.cx.simulate_keystrokes("enter y space");
    assert!(room.asked_over().is_some());
    room.answer("ssh-no");
    assert!(!is_asked_to(&mut room));
    room.choose(ITSELF);
    room.answer("ssh-yes");
    room.until_chat("the no", |it| it.auth().unwrap().failure().is_some());

    // Before its program is run they are asked once, with this too.
    room.choose(PROGRAM);
    let (_, asked) = room.asked_over().unwrap();
    assert!(
        asked.contains("This is the program of The fake") && asked.ends_with(line),
        "{asked}"
    );
    room.answer("ssh-no");
    assert_eq!(room.asked_over(), None);

    // A yes that comes when the chat is another does nothing in that.
    room.choose(ITSELF);
    with_chat(&mut room, |it, _, cx| it.start_again(cx));
    room.until(ChatState::Ready);
    room.answer("ssh-yes");
    assert!(!is_asked_to(&mut room));
    fs::remove_file(&account).unwrap();
}

#[gpui::test]
fn the_first_sign_in_is_not_longer_and_one_that_may_not_be_the_first_says_so(
    cx: &mut TestAppContext,
) {
    // The agent refused the session, and nothing is said of a login that is not there.
    let (mut room, account) = open_signed_out("first", &["--late-refusal"], cx);
    room.until(ChatState::Ready);
    room.click("agent-account");
    // It does not know `auth/status`.
    let line = "Signing in can replace a login that The fake may have, also outside xmide.";
    assert_eq!(replaced(&mut room).as_deref(), Some(line));
    room.choose(PROGRAM);
    let (_, asked) = room.asked_over().unwrap();
    assert!(asked.ends_with(line), "{asked}");
    room.answer("ssh-no");
    room.click("agent-prompt");
    room.send("say hello");
    room.until_chat("the no", |it| it.auth().unwrap().said() == SignedIn::No);
    assert_eq!((replaced(&mut room), room.ways()), (None, Some(2)));
    room.choose(PROGRAM);
    let (_, asked) = room.asked_over().unwrap();
    assert!(!asked.contains("replace"), "{asked}");
    room.answer("ssh-no");
    room.choose(ITSELF);
    assert_eq!(room.asked_over(), None);
    room.until_chat("the account", |it| {
        it.auth().unwrap().said() == SignedIn::Yes
    });
    fs::remove_file(&account).unwrap();
}

#[gpui::test]
fn a_login_by_the_program_counts_before_the_agent_knows_it(cx: &mut TestAppContext) {
    let (mut room, account) = open_signed_out("replaced-done", &["--late-refusal"], cx);
    room.until(ChatState::Ready);
    room.click("agent-prompt");
    room.run("say hello");
    // Something is said, so that the chat is not started again by itself.
    fs::write(&account, "").unwrap();
    room.run("say hello");
    fs::remove_file(&account).unwrap();
    room.log_in("o k enter");
    room.until_login(Login::Done);
    assert!(replaced(&mut room).unwrap().starts_with("Signing in again"));
    room.choose(ITSELF);
    assert!(room.asked_over().is_some());
    room.answer("ssh-no");
    assert_eq!(room.chat(Chat::login), Some(Login::Done));
    // A yes after the agent has ended signs nobody in, and that login is still told.
    room.choose(ITSELF);
    with_chat(&mut room, |it, _, _| it.end());
    room.until_chat("the end", |it| it.ways_in().len() == 1);
    room.answer("ssh-yes");
    assert_eq!(room.chat(Chat::login), Some(Login::Done));
    fs::remove_file(&account).unwrap();
}

#[gpui::test]
fn it_is_in_view_in_a_low_and_narrow_window(cx: &mut TestAppContext) {
    let (mut room, account) = open_signed_out("replaced-low", &["--late-refusal"], cx);
    room.until(ChatState::Ready);
    room.workspace.update(room.cx, |it, cx| {
        it.secondary_dock.resize(px(220.0));
        cx.notify();
    });
    room.click("agent-account");
    for height in [420.0, 700.0] {
        room.cx.simulate_resize(gpui::size(px(1000.0), px(height)));
        room.cx.run_until_parked();
        let mut bounds = |name| room.cx.debug_bounds(name).unwrap();
        let (line, block) = (
            bounds("agent-login-replaced"),
            bounds("agent-account-block"),
        );
        let (way, prompt) = (bounds(ITSELF), bounds("agent-prompt"));
        assert!(line.top() >= block.top() && line.bottom() <= block.bottom());
        assert!(block.bottom() <= prompt.top() && prompt.bottom() <= px(height));
        assert!(
            height < 700.0 || way.bottom() < line.top(),
            "{way:?} {line:?}"
        );
    }
    // It may be the first, which is not made longer.
    room.choose(ITSELF);
    assert_eq!(room.asked_over(), None);
    room.until_chat("the account", |it| it.sign_ins == 1);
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
    room.choose("agent-stop-auth");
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
    // At once: nothing was said in it.
    room.click("agent-leave");
    assert_eq!((room.state(), room.asked_over()), (None, None));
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
    room.answer("ssh-yes");
    room.until_one_waits();
    let folder = room.work();
    room.cx
        .update(|_, cx| crate::agent_trust::stop_trusting(folder, cx));
    room.until_chat("the end", |it| {
        let is_over = it.state() == ChatState::Over;
        assert!(!is_over || (it.waiting() == 0 && !it.is_at_account()));
        is_over
    });
}

#[gpui::test]
fn a_chat_that_goes_on_after_signing_in_is_not_left_without_asking(cx: &mut TestAppContext) {
    let args = &["--authenticate=ask"];
    let (mut room, account) = open_account("sign-in-leave", args, true, cx);
    room.until(ChatState::Ready);
    fs::remove_file(&account).unwrap();
    room.click("agent-prompt");
    room.send("say hello");
    room.until_chat("the no", |it| {
        it.auth().unwrap().said() == SignedIn::No && it.state() == ChatState::Ready
    });
    room.choose(ITSELF);
    room.until_one_waits();
    room.click("agent-leave");
    let (_, asked) = room.asked_over().expect("it is asked");
    assert!(asked.starts_with("This chat waits for your answer."));
    room.answer("ssh-yes");
    assert_eq!(room.state(), None);
}

#[gpui::test]
fn a_form_asked_while_signing_in_is_filled_in_and_leaves_the_keyboard_to_nothing(
    cx: &mut TestAppContext,
) {
    let (mut room, account) = open_signed_out("sign-in-form", &["--authenticate=form"], cx);
    room.until(ChatState::Over);
    let start_to_fill = |room: &mut Room| {
        room.choose(ITSELF);
        if room.signed_in() == SignedIn::Yes {
            room.answer("ssh-yes");
        }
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
    let (stop, block) = (bounds("agent-stop-auth"), bounds("agent-account-block"));
    assert!(block.top() <= stop.top() && stop.bottom() <= block.bottom());
    assert!(block.bottom() <= bounds("agent-question").top());
    assert!(bounds("agent-question-answers").bottom() <= bounds("agent-question").bottom());
    room.choose("agent-stop-auth");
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
    // There is no way to choose now, so nothing is said of them.
    assert!(!room.is_drawn_now("agent-login-replaced"));
    // At once, and not when the agent has ended.
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| {
        let number = it.chat().unwrap().number;
        it.keep_if_trusted(number, &AgentTrust::No, cx);
        let chat = it.chat().unwrap();
        assert_eq!((chat.waiting(), chat.is_at_account()), (0, false));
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
    // Its program ended well, which is all that this one says of it.
    assert_eq!(on_screen(&mut room), SignedIn::Yes);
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

/// It goes while its login program is in the terminal (`tests/listed.rs`).
#[gpui::test]
fn who_signs_in_to_an_agent_that_is_gone_is_not_told_to_start_it_again(cx: &mut TestAppContext) {
    let (mut room, account) = open_signed_out("login-gone", &["--late-refusal"], cx);
    room.until(ChatState::Ready);
    room.send("say hello");
    room.until_chat("the no", |it| it.auth().unwrap().said() == SignedIn::No);
    let first = room.number();
    room.agent_goes();
    room.lasts(Duration::from_secs(2));
    room.log_in("o k enter");
    room.until_login(Login::Done);
    // Nothing is lost by starting it again, so that is tried. The chat stays, with what it says.
    assert_eq!((room.number(), room.written()), (first, "say hello".into()));
    let said = room.chat(|it| Account::in_words(it, "The fake")).unwrap();
    assert!(said.ends_with("to know it, and cannot be."), "{said}");
    assert!(room.cx.debug_bounds("agent-gone").is_some());
    assert!(room.cx.debug_bounds("agent-account-again").is_none());
    fs::remove_file(&account).unwrap();
}

#[gpui::test]
fn a_refused_prompt_is_written_again_also_when_the_chat_holds_more(cx: &mut TestAppContext) {
    let (mut room, account) = open_signed_out("login-more", &["--late-refusal", "--pictures"], cx);
    room.until(ChatState::Ready);
    let attached = |room: &mut Room| {
        room.panel
            .read_with(room.cx, |it, _| it.attached.made.len())
    };
    let refuse = |room: &mut Room, count: usize| {
        let picture = xm_agents::Picture::new("iVBORw0KGgo=".into());
        room.panel.update(room.cx, |it, _| {
            it.attached.made = vec![picture.into()];
        });
        room.send("say hello");
        room.until_chat("the no", |it| {
            let its = it.session().unwrap();
            let entries = its.conversation().entries().len();
            entries == count && matches!(its.last_answer(), Some(Err(_)))
        });
        assert_eq!((room.written(), attached(room)), (String::new(), 0));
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
    assert_eq!(attached(&mut room), 1);
    // What starts it again has just come under the pointer.
    room.click("agent-account-again");
    assert_eq!(room.number(), number);
    room.choose("agent-account-again");
    assert_eq!(room.number(), number + 1);
    room.until(ChatState::Ready);
    assert_eq!(room.written(), "say hello");
    assert_eq!(attached(&mut room), 1);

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
fn a_refused_prompt_with_a_file_comes_back_whole(cx: &mut TestAppContext) {
    let (mut room, account) = open_signed_out("login-file", &["--late-refusal", "--pictures"], cx);
    room.until(ChatState::Ready);
    let content = vec![
        Content::Text("say @a.txt".into()),
        Content::Link {
            name: "a.txt".into(),
            uri: "file:///a.txt".into(),
        },
        Content::Picture(xm_agents::Picture::new("iVBORw0KGgo=".into())),
    ];
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    let sent = chat.update(room.cx, |it, cx| it.send(content, cx));
    room.cx.run_until_parked();
    drop(sent);
    room.until_chat("the no", |it| {
        matches!(it.session().unwrap().last_answer(), Some(Err(_)))
    });
    assert_eq!(room.written(), "");
    let number = room.number();
    room.log_in("o k enter");
    // It starts again by itself, as nothing else was said.
    room.until_chat("the next", |it| {
        let is_next = it.number > number && it.state() == ChatState::Ready;
        is_next || it.login() == Login::Done
    });
    assert_eq!(room.number(), number + 1);
    room.cx.run_until_parked();
    let pictures = room
        .panel
        .read_with(room.cx, |it, _| it.attached.made.len());
    assert_eq!((room.written(), pictures), ("say @a.txt".into(), 1));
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

/// What the Agents screen has of it.
fn on_screen(room: &mut Room) -> SignedIn {
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    agents.read_with(room.cx, |it, _| it.signed_in(&key("acme", "fake")))
}

/// Has the Agents screen say this, as another window would.
fn say_on_screen(said: SignedIn, room: &mut Room) {
    room.cx.update(|_, cx| {
        Agents::global(cx).update(cx, |it, cx| {
            let key = key("acme", "fake");
            let folder = std::env::temp_dir();
            let spec = it.launch(&key, &folder).unwrap();
            it.set_signed_in(&key, &spec, said, cx);
        });
    });
    assert_eq!(on_screen(room), said);
}

/// Has the chat do this, as its panel does.
fn with_chat(
    room: &mut Room,
    act: impl FnOnce(&mut AgentChat, &mut Window, &mut Context<AgentChat>),
) {
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update_in(room.cx, act);
    room.cx.run_until_parked();
}

#[gpui::test]
fn the_user_is_signed_out_after_a_yes_and_the_screen_has_what_the_agent_said(
    cx: &mut TestAppContext,
) {
    // One that does not say whether they are.
    let (mut room, account) = open_signed_out("sign-out", &[], cx);
    room.until(ChatState::Over);
    assert_eq!(on_screen(&mut room), SignedIn::No);
    room.choose(ITSELF);
    room.until(ChatState::Ready);
    assert_eq!(on_screen(&mut room), SignedIn::Yes);
    room.click("agent-account");
    room.choose("agent-sign-out");
    let (_, text) = room.asked_over().unwrap();
    assert!(text.contains("in other windows"), "{text}");
    room.answer("ssh-no");
    assert!(account.exists());
    room.choose("agent-sign-out");
    room.answer("ssh-yes");
    room.until_chat("the end", |it| it.auth().unwrap().said() == SignedIn::No);
    room.cx.run_until_parked();
    assert!(!account.exists());
    assert_eq!((room.ways(), on_screen(&mut room)), (Some(2), SignedIn::No));
    // With other options it can be another account, and what runs is of the one before.
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    agents.update(room.cx, |it, cx| {
        let change = |agent: &DeclaredAgent, options: &mut AgentOptions| {
            Part::Args.change(Some("--other"), agent, options)
        };
        it.change_options(&key("acme", "fake"), change, cx).unwrap();
    });
    assert_eq!(on_screen(&mut room), SignedIn::Unknown);
    room.choose(ITSELF);
    room.until_chat("the account", |it| it.sign_ins == 2);
    room.cx.run_until_parked();
    assert_eq!(on_screen(&mut room), SignedIn::Unknown);
    fs::remove_file(&account).unwrap();
}

#[gpui::test]
fn a_question_to_sign_out_is_asked_once_and_a_late_yes_is_told(cx: &mut TestAppContext) {
    let args = ["--late-refusal", "--authenticate=wait"];
    let (mut room, account) = open_account("sign-out-once", &args, true, cx);
    room.until(ChatState::Ready);
    for _ in 0..2 {
        with_chat(&mut room, |it, _, cx| it.ask_to_sign_out(cx));
    }
    room.answer("ssh-no");
    assert!(room.asked_over().is_none());
    // The user begins to sign in while it is asked, as from a window of the panel.
    with_chat(&mut room, |it, _, cx| it.ask_to_sign_out(cx));
    with_chat(&mut room, |it, window, cx| {
        it.sign_in("browser", window, cx)
    });
    room.answer("ssh-yes");
    let told = told(room.cx).concat();
    assert!(told.contains("were not signed out of The fake"), "{told}");
    assert!(account.exists());
    let work = room.chat(|it| it.auth().unwrap().work()).unwrap();
    assert_eq!(work, Some(AuthWork::SigningIn));
    fs::remove_file(&account).unwrap();
}

#[gpui::test]
fn an_agent_that_does_not_sign_out_is_not_asked_to(cx: &mut TestAppContext) {
    let (mut room, account) = open_account("no-logout", &["--no-logout"], true, cx);
    room.until(ChatState::Ready);
    room.click("agent-account");
    assert_eq!(room.ways(), Some(2));
    assert!(room.cx.debug_bounds("agent-sign-out").is_none());
    with_chat(&mut room, |it, _, cx| it.ask_to_sign_out(cx));
    assert!(room.asked_over().is_none());
    fs::remove_file(&account).unwrap();
}

/// The accounts that the Agents screen shows of the agent.
fn whose(room: &mut Room) -> Option<Vec<String>> {
    room.cx.run_until_parked();
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    let known = agents.read_with(room.cx, |it, _| it.accounts(&key("acme", "fake")));
    known.map(|it| accounts_in_words(&it))
}

/// The agent says that these are the accounts of the user.
fn say_whose(accounts: &str, room: &mut Room) {
    room.say(&format!("account {accounts}"));
}

#[gpui::test]
fn the_screen_says_which_account_it_is(cx: &mut TestAppContext) {
    let (mut room, account) = open_account("whose", &["--auth-status"], true, cx);
    room.until(ChatState::Ready);
    room.until_chat("what it says", |it| it.auth().unwrap().accounts().is_some());
    assert_eq!(whose(&mut room).unwrap(), ["Pro \u{b7} a@b.c"]);
    say_whose(
        r#"[{"label": "Team", "email": "d\u202e@b.c", "organization": "Acme", "active": true}]"#,
        &mut room,
    );
    let team = "Team \u{b7} d\u{fffd}@b.c \u{b7} Acme";
    assert_eq!(whose(&mut room).unwrap(), [team]);
    room.workspace
        .update_in(room.cx, |it, window, cx| it.open_agents(window, cx));
    let height = |room: &mut Room| {
        room.cx.run_until_parked();
        room.cx.debug_bounds("agent-sign-in").unwrap().size.height
    };
    let with_account = height(&mut room);
    assert!(room.cx.debug_bounds("agent-signed-in-as").is_some());

    with_chat(&mut room, |it, _, cx| it.ask_to_sign_out(cx));
    room.answer("ssh-yes");
    let has_gone = account.clone();
    room.until_chat("the end", |it| {
        !has_gone.exists() && it.auth().unwrap().work().is_none()
    });
    assert_eq!(whose(&mut room), None);
    assert!(height(&mut room) < with_account - px(15.0));
}

#[gpui::test]
fn the_question_to_sign_out_says_which_account_it_is(cx: &mut TestAppContext) {
    let (mut room, account) = open_account("whose-out", &["--auth-status"], true, cx);
    room.until(ChatState::Ready);
    room.until_chat("what it says", |it| it.auth().unwrap().accounts().is_some());
    with_chat(&mut room, |it, _, cx| it.ask_to_sign_out(cx));
    let (shown, text) = room.asked_over().unwrap();
    assert_eq!(shown, "Pro \u{b7} a@b.c");
    let said = "Above is what The fake says of your account. The fake is asked";
    assert!(text.starts_with(said), "{text}");
    // The same again leaves it there. Another takes it away: they would sign out of that one.
    say_whose(r#"[{"label": "Pro", "email": "a@b.c"}]"#, &mut room);
    assert!(room.asked_over().is_some());
    say_whose(r#"[{"label": "Team", "email": "d@b.c"}]"#, &mut room);
    assert!(room.asked_over().is_none());
    let told = told(room.cx).concat();
    assert!(
        told.contains("not signed out") && !told.contains('@'),
        "{told}"
    );
    assert!(account.exists());
    with_chat(&mut room, |it, _, cx| it.ask_to_sign_out(cx));
    assert_eq!(room.asked_over().unwrap().0, "Team \u{b7} d@b.c");
    fs::remove_file(&account).unwrap();
}

#[gpui::test]
fn an_agent_that_ends_takes_the_account_with_it(cx: &mut TestAppContext) {
    let (mut room, account) = open_account("whose-end", &["--auth-status"], true, cx);
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    // The screen is drawn again when they have changed.
    let changes = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = changes.clone();
    let _seen = room
        .cx
        .update(|_, cx| cx.observe(&agents, move |_, _| count.set(count.get() + 1)));
    for is_left in [true, false] {
        if room.state().is_none() {
            room.click("agent-acme-fake");
        }
        room.until(ChatState::Ready);
        room.until_chat("what it says", |it| it.auth().unwrap().accounts().is_some());
        assert!(whose(&mut room).is_some());
        let before = changes.get();
        with_chat(&mut room, |it, _, cx| it.ask_to_sign_out(cx));
        assert!(room.asked_over().is_some());
        match is_left {
            true => with_chat(&mut room, |it, _, cx| it.leave(cx)),
            false => {
                room.say_and_leave("exit");
                room.until(ChatState::Over);
            }
        }
        assert_eq!(whose(&mut room), None);
        assert!(changes.get() > before);
        // Whether they are signed in is said as of the last time, as before.
        assert_eq!(on_screen(&mut room), SignedIn::Yes);
        assert!(room.asked_over().is_none());
        assert!(!told(room.cx).concat().contains("signed out"));
    }
    fs::remove_file(&account).unwrap();
}

#[gpui::test]
fn who_is_signed_in_by_a_key_still_is_after_signing_out(cx: &mut TestAppContext) {
    let (mut room, account) = open_account("key", &["--auth-status", "--key"], true, cx);
    room.until(ChatState::Ready);
    room.until_chat("what it says", |it| {
        it.auth().unwrap().said() == SignedIn::Yes
    });
    room.click("agent-account");
    room.choose("agent-sign-out");
    room.answer("ssh-yes");
    let has_gone = account.clone();
    room.until_chat("the end", |it| {
        !has_gone.exists() && it.auth().unwrap().work().is_none()
    });
    // It said no by doing it, and then that they are.
    room.until_chat("what it says", |it| {
        it.auth().unwrap().said() == SignedIn::Yes
    });
    room.cx.run_until_parked();
    assert_eq!(
        (on_screen(&mut room), room.ways()),
        (SignedIn::Yes, Some(2))
    );
}

#[gpui::test]
fn who_is_refused_is_shown_the_ways_also_if_the_agent_says_they_are_signed_in(
    cx: &mut TestAppContext,
) {
    let args = ["--auth-status", "--expired"];
    let (mut room, account) = open_account("expired", &args, true, cx);
    room.until(ChatState::Over);
    // Another, which is not drawn until the agent has said both.
    let show = |room: &mut Room, id: &'static str| {
        room.workspace
            .update(room.cx, |it, cx| it.select_secondary_panel(&id.into(), cx));
        room.cx.run_until_parked();
    };
    show(&mut room, OutlinePanel::ID);
    with_chat(&mut room, |it, _, cx| it.start_again(cx));
    room.until(ChatState::Over);
    with_chat(&mut room, |it, _, _| it.ask_auth_status());
    room.until_chat("what it says", |it| {
        it.auth().unwrap().said() == SignedIn::Yes
    });
    show(&mut room, AgentsPanel::ID);
    assert_eq!(room.ways(), Some(2));
    fs::remove_file(&account).unwrap();
}

#[gpui::test]
fn a_chat_that_the_agent_signed_in_is_not_to_be_started_again_for_a_login_program(
    cx: &mut TestAppContext,
) {
    let args = ["--late-refusal", "--authenticate=ask"];
    let (mut room, account) = open_signed_out("both-ways", &args, cx);
    room.until(ChatState::Ready);
    // The login program is of the chat before.
    room.click("agent-account");
    room.choose(PROGRAM);
    room.answer("ssh-yes");
    room.until_printed("the fake agent signs in");
    with_chat(&mut room, |it, _, cx| it.start_again(cx));
    room.until(ChatState::Ready);
    // This one has a conversation, which starting again would end.
    room.click("agent-prompt");
    for count in 1..=2 {
        room.send("say hello");
        room.until_chat("the no", |it| {
            let its = it.session().unwrap();
            let entries = its.conversation().entries().len();
            entries == count && matches!(its.last_answer(), Some(Err(_)))
        });
    }
    room.choose(ITSELF);
    room.until_one_waits();
    room.type_in_terminal("o k enter");
    room.until_login(Login::Done);
    room.choose("agent-answer-2");
    room.until_chat("the account", |it| it.sign_ins == 1);
    assert_eq!(room.ways(), None);
    room.click("agent-account");
    assert_eq!(room.ways(), Some(2));
    assert!(room.cx.debug_bounds("agent-account-again").is_none());
    fs::remove_file(&account).unwrap();
}

#[gpui::test]
fn a_try_that_comes_to_nothing_says_nothing_on_the_screen(cx: &mut TestAppContext) {
    let (mut room, _) = open_signed_out("account-nothing", &["--authenticate=wait"], cx);
    room.until(ChatState::Over);
    assert_eq!(on_screen(&mut room), SignedIn::No);
    // They signed in in another window.
    say_on_screen(SignedIn::Yes, &mut room);
    room.choose(ITSELF);
    room.choose("agent-stop-auth");
    // The agent answers that it was cancelled.
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.read_with(room.cx, |it, _| it.ask_auth_status());
    room.cx.run_until_parked();
    assert_eq!(on_screen(&mut room), SignedIn::Yes);
}

#[gpui::test]
fn an_agent_that_knows_is_asked_when_somebody_looks(cx: &mut TestAppContext) {
    let args = ["--late-refusal", "--auth-status", "--keep-in"];
    let (mut room, account) = open_signed_out("status", &args, cx);
    // Before it refuses anything.
    room.until_chat("what it says", |it| {
        it.auth().is_some_and(|it| it.said() == SignedIn::No)
    });
    assert_eq!((room.ways(), on_screen(&mut room)), (Some(2), SignedIn::No));
    // Signed in elsewhere, which it says when the user looks. What they opened stays.
    fs::write(&account, "").unwrap();
    room.click("agent-account");
    assert_eq!(room.ways(), None);
    room.click("agent-account");
    room.until_chat("what it says", |it| {
        it.auth().unwrap().said() == SignedIn::Yes
    });
    assert_eq!(
        (on_screen(&mut room), room.ways()),
        (SignedIn::Yes, Some(2))
    );
    // And so it does with what opened by itself. What comes with the answer cannot be pressed at
    // once.
    fs::remove_file(&account).unwrap();
    with_chat(&mut room, |it, _, _| it.ask_auth_status());
    room.until_chat("what it says", |it| {
        it.auth().unwrap().said() == SignedIn::No
    });
    room.cx.run_until_parked();
    assert!(room.cx.debug_bounds("agent-sign-out").is_none());
    room.cx.executor().advance_clock(HALF_SECOND);
    fs::write(&account, "").unwrap();
    with_chat(&mut room, |it, _, _| it.ask_auth_status());
    room.until_chat("what it says", |it| {
        it.auth().unwrap().said() == SignedIn::Yes
    });
    room.click("agent-sign-out");
    assert!(room.asked_over().is_none());
    room.choose("agent-sign-out");
    room.answer("ssh-yes");
    room.until_chat("the no", |it| it.auth().unwrap().failure().is_some());
    assert_eq!(on_screen(&mut room), SignedIn::Yes);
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
