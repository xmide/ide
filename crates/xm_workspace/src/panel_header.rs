//! The header of the side panel (decision-39): the project's name, with a menu to change it,
//! and the buttons the panel on screen gives. The side dock draws it over the view of any
//! panel, so those of plugins have it too. While the side dock is hidden, the name and its
//! menu are in the title bar.

use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, App, Context, DismissEvent, Div, FontWeight, MouseButton, MouseDownEvent,
    Pixels, Point, Render, SharedString, Stateful, Window, div, point, prelude::*, px,
};
use xm_icons::{Icon, icon};

use crate::window_frame::SURFACE_BORDER;
use crate::{ContextMenu, ContextMenuItem, OpenFolder, SidePanelRegistry, Workspace};

const SWITCHER_HEIGHT: Pixels = px(28.0);
const PADDING: Pixels = px(10.0);
/// The whole header: the switcher with what is left over and under it.
pub(crate) const HEADER_HEIGHT: Pixels = px(46.0);

/// What a click on a button of a panel does, given the panel's view.
pub type PanelButtonAction = Rc<dyn Fn(&AnyView, &mut Window, &mut App)>;

/// A button a side panel has in the header: see [`SidePanelRegistry::set_buttons`].
#[derive(Clone)]
pub struct PanelButton {
    /// Different from those of the panel's other buttons.
    pub id: SharedString,
    /// What it does, said while the pointer is over it.
    pub title: SharedString,
    pub icon: Icon,
    pub on_click: PanelButtonAction,
}

impl PanelButton {
    /// A button of a panel whose view is a `V`.
    pub fn new<V: Render>(
        id: &'static str,
        title: &'static str,
        icon: Icon,
        on_click: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            icon,
            on_click: Rc::new(move |view, window, cx| {
                if let Ok(view) = view.clone().downcast::<V>() {
                    view.update(cx, |view, cx| on_click(view, window, cx));
                }
            }),
        }
    }
}

/// A few words beside the pointer.
struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        div()
            .debug_selector(|| "tooltip".into())
            .px_2()
            .py_0p5()
            .rounded_sm()
            .border_1()
            .border_color(colors.elevated_border)
            .bg(colors.elevated_background)
            .text_color(colors.text)
            .text_xs()
            .child(self.0.clone())
    }
}

impl Workspace {
    /// The header over the view of the side panel on screen.
    pub(crate) fn render_panel_header(&self, view: &AnyView, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let sizes = xm_theme::sizes(cx);
        let buttons = self.active_panel().and_then(|id| {
            let panel = cx.try_global::<SidePanelRegistry>()?.get(id)?;
            Some(panel.buttons.clone())
        });
        let buttons = buttons.into_iter().flatten().map(|button| {
            let PanelButton {
                id,
                title,
                icon: drawing,
                on_click,
            } = button;
            let (selector, view) = (id.to_string(), view.clone());
            div()
                .id(id)
                .debug_selector(|| selector)
                .size(px(26.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.0))
                .cursor_pointer()
                .hover(|style| style.bg(colors.frame_button_background))
                .tooltip(move |_, cx| cx.new(|_| Tooltip(title.clone())).into())
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    // The keyboard stays where it is, or goes where the panel puts it.
                    cx.stop_propagation();
                    window.prevent_default();
                    on_click(&view, window, cx);
                })
                .child(icon(drawing, px(17.0), colors.text))
        });
        let buttons: Vec<Stateful<Div>> = buttons.collect();
        // Its menu goes under it.
        let menu_at = point(
            sizes.rail_width + SURFACE_BORDER + PADDING,
            sizes.title_bar_height + SURFACE_BORDER + PADDING + SWITCHER_HEIGHT + px(4.0),
        );
        div()
            .h(HEADER_HEIGHT)
            .flex_none()
            .px(PADDING)
            .pt(PADDING)
            .flex()
            .items_start()
            .justify_between()
            .gap_2()
            .child(self.render_project_switcher(menu_at, cx))
            .child(
                div()
                    .h(SWITCHER_HEIGHT)
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(1.0))
                    .children(buttons),
            )
    }

    /// The name of the project. A click opens a menu at `menu_at`.
    pub(crate) fn render_project_switcher(
        &self,
        menu_at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = xm_theme::colors(cx);
        let name = self.project_name();
        let initial = name.and_then(|name| name.chars().next()).map(|first| {
            div()
                .size(px(18.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.0))
                .bg(colors.button_background)
                .text_color(colors.button_foreground)
                .text_size(px(11.0))
                .font_weight(FontWeight::BOLD)
                .child(first.to_uppercase().to_string())
        });
        div()
            .debug_selector(|| "project-switcher".into())
            .h(SWITCHER_HEIGHT)
            // In a narrow panel it gives way to the buttons.
            .min_w_0()
            .overflow_hidden()
            .pl(if initial.is_some() { px(5.0) } else { px(8.0) })
            .pr_2()
            .flex()
            .items_center()
            .gap(px(7.0))
            .rounded(px(7.0))
            .cursor_pointer()
            .bg(colors.frame_button_background)
            .hover(|style| style.bg(colors.frame_selection_background))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                    this.open_project_menu(menu_at, window, cx);
                }),
            )
            .children(initial)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SharedString::from(name.unwrap_or("No folder").to_string())),
            )
            .child(icon(Icon::ChevronDown, px(14.0), colors.text))
    }

    fn open_project_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = vec![ContextMenuItem::new("Open Folder...", OpenFolder)];
        let focused = window.focused(cx);
        let menu = cx.new(|cx| ContextMenu::new(items, position, window, cx));
        let subscription = cx.subscribe_in(
            &menu,
            window,
            move |this, menu, _: &DismissEvent, window, cx| {
                // Not a menu opened since, by a click that closed this one.
                let open = this.project_menu.as_ref();
                if open.is_some_and(|(open, _)| open == menu) {
                    this.project_menu = None;
                    // The keyboard back where it was: the chosen action starts from there.
                    focused.as_ref().unwrap_or(&this.focus_handle).focus(window);
                    cx.notify();
                }
            },
        );
        self.project_menu = Some((menu, subscription));
        cx.notify();
    }

    pub(crate) fn render_project_menu(&self, cx: &App) -> Option<AnyElement> {
        let (menu, _) = self.project_menu.as_ref()?;
        Some(ContextMenu::overlay(menu, cx))
    }
}
