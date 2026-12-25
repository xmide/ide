//! The editor that has the keyboard, for what the operating system asks of it from outside
//! of GPUI, and for the commands of the application that are about it.

use std::cell::RefCell;

use gpui::{
    AnyWindowHandle, App, AsyncApp, Context, Entity, FocusHandle, WeakEntity, WeakFocusHandle,
    Window,
};

use crate::Editor;

thread_local! {
    /// The editor that got the keyboard last, and its window. Everything of GPUI is on the
    /// main thread, and so is the system when it asks. Not a global of the application: that
    /// cannot be read while the application is busy.
    static FOCUSED: RefCell<Option<(AnyWindowHandle, WeakEntity<Editor>)>> =
        const { RefCell::new(None) };

    /// Every editor, by what tells whether it has the keyboard.
    static EDITORS: RefCell<Vec<(WeakFocusHandle, WeakEntity<Editor>)>> =
        const { RefCell::new(Vec::new()) };
}

impl Editor {
    /// This editor, which is being made, has the keyboard when `handle` does.
    pub(crate) fn note_made(handle: &FocusHandle, cx: &Context<Self>) {
        EDITORS.with_borrow_mut(|editors| {
            // Those that are gone go when the list would take more room.
            if editors.len() == editors.capacity() {
                editors.retain(|(_, editor)| editor.is_upgradable());
            }
            editors.push((handle.downgrade(), cx.weak_entity()));
        });
    }

    /// The editor, or text field, that has the keyboard in `window`: also at once after it
    /// was given it.
    pub fn focused_in(window: &Window, cx: &App) -> Option<Entity<Self>> {
        let focused = window.focused(cx)?;
        EDITORS.with_borrow(|editors| {
            let its = editors.iter().filter(|(handle, _)| *handle == focused);
            its.filter_map(|(_, editor)| editor.upgrade()).next()
        })
    }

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
