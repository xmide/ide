//! What an agent has run with the tools of xmide (`agent_runs.rs`): here a file of run configurations
//! and programs that are really started.

use serde_json::{Value, json};

use super::*;

/// A `[[run]]` of the file, that has a shell do this.
fn run(name: &str, script: &str, more: &str) -> String {
    format!("[[run]]\nname = \"{name}\"\nprogram = \"sh\"\nargs = [\"-c\", \"{script}\"]\n{more}\n")
}

const SERVE: &str = "echo ready; exec sleep 600";

/// The set of the runs alone, for the fake agent, which uses the first it has.
fn switch(room: &mut Room, sets: &[(&str, bool)]) {
    let tools = sets.iter().map(|(name, on)| (name.to_string(), *on));
    let options = AgentOptions {
        tools: tools.collect(),
        ..AgentOptions::default()
    };
    room.cx.update(|_, cx| {
        Agents::global(cx).update(cx, |it, cx| {
            it.pretend_options(&agent("fake", &[]).key, Ok(options));
            cx.notify();
        });
    });
}

fn open_with_runs<'a>(name: &str, file: &[String], cx: &'a mut TestAppContext) -> Room<'a> {
    let mut room = open(&format!("runs-{name}"), &["--tools"], cx);
    room.write_runs(file);
    switch(&mut room, &[("xmide-editor", false), ("xmide-runs", true)]);
    room.trust();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room
}

impl Room<'_> {
    fn write_runs(&mut self, file: &[String]) {
        let folder = self.work().join(".xmide");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("run.toml"), file.concat()).unwrap();
        self.workspace
            .update(self.cx, Workspace::refresh_run_configurations);
        self.cx.run_until_parked();
    }

    /// What the last call was answered, and whether it is no error.
    fn answer_of_last(&mut self) -> (bool, Value) {
        // As it came: what is drawn is read as Markdown.
        let all = self.chat(|it| {
            let entries = it.session().unwrap().conversation().entries().iter();
            let texts = entries.filter_map(|it| match it.kind() {
                xm_agents::EntryKind::Message(it) if !it.sent => Some(&it.content),
                _ => None,
            });
            let texts = texts.flatten().filter_map(|it| match it {
                Content::Text(it) => Some(&**it),
                _ => None,
            });
            texts.collect::<String>()
        });
        let all = all.unwrap();
        let last = &all[all.rfind("{\"result\"").expect("an answer")..];
        let mut read = serde_json::Deserializer::from_str(last).into_iter::<Value>();
        let result = read.next().unwrap().unwrap()["result"].take();
        let text = result["content"][0]["text"].as_str().unwrap();
        let told = serde_json::from_str(text).unwrap_or_else(|_| text.into());
        (result["isError"] != true, told)
    }

    fn uses(&mut self, prompt: &str) -> (bool, Value) {
        self.run(prompt);
        self.answer_of_last()
    }
}

#[gpui::test]
fn the_set_is_off_until_the_user_switches_it_on(cx: &mut TestAppContext) {
    let mut room = open("runs-off", &["--tools"], cx);
    let sets = |room: &mut Room| {
        let key = agent("fake", &[]).key;
        let sets = room.cx.update(|_, cx| Workspace::agent_tool_sets(&key, cx));
        sets.into_iter().map(|it| it.name).collect::<Vec<_>>()
    };
    assert_eq!(sets(&mut room), ["xmide-editor"]);
    switch(&mut room, &[("xmide-runs", true)]);
    assert_eq!(sets(&mut room), ["xmide-editor", "xmide-runs"]);
    // Switched off, it counts at once.
    room.write_runs(&[run("Serve", SERVE, "")]);
    switch(&mut room, &[("xmide-editor", false), ("xmide-runs", true)]);
    room.trust();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    assert!(room.uses("use run_configurations").0);
    switch(&mut room, &[]);
    let (is_right, why) = room.uses("use run_configurations");
    assert!(!is_right && why.as_str().unwrap().contains("switched"));
}

#[gpui::test]
fn what_can_be_run_in_the_folder_is_listed_without_its_variables(cx: &mut TestAppContext) {
    let file = [
        run("Build", "make it", ""),
        run(
            "Serve",
            SERVE,
            "before = [\"Build\"]\ncwd = \"server\"\nenv = { API_KEY = \"hush\" }",
        ),
        run("Outside", "ls", "cwd = \"../other\""),
        run("After outside", "ls", "before = [\"Outside\"]"),
        "[[compound]]\nname = \"All\"\nruns = [\"Serve\"]\n".into(),
    ];
    let mut room = open_with_runs("list", &file, cx);
    let (_, told) = room.uses("use run_configurations");
    let expected = json!({"left_out": 0, "configurations": [
        {"id": "User::Build", "name": "Build", "command": "sh -c 'make it'", "folder": "",
            "before": []},
        {"id": "User::Serve", "name": "Serve", "command": format!("sh -c '{SERVE}'"),
            "folder": "server", "before": ["User::Build"]},
    ]});
    assert_eq!(told, expected);
    assert!(!room.copy_all().contains("API_KEY") && !room.copy_all().contains("hush"));
}
