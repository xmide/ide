//! The places the user has been, to go back to them and forward again: Go Back and Go
//! Forward, and their buttons in the title bar.
//!
//! A place is where the cursor is in a file. The workspace says where the user is whenever
//! an editor or a pane changes. Going to another file, or more than a few lines away in the
//! same one (a jump to a definition, a search result, the end of the file), makes the place
//! left one to go back to; a smaller move only changes where the user is now. Going
//! somewhere new forgets the places to go forward to, as in a browser.
//!
//! Only files are places: a text never saved, or a tab of a plugin, is not one.

use std::path::{Path, PathBuf};

use gpui::{Context, Div, MouseButton, MouseDownEvent, SharedString, Stateful, Window, prelude::*};
use xm_icons::Icon;
use xm_text::{Point, Selection};

use crate::Workspace;
use crate::icon_button::icon_button;

/// A move of the cursor of at most this many lines stays in the same place.
const NEAR_LINES: usize = 10;

/// How many places are kept to go back to.
const MOST_PLACES: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) path: PathBuf,
    /// Where the cursor is, counted from zero.
    pub(crate) line: usize,
    pub(crate) column: usize,
}

#[derive(Default)]
pub(crate) struct Places {
    /// Those left, the last one last.
    back: Vec<Place>,
    /// Those gone back from, the next one last.
    forward: Vec<Place>,
    now: Option<Place>,
    /// While the workspace is on its way to one of them: where it passes is not a place.
    going: bool,
}

impl Places {
    /// The user is at `place`.
    fn visit(&mut self, place: Place) {
        let near =
            |now: &Place| now.path == place.path && now.line.abs_diff(place.line) <= NEAR_LINES;
        if let Some(now) = self.now.take().filter(|now| !near(now)) {
            self.back.push(now);
            let over = self.back.len().saturating_sub(MOST_PLACES);
            self.back.drain(..over);
            self.forward.clear();
        }
        self.now = Some(place);
    }

    /// Whether there is a place to go back to, or forward.
    pub(crate) fn can_go(&self, back: bool) -> bool {
        match back {
            true => !self.back.is_empty(),
            false => !self.forward.is_empty(),
        }
    }

    /// The place before the one the user is at, or after it, which is where they are from
    /// now on. Those whose file `is_there` denies are forgotten on the way. `None` if there
    /// is none.
    fn step(&mut self, back: bool, is_there: impl Fn(&Path) -> bool) -> Option<Place> {
        let (from, to) = match back {
            true => (&mut self.back, &mut self.forward),
            false => (&mut self.forward, &mut self.back),
        };
        let place = loop {
            let place = from.pop()?;
            // Nor is it a step to go where the user is already.
            if is_there(&place.path) && Some(&place) != self.now.as_ref() {
                break place;
            }
        };
        to.extend(self.now.replace(place.clone()));
        Some(place)
    }
}

impl Workspace {
    /// Where the cursor of the active tab is, if it shows a file as text.
    fn place_now(&self, cx: &gpui::App) -> Option<Place> {
        let editor = self.active_editor(cx)?;
        let view = editor.entity_id();
        let file = self
            .open_files
            .iter()
            .find(|file| file.views.contains(&view))?;
        let editor = editor.read(cx);
        let at = editor
            .buffer()
            .offset_to_point(editor.selection().head())
            .ok()?;
        Some(Place {
            path: file.path.clone(),
            line: at.line,
            column: at.column,
        })
    }

    /// Something of an editor or of a pane changed: the user may be somewhere else.
    pub(crate) fn note_place(&mut self, cx: &mut Context<Self>) {
        if self.places.going {
            return;
        }
        let Some(place) = self.place_now(cx) else {
            return;
        };
        let could = (self.places.can_go(true), self.places.can_go(false));
        self.places.visit(place);
        // The buttons, and whether the commands can be used.
        if could != (self.places.can_go(true), self.places.can_go(false)) {
            cx.notify();
        }
    }

    /// Go Back, or Go Forward: shows the place before this one, or the one gone back from,
    /// in its tab or in a new one if its file was closed. A place whose file is gone is
    /// passed over.
    #[allow(
        clippy::disallowed_methods,
        reason = "asked only in a window of this machine; a file of another machine is taken to be there"
    )]
    pub fn go_to_place(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Where the user is now may not have been told yet.
        self.note_place(cx);
        // Whether a file of another machine is still there is not asked of this disk.
        let elsewhere = self.machine.is_some();
        let Some(place) = self.places.step(back, |path| elsewhere || path.is_file()) else {
            cx.notify();
            return;
        };
        self.places.going = true;
        self.open_file(&place.path, window, cx);
        // Going there is not a place to come back from, also when the file is read later.
        self.in_active_editor(cx, move |this, editor, cx| {
            let going = std::mem::replace(&mut this.places.going, true);
            editor.update(cx, |editor, cx| {
                // The text may have changed since: as near as there is.
                let buffer = editor.buffer();
                let line = place.line.min(buffer.line_count() - 1);
                let offset = buffer
                    .point_to_offset(Point::new(line, place.column))
                    .or_else(|_| buffer.point_to_offset(Point::new(line, 0)));
                editor.set_selections(Selection::cursor(offset.unwrap_or(0)).into(), cx);
            });
            this.places.going = going;
        });
        self.places.going = false;
        cx.notify();
    }

    /// The button of the title bar that goes back, or forward: dimmed with nowhere to go.
    pub(crate) fn render_place_button(&self, back: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = xm_theme::colors(cx);
        let (id, title, drawing) = match back {
            true => ("title-go-back", "Go Back", Icon::ArrowLeft),
            false => ("title-go-forward", "Go Forward", Icon::ArrowRight),
        };
        let can = self.places.can_go(back);
        let color = match can {
            true => colors.frame_text,
            false => colors.frame_text_muted.opacity(0.5),
        };
        let drawn = (gpui::px(28.0), drawing, gpui::px(18.0));
        icon_button(SharedString::from(id), title.into(), drawn, color)
            .when(can, |button| {
                button
                    .cursor_pointer()
                    .hover(|style| style.bg(colors.frame_button_background))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    // Not a press on the title bar, which moves the window; and the
                    // keyboard stays where it is.
                    cx.stop_propagation();
                    window.prevent_default();
                    if this.places.can_go(back) {
                        this.go_to_place(back, window, cx);
                    }
                }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(path: &str, line: usize) -> Place {
        Place {
            path: path.into(),
            line,
            column: 0,
        }
    }

    #[test]
    fn places_are_left_by_jumps_and_not_by_small_moves() {
        let mut places = Places::default();
        let all = |_: &Path| true;
        places.visit(place("a", 0));
        assert!(!places.can_go(true) && !places.can_go(false));
        // Line by line, however far in the end: the same place, which follows the cursor.
        for line in 1..=40 {
            places.visit(place("a", line));
        }
        assert!(!places.can_go(true));
        // A jump, and another file.
        places.visit(place("a", 200));
        places.visit(place("b", 0));
        assert_eq!(places.step(true, all), Some(place("a", 200)));
        assert_eq!(places.step(true, all), Some(place("a", 40)));
        assert_eq!(places.step(true, all), None);
        assert_eq!(places.step(false, all), Some(place("a", 200)));
        // Somewhere new: nothing to go forward to any more.
        assert!(places.can_go(false));
        places.visit(place("c", 0));
        assert!(!places.can_go(false));
        assert_eq!(places.step(true, all), Some(place("a", 200)));
        // A file that is gone is passed over, and forgotten.
        places.visit(place("b", 5));
        places.visit(place("c", 9));
        assert_eq!(
            places.step(true, |path| path != Path::new("b")),
            Some(place("a", 200))
        );
        assert_eq!(places.step(false, all), Some(place("c", 9)));
        // Only so many are kept.
        for line in 0..200 {
            places.visit(place("d", line * 100));
        }
        assert_eq!(places.back.len(), MOST_PLACES);
    }
}
