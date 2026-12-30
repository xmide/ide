//! What an agent has run with the tools of xmide (`agent_runs.rs`): here a file of run configurations
//! and programs that are really started.

use serde_json::{Value, json};

use super::deeds::{CHANGED, FOR_CHAT, HALF_SECOND, NO, ONCE};
use super::*;
use crate::tests::{add_output_panel, output_on_screen};
use crate::{OutputChannels, RunStatus, USER_RUN_OWNER};

/// A `[[run]]` of the file, that has a shell do this.
fn run(name: &str, script: &str, more: &str) -> String {
    format!("[[run]]\nname = \"{name}\"\nprogram = \"sh\"\nargs = [\"-c\", \"{script}\"]\n{more}\n")
}

const SERVE: &str = "echo ready; exec sleep 600";

fn start(id: &str) -> String {
    format!("use start_run {}", json!({"id": id}))
}

fn wait(id: &str) -> String {
    format!("use run_output {}", json!({"id": id, "wait": true}))
}

fn output(id: &str) -> String {
    format!("use run_output {}", json!({"id": id}))
}

fn stop(id: &str) -> String {
    format!("use stop_run {}", json!({"id": id}))
}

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

    /// Goes to the end of the card, as each click on a yes does before.
    fn read_card(&mut self) {
        let has_more = |it: &AgentsPanel| it.question.as_ref().is_some_and(|it| it.has_more()[0]);
        for _ in 0..20 {
            self.time_goes(HALF_SECOND);
            if !self.panel.read_with(self.cx, |it, _| has_more(it)) {
                return;
            }
            self.click(ONCE);
        }
        panic!("the card has no end");
    }

    fn agree(&mut self, answer: &'static str) {
        self.read_card();
        self.click(answer);
    }

    /// Starts it for the agent, with a yes.
    fn allow(&mut self, id: &str, answer: &'static str) -> (bool, Value) {
        self.until_wanted(&start(id), 1);
        self.agree(answer);
        self.until(ChatState::Ready);
        self.answer_of_last()
    }

    fn run_stands(&self, id: &str) -> Option<RunStatus> {
        let work = self.work();
        self.workspace.read_with(self.cx, |it, _| {
            it.run_status(USER_RUN_OWNER, &work, id).cloned()
        })
    }

    fn until_status(&mut self, id: &str, status: &RunStatus) {
        let work = self.work();
        let this = self.workspace.clone();
        wait_until(&self.workspace, "the run", self.cx, &|cx| {
            this.read_with(cx, |it, _| {
                it.run_status(USER_RUN_OWNER, &work, id) == Some(status)
            })
        });
    }

    fn start_as_user(&mut self, id: &str) {
        let work = self.work();
        let started = self.workspace.update(self.cx, |it, cx| {
            it.start_run(USER_RUN_OWNER, &work, id, cx)
        });
        assert!(started);
    }

    fn run_prints(&mut self, id: &str, text: &str) {
        let all = |cx: &App| {
            let all = cx.global::<OutputChannels>();
            let its = all.iter().find(|(its, _)| its.ends_with(&format!(":{id}")));
            its.and_then(|(its, _)| all.text(its))
        };
        wait_until(&self.workspace, "what is printed", self.cx, &|cx| {
            cx.update(|_, cx| all(cx).is_some_and(|it| it.contains(text)))
        });
    }

    /// What the user was told since the last time.
    fn toasts(&mut self) -> Vec<String> {
        let all = std::iter::from_fn(|| Some(self.told()).filter(|it| !it.is_empty()));
        all.collect()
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
    for prompt in ["use run_configurations".into(), start("User::Serve")] {
        let (is_right, why) = room.uses(&prompt);
        assert!(!is_right && why.as_str().unwrap().contains("switched"));
    }
    assert_eq!(room.run_stands("Serve"), None);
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
    // One that is not listed cannot be asked for, and the user is not asked.
    for id in ["User::Outside", "User::After outside", "All", "", "Serve"] {
        let (is_right, why) = room.uses(&start(id));
        assert!(!is_right && why.as_str().unwrap().contains("nothing with this id"));
    }
    assert!(!room.uses("use start_run").0 && !room.uses("use start_run {\"id\":1}").0);
}

#[gpui::test]
fn one_is_started_read_and_stopped_and_the_user_sees_whose_it_is(cx: &mut TestAppContext) {
    let file = [run("Serve", SERVE, ""), run("Mine", "echo mine", "")];
    let mut room = open_with_runs("start", &file, cx);
    add_output_panel(room.cx);
    room.start_as_user("Mine");
    let id = "User::Serve";
    for prompt in [output(id), stop(id)] {
        assert!(!room.uses(&prompt).0);
    }
    room.until_wanted(&start(id), 1);
    assert_eq!(room.deed_card(), (format!("sh -c '{SERVE}'"), vec![]));
    assert_eq!(room.run_stands("Serve"), None);
    room.agree(ONCE);
    room.until(ChatState::Ready);
    let running = json!({"id": id, "state": "running"});
    assert_eq!(room.answer_of_last(), (true, running));
    assert_eq!(room.run_stands("Serve"), Some(RunStatus::Running));

    // It is where all the runs are, with the agent that it is for.
    let work = room.work();
    room.workspace.read_with(room.cx, |it, _| {
        let agent = it.run_agent(USER_RUN_OWNER, &work, "Serve");
        assert_eq!(agent.unwrap(), "The fake");
    });
    let titles = room.cx.update(|_, cx| {
        let all = cx.global::<OutputChannels>().iter();
        all.map(|(_, it)| it.to_string()).collect::<Vec<_>>()
    });
    assert!(titles.contains(&"Run: Serve (for The fake)".to_owned()));
    // It takes the place of nothing that the user looks at, and is not what they ran last.
    let for_user = |room: &mut Room| {
        let on_screen = output_on_screen(&room.workspace, room.cx);
        let last = |it: &Workspace, cx: &App| it.last_run(cx).unwrap().label;
        (on_screen, room.workspace.read_with(room.cx, last))
    };
    let of = |name: &str| (Some(format!("Run: {name}")), name.into());
    assert_eq!(for_user(&mut room), of("Mine"));
    let (_, listed) = room.uses("use run_configurations");
    assert_eq!(listed["configurations"][0]["state"], "running");
    assert_eq!(listed["configurations"][0]["for_you"], true);

    room.run_prints("Serve", "ready");
    let (_, told) = room.uses(&output(id));
    assert_eq!(
        (&told["state"], &told["cut"]),
        (&json!("running"), &json!(false))
    );
    assert!(told["output"].as_str().unwrap().ends_with("ready\n"));
    // The same again asks nobody.
    let (is_right, why) = room.uses(&start(id));
    assert!(!is_right && why.as_str().unwrap().contains("running already"));

    assert_eq!(room.uses(&stop(id)).1["state"], "stopping");
    room.until_status("Serve", &RunStatus::Stopped);
    let (_, told) = room.uses(&output(id));
    assert_eq!(told["state"], "stopped");
    // The user starts it: it is theirs now.
    room.start_as_user("Serve");
    assert_eq!(for_user(&mut room), of("Serve"));
    for prompt in [output(id), stop(id)] {
        let (is_right, why) = room.uses(&prompt);
        assert!(!is_right && why.as_str().unwrap().contains("was started for you"));
    }
    let (_, listed) = room.uses("use run_configurations");
    assert_eq!(listed["configurations"][0]["for_you"], false);
    assert!(!room.uses(&start(id)).0);
    assert_eq!(room.run_stands("Serve"), Some(RunStatus::Running));
}

#[gpui::test]
fn a_value_that_changed_is_a_new_question(cx: &mut TestAppContext) {
    let with = |value: &str| {
        let env = format!("env = {{ MODE = \"{value}\" }}");
        [run("Say", "echo mode $MODE", &env)]
    };
    let mut room = open_with_runs("value", &with("one"), cx);
    assert!(room.allow("User::Say", FOR_CHAT).0);
    room.until_status("Say", &RunStatus::Exited(Some(0)));
    assert!(room.uses(&start("User::Say")).0);
    room.until_status("Say", &RunStatus::Exited(Some(0)));
    room.write_runs(&with("two"));
    room.until_wanted(&start("User::Say"), 1);
    let changed = &room.deed_card().1[0];
    assert!(changed.starts_with("The variables of what runs were changed (MODE)"));
    room.give(NO);
    room.until(ChatState::Ready);
    // Changed while the card is there: that yes was not for it.
    room.write_runs(&with("three"));
    room.until_wanted(&start("User::Say"), 1);
    room.read_card();
    room.write_runs(&with("four"));
    room.click(ONCE);
    assert_eq!(room.waiting_now(), 1);
    room.agree(ONCE);
    room.until(ChatState::Ready);
    room.until_status("Say", &RunStatus::Exited(Some(0)));
    // The keys were for the card that was another.
    room.click("agent-prompt");
    let (_, told) = room.uses(&output("User::Say"));
    assert!(told["output"].as_str().unwrap().contains("mode four"));
    assert_eq!(told["exit_code"], 0);
}

#[gpui::test]
fn what_follows_another_is_what_the_user_was_shown(cx: &mut TestAppContext) {
    let build = run("Build", "while [ ! -e go ]; do sleep 0.02; done", "");
    let before = "before = [\"Build\"]";
    let next = "before = [\"Check\"]";
    let file = [
        build.clone(),
        run("Check", "echo as shown >> log", before),
        run("Serve", "echo as shown", next),
    ];
    let mut room = open_with_runs("before", &file, cx);
    let (_, told) = room.allow("User::Serve", ONCE);
    assert_eq!(told["state"], "waits for another to end");
    assert_eq!(room.uses(&output("User::Serve")).1["state"], told["state"]);
    // The agent writes the file meanwhile: another thing under each name, and one more before.
    room.write_runs(&[
        build.clone(),
        run("More", "echo something else >> log", ""),
        run("Check", "echo something else >> log", ""),
        run("Serve", "echo something else", "before = [\"More\"]"),
    ]);
    // The end of what goes is waited for.
    room.send(&wait("User::Serve"));
    room.time_goes(HALF_SECOND);
    assert_eq!(room.state(), Some(ChatState::Working));
    std::fs::write(room.work().join("go"), "").unwrap();
    room.until(ChatState::Ready);
    room.until_status("Serve", &RunStatus::Exited(Some(0)));
    let (_, told) = room.uses(&output("User::Serve"));
    let printed = told["output"].as_str().unwrap();
    assert!(printed.contains("as shown") && !printed.contains("something else"));
    let log = std::fs::read_to_string(room.work().join("log")).unwrap();
    assert_eq!((&*log, room.run_stands("More")), ("as shown\n", None));
    room.write_runs(&[build, run("Serve", "echo as shown", before)]);

    // While it waits it is stopped as one.
    std::fs::remove_file(room.work().join("go")).unwrap();
    room.allow("User::Serve", ONCE);
    assert!(room.uses(&stop("User::Serve")).0);
    room.until_status("Build", &RunStatus::Stopped);
    room.write_runs(&[
        run("Build", "echo broken; exit 3", ""),
        run("Serve", "ls", before),
    ]);
    room.allow("User::Serve", ONCE);
    room.until_status("Build", &RunStatus::Exited(Some(3)));
    let (_, told) = room.uses(&output("User::Build"));
    assert_eq!(told["exit_code"], 3);
    assert!(told["output"].as_str().unwrap().contains("broken"));
}

#[gpui::test]
fn stop_and_the_end_of_the_chat_end_what_the_agent_had_started(cx: &mut TestAppContext) {
    let file = [
        run("Serve", SERVE, ""),
        run("Watch", SERVE, ""),
        run("Mine", SERVE, ""),
        run("Done", "echo done", ""),
    ];
    let mut room = open_with_runs("end", &file, cx);
    room.start_as_user("Mine");
    assert!(room.allow("User::Done", ONCE).0);
    room.until_status("Done", &RunStatus::Exited(Some(0)));
    type End = fn(&mut Room);
    let ends: [End; 4] = [
        |room| {
            room.send("hold");
            room.stop_it();
        },
        |room| {
            room.leave_anyway();
            room.click("agent-acme-fake");
            room.until(ChatState::Ready);
            // It was not of this chat.
            assert!(!room.uses(&output("User::Serve")).0);
        },
        |room| {
            room.send("exit");
            room.until(ChatState::Over);
            // At once, though the chat is still there to be read.
            room.until_status("Serve", &RunStatus::Stopped);
            room.click("agent-leave");
            room.click("agent-acme-fake");
            room.until(ChatState::Ready);
        },
        |room| {
            let trusted = TrustedFolders::new(Some(&room.sessions.0));
            trusted.forget(&room.work()).unwrap();
            room.send("say hello");
            room.until(ChatState::Over);
        },
    ];
    for (at, end) in ends.into_iter().enumerate() {
        assert!(room.allow("User::Serve", FOR_CHAT).0, "{at}");
        assert!(room.allow("User::Watch", ONCE).0, "{at}");
        end(&mut room);
        for id in ["Serve", "Watch"] {
            room.until_status(id, &RunStatus::Stopped);
        }
        let news = room.toasts();
        let told = |id: &str| format!("{id} was stopped: The fake had it started");
        let count = |id: &str| news.iter().filter(|it| it.starts_with(&told(id))).count();
        assert_eq!((count("Serve"), count("Watch")), (1, 1), "{at} {news:?}");
        // Nothing is said of what had ended by itself.
        assert_eq!(count("Done"), 0, "{at} {news:?}");
        assert_eq!(room.run_stands("Mine"), Some(RunStatus::Running), "{at}");
        if room.state() == Some(ChatState::Ready) {
            // What was told was over it.
            room.click("agent-prompt");
        }
    }
}

#[gpui::test]
fn one_that_cannot_be_started_and_one_that_asks_for_input(cx: &mut TestAppContext) {
    let file = [
        "[[run]]\nname = \"None\"\nprogram = \"xm-no-such-program\"\n".to_owned(),
        "[[run]]\nname = \"Read\"\nprogram = \"cat\"\n".to_owned(),
    ];
    let mut room = open_with_runs("fail", &file, cx);
    let (is_right, why) = room.allow("User::None", ONCE);
    let why = why.as_str().unwrap().to_owned();
    assert!(!is_right && why.contains("could not be started"), "{why}");
    // It has no input, so it does not wait for some.
    assert!(room.allow("User::Read", ONCE).0);
    room.until_status("Read", &RunStatus::Exited(Some(0)));
}

#[gpui::test]
fn the_end_of_the_output_has_no_value_of_a_secret(cx: &mut TestAppContext) {
    let env = "env = { API_KEY = \"hush-hush\", PORT = \"3000\" }";
    let script = "i=0; while [ $i -lt 3000 ]; do echo line $i; i=$((i+1)); done; \
        printf 'key %s at %s \\\\033[1m' $API_KEY $PORT";
    let mut room = open_with_runs("secret", &[run("Say", script, env)], cx);
    room.allow("User::Say", ONCE);
    room.until_status("Say", &RunStatus::Exited(Some(0)));
    let (_, told) = room.uses(&output("User::Say"));
    let printed = told["output"].as_str().unwrap();
    assert!(printed.starts_with("line "), "{printed}");
    assert!(printed.contains("line 2999\nkey [hidden] at 3000 \u{1b}[1m"));
    assert!(printed.ends_with("Exited with code 0.\n"), "{printed}");
    assert_eq!(told["cut"], true);
    assert!(told.to_string().len() <= 12_000);
    assert!(!room.copy_all().contains("\u{1b}"));
}

#[gpui::test]
fn the_output_waits_for_the_end_but_not_for_ever(cx: &mut TestAppContext) {
    let file = [
        run(
            "Wait",
            "while [ ! -e go ]; do sleep 0.02; done; echo over",
            "",
        ),
        run("Serve", SERVE, ""),
    ];
    let mut room = open_with_runs("wait", &file, cx);
    room.allow("User::Wait", ONCE);
    room.send(&wait("User::Wait"));
    room.time_goes(HALF_SECOND);
    assert_eq!(room.state(), Some(ChatState::Working));
    std::fs::write(room.work().join("go"), "").unwrap();
    room.until(ChatState::Ready);
    let (_, told) = room.answer_of_last();
    assert_eq!(told["exit_code"], 0);
    assert!(told["output"].as_str().unwrap().contains("over"));

    room.allow("User::Serve", ONCE);
    room.send(&wait("User::Serve"));
    room.until_so("the call", |it| it.state() == ChatState::Working);
    std::thread::sleep(Duration::from_millis(100));
    room.time_goes(Duration::from_secs(29));
    assert_eq!(room.state(), Some(ChatState::Working));
    room.time_goes(Duration::from_secs(2));
    room.until(ChatState::Ready);
    assert_eq!(room.answer_of_last().1["state"], "running");

    // Switched off while it waits, it is not told.
    room.send(&wait("User::Serve"));
    room.time_goes(HALF_SECOND);
    assert_eq!(room.state(), Some(ChatState::Working));
    switch(&mut room, &[]);
    room.time_goes(Duration::from_secs(31));
    room.until(ChatState::Ready);
    let (is_right, why) = room.answer_of_last();
    assert!(!is_right && why.as_str().unwrap().contains("switched"));
}

#[gpui::test]
fn stopping_a_subagent_ends_only_what_that_had_started(cx: &mut TestAppContext) {
    let file = [run("Serve", SERVE, ""), run("Watch", SERVE, "")];
    let mut room = open_with_runs("subagent", &file, cx);
    let child = json!({"sessionUpdate": "subagent_update", "sessionId": "a", "title": "a",
        "cwd": room.work(), "capabilities": {"cancel": {}}, "state": {"state": "running"}});
    room.run(&format!("update {child}"));
    for (number, (of, id)) in [("fake-1", "Serve"), ("a", "Watch")]
        .into_iter()
        .enumerate()
    {
        let id_there = json!({"id": format!("User::{id}")});
        room.calls_with(of, number, "start_run", &id_there);
        room.until_wants(1);
        room.agree(ONCE);
        room.until_status(id, &RunStatus::Running);
    }
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| {
        let chat = it.chat().unwrap();
        let (number, key) = (chat.number, chat.subagents()[0].key);
        it.stop_of(number, Some(key), cx);
    });
    room.until_status("Watch", &RunStatus::Stopped);
    assert_eq!(room.run_stands("Serve"), Some(RunStatus::Running));
    // One that works outside the folder of the chat has none of it. The next call is after it.
    let child = json!({"sessionUpdate": "subagent_update", "sessionId": "b", "title": "b",
        "cwd": room.work().parent(), "state": {"state": "running"}});
    room.run(&format!("update {child}"));
    let id_there = |id: &str| json!({"id": format!("User::{id}")});
    room.calls_with("b", 2, "stop_run", &id_there("Serve"));
    room.calls_with("fake-1", 3, "start_run", &id_there("Watch"));
    room.until_wants(1);
    room.agree(ONCE);
    room.until_status("Watch", &RunStatus::Running);
    assert_eq!(room.run_stands("Serve"), Some(RunStatus::Running));
    // The whole ends the rest.
    chat.update(room.cx, |it, cx| it.stop(cx));
    room.until_status("Serve", &RunStatus::Stopped);
}

#[gpui::test]
fn what_a_plugin_finds_is_run_in_its_root(cx: &mut TestAppContext) {
    let mut room = open("runs-plugin", &["--tools"], cx);
    let work = room.work();
    for folder in ["one", "two"] {
        std::fs::create_dir(work.join(folder)).unwrap();
        std::fs::write(work.join(folder).join("cards.toml"), "").unwrap();
    }
    room.cx.update(|_, cx| {
        let kinds = cx.default_global::<crate::ProjectKindRegistry>();
        let is_it = |name: &str| name == "cards.toml";
        kinds.register("acme", "cards", is_it).unwrap();
        let all = cx.default_global::<crate::RunConfigurations>();
        let ask = |it: crate::RunDiscovery, cx: &mut App| {
            let found = crate::RunConfiguration {
                id: "where".into(),
                label: "Where".into(),
                program: "pwd".into(),
                args: Vec::new(),
                cwd: None,
                env: Vec::new(),
                debug: None,
            };
            let all = cx.global_mut::<crate::RunConfigurations>();
            all.set("acme", &it.root, vec![found]);
        };
        all.register("acme", vec!["cards".into()], ask).unwrap();
    });
    let this = room.workspace.clone();
    wait_until(&room.workspace, "the roots", room.cx, &|cx| {
        this.update(cx, |it, cx| {
            it.refresh_project_roots(cx);
            it.sync_run_roots(cx);
            it.run_roots().count() == 2
        })
    });
    switch(&mut room, &[("xmide-editor", false), ("xmide-runs", true)]);
    room.trust();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    let (_, told) = room.uses("use run_configurations");
    let ids = [0, 1].map(|at| told["configurations"][at]["id"].clone());
    assert_eq!(ids, ["acme:one:where", "acme:two:where"]);
    room.allow("acme:two:where", FOR_CHAT);
    // The same name in another root is another thing.
    room.until_wanted(&start("acme:one:where"), 1);
    assert_eq!(room.deed_card().1, Vec::<String>::new());
    room.give(NO);
    room.until(ChatState::Ready);
    room.run_prints("where", "Exited");
    let (_, told) = room.uses(&output("acme:two:where"));
    let printed = told["output"].as_str().unwrap();
    assert!(printed.contains(&*work.join("two").to_string_lossy()));
}

#[gpui::test]
fn a_link_that_leads_elsewhere_is_a_new_question(cx: &mut TestAppContext) {
    let file = [run("Where", "pwd", "cwd = \"app\"")];
    let mut room = open_with_runs("link", &file, cx);
    let work = room.work();
    let turn = |to: &std::path::Path| {
        let _ = std::fs::remove_file(work.join("app"));
        std::os::unix::fs::symlink(to, work.join("app")).unwrap();
    };
    let refused = |room: &mut Room| {
        let (is_right, why) = room.uses(&start("User::Where"));
        !is_right && why.as_str().unwrap().contains("not there, or leads out")
    };
    assert!(refused(&mut room));
    for folder in ["one", "two"] {
        std::fs::create_dir(work.join(folder)).unwrap();
        turn(&work.join(folder));
        room.until_wanted(&start("User::Where"), 1);
        // It is seen where it leads, and that it was another.
        let is_new = folder == "two";
        let card = room.deed_card().1;
        assert_eq!(
            card,
            if is_new {
                vec![CHANGED.to_owned()]
            } else {
                vec![]
            }
        );
        room.agree(FOR_CHAT);
        room.until(ChatState::Ready);
        room.until_status("Where", &RunStatus::Exited(Some(0)));
        let (_, told) = room.uses(&output("User::Where"));
        let real = work.join(folder).to_string_lossy().into_owned();
        assert!(told["output"].as_str().unwrap().contains(&real));
        // The same is not asked again.
        assert!(room.uses(&start("User::Where")).0);
        room.until_status("Where", &RunStatus::Exited(Some(0)));
    }
    turn(work.parent().unwrap());
    assert!(refused(&mut room));
}

#[gpui::test]
fn one_before_it_that_the_user_starts_again_is_theirs(cx: &mut TestAppContext) {
    let hold = "while [ ! -e go ]; do sleep 0.02; done";
    let before = "before = [\"Build\"]";
    let file = [run("Build", hold, ""), run("Serve", "echo", before)];
    let mut room = open_with_runs("again", &file, cx);
    let (work, id) = (room.work(), "User::Serve");
    assert!(room.allow(id, ONCE).0);
    let again = |it: &mut Workspace, cx: &mut Context<Workspace>| {
        it.restart_run(USER_RUN_OWNER, &work, "Build", cx)
    };
    assert!(room.workspace.update(room.cx, again));
    let why = "Serve was not started: Build, which runs before it, was started again by you.";
    assert_eq!(room.toasts(), [why]);
    room.click("agent-prompt");
    // The agent cannot stop it, and it is not asked for what could not follow it.
    assert!(!room.uses(&stop(id)).0);
    let (is_right, why) = room.uses(&start(id));
    let why = why.as_str().unwrap();
    assert!(!is_right && why.starts_with("User::Build, which runs before it, is running"));
    assert_eq!(room.run_stands("Build"), Some(RunStatus::Running));
    std::fs::write(work.join("go"), "").unwrap();
    room.until_status("Build", &RunStatus::Exited(Some(0)));
    assert_eq!((room.run_stands("Serve"), room.toasts()), (None, vec![]));
}

#[gpui::test]
fn an_agent_is_not_told_of_an_earlier_run_when_one_before_it_failed(cx: &mut TestAppContext) {
    let serve = run("Serve", "echo served", "before = [\"Build\"]");
    let mut room = open_with_runs("earlier", &[run("Build", "exit 0", ""), serve.clone()], cx);
    let id = "User::Serve";
    assert!(room.allow(id, ONCE).0);
    room.until_status("Serve", &RunStatus::Exited(Some(0)));
    room.write_runs(&[run("Build", "exit 3", ""), serve.clone()]);
    assert!(room.allow(id, ONCE).0);
    room.until_status("Build", &RunStatus::Exited(Some(3)));
    let (is_right, why) = room.uses(&output(id));
    assert!(!is_right && why.as_str().unwrap().contains("did not end well"));
    room.click("agent-prompt");
    let none = "[[run]]\nname = \"Build\"\nprogram = \"xm-no-such-program\"\n";
    room.write_runs(&[none.into(), serve]);
    let (is_right, why) = room.allow(id, ONCE);
    let why = why.as_str().unwrap();
    assert!(!is_right && why.contains("User::Build") && why.contains("could not be started"));
}

#[gpui::test]
fn a_chat_stays_here_while_something_runs_for_it(cx: &mut TestAppContext) {
    let mut room = open_with_runs("stays", &[run("Serve", SERVE, "")], cx);
    let why = |room: &mut Room| {
        room.panel.update(room.cx, |it, cx| {
            it.chat.update(cx, |it, cx| it.stays_here(cx)).unwrap()
        })
    };
    room.allow("User::Serve", ONCE);
    room.until_status("Serve", &RunStatus::Running);
    assert_eq!(room.state(), Some(ChatState::Ready));
    assert!(why(&mut room).contains("may be at work"));
    let work = room.work();
    room.workspace.update(room.cx, |it, _| {
        it.stop_run(USER_RUN_OWNER, &work, "Serve");
    });
    let this = room.workspace.clone();
    wait_until(&room.workspace, "its end", room.cx, &|cx| {
        this.read_with(cx, |it, _| {
            !it.run_status(USER_RUN_OWNER, &work, "Serve")
                .unwrap()
                .is_going()
        })
    });
    // Its plugin says nothing of a past chat.
    let said = why(&mut room);
    assert!(said.contains("how a past chat is opened there"), "{said}");
}
