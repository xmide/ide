//! The editor that has the keyboard, for what the operating system asks of it from outside
//! of GPUI.

use std::cell::RefCell;

use gpui::{AnyWindowHandle, AsyncApp, Context, WeakEntity};

use crate::Editor;

thread_local! {
    /// The editor that got the keyboard last, and its window. Everything of GPUI is on the
    /// main thread, and so is the system when it asks. Not a global of the application: that
    /// cannot be read while the application is busy.
    static FOCUSED: RefCell<Option<(AnyWindowHandle, WeakEntity<Editor>)>> =
        const { RefCell::new(None) };
}

impl Editor {
    /// This editor got the keyboard, in `window`.
    pub(crate) fn note_focused(window: AnyWindowHandle, cx: &Context<Self>) {
        FOCUSED.set(Some((window, cx.weak_entity())));
    }

    /// Does `act` with the editor, or text field, that has the keyboard in the window in
    /// front. `None` if none has it, and also while the application is in the middle of
    /// something: the system can ask at any time.
    pub fn with_focused<R>(
        cx: &mut AsyncApp,
        act: impl FnOnce(&mut Self, &mut Context<Self>) -> R,
    ) -> Option<R> {
        let (window, editor) = FOCUSED.with_borrow(Clone::clone)?;
        let done = window.update(cx, |_, window, cx| {
            let editor = editor.upgrade()?;
            let focused = editor.read(cx).focus_handle.is_focused(window);
            (focused && window.is_window_active()).then(|| editor.update(cx, act))
        });
        done.ok().flatten()
    }
}
