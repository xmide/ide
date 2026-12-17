//! The parts of the window that depend on the operating system.

use gpui::{Pixels, Window, px};

/// The width the system's own window buttons need at the left of the title bar.
#[cfg(target_os = "macos")]
pub(crate) const WINDOW_BUTTONS_WIDTH: Pixels = px(80.0);
#[cfg(not(target_os = "macos"))]
pub(crate) const WINDOW_BUTTONS_WIDTH: Pixels = px(0.0);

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
