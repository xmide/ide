//! What an agent does without asking, told before the first message that the user sends it.

use xm_project::{KnownUnasked, MadeFrom, OwnAgent};

use super::account::open_signed_out;
use super::*;

const TOLD: &str = "agent-unasked";

impl Room<'_> {
    /// Declares the agent again, as with another version of its plugin.
    fn declare(&mut self, unasked: Option<&str>) {
        let mut agent = agent("fake", &[]);
        agent.unasked = unasked.map(Into::into);
        let path = std::env::var("PATH").unwrap();
        self.cx.update(|_, cx| {
            Agents::global(cx).update(cx, |it, cx| {
                it.unregister_owner("acme", cx);
                it.pretend(agent, found(), &path, cx);
            });
        });
        self.cx.run_until_parked();
        self.cx.executor().advance_clock(Duration::from_millis(500));
    }

    fn start_new(&mut self) {
        self.click("agent-acme-fake");
        self.until(ChatState::Ready);
        self.cx.run_until_parked();
    }

    fn told_unasked(&mut self) -> Option<String> {
        let agent = self.chat(|it| it.agent.clone()).unwrap();
        self.cx.update(|_, cx| {
            let agents = Agents::global(cx);
            agents.read(cx).unasked_to_tell(&agent)
        })
    }
}

#[gpui::test]
fn what_it_does_unasked_is_told_until_the_first_message(cx: &mut TestAppContext) {
    let mut room = open("unasked", &[], cx);
    room.trust();
    room.declare(Some("Runs commands."));
    room.start_new();
    // It is over the prompt, and nothing is asked.
    assert!(room.is_drawn_now(TOLD));
    let told =
        "What The fake does without asking you, as its plugin says: \u{201c}Runs commands.\u{201d}";
    assert_eq!(room.told_unasked().as_deref(), Some(told));
    assert_eq!(room.asked_over(), None);
    // Nothing was sent, so it is there again.
    room.leave_anyway();
    room.start_new();
    assert!(room.is_drawn_now(TOLD));
    room.run("say on");
    assert!(!room.is_drawn_now(TOLD));
    room.leave_anyway();
    room.start_new();
    assert!(!room.is_drawn_now(TOLD));

    // As after a restart: it is known by what is written.
    room.leave_anyway();
    room.cx.update(|_, cx| {
        Agents::global(cx).update(cx, |it, _| it.told_unasked.clear());
    });
    room.start_new();
    assert!(!room.is_drawn_now(TOLD));

    // With other words it is told once more.
    room.leave_anyway();
    room.declare(Some("Runs commands and goes to the web."));
    room.start_new();
    assert!(room.is_drawn_now(TOLD));
}

/// There is time to read it then.
#[gpui::test]
fn it_is_told_while_the_agent_starts(cx: &mut TestAppContext) {
    let file = std::env::temp_dir().join(format!("xm-unasked-starts-{}", std::process::id()));
    let wait = format!("--wait={}", file.display());
    let mut room = open("unasked-starts", &[&wait], cx);
    room.trust();
    room.click("agent-acme-fake");
    assert_eq!(room.state(), Some(ChatState::Starting));
    assert!(room.is_drawn_now(TOLD));
    std::fs::write(&file, "").unwrap();
    room.until(ChatState::Ready);
    std::fs::remove_file(&file).unwrap();
    assert!(room.is_drawn_now(TOLD));
}

/// In a low window nothing of it can be read: then it is not known by what the user sends.
#[gpui::test]
fn what_was_not_seen_is_told_later(cx: &mut TestAppContext) {
    let mut room = open("unasked-low", &[], cx);
    room.trust();
    room.cx.simulate_resize(gpui::size(px(1200.0), px(200.0)));
    // Not all there is to click is in view.
    room.panel.clone().update_in(room.cx, |it, window, cx| {
        it.start(agent("fake", &[]).key, Aim::New, window, cx);
    });
    room.until(ChatState::Ready);
    assert!(room.is_drawn_now(TOLD));
    room.say("say on");
    assert!(room.told_unasked().is_some());
    room.leave_anyway();
    room.cx.simulate_resize(gpui::size(px(1200.0), px(800.0)));
    room.start_new();
    room.run("say on");
    assert_eq!(room.told_unasked(), None);
}

/// Where the user signs in there is no room for it.
#[gpui::test]
fn it_is_not_over_the_ways_to_sign_in(cx: &mut TestAppContext) {
    let (mut room, _) = open_signed_out("unasked-signs-in", &["--late-refusal"], cx);
    room.until(ChatState::Ready);
    assert!(room.is_drawn_now(TOLD));
    room.click("agent-account");
    assert!(!room.is_drawn_now(TOLD));
}

/// One that says nothing is not one that asks.
#[gpui::test]
fn that_nothing_is_said_of_it_is_told_too(cx: &mut TestAppContext) {
    let mut room = open("unasked-silent", &[], cx);
    room.trust();
    room.start_new();
    let told = room.told_unasked().unwrap();
    assert!(
        told.contains("does not say what it does without asking you"),
        "{told}"
    );
    assert!(room.is_drawn_now(TOLD));
    room.run("say on");
    let known = KnownUnasked::new(&room.sessions.0);
    assert_eq!(known.read("acme", "fake").as_deref(), Some(""));
    assert_eq!(room.told_unasked(), None);
    // Its plugin says it by now.
    room.leave_anyway();
    room.declare(Some("Changes files."));
    room.start_new();
    assert!(room.is_drawn_now(TOLD));
}

/// The user knows what they made: one of a plugin is known as that one, and a program of their own is
/// not told of.
#[gpui::test]
fn one_that_the_user_made_is_known_as_what_it_is_made_from(cx: &mut TestAppContext) {
    let room = open("unasked-own", &[], cx);
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    let made_from = MadeFrom {
        plugin: "acme".into(),
        agent: "fake".into(),
    };
    let copy = OwnAgent {
        name: "Mine".into(),
        made_from: Some(made_from),
        ..OwnAgent::default()
    };
    let custom = OwnAgent {
        name: "Custom".into(),
        ..OwnAgent::default()
    };
    room.cx.update(|_, cx| {
        agents.update(cx, |it, cx| {
            let [copy, custom] = [copy, custom].map(|own| it.add_own(own, cx).unwrap());
            for key in [&copy, &custom] {
                assert_eq!(it.unasked_to_tell(key), None);
                it.read_told_unasked(key, cx);
            }
            assert!(it.unasked_to_tell(&copy).unwrap().contains("Mine"));
            assert_eq!(it.unasked_to_tell(&custom), None);
            it.has_told_unasked(&copy, cx);
            assert_eq!(it.unasked_to_tell(&copy), None);
            let custom = it.agent(&custom).unwrap().unasked_in_words();
            assert!(custom.starts_with("xmide does not know"), "{custom}");
        });
    });
    let known = KnownUnasked::new(&room.sessions.0);
    assert_eq!(known.read("acme", "fake").as_deref(), Some(""));
}
