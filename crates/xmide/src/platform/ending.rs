//! macOS asks the application to end: Quit in the Dock, logout, restart, shutdown.
//!
//! AppKit asks the delegate of the application first (`applicationShouldTerminate:`), which can say
//! that the answer comes later. Without that method it ends at once. The delegate is of a class of
//! GPUI, which tells only that the application ends (0.2.2), so the method is added to it here. The
//! answer is that of the command to quit, which asks the user what it asks.
//!
//! A logout waits for the answer. If it is no, or takes too long, macOS stops the logout.
//! While an alert is open over a window macOS does not ask at all: it says no itself.

#![expect(
    unsafe_code,
    reason = "AppKit calls this function, added to a class of GPUI, with raw pointers"
)]

use std::cell::RefCell;
use std::ffi::CString;
use std::mem::transmute;

use gpui::{App, AsyncApp};
use objc2::encode::Encode;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{NSApplication, NSApplicationTerminateReply as Reply};

thread_local! {
    /// The application, for the function AppKit calls, always on the main thread.
    static APPLICATION: RefCell<Option<AsyncApp>> = const { RefCell::new(None) };
}

type ShouldTerminate = unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> Reply;

/// Has macOS wait for what the user says before it ends the application. Called once, as the
/// application starts.
pub fn ask_before_ending(cx: &App) {
    APPLICATION.set(Some(cx.to_async()));
    let Some(delegate) = AnyClass::get(c"GPUIApplicationDelegate") else {
        return;
    };
    let types = CString::new(format!("{}@:@", Reply::ENCODING)).unwrap_or_default();
    // SAFETY: the function has the arguments and the result that AppKit calls this selector with,
    // as `types` says, and is only handed over as another type. A method can be added to a class
    // that is registered; one that it has already, as in a later GPUI, is left as it is.
    unsafe {
        let function = transmute::<ShouldTerminate, Imp>(should_terminate);
        let class = std::ptr::from_ref(delegate).cast_mut();
        let selector = sel!(applicationShouldTerminate:);
        objc2::ffi::class_addMethod(class, selector, function, types.as_ptr());
    }
}

/// `applicationShouldTerminate:`. AppKit runs the application on until it has the answer.
unsafe extern "C-unwind" fn should_terminate(_: &AnyObject, _: Sel, _: *mut AnyObject) -> Reply {
    let application = APPLICATION.with_borrow(Clone::clone);
    // The user said so already: this is how the command to quit ends the application.
    let Some(cx) = application.filter(|_| !xm_workspace::is_quitting()) else {
        return Reply::TerminateNow;
    };
    // Not here: the application may be in the middle of something.
    cx.spawn(async move |cx| {
        let ends = match cx.update(xm_workspace::ask_before_quitting) {
            Ok(asking) => asking.await,
            Err(_) => true,
        };
        if let Some(main_thread) = MainThreadMarker::new() {
            NSApplication::sharedApplication(main_thread).replyToApplicationShouldTerminate(ends);
        }
    })
    .detach();
    Reply::TerminateLater
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use objc2::msg_send;
    use objc2::rc::Retained;

    use super::*;

    #[gpui::test]
    fn macos_waits_for_the_answer_until_the_user_said_yes(cx: &mut TestAppContext) {
        cx.update(|cx| ask_before_ending(cx));
        // As AppKit does it: by the name of the method.
        let asked = || -> Reply {
            let class = AnyClass::get(c"GPUIApplicationDelegate").unwrap();
            // SAFETY: the method looks at neither the delegate nor what it is given.
            unsafe {
                let delegate: Retained<AnyObject> = msg_send![class, new];
                msg_send![&*delegate, applicationShouldTerminate: std::ptr::null_mut::<AnyObject>()]
            }
        };
        assert_eq!(asked(), Reply::TerminateLater);
        // Also in the middle of something.
        cx.update(|_| assert_eq!(asked(), Reply::TerminateLater));
        cx.run_until_parked();
        cx.update(xm_workspace::quit);
        cx.run_until_parked();
        assert_eq!(asked(), Reply::TerminateNow);
    }
}
