//! The place of the window used last is remembered, and the first window of the next run
//! opens there: see [`xm_project::WindowPlace`].
//!
//! It is one place for the application, not one for each folder: a folder is opened in a
//! window that is already there. A [`Workspace`] writes the place of its window down a
//! moment after it is moved or resized; the binary asks [`saved_window_place`] where to
//! open. Nothing is remembered without a [`SessionStore`].

use std::time::Duration;

use gpui::{App, Bounds, Context, DisplayId, Window, WindowBounds, point, px, size};
use xm_project::WindowPlace;

use crate::{SessionStore, Workspace};

/// The least a window is opened with, wide and tall.
const LEAST: (f32, f32) = (480.0, 320.0);

/// Where the first window opens, and on which screen: where the window used last was, if
/// that is known. It is wholly on that screen, or, if the screen is not there, in the
/// middle of the main one.
pub fn saved_window_place(cx: &App) -> Option<(WindowBounds, Option<DisplayId>)> {
    let place = WindowPlace::load(&cx.try_global::<SessionStore>()?.0)?;
    opening_at(&place, cx)
}

/// The bounds and the screen to open a window with, for it to be at `place`: wholly on its
/// screen, or, if that screen is not there, in the middle of the main one.
pub(crate) fn opening_at(
    place: &WindowPlace,
    cx: &App,
) -> Option<(WindowBounds, Option<DisplayId>)> {
    let named = place.screen.as_ref();
    let displays = cx.displays();
    let its = displays.iter().find(|display| {
        let name = display.uuid().ok().map(|name| name.to_string());
        named.is_some() && name.as_ref() == named
    });
    let display = its.cloned().or_else(|| cx.primary_display())?;
    let screen = display.bounds().size;
    let screen = (f32::from(screen.width), f32::from(screen.height));
    let place = match its {
        Some(_) => place.fitted(screen, LEAST),
        None => place.centred(screen, LEAST),
    };
    let bounds = Bounds::new(
        point(px(place.x), px(place.y)),
        size(px(place.width), px(place.height)),
    );
    let bounds = match place.full_screen {
        true => WindowBounds::Fullscreen(bounds),
        false => WindowBounds::Windowed(bounds),
    };
    Some((bounds, Some(display.id())))
}

/// Where `window` is now.
pub(crate) fn place_of(window: &Window, cx: &App) -> WindowPlace {
    let (bounds, full_screen) = match window.window_bounds() {
        WindowBounds::Windowed(bounds) | WindowBounds::Maximized(bounds) => (bounds, false),
        WindowBounds::Fullscreen(bounds) => (bounds, true),
    };
    let screen = window.display(cx).and_then(|display| display.uuid().ok());
    WindowPlace {
        screen: screen.map(|name| name.to_string()),
        x: bounds.origin.x.into(),
        y: bounds.origin.y.into(),
        width: bounds.size.width.into(),
        height: bounds.size.height.into(),
        full_screen,
    }
}

impl Workspace {
    /// The window was moved or resized: where it is now is written down, once it has been
    /// left there a moment.
    pub(crate) fn window_moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sessions) = cx.try_global::<SessionStore>() else {
            return;
        };
        let sessions = sessions.0.clone();
        let place = place_of(window, cx);
        // In place of the one waiting: only where it is left is written.
        self.place_writer = Some(cx.spawn(async move |_, cx| {
            let pause = Duration::from_millis(400);
            cx.background_executor().timer(pause).await;
            if let Err(error) = place.save(&sessions) {
                eprintln!("xmide: cannot remember where the window is: {error}");
            }
        }));
    }

    /// `window`, one detached from the main one or the one of a dock, is here now: it is
    /// opened here again with the folder. Told when it opens and whenever it is moved.
    pub(crate) fn window_placed(&mut self, window: &Window, cx: &mut Context<Self>) {
        let its = window.window_handle().window_id();
        self.window_places.insert(its, place_of(window, cx));
        self.save_session(cx);
    }
}
