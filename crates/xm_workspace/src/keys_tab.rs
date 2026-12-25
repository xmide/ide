//! The Key Bindings tab: every command with the keys that run it, where they do, who gave
//! them, and what they are in conflict with. A command with several keys has a row for each.
//! It is made from the registry of actions and the keymap, so it says what works now.

use gpui::{
    App, Context, Div, Entity, FocusHandle, Focusable, FontWeight, SharedString, Stateful,
    Subscription, WeakEntity, Window, div, prelude::*, px, uniform_list,
};
use xm_actions::{ActionRegistry, Binding, Giver, Keymap, display_keystrokes, searched_keystrokes};
use xm_editor::{Editor, EditorEvent};
use xm_theme::OneLine;

use crate::Workspace;
use crate::custom_editors::CustomEditorView;
use crate::keys_tab_change::{Change, Recording, is_changed};

/// What is searched for the rows in conflict.
const IN_CONFLICT: &str = "in conflict";

/// A command with keys that run it, or with none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    /// Of a command that is not there, which the user gave keys to: its id.
    pub title: SharedString,
    pub command: SharedString,
    pub keys: Option<SharedString>,
    /// Where the keys work. `None`: wherever the command can be used.
    pub place: Option<SharedString>,
    /// Who gave the keys.
    pub from: Option<Giver>,
    /// What is wrong with the keys.
    pub problem: Option<SharedString>,
    /// Whether that is that they hide those of another command, or are hidden by them.
    pub in_conflict: bool,
    /// Whether the user changed the keys of the command.
    pub is_changed: bool,
}

impl Row {
    fn giver(&self) -> &'static str {
        match self.from {
            None => "",
            Some(Giver::Application) => "Built-in",
            Some(Giver::Plugin) => "Plugin",
            Some(Giver::User) => "User",
        }
    }

    /// Whether it has `word`: in what is written in it or, written in any way, in its keys.
    fn has(&self, word: &str) -> bool {
        let texts = [&*self.title, &*self.command, text_of(&self.place)];
        let texts = texts
            .into_iter()
            .chain([self.giver(), text_of(&self.problem)]);
        let mut texts = texts.map(str::to_lowercase);
        let keys = searched_keystrokes(text_of(&self.keys));
        texts.any(|text| text.contains(&word.to_lowercase()))
            || keys.contains(&searched_keystrokes(word))
    }
}

/// A text that can be missing: empty, then.
pub(crate) fn text_of(text: &Option<SharedString>) -> &str {
    text.as_ref().map_or("", AsRef::as_ref)
}

/// Every command with its keys, by title, and then the keys the user gave to a command that
/// is not there.
fn rows(registry: &ActionRegistry, keymap: &Keymap) -> Vec<Row> {
    let title_of = |id: &SharedString| {
        let entry = registry.get(id);
        entry.map_or_else(|| id.clone(), |entry| entry.title().clone())
    };
    let conflicts = keymap.conflicts(registry);
    let row_of = |binding: &Binding, from: Giver| {
        let conflict = conflicts.iter().find_map(|(hidden, by)| {
            let (how, other) = match binding {
                it if it == *hidden => ("hidden by", by),
                it if it == *by => ("hides", hidden),
                _ => return None,
            };
            let keys = display_keystrokes(&other.keystrokes);
            let title = title_of(&other.action_id);
            Some(format!("{IN_CONFLICT}: {how} {keys} of {title}"))
        });
        let in_conflict = conflict.is_some();
        let problem = match registry.get(&binding.action_id) {
            None => Some("there is no such command".to_owned()),
            Some(_) => conflict,
        };
        Row {
            title: title_of(&binding.action_id),
            command: binding.action_id.clone(),
            keys: Some(binding.keystrokes.clone()),
            place: binding.context.clone(),
            from: Some(from),
            problem: problem.map(Into::into),
            in_conflict,
            is_changed: is_changed(keymap, &binding.action_id),
        }
    };
    let applied: Vec<_> = keymap.applied().collect();
    let mut rows = Vec::new();
    for entry in registry.iter() {
        let own = applied.iter().filter(|(it, _)| it.action_id == *entry.id());
        let before = rows.len();
        rows.extend(own.map(|(binding, from)| row_of(binding, *from)));
        if rows.len() == before {
            rows.push(Row {
                title: entry.title().clone(),
                command: entry.id().clone(),
                keys: None,
                place: None,
                from: None,
                problem: None,
                in_conflict: false,
                is_changed: is_changed(keymap, entry.id()),
            });
        }
    }
    rows.sort_by_cached_key(|row| row.title.to_lowercase());
    let missing = applied
        .iter()
        .filter(|(it, _)| registry.get(&it.action_id).is_none());
    rows.extend(missing.map(|(binding, from)| row_of(binding, *from)));
    rows
}

pub(crate) struct KeysTab {
    workspace: WeakEntity<Workspace>,
    pub(crate) query: Entity<Editor>,
    pub(crate) rows: Vec<Row>,
    /// The box that takes keys, while it is open. See `keys_tab_change.rs`.
    pub(crate) recording: Option<Recording>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for KeysTab {
    /// The search field has the keyboard.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.query.focus_handle(cx)
    }
}

impl KeysTab {
    fn new(workspace: WeakEntity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder("Search commands, or keys as cmd-k cmd-s");
            editor
        });
        let edited = cx.subscribe(&query, |_, _, event, cx| {
            if matches!(event, EditorEvent::Edited) {
                cx.notify();
            }
        });
        let mut this = Self {
            workspace,
            query,
            rows: Vec::new(),
            recording: None,
            _subscriptions: vec![
                edited,
                cx.observe_global::<Keymap>(Self::read),
                cx.observe_global::<ActionRegistry>(Self::read),
            ],
        };
        this.read(cx);
        this
    }

    /// Reads the commands and their keys again.
    fn read(&mut self, cx: &mut Context<Self>) {
        // One of the two is taken out while it is changed, and put back when it is told.
        if let (Some(registry), Some(keymap)) =
            (cx.try_global::<ActionRegistry>(), cx.try_global::<Keymap>())
        {
            self.rows = rows(registry, keymap);
            cx.notify();
        }
    }

    /// The rows that have every word of what is searched: first those whose keys are it.
    pub(crate) fn found(&self, cx: &App) -> Vec<Row> {
        let query = self.query.read(cx).buffer().text();
        let query = query.trim();
        let has = |row: &&Row| match query == IN_CONFLICT {
            true => row.in_conflict,
            false => query.split_whitespace().all(|word| row.has(word)),
        };
        let mut found: Vec<Row> = self.rows.iter().filter(has).cloned().collect();
        // `cmd-b` before `cmd-backspace`.
        let keys = searched_keystrokes(query);
        found.sort_by_key(|row| keys.is_empty() || searched_keystrokes(text_of(&row.keys)) != keys);
        found
    }

    /// Searches `query`, in place of what was searched.
    pub(crate) fn search(&mut self, query: &str, cx: &mut Context<Self>) {
        let document = self.query.read(cx).document().clone();
        document.update(cx, |document, cx| document.reload(query, cx));
        cx.notify();
    }

    fn render_header(&self, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let conflicts = self.rows.iter().filter(|row| row.in_conflict).count();
        let conflicts = (conflicts > 0).then(|| {
            div()
                .id("keys-conflicts")
                .debug_selector(|| "keys-conflicts".into())
                .cursor_pointer()
                .text_color(colors.notification_warning)
                .on_click(cx.listener(|this, _, _, cx| this.search(IN_CONFLICT, cx)))
                .child(format!("{conflicts} {IN_CONFLICT}"))
        });
        let open = xm_theme::button(false, cx)
            .id("keys-open-file")
            .debug_selector(|| "keys-open-file".into())
            .on_click(cx.listener(|this, _, window, cx| {
                let _ = this.workspace.update(cx, |workspace, cx| {
                    workspace.open_user_keys(window, cx);
                });
            }))
            .child("Open Key Bindings File");
        let line = div().flex().items_center().gap(px(18.0));
        div()
            .flex_none()
            .px(px(24.0))
            .pt(px(16.0))
            .pb(px(10.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(xm_theme::field(cx).w_full().child(self.query.clone()))
            .child(line.child(div().flex_1().children(conflicts)).child(open))
    }

    fn render_row(&self, index: usize, row: &Row, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = xm_theme::colors(cx);
        let problem = row.problem.clone().map(|problem| {
            let shown = div().flex_1().min_w_0();
            shown
                .text_color(colors.notification_warning)
                .one_line(problem)
        });
        let command = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_none().child(row.title.clone()))
            .children(problem);
        let place = row.place.clone().unwrap_or_default();
        let has_keys = row.keys.is_some();
        let keys = match has_keys {
            true => "Change",
            false => "Add Keys",
        };
        let buttons = [
            (keys, Change::Keys, true),
            ("Remove", Change::Remove, has_keys),
            ("Reset", Change::Reset, row.is_changed),
        ];
        let buttons = buttons.into_iter().filter(|(.., shown)| *shown);
        let buttons = buttons.map(|(name, change, _)| {
            let row = row.clone();
            div()
                .id(name)
                .debug_selector(move || format!("keys-{name}-{index}"))
                .text_color(colors.accent)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.change(&row, change, window, cx);
                }))
                .child(name)
        });
        // With the pointer on the row, in place of where the keys work and who gave them.
        let buttons = div()
            .absolute()
            .right(MARGIN)
            .flex()
            .gap_3()
            .children(buttons)
            .invisible()
            .group_hover(GROUP, |it| it.visible());
        let keys = key_signs(text_of(&row.keys), cx);
        columns(command, keys, place, row.giver().into())
            .relative()
            .child(buttons)
            .id(("keys-row", index))
            .group(GROUP)
            .debug_selector(move || format!("keys-row-{index}"))
            .h(ROW_HEIGHT)
            .hover(|line| line.bg(colors.list_selection_background))
    }
}

const ROW_HEIGHT: gpui::Pixels = px(30.0);

/// The pointer on a row.
const GROUP: &str = "keys-row";
/// At the sides of the tab.
const MARGIN: gpui::Pixels = px(24.0);

/// The keys as signs in boxes, one for each press.
pub(crate) fn key_signs(keys: &str, cx: &App) -> Div {
    let colors = xm_theme::colors(cx);
    let presses = keys.split_whitespace().map(|press| {
        div()
            .px(px(6.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(colors.surface_border)
            .bg(colors.input_background)
            .child(display_keystrokes(press))
    });
    div().flex().gap_1().children(presses)
}

/// The cells of a line that are as wide as their column.
fn cell(width: f32) -> Div {
    div().w(px(width)).flex_none().overflow_hidden()
}

/// A line with what goes in each column.
fn columns(command: Div, keys: Div, place: SharedString, from: SharedString) -> Div {
    div()
        .w_full()
        .px(MARGIN)
        .flex()
        .items_center()
        .gap_3()
        .whitespace_nowrap()
        .child(command)
        .child(cell(170.0).child(keys))
        .child(
            cell(140.0)
                .child(place)
                .group_hover(GROUP, |it| it.invisible()),
        )
        .child(
            cell(70.0)
                .child(from)
                .group_hover(GROUP, |it| it.invisible()),
        )
}

impl Render for KeysTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let found = self.found(cx);
        let titles = columns(
            div().flex_1().min_w_0().child("Command"),
            div().child("Keys"),
            "When".into(),
            "From".into(),
        );
        let titles = titles
            .flex_none()
            .h(ROW_HEIGHT)
            .border_b_1()
            .border_color(colors.surface_border)
            .text_color(colors.text_muted)
            .font_weight(FontWeight::SEMIBOLD);
        let nothing = found.is_empty().then(|| {
            let nothing = div().px(px(24.0)).py_2().text_color(colors.text_muted);
            nothing.child("No commands found")
        });
        let header = self.render_header(cx);
        let count = found.len();
        let rows = cx.processor(
            move |this: &mut Self, range: std::ops::Range<usize>, _, cx| {
                let shown = range.filter_map(|index| Some((index, found.get(index)?)));
                let shown = shown.map(|(index, row)| this.render_row(index, row, cx));
                shown.collect::<Vec<_>>()
            },
        );
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.editor_background)
            .text_color(colors.text)
            .text_size(px(13.0))
            .child(header)
            .child(titles)
            .children(nothing)
            .child(uniform_list("keys-rows", count, rows).flex_1())
            .children(self.render_recording(cx))
    }
}

impl Workspace {
    /// Preferences: Open Key Bindings. Goes to the tab, opened first if there is none.
    pub fn open_key_bindings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.keys_tab.as_ref().and_then(WeakEntity::upgrade);
        let open = open.map(|tab| tab.entity_id());
        if let Some(view) = open.filter(|view| self.pane_of(*view, cx).is_some()) {
            return self.show_tab(view, window, cx);
        }
        let workspace = cx.weak_entity();
        let tab = cx.new(|cx| KeysTab::new(workspace, window, cx));
        self.keys_tab = Some(tab.downgrade());
        let built = CustomEditorView::new(tab, cx);
        self.open_view_tab("Key Bindings", built, window, cx);
    }
}
