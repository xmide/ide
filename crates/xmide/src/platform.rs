//! The parts of the binary that depend on the operating system.

#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(not(target_os = "macos"))]
pub use other::*;

#[cfg(target_os = "macos")]
mod ending;
#[cfg(target_os = "macos")]
mod services;

/// Shows the xmide icon for the running application: in the Dock and the application
/// switcher. Without it, a binary started outside an application bundle (`cargo run`) gets the
/// system's generic icon.
#[cfg(target_os = "macos")]
pub fn set_app_icon() {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    /// With the margin and rounded corners of a macOS application icon. 512 x 512 is enough for a
    /// magnified Dock; AppKit keeps the image decoded, and 1024 x 1024 took 32 MB.
    /// Scaled from `app-icon-1024.png`, which is there to make other sizes from.
    const ICON: &[u8] = include_bytes!("../assets/app-icon.png");

    // Only the main thread may talk to AppKit; elsewhere the generic icon stays.
    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    let Some(icon) = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(ICON)) else {
        return;
    };
    let application = NSApplication::sharedApplication(main_thread);
    // SAFETY: called on the main thread, with a valid image that the application retains.
    #[expect(
        unsafe_code,
        reason = "the binding marks every AppKit setter of an object unsafe"
    )]
    unsafe {
        application.setApplicationIconImage(Some(&icon));
    }
}

/// Shows the xmide icon for the running application. Nothing to do on this system: the icon
/// comes from how the application is installed.
#[cfg(not(target_os = "macos"))]
pub fn set_app_icon() {}

/// What every application of macOS has in its own menu.
#[cfg(target_os = "macos")]
mod macos {
    use gpui::{App, MenuItem, SystemMenuType, actions};
    use objc2::{MainThreadMarker, runtime::AnyObject};
    use objc2_app_kit::{
        NSAboutPanelOptionApplicationIcon, NSAboutPanelOptionApplicationName,
        NSAboutPanelOptionApplicationVersion, NSApplication, NSControlStateValueOn,
    };
    use objc2_foundation::{NSDictionary, NSString};
    use xm_actions::{ActionRegistry, DuplicateActionId, Keymap};

    actions!(xmide, [Hide, HideOthers, ShowAll]);

    pub fn register_actions(registry: &mut ActionRegistry) -> Result<(), DuplicateActionId> {
        registry.register("app.hide", "Hide xmide", Hide)?;
        registry.register("app.hide_others", "Hide Others", HideOthers)?;
        registry.register("app.show_all", "Show All Applications", ShowAll)
    }

    pub fn bind_keys(keymap: Keymap) -> Keymap {
        keymap
            .bind("cmd-h", "app.hide")
            .bind("cmd-alt-h", "app.hide_others")
    }

    pub fn handle_actions(cx: &mut App) {
        cx.on_action(|_: &Hide, cx| cx.hide());
        cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
        cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
        super::services::offer_text(cx);
        super::ending::ask_before_ending(cx);
    }

    /// The items between those of xmide and Quit.
    pub fn application_items() -> Vec<MenuItem> {
        vec![
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Hide xmide", Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
        ]
    }

    /// Puts a check mark on items of the menu bar, each given by its menu, its submenu and its
    /// name, after the menus were set.
    pub fn check(items: &[[&str; 3]]) {
        let Some(main_thread) = MainThreadMarker::new() else {
            return;
        };
        let Some(bar) = NSApplication::sharedApplication(main_thread).mainMenu() else {
            return;
        };
        for path in items {
            let [menu, submenu, name] = path.map(NSString::from_str);
            let menu = bar.itemWithTitle(&menu).and_then(|it| it.submenu());
            let submenu = menu.and_then(|it| it.itemWithTitle(&submenu)?.submenu());
            if let Some(item) = submenu.and_then(|it| it.itemWithTitle(&name)) {
                item.setState(NSControlStateValueOn);
            }
        }
    }

    /// The system's own panel. Outside an application bundle it knows neither the name nor the
    /// icon, so it is given both.
    pub fn show_about(version: &str, _: &mut App) {
        let Some(main_thread) = MainThreadMarker::new() else {
            return;
        };
        let application = NSApplication::sharedApplication(main_thread);
        let (name, version) = (NSString::from_str("xmide"), NSString::from_str(version));
        // SAFETY: the keys are constants of AppKit, and each has the value it asks for: two
        // strings and an image.
        #[expect(
            unsafe_code,
            reason = "the binding cannot check the types of the options"
        )]
        unsafe {
            let mut keys = vec![
                NSAboutPanelOptionApplicationName,
                NSAboutPanelOptionApplicationVersion,
            ];
            let mut values: Vec<&AnyObject> = vec![&name, &version];
            let icon = application.applicationIconImage();
            if let Some(icon) = &icon {
                keys.push(NSAboutPanelOptionApplicationIcon);
                values.push(icon);
            }
            let options = NSDictionary::from_slices(&keys, &values);
            application.orderFrontStandardAboutPanelWithOptions(&options);
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod other {
    use gpui::{App, MenuItem};
    use xm_actions::{ActionRegistry, DuplicateActionId, Keymap};
    use xm_workspace::{Notification, NotificationLevel, notify};

    pub fn register_actions(_: &mut ActionRegistry) -> Result<(), DuplicateActionId> {
        Ok(())
    }

    pub fn bind_keys(keymap: Keymap) -> Keymap {
        keymap
    }

    pub fn handle_actions(_: &mut App) {}

    pub fn application_items() -> Vec<MenuItem> {
        Vec::new()
    }

    /// The menus are not shown on this system yet: the mark is for what will show them
    /// (TASK-97).
    pub fn check(_: &[[&str; 3]]) {}

    /// The name and the version, in a notification.
    pub fn show_about(version: &str, cx: &mut App) {
        let text = format!("Version {version}");
        notify(
            Notification::new(NotificationLevel::Info, "xmide", text),
            cx,
        );
    }
}
