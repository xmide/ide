//! The pictures of the user that go with a prompt.
//!
//! - One is pasted into the box. When there is text in the clipboard too, that is pasted, as ever.
//!   Files are dropped or picked (`agent_picture_files.rs`).
//! - It is made anew before it is sent (`picture.rs`), so that the agent has what is seen of it
//!   and not what a photo says of where it was taken. A large one is made smaller, and that is
//!   said.
//! - Those that go are over the box, each with a cross. Backspace before all of the text removes
//!   the last one.
//! - They go where the text goes: they wait with it (`agent_waiting.rs`), come back with it, and
//!   stay in the box until they are sent, also when the chat is left.
//! - An agent that takes none is not sent any: it is said when one is pasted, or over the box if
//!   it was there before, and the prompt stays there.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, ClipboardEntry, Context, Div, MouseButton, SharedString, Task, Window, div, prelude::*, px,
};
use xm_agents::{Content, Picture};
use xm_icons::Icon;
use xm_theme::ThemeColors;

use crate::agent_picture_files::Given;
use crate::agents_panel::AgentsPanel;
use crate::icon_button::row_button;
use crate::picture::{self, SENT_SIDE};

/// How many go with a message, and how many bytes they are at most, in base64.
const MOST: usize = 10;
const MOST_BYTES: usize = 20 * 1024 * 1024;
/// How high one is over the box, and how wide at least and at most.
const HEIGHT: f32 = 48.0;
const WIDTHS: [f32; 2] = [24.0, 96.0];
/// A Backspace that comes sooner after another was for the text, and after one that did not go up
/// it is the same one, held, however slow the system repeats it.
const NOT_YET: Duration = Duration::from_millis(600);
const REPEATED: Duration = Duration::from_secs(2);

/// One that goes with a prompt.
#[derive(Clone)]
pub(crate) struct Attached {
    pub(crate) picture: Picture,
    is_smaller: bool,
}

impl Attached {
    fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.picture.data, &other.picture.data)
    }
}

impl From<Picture> for Attached {
    fn from(picture: Picture) -> Self {
        Self {
            picture,
            is_smaller: false,
        }
    }
}

/// Those that go with what is in the box.
#[derive(Default)]
pub(crate) struct PromptPictures {
    pub(crate) made: Vec<Attached>,
    /// Those that are to be read and made anew, one at a time and in their order, but for the one
    /// that is worked on.
    unread: VecDeque<Given>,
    pub(crate) working: Option<Task<()>>,
    /// What was not added since the user gave the first of these: its name, and why.
    refused: Vec<(String, String)>,
    /// Whether the dialog to choose files is there.
    pub(crate) is_picking: bool,
    /// Why the last one is not there.
    pub(crate) problem: Option<SharedString>,
    /// When Backspace came last, and whether it is down since.
    backspace: Option<(Instant, bool)>,
}

impl PromptPictures {
    pub(crate) fn is_reading(&self) -> bool {
        self.working.is_some() || !self.unread.is_empty()
    }

    /// One line, however many there are.
    fn refused_in_words(&self) -> Option<String> {
        let (name, why) = self.refused.first()?;
        Some(match self.refused.len() {
            1 => format!("{name} was not added: {why}."),
            count => format!("{count} were not added. The first is {name}: {why}."),
        })
    }

    pub(crate) fn backspace_is_up(&mut self) {
        self.backspace = self.backspace.map(|it| (it.0, false));
    }

    pub(crate) fn take(&mut self) -> Vec<Attached> {
        self.problem = None;
        std::mem::take(&mut self.made)
    }

    /// Those that were there before come back, before those that are there now.
    pub(crate) fn put_back(&mut self, before: impl IntoIterator<Item = Attached>) {
        let mut now = std::mem::replace(&mut self.made, before.into_iter().collect());
        now.retain(|it| !self.has(it));
        self.made.append(&mut now);
    }

    /// Whether it was not removed since.
    pub(crate) fn has(&self, one: &Attached) -> bool {
        self.made.iter().any(|it| it.is(one))
    }

    /// Lets go of those that are in what was sent. Others may have come meanwhile.
    pub(crate) fn were_sent(&mut self, content: &[Content]) {
        self.made.retain(|one| {
            !content.iter().any(|it| match it {
                Content::Picture(it) => Arc::ptr_eq(&it.data, &one.picture.data),
                _ => false,
            })
        });
    }
}

/// What is sent: the text, if there is some, before the rest. An agent knows a command only at the
/// start.
pub(crate) fn with_text(text: &str, others: Vec<Content>) -> Vec<Content> {
    let text = (!text.trim().is_empty()).then(|| Content::Text(text.into()));
    text.into_iter().chain(others).collect()
}

/// The picture that was copied, if there is no text beside it: that is what is pasted then.
pub(crate) fn picture_in(copied: &[ClipboardEntry]) -> Option<Vec<u8>> {
    let has_text = copied.iter().any(|it| match it {
        ClipboardEntry::String(it) => !it.text().is_empty(),
        ClipboardEntry::Image(_) => false,
    });
    let mut all = copied.iter().filter(|_| !has_text);
    all.find_map(|it| match it {
        ClipboardEntry::Image(it) => Some(it.bytes.clone()),
        ClipboardEntry::String(_) => None,
    })
}

pub(crate) fn in_words(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some("With a picture".into()),
        _ => Some(format!("With {count} pictures")),
    }
}

impl AgentsPanel {
    /// Whether there is no text in the box, and no picture over it.
    pub(crate) fn has_nothing_to_send(&self, cx: &App) -> bool {
        let text = self.prompt.read(cx).buffer().text();
        self.attached.made.is_empty() && text.trim().is_empty()
    }

    /// Whether something would be lost without the panel.
    pub(crate) fn is_written(&self, cx: &App) -> bool {
        !self.has_nothing_to_send(cx) || self.attached.is_reading()
    }

    /// That the agent takes no pictures, once it said so.
    pub(crate) fn takes_no_pictures(&self, cx: &Context<Self>) -> Option<String> {
        let chat = self.chat.read(cx).chat();
        let chat = chat.filter(|it| it.takes_pictures() == Some(false))?;
        Some(format!("{} takes no pictures", chat.name))
    }

    /// Takes what is in the clipboard if it is a picture and no text.
    pub(crate) fn paste_picture(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        let bytes = picture_in(item.entries());
        let is_there = bytes.is_some();
        if let Some(bytes) = bytes {
            self.attach(vec![Given::Copied(bytes)], cx);
        }
        is_there
    }

    /// Has pictures go with what is written, once they are read and made anew.
    pub(crate) fn attach(&mut self, given: Vec<Given>, cx: &mut Context<Self>) {
        if let Some(why) = self.takes_no_pictures(cx) {
            return self.say_of_pictures(Some(format!("Not added: {why}.")), cx);
        }
        if !self.attached.is_reading() {
            self.attached.refused.clear();
        }
        self.say_of_pictures(self.attached.refused_in_words(), cx);
        self.attached.unread.extend(given);
        self.make_next(cx);
    }

    fn make_next(&mut self, cx: &mut Context<Self>) {
        if self.attached.working.is_some() || self.attached.unread.is_empty() {
            return;
        }
        let waiting = self.waiting.message.as_ref();
        let waiting = waiting.map_or(0, |it| it.pictures.len());
        if self.attached.made.len() + waiting >= MOST {
            let why = format!("{MOST} go with a message at most");
            let rest = self.attached.unread.drain(..);
            let rest = rest.map(|it| (it.name(), why.clone()));
            self.attached.refused.extend(rest);
            return self.say_of_pictures(self.attached.refused_in_words(), cx);
        }
        let Some(given) = self.attached.unread.pop_front() else {
            return;
        };
        let name = given.name();
        let made = cx.background_spawn(async move { picture::to_send(&given.read()?) });
        self.attached.working = Some(cx.spawn(async move |this, cx| {
            let made = made.await;
            let _ = this.update(cx, |this, cx| {
                this.attached.working = None;
                let waiting = this.waiting.message.iter().flat_map(|it| &it.pictures);
                let others = this.attached.made.iter().chain(waiting);
                let size: usize = others.map(|it| it.picture.data.len()).sum();
                let why = match made {
                    Ok((data, _)) if size + data.len() > MOST_BYTES => {
                        Some("the pictures are too large together".into())
                    }
                    Ok((data, is_smaller)) => {
                        let picture = Picture::new(data);
                        this.attached.made.push(Attached {
                            picture,
                            is_smaller,
                        });
                        None
                    }
                    Err(why) => Some(why),
                };
                if let Some(why) = why {
                    this.attached.refused.push((name, why));
                    this.say_of_pictures(this.attached.refused_in_words(), cx);
                }
                this.make_next(cx);
                cx.notify();
            });
        }));
    }

    /// Reads no more: a disk may never answer, and nothing is sent until then.
    pub(crate) fn stop_reading_pictures(&mut self, cx: &mut Context<Self>) {
        self.attached.unread.clear();
        self.attached.working = None;
        cx.notify();
    }

    /// What there is to say of what the user just did, in place of what was said before.
    pub(crate) fn say_of_pictures(&mut self, problem: Option<String>, cx: &mut Context<Self>) {
        self.attached.problem = problem.map(Into::into);
        self.unsaved.not_sent = None;
        cx.notify();
    }

    /// Why one was not added, or that none can be sent. One thing is said at a time: why the prompt
    /// was not sent is over this.
    pub(crate) fn said_of_pictures(&self, cx: &Context<Self>) -> Option<SharedString> {
        let number = self.chat.read(cx).chat()?.number;
        if matches!(self.unsaved.not_sent, Some((it, _)) if it == number) {
            return None;
        }
        let refused = self.takes_no_pictures(cx);
        let refused = refused.filter(|_| !self.attached.made.is_empty());
        let refused = refused.map(|it| format!("{it}: remove them to send.").into());
        self.attached.problem.clone().or(refused)
    }

    fn remove_attached(&mut self, at: usize, cx: &mut Context<Self>) {
        self.say_of_pictures(None, cx);
        if at < self.attached.made.len() {
            self.attached.made.remove(at);
        }
    }

    /// Backspace: before all of the text it removes the last picture. Not while it is held, as
    /// when it just removed the text.
    pub(crate) fn delete_before_text(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let last = self.attached.backspace.replace((now, true));
        let is_same = |(it, is_down)| {
            let least = if is_down { REPEATED } else { NOT_YET };
            now.duration_since(it) < least
        };
        let is_held = last.is_some_and(is_same);
        let prompt = self.prompt.read(cx);
        let is_at_start = prompt.selection().range() == (0..0) && prompt.selections().len() == 1;
        if let Some(last) = self.attached.made.len().checked_sub(1)
            && is_at_start
            && !is_held
        {
            self.remove_attached(last, cx);
        }
    }

    /// The pictures that go with the prompt, over the box, and what is to be said of them.
    pub(crate) fn render_attached(
        &mut self,
        name: &SharedString,
        colors: &ThemeColors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let made = self.attached.made.clone();
        let is_reading = self.attached.is_reading();
        if made.is_empty() && !is_reading && self.attached.problem.is_none() {
            return None;
        }
        let line = |id: &'static str, text: SharedString| {
            div().debug_selector(|| id.into()).text_xs().child(text)
        };
        let muted = |id, text: String| line(id, text.into()).text_color(colors.text_muted);
        let smaller = made
            .iter()
            .any(|it| it.is_smaller)
            .then(|| format!("Made smaller for {name}: {SENT_SIDE} pixels a side at most."));
        let all = made.iter().enumerate().map(|(at, it)| {
            let (size, inside) = self.look_at_picture(&it.picture.data, None, cx);
            let size = size
                .and_then(Result::ok)
                .unwrap_or([1, 1])
                .map(|it| it as f32);
            let width = (HEIGHT * size[0] / size[1]).clamp(WIDTHS[0], WIDTHS[1]);
            let title = "Remove. Backspace before the text removes the last one";
            let remove = row_button(
                format!("agent-attached-remove-{at}"),
                title.into(),
                Icon::X,
                cx,
            );
            // The keyboard stays where it is.
            let remove = remove
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _, _, cx| this.remove_attached(at, cx)));
            let place = div()
                .id(("agent-attached", at))
                .debug_selector(move || format!("agent-attached-{at}"))
                .relative()
                .flex_none()
                .w(px(width))
                .h(px(HEIGHT))
                .border_1()
                .border_color(colors.border)
                .children(inside.into_iter().flatten());
            let place = Self::opens_picture(place, &it.picture, cx);
            div().flex().flex_none().child(place).child(remove)
        });
        let all: Vec<_> = all.collect();
        // Two rows, or one beside a question in a low window: Send stays in view.
        let rows = if self.is_tight(window) { 1.0 } else { 2.0 };
        let all = (!all.is_empty()).then(|| {
            div()
                .id("agent-attached")
                .max_h(px(rows * (HEIGHT + 4.0)))
                .overflow_y_scroll()
                .flex()
                .flex_wrap()
                .gap_1()
                .children(all)
        });
        let reading = is_reading.then(|| {
            let text = "Reading a picture\u{2026} The message can be sent then.";
            let title = "Stop reading, and add no more".into();
            let stop = row_button("agent-attached-stop".into(), title, Icon::X, cx)
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(|this, _, _, cx| this.stop_reading_pictures(cx)));
            let text = muted("agent-attached-reading", text.into())
                .flex_1()
                .min_w_0();
            div().flex().child(text).child(stop)
        });
        let root = div().flex().flex_col().gap_1();
        let root = root.children(all).children(reading);
        let root = root.children(smaller.map(|it| muted("agent-attached-smaller", it)));
        let said = self.said_of_pictures(cx).map(|it| {
            let line = line("agent-attached-said", it);
            line.text_color(colors.notification_warning)
        });
        Some(root.children(said))
    }
}
