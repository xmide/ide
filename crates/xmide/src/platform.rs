//! The parts of the binary that depend on the operating system.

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
