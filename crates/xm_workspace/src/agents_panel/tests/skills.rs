//! That a command is a skill of the project, before it is sent.

use serde_json::{Value, json};

use super::*;
use crate::AgentSurroundings;
use crate::agent_skill_commands::tests::{DEPLOY, rules};

const IN_PROJECT: &str = "work/.one/skills/a/SKILL.md";

fn write(room: &Room, path: &str, text: &str) {
    let path = room.folder.0.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn command(name: &str, description: &str) -> Value {
    json!({"name": name, "description": description})
}

/// A chat whose agent has these commands. `deploy` is a skill of the project (`work`) and `draw`
/// one of the user's (`home`).
fn open_skills<'a>(name: &str, has_rules: bool, cx: &'a mut TestAppContext) -> Room<'a> {
    let mut fake = agent("fake", &[]);
    fake.skills = has_rules.then(|| rules(None));
    let path = std::env::var("PATH").unwrap();
    let mut room = open_with_agents(&format!("skills-{name}"), cx, |it, cx| {
        it.pretend(fake, found(), &path, cx);
    });
    let home = room.folder.0.join("home");
    room.cx.update(|_, cx| {
        let variable = |_: &str| None;
        let its = AgentSurroundings { home, variable };
        Agents::global(cx).update(cx, |it, _| it.set_surroundings(its));
    });
    write(&room, IN_PROJECT, DEPLOY);
    let mine = "---\nname: draw\ndescription: Draws\nhooks: x\n---\n";
    write(&room, "home/.one/skills/draw/SKILL.md", mine);
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.trust();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room.tell(&[
        command("$deploy", "Puts it there"),
        command("$draw", "Draws"),
        command("compact", "Makes it shorter"),
    ]);
    room.pass_time();
    room
}

impl Room<'_> {
    /// What is said of each command in the list, and of the one that is written.
    fn skills(&mut self) -> (Vec<Option<&'static str>>, Vec<String>) {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, cx| {
            let names = ["$deploy", "$draw", "compact"];
            let whose = names.map(|name| Some(it.skills.whose(name)?.says));
            (whose.to_vec(), it.skill_in_words(cx))
        })
    }
}

#[gpui::test]
fn whose_skill_a_command_is_is_said_before_it_is_sent(cx: &mut TestAppContext) {
    let mut room = open_skills("whose", true, cx);
    assert_eq!(room.skills(), (vec![None; 3], vec![]));
    room.write("/");
    let is = "is a skill of this project";
    let all = vec![Some(is), Some("is a skill of yours"), None];
    assert_eq!(room.skills(), (all.clone(), vec![]));
    assert!(room.is_drawn_now("agent-command-whose-0"));
    assert!(!room.is_drawn_now("agent-command-whose-2"));
    // Enter writes it, and only the next one sends it.
    room.enter();
    assert_eq!(room.written(), "/$deploy");
    let said = [
        &*format!("/$deploy {is}"),
        ".one/skills/a/SKILL.md",
        "allowed-tools: Bash(git *)",
        "hooks: x",
    ];
    assert_eq!(room.skills().1, said);
    assert!(room.is_drawn_now("agent-skill"));
    // Also with more after it, and with the list there still.
    room.write("/$deploy now");
    assert_eq!(room.skills().1, said);
    room.write("/$deploy");
    assert!(room.is_drawn_now("agent-commands") && room.is_drawn_now("agent-skill"));
    // Of the user's own, of another command and of a text nothing.
    for text in ["/$draw", "/compact", "/$deplo", "a /$deploy", ""] {
        room.write(text);
        assert!(room.skills().1.is_empty(), "{text}");
        assert!(!room.is_drawn_now("agent-skill"), "{text}");
    }
    assert_eq!(room.skills().0, [None; 3]);
    // The file can be another by now, also since the list is there.
    room.write("/");
    assert_eq!(room.skills().0, all);
    write(
        &room,
        IN_PROJECT,
        "---\nname: deploy\ndescription: Else\n---\n",
    );
    room.cx.simulate_input("$deploy");
    let named = "/$deploy has the name of a skill of this project";
    assert_eq!(room.skills().1, [named, ".one/skills/a/SKILL.md"]);
    // It is gone with the prompt.
    room.pass_time();
    room.enter();
    room.until(ChatState::Ready);
    assert_eq!((room.written(), room.skills().1), (String::new(), vec![]));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn the_file_opens_and_what_the_agent_changes_is_looked_at_again(cx: &mut TestAppContext) {
    let mut room = open_skills("again", true, cx);
    room.write("/$deploy");
    room.pass_time();
    room.tell(&[command("$deploy", "Something else")]);
    let named = "has the name of a skill of this project";
    assert_eq!(room.skills().0[0], Some(named));
    room.click("agent-skill-open-0");
    room.cx.run_until_parked();
    let open = |it: &Workspace, _: &App| it.open_files.iter().map(|it| it.path.clone()).collect();
    let open: Vec<_> = room.workspace.read_with(room.cx, open);
    assert!(open.len() == 1 && open[0].ends_with(IN_PROJECT), "{open:?}");
    assert_eq!(room.written(), "/$deploy");
    // One that cannot be read is said under the list.
    room.click("agent-prompt");
    write(&room, IN_PROJECT, "---\nname: [\n---\n");
    room.write("");
    room.write("/");
    let unread = |it: &AgentsPanel, _: &App| it.skills.unread();
    assert!(
        room.panel
            .read_with(room.cx, unread)
            .unwrap()
            .contains("cannot be read")
    );
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_file_that_comes_while_the_user_writes_is_seen(cx: &mut TestAppContext) {
    let mut room = open_skills("later", true, cx);
    room.write("/$draw a");
    let mine = "is a skill of yours";
    assert_eq!(room.skills().0[1], Some(mine));
    let text = "---\nname: draw\ndescription: Draws\n---\n";
    write(&room, "work/.one/skills/draw/SKILL.md", text);
    // Not for each letter.
    room.cx.simulate_input("b");
    assert_eq!(room.skills().0[1], Some(mine));
    room.cx.executor().advance_clock(Duration::from_secs(2));
    room.cx.simulate_input("c");
    let both = "is a skill of this project or of yours: which is not known";
    assert_eq!(room.skills().0[1], Some(both));
    assert!(room.is_drawn_now("agent-skill"));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn nothing_is_said_where_the_plugin_names_no_folders(cx: &mut TestAppContext) {
    let mut room = open_skills("none", false, cx);
    room.write("/$deploy");
    assert_eq!(room.skills(), (vec![None; 3], vec![]));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn in_a_low_window_the_buttons_stay_in_view(cx: &mut TestAppContext) {
    let mut room = open_skills("low", true, cx);
    let keys: String = (0..60).map(|it| format!("k{it}: {it}\n")).collect();
    let text = format!("---\nname: deploy\n{keys}allowed-tools: Bash(*)\n---\n");
    std::fs::remove_file(room.folder.0.join(IN_PROJECT)).unwrap();
    // The name of the folder is not to push out what matters most.
    let long = format!("work/.one/skills/{}/SKILL.md", "x".repeat(250));
    write(&room, &long, &text);
    room.write("/$deploy ");
    room.cx.simulate_resize(gpui::size(px(1200.0), px(350.0)));
    room.cx.run_until_parked();
    assert!(room.is_drawn_now("agent-skill"));
    let send = room.cx.debug_bounds("agent-send").unwrap();
    assert!(send.bottom() < px(350.0), "{send:?}");
    let [block, tools] =
        ["agent-skill", "agent-skill-has-0-0"].map(|it| room.cx.debug_bounds(it).unwrap());
    assert!(tools.bottom() <= block.bottom(), "{tools:?} {block:?}");
    remove_machine(&room.folder.0);
}
