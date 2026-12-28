//! A picture of the panel over the window (`agent_picture_large.rs`).

use gpui::{KeyDownEvent, KeyUpEvent, Keystroke};
use serde_json::json;
use xm_agents::{Content, EntryKind, Picture};
use xm_ssh::QuestionKind;

use super::pictures::{block, message, png};
use super::*;
use crate::agent_pictures::{Freed, Pictures};
use crate::picture::tests::head_of;
use crate::{CloseActiveTab, ProcessQuestion};

const OVER: &str = "agent-picture-over";
const LARGE: &str = "agent-picture-large";
const ASKS: &str = "agent-picture-large-asks";
const AT: &str = "agent-picture-large-at";
const FIRST: &str = "agent-picture-1-0";

/// The line that has the agent ask whether it may do something.
fn may_it(id: &str) -> String {
    let call = json!({"toolCallId": id, "title": format!("Run {id}")});
    format!("ask {call}")
}

/// A question over the window.
fn ask(id: u64, kind: QuestionKind, room: &mut Room) -> async_channel::Receiver<Option<String>> {
    let question = ProcessQuestion {
        id,
        process: id,
        title: "Cards: sh asks".into(),
        text: "1".into(),
        kind,
    };
    let answered = room.cx.cx.update(|cx| crate::ask_for_process(question, cx));
    room.cx.run_until_parked();
    answered
}

impl Room<'_> {
    /// Whether one is open, and the pixels of what was decoded for it.
    fn large(&mut self) -> Option<Option<[i32; 2]>> {
        self.settle_pictures();
        self.panel.read_with(self.cx, |it, _| {
            let shown = it.pictures.large.as_ref()?.shown.as_ref();
            Some(shown.map(|it| [it.size(0).width.0, it.size(0).height.0]))
        })
    }

    /// The picture of an entry.
    fn picture_of(&mut self, entry: usize) -> Picture {
        let picture = self.chat(|it| {
            let entries = it.session().unwrap().conversation().entries();
            let EntryKind::Message(message) = entries[entry].kind() else {
                panic!("it is no message");
            };
            message.content.iter().find_map(|it| match it {
                Content::Picture(it) => Some(it.clone()),
                _ => None,
            })
        });
        picture.flatten().unwrap()
    }

    /// Opens it, before anything else is done.
    fn open_now(&mut self, picture: &Picture) {
        self.panel.update_in(self.cx, |it, window, cx| {
            it.open_picture(picture, window, cx)
        });
    }

    /// Whether that is drawn, in the middle of the window: what is gone is still told, and does
    /// not go with that.
    fn is_in_middle_now(&mut self, name: &'static str) -> bool {
        let size = self.cx.update(|window, _| window.viewport_size());
        let mut middle = |more: f32| {
            let size = gpui::size(size.width + px(more), size.height);
            self.cx.simulate_resize(size);
            self.cx.run_until_parked();
            self.cx.debug_bounds(name).map(|it| it.center().x)
        };
        let (wider, now) = (middle(80.0), middle(0.0));
        wider.zip(now).is_some_and(|(it, now)| it - now == px(40.0))
    }

    fn is_in_prompt(&mut self) -> bool {
        self.cx.run_until_parked();
        let panel = self.panel.clone();
        self.cx
            .update(|window, cx| panel.read(cx).prompt.focus_handle(cx).is_focused(window))
    }

    fn escape(&mut self, is_down: bool) {
        let keystroke = Keystroke::parse("escape").unwrap();
        match is_down {
            true => self.cx.simulate_event(KeyDownEvent {
                keystroke,
                is_held: false,
            }),
            false => self.cx.simulate_event(KeyUpEvent { keystroke }),
        }
        self.cx.run_until_parked();
    }

    /// How many were worked on, and how many freed.
    fn worked(&mut self) -> (usize, usize) {
        self.settle_pictures();
        let begun = self.panel.read_with(self.cx, |it, _| it.pictures.begun);
        let freed = self.cx.update(|_, cx| cx.default_global::<Freed>().0);
        (begun, freed)
    }

    /// The button goes down and up there, as the `count`th of one click.
    fn click_as(&mut self, name: &'static str, count: usize) {
        self.cx.run_until_parked();
        let position = self.cx.debug_bounds(name).unwrap().center();
        self.cx.simulate_event(gpui::MouseDownEvent {
            position,
            click_count: count,
            ..Default::default()
        });
        self.cx.simulate_event(gpui::MouseUpEvent {
            position,
            click_count: count,
            ..Default::default()
        });
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn it_opens_over_the_window_and_the_keyboard_goes_back(cx: &mut TestAppContext) {
    let mut room = open_chat("large", &[], cx);
    room.show_pictures(&message(&png(4000, 1000)));
    assert!(room.is_in_prompt());
    let (_, freed) = room.worked();
    for (times, closes) in ["escape", "a click"].into_iter().enumerate() {
        room.click(FIRST);
        // As many pixels as it is drawn with, on a screen with two for each point.
        assert_eq!(room.large(), Some(Some([2272, 568])));
        // With its frame.
        assert_eq!(room.place(LARGE), [1138.0, 286.0]);
        assert_eq!(room.place(OVER), [1200.0, 900.0]);
        assert!(!room.is_in_prompt());
        // What is typed is for nothing under it.
        room.cx.simulate_input("x");
        room.cx.simulate_keystrokes("enter backspace");
        match closes {
            "escape" => {
                room.escape(true);
                // It is down still, and comes again.
                room.escape(true);
                assert!(room.large().is_some());
                room.escape(false);
            }
            _ => room.click(OVER),
        }
        assert_eq!(room.large(), None, "{closes}");
        assert!(room.is_in_prompt(), "{closes}");
        assert_eq!(room.written(), "");
        // What was decoded for it, and nothing else.
        assert_eq!(room.worked().1, freed + times + 1);
    }
    // One that goes up here went down elsewhere.
    room.click(FIRST);
    room.escape(false);
    assert!(room.large().is_some());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_double_click_opens_it_and_closes_it(cx: &mut TestAppContext) {
    let mut room = open_chat("large-double", &[], cx);
    room.show_pictures(&message(&png(2000, 2000)));
    room.click_as(FIRST, 1);
    room.click_as(OVER, 2);
    assert!(room.large().is_some());
    room.click_as(OVER, 1);
    assert!(room.large().is_none());
    room.click_as(FIRST, 2);
    assert!(room.large().is_none());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn the_rest_of_a_double_click_that_closes_it_is_for_nothing(cx: &mut TestAppContext) {
    let mut room = open_chat("large-rest", &[], cx);
    room.show_pictures(&message(&png(2000, 2000)));
    room.say_and_leave("hold");
    room.until(ChatState::Working);
    for under in ["agent-stop", "agent-leave"] {
        room.click(FIRST);
        // It is over that too.
        room.click_as(under, 1);
        assert!(room.large().is_none());
        room.click_as(under, 2);
        room.click_as(under, 3);
        assert_eq!(room.state(), Some(ChatState::Working), "{under}");
    }
    // The next click is for what is there, also if it is a double one.
    room.click_as("agent-stop", 1);
    room.until(ChatState::Ready);
    room.click_as(FIRST, 1);
    room.click_as(OVER, 2);
    assert!(room.large().is_some());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn close_tab_closes_it_and_not_the_tab_behind_it(cx: &mut TestAppContext) {
    let mut room = open_chat("large-tab", &[], cx);
    room.show_pictures(&message(&png(2000, 2000)));
    let file = room.folder.0.join("work/a.txt");
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.open_file(file, window, cx);
    });
    room.cx.run_until_parked();
    room.workspace
        .update_in(room.cx, |it, window, cx| it.focus_active_tab(window, cx));
    let tabs = |room: &mut Room| {
        let pane = room
            .workspace
            .read_with(room.cx, |it, _| it.area.pane.clone());
        pane.read_with(room.cx, |it, _| it.tab_count())
    };
    let before = tabs(&mut room);
    room.click(FIRST);
    room.cx.dispatch_action(CloseActiveTab);
    assert!(room.large().is_none());
    assert_eq!(tabs(&mut room), before);
    // The next one is for the tab.
    room.cx.dispatch_action(CloseActiveTab);
    room.cx.run_until_parked();
    assert_eq!(tabs(&mut room), before - 1);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn another_chat_asks_and_is_shown(cx: &mut TestAppContext) {
    let mut room = open_chat("large-several", &[], cx);
    room.show_pictures(&message(&png(2000, 2000)));
    let all = room.chats(2);
    room.click(FIRST);
    room.asks_in(&all[1]);
    assert!(room.large().is_some() && room.is_in_middle_now(ASKS));
    room.click(OVER);
    // With the window in front, or not.
    for is_behind in [false, true] {
        room.cx.update(|window, _| window.activate_window());
        room.click(FIRST);
        assert!(room.large().is_some());
        if is_behind {
            room.cx.deactivate_window();
        }
        room.show(1);
        assert!(room.large().is_none());
        room.show(0);
        assert!(room.large().is_none());
    }
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn it_is_never_over_a_question_of_xmide(cx: &mut TestAppContext) {
    let mut room = open_chat("large-over", &[], cx);
    room.show_pictures(&message(&png(2000, 2000)));
    for (id, kind) in [(1, QuestionKind::Secret), (2, QuestionKind::YesOrNo)] {
        room.cx.update(|window, _| window.activate_window());
        room.click(FIRST);
        assert!(room.large().is_some());
        match kind {
            // The window is not in front.
            QuestionKind::Secret => room.cx.deactivate_window(),
            // What is typed for nothing is not as if they wrote.
            _ => room.cx.simulate_input("x"),
        }
        let answered = ask(id, kind, &mut room);
        assert!(room.large().is_none(), "{kind:?}");
        room.cx.update(|window, _| window.activate_window());
        room.cx.simulate_keystrokes("escape");
        room.cx.run_until_parked();
        assert_eq!(answered.try_recv(), Ok(None));
    }
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn it_is_decoded_only_for_more_than_there_is(cx: &mut TestAppContext) {
    let mut room = open_chat("large-size", &[], cx);
    room.show_pictures(&message(&png(40, 20)));
    let before = room.worked();
    room.click(FIRST);
    // The small one is all of it.
    assert_eq!((room.large(), room.worked()), (Some(None), before));
    assert_eq!(room.place(LARGE), [42.0, 22.0]);
    room.click(OVER);
    assert_eq!(room.worked(), before);

    room.show_pictures(&message(&png(4000, 1000)));
    let (begun, freed) = room.worked();
    room.click("agent-picture-3-0");
    assert!(room.large().is_some());
    assert_eq!(room.worked(), (begun + 1, freed));
    // For a smaller window it is there already.
    room.cx.simulate_resize(gpui::size(px(700.0), px(900.0)));
    assert_eq!(room.large(), Some(Some([2272, 568])));
    assert_eq!(room.worked(), (begun + 1, freed));
    // Of all the sizes until the window is larger, the first may be begun, and the last is.
    for width in 0..=100 {
        let width = px(1300.0 + 5.0 * width as f32);
        room.cx.simulate_resize(gpui::size(width, px(900.0)));
    }
    assert_eq!(room.large(), Some(Some([3472, 868])));
    let (now, freed_now) = room.worked();
    let times = now - begun - 1;
    assert!((1..=2).contains(&times), "{times}");
    assert_eq!(freed_now, freed + times);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn it_is_enough_with_a_pixel_less_on_a_side(cx: &mut TestAppContext) {
    let mut room = open_chat("large-pixel", &[], cx);
    room.show_pictures(&message(&png(3001, 1000)));
    let (begun, freed) = room.worked();
    room.click(FIRST);
    // It is drawn with a part of the 758th.
    assert_eq!(room.large(), Some(Some([2272, 757])));
    assert_eq!(room.worked(), (begun + 1, freed));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn two_very_large_ones_come_one_after_the_other(cx: &mut TestAppContext) {
    let mut room = open_chat("large-two", &[], cx);
    // As many pixels as one can have.
    let both = message(&png(8000, 4000)) + "say and\n" + &message(&png(4000, 8000));
    room.show_pictures(&both);
    let before = room.worked();
    // The first is closed before it is there.
    room.click(FIRST);
    room.click_as(OVER, 1);
    room.click("agent-picture-1-2");
    assert_eq!(room.large(), Some(Some([772, 1544])));
    assert_eq!(room.place(LARGE), [388.0, 774.0]);
    room.click(OVER);
    let (begun, freed) = room.worked();
    assert!(begun <= before.0 + 2);
    // One that nobody drew takes nothing of the windows.
    assert!((1..=2).contains(&(freed - before.1)));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_the_agent_asks_meanwhile_is_said_and_not_answered(cx: &mut TestAppContext) {
    let mut room = open_chat("large-asks", &[], cx);
    let mut picture = png(2000, 2000);
    picture["uri"] = "https://example.com/a.png".into();
    room.show_pictures(&message(&picture));
    room.click(FIRST);
    assert!(room.large().is_some() && room.cx.debug_bounds(ASKS).is_none());
    assert!(room.is_in_middle_now(AT));
    room.say_and_leave(&may_it("a"));
    room.until_chat("the question", |it| it.asked().len() == 1);
    room.cx
        .executor()
        .advance_clock(Duration::from_millis(5000));
    // It is there still, with the word of it.
    assert!(room.large().is_some());
    let (asks, large) = (room.cx.debug_bounds(ASKS), room.cx.debug_bounds(LARGE));
    assert!(asks.unwrap().top() > large.unwrap().bottom());
    // It has the room of what is least.
    assert!(room.is_in_middle_now(ASKS) && !room.is_in_middle_now(AT));
    room.cx.simulate_keystrokes("down enter");
    room.escape(true);
    room.escape(false);
    assert!(room.large().is_none());
    // It is seen from now on: what comes at once is not for it.
    let can = |room: &mut Room| room.panel.read_with(room.cx, |it, cx| it.can_answer(cx));
    assert_eq!(room.chat(|it| it.asked().len()), Some(1));
    assert!(!can(&mut room) && room.is_in_prompt());
    room.cx.executor().advance_clock(Duration::from_millis(500));
    assert!(can(&mut room));

    // With the keyboard in it, and gone when the picture is closed.
    room.cx.dispatch_action(ShowAgents);
    room.click(FIRST);
    assert!(room.large().is_some());
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.stop(cx));
    room.until_chat("the end of it", |it| it.asked().is_empty());
    room.click(OVER);
    assert!(room.large().is_none() && room.is_in_prompt());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn escape_does_not_leave_the_subagent_that_is_read(cx: &mut TestAppContext) {
    let mut room = open_chat("large-subagent", &[], cx);
    let started = json!({"sessionUpdate": "subagent_update", "sessionId": "child",
        "title": "Looks", "state": {"state": "running"}});
    let said = message(&png(400, 200)).replacen("update ", "in child ", 1);
    room.show_pictures(&format!("in fake-1 {started}\n{said}"));
    room.panel.update_in(room.cx, |it, window, cx| {
        let key = it.rows(cx)[0].key;
        it.go_to_session(key, window, cx);
    });
    room.settle_pictures();
    let is_reading = |room: &mut Room| room.panel.read_with(room.cx, |it, _| it.is_reading());
    room.click("agent-picture-0-0");
    assert!(room.large().is_some());
    room.escape(true);
    room.escape(true);
    room.escape(false);
    assert!(room.large().is_none() && is_reading(&mut room));
    // It is of the subagent, and goes when that is left.
    room.click("agent-picture-0-0");
    assert!(room.large().is_some());
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.open_subagent(None, cx));
    assert!(room.large().is_none() && !is_reading(&mut room));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn it_goes_with_its_chat_and_when_something_else_has_the_keyboard(cx: &mut TestAppContext) {
    let mut room = open_chat("large-ends", &[], cx);
    room.show_pictures(&message(&png(2000, 2000)));
    room.click(FIRST);
    // Not with another window in front.
    room.cx.update(|window, _| window.activate_window());
    room.cx.run_until_parked();
    room.cx.deactivate_window();
    assert!(room.large().is_some());
    room.cx.update(|window, _| window.activate_window());
    assert!(room.large().is_some());
    // A question over the window is seen, and the keyboard is in the panel after it.
    let answered = ask(1, QuestionKind::Secret, &mut room);
    assert!(room.large().is_none());
    let shown = room
        .workspace
        .read_with(room.cx, |it, _| it.ssh_question_shown());
    assert!(shown.is_some());
    room.cx.simulate_keystrokes("escape");
    room.cx.run_until_parked();
    assert_eq!(answered.try_recv(), Ok(None));
    let panel = room.panel.clone();
    let is_here = |window: &mut Window, cx: &mut App| {
        let focus = panel.read(cx).focus_handle.clone();
        focus.contains_focused(window, cx)
    };
    assert!(room.cx.update(is_here));
    room.cx.dispatch_action(ShowAgents);
    assert!(room.is_in_prompt());

    // Nor does it wait where it is not seen.
    room.click(FIRST);
    assert!(room.large().is_some());
    let select = |room: &mut Room, id: &'static str| {
        room.workspace
            .update(room.cx, |it, cx| it.select_secondary_panel(&id.into(), cx));
    };
    select(&mut room, OutlinePanel::ID);
    assert!(room.large().is_none());
    select(&mut room, AgentsPanel::ID);

    // The end of the agent leaves what it said, and the picture.
    room.click(FIRST);
    room.say_and_leave("exit");
    room.until(ChatState::Over);
    assert!(room.large().is_some());
    let (_, freed) = room.worked();
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.leave(cx));
    assert!(room.large().is_none());
    assert_eq!(room.decoded(), (0, 0));
    // The small one, and the large one.
    assert_eq!(room.worked().1, freed + 2);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn it_is_over_the_window_that_the_panel_is_in(cx: &mut TestAppContext) {
    let mut room = open_chat("large-window", &[], cx);
    room.show_pictures(&message(&png(2000, 2000)));
    room.click(FIRST);
    assert!(room.large().is_some());
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.pop_out_dock(PanelDock::Secondary, window, cx);
    });
    // It does not come along.
    assert!(room.large().is_none());
    let own = room
        .workspace
        .read_with(room.cx, |it, _| it.dock_window(PanelDock::Secondary));
    let mut own = gpui::VisualTestContext::from_window(own.unwrap(), room.cx);
    own.simulate_resize(gpui::size(px(400.0), px(600.0)));
    own.run_until_parked();
    let at = own.debug_bounds(FIRST).unwrap().center();
    own.simulate_click(at, Modifiers::default());
    assert!(room.large().is_some());
    let over = own.debug_bounds(OVER).unwrap();
    assert_eq!(
        over,
        gpui::Bounds::new(
            gpui::point(px(0.0), px(0.0)),
            gpui::size(px(400.0), px(600.0))
        )
    );
    own.simulate_click(over.center(), Modifiers::default());
    assert!(room.large().is_none());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn those_of_the_user_open_too(cx: &mut TestAppContext) {
    let mut room = open_chat("large-user", &["--pictures"], cx);
    let mine = |width| Picture {
        data: std::sync::Arc::new(crate::picture::tests::encoded(
            [width, width],
            image::ImageFormat::Png,
        )),
        is_too_large: false,
        uri: Some("https://example.com/\u{202e}a.png".into()),
    };
    // One that is in the box.
    room.panel.update(room.cx, |it, cx| {
        it.attached.put_back([mine(900).into()]);
        cx.notify();
    });
    room.settle_pictures();
    room.click("agent-attached-0");
    assert!(room.large().is_some());
    assert_eq!(room.place(LARGE)[0], 774.0);
    // Where it is said to be is not a title: it is under it, and in no more than its room.
    let mut bounds = |name| room.cx.debug_bounds(name).unwrap();
    assert!(bounds(AT).top() > bounds(LARGE).bottom());
    room.click(OVER);
    // And one that was sent.
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    let content = vec![Content::Picture(mine(300))];
    let sent = chat.update(room.cx, |it, cx| it.send(content, cx));
    room.cx.run_until_parked();
    drop(sent);
    room.until(ChatState::Ready);
    room.settle_pictures();
    room.click("agent-picture-0-0");
    assert!(room.large().is_some());
    assert_eq!(room.place(LARGE), [302.0, 302.0]);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_is_decoded_for_one_is_not_shown_as_another(cx: &mut TestAppContext) {
    let mut room = open_chat("large-other", &[], cx);
    room.show_pictures(&message(&png(3000, 3000)));
    room.show_pictures(&message(&png(2000, 2000)));
    let [one, other] = [1, 3].map(|it| room.picture_of(it));
    let (begun, freed) = room.worked();
    room.open_now(&one);
    // That one is worked on now.
    room.open_now(&other);
    assert_eq!(room.large(), Some(Some([1544, 1544])));
    assert_eq!(room.worked(), (begun + 2, freed));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn one_that_cannot_be_decoded_closes_and_it_is_said_in_its_place(cx: &mut TestAppContext) {
    let mut room = open_chat("large-broken", &[], cx);
    // Its head is right, and there is nothing after it.
    room.show_pictures(&message(&block(&head_of([300, 150]))));
    let picture = room.picture_of(1);
    room.panel.update(room.cx, |it, cx| {
        it.pictures = Pictures::default();
        it.messages.measure_row((1, 0));
        cx.notify();
    });
    let is_read = |room: &mut Room| {
        let whys = |it: &AgentsPanel| it.pictures.is_read() && it.pictures.whys().is_empty();
        room.panel.read_with(room.cx, |it, _| whys(it))
    };
    while !is_read(&mut room) {
        assert!(room.cx.executor().tick(), "its size is not read");
    }
    room.open_now(&picture);
    assert!(
        room.panel
            .read_with(room.cx, |it, _| it.pictures.large.is_some())
    );
    assert!(room.large().is_none() && room.is_in_prompt());
    assert!(room.cx.debug_bounds("agent-picture-1-0-said").is_some());
    remove_machine(&room.folder.0);
}
