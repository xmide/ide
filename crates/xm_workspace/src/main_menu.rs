//! The main menu button and the window buttons of the title bar, where the system gives
//! neither (decision-39): not on macOS, which has its menu bar and draws the window's
//! buttons itself. [`platform::OWN_TITLE_CONTROLS`] says which.
//!
//! The menu has the commands of the menu bar: the menus the binary gave GPUI, which keeps
//! them on every system. It opens with one row for each menu; a menu that is chosen shows
//! its commands in the same place, and a submenu the same.

use gpui::{
    Action, Context, Div, MouseButton, MouseDownEvent, OwnedMenu, OwnedMenuItem, Pixels, Point,
    Stateful, Window, WindowControlArea, div, point, prelude::*, px,
};
use xm_icons::{Icon, icon};

use crate::{ContextMenuItem, Workspace};

/// Of the menu button and of each window button.
const BUTTON_SIZE: Pixels = px(28.0);
/// Where the menu opens: under its button.
const MENU_AT: Point<Pixels> = point(px(8.0), px(38.0));
/// What the menu button, and the space after it, take at the left of the title bar.
pub(crate) const MENU_BUTTON_WIDTH: Pixels = px(32.0);

/// Opens a part of the main menu in the title bar: all the menus with no numbers, the menu
/// with the first number and, with more, the submenu that is the item with each next one.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = workspace, no_json)]
pub struct OpenMainMenu(pub Vec<usize>);

/// The rows of the part of `menus` at `path`: see [`OpenMainMenu`]. None if there is no
/// such part.
pub(crate) fn main_menu_rows(menus: &[OwnedMenu], path: &[usize]) -> Vec<ContextMenuItem> {
    let opens =
        |name: &str, path: Vec<usize>| ContextMenuItem::new(name.to_owned(), OpenMainMenu(path));
    let Some((first, rest)) = path.split_first() else {
        let menus = menus.iter().enumerate();
        return menus
            .map(|(at, menu)| opens(&menu.name, vec![at]))
            .collect();
    };
    let mut menu = menus.get(*first);
    for at in rest {
        menu = match menu.and_then(|menu| menu.items.get(*at)) {
            Some(OwnedMenuItem::Submenu(menu)) => Some(menu),
            _ => None,
        };
    }
    let items = menu.map(|menu| menu.items.iter().enumerate());
    let rows = items
        .into_iter()
        .flatten()
        .filter_map(|(at, item)| match item {
            OwnedMenuItem::Action { name, action, .. } => {
                Some(ContextMenuItem::boxed(name.clone(), action.boxed_clone()))
            }
            OwnedMenuItem::Submenu(menu) => {
                let inner = path.iter().copied().chain([at]).collect();
                Some(opens(&format!("{}  ›", menu.name), inner))
            }
            // The lines between groups, and what only a system's own menu bar has.
            OwnedMenuItem::Separator | OwnedMenuItem::SystemMenu(_) => None,
        });
    rows.collect()
}

/// What a window button does.
#[derive(Clone, Copy)]
enum WindowButton {
    Minimise,
    Maximise,
    Close,
}

impl Workspace {
    /// The menus of the application.
    fn main_menus(&self, cx: &gpui::App) -> Vec<OwnedMenu> {
        #[cfg(test)]
        if let Some(menus) = &self.test_main_menus {
            return menus.clone();
        }
        cx.get_menus().unwrap_or_default()
    }

    pub(crate) fn open_main_menu(
        &mut self,
        path: &[usize],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = main_menu_rows(&self.main_menus(cx), path);
        if !rows.is_empty() {
            self.open_header_menu(rows, MENU_AT, window, cx);
        }
    }

    pub(crate) fn render_main_menu_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = xm_theme::colors(cx);
        title_button("title-main-menu", cx)
            .mr(MENU_BUTTON_WIDTH - BUTTON_SIZE)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    this.open_main_menu(&[], window, cx);
                    cx.stop_propagation();
                }),
            )
            .child(icon(Icon::Menu, px(18.0), colors.frame_text))
    }

    /// Minimise, maximise and close, in that order.
    pub(crate) fn render_window_buttons(&self, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let buttons = [
            (
                "title-minimise",
                Icon::Minus,
                WindowButton::Minimise,
                WindowControlArea::Min,
            ),
            (
                "title-maximise",
                Icon::Square,
                WindowButton::Maximise,
                WindowControlArea::Max,
            ),
            (
                "title-close",
                Icon::X,
                WindowButton::Close,
                WindowControlArea::Close,
            ),
        ];
        let buttons = buttons.map(|(id, drawing, does, area)| {
            title_button(id, cx)
                // On Windows the system then knows them as its own: it is what gives the
                // layouts offered over the maximise button.
                .window_control_area(area)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        match does {
                            WindowButton::Minimise => window.minimize_window(),
                            // Back to the size it had, if it has all the screen.
                            WindowButton::Maximise => window.zoom_window(),
                            // As Close Window: what is not saved is asked about.
                            WindowButton::Close => this.close_window(window, cx),
                        }
                    }),
                )
                .child(icon(drawing, px(16.0), colors.frame_text))
        });
        div().ml_2().flex().gap_1().children(buttons)
    }
}

/// A button of the title bar, for its icon.
fn title_button(id: &'static str, cx: &gpui::App) -> Stateful<Div> {
    let colors = xm_theme::colors(cx);
    div()
        .id(id)
        .debug_selector(|| id.into())
        .size(BUTTON_SIZE)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.0))
        .cursor_pointer()
        .hover(|style| style.bg(colors.frame_button_background))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Menu, MenuItem};

    gpui::actions!(main_menu_test, [One, Two]);

    #[test]
    fn the_main_menu_has_the_menus_then_the_commands_of_one() {
        let recent = Menu {
            name: "Open Recent".into(),
            items: vec![MenuItem::action("Two", Two)],
        };
        let file = Menu {
            name: "File".into(),
            items: vec![
                MenuItem::action("One", One),
                MenuItem::separator(),
                MenuItem::submenu(recent),
            ],
        };
        let edit = Menu {
            name: "Edit".into(),
            items: Vec::new(),
        };
        let menus = [file.owned(), edit.owned()];
        let rows = |path: &[usize]| {
            let rows = main_menu_rows(&menus, path);
            let row = |row: &ContextMenuItem| (row.label().to_string(), row.action().boxed_clone());
            rows.iter().map(row).collect::<Vec<_>>()
        };
        let is = |(label, action): &(String, Box<dyn Action>), wanted: &str, does: &dyn Action| {
            label == wanted && action.partial_eq(does)
        };

        // The menus; a menu's commands, with no line between them and its submenus marked;
        // a submenu's.
        let all = rows(&[]);
        assert_eq!(all.len(), 2);
        assert!(is(&all[0], "File", &OpenMainMenu(vec![0])));
        assert!(is(&all[1], "Edit", &OpenMainMenu(vec![1])));
        let of_file = rows(&[0]);
        assert_eq!(of_file.len(), 2);
        assert!(is(&of_file[0], "One", &One));
        assert!(is(&of_file[1], "Open Recent  ›", &OpenMainMenu(vec![0, 2])));
        let of_recent = rows(&[0, 2]);
        assert_eq!(of_recent.len(), 1);
        assert!(is(&of_recent[0], "Two", &Two));
        // What is not a menu.
        assert!(rows(&[1]).is_empty() && rows(&[5]).is_empty() && rows(&[0, 0]).is_empty());
    }
}
