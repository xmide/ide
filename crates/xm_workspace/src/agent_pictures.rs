//! The pictures of a conversation: those in what the agent says, and those that come out of tools.
//!
//! - What is drawn is what came with the message (`picture.rs`). Nothing is fetched from an
//!   address, and no file is read because an agent names it: it is said that there is a picture
//!   there. A picture in Markdown is its text, for the same reason.
//! - Its size is read first, a little before it is in view, and its place has its height from then
//!   on. It is decoded only once it is in view, one at a time, no larger than the panel needs.
//! - A click on one opens it over the window (`agent_picture_large.rs`).
//! - Those that are not in view are let go, the oldest first, when all of them take more than
//!   [`MOST_HELD`], and are decoded again if they are seen again.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use gpui::{
    AnyElement, App, Context, MouseButton, ObjectFit, RenderImage, Task, canvas, div, img,
    prelude::*, px,
};
use xm_agents::Picture;

use crate::agent_messages::{LINK_LENGTH, Messages, Of, Row, SMALL_SIZE, words};
use crate::agent_picture_large::Large;
use crate::agents_panel::AgentsPanel;
use crate::picture;

/// How many bytes of decoded pictures are kept, but for those in view. In a test less than what
/// fits in the panel.
const MOST_HELD: usize = if cfg!(test) { 16 } else { 64 } * 1024 * 1024;
/// How high one is in the conversation at most.
const MOST_HEIGHT: f32 = 320.0;
/// One that is a line, or a point, has a frame that can be seen.
const LEAST_SIDE: f32 = 8.0;
/// What it is decoded to for that, in pixels: a wide panel on a screen with two for each point.
const MOST_PIXELS: [u32; 2] = [1600, 640];

/// The place in memory of what was given, which nothing else has while [`Known`] is there.
type Key = usize;

/// In pixels, or why it is not shown.
type Size = Result<[u32; 2], String>;

struct Known {
    /// It goes with the conversation.
    data: Weak<String>,
    /// The row it was drawn in last, if it was in the conversation.
    row: Option<(Of, Row)>,
    /// Once that was read.
    size: Option<Size>,
    shown: Option<Arc<RenderImage>>,
    /// The drawing of the panel it was last in view in.
    seen: u64,
}

#[derive(Default)]
pub(crate) struct Pictures {
    known: HashMap<Key, Known>,
    /// How many times the panel was drawn.
    drawn: u64,
    working: Option<Task<()>>,
    /// The one that is open over the window.
    pub(crate) large: Option<Large>,
    /// The last click closed it.
    pub(crate) is_click_over: bool,
    /// How many times one was worked on.
    #[cfg(test)]
    pub(crate) begun: usize,
}

/// What was made of one.
enum Made {
    Size([u32; 2]),
    Decoded(Arc<RenderImage>),
    Large(Arc<RenderImage>),
}

/// What is to be made of one: no larger than this.
#[derive(Clone, Copy)]
enum Make {
    Size,
    Decoded,
    Large([u32; 2]),
}

pub(crate) fn key_of(data: &Arc<String>) -> Key {
    Arc::as_ptr(data) as Key
}

/// Frees what the windows have of it. Later: the one that is updated now would be left out.
pub(crate) fn free(image: Option<Arc<RenderImage>>, cx: &mut App) {
    if let Some(image) = image {
        cx.defer(move |cx| {
            #[cfg(test)]
            {
                cx.default_global::<Freed>().0 += 1;
            }
            cx.drop_image(image, None);
        });
    }
}

/// How many were freed: what the windows have cannot be asked.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct Freed(pub(crate) usize);

#[cfg(test)]
impl gpui::Global for Freed {}

fn not_shown(why: &str) -> String {
    format!("A picture that is not shown: {why}.")
}

/// What is said of one that nothing can be made of.
fn instead_of(picture: &Picture) -> Option<String> {
    if picture.is_too_large {
        return Some(not_shown("it is larger than 16 MB"));
    }
    picture.data.is_empty().then(|| match &picture.uri {
        Some(uri) => {
            let at = words(uri, LINK_LENGTH);
            format!("A picture that xmide does not fetch, at {at}")
        }
        None => not_shown("there is nothing in it"),
    })
}

impl Pictures {
    /// Which one is to be looked at next, and what for. The one over the window is first.
    fn next(&mut self) -> Option<(Arc<String>, Make)> {
        if let Some(large) = &mut self.large
            && let Some(most) = large.due.take()
        {
            return Some((large.data().clone(), Make::Large(most)));
        }
        let all = || self.known.values();
        let unread = all().find(|it| it.size.is_none() && it.data.strong_count() > 0);
        let in_view = |it: &&Known| {
            it.seen == self.drawn && it.shown.is_none() && matches!(it.size, Some(Ok(_)))
        };
        let next = unread.or_else(|| all().find(in_view))?;
        let make = match next.size {
            None => Make::Size,
            Some(_) => Make::Decoded,
        };
        Some((next.data.upgrade()?, make))
    }

    /// The size of one that can be shown.
    pub(crate) fn size(&self, key: Key) -> Option<[u32; 2]> {
        self.known.get(&key)?.size.clone()?.ok()
    }

    pub(crate) fn is_broken(&self, key: Key) -> bool {
        let known = self.known.get(&key);
        known.is_some_and(|it| matches!(it.size, Some(Err(_))))
    }

    /// The small one of the one over the window, which is in view with it.
    pub(crate) fn small_of_large(&mut self) -> Option<Arc<RenderImage>> {
        let known = self.known.get_mut(&key_of(self.large.as_ref()?.data()))?;
        known.seen = self.drawn;
        known.shown.clone()
    }

    /// Lets go of those whose conversation is gone, and of the oldest if there are too many.
    fn let_go(&mut self, cx: &mut App) {
        let gone = self.known.extract_if(|_, it| it.data.strong_count() == 0);
        gone.for_each(|(_, it)| free(it.shown, cx));
        let size = |it: &Known| it.shown.as_ref().map_or(0, |it| bytes(it));
        let large = self.large.as_ref().and_then(|it| it.shown.as_ref());
        let mut held = large.map_or(0, |it| bytes(it));
        held += self.known.values().map(size).sum::<usize>();
        while held > MOST_HELD {
            let drawn = self.drawn;
            let old = self.known.values_mut();
            let old = old.filter(|it| it.shown.is_some() && it.seen < drawn);
            let Some(oldest) = old.min_by_key(|it| it.seen) else {
                return;
            };
            held -= size(oldest);
            free(oldest.shown.take(), cx);
        }
    }

    /// How many times the panel was drawn.
    #[cfg(test)]
    pub(crate) fn drawn(&self) -> u64 {
        self.drawn
    }

    /// How many are decoded, and how many bytes they take.
    #[cfg(test)]
    pub(crate) fn held(&self) -> (usize, usize) {
        let shown = self.known.values().filter_map(|it| it.shown.as_ref());
        shown.fold((0, 0), |all, it| (all.0 + 1, all.1 + bytes(it)))
    }

    #[cfg(test)]
    pub(crate) fn given(&self) -> Vec<Weak<String>> {
        self.known.values().map(|it| it.data.clone()).collect()
    }

    /// Whether the size of one is known.
    #[cfg(test)]
    pub(crate) fn is_read(&self) -> bool {
        self.known.values().any(|it| it.size.is_some())
    }

    /// How many are in view, and how many of these are not decoded.
    #[cfg(test)]
    pub(crate) fn in_view(&self) -> (usize, usize) {
        let all = self.known.values().filter(|it| it.seen == self.drawn);
        let missing = all.clone().filter(|it| it.shown.is_none());
        (all.count(), missing.count())
    }

    /// Whether none that was let go was seen after one that is held.
    #[cfg(test)]
    pub(crate) fn are_the_last_held(&self) -> bool {
        let (held, gone): (Vec<_>, Vec<_>) = self.known.values().partition(|it| it.shown.is_some());
        let last_gone = gone.iter().map(|it| it.seen).max().unwrap_or(0);
        held.iter().all(|it| it.seen >= last_gone)
    }

    /// Why some are not shown, once they were looked at.
    #[cfg(test)]
    pub(crate) fn whys(&self) -> Vec<String> {
        let sizes = self.known.values().filter_map(|it| it.size.clone());
        sizes.filter_map(Result::err).collect()
    }
}

fn bytes(image: &RenderImage) -> usize {
    image.as_bytes(0).map_or(0, <[u8]>::len)
}

impl AgentsPanel {
    /// The panel is drawn again.
    pub(crate) fn follow_pictures(&mut self, cx: &mut Context<Self>) {
        if self.chat.read(cx).chat().is_none() && self.messages.of() != (0, None) {
            // They hold what came out of the tools of the chat that was left.
            self.messages = Messages::new(cx);
            let gone = self.pictures.known.drain();
            gone.for_each(|(_, it)| free(it.shown, cx));
        }
        // Before: by then nothing is in view yet.
        self.pictures.let_go(cx);
        self.pictures.drawn += 1;
    }

    /// One at a time, away from this thread.
    pub(crate) fn work_on_pictures(&mut self, cx: &mut Context<Self>) {
        if self.pictures.working.is_some() {
            return;
        }
        let Some((data, make)) = self.pictures.next() else {
            return;
        };
        #[cfg(test)]
        {
            self.pictures.begun += 1;
            // A test would wait for ever for the end of it.
            let is_enough = self.pictures.begun < 300;
            assert!(is_enough, "pictures are let go and decoded again and again");
        }
        let key = key_of(&data);
        let made = cx.background_spawn(async move {
            match make {
                Make::Size => picture::size_of(&data).map(Made::Size),
                Make::Decoded => picture::decode(&data, MOST_PIXELS).map(Made::Decoded),
                Make::Large(most) => picture::decode(&data, most).map(Made::Large),
            }
        });
        self.pictures.working = Some(cx.spawn(async move |this, cx| {
            let made = made.await;
            let _ = this.update(cx, |this, cx| this.picture_made(key, made, cx));
        }));
    }

    fn picture_made(&mut self, key: Key, made: Result<Made, String>, cx: &mut Context<Self>) {
        self.pictures.working = None;
        if let Ok(Made::Large(image)) = made {
            // Else it was closed meanwhile.
            let large = self.pictures.large.as_mut();
            if let Some(large) = large.filter(|it| key_of(it.data()) == key) {
                // It is seen when it is drawn whether that is enough.
                large.due = None;
                free(large.shown.replace(image), cx);
            }
        } else if let Some(known) = self.pictures.known.get_mut(&key) {
            let row = known.row.filter(|_| !matches!(made, Ok(Made::Decoded(_))));
            match made {
                Ok(Made::Decoded(image)) => known.shown = Some(image),
                Ok(Made::Size(size)) => known.size = Some(Ok(size)),
                Err(why) => known.size = Some(Err(why)),
                Ok(Made::Large(_)) => {}
            }
            if let Some((of, row)) = row
                && let Some(messages) = self.messages_of(of)
            {
                messages.measure_row(row);
            }
        }
        self.pictures.let_go(cx);
        cx.notify();
        self.work_on_pictures(cx);
    }

    /// The size of a picture, once it was read, and what is in its place: that it is seen there,
    /// and it, once it is decoded. With the row it is in, if it is in the conversation.
    pub(crate) fn look_at_picture(
        &mut self,
        data: &Arc<String>,
        row: Option<(Of, Row)>,
        cx: &mut Context<Self>,
    ) -> (Option<Size>, [Option<AnyElement>; 2]) {
        let key = key_of(data);
        let known = self.pictures.known.entry(key).or_insert_with(|| Known {
            data: Arc::downgrade(data),
            row,
            size: None,
            shown: None,
            seen: 0,
        });
        known.row = row.or(known.row);
        let (size, shown) = (known.size.clone(), known.shown.clone());
        if size.is_none() {
            self.work_on_pictures(cx);
        }
        let this = cx.weak_entity();
        // Only what is in view gets that far.
        let see = canvas(
            move |_, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    if let Some(known) = this.pictures.known.get_mut(&key) {
                        known.seen = this.pictures.drawn;
                    }
                    this.work_on_pictures(cx);
                });
            },
            |_, (), _, _| {},
        );
        let shown = shown.map(|it| img(it).size_full().object_fit(ObjectFit::Contain));
        let see = see.absolute().size_0().into_any_element();
        (size, [Some(see), shown.map(IntoElement::into_any_element)])
    }

    /// A picture in the row it has, or what is said in its place.
    pub(crate) fn render_picture(
        &mut self,
        row: Row,
        picture: &Picture,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = xm_theme::colors(cx);
        let name = format!("agent-picture-{}-{}", row.0, row.1);
        let said = |text: String| {
            let said = div().debug_selector(|| format!("{name}-said")).py_1();
            let said = said.text_size(SMALL_SIZE).text_color(colors.text_muted);
            said.child(text).into_any_element()
        };
        if let Some(text) = instead_of(picture) {
            return said(text);
        }
        let row = (self.messages.of(), row);
        let (size, inside) = self.look_at_picture(&picture.data, Some(row), cx);
        let shown = picture.clone();
        let thing = |place, cx: &Context<Self>| {
            self.thing(name.clone(), place, cx, move |this, _, window, cx| {
                this.open_picture(&shown, window, cx);
            })
        };
        let (width, height) = match size {
            // It is there for the keyboard, which can have come to it first.
            None => {
                let said = said("A picture\u{2026}".into());
                return thing(div().child(said), cx).into_any_element();
            }
            Some(Err(why)) => return said(not_shown(&why)),
            Some(Ok(size)) => (size[0] as f32, size[1] as f32),
        };
        // Small ones are not made larger. With its frame, which is on both sides.
        let width = (width * (MOST_HEIGHT / height).min(1.0)).max(LEAST_SIDE);
        let height = height.clamp(LEAST_SIDE, MOST_HEIGHT);
        let mut place = div().w(px(width + 2.0)).max_w_full();
        place.style().aspect_ratio = Some(width / height);
        let place = place
            .min_h(px(LEAST_SIDE))
            .overflow_hidden()
            .border_1()
            .border_color(colors.border)
            .children(inside.into_iter().flatten());
        let place = thing(place, cx);
        // The keyboard stays where it is, to go back there.
        let place = place.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default());
        // In a row: what is in a column is as wide as that.
        div().flex().py_1().child(place).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_not_there_is_said_and_not_fetched() {
        let said = |data: &str, is_too_large, uri: Option<&str>| {
            instead_of(&Picture {
                data: Arc::new(data.into()),
                is_too_large,
                uri: uri.map(Into::into),
            })
        };
        assert_eq!(said("x", false, Some("https://a.b/c")), None);
        let at = "A picture that xmide does not fetch, at https://a.b/c";
        assert_eq!(said("", false, Some("https://a.b/c")).unwrap(), at);
        let nothing = "A picture that is not shown: there is nothing in it.";
        assert_eq!(said("", false, None).unwrap(), nothing);
        let large = "A picture that is not shown: it is larger than 16 MB.";
        assert_eq!(said("", true, Some("https://a.b/c")).unwrap(), large);
    }
}
