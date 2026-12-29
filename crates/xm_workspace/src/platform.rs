//! The parts of the window that depend on the operating system.

use std::fs::File;
use std::io;
use std::path::Path;

use gpui::{App, Bounds, DisplayId, Pixels, PlatformDisplay, Point, Window, point, px};

/// The width the system's own window buttons need at the left of the title bar.
#[cfg(target_os = "macos")]
pub(crate) const WINDOW_BUTTONS_WIDTH: Pixels = px(80.0);
#[cfg(not(target_os = "macos"))]
pub(crate) const WINDOW_BUTTONS_WIDTH: Pixels = px(0.0);

/// Whether the title bar has a main menu button and the window's buttons: where the system
/// has no menu bar of its own and draws no buttons on a window whose title bar is ours.
pub(crate) const OWN_TITLE_CONTROLS: bool = !cfg!(target_os = "macos");

/// The most bytes of a secret that the keychain is given (see `secrets.rs`): on Windows what the
/// system allows, elsewhere more than any secret has.
pub(crate) const LARGEST_SECRET: usize = if cfg!(windows) { 2560 } else { 64 * 1024 };

/// Whether the processes that run on this machine are listed by `ps`, through a shell (see
/// `debug_attach.rs`).
pub(crate) const LISTS_PROCESSES: bool = cfg!(unix);

/// Opens a file of this machine to read. Something else, as a pipe, is opened without waiting for
/// who writes in it, to be seen by who asked.
#[cfg(unix)]
pub(crate) fn open_at_once(path: &Path) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags, open};

    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK;
    Ok(open(path, flags, Mode::empty())?.into())
}

/// Opens a file of this machine to read.
#[cfg(not(unix))]
#[allow(
    clippy::disallowed_methods,
    reason = "who asks has a file of this machine"
)]
pub(crate) fn open_at_once(path: &Path) -> io::Result<File> {
    File::open(path)
}

/// Moves the window with the pointer until the mouse button is released. To be called while
/// a press of the button is being handled, whose release may then not be reported.
///
/// The system moves the window by itself only from its own title bar, which is lower than
/// ours, and GPUI 0.2.2 does not implement [`Window::start_window_move`] on macOS.
#[cfg(target_os = "macos")]
pub(crate) fn start_window_move(_window: &Window) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;

    // Only the main thread may talk to AppKit.
    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    // The press itself, which AppKit asks for, and the window it was in.
    let press = NSApplication::sharedApplication(main_thread).currentEvent();
    if let Some(press) = press
        && let Some(window) = press.window(main_thread)
    {
        window.performWindowDragWithEvent(&press);
    }
}

/// Moves the window with the pointer until the mouse button is released.
#[cfg(not(target_os = "macos"))]
pub(crate) fn start_window_move(window: &Window) {
    window.start_window_move();
}

/// Where a screen is on the desktop, which is all the screens side by side: from the top
/// left corner of the main one.
///
/// On macOS GPUI 0.2.2 gives every screen as starting at (0, 0), and a window's bounds from
/// the corner of the screen it is on: the system is asked where the screen is.
#[cfg(target_os = "macos")]
pub(crate) fn screen_bounds(screen: &dyn PlatformDisplay) -> Bounds<Pixels> {
    #[repr(C)]
    struct Rect {
        origin: [f64; 2],
        size: [f64; 2],
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    #[expect(unsafe_code, reason = "a function of the system, declared here")]
    unsafe extern "C" {
        safe fn CGDisplayBounds(display: u32) -> Rect;
    }
    let [x, y] = CGDisplayBounds(screen.id().into()).origin;
    // A screen the system does not know is at the corner, as the main one.
    let origin = match x.is_finite() && y.is_finite() {
        true => point(px(x as f32), px(y as f32)),
        false => Point::default(),
    };
    Bounds::new(origin, screen.bounds().size)
}

/// Where a screen is on the desktop: as GPUI says.
#[cfg(not(target_os = "macos"))]
pub(crate) fn screen_bounds(screen: &dyn PlatformDisplay) -> Bounds<Pixels> {
    screen.bounds()
}

/// Whether the bounds of a window are counted from the corner of its screen, and not of
/// the desktop.
const WINDOWS_ARE_PLACED_IN_THEIR_SCREEN: bool = cfg!(target_os = "macos");

/// Where the top left corner of `window` is on the desktop.
pub(crate) fn window_origin(window: &Window, cx: &App) -> Point<Pixels> {
    let screen = window
        .display(cx)
        .filter(|_| WINDOWS_ARE_PLACED_IN_THEIR_SCREEN);
    let screen = screen.map(|screen| screen_bounds(screen.as_ref()).origin);
    screen.unwrap_or_default() + window.bounds().origin
}

/// The screen that has the place `at` of the desktop, with what a window is opened with to
/// have its corner there: its origin, as that screen counts it. `None` if no screen has it.
pub(crate) fn opening_at(at: Point<Pixels>, cx: &App) -> Option<(DisplayId, Point<Pixels>)> {
    let screens = cx.displays().into_iter();
    let mut screens = screens.map(|screen| (screen.id(), screen_bounds(screen.as_ref())));
    let (id, screen) = screens.find(|(_, screen)| screen.contains(&at))?;
    Some((
        id,
        in_screen(at, screen, WINDOWS_ARE_PLACED_IN_THEIR_SCREEN),
    ))
}

/// The place `at` of the desktop as a window's bounds give it on `screen`.
fn in_screen(at: Point<Pixels>, screen: Bounds<Pixels>, from_its_corner: bool) -> Point<Pixels> {
    match from_its_corner {
        true => at - screen.origin,
        false => at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    #[test]
    fn a_place_of_the_desktop_is_counted_from_its_screen_where_windows_are() {
        // A screen at the left of the main one, and higher.
        let left = Bounds::new(point(px(-1920.0), px(-200.0)), size(px(1920.0), px(1080.0)));
        let at = point(px(-1000.0), px(300.0));
        assert!(left.contains(&at));
        assert_eq!(in_screen(at, left, true), point(px(920.0), px(500.0)));
        assert_eq!(in_screen(at, left, false), at);
    }
}
