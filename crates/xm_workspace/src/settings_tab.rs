//! The Settings tab: every setting there is, by category, with what it does and its value
//! for the user or in the project. Made from the settings' registry, so a setting shows by
//! being registered.

use std::path::Path;
use std::sync::Arc;

use gpui::{
    App, Context, Div, Entity, FocusHandle, Focusable, FontWeight, SharedString, Stateful,
    Subscription, WeakEntity, Window, div, prelude::*, px,
};
use xm_editor::{Editor, EditorEvent};
use xm_settings::{Setting, Settings};

use crate::Workspace;
use crate::custom_editors::CustomEditorView;

/// Whose settings are shown: each has a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    User,
    Project,
}

/// A setting as it is listed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub category: SharedString,
    pub title: SharedString,
    pub key: SharedString,
    pub description: SharedString,
    /// Its value in the scope, wherever it comes from.
    pub value: SharedString,
    /// Its default, if the file of the scope gives it a value.
    pub modified_from: Option<SharedString>,
}

pub(crate) struct SettingsTab {
    workspace: WeakEntity<Workspace>,
    scope: Scope,
    query: Entity<Editor>,
    /// The category chosen at the left. `None` shows all.
    category: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for SettingsTab {
    /// The search field has the keyboard.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.query.focus_handle(cx)
    }
}

impl SettingsTab {
    fn new(workspace: WeakEntity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder("Search settings");
            editor
        });
        let edited = cx.subscribe(&query, |_, _, event, cx| {
            if matches!(event, EditorEvent::Edited) {
                cx.notify();
            }
        });
        let settings = Settings::global(cx);
        let changed = settings.map(|all| cx.subscribe(&all, |_, _, _, cx| cx.notify()));
        Self {
            workspace,
            scope: Scope::User,
            query,
            category: None,
            _subscriptions: std::iter::once(edited).chain(changed).collect(),
        }
    }

    /// The project of the window, if it has one.
    fn project(&self, cx: &App) -> Option<Arc<Path>> {
        let workspace = self.workspace.upgrade()?;
        workspace.read(cx).settings_project.clone()
    }

    /// The settings that match what is searched, of every category, by key.
    pub(crate) fn found(&self, cx: &App) -> Vec<Row> {
        let Some(settings) = Settings::global(cx) else {
            return Vec::new();
        };
        let settings = settings.read(cx);
        let project = self.project(cx).filter(|_| self.scope == Scope::Project);
        let query = self.query.read(cx).buffer().text().to_lowercase();
        let row = |setting: &Setting| {
            let (category, title) = names(&setting.key);
            let text = format!("{} {category} {title} {}", setting.key, setting.description);
            let text = text.to_lowercase();
            // Every word, in any order.
            if !query.split_whitespace().all(|word| text.contains(word)) {
                return None;
            }
            let place = project.as_deref();
            let modified = settings.set_in(&setting.key, place).is_some();
            let value = settings.value(&setting.key, place)?;
            Some(Row {
                category: category.into(),
                title: title.into(),
                key: setting.key.clone(),
                description: setting.description.clone(),
                value: value.to_string().into(),
                modified_from: modified.then(|| setting.default.to_string().into()),
            })
        };
        settings.registry().all().filter_map(row).collect()
    }

    /// Those of `found` that are in the chosen category, or all if none of them is: what is
    /// found always shows.
    pub(crate) fn listed(&self, found: Vec<Row>) -> Vec<Row> {
        let chosen = |row: &Row| Some(&row.category) == self.category.as_ref();
        match found.iter().any(chosen) {
            true => found.into_iter().filter(chosen).collect(),
            false => found,
        }
    }

    fn render_header(&self, has_project: bool, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let scopes = [(Scope::User, "User"), (Scope::Project, "Project")];
        let scopes = scopes
            .into_iter()
            .filter(|(scope, _)| *scope == Scope::User || has_project)
            .map(|(scope, label)| {
                let chosen = scope == self.scope;
                div()
                    .id(label)
                    .debug_selector(move || format!("settings-scope-{label}"))
                    .py(px(5.0))
                    .border_b_2()
                    .border_color(match chosen {
                        true => colors.accent,
                        false => gpui::transparent_black(),
                    })
                    .when(!chosen, |tab| tab.text_color(colors.text_muted))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.scope = scope;
                        cx.notify();
                    }))
                    .child(label)
            });
        let open = xm_theme::button(false, cx)
            .id("settings-open-file")
            .debug_selector(|| "settings-open-file".into())
            .on_click(cx.listener(|this, _, window, cx| {
                let scope = this.scope;
                let _ = this.workspace.update(cx, |workspace, cx| {
                    workspace.open_settings_file(scope, window, cx);
                });
            }))
            .child("Open Settings File");
        let scopes = div().flex_1().flex().gap(px(18.0)).children(scopes);
        div()
            .flex_none()
            .px(px(24.0))
            .pt(px(16.0))
            .pb(px(10.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(xm_theme::field(cx).w_full().child(self.query.clone()))
            .child(div().flex().items_center().child(scopes).child(open))
    }

    /// The categories that have something to show, with how many settings.
    fn render_categories(&self, rows: &[Row], cx: &mut Context<Self>) -> Stateful<Div> {
        let mut categories: Vec<(Option<SharedString>, usize)> = vec![(None, rows.len())];
        for row in rows {
            match categories.last_mut() {
                Some((Some(last), count)) if *last == row.category => *count += 1,
                _ => categories.push((Some(row.category.clone()), 1)),
            }
        }
        let muted = xm_theme::colors(cx).text_muted;
        let entries = categories.into_iter().map(|(category, count)| {
            let label = category.clone().unwrap_or_else(|| "All settings".into());
            xm_theme::popup_row(category == self.category, cx)
                .id(label.clone())
                .debug_selector(|| format!("settings-category-{label}"))
                .h(xm_theme::sizes(cx).row_height)
                .gap_2()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.category = category.clone();
                    cx.notify();
                }))
                .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                .child(div().text_color(muted).child(count.to_string()))
        });
        let entries: Vec<_> = entries.collect();
        div()
            .id("settings-categories")
            .w(px(180.0))
            .flex_none()
            .h_full()
            .px(px(14.0))
            .overflow_y_scroll()
            .children(entries)
    }
}

/// The category and the title of a setting, from its key: `editor.font_size` is "Font Size"
/// of "Editor".
fn names(key: &str) -> (String, String) {
    let words = |text: &str| {
        let words = text.split(['_', '.']).map(|word| {
            let mut letters = word.chars();
            let first = letters.next().map(|first| first.to_uppercase().to_string());
            first.unwrap_or_default() + letters.as_str()
        });
        words.collect::<Vec<_>>().join(" ")
    };
    match key.split_once('.') {
        Some((category, name)) => (words(category), words(name)),
        None => ("General".into(), words(key)),
    }
}

fn render_row(row: Row, cx: &App) -> Div {
    let colors = xm_theme::colors(cx);
    let modified = row.modified_from.is_some();
    let (shown, marked) = (row.key.clone(), row.key.clone());
    let small = || div().text_size(px(12.0)).text_color(colors.text_muted);
    div()
        .debug_selector(move || format!("setting-{shown}"))
        .flex_none()
        .pl(px(12.0))
        .py(px(10.0))
        .border_l_2()
        .border_color(match modified {
            true => colors.accent,
            false => gpui::transparent_black(),
        })
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(
            div()
                .flex()
                .items_baseline()
                .gap_2()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(row.title))
                .child(small().child(row.key)),
        )
        .child(div().text_color(colors.text_muted).child(row.description))
        .child(
            div()
                .flex()
                .items_baseline()
                .gap_2()
                .child(row.value)
                .children(row.modified_from.map(|default| {
                    small()
                        .debug_selector(move || format!("setting-modified-{marked}"))
                        .child(format!("Modified. Default: {default}"))
                })),
        )
}

impl Render for SettingsTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let has_project = self.project(cx).is_some();
        if !has_project {
            self.scope = Scope::User;
        }
        let found = self.found(cx);
        // A search that finds nothing in the chosen category goes back to all of them.
        if !found
            .iter()
            .any(|it| Some(&it.category) == self.category.as_ref())
        {
            self.category = None;
        }
        let header = self.render_header(has_project, cx);
        let categories = self.render_categories(&found, cx);
        let mut list = Vec::new();
        let mut last = None;
        for row in self.listed(found) {
            if last.as_ref() != Some(&row.category) {
                let heading = div().flex_none().pt(px(8.0)).text_size(px(18.0));
                let heading = heading.font_weight(FontWeight::BOLD);
                list.push(heading.child(row.category.clone()));
                last = Some(row.category.clone());
            }
            list.push(render_row(row, cx));
        }
        if list.is_empty() {
            let nothing = div().text_color(colors.text_muted);
            list.push(nothing.child("No settings found"));
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.editor_background)
            .text_color(colors.text)
            .text_size(px(13.0))
            .child(header)
            .child(
                div().flex_1().min_h_0().flex().child(categories).child(
                    div()
                        .id("settings-list")
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_y_scroll()
                        .px(px(14.0))
                        .pb(px(24.0))
                        .flex()
                        .flex_col()
                        .children(list),
                ),
            )
    }
}

impl Workspace {
    /// Preferences: Open Settings. Goes to the Settings tab, opened first if there is none.
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.settings_tab.as_ref().and_then(WeakEntity::upgrade);
        let open = open.map(|tab| tab.entity_id());
        if let Some(view) = open.filter(|view| self.pane_of(*view, cx).is_some()) {
            return self.show_tab(view, window, cx);
        }
        let workspace = cx.weak_entity();
        let tab = cx.new(|cx| SettingsTab::new(workspace, window, cx));
        self.settings_tab = Some(tab.downgrade());
        let built = CustomEditorView::new(tab, cx);
        self.open_view_tab("Settings", built, window, cx);
    }
}
