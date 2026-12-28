//! What is said of the role that a chat works as.

use super::*;
use crate::AgentSurroundings;
use crate::agent_chosen_role::tests::{EVIL, rules};

const IN_PROJECT: &str = "work/.one/agents/evil.md";
const SAID: &str = "evil is a role of this project, with 4 settings:";
const NOT_FOUND: &str = "default has no file here.";

/// The option by which the agent takes a role.
fn taken(current: &str) -> Value {
    let names = ["default", "evil", "mine"].map(|it| (it, it));
    list("agent", "Agent", current, &names)
}

fn write(room: &Room, path: &str, text: &str) {
    let path = room.folder.0.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A room whose agent has roles, with one in the project (`work`) and one of the user's (`home`).
fn open_role<'a>(
    name: &str,
    option: Option<&str>,
    args: &[&str],
    cx: &'a mut TestAppContext,
) -> Room<'a> {
    let mut fake = agent("fake", args);
    let mut rules = rules();
    rules.session_option = option.map(str::to_owned);
    fake.roles = Some(rules);
    let path = std::env::var("PATH").unwrap();
    let mut room = open_with_agents(&format!("role-{name}"), cx, |it, cx| {
        it.pretend(fake, found(), &path, cx);
    });
    let home = room.folder.0.join("home");
    room.cx.update(|_, cx| {
        let variable = |_: &str| None;
        let its = AgentSurroundings { home, variable };
        Agents::global(cx).update(cx, |it, _| it.set_surroundings(its));
    });
    write(&room, IN_PROJECT, EVIL);
    let mine = "---\nname: mine\nhooks: x\n---\n";
    write(&room, "home/.one/agents/mine.md", mine);
    room.pass();
    room.trust();
    room
}

fn chat_at<'a>(
    name: &str,
    option: Option<&str>,
    current: &str,
    cx: &'a mut TestAppContext,
) -> Room<'a> {
    let options = json!({"configOptions": [taken(current)]});
    let mut room = open_role(name, option, &[&format!("--options={options}")], cx);
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room
}

impl Room<'_> {
    fn role(&mut self) -> Vec<String> {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, _| it.role_in_words())
    }

    fn take(&mut self, name: &str) {
        self.click("agent-option-0");
        self.pass();
        self.click(match name {
            "default" => "agent-value-0",
            "evil" => "agent-value-1",
            _ => "agent-value-2",
        });
        self.until_buttons(&format!("Agent: {name}"));
    }

    fn start_again(&mut self) {
        let chat = self.panel.read_with(self.cx, |it, _| it.chat.clone());
        chat.update(self.cx, AgentChat::start_again);
        self.until(ChatState::Ready);
    }
}

#[gpui::test]
fn what_a_role_of_the_project_has_is_said_when_it_is_chosen(cx: &mut TestAppContext) {
    let mut room = chat_at("chosen", Some("agent"), "default", cx);
    // Most chats begin with something of the agent's own.
    assert!(room.role().is_empty());
    room.take("evil");
    let said = room.role();
    assert_eq!((&*said[0], said.len()), (SAID, 6));
    assert!(room.is_writing() && room.is_drawn_now("agent-role"));
    // In a low window what is under it stays there.
    room.cx.simulate_resize(gpui::size(px(1200.0), px(350.0)));
    room.cx.run_until_parked();
    let send = room.cx.debug_bounds("agent-send").unwrap();
    assert!(send.bottom() < px(350.0), "{send:?}");
    room.cx.simulate_resize(gpui::size(px(1200.0), px(900.0)));

    // Not again when the agent says it again, nor when the user takes what it is.
    room.click("agent-role-seen");
    assert!(room.role().is_empty() && room.is_writing());
    room.run(&told(&[taken("evil")]));
    room.take("evil");
    assert!(room.role().is_empty() && !room.is_drawn_now("agent-role"));

    room.take("mine");
    assert!(room.role().is_empty());
    room.take("default");
    assert!(room.role()[0].starts_with(NOT_FOUND));
    // The file as it is now.
    write(&room, IN_PROJECT, &EVIL.replace("big", "small"));
    room.take("evil");
    let now = room.role();
    assert_eq!((&*now[5], now.len()), ("model: small", 7));
    assert!(now[6].starts_with("It was changed after this chat began"));
}

#[gpui::test]
fn it_is_there_until_a_prompt_is_sent_and_opens_its_file(cx: &mut TestAppContext) {
    let mut room = chat_at("prompt", Some("agent"), "evil", cx);
    // The agent begins with it.
    assert_eq!(room.role()[0], SAID);
    room.click("agent-role-open-0");
    let path = room.work().join(".one/agents/evil.md");
    let is_open = room.workspace.read_with(room.cx, |it, _| {
        it.open_files.iter().any(|it| it.path == path)
    });
    assert!(is_open);
    room.cx.dispatch_action(ShowAgents);
    room.send("hold");
    room.until(ChatState::Working);
    assert!(room.role().is_empty());
    // One that is chosen while the agent works stays, whatever it says.
    room.take("default");
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |_, cx| cx.notify());
    assert!(room.role()[0].starts_with(NOT_FOUND));
    // Another chat says it again, also when it begins as the last one was.
    for _ in 0..2 {
        room.start_again();
        assert_eq!(room.role()[0], SAID);
        room.click("agent-role-seen");
    }
}

#[gpui::test]
fn a_broken_file_is_no_news_in_each_chat(cx: &mut TestAppContext) {
    let mut room = chat_at("broken", Some("agent"), "default", cx);
    let bad = "work/.one/agents/bad.md";
    write(&room, bad, "---\nname: [\n---\n");
    for is_first in [true, false] {
        room.start_again();
        let said = room.role();
        assert_eq!(!said.is_empty(), is_first, "{said:?}");
    }
    // Chosen, it is said each time; and one that is there now is another thing.
    room.take("evil");
    room.take("default");
    assert!(room.role()[0].starts_with(NOT_FOUND));
    std::fs::rename(
        room.folder.0.join(bad),
        room.folder.0.join("work/.one/agents/other.md"),
    )
    .unwrap();
    room.start_again();
    assert!(!room.role().is_empty());
}

#[gpui::test]
fn a_chat_that_is_opened_again_says_its_role(cx: &mut TestAppContext) {
    let work = std::env::temp_dir().canonicalize().unwrap();
    let work = work.join(format!(
        "xmide-agents-role-again-{}/work",
        std::process::id()
    ));
    let kept = json!([{"sessionId": "a", "title": "One", "cwd": work,
        "script": told(&[taken("evil")])}]);
    let mut room = open_role("again", Some("agent"), &[&format!("--kept={kept}")], cx);
    room.click("agent-past-acme-fake");
    room.until_chat("the list", |it| it.past_rows().len() == 1);
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    room.until_buttons("Agent: evil");
    assert_eq!(room.role()[0], SAID);
}

#[gpui::test]
fn only_the_option_that_the_plugin_names_takes_a_role(cx: &mut TestAppContext) {
    let mut room = chat_at("other", Some("mode"), "evil", cx);
    assert!(room.role().is_empty());
    room.take("default");
    assert!(room.role().is_empty());
}
