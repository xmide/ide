//! The order of the panels on the rail, which the user changes by dragging them: an entry
//! of the rail, or a row of the menu of More, onto an entry of the rail, whose place it
//! takes. The IDE's panels and those of plugins are two groups, and a panel stays in its
//! own.
//!
//! The order is one for the whole application: every window has it, and it is written
//! beside the sessions for the next run ([`xm_project::RailOrder`]). It names the panels
//! there were when something was last dragged; one it does not name, as that of a plugin
//! installed since, comes after those of its group that it does, in the order they were
//! registered.

use gpui::{App, Context, Global, SharedString, Window, div, prelude::*, px};

use crate::activity_bar::PanelDock;
use crate::rail::render_panel_icon;
use crate::session::SessionStore;
use crate::{PanelIcon, SidePanel, Workspace};

/// The ids of the panels, in the order the user gave them.
#[derive(Default)]
pub(crate) struct RailOrder(Vec<SharedString>);

impl Global for RailOrder {}

/// What is carried while a panel is dragged, and drawn under the pointer.
#[derive(Clone)]
pub(crate) struct DraggedPanel {
    pub(crate) id: SharedString,
    pub(crate) title: SharedString,
    pub(crate) icon: PanelIcon,
}

impl Render for DraggedPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        xm_theme::popup(cx)
            .px(px(10.0))
            .py(px(6.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .text_color(colors.text)
            .child(render_panel_icon(&self.icon, px(18.0), colors.text, cx))
            .child(div().child(self.title.clone()))
    }
}

/// Whether a panel is one of the IDE's, and not of a plugin: its group on the rail.
pub(crate) fn is_built_in(panel: &SidePanel) -> bool {
    matches!(panel.icon, PanelIcon::Drawing(_))
}

/// The order written the last time, if this run has not read it yet.
pub(crate) fn read_rail_order(cx: &mut App) {
    if cx.has_global::<RailOrder>() {
        return;
    }
    let sessions = cx.try_global::<SessionStore>().map(|store| store.0.clone());
    let saved = sessions.and_then(|sessions| xm_project::RailOrder::load(&sessions));
    let panels = saved.map(|saved| saved.panels).unwrap_or_default();
    cx.set_global(RailOrder(panels.into_iter().map(Into::into).collect()));
}

/// `panels`, which are as they were registered, in the order the user gave them.
pub(crate) fn in_order(mut panels: Vec<SidePanel>, cx: &App) -> Vec<SidePanel> {
    let order = cx.try_global::<RailOrder>();
    let order = order.map(|order| order.0.as_slice()).unwrap_or_default();
    let place = |panel: &SidePanel| order.iter().position(|id| *id == panel.id);
    // Those it does not name stay as they were, after the others.
    panels.sort_by_key(|panel| place(panel).unwrap_or(usize::MAX));
    panels
}

/// `panels`, each with whether it is one of the IDE's, after the one called `dragged` is
/// put at the place of `target`: before it if it comes from further down, after it if from
/// further up. `None` if nothing is to change: they are the same one, or of two groups.
fn moved<'a>(panels: &[(&'a str, bool)], dragged: &str, target: &str) -> Option<Vec<&'a str>> {
    let place = |id: &str| panels.iter().position(|(panel, _)| *panel == id);
    let (from, to) = (place(dragged)?, place(target)?);
    if from == to || panels[from].1 != panels[to].1 {
        return None;
    }
    let mut ids: Vec<&str> = panels.iter().map(|(id, _)| *id).collect();
    let id = ids.remove(from);
    ids.insert(to, id);
    Some(ids)
}

impl Workspace {
    /// The panel `dragged` was dropped on the entry of `target`: it takes its place, in
    /// every window, from now on.
    pub(crate) fn move_rail_panel(
        &mut self,
        dragged: &SharedString,
        target: &SharedString,
        cx: &mut Context<Self>,
    ) {
        // Whatever it was dragged from: the menu of More goes.
        self.header_menu = None;
        cx.notify();
        // All of them, also those that are not for this folder: they keep their places.
        let registry = crate::activity_bar::panel_registry(PanelDock::Side, cx);
        let all: Vec<SidePanel> = registry
            .into_iter()
            .flat_map(|all| all.iter())
            .cloned()
            .collect();
        let all = in_order(all, cx);
        let panels: Vec<(&str, bool)> = all
            .iter()
            .map(|it| (it.id.as_ref(), is_built_in(it)))
            .collect();
        let Some(order) = moved(&panels, dragged, target) else {
            return;
        };
        let panels: Vec<String> = order.into_iter().map(str::to_owned).collect();
        if let Some(sessions) = cx.try_global::<SessionStore>() {
            let saved = xm_project::RailOrder {
                panels: panels.clone(),
            };
            if let Err(error) = saved.save(&sessions.0) {
                eprintln!("xmide: cannot remember the order of the rail: {error}");
            }
        }
        cx.set_global(RailOrder(panels.into_iter().map(Into::into).collect()));
        cx.refresh_windows();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dragged_panel_takes_the_place_of_the_one_it_is_dropped_on() {
        let panels = [
            ("explorer", true),
            ("search", true),
            ("debug", true),
            ("one", false),
            ("two", false),
        ];
        let moved = |dragged, target| moved(&panels, dragged, target);
        // From further down: before it. From further up: after it.
        let up = ["debug", "explorer", "search", "one", "two"];
        assert_eq!(moved("debug", "explorer").unwrap(), up);
        let down = ["search", "debug", "explorer", "one", "two"];
        assert_eq!(moved("explorer", "debug").unwrap(), down);
        let plugins = ["explorer", "search", "debug", "two", "one"];
        assert_eq!(moved("two", "one").unwrap(), plugins);
        // Not onto itself, across the line, or what is not there.
        assert_eq!(moved("search", "search"), None);
        assert_eq!(moved("search", "one"), None);
        assert_eq!(moved("two", "debug"), None);
        assert_eq!(moved("nobody", "debug"), None);
    }
}
