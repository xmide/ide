//! The pictures of the user that go with a prompt (`agent_prompt_pictures.rs`). The clipboard is
//! that of the test.

use base64::{Engine, prelude::BASE64_STANDARD};
use gpui::{ClipboardEntry, ClipboardItem, Image};
use image::ImageFormat;
use xm_agents::{Content, EntryKind, Picture};
use xm_editor::Paste;

use super::*;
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

    fn paste_png(&mut self, width: u32) {
        self.copied(png(width));
        self.cx.dispatch_action(Paste);
        self.cx.run_until_parked();
    }

    /// How wide those are that go with what is written, and those of what waits.
    fn widths(&mut self) -> [Vec<u32>; 2] {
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
    let why = "Not added: 10 pictures go with a message at most.";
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
        it.attach(png(40), cx);
        it.attach(png(30), cx);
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
        it.attach(png(40), cx);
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
