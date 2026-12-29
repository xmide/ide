//! The pictures of the user that go with a prompt (`agent_prompt_pictures.rs`). The clipboard is
//! that of the test.

use base64::{Engine, prelude::BASE64_STANDARD};
use gpui::{ClipboardEntry, ClipboardItem, FileDropEvent, Image};
use image::ImageFormat;
use serde_json::json;
use xm_agents::{Asked, Content, EntryKind, Picture};
use xm_editor::Paste;

use super::*;
use crate::agent_picture_files::Given;
use crate::agent_prompt_pictures::picture_in;
use crate::picture::tests::encoded;

const HALF_SECOND: Duration = Duration::from_millis(500);
const WORK: &str = "ask {\"toolCallId\": \"t\", \"title\": \"Run it\"}";
const NONE: [Vec<u32>; 2] = [Vec::new(), Vec::new()];
const TAKES: &str = "--pictures";

fn png(width: u32) -> Vec<u8> {
    let data = encoded([width, 20], ImageFormat::Png);
    BASE64_STANDARD.decode(data).unwrap()
}

/// How wide it is.
fn width_of(it: &Picture) -> u32 {
    crate::picture::size_of(&it.data).unwrap()[0]
}

impl Room<'_> {
    fn copied(&mut self, bytes: Vec<u8>) {
        let image = Image::from_bytes(gpui::ImageFormat::Png, bytes);
        self.cx.write_to_clipboard(ClipboardItem::new_image(&image));
    }

    pub(super) fn paste_png(&mut self, width: u32) {
        self.copied(png(width));
        self.cx.dispatch_action(Paste);
        self.cx.run_until_parked();
    }

    /// How wide those are that go with what is written, and those of what waits.
    pub(super) fn widths(&mut self) -> [Vec<u32>; 2] {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, _| {
            let waiting = it.waiting.message.iter().flat_map(|it| &it.pictures);
            let all = [
                it.attached.made.iter().collect(),
                waiting.collect::<Vec<_>>(),
            ];
            all.map(|it| it.iter().map(|it| width_of(&it.picture)).collect())
        })
    }

    /// The texts of each prompt that was sent, and how wide its pictures are.
    fn all_sent(&mut self) -> Vec<(Vec<String>, Vec<u32>)> {
        let sent = self.chat(|it| {
            let entries = it.session().unwrap().conversation().entries().iter();
            let sent = entries.filter_map(|it| match it.kind() {
                EntryKind::Message(it) if it.sent => Some(&it.content),
                _ => None,
            });
            let sent = sent.map(|it| {
                let texts = it.iter().filter_map(|it| match it {
                    Content::Text(it) => Some(it.clone()),
                    _ => None,
                });
                let pictures = it.iter().filter_map(|it| match it {
                    Content::Picture(it) => Some(width_of(it)),
                    _ => None,
                });
                (texts.collect(), pictures.collect())
            });
            sent.collect()
        });
        sent.unwrap()
    }

    fn until_sent(&mut self, count: usize) {
        let panel = self.panel.clone();
        wait_until(&self.workspace, "the prompts", self.cx, &|cx| {
            let chat = panel.read_with(cx, |it, _| it.chat.clone());
            chat.read_with(cx, |it, _| {
                let chat = it.chat().unwrap();
                let entries = chat.session().unwrap().conversation().entries().iter();
                let sent = |it: &&xm_agents::Entry| match it.kind() {
                    EntryKind::Message(it) => it.sent,
                    _ => false,
                };
                entries.filter(sent).count() == count && chat.state() == ChatState::Ready
            })
        });
        self.let_pass(HALF_SECOND);
    }

    fn work_on(&mut self, script: &str) {
        let chat = self.panel.read_with(self.cx, |it, _| it.chat.clone());
        let content = vec![Content::Text(script.into())];
        let sent = chat.update(self.cx, |it, cx| it.send(content, cx));
        self.cx.run_until_parked();
        drop(sent);
        let panel = self.panel.clone();
        wait_until(&self.workspace, "what is asked", self.cx, &|cx| {
            let chat = panel.read_with(cx, |it, _| it.chat.clone());
            chat.read_with(cx, |it, _| it.chat().unwrap().waiting() == 1)
        });
    }

    fn end_work(&mut self) {
        self.panel.update(self.cx, |it, cx| {
            it.chat.update(cx, |it, cx| {
                let id = it.chat().unwrap().asked()[0].id;
                it.answer(id, 0, cx);
            });
        });
    }

    fn why_not_added(&mut self) -> Option<String> {
        let problem = |it: &AgentsPanel| it.attached.problem.as_ref().map(ToString::to_string);
        self.panel.read_with(self.cx, |it, _| problem(it))
    }

    /// All that is said of why something does not go.
    fn said_of_pictures(&mut self) -> Vec<String> {
        self.cx.run_until_parked();
        self.panel.update(self.cx, |it, cx| {
            let of_pictures = it.said_of_pictures(cx).map(Into::into);
            let all = [it.unsaved_shown(cx).1, of_pictures];
            all.into_iter().flatten().collect()
        })
    }

    fn key(&mut self, key: &str) {
        self.cx.simulate_keystrokes(key);
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        self.cx.simulate_event(gpui::KeyUpEvent { keystroke });
        self.cx.run_until_parked();
    }
}

fn one(text: &str, widths: &[u32]) -> (Vec<String>, Vec<u32>) {
    let texts = (!text.is_empty()).then(|| text.to_owned());
    (texts.into_iter().collect(), widths.to_vec())
}

#[gpui::test]
fn a_pasted_picture_goes_once_with_the_text_or_alone(cx: &mut TestAppContext) {
    let mut room = open_chat("attached-goes", &[TAKES], cx);
    room.cx.simulate_input("say hello");
    room.paste_png(40);
    room.paste_png(30);
    assert_eq!(room.widths(), [vec![40, 30], vec![]]);
    assert_eq!(room.written(), "say hello");
    room.let_pass(HALF_SECOND);
    let place = |room: &mut Room, name| {
        let size = room.cx.debug_bounds(name).unwrap().size;
        [size.width, size.height].map(|it| f32::from(it).round())
    };
    assert_eq!(place(&mut room, "agent-attached-0"), [96.0, 48.0]);
    assert_eq!(place(&mut room, "agent-attached-1"), [72.0, 48.0]);
    room.key("enter");
    room.until_sent(1);
    assert_eq!(room.all_sent(), [one("say hello", &[40, 30])]);
    assert_eq!((room.widths(), room.written()), (NONE, String::new()));
    // It is in what the user said.
    assert_eq!(place(&mut room, "agent-picture-0-1"), [42.0, 21.0]);
    let left = |room: &mut Room, name| room.cx.debug_bounds(name).unwrap().left();
    let answer = left(&mut room, "agent-message-1-0");
    assert_eq!(left(&mut room, "agent-picture-0-1"), answer + px(24.0));

    // Nothing of nothing, and then one without a text.
    room.key("enter");
    room.paste_png(50);
    room.click("agent-send");
    room.until_sent(2);
    room.key("enter");
    room.let_pass(HALF_SECOND);
    assert_eq!(room.all_sent()[1..], [one("", &[50])]);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn text_is_pasted_as_ever(cx: &mut TestAppContext) {
    let mut room = open_chat("attached-text", &[TAKES], cx);
    room.cx
        .write_to_clipboard(ClipboardItem::new_string("some".into()));
    room.cx.dispatch_action(Paste);
    assert_eq!(room.written(), "some");
    assert_eq!(room.widths(), NONE);
    // Both, as from a page. It can be that the text is empty.
    let image = || ClipboardEntry::from(Image::from_bytes(gpui::ImageFormat::Png, png(40)));
    let with = |text: &str| picture_in(&[image(), text.to_owned().into()]);
    assert_eq!((with("text"), with("")), (None, Some(png(40))));
    assert_eq!(picture_in(&["text".to_owned().into()]), None);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_cannot_go_is_said_and_the_text_stays(cx: &mut TestAppContext) {
    let mut room = open_chat("attached-not", &[TAKES], cx);
    room.cx.simulate_input("mine");
    room.copied(b"<svg/>".to_vec());
    room.cx.dispatch_action(Paste);
    room.cx.run_until_parked();
    let why = "A picture was not added: it is not a PNG, JPEG, GIF or WebP.";
    assert_eq!(room.why_not_added().as_deref(), Some(why));
    for width in 20..30 {
        room.paste_png(width);
    }
    assert_eq!(room.why_not_added(), None);
    room.paste_png(30);
    let why = "A picture was not added: 10 go with a message at most.";
    assert_eq!(room.why_not_added().as_deref(), Some(why));
    assert_eq!(room.widths()[0], (20..30).collect::<Vec<_>>());
    // Nor many that are large.
    room.panel.update(room.cx, |it, _| {
        let large = Picture::new("x".repeat(20 * 1024 * 1024));
        it.attached.made = vec![large.into()];
    });
    room.paste_png(30);
    let why = "A picture was not added: the pictures are too large together.";
    assert_eq!(room.why_not_added().as_deref(), Some(why));
    assert_eq!(room.written(), "mine");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn an_agent_that_takes_none_is_sent_none(cx: &mut TestAppContext) {
    let mut room = open_chat("attached-none", &[], cx);
    room.cx.simulate_input("say hello");
    room.paste_png(40);
    assert_eq!(room.widths(), NONE);
    let not_added = "Not added: The fake takes no pictures.";
    assert_eq!(room.said_of_pictures(), [not_added]);
    // One that was there when it was started.
    let picture = Picture::new(encoded([40, 20], ImageFormat::Png));
    room.panel.update(room.cx, |it, cx| {
        it.attached.made.push(picture.into());
        cx.notify();
    });
    // One thing is said, of what the user just did.
    assert_eq!(room.said_of_pictures(), [not_added]);
    room.key("enter");
    let why = "Not sent: The fake takes no pictures. Remove them to send.";
    assert_eq!(room.said_of_pictures(), [why]);
    assert_eq!(
        (room.all_sent().len(), room.written()),
        (0, "say hello".into())
    );
    room.paste_png(40);
    assert_eq!(room.said_of_pictures(), [not_added]);
    room.click("agent-attached-remove-0");
    assert!(room.said_of_pictures().is_empty());
    room.key("enter");
    room.until_sent(1);
    assert_eq!(room.all_sent(), [one("say hello", &[])]);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn pictures_wait_with_a_message_and_come_back_with_it(cx: &mut TestAppContext) {
    let mut room = open_chat("attached-waits", &[TAKES], cx);
    room.work_on(WORK);
    room.paste_png(40);
    room.key("enter");
    assert_eq!(room.widths(), [vec![], vec![40]]);
    assert!(room.cx.debug_bounds("agent-waiting-pictures").is_some());
    // What comes later is after it, and all that is there counts.
    room.cx.simulate_input("say two");
    room.paste_png(30);
    room.key("enter");
    assert_eq!(room.widths(), [vec![], vec![40, 30]]);
    room.paste_png(50);
    room.click("agent-waiting-edit");
    assert_eq!(
        (room.widths()[0].clone(), room.written()),
        (vec![40, 30, 50], "say two".into())
    );
    room.let_pass(HALF_SECOND);
    room.key("enter");
    room.end_work();
    room.until_sent(2);
    room.let_pass(HALF_SECOND * 4);
    assert_eq!(room.all_sent()[1..], [one("say two", &[40, 30, 50])]);
    assert_eq!(room.widths(), NONE);

    // In the box again after Stop, and there when the chat is left: another gets it only when
    // the user sends it.
    room.work_on(WORK);
    room.paste_png(40);
    room.key("enter");
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, AgentChat::stop);
    assert_eq!(room.widths(), [vec![40], vec![]]);
    room.until(ChatState::Ready);
    room.click("agent-leave");
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room.let_pass(HALF_SECOND * 4);
    assert_eq!(
        (room.widths(), room.all_sent().len()),
        ([vec![40], vec![]], 0)
    );

    // A command goes alone, but with its picture.
    room.cx.simulate_input("/say");
    room.key("enter");
    room.until_sent(1);
    assert_eq!(room.all_sent(), [one("/say", &[40])]);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn one_is_removed_with_its_cross_or_with_backspace(cx: &mut TestAppContext) {
    let mut room = open_chat("attached-removed", &[TAKES], cx);
    for width in [30, 40, 50] {
        room.paste_png(width);
    }
    room.click("agent-attached-remove-0");
    assert_eq!(room.widths()[0], [40, 50]);
    // The box has the keyboard. What removes the text, held or once too often, is not for them.
    room.cx.simulate_input("ab");
    room.cx.simulate_keystrokes("backspace backspace backspace");
    room.let_pass(HALF_SECOND * 2);
    room.key("backspace");
    assert_eq!((room.written(), room.widths()[0].len()), (String::new(), 2));
    room.key("backspace");
    assert_eq!(room.widths()[0].len(), 2);
    room.let_pass(HALF_SECOND * 2);
    room.key("backspace");
    assert_eq!(room.widths()[0], [40]);
    // After a letter, or over what is selected, it is for the text.
    room.cx.simulate_input("a");
    room.let_pass(HALF_SECOND * 2);
    room.key("backspace");
    room.cx.simulate_input("a");
    room.let_pass(HALF_SECOND * 2);
    room.cx.simulate_keystrokes("shift-left");
    room.key("backspace");
    assert_eq!((room.written(), room.widths()[0].len()), (String::new(), 1));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_prompt_goes_with_a_picture_that_is_still_read(cx: &mut TestAppContext) {
    let mut room = open_chat("attached-reading", &[TAKES], cx);
    room.cx.simulate_input("say hello");
    room.panel.update_in(room.cx, |it, window, cx| {
        it.attach(vec![Given::Copied(png(40))], cx);
        it.attach(vec![Given::Copied(png(30))], cx);
        assert!(it.attached.is_reading());
        // Not without it.
        it.send(window, cx);
        it.look_before_sending(None, window, cx);
    });
    room.cx.run_until_parked();
    assert_eq!(
        (room.all_sent().len(), room.widths()[0].clone()),
        (0, vec![40, 30])
    );
    room.key("enter");
    room.until_sent(1);
    assert_eq!(room.all_sent(), [one("say hello", &[40, 30])]);

    // Nor does the text wait without it.
    room.work_on(WORK);
    room.cx.simulate_input("say two");
    room.panel.update_in(room.cx, |it, window, cx| {
        it.attach(vec![Given::Copied(png(40))], cx);
        it.send(window, cx);
        assert!(it.waiting.message.is_none());
    });
    assert_eq!(room.widths(), [vec![40], vec![]]);
    room.key("enter");
    assert_eq!(room.widths(), [vec![], vec![40]]);
    // What waits counts with the others.
    for width in 20..30 {
        room.paste_png(width);
    }
    assert_eq!(room.widths()[0], (20..29).collect::<Vec<_>>());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn one_comes_back_with_a_prompt_that_was_refused(cx: &mut TestAppContext) {
    let mut room = open_chat("attached-refused", &[TAKES], cx);
    let picture = Picture::new(encoded([40, 20], ImageFormat::Png));
    let unsent = |room: &mut Room, text: &str| {
        let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
        chat.update(room.cx, |it, cx| {
            it.unsent = Some((text.into(), vec![picture.clone()]));
            cx.notify();
        });
        room.cx.run_until_parked();
    };
    room.paste_png(30);
    unsent(&mut room, "");
    assert_eq!(room.widths()[0], [40, 30]);
    // Once.
    unsent(&mut room, "");
    unsent(&mut room, "say hello");
    assert_eq!(
        (room.widths()[0].clone(), room.written()),
        (vec![40, 30], "say hello".into())
    );
    // Also with a text that is there already.
    room.panel.update(room.cx, |it, _| it.attached.made.clear());
    unsent(&mut room, "say");
    assert_eq!(
        (room.widths()[0].clone(), room.written()),
        (vec![40], "say hello".into())
    );
    // An Enter for what is there does not send both.
    unsent(&mut room, "First");
    room.key("enter");
    assert_eq!(room.written(), "First\n\nsay hello");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn all_is_in_the_box_again_when_the_quota_is_used_up(cx: &mut TestAppContext) {
    let mut room = open_chat("attached-quota", &[TAKES], cx);
    // The agent can refuse it before it is out of the box here.
    room.paste_png(40);
    room.cx.simulate_input("exceed null");
    room.key("enter");
    let refused = |room: &mut Room| {
        room.until_chat("the refusal", |it| {
            matches!(it.session().unwrap().last_answer(), Some(Err(_)))
        });
        room.cx.run_until_parked();
    };
    refused(&mut room);
    assert_eq!(room.written(), "exceed null");
    assert_eq!(room.widths(), [vec![40], vec![]]);
    room.key("cmd-a");
    room.key("backspace");

    // What it is refused for is said once a subagent has its answer, which the agent says too.
    let update = json!({"sessionUpdate": "subagent_update", "sessionId": "s", "title": "A"});
    room.say(&format!("in fake-1 {update}"));
    let ask = json!({"sessionId": "s", "toolCallId": "t", "title": "Run it"});
    let says = r#"{"outcome":{"outcome":"selected","optionId":"allow-once"}}"#;
    let prompt = format!("ask {ask}\nexceed {}", json!({"message": says}));
    room.panel.update(room.cx, |it, cx| {
        let document = it.prompt.read(cx).document().clone();
        document.update(cx, |it, cx| it.reload(&prompt, cx));
    });
    room.let_pass(HALF_SECOND);
    room.key("enter");
    room.until_chat("what is asked", |it| it.waiting() == 1);
    room.paste_png(30);
    room.cx.simulate_input("This waits");
    room.key("enter");
    assert_eq!(room.widths(), [vec![], vec![30]]);
    room.paste_png(20);
    room.cx.simulate_input("A dra");
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| {
        let Some(Asked::Permission(asked)) = it.chat().unwrap().asked_first() else {
            panic!("It asks nothing");
        };
        let id = asked.id;
        it.answer(id, 0, cx);
    });
    refused(&mut room);
    // The keyboard stays where it was, and Enter was for the draft.
    room.cx.simulate_input("ft");
    room.key("enter");
    let all = format!("{prompt}\n\nThis waits\n\nA draft");
    assert_eq!(room.written(), all);
    assert_eq!(room.widths(), [vec![40, 30, 20], vec![]]);
    assert_eq!(room.all_sent().len(), 3);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn one_that_is_removed_while_files_are_looked_at_does_not_go(cx: &mut TestAppContext) {
    let mut room = open_chat("attached-late", &[TAKES], cx);
    crate::tests::use_slow_files(&room.workspace, &[], room.cx);
    let at_once = |room: &mut Room, text: &str| {
        room.paste_png(40);
        room.paste_png(30);
        // One that opens the files it names.
        room.cx.simulate_input(text);
        room.panel.update_in(room.cx, |it, window, cx| {
            it.files.names = vec!["a.txt".into()];
            it.look_before_sending(None, window, cx);
            assert!(it.is_looking_or_asking());
            it.attached.made.remove(0);
        });
        room.let_pass(HALF_SECOND * 2);
    };
    at_once(&mut room, "say hello");
    room.until_sent(1);
    assert_eq!(room.all_sent(), [one("say hello", &[30])]);
    assert_eq!(room.widths(), NONE);
    remove_machine(&room.folder.0);
}

impl Room<'_> {
    /// Makes a file in the folder of the test, where no agent works.
    fn file(&self, name: &str, has: &[u8]) -> PathBuf {
        let path = self.folder.0.join(name);
        std::fs::write(&path, has).unwrap();
        path
    }

    fn drop_files(&mut self, paths: Vec<PathBuf>) {
        self.panel.update_in(self.cx, |it, window, cx| {
            it.dropped(paths, window, cx);
        });
        self.cx.run_until_parked();
    }

    fn has_box_the_keyboard(&mut self) -> bool {
        self.panel.update_in(self.cx, |it, window, cx| {
            it.prompt.focus_handle(cx).is_focused(window)
        })
    }

    /// Something of the system that is dragged over the window: nothing of a file can be in it
    /// here.
    fn over(&mut self, event: FileDropEvent) -> u64 {
        self.cx.simulate_event(event);
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, _| it.pictures.drawn())
    }
}

#[gpui::test]
fn files_go_as_pasted_ones_and_one_line_says_what_was_not_added(cx: &mut TestAppContext) {
    let mut room = open_chat("attached-files", &[TAKES], cx);
    // By what is in them, and in their order.
    let first = room.file("first.txt", &png(40));
    let second = room.file("second.png", &png(30));
    room.panel
        .update_in(room.cx, |it, window, _| window.focus(&it.focus_handle));
    room.drop_files(vec![first.clone(), second]);
    assert_eq!(room.widths()[0], [40, 30]);
    assert_eq!(room.why_not_added(), None);
    assert!(room.has_box_the_keyboard());

    let text = room.file("notes.png", b"some notes");
    room.drop_files(vec![text.clone()]);
    let why = "notes.png was not added: it is not a PNG, JPEG, GIF or WebP.";
    assert_eq!(room.why_not_added().as_deref(), Some(why));
    let folder = room.folder.0.join("work");
    room.drop_files(vec![folder, text.clone(), first.clone(), text]);
    let why = "3 were not added. The first is work: it is a folder, not a file.";
    assert_eq!(room.why_not_added().as_deref(), Some(why));
    assert_eq!(room.widths()[0], [40, 30, 40]);
    // Said only of what was dropped last.
    room.drop_files(vec![first.clone()]);
    assert_eq!(room.why_not_added(), None);
    // Those that do not go take the place of none.
    room.drop_files(vec![first; 12]);
    let why = "6 were not added. The first is first.txt: 10 go with a message at most.";
    assert_eq!(room.why_not_added().as_deref(), Some(why));
    room.cx.simulate_input("say hello");
    room.key("enter");
    room.until_sent(1);
    let widths = [&[40, 30][..], &[40; 8]].concat();
    assert_eq!(room.all_sent(), [one("say hello", &widths)]);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_is_dragged_over_the_chat_is_told_that_it_can_go(cx: &mut TestAppContext) {
    let mut room = open_chat("attached-over", &[TAKES], cx);
    room.cx.run_until_parked();
    let says = "agent-drop-says";
    assert!(room.cx.debug_bounds(says).is_none());
    let position = room.cx.debug_bounds("agent-messages").unwrap().center();
    let aside = gpui::point(px(300.0), px(300.0));
    let paths = gpui::ExternalPaths::default();
    room.over(FileDropEvent::Entered {
        position: aside,
        paths,
    });
    assert!(room.cx.debug_bounds(says).is_none());
    let drawn = room.over(FileDropEvent::Pending { position });
    assert!(room.cx.debug_bounds(says).is_some());
    // When it leaves the window that is seen.
    assert!(room.over(FileDropEvent::Exited) > drawn);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_file_is_dragged_from_the_explorer(cx: &mut TestAppContext) {
    let mut room = open_chat("attached-explorer", &[TAKES], cx);
    let drag = |room: &mut Room, to| {
        room.cx.run_until_parked();
        let to = room.cx.debug_bounds(to).unwrap().center();
        // The only file.
        crate::tests::drag_explorer_row(0, to, room.cx);
        room.cx.run_until_parked();
    };
    drag(&mut room, "agent-messages");
    let why = "a.txt was not added: it is not a PNG, JPEG, GIF or WebP.";
    assert_eq!(room.why_not_added().as_deref(), Some(why));
    std::fs::write(room.work().join("a.txt"), png(40)).unwrap();
    drag(&mut room, "agent-prompt");
    assert_eq!(
        (room.widths()[0].clone(), room.why_not_added()),
        (vec![40], None)
    );

    // Of another machine it is not looked for here.
    crate::tests::use_files_elsewhere(&room.workspace, room.cx);
    drag(&mut room, "agent-prompt");
    let why = "Not added: it is on another machine.";
    assert_eq!(room.why_not_added().as_deref(), Some(why));
    assert_eq!(room.widths()[0], [40]);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn files_do_not_go_to_an_agent_that_takes_none(cx: &mut TestAppContext) {
    let mut room = open_chat("attached-where", &[], cx);
    let file = room.file("one.png", &png(40));
    room.drop_files(vec![file.clone()]);
    let why = "Not added: The fake takes no pictures.";
    assert_eq!(room.why_not_added().as_deref(), Some(why));
    assert_eq!(room.widths(), NONE);
    // No dialog is shown for that: the test would end.
    let forget = |room: &mut Room| {
        room.panel
            .update(room.cx, |it, _| it.attached.problem = None);
    };
    forget(&mut room);
    room.click("agent-add-pictures");
    assert_eq!(room.why_not_added().as_deref(), Some(why));
    forget(&mut room);
    room.cx.dispatch_action(crate::AddPictures);
    room.cx.run_until_parked();
    assert_eq!(room.why_not_added().as_deref(), Some(why));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn files_go_only_where_the_box_is_seen(cx: &mut TestAppContext) {
    let mut room = open_chat("attached-where-too", &[TAKES], cx);
    // While something is asked they go too, and the keyboard stays.
    room.work_on(WORK);
    let file = room.file("one.png", &png(40));
    room.panel.update_in(room.cx, |it, window, _| {
        assert!(it.question.is_some());
        window.focus(&it.question_focus);
    });
    room.drop_files(vec![file]);
    assert!(!room.has_box_the_keyboard());
    assert_eq!(room.widths()[0], [40]);
    room.end_work();
    room.until(ChatState::Ready);

    // Where a subagent is read there is no box.
    let started = serde_json::json!({"sessionUpdate": "subagent_update", "sessionId": "child",
        "title": "Looks", "state": {"state": "running"}});
    room.panel.update_in(room.cx, |it, window, cx| {
        window.focus(&it.prompt.focus_handle(cx))
    });
    room.panel.update(room.cx, |it, _| drop(it.attached.take()));
    room.cx.simulate_input(&format!("in fake-1 {started}"));
    room.key("enter");
    room.until_sent(2);
    room.panel.update_in(room.cx, |it, window, cx| {
        let key = it.rows(cx)[0].key;
        it.go_to_session(key, window, cx);
    });
    room.cx.run_until_parked();
    std::fs::write(room.work().join("a.txt"), png(40)).unwrap();
    let to = room.cx.debug_bounds("agent-messages").unwrap().center();
    crate::tests::drag_explorer_row(0, to, room.cx);
    // Nor a dialog, with which the test would end, also from the window of the panel.
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.add_pictures(window, cx);
        assert!(it.is_subagent_read(cx), "it is still read");
    });
    room.panel.update(room.cx, |it, cx| it.pick_pictures(cx));
    assert_eq!((room.widths(), room.why_not_added()), (NONE, None));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_is_picked_goes_to_the_chat_it_was_picked_for(cx: &mut TestAppContext) {
    let mut room = open_chat("attached-picked", &[TAKES], cx);
    let files = vec![
        room.file("one.png", &png(40)),
        room.file("two.png", &png(30)),
    ];
    let picked = |room: &mut Room, number, picked| {
        room.panel.update(room.cx, |it, cx| {
            it.attached.is_picking = true;
            it.picked(number, picked, cx);
            assert!(!it.attached.is_picking);
        });
        room.widths()[0].clone()
    };
    let number = room.chat(|it| it.number);
    assert_eq!(picked(&mut room, number, Ok(files.clone())), [40, 30]);
    // Cancelled.
    assert_eq!(picked(&mut room, number, Ok(Vec::new())), [40, 30]);
    assert_eq!(room.why_not_added(), None);
    picked(&mut room, number, Err("No.".into()));
    assert_eq!(room.why_not_added().as_deref(), Some("No."));
    room.click("agent-leave");
    picked(&mut room, number, Ok(files.clone()));
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    assert_eq!(picked(&mut room, number, Ok(files)), [40, 30]);
    let why = "Not added: they were picked for a chat that was left.";
    assert_eq!(room.why_not_added().as_deref(), Some(why));
    // One dialog at a time: with another the test would end.
    room.panel
        .update(room.cx, |it, _| it.attached.is_picking = true);
    room.click("agent-add-pictures");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn reading_is_stopped(cx: &mut TestAppContext) {
    let mut room = open_chat("attached-stop", &[TAKES], cx);
    room.cx.simulate_input("say hello");
    let file = room.file("one.png", &png(40));
    room.panel.update(room.cx, |it, cx| {
        it.attach(vec![Given::File(file.clone()), Given::File(file)], cx);
        it.stop_reading_pictures(cx);
        // One that never ends.
        it.attached.working = Some(gpui::Task::ready(()));
        cx.notify();
    });
    room.cx.run_until_parked();
    room.click("agent-attached-stop");
    room.key("enter");
    room.until_sent(1);
    assert_eq!(room.all_sent(), [one("say hello", &[])]);
    assert_eq!(room.widths(), NONE);
    remove_machine(&room.folder.0);
}
