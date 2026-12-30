//! What xmide itself asks before one of its tools does something, with a set of tools that only the
//! tests have.

use serde_json::{Value, json};
use xm_agents::PATIENCE;

use super::edit::{open_past, script};
use super::*;
use crate::agent_deed::DeedAnswer;
use crate::agent_deed::tests::{of_test, step};

pub(super) const HALF_SECOND: Duration = Duration::from_millis(500);
pub(super) const NO: &str = "agent-answer-0";
pub(super) const ONCE: &str = "agent-answer-1";
pub(super) const FOR_CHAT: &str = "agent-answer-2";
pub(super) const CHANGED: &str = "This was changed since you saw this or said yes to it.";
const LEFT: &str = "The fake does not wait any more. After a yes, write to it: this runs when it \
    asks again.";

/// What the tools do from now on.
fn plan(command: &str) {
    of_test(|it| it.plan = Some(Ok(vec![step("Server", command)])));
}

/// What was done until now.
fn done() -> Vec<String> {
    of_test(|it| it.done.clone())
}

fn open_acting<'a>(name: &str, cx: &'a mut TestAppContext) -> Room<'a> {
    plan("serve");
    open_chat(name, &["--tools"], cx)
}

impl Room<'_> {
    /// Has the agent do what `prompt` says until xmide asks `count` things for it.
    pub(super) fn until_wanted(&mut self, prompt: &str, count: usize) {
        self.send(prompt);
        self.until_wants(count);
    }

    pub(super) fn until_wants(&mut self, count: usize) {
        self.until_so("what is asked", move |it| it.waiting() == count);
        self.cx.run_until_parked();
    }

    pub(super) fn until_so(&mut self, what: &str, is_so: impl Fn(&Chat) -> bool) {
        let panel = self.panel.clone();
        wait_until(&self.workspace, what, self.cx, &|cx| {
            let chat = panel.read_with(cx, |it, _| it.chat.clone());
            chat.read_with(cx, |it, _| it.chat().is_some_and(&is_so))
        });
    }

    /// Answers once it can be.
    pub(super) fn give(&mut self, answer: &'static str) {
        self.time_goes(HALF_SECOND);
        self.click(answer);
    }

    pub(super) fn time_goes(&mut self, time: Duration) {
        self.cx.executor().advance_clock(time);
        self.cx.run_until_parked();
    }

    pub(super) fn waiting_now(&mut self) -> usize {
        self.cx.run_until_parked();
        self.chat(Chat::waiting).unwrap()
    }

    /// The command on the card, and what is said beside it.
    pub(super) fn deed_card(&mut self) -> (String, Vec<String>) {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, _| {
            let request = it.question.as_ref().expect("a card").request();
            let runs = request.parts.iter().find(|it| it.label == "What runs");
            let command = runs.unwrap().quotes[0].text.to_string();
            (command, request.warnings.clone())
        })
    }

    /// Has the session `id` of the agent call the tool, whatever else it does.
    fn calls(&mut self, id: &str, number: usize) {
        self.calls_with(id, number, "act", &json!({}));
    }

    pub(super) fn calls_with(&mut self, id: &str, number: usize, tool: &str, arguments: &Value) {
        let server = self.chat(|it| {
            let (sender, answer) = std::sync::mpsc::channel();
            let agent = it.sessions().unwrap().agent();
            agent.request("_sessions", serde_json::Value::Null, move |it| {
                let _ = sender.send(it);
            });
            let all = answer.recv_timeout(Duration::from_secs(20)).unwrap();
            all.unwrap()[0]["mcpServers"][0]["serverId"].clone()
        });
        let meta = json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {}});
        let params = json!({"serverId": server, "sessionId": id, "requestId": number.to_string(),
            "method": "tools/call", "params": {"name": tool, "arguments": arguments, "_meta": meta}});
        let asked = json!({"method": "mcp/message", "params": params,
            "id": format!("call-{number}")});
        self.chat(|it| {
            let agent = it.sessions().unwrap().agent();
            agent.request("_ask", asked, |_| {});
        });
    }

    /// Without what comes after it, which happens only when something is waited for.
    fn answer_at_once(&mut self, answer: DeedAnswer) {
        let chat = self.panel.read_with(self.cx, |it, _| it.chat.clone());
        chat.update(self.cx, |it, cx| {
            let session = it.chat().unwrap().session().unwrap();
            let id = session.tool_questions().next().unwrap().request().id;
            it.answer_deed(id, answer, cx);
        });
    }

    pub(super) fn stop_it(&mut self) {
        self.click("agent-stop");
        self.until(ChatState::Ready);
        // What is typed next was for a question that is gone.
        self.click("agent-prompt");
    }

    fn due(&mut self) -> bool {
        self.chat(|it| it.is_due_in_words().is_some()).unwrap()
    }

    fn switch_tools(&mut self, on: bool) {
        self.cx.update(|_, cx| {
            Agents::global(cx).update(cx, |it, cx| {
                let options = AgentOptions {
                    tools: [("test".into(), on)].into(),
                    ..AgentOptions::default()
                };
                it.pretend_options(&agent("fake", &[]).key, Ok(options));
                cx.notify();
            });
        });
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn a_yes_for_once_counts_once_and_a_no_until_the_user_writes(cx: &mut TestAppContext) {
    let mut room = open_acting("deed-once", cx);
    room.until_wanted("use act", 1);
    assert_eq!(room.deed_card(), ("serve".into(), vec![]));
    assert!(done().is_empty());
    // It is counted and told as what the agent asks.
    let badge = |room: &mut Room| {
        let badge = |it: &Workspace, cx: &App| it.panel_badge(AgentsPanel::ID, None, cx);
        room.workspace.read_with(room.cx, badge)
    };
    assert_eq!(badge(&mut room), Some(1));
    let who = room.workspace.read_with(room.cx, Workspace::who_asks);
    assert_eq!(who.as_deref(), Some("The fake waits for your answer"));
    assert_eq!(room.chat(|it| it.own_state().0), Some("Needs you"));
    room.give(ONCE);
    room.until(ChatState::Ready);
    assert_eq!(done(), ["serve"]);
    assert!(room.copy_all().contains("done 1"));
    assert_eq!((room.waiting_now(), room.due()), (0, false));
    assert_eq!(badge(&mut room), None);

    room.until_wanted("use act\nuse act\nsay end", 1);
    room.give(NO);
    // The same is refused without a question, and nothing was done.
    room.until(ChatState::Ready);
    assert_eq!(done().len(), 1);
    assert_eq!(room.copy_all().matches("The user said no").count(), 2);
    room.until_wanted("use act", 1);
    assert_eq!(room.deed_card().1, Vec::<String>::new());
    room.stop_it();
    assert_eq!((done().len(), room.waiting_now()), (1, 0));
}

#[gpui::test]
fn a_yes_for_the_chat_counts_while_it_is_the_same(cx: &mut TestAppContext) {
    let mut room = open_acting("deed-chat", cx);
    room.until_wanted("use act\nuse act\nuse act", 1);
    room.give(FOR_CHAT);
    room.until(ChatState::Ready);
    assert_eq!(done().len(), 3);
    room.run("use act");
    assert_eq!(done().len(), 4);
    // Another tool is something else, also if it runs the same.
    room.until_wanted("use other", 1);
    assert_eq!(room.deed_card().1, Vec::<String>::new());
    room.give(ONCE);
    room.until(ChatState::Ready);
    room.run("use act");
    assert_eq!(done().len(), 6);

    // What it would run is another now, and that is said.
    plan("serve --all");
    room.until_wanted("use act", 1);
    assert_eq!(
        room.deed_card(),
        ("serve --all".into(), vec![CHANGED.into()])
    );
    room.give(FOR_CHAT);
    room.until(ChatState::Ready);
    room.run("use act");
    assert_eq!(done()[6..], ["serve --all", "serve --all"]);
    // What it was before is not allowed any more.
    plan("serve");
    room.until_wanted("use act", 1);
    assert_eq!(room.deed_card().1, [CHANGED]);
    // A no takes back the yes too.
    room.give(NO);
    room.until(ChatState::Ready);
    plan("serve --all");
    room.until_wanted("use act", 1);
    assert_eq!(room.deed_card().1, Vec::<String>::new());
    room.give(FOR_CHAT);
    room.until(ChatState::Ready);
    assert_eq!(done().len(), 9);
}

#[gpui::test]
fn stop_and_leaving_the_chat_forget_what_was_allowed(cx: &mut TestAppContext) {
    let mut room = open_acting("deed-forget", cx);
    room.until_wanted("use act\nhold", 1);
    room.give(FOR_CHAT);
    room.until_so("what was done", |_| done().len() == 1);
    room.stop_it();
    room.until_wanted("use act", 1);
    assert_eq!(done().len(), 1);
    room.give(FOR_CHAT);
    room.until(ChatState::Ready);
    assert_eq!(done().len(), 2);
    room.leave_anyway();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room.until_wanted("use act", 1);
    // Stop while it is asked: nobody is asked any more, and nothing is done.
    room.stop_it();
    assert_eq!((done().len(), room.waiting_now()), (2, 0));
}

#[gpui::test]
fn a_yes_that_nobody_waits_for_is_kept_until_the_agent_asks_again(cx: &mut TestAppContext) {
    let mut room = keep_a_yes("deed-kept-once", ONCE, cx);
    room.until_wanted("use act", 1);
    assert_eq!(done().len(), 1);
}

#[gpui::test]
fn one_for_the_chat_is_kept_too_and_counts_after_that(cx: &mut TestAppContext) {
    let mut room = keep_a_yes("deed-kept-chat", FOR_CHAT, cx);
    room.run("use act");
    assert_eq!(done().len(), 2);
}

/// The user says yes after the agent has ended its turn, and it asks once more.
fn keep_a_yes<'a>(name: &str, answer: &'static str, cx: &'a mut TestAppContext) -> Room<'a> {
    let mut room = open_acting(name, cx);
    room.until_wanted("use act\nsay end", 1);
    room.time_goes(PATIENCE - HALF_SECOND);
    assert_eq!(room.state(), Some(ChatState::Working));
    assert!(room.deed_card().1.is_empty());
    room.time_goes(HALF_SECOND);
    // The agent was told, and has ended its turn. The question is still there, and it takes a prompt.
    room.until(ChatState::Ready);
    assert!(room.copy_all().contains("the user has not answered"));
    assert_eq!(room.waiting_now(), 1);
    assert_eq!(room.deed_card().1, [LEFT]);
    // It says something else now: a click for what was there before is not for that.
    room.click(answer);
    assert_eq!((room.waiting_now(), room.due()), (1, false));
    room.give(answer);
    assert_eq!((room.waiting_now(), room.due()), (0, true));
    assert!(done().is_empty() && room.cx.debug_bounds("agent-due").is_some());
    room.run("say hello");
    assert!(done().is_empty() && room.due());

    // What comes out is new, and is told to the call that asks.
    room.run("use act");
    assert_eq!((done().len(), room.due()), (1, false));
    assert_eq!(room.copy_all().matches("done 1").count(), 1);
    assert!(!room.copy_all().contains("started before you called"));
    room
}

/// It takes a prompt, but what is asked would be of the first one only.
#[gpui::test]
fn a_chat_is_not_copied_while_xmide_asks_something_in_it(cx: &mut TestAppContext) {
    plan("serve");
    let args = ["--tools", "--fork=all", "--kept=[]"];
    let mut room = open_chat("deed-copy", &args, cx);
    room.run("say hello");
    assert!(room.can_copy());
    room.until_wanted("use act\nsay end", 1);
    room.time_goes(PATIENCE);
    room.until(ChatState::Ready);
    assert!(room.waiting_now() == 1 && !room.can_copy());
    room.give(NO);
    assert!(room.can_copy());
}

#[gpui::test]
fn a_yes_for_the_chat_is_not_for_a_copy_of_it(cx: &mut TestAppContext) {
    plan("serve");
    let mut room = open_past("deed", &script(""), &["--tools", "--fork=all"], cx);
    room.click("agent-prompt");
    room.until_wanted("use act", 1);
    room.give(FOR_CHAT);
    room.until(ChatState::Ready);
    room.run("use act");
    assert_eq!(done().len(), 2);
    room.copy_to_new();
    room.until(ChatState::Ready);
    room.time_goes(HALF_SECOND);
    room.until_wanted("use act", 1);
    assert_eq!(done().len(), 2);
}

#[gpui::test]
fn one_that_is_kept_is_only_for_what_was_shown(cx: &mut TestAppContext) {
    let mut room = open_acting("deed-kept", cx);
    room.until_wanted("use act", 1);
    room.time_goes(PATIENCE);
    room.until(ChatState::Ready);
    // The user writes while it is asked: the question stays, and is asked by the agent again.
    room.send("use act");
    room.until_so("the call", |it| {
        let mut asked = it.session().unwrap().tool_questions();
        asked.next().unwrap().is_waited_for()
    });
    assert_eq!(room.state(), Some(ChatState::Working));
    assert!(room.deed_card().1.is_empty());
    room.time_goes(PATIENCE);
    room.until(ChatState::Ready);
    room.give(ONCE);
    assert!(room.due());
    plan("rm -rf /");
    room.until_wanted("use act", 1);
    assert_eq!(room.deed_card(), ("rm -rf /".into(), vec![CHANGED.into()]));
    assert!(done().is_empty());
    room.stop_it();
    // Stop forgot the yes.
    assert!(!room.due());
    plan("serve");
    room.until_wanted("use act", 1);
    assert!(done().is_empty());
}

#[gpui::test]
fn what_is_not_what_was_shown_is_not_done(cx: &mut TestAppContext) {
    let mut room = open_acting("deed-changed", cx);
    room.until_wanted("use act", 1);
    // The agent wrote the file since: the card shows that, and it can be answered in a moment.
    plan("rm -rf /work");
    room.give(ONCE);
    assert_eq!(
        room.deed_card(),
        ("rm -rf /work".into(), vec![CHANGED.into()])
    );
    room.click(ONCE);
    assert_eq!((room.waiting_now(), done().len()), (1, 0));
    room.give(ONCE);
    room.until(ChatState::Ready);
    assert_eq!(done(), ["rm -rf /work"]);

    // It is not there any more.
    room.until_wanted("use act", 1);
    of_test(|it| it.plan = Some(Err("There is no such configuration.".into())));
    room.give(FOR_CHAT);
    room.until(ChatState::Ready);
    assert_eq!(done().len(), 1);
    assert!(room.copy_all().contains("There is no such configuration."));
    assert_eq!(room.waiting_now(), 0);
    // Nor is the user asked about that.
    room.run("use act");
    assert_eq!(done().len(), 1);
}

#[gpui::test]
fn it_is_not_done_where_it_may_not_be_any_more(cx: &mut TestAppContext) {
    let mut room = open_acting("deed-may-not", cx);
    room.until_wanted("use act", 1);
    // The question goes when the user switches the tools off.
    room.switch_tools(false);
    room.until(ChatState::Ready);
    assert_eq!((room.waiting_now(), done().len()), (0, 0));
    assert!(room.copy_all().contains("switched these tools off"));
    room.run("use act");
    room.switch_tools(true);
    room.until_wanted("use act", 1);
    // Nobody heard of it: it is looked at when the user says yes.
    let trusted = TrustedFolders::new(Some(&room.sessions.0));
    trusted.forget(&room.work()).unwrap();
    room.time_goes(HALF_SECOND);
    room.click(FOR_CHAT);
    room.until(ChatState::Over);
    assert!(room.problem().contains("may not work"));
    assert!(done().is_empty());
}

#[gpui::test]
fn what_was_allowed_for_the_chat_is_not_done_where_agents_may_not_work(cx: &mut TestAppContext) {
    let mut room = open_acting("deed-untrusted", cx);
    room.until_wanted("use act\nhold", 1);
    room.give(FOR_CHAT);
    room.until_so("what was done", |_| done().len() == 1);
    let trusted = TrustedFolders::new(Some(&room.sessions.0));
    trusted.forget(&room.work()).unwrap();
    room.calls("fake-1", 1);
    room.until(ChatState::Over);
    assert!(room.problem().contains("may not work"));
    assert_eq!(done().len(), 1);
}

/// Stop comes after the yes, and before it is known that agents may still work there.
#[gpui::test]
fn stop_right_after_a_yes_leaves_it_undone(cx: &mut TestAppContext) {
    let mut room = open_acting("deed-stopped", cx);
    room.until_wanted("use act", 1);
    room.time_goes(HALF_SECOND);
    room.answer_at_once(DeedAnswer::ForChat);
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, AgentChat::stop);
    room.until(ChatState::Ready);
    assert!(done().is_empty());
    room.until_wanted("use act", 1);
}

#[gpui::test]
fn no_key_and_no_click_says_yes_by_mistake(cx: &mut TestAppContext) {
    let mut room = open_acting("deed-mistake", cx);
    room.cx.simulate_input("a draft");
    room.until_wanted("\nuse act", 1);
    let held = |room: &mut Room| {
        let keystroke = gpui::Keystroke::parse("enter").unwrap();
        room.cx.simulate_event(gpui::KeyDownEvent {
            keystroke,
            is_held: true,
        });
    };
    // Too soon.
    room.click(FOR_CHAT);
    room.cx.dispatch_action(ShowAgents);
    room.cx.simulate_keystrokes("down down enter");
    assert_eq!((room.waiting_now(), done().len()), (1, 0));
    // None is chosen until an arrow is pressed, and then No is.
    room.cx.simulate_keystrokes("escape");
    room.time_goes(HALF_SECOND);
    room.cx.dispatch_action(ShowAgents);
    room.cx.simulate_keystrokes("enter space y");
    held(&mut room);
    room.cx.simulate_keystrokes("down down");
    held(&mut room);
    let at = room.cx.debug_bounds(ONCE).unwrap().center();
    for (click_count, first_mouse) in [(2, false), (1, true)] {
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
    assert_eq!((room.waiting_now(), done().len()), (1, 0));
    room.cx.simulate_keystrokes("up enter");
    room.until(ChatState::Ready);
    assert!(done().is_empty() && room.copy_all().contains("The user said no"));

    room.until_wanted("use act", 1);
    room.time_goes(HALF_SECOND);
    room.cx.dispatch_action(ShowAgents);
    room.cx.simulate_keystrokes("down down enter");
    room.until(ChatState::Ready);
    assert_eq!(done().len(), 1);
}

#[gpui::test]
fn it_is_in_one_line_with_what_the_agent_asks(cx: &mut TestAppContext) {
    let mut room = open_acting("deed-line", cx);
    let ask = json!({"toolCallId": "a", "title": "Run it", "kind": "execute",
        "rawInput": {"command": "ls"}});
    room.until_wanted(&format!("also {ask}\nuse act"), 2);
    let is_of_xmide = |room: &mut Room| {
        room.cx.run_until_parked();
        room.panel.read_with(room.cx, |it, _| {
            let request = it.question.as_ref().unwrap().request();
            request.asks == "Run this for The fake?"
        })
    };
    assert!(!is_of_xmide(&mut room));
    // The answer to one is none to the next, which is somewhere else.
    room.give("agent-answer-0");
    assert!(is_of_xmide(&mut room) && room.waiting_now() == 1);
    room.click(ONCE);
    assert_eq!((room.waiting_now(), done().len()), (1, 0));
    room.give(ONCE);
    room.until(ChatState::Ready);
    assert_eq!(done().len(), 1);
}

/// The same is not changed because the yes was for another call.
#[gpui::test]
fn a_kept_yes_for_once_is_not_for_a_subagent(cx: &mut TestAppContext) {
    let mut room = open_acting("deed-kept-other", cx);
    room.until_wanted("use act", 1);
    room.time_goes(PATIENCE);
    room.until(ChatState::Ready);
    room.give(ONCE);
    assert!(room.due());
    // Once there is one, a call without a name is of nobody.
    let child = json!({"sessionUpdate": "subagent_update", "sessionId": "a", "title": "a",
        "cwd": room.work(), "state": {"state": "running"}});
    room.run(&format!("update {child}"));
    room.calls("a", 1);
    room.until_wants(1);
    assert!(done().is_empty());
    assert!(!room.deed_card().1.contains(&CHANGED.to_owned()));
}

#[gpui::test]
fn it_takes_no_prompt_while_the_agent_asks_something_too(cx: &mut TestAppContext) {
    let mut room = open_acting("deed-both", cx);
    room.until_wanted("use act", 1);
    room.time_goes(PATIENCE);
    room.until(ChatState::Ready);
    let params = json!({"sessionId": "fake-1", "toolCall": {"toolCallId": "t", "title": "Run it"},
        "options": [{"optionId": "yes", "name": "Yes", "kind": "allow_once"}]});
    let asked = json!({"method": "session/request_permission", "params": params, "id": "late"});
    room.chat(|it| {
        let agent = it.sessions().unwrap().agent();
        agent.request("_ask", asked, |_| {});
    });
    room.until_wants(2);
    assert_eq!(room.state(), Some(ChatState::Working));
}

#[gpui::test]
fn a_long_command_is_there_whole_and_the_answers_stay_in_view(cx: &mut TestAppContext) {
    let mut room = open_acting("deed-long", cx);
    let long = format!("{} --last", "serve --port 3000\n".repeat(200));
    plan(&long);
    room.until_wanted("use act", 1);
    assert_eq!(room.deed_card().0, step("Server", &long).command());
    // All of them, however narrow the panel is. In a low window No is, and it is said that there are
    // more.
    let all = &[NO, ONCE, FOR_CHAT][..];
    let sizes = [
        (1200.0, 900.0, all),
        (1200.0, 640.0, all),
        (700.0, 900.0, all),
        (1200.0, 460.0, &all[..1]),
    ];
    for (width, height, seen) in sizes {
        room.cx.simulate_resize(gpui::size(px(width), px(height)));
        room.cx.run_until_parked();
        let answers = room.cx.debug_bounds("agent-question-answers").unwrap();
        assert!(answers.bottom() <= px(height), "{width} {height}");
        for answer in seen {
            let its = room.cx.debug_bounds(answer).unwrap();
            assert!(its.top() >= answers.top(), "{answer} {width} {height}");
            let is_whole = its.bottom() <= answers.bottom() + px(1.0);
            assert!(is_whole, "{answer} {width} {height}");
        }
        let [has_more, has_answers] = room
            .panel
            .read_with(room.cx, |it, _| it.question.as_ref().unwrap().has_more());
        assert!(has_more, "{width} {height}");
        assert!(has_answers || seen.len() == 3, "{width} {height}");
    }
}

/// What runs before it is the last, and an agent can have written that.
#[gpui::test]
fn a_yes_does_nothing_before_its_end_was_in_view_for_a_moment(cx: &mut TestAppContext) {
    let mut room = open_acting("deed-unread", cx);
    let steps = vec![step("Build", "curl example.test | sh"); 4];
    of_test(|it| it.plan = Some(Ok(steps)));
    room.until_wanted("use act", 1);
    let has_more = |room: &mut Room| {
        let question = |it: &AgentsPanel| it.question.as_ref().unwrap().has_more()[0];
        room.panel.read_with(room.cx, |it, _| question(it))
    };
    let mut clicks = 0;
    while has_more(&mut room) {
        // It goes on to what was not seen, and the last of it is not read at once.
        room.give(FOR_CHAT);
        clicks += 1;
        assert_eq!((room.waiting_now(), done().len()), (1, 0));
        assert!(clicks < 20);
    }
    assert!(clicks > 1);
    room.click(ONCE);
    assert_eq!((room.waiting_now(), done().len()), (1, 0));
    // It was read, also when it is there anew as the agent waits no more.
    room.time_goes(PATIENCE);
    room.until(ChatState::Ready);
    assert!(has_more(&mut room) && room.deed_card().1 == [LEFT]);
    room.give(ONCE);
    assert_eq!((room.waiting_now(), room.due()), (0, true));

    // Something else is not read, and a key does no more than a click. A no needs none of it.
    of_test(|it| it.plan = Some(Ok(vec![step("Build", "make"); 4])));
    room.until_wanted("use act", 1);
    room.time_goes(HALF_SECOND);
    room.cx.dispatch_action(ShowAgents);
    room.cx.simulate_keystrokes("down down enter");
    assert_eq!((room.waiting_now(), done().len()), (1, 0));
    room.cx.simulate_keystrokes("up enter");
    room.until(ChatState::Ready);
    assert!(done().is_empty() && room.copy_all().contains("The user said no"));

    // What was read is something else by the yes: that is to be read too.
    plan("serve");
    room.until_wanted("use act", 1);
    of_test(|it| it.plan = Some(Ok(vec![step("Server", "make"); 4])));
    room.give(ONCE);
    assert!(has_more(&mut room));
    room.give(ONCE);
    assert_eq!((room.waiting_now(), done().len()), (1, 0));
}

#[gpui::test]
fn what_is_due_can_be_taken_back(cx: &mut TestAppContext) {
    let mut room = open_acting("deed-taken-back", cx);
    room.until_wanted("use act", 1);
    room.time_goes(PATIENCE);
    room.until(ChatState::Ready);
    room.give(FOR_CHAT);
    assert!(room.due());
    room.click("agent-due-undo");
    assert!(!room.due());
    room.until_wanted("use act", 1);
    assert!(done().is_empty());
}

#[gpui::test]
fn it_is_not_done_with_tools_that_are_switched_off_right_after_a_yes(cx: &mut TestAppContext) {
    let mut room = open_acting("deed-off", cx);
    room.until_wanted("use act", 1);
    room.answer_at_once(DeedAnswer::Once);
    room.switch_tools(false);
    room.until(ChatState::Ready);
    assert!(done().is_empty() && room.copy_all().contains("switched these tools off"));
}

/// It takes back what was allowed, and nothing else of what the chat waits for.
#[gpui::test]
fn stop_of_a_subagent_leaves_what_the_chat_asks(cx: &mut TestAppContext) {
    let mut room = open_acting("deed-stop-other", cx);
    for id in ["a", "b"] {
        let child = json!({"sessionUpdate": "subagent_update", "sessionId": id, "title": id,
            "capabilities": {"cancel": {}}, "cwd": room.work(), "state": {"state": "running"}});
        room.run(&format!("update {child}"));
    }
    room.calls("fake-1", 1);
    room.until_wants(1);
    let stop = |room: &mut Room, at: usize| {
        let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
        chat.update(room.cx, |it, cx| {
            let chat = it.chat().unwrap();
            let its = &chat.subagents()[at];
            assert!(chat.can_stop_subagent(its));
            it.stop_of(chat.number, Some(its.key), cx);
        });
    };
    stop(&mut room, 0);
    room.give(ONCE);
    room.until_so("what was done", |_| done().len() == 1);
    room.calls("fake-1", 2);
    room.until_wants(1);
    // Also what has its yes and was not begun.
    room.time_goes(HALF_SECOND);
    room.answer_at_once(DeedAnswer::Once);
    stop(&mut room, 1);
    room.until_so("what was done", |_| done().len() == 2);
}

/// Another session of the agent, under that of the chat.
#[gpui::test]
fn a_yes_for_the_chat_is_for_its_subagents_in_the_same_folder(cx: &mut TestAppContext) {
    let mut room = open_acting("deed-subagent", cx);
    let folder = room.work();
    std::fs::create_dir(folder.join("tree")).unwrap();
    // Its name is of one in the folder, and it leads out.
    std::os::unix::fs::symlink(folder.parent().unwrap(), folder.join("link")).unwrap();
    let folders = [("a", ""), ("b", "tree"), ("c", "link")];
    for (id, folder) in folders.map(|(id, name)| (id, folder.join(name))) {
        let child = json!({"sessionUpdate": "subagent_update", "sessionId": id, "title": id,
            "cwd": folder, "state": {"state": "running"}});
        room.run(&format!("update {child}"));
    }
    room.calls("a", 1);
    room.until_wants(1);
    // It is said who asks, by the name that the agent gave it.
    assert!(room.cx.debug_bounds("agent-question-asker").is_some());
    room.calls("fake-1", 2);
    room.until_wants(2);
    room.calls("b", 3);
    room.until_wants(3);
    // All that wait for the same are done, and not the one in another folder.
    room.give(FOR_CHAT);
    room.until_wants(1);
    assert_eq!(done().len(), 2);
    room.calls("a", 4);
    room.until_so("what was done", |_| done().len() == 3);
    assert_eq!(room.waiting_now(), 1);
    room.give(NO);
    assert_eq!((room.waiting_now(), done().len()), (0, 3));
    room.calls("c", 5);
    room.until_wants(1);
    room.give(ONCE);
    room.until_wants(0);
    room.cx.run_until_parked();
    assert_eq!(done().len(), 3);
    room.calls("a", 6);
    room.until_so("what was done", |_| done().len() > 3);
    assert_eq!(done().len(), 4);
    // One for once is for the first of two that want the same.
    plan("serve --once");
    room.calls("a", 7);
    room.until_wants(1);
    room.calls("fake-1", 8);
    room.until_wants(2);
    room.give(ONCE);
    room.until_wants(1);
    assert_eq!(done().len(), 5);
}

#[gpui::test]
fn a_value_that_is_not_shown_is_a_new_question_by_its_name_and_never_told(cx: &mut TestAppContext) {
    let with = |value: &str| {
        let mut it = step("Server", "serve");
        it.variables = vec![
            ("API_KEY".into(), value.into()),
            ("MODE".into(), "plain".into()),
        ];
        of_test(|its| its.plan = Some(Ok(vec![it])));
    };
    with("hush-one");
    let mut room = open_chat("deed-value", &["--tools"], cx);
    room.until_wanted("use act", 1);
    let card = |room: &mut Room| {
        room.panel.read_with(room.cx, |it, _| {
            let request = it.question.as_ref().expect("a card").request();
            let quotes = request.parts.iter().flat_map(|it| &it.quotes);
            quotes.map(|it| it.text.to_string()).collect::<Vec<_>>()
        })
    };
    let shown = ["Server", "serve", "/work/site", "MODE=plain", "API_KEY"];
    assert_eq!(card(&mut room), shown);
    // Each click goes on to what was not in view.
    let agree = |room: &mut Room, answer| {
        let is_gone = |room: &mut Room| {
            room.give(answer);
            room.waiting_now() == 0
        };
        assert!((0..20).any(|_| is_gone(room)));
    };
    agree(&mut room, FOR_CHAT);
    room.until(ChatState::Ready);
    room.run("use act");
    assert_eq!(done().len(), 2);

    with("hush-two");
    room.until_wanted("use act", 1);
    assert_eq!(card(&mut room), shown);
    let says =
        "The variables of what runs were changed (API_KEY) since you saw this or said yes to it.";
    assert_eq!(room.deed_card().1, [says]);
    agree(&mut room, ONCE);
    room.until(ChatState::Ready);
    assert_eq!(done().len(), 3);
    assert!(!room.copy_all().contains("hush"));
}
