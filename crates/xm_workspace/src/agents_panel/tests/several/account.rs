//! The user signs in from one chat, and others with the same agent wait for it.

use std::fs;

use xm_agents::SignedIn;

use super::*;
use crate::agent_chat::Login;

const ITSELF: &str = "agent-way-0";

/// Chats with a user who is not signed in. The file is there while they are.
struct Chats<'a> {
    room: Room<'a>,
    account: PathBuf,
}

impl Drop for Chats<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.account);
    }
}

/// So many of the agent fake, and one more of another.
fn open_out<'a>(
    name: &str,
    args: &[&str],
    count: usize,
    cx: &'a mut TestAppContext,
) -> (Chats<'a>, Vec<Entity<AgentsPanel>>) {
    let account = format!("xm-account-{name}-{}", std::process::id());
    let account = std::env::temp_dir().join(account);
    let _ = fs::remove_file(&account);
    let its = format!("--account={}", account.display());
    let args = [&[&*its], args].concat();
    let path = std::env::var("PATH").unwrap();
    let mut room = open_with_agents(name, cx, |it, cx| {
        it.pretend(agent("fake", &args), found(), &path, cx);
        it.pretend(agent("other", &args), found(), &path, cx);
    });
    room.go_by(HALF_SECOND);
    room.trust();
    let mut all = vec![room.panel.clone()];
    all.extend((0..count).map(|_| room.add_chat()));
    for (at, panel) in all.iter().enumerate() {
        room.start_in(panel, ["fake", "other"][usize::from(at == count)]);
    }
    (Chats { room, account }, all)
}

impl Room<'_> {
    fn number_in(&mut self, panel: &Entity<AgentsPanel>) -> u64 {
        self.of(panel, |room| room.chat(|it| it.number).unwrap())
    }

    fn until_all(&mut self, all: &[Entity<AgentsPanel>], state: ChatState) {
        for it in all {
            self.of(it, |room| room.until(state));
        }
    }

    fn focus_terminal(&mut self) {
        let panel = self
            .workspace
            .read_with(self.cx, |it, _| it.terminal_panel().unwrap());
        self.cx
            .update(|window, cx| TerminalPanel::focus()(&panel.into(), window, cx));
    }

    fn sign_in_in(&mut self, panel: &Entity<AgentsPanel>) {
        let chat = panel.read_with(self.cx, |it, _| it.chat.clone());
        chat.update_in(self.cx, |it, window, cx| it.sign_in("browser", window, cx));
        // It is asked first where the user is signed in already.
        if self.asked_over().is_some() {
            self.answer("ssh-yes");
        }
    }

    /// Waits until the agent of each has said `said` of the user, with who that is if they are signed in.
    fn until_all_say(&mut self, all: &[Entity<AgentsPanel>], said: SignedIn) {
        for it in all {
            self.of(it, |room| {
                room.until_chat("what it says", |it| {
                    let auth = it.auth().unwrap();
                    auth.said() == said && auth.accounts().is_some() == (said == SignedIn::Yes)
                });
            });
        }
    }

    /// The prompt is refused.
    fn refuse_in(&mut self, panel: &Entity<AgentsPanel>, prompt: &str) {
        self.of(panel, |room| {
            room.say_and_leave(prompt);
            room.until_chat("the no", |it| {
                matches!(it.session().unwrap().last_answer(), Some(Err(_)))
            });
        });
    }

    /// The prompts that were answered or refused in it.
    fn prompts_in(&mut self, panel: &Entity<AgentsPanel>) -> usize {
        self.of(panel, |room| {
            room.chat(|it| {
                it.session()
                    .map_or(0, |it| it.conversation().entries().len())
            })
            .unwrap()
        })
    }
}

#[gpui::test]
fn who_signs_in_in_one_chat_goes_on_in_the_others_of_that_agent(cx: &mut TestAppContext) {
    let (mut chats, all) = open_out("in-all", &[], 3, cx);
    let room = &mut chats.room;
    room.until_all(&all, ChatState::Over);
    // One of them is written in.
    let prompt = all[1].read_with(room.cx, |it, _| it.prompt.clone());
    prompt.update(room.cx, |it, cx| it.replace_selection("a draft", cx));
    room.go_by(HALF_SECOND);
    room.click(ITSELF);
    room.until_all(&all[..3], ChatState::Ready);
    assert_eq!(room.of(&all[1], |room| room.written()), "a draft");
    for it in &all[..3] {
        assert_eq!(room.prompts_in(it), 0);
    }
    // The other agent was not told, though it would take the user now.
    room.go_by(HALF_SECOND);
    assert_eq!(room.of(&all[3], |room| room.state()), Some(ChatState::Over));
    assert_eq!(room.number_in(&all[3]), 1);
    // Nor is one that was started in another way: it can be another account.
    fs::remove_file(&chats.account).unwrap();
    let room = &mut chats.room;
    let first = agent("fake", &[]).key;
    let chat = all[1].read_with(room.cx, |it, _| it.chat.clone());
    let its = format!("--account={}", chats.account.display());
    change_options("fake", room, |it| {
        it.args = Some(vec![its, "--b".into()]);
        it.given_to = Some("fake".into());
    });
    chat.update(room.cx, |it, cx| it.start(first, Aim::New, cx));
    room.of(&all[1], |room| room.until(ChatState::Over));
    let number = room.number_in(&all[1]);
    room.sign_in_in(&all[0]);
    room.until_chat("the account", |it| it.sign_ins == 2);
    room.go_by(HALF_SECOND);
    assert_eq!(room.number_in(&all[1]), number);
}

#[gpui::test]
fn a_refused_prompt_comes_back_into_the_box_of_its_chat_and_is_not_sent(cx: &mut TestAppContext) {
    let (mut chats, all) = open_out("in-prompts", &["--late-refusal"], 4, cx);
    let room = &mut chats.room;
    room.until_all(&all, ChatState::Ready);
    // One has said something before, one is written in since, and one waits for nothing.
    fs::write(&chats.account, "").unwrap();
    let room = &mut chats.room;
    room.of(&all[2], |room| room.say("say before"));
    fs::remove_file(&chats.account).unwrap();
    let room = &mut chats.room;
    for (at, prompt) in [(0, "say 0"), (1, "say 1"), (2, "say 2")] {
        room.refuse_in(&all[at], prompt);
    }
    let prompt = all[1].read_with(room.cx, |it, _| it.prompt.clone());
    prompt.update(room.cx, |it, cx| it.replace_selection("more", cx));
    let numbers: Vec<_> = all.iter().map(|it| room.number_in(it)).collect();
    room.sign_in_in(&all[0]);
    room.until_chat("the account", |it| it.sign_ins == 1);
    room.until_all(&all, ChatState::Ready);
    room.go_by(HALF_SECOND);
    let written: Vec<_> = all
        .iter()
        .map(|it| room.of(it, |room| room.written()))
        .collect();
    assert_eq!(written, ["say 0", "say 1\n\nmore", "say 2", "", ""]);
    // That with nothing to lose has another agent. The one that said something is asked about.
    let now: Vec<_> = all.iter().map(|it| room.number_in(it)).collect();
    let is_another: Vec<_> = now
        .iter()
        .zip(&numbers)
        .map(|(now, was)| now != was)
        .collect();
    assert_eq!(is_another, [false, true, false, false, false]);
    assert_eq!(
        room.of(&all[2], |room| room.chat(Chat::login)),
        Some(Login::Done)
    );
    assert_eq!(room.prompts_in(&all[1]), 0);
    // It is sent once, when the user does it.
    let count = room.prompts_in(&all[2]);
    room.show(1);
    room.click("agent-prompt");
    room.cx.simulate_keystrokes("enter");
    room.of(&all[1], |room| {
        room.until_chat("the answer", |it| {
            it.session()
                .is_some_and(|it| matches!(it.last_answer(), Some(Ok(_))))
        });
    });
    assert_eq!(room.prompts_in(&all[2]), count);
    // Who took it out of the box does not get it again with each time they sign in.
    let prompt = all[2].read_with(room.cx, |it, _| it.prompt.clone());
    prompt.update(room.cx, |it, cx| {
        it.document().clone().update(cx, |it, cx| it.reload("", cx));
    });
    room.sign_in_in(&all[0]);
    room.of(&all[0], |room| {
        room.until_chat("the account", |it| it.sign_ins == 2)
    });
    room.go_by(HALF_SECOND);
    assert_eq!(room.of(&all[2], |room| room.written()), "");
}

#[gpui::test]
fn a_list_that_was_refused_comes_in_the_other_chat_too(cx: &mut TestAppContext) {
    let kept = json!([{"sessionId": "a", "cwd": std::env::temp_dir(), "script": ""}]);
    let args = [
        &*format!("--kept={kept}"),
        "--past-signed-in",
        "--late-refusal",
    ];
    let (mut chats, all) = open_out("in-lists", &args, 2, cx);
    let room = &mut chats.room;
    for (panel, id) in all.iter().zip(["fake", "fake", "other"]) {
        let chat = panel.read_with(room.cx, |it, _| it.chat.clone());
        chat.update(room.cx, |it, cx| {
            it.start(agent(id, &[]).key, Aim::Past, cx)
        });
        room.of(panel, |room| {
            room.until_chat("the no", |it| {
                it.past().is_some_and(|it| it.failure().is_some())
            });
        });
    }
    room.sign_in_in(&all[0]);
    room.of(&all[1], |room| {
        room.until_chat("the list", |it| {
            it.past().is_some_and(|it| {
                it.folder().is_some() && it.failure().is_none() && !it.is_asking()
            })
        });
    });
    let has_failed = |it: &Chat| it.past().unwrap().failure().is_some();
    assert_eq!(room.of(&all[2], |room| room.chat(has_failed)), Some(true));
}

#[gpui::test]
fn the_login_program_of_one_chat_counts_for_all_also_when_that_was_left(cx: &mut TestAppContext) {
    let (mut chats, all) = open_out("in-program", &[], 2, cx);
    let room = &mut chats.room;
    super::super::install::with_terminals("/bin/cat".into(), room);
    room.until_all(&all, ChatState::Over);
    room.go_by(HALF_SECOND);
    room.click("agent-way-1");
    room.answer("ssh-yes");
    room.until_printed("the fake agent signs in");
    // Its chat goes, and the place with it.
    room.click("agent-leave");
    let shown = [all[1].clone()];
    assert_eq!(room.shown_of(&shown), 0);
    drop(all[0].clone());
    room.focus_terminal();
    room.cx.simulate_keystrokes("o k enter");
    room.of(&all[1], |room| room.until(ChatState::Ready));
    assert_eq!(room.of(&all[2], |room| room.state()), Some(ChatState::Over));
}

#[gpui::test]
fn one_who_signs_in_in_two_chats_at_a_time_is_in_with_the_first(cx: &mut TestAppContext) {
    let (mut chats, all) = open_out("in-twice", &["--authenticate=ask"], 3, cx);
    let room = &mut chats.room;
    room.until_all(&all, ChatState::Over);
    for it in &all {
        room.sign_in_in(it);
        room.of(it, |room| {
            room.until_chat("a question", |it| it.waiting() == 1)
        });
    }
    let numbers: Vec<_> = all.iter().map(|it| room.number_in(it)).collect();
    room.go_by(HALF_SECOND);
    room.click("agent-answer-2");
    room.until(ChatState::Ready);
    room.go_by(HALF_SECOND);
    // What the user does there is not taken from them.
    for at in [1, 2] {
        assert_eq!(
            room.of(&all[at], |room| room.chat(Chat::is_at_account)),
            Some(true)
        );
        assert_eq!(room.number_in(&all[at]), numbers[at]);
    }
    // It comes to nothing, by the user and by the agent: they are signed in all the same.
    let chat = all[1].read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.stop_auth(cx));
    room.show(2);
    room.go_by(HALF_SECOND);
    room.click("agent-answer-0");
    room.until_all(&all[1..3], ChatState::Ready);
    // That of another agent is not in with it.
    let other = all[3].read_with(room.cx, |it, _| it.chat.clone());
    other.update(room.cx, |it, cx| it.stop_auth(cx));
    room.go_by(HALF_SECOND);
    assert_eq!(room.number_in(&all[3]), numbers[3]);
    // Once: signing out and being refused again is another matter.
    fs::remove_file(&chats.account).unwrap();
    let room = &mut chats.room;
    room.refuse_in(&all[1], "say hello");
    let number = room.number_in(&all[1]);
    room.sign_in_in(&all[1]);
    room.of(&all[1], |room| {
        room.until_chat("a question", |it| it.waiting() == 1)
    });
    chat.update(room.cx, |it, cx| it.stop_auth(cx));
    room.go_by(HALF_SECOND);
    assert_eq!(room.number_in(&all[1]), number);
    assert_eq!(room.of(&all[1], |room| room.written()), "");
}

#[gpui::test]
fn one_that_signed_the_user_in_itself_is_not_started_again_for_another(cx: &mut TestAppContext) {
    let args = ["--late-refusal", "--authenticate=ask"];
    let (mut chats, all) = open_out("in-itself", &args, 3, cx);
    let room = &mut chats.room;
    room.until_all(&all, ChatState::Ready);
    for it in &all[..2] {
        room.refuse_in(it, "say hello");
    }
    for it in &all[..3] {
        room.sign_in_in(it);
        room.of(it, |room| {
            room.until_chat("a question", |it| it.waiting() == 1)
        });
    }
    let numbers: Vec<_> = all.iter().map(|it| room.number_in(it)).collect();
    // Two are signed in one after the other, and what was refused in them is only written.
    for at in [0, 1] {
        room.show(at);
        room.go_by(HALF_SECOND);
        room.click("agent-answer-2");
        room.of(&all[at], |room| {
            room.until_chat("the account", |it| it.sign_ins == 1)
        });
        room.go_by(HALF_SECOND);
    }
    // The third, that waits for nothing, does not need it any more.
    let chat = all[2].read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.stop_auth(cx));
    room.go_by(HALF_SECOND);
    let now: Vec<_> = all.iter().map(|it| room.number_in(it)).collect();
    assert_eq!(now, numbers);
    // What was heard then is not for what is refused later.
    fs::remove_file(&chats.account).unwrap();
    let room = &mut chats.room;
    for it in &all[1..3] {
        room.refuse_in(it, "say again");
        room.go_by(HALF_SECOND);
        assert!(!room.of(it, |room| room.written()).contains("again"));
    }
    let now: Vec<_> = all.iter().map(|it| room.number_in(it)).collect();
    assert_eq!(now, numbers);
}

#[gpui::test]
fn one_whose_login_program_comes_to_nothing_goes_on_if_the_user_is_in(cx: &mut TestAppContext) {
    let (mut chats, all) = open_out("in-failed", &[], 2, cx);
    let room = &mut chats.room;
    super::super::install::with_terminals("/bin/cat".into(), room);
    room.until_all(&all, ChatState::Over);
    room.go_by(HALF_SECOND);
    room.click("agent-way-1");
    room.answer("ssh-yes");
    room.until_printed("the fake agent signs in");
    let number = room.number_in(&all[0]);
    room.sign_in_in(&all[1]);
    room.of(&all[1], |room| room.until(ChatState::Ready));
    room.go_by(HALF_SECOND);
    assert_eq!(room.number_in(&all[0]), number);
    room.focus_terminal();
    room.cx.simulate_keystrokes("n o enter");
    room.until(ChatState::Ready);
    assert!(room.number_in(&all[0]) > number);
}

#[gpui::test]
fn one_that_is_stopped_goes_on_though_its_agent_says_nothing(cx: &mut TestAppContext) {
    let (mut chats, all) = open_out("in-deaf", &["--authenticate=deaf"], 2, cx);
    let room = &mut chats.room;
    super::super::install::with_terminals("/bin/cat".into(), room);
    room.until_all(&all, ChatState::Over);
    room.sign_in_in(&all[1]);
    room.go_by(HALF_SECOND);
    room.click("agent-way-1");
    room.answer("ssh-yes");
    room.until_printed("the fake agent signs in");
    room.focus_terminal();
    room.cx.simulate_keystrokes("o k enter");
    room.until(ChatState::Ready);
    room.go_by(HALF_SECOND);
    let is_at_it = room.of(&all[1], |room| room.chat(Chat::is_at_account));
    assert_eq!(is_at_it, Some(true));
    let chat = all[1].read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.stop_auth(cx));
    room.of(&all[1], |room| room.until(ChatState::Ready));
}

#[gpui::test]
fn the_others_say_what_their_agents_know_after_signing_out(cx: &mut TestAppContext) {
    let (mut chats, all) = open_out("out-all", &["--auth-status", "--late-refusal"], 2, cx);
    let room = &mut chats.room;
    room.until_all_say(&all, SignedIn::No);
    room.sign_in_in(&all[0]);
    room.until_all_say(&all[..2], SignedIn::Yes);
    room.until_all_say(&all[2..], SignedIn::No);
    room.sign_in_in(&all[2]);
    room.until_all_say(&all, SignedIn::Yes);
    let chat = all[0].read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.ask_to_sign_out(cx));
    room.answer("ssh-yes");
    room.until_all_say(&all[..2], SignedIn::No);
    // That of the other agent was not asked, though it would say the same now.
    room.go_by(HALF_SECOND);
    room.until_all_say(&all[2..], SignedIn::Yes);
    // Nothing was refused, so nothing is started again.
    assert_eq!(room.number_in(&all[1]), 1);
}

#[gpui::test]
fn the_account_is_known_while_one_of_those_that_say_it_runs(cx: &mut TestAppContext) {
    let (mut chats, all) = open_out("whose-all", &["--auth-status", "--late-refusal"], 2, cx);
    let room = &mut chats.room;
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    let key = all[0].read_with(room.cx, |it, cx| {
        it.chat.read(cx).chat().unwrap().agent.clone()
    });
    let known = |room: &mut Room| {
        room.cx.run_until_parked();
        let accounts = agents.read_with(room.cx, |it, _| it.accounts(&key));
        accounts.map(|it| it.all()[0].email.clone().unwrap())
    };
    let two = &all[..2];
    room.until_all_say(two, SignedIn::No);
    room.sign_in_in(&all[0]);
    // Each says it once more by itself then, which would count as said after what is said below.
    room.until_all_say(two, SignedIn::Yes);
    // What was said last counts, and of one that said something else it is not known any more.
    for (at, email) in [(1, "a@b.c"), (0, "d@b.c"), (0, "a@b.c"), (1, "a@b.c")] {
        room.of(&two[at], |room| {
            room.until(ChatState::Ready);
            room.say(&format!(
                r#"account [{{"label": "Pro", "email": "{email}"}}]"#
            ));
        });
        assert_eq!(known(room).as_deref(), Some(email));
    }
    let leave = |it: &Entity<AgentsPanel>, room: &mut Room| {
        let chat = it.read_with(room.cx, |it, _| it.chat.clone());
        chat.update(room.cx, |it, cx| it.leave(cx));
    };
    leave(&two[1], room);
    assert_eq!(known(room).as_deref(), Some("a@b.c"));
    leave(&two[0], room);
    assert_eq!(known(room), None);
}

#[gpui::test]
fn a_chat_whose_folder_is_not_trusted_any_more_is_not_started_again(cx: &mut TestAppContext) {
    let (mut chats, all) = open_out("in-distrust", &[], 2, cx);
    let room = &mut chats.room;
    room.until_all(&all, ChatState::Over);
    let chat = all[1].read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| {
        it.keep_if_trusted(1, &crate::AgentTrust::No, cx);
    });
    room.sign_in_in(&all[0]);
    room.until(ChatState::Ready);
    room.go_by(HALF_SECOND);
    assert_eq!(room.of(&all[1], |room| room.state()), Some(ChatState::Over));
    assert_eq!(room.number_in(&all[1]), 1);
}

#[gpui::test]
fn nobody_is_asked_about_a_folder_as_the_user_signed_in_elsewhere(cx: &mut TestAppContext) {
    let (mut chats, all) = open_out("in-ended", &[], 2, cx);
    let room = &mut chats.room;
    room.until_all(&all, ChatState::Over);
    let chat = all[1].read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, _| it.end());
    let process = room.of(&all[1], |room| room.process());
    room.until_gone(process);
    room.go_by(HALF_SECOND);
    // Nobody tells the chats of it.
    let trusted = TrustedFolders::new(Some(&room.sessions.0));
    trusted.forget(&room.work()).unwrap();
    room.sign_in_in(&all[0]);
    room.until_chat("the account", |it| it.sign_ins == 1);
    room.go_by(HALF_SECOND);
    assert!(room.asked_over().is_none());
    assert_eq!(room.number_in(&all[1]), 1);
}

/// One that has just ended is like this too, until its chat has heard of it.
#[gpui::test]
fn one_that_runs_where_it_may_not_any_more_ends_as_the_user_signed_in_elsewhere(
    cx: &mut TestAppContext,
) {
    let (mut chats, all) = open_out("in-untold", &[], 2, cx);
    let room = &mut chats.room;
    room.until_all(&all, ChatState::Over);
    let process = room.of(&all[1], |room| room.process());
    // By another xmide, which tells this one nothing.
    let trusted = TrustedFolders::new(Some(&room.sessions.0));
    trusted.forget(&room.work()).unwrap();
    room.sign_in_in(&all[0]);
    room.until_chat("the account", |it| it.sign_ins == 1);
    room.go_by(HALF_SECOND);
    assert!(room.asked_over().is_none());
    assert_eq!(room.number_in(&all[1]), 1);
    let problem = room.of(&all[1], |room| {
        room.chat(|it| it.problem().unwrap().text.clone()).unwrap()
    });
    assert!(problem.contains("may not work in"), "{problem}");
    room.until_gone(process);
}

#[gpui::test]
fn one_that_is_refused_just_after_goes_on_too_and_once(cx: &mut TestAppContext) {
    let gate = TestFolder::new("agents-gate-in-late", &["go"]);
    let gate = gate.0.join("go");
    let wait = format!("--wait={}", gate.display());
    let (mut chats, all) = open_out("in-late", &[&wait], 2, cx);
    let room = &mut chats.room;
    room.until_all(&all, ChatState::Over);
    fs::remove_file(&gate).unwrap();
    room.start_in(&all[1], "fake");
    let number = room.number_in(&all[1]);
    room.sign_in_in(&all[0]);
    room.until(ChatState::Ready);
    assert_eq!(room.number_in(&all[1]), number);
    // It knows nothing of it, and refuses, as does the one after it.
    fs::remove_file(&chats.account).unwrap();
    fs::write(&gate, "").unwrap();
    let room = &mut chats.room;
    let chat = all[1].read_with(room.cx, |it, _| it.chat.clone());
    wait_until(&room.workspace, "the next", room.cx, &|cx| {
        chat.read_with(cx, |it, _| it.chat().unwrap().number > number)
    });
    room.of(&all[1], |room| room.until(ChatState::Over));
    room.go_by(HALF_SECOND);
    assert_eq!(room.number_in(&all[1]), number + 1);
}

#[gpui::test]
fn one_at_work_and_one_of_before_stay_as_they_are(cx: &mut TestAppContext) {
    let work = format!("xmide-agents-in-stay-{}/work", std::process::id());
    let work = std::env::temp_dir().canonicalize().unwrap().join(work);
    let kept = json!([{"sessionId": "a", "cwd": work, "title": "One", "script": ""}]);
    let kept = format!("--kept={kept}");
    // Of what was said before it says nothing.
    let args = [&*kept, "--resume", "--late-refusal"];
    let (mut chats, all) = open_out("in-stay", &args, 3, cx);
    let room = &mut chats.room;
    let past = all[1].read_with(room.cx, |it, _| it.chat.clone());
    past.update(room.cx, |it, cx| {
        it.start(agent("fake", &[]).key, Aim::Past, cx)
    });
    room.of(&all[1], |room| {
        room.until_chat("the list", |it| it.past_rows().len() == 1)
    });
    past.update(room.cx, |it, cx| it.open_past(0, cx));
    room.until_all(&all, ChatState::Ready);
    fs::write(&chats.account, "").unwrap();
    let room = &mut chats.room;
    room.asks_in(&all[2]);
    fs::remove_file(&chats.account).unwrap();
    let room = &mut chats.room;
    room.refuse_in(&all[1], "say hello");
    let numbers: Vec<_> = all.iter().map(|it| room.number_in(it)).collect();
    room.sign_in_in(&all[0]);
    room.until_chat("the account", |it| it.sign_ins == 1);
    room.go_by(HALF_SECOND);
    // It is not left for the list: the user is told what has to be done.
    let login = |it: &Chat| (it.is_listing(), it.login());
    assert_eq!(
        room.of(&all[1], |room| room.chat(login)),
        Some((false, Login::Done))
    );
    assert_eq!(room.of(&all[1], |room| room.written()), "say hello");
    // This one asks still, and goes on.
    room.show(2);
    room.go_by(HALF_SECOND);
    room.click(FIRST_ANSWER);
    room.of(&all[2], |room| {
        room.until(ChatState::Ready);
        assert!(room.copy_all().ends_with("done"));
    });
    let now: Vec<_> = all.iter().map(|it| room.number_in(it)).collect();
    assert_eq!(now, numbers);
}
