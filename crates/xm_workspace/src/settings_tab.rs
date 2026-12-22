//! The Settings tab: every setting there is, by category, with what it does and its value
//! for the user or in the project, in a control that changes it. Made from the settings'
//! registry, so a setting shows by being registered.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use xm_theme::OneLine;

use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, FontWeight, KeyDownEvent,
    SharedString, Stateful, Subscription, WeakEntity, Window, div, prelude::*, px,
};
use xm_editor::{Editor, EditorEvent};
use xm_settings::{Kind, Setting, Settings, Value};

use crate::Workspace;
use crate::custom_editors::CustomEditorView;
use crate::go_to_file::check_box;

/// Whose settings are shown: each has a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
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
    pub kind: Kind,
    /// Its value in the scope, wherever it comes from.
    pub value: Value,
    /// Its default, if the file of the scope gives it a value.
    pub modified_from: Option<SharedString>,
}

impl Row {
    /// What its text field has while nothing is typed, if it has one: the value or, for a
    /// list or a map, nothing, as the field is for one more.
    fn field_text(&self) -> Option<String> {
        match (&self.kind, &self.value) {
            (Kind::Bool | Kind::Choice(_), _) => None,
            (Kind::List | Kind::Map { .. }, _) => Some(String::new()),
            (_, Value::Text(text)) => Some(text.clone()),
            (_, value) => Some(value.to_string()),
        }
    }
}

/// The text field of a setting.
struct Field {
    editor: Entity<Editor>,
    /// The text it was given. `None` to give it again: what is typed is dropped.
    given: Option<String>,
    _blur: Subscription,
}

pub(crate) struct SettingsTab {
    workspace: WeakEntity<Workspace>,
    scope: Scope,
    query: Entity<Editor>,
    /// The category chosen at the left. `None` shows all.
    category: Option<SharedString>,
    /// The text fields of the settings that were listed in this scope, by key.
    fields: HashMap<SharedString, Field>,
    /// Why what is in a control was not taken, by key.
    refused: HashMap<SharedString, String>,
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
            fields: HashMap::new(),
            refused: HashMap::new(),
            _subscriptions: std::iter::once(edited).chain(changed).collect(),
        }
    }

    /// Shows the settings that match `query`, of every category.
    fn search(&mut self, query: &str, cx: &mut Context<Self>) {
        let document = self.query.read(cx).document().clone();
        document.update(cx, |document, cx| document.reload(query, cx));
        self.category = None;
        cx.notify();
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
        let project = self.place(cx);
        let query = self.query.read(cx).buffer().text().to_lowercase();
        let row = |setting: &Setting| {
            let (category, title) =
                names(&setting.key, settings.registry().plugin_of(&setting.key));
            let text = format!("{} {category} {title} {}", setting.key, setting.description);
            let text = text.to_lowercase();
            // Every word, in any order.
            if !query.split_whitespace().all(|word| text.contains(word)) {
                return None;
            }
            let place = project.as_deref();
            let modified = settings.set_in(&setting.key, place).is_some();
            let value = match setting.kind {
                Kind::Map { .. } => Value::Map(settings.map(&setting.key, place)),
                _ => settings.value(&setting.key, place)?.clone(),
            };
            Some(Row {
                category: category.into(),
                title: title.into(),
                key: setting.key.clone(),
                description: setting.description.clone(),
                kind: setting.kind.clone(),
                value,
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

    /// What was not taken, and why, for tests.
    #[cfg(test)]
    pub(crate) fn refused(&self) -> Vec<(String, String)> {
        let all = self.refused.iter();
        all.map(|(key, why)| (key.to_string(), why.clone()))
            .collect()
    }

    /// The project the values are of, or `None` for the user's.
    fn place(&self, cx: &App) -> Option<Arc<Path>> {
        self.project(cx).filter(|_| self.scope == Scope::Project)
    }

    /// Shows another scope. What was typed is taken first, as when its field is left.
    fn show_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        for key in self.fields.keys().cloned().collect::<Vec<_>>() {
            self.take_typed(&key, cx);
        }
        self.fields.clear();
        self.refused.clear();
        self.scope = scope;
        cx.notify();
    }

    /// Writes a value to the file of the scope, or takes it out of it. What is refused says
    /// why under its control.
    fn set(&mut self, key: &SharedString, value: Option<&Value>, cx: &mut Context<Self>) {
        let Some(settings) = Settings::global(cx) else {
            return;
        };
        let place = self.place(cx);
        let set = settings.update(cx, |it, cx| it.set(key, value, place.as_deref(), cx));
        self.answer(key, set, cx);
    }

    /// Writes what a map has for `name` to the file of the scope, or takes the name out of
    /// it.
    fn set_entry(
        &mut self,
        key: &SharedString,
        name: &str,
        value: Option<&Value>,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = Settings::global(cx) else {
            return;
        };
        let place = self.place(cx);
        let set = settings.update(cx, |it, cx| {
            it.set_entry(key, name, value, place.as_deref(), cx)
        });
        self.answer(key, set, cx);
    }

    fn answer(&mut self, key: &SharedString, set: Result<(), String>, cx: &mut Context<Self>) {
        match set {
            Ok(()) => {
                self.refused.remove(key);
                if let Some(field) = self.fields.get_mut(key) {
                    field.given = None;
                }
            }
            Err(reason) => {
                self.refused.insert(key.clone(), reason);
            }
        }
        cx.notify();
    }

    /// Takes what was typed in the field of a setting, if anything was: as its value or, for
    /// a list, as one more in it, or for a map, as what it has for a name.
    fn take_typed(&mut self, key: &SharedString, cx: &mut Context<Self>) {
        let (Some(field), Some(settings)) = (self.fields.get(key), Settings::global(cx)) else {
            return;
        };
        let text = field.editor.read(cx).buffer().text();
        if field.given.as_ref().is_none_or(|given| *given == text) {
            return;
        }
        let place = self.place(cx);
        let settings = settings.read(cx);
        let Some(setting) = settings.registry().get(key) else {
            return;
        };
        if let Kind::Map { lists } = setting.kind {
            return match typed_entry(&text, lists) {
                Ok((name, value)) => self.set_entry(key, &name, Some(&value), cx),
                Err(reason) => self.answer(key, Err(reason), cx),
            };
        }
        let value = match settings.value(key, place.as_deref()) {
            Some(Value::List(all)) => {
                let all = all.iter().cloned().chain([text]);
                Ok(Value::List(all.collect()))
            }
            _ => setting.kind.parse(&text),
        };
        match value {
            Ok(value) => self.set(key, Some(&value), cx),
            Err(reason) => self.answer(key, Err(reason), cx),
        }
    }

    /// Gives the field of each of `rows` its text when its value is another than it was.
    fn update_fields(&mut self, rows: &[Row], window: &mut Window, cx: &mut Context<Self>) {
        for row in rows {
            let Some(text) = row.field_text() else {
                continue;
            };
            let key = row.key.clone();
            let field = self.fields.entry(key.clone()).or_insert_with(|| {
                let editor = cx.new(|cx| {
                    let mut editor = Editor::single_line(window, cx);
                    match row.kind {
                        Kind::List => editor.set_placeholder("Add"),
                        Kind::Map { .. } => editor.set_placeholder("name = value"),
                        _ => {}
                    }
                    editor
                });
                let focus = editor.focus_handle(cx);
                let left = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                    this.take_typed(&key, cx)
                };
                Field {
                    _blur: cx.on_blur(&focus, window, left),
                    editor,
                    given: None,
                }
            });
            if field.given.as_ref() != Some(&text) {
                let document = field.editor.read(cx).document().clone();
                document.update(cx, |document, cx| document.reload(&text, cx));
                field.given = Some(text);
            }
        }
    }

    fn render_field(&self, key: &SharedString, cx: &mut Context<Self>) -> Option<Div> {
        let field = self.fields.get(key)?;
        let (key, shown) = (key.clone(), key.clone());
        let typed =
            move |this: &mut Self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                match event.keystroke.key.as_str() {
                    "enter" => this.take_typed(&key, cx),
                    // Back to what the value is.
                    "escape" => this.answer(&key, Ok(()), cx),
                    _ => {}
                }
            };
        Some(
            xm_theme::field(cx)
                .debug_selector(move || format!("setting-field-{shown}"))
                .w(px(280.0))
                .on_key_down(cx.listener(typed))
                .child(field.editor.clone()),
        )
    }

    /// What shows the value of a setting and changes it.
    fn render_control(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let key = &row.key;
        // Gives the setting this value when clicked.
        let gives = |name: String, value: Value, control: Div, cx: &mut Context<Self>| {
            let key = key.clone();
            let selector = name.clone();
            control
                .id(SharedString::from(name))
                .debug_selector(move || selector)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.set(&key, Some(&value), cx)))
        };
        let line = || div().flex().flex_wrap().items_center().gap_2();
        match (&row.kind, &row.value) {
            (Kind::Bool, Value::Bool(on)) => {
                let (mark, label) = if *on { ("\u{2713}", "On") } else { ("", "Off") };
                let tick = line().child(check_box(mark, cx)).child(label);
                let tick = gives(format!("setting-tick-{key}"), Value::Bool(!on), tick, cx);
                // Only as wide as it is, for a click beside it to do nothing.
                div().flex().child(tick).into_any_element()
            }
            (Kind::Choice(all), Value::Text(chosen)) => {
                let choices = all.iter().map(|one| {
                    let button = xm_theme::button(one == chosen.as_str(), cx).child(one.clone());
                    let value = Value::Text(one.to_string());
                    gives(format!("setting-choice-{key}-{one}"), value, button, cx)
                });
                let choices: Vec<_> = choices.collect();
                line().children(choices).into_any_element()
            }
            (Kind::List, Value::List(all)) => {
                let items = all.iter().enumerate().map(|(index, one)| {
                    let mut left = all.clone();
                    left.remove(index);
                    let button = xm_theme::button(false, cx).gap_2();
                    let button = button.child(one.clone()).child("\u{d7}");
                    let name = format!("setting-remove-{key}-{index}");
                    gives(name, Value::List(left), button, cx)
                });
                let items: Vec<_> = items.collect();
                let more = self.render_field(key, cx);
                line().children(items).children(more).into_any_element()
            }
            (Kind::Map { .. }, Value::Map(all)) => {
                let entries = all
                    .iter()
                    .map(|(name, value)| self.render_entry(key, name, value, cx));
                let entries: Vec<_> = entries.collect();
                let rows = div().flex().flex_col().items_start().gap(px(4.0));
                rows.children(entries)
                    .children(self.render_field(key, cx))
                    .into_any_element()
            }
            _ => line()
                .children(self.render_field(key, cx))
                .into_any_element(),
        }
    }

    /// The names the map `key` has in the file of the scope: those that can be taken out.
    pub(crate) fn own_names(&self, key: &str, cx: &App) -> Vec<String> {
        let place = self.place(cx);
        let settings = Settings::global(cx);
        let set = settings.and_then(|all| all.read(cx).set_in(key, place.as_deref()).cloned());
        match set {
            Some(Value::Map(here)) => here.into_keys().collect(),
            _ => Vec::new(),
        }
    }

    /// One name of a map with what it has for it. The cross takes it out of the file of the
    /// scope, so one that comes from elsewhere has none: it is changed by typing its name.
    fn render_entry(
        &self,
        key: &SharedString,
        name: &str,
        value: &Value,
        cx: &mut Context<Self>,
    ) -> Div {
        let place = self.place(cx);
        let is_here = self.own_names(key, cx).iter().any(|own| own == name);
        let muted = xm_theme::colors(cx).text_muted;
        let (key, name) = (key.clone(), name.to_owned());
        let selector = format!("setting-entry-{key}-{name}");
        let entry = div().flex().items_center().gap_2();
        let entry = entry.debug_selector(move || selector);
        let entry = entry
            .child(name.clone())
            .child(div().text_color(muted).child("="))
            .child(value.to_string());
        if !is_here {
            let from = if place.is_some() {
                "not of the project"
            } else {
                "default"
            };
            return entry.child(div().text_color(muted).child(format!("({from})")));
        }
        let selector = format!("setting-remove-{key}-{name}");
        let remove = xm_theme::button(false, cx)
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.set_entry(&key, &name, None, cx)))
            .child("\u{d7}");
        entry.child(remove)
    }

    fn render_row(&self, row: Row, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let control = self.render_control(&row, cx);
        let key = row.key.clone();
        let small = || div().text_size(px(12.0)).text_color(colors.text_muted);
        let modified = row.modified_from.map(|default| {
            let reset = key.clone();
            let (marked, button) = (key.clone(), key.clone());
            small()
                .debug_selector(move || format!("setting-modified-{marked}"))
                .flex()
                .gap_2()
                .child(format!("Modified. Default: {default}"))
                .child(
                    div()
                        .id(SharedString::from(format!("setting-reset-{button}")))
                        .debug_selector(move || format!("setting-reset-{button}"))
                        .text_color(colors.accent)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.set(&reset, None, cx)))
                        .child("Reset"),
                )
        });
        let refused = self.refused.get(&key).map(|reason| {
            let reason = format!("Not changed: {reason}");
            div().text_color(colors.notification_error).child(reason)
        });
        div()
            .debug_selector(move || format!("setting-{key}"))
            .flex_none()
            .pl(px(12.0))
            .py(px(10.0))
            .border_l_2()
            .border_color(match modified.is_some() {
                true => colors.accent,
                false => gpui::transparent_black(),
            })
            .flex()
            .flex_col()
            .gap(px(5.0))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap_2()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(row.title))
                    .child(small().child(row.key)),
            )
            .child(div().text_color(colors.text_muted).child(row.description))
            .child(control)
            .children(refused)
            .children(modified)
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
                    .on_click(cx.listener(move |this, _, _, cx| this.show_scope(scope, cx)))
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
                .child(div().flex_1().min_w_0().one_line().child(label.clone()))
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

/// What `name = value` typed in the field of a map says: with `lists`, the value is a list,
/// its texts with commas between them.
fn typed_entry(text: &str, lists: bool) -> Result<(String, Value), String> {
    let parts = text.split_once('=');
    let (name, value) = parts.ok_or("write it as name = value")?;
    let value = value.trim();
    let value = match lists {
        true => {
            let all = value.split(',').map(str::trim).filter(|it| !it.is_empty());
            Value::List(all.map(str::to_owned).collect())
        }
        false => Value::Text(value.to_owned()),
    };
    Ok((name.trim().to_owned(), value))
}

/// The category and the title of a setting, from its key: `editor.font_size` is "Font Size"
/// of "Editor". One of a plugin, given as its id and its name, is in a category with the
/// plugin's name: `acme.lint.check.on_save` of "Lint" is "Check On Save".
fn names(key: &str, plugin: Option<(&SharedString, &SharedString)>) -> (String, String) {
    let words = |text: &str| {
        let words = text.split(['_', '.', '-']).map(|word| {
            let mut letters = word.chars();
            let first = letters.next().map(|first| first.to_uppercase().to_string());
            first.unwrap_or_default() + letters.as_str()
        });
        words.collect::<Vec<_>>().join(" ")
    };
    if let Some((id, name)) = plugin {
        let rest = key.strip_prefix(id.as_ref()).unwrap_or(key);
        return (name.to_string(), words(rest.trim_start_matches('.')));
    }
    match key.split_once('.') {
        Some((category, name)) => (words(category), words(name)),
        None => ("General".into(), words(key)),
    }
}

impl Render for SettingsTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let has_project = self.project(cx).is_some();
        if !has_project && self.scope == Scope::Project {
            self.show_scope(Scope::User, cx);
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
        let rows = self.listed(found);
        self.update_fields(&rows, window, cx);
        for row in rows {
            if last.as_ref() != Some(&row.category) {
                let heading = div().flex_none().pt(px(8.0)).text_size(px(18.0));
                let heading = heading.font_weight(FontWeight::BOLD);
                list.push(heading.child(row.category.clone()));
                last = Some(row.category.clone());
            }
            list.push(self.render_row(row, cx));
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

    /// The same, with `query` searched in it.
    pub(crate) fn open_settings_at(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings(window, cx);
        if let Some(tab) = self.settings_tab.as_ref().and_then(WeakEntity::upgrade) {
            tab.update(cx, |tab, cx| tab.search(query, cx));
        }
    }
}
