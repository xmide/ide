//! The Services menu of macOS: it gives the selected text of the editor to other
//! applications, and puts what they answer in its place.
//!
//! AppKit asks the view that has the keyboard, and those around it, whether it has something
//! for a service ([`valid_requestor`]); when one is chosen, it asks for the text
//! ([`write_selection`]) and gives back the answer ([`read_selection`]). GPUI 0.2.2 does not
//! answer any of the three, so they are added to the class of its views here.

#![expect(
    unsafe_code,
    reason = "AppKit calls these functions, added to a class of GPUI, with raw pointers"
)]

use std::cell::RefCell;
use std::ffi::{CStr, CString};
use std::mem::transmute;

use gpui::{App, AsyncApp, Context};
use objc2::encode::Encode;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{MainThreadMarker, msg_send, sel};
use objc2_app_kit::{NSApplication, NSPasteboard};
use objc2_foundation::{NSArray, NSString};
use xm_editor::Editor;

/// The type of plain text, and the name it had before, which some services still ask for.
const TEXT_TYPES: [&str; 2] = ["public.utf8-plain-text", "NSStringPboardType"];

thread_local! {
    /// The application, for the functions AppKit calls, always on the main thread.
    static APPLICATION: RefCell<Option<AsyncApp>> = const { RefCell::new(None) };
}

type ValidRequestor = unsafe extern "C-unwind" fn(
    &AnyObject,
    Sel,
    *const NSString,
    *const NSString,
) -> *mut AnyObject;
type WriteSelection =
    unsafe extern "C-unwind" fn(&AnyObject, Sel, &NSPasteboard, &NSArray<NSString>) -> Bool;
type ReadSelection = unsafe extern "C-unwind" fn(&AnyObject, Sel, &NSPasteboard) -> Bool;

/// Makes the text of the editors available to services. Called once, as the application
/// starts.
pub fn offer_text(cx: &App) {
    APPLICATION.set(Some(cx.to_async()));
    let Some(view) = AnyClass::get(c"GPUIView") else {
        return;
    };
    // SAFETY: each function has the arguments and the result AppKit calls its selector with.
    // They only change type to be handed over: AppKit calls them as what they are.
    let functions = unsafe {
        [
            (
                sel!(validRequestorForSendType:returnType:),
                transmute::<ValidRequestor, Imp>(valid_requestor),
                "@@:@@".to_string(),
            ),
            (
                sel!(writeSelectionToPasteboard:types:),
                transmute::<WriteSelection, Imp>(write_selection),
                format!("{}@:@@", Bool::ENCODING),
            ),
            (
                sel!(readSelectionFromPasteboard:),
                transmute::<ReadSelection, Imp>(read_selection),
                format!("{}@:@", Bool::ENCODING),
            ),
        ]
    };
    for (selector, function, types) in functions {
        let types = CString::new(types).unwrap_or_default();
        let types: &CStr = &types;
        // SAFETY: methods can be added to a class that is registered, and `types` says what
        // each one takes and returns. A method the class has already is left as it is.
        unsafe {
            let class = std::ptr::from_ref(view).cast_mut();
            objc2::ffi::class_addMethod(class, selector, function, types.as_ptr());
        }
    }
    // AppKit lists only the services for the types an application says it has.
    if let Some(main_thread) = MainThreadMarker::new() {
        let types = NSArray::from_retained_slice(&TEXT_TYPES.map(NSString::from_str));
        NSApplication::sharedApplication(main_thread)
            .registerServicesMenuSendTypes_returnTypes(&types, &types);
    }
}

fn is_text(kind: &NSString) -> bool {
    TEXT_TYPES.contains(&kind.to_string().as_str())
}

/// Does `act` with the editor that has the keyboard, if one has.
fn with_editor<R>(act: impl FnOnce(&mut Editor, &mut Context<Editor>) -> R) -> Option<R> {
    let mut application = APPLICATION.with_borrow(Clone::clone)?;
    Editor::with_focused(&mut application, act)
}

/// `validRequestorForSendType:returnType:`: who has text of the type `sent` for a service
/// and takes text of the type `returned` from it; null is for a service that takes nothing,
/// or returns nothing. This view, if its editor does, or whoever comes after it.
unsafe extern "C-unwind" fn valid_requestor(
    this: &AnyObject,
    _: Sel,
    sent: *const NSString,
    returned: *const NSString,
) -> *mut AnyObject {
    // SAFETY: AppKit gives strings that live during the call, or null.
    let (gives, takes) = unsafe { (sent.as_ref(), returned.as_ref()) };
    let of_text = gives.is_none_or(is_text) && takes.is_none_or(is_text);
    let can = of_text
        && with_editor(|editor, _| {
            (gives.is_none() || editor.selected_text().is_some())
                && (takes.is_none() || !editor.is_read_only())
        })
        .unwrap_or(false);
    if can && (gives.is_some() || takes.is_some()) {
        return std::ptr::from_ref(this).cast_mut();
    }
    // What a view does that has nothing to offer: it asks the next one.
    // SAFETY: `this` is a view, so it has a next responder or null, and that one answers the
    // same question, with an object or null.
    unsafe {
        let next: *mut AnyObject = msg_send![this, nextResponder];
        match next.as_ref() {
            Some(next) => msg_send![next, validRequestorForSendType: sent, returnType: returned],
            None => std::ptr::null_mut(),
        }
    }
}

/// `writeSelectionToPasteboard:types:`: puts the selected text on `pasteboard`, where the
/// service takes it from.
unsafe extern "C-unwind" fn write_selection(
    _: &AnyObject,
    _: Sel,
    pasteboard: &NSPasteboard,
    types: &NSArray<NSString>,
) -> Bool {
    let wanted: Vec<_> = types.iter().filter(|kind| is_text(kind)).collect();
    let text = with_editor(|editor, _| editor.selected_text()).flatten();
    let Some(text) = text.filter(|_| !wanted.is_empty()) else {
        return Bool::NO;
    };
    let text = NSString::from_str(&text);
    pasteboard.clearContents();
    let written = wanted
        .iter()
        .filter(|kind| pasteboard.setString_forType(&text, kind));
    Bool::new(written.count() > 0)
}

/// `readSelectionFromPasteboard:`: puts the text a service returned on `pasteboard` in place
/// of the selection.
unsafe extern "C-unwind" fn read_selection(
    _: &AnyObject,
    _: Sel,
    pasteboard: &NSPasteboard,
) -> Bool {
    let mut texts = TEXT_TYPES
        .iter()
        .filter_map(|kind| pasteboard.stringForType(&NSString::from_str(kind)));
    let Some(text) = texts.next().map(|text| text.to_string()) else {
        return Bool::NO;
    };
    let replaced = with_editor(|editor, cx| {
        let writable = !editor.is_read_only();
        editor.replace_selection(&text, cx);
        writable
    });
    Bool::new(replaced.unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext};
    use objc2::rc::Retained;

    use super::*;

    /// A view as those of GPUI, asked as AppKit does: by the names of its methods.
    struct View(Retained<AnyObject>);

    impl View {
        fn new() -> Self {
            let class = AnyClass::get(c"GPUIView").unwrap();
            // SAFETY: an instance that is not initialised is only asked what does not
            // depend on its state, but for `nextResponder`, which is null in zeroed memory.
            // It is retained once more, so never freed: GPUI would look for its window.
            let view: *mut AnyObject = unsafe { msg_send![class, alloc] };
            Self(unsafe { Retained::retain(view) }.unwrap())
        }

        fn is_for(&self, sent: Option<&str>, returned: Option<&str>) -> bool {
            let [sent, returned] = [sent, returned].map(|it| it.map(NSString::from_str));
            let (sent, returned) = (sent.as_deref(), returned.as_deref());
            // SAFETY: the arguments and the result are those of the method.
            let who: *mut AnyObject = unsafe {
                msg_send![&*self.0, validRequestorForSendType: sent, returnType: returned]
            };
            assert!(who.is_null() || std::ptr::eq(who, &*self.0));
            !who.is_null()
        }

        fn writes(&self, pasteboard: &NSPasteboard, kind: &str) -> bool {
            let types = NSArray::from_retained_slice(&[NSString::from_str(kind)]);
            // SAFETY: as above.
            unsafe { msg_send![&*self.0, writeSelectionToPasteboard: pasteboard, types: &*types] }
        }

        fn reads(&self, pasteboard: &NSPasteboard) -> bool {
            // SAFETY: as above.
            unsafe { msg_send![&*self.0, readSelectionFromPasteboard: pasteboard] }
        }
    }

    #[gpui::test]
    fn services_get_the_selection_and_their_answer_replaces_it(cx: &mut TestAppContext) {
        cx.update(|cx| {
            xm_theme::init(cx);
            offer_text(cx);
        });
        let (view, text) = (View::new(), Some(TEXT_TYPES[0]));
        assert!(!view.is_for(text, None), "there is no editor");
        let (editor, cx) =
            cx.add_window_view(|window, cx| Editor::new("one two".into(), window, cx));
        editor.update_in(cx, |editor, window, cx| {
            window.activate_window();
            window.focus(&gpui::Focusable::focus_handle(editor, cx));
        });
        cx.run_until_parked();
        let shown = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, _| editor.buffer().text().to_string())
        };
        let own = NSPasteboard::pasteboardWithUniqueName();

        // Nothing is selected: nothing to send, but a place to put text.
        assert!(!view.is_for(text, None) && !view.is_for(text, text));
        assert!(view.is_for(None, text) && !view.is_for(None, None));
        assert!(!view.writes(&own, TEXT_TYPES[0]));

        editor.update(cx, |editor, cx| {
            editor.set_selections(xm_text::Selection::new(4, 7).into(), cx)
        });
        for kind in TEXT_TYPES {
            assert!(view.is_for(Some(kind), None) && view.is_for(Some(kind), Some(kind)));
            assert!(view.writes(&own, kind));
            let written = own.stringForType(&NSString::from_str(kind)).unwrap();
            assert_eq!(written.to_string(), "two");
        }
        assert!(!view.is_for(Some("public.png"), None) && !view.is_for(text, Some("public.png")));
        assert!(!view.writes(&own, "public.png"));

        // What the service answers, in one step to undo.
        own.clearContents();
        assert!(!view.reads(&own), "there is no text");
        own.setString_forType(
            &NSString::from_str("TWÓ 🙂"),
            &NSString::from_str(TEXT_TYPES[0]),
        );
        assert!(view.reads(&own));
        assert_eq!(shown(cx), "one TWÓ 🙂");
        editor.update(cx, |editor, cx| editor.undo(cx));
        assert_eq!(shown(cx), "one two");

        // One that is only read gives its text and takes none.
        editor.update(cx, |editor, _| editor.set_read_only(true));
        assert!(view.is_for(text, None) && !view.is_for(text, text));
        assert!(!view.reads(&own));
        assert_eq!(shown(cx), "one two");

        // Asked while the application is busy: no answer, and no crash.
        editor.update(cx, |_, _| assert!(!view.is_for(text, None)));
        // The keyboard is elsewhere.
        cx.update(|window, _| window.blur());
        assert!(!view.is_for(text, None));
    }
}
