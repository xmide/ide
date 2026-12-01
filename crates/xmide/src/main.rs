//! xmide binary: wiring only. It starts the GPUI application and opens the main window.

use gpui::{
    App, Application, Bounds, Context, KeyBinding, Menu, MenuItem, TitlebarOptions, Window,
    WindowBounds, WindowOptions, actions, div, prelude::*, px, rgb, size,
};

actions!(xmide, [Quit]);

/// Placeholder root view; the real shell layout arrives with `xm_workspace`.
struct RootView;

impl Render for RootView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0x1e1e1e))
            .text_color(rgb(0xcccccc))
            .child("xmide")
    }
}

fn main() {
    Application::new().run(|cx: &mut App| {
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.set_menus(vec![Menu {
            name: "xmide".into(),
            items: vec![MenuItem::action("Quit xmide", Quit)],
        }]);

        let bounds = Bounds::centered(None, size(px(1200.0), px(800.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("xmide".into()),
                ..Default::default()
            }),
            window_min_size: Some(size(px(480.0), px(320.0))),
            ..Default::default()
        };
        cx.open_window(options, |_window, cx| cx.new(|_cx| RootView))
            .expect("failed to open the main window");
        cx.activate(true);
    });
}
