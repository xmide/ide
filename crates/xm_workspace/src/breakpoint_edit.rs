//! A breakpoint's condition, hit count and log message, typed under its line.
//!
//! A right-click in the breakpoints' lane of an editor's gutter puts the cursor on that line
//! and opens a menu: add or remove the breakpoint, or edit one of the three. Editing shows
//! a field under the line with what is set now. Enter sets what was typed on the line's
//! breakpoint, which is made if there was none; nothing typed takes the option away. Escape,
//! or leaving the field, changes nothing. The menu's commands work on the line of the
//! cursor, so they can be run from the command palette as well.

use std::path::PathBuf;

use gpui::{
    Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
    Subscription, Window, div, prelude::*, px,
};
use xm_editor::Editor;
use xm_project::Breakpoint;
use xm_text::{Point, Selection};

use crate::{
    ContextMenu, ContextMenuItem, EditBreakpointCondition, EditBreakpointHitCount,
    EditBreakpointLogMessage, ToggleBreakpoint, Workspace,
};

/// What of a breakpoint is typed in the field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BreakpointOption {
    Condition,
    HitCount,
    LogMessage,
}

impl BreakpointOption {
    /// Every option.
    pub const ALL: [Self; 3] = [Self::Condition, Self::HitCount, Self::LogMessage];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Condition => "Condition",
            Self::HitCount => "Hit count",
            Self::LogMessage => "Log message",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Condition => "Stop when this expression is true",
            Self::HitCount => "Stop when the line was reached this many times",
            Self::LogMessage => "Write this message instead of stopping",
        }
    }

    fn of(self, breakpoint: &mut Breakpoint) -> &mut Option<String> {
        match self {
            Self::Condition => &mut breakpoint.condition,
            Self::HitCount => &mut breakpoint.hit_count,
            Self::LogMessage => &mut breakpoint.log_message,
        }
    }

    /// What `breakpoint` has for it.
    pub(crate) fn text_of(self, breakpoint: &Breakpoint) -> Option<&str> {
        match self {
            Self::Condition => breakpoint.condition.as_deref(),
            Self::HitCount => breakpoint.hit_count.as_deref(),
            Self::LogMessage => breakpoint.log_message.as_deref(),
        }
    }

    /// What a debug adapter calls it in a breakpoint it is sent, and the capability it
    /// has if it can honour it, by their names in the protocol.
    pub(crate) fn in_protocol(self) -> (&'static str, &'static str) {
        match self {
            Self::Condition => ("condition", "supportsConditionalBreakpoints"),
            Self::HitCount => ("hitCondition", "supportsHitConditionalBreakpoints"),
            Self::LogMessage => ("logMessage", "supportsLogPoints"),
        }
    }
}

/// How the user left the field.
pub(crate) enum FieldEvent {
    /// Enter, with what is in it, and whether shift was down.
    Entered { text: String, shift: bool },
    /// Escape.
    Cancelled,
    /// The keyboard went somewhere else.
    Left,
}

/// What is said of an option that what is being debugged cannot honour.
pub(crate) const UNSUPPORTED: &str = "not supported by what is being debugged";

/// A field shown under a line of an editor: what it is for, and a place to type. For an
/// option of a breakpoint, and for a symbol's new name (`lsp_rename.rs`).
pub(crate) struct LineField {
    label: gpui::SharedString,
    /// What its keys do, shown at its end.
    keys: &'static str,
    input: Entity<Editor>,
    _blur: Subscription,
}

impl EventEmitter<FieldEvent> for LineField {}

impl Focusable for LineField {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl LineField {
    /// A field with `value` in it, and `selection` of it selected.
    pub(crate) fn new(
        label: impl Into<gpui::SharedString>,
        hint: &'static str,
        value: &str,
        selection: Selection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            let mut input = Editor::single_line(window, cx);
            input.set_placeholder(hint);
            input
        });
        let document = input.read(cx).document().clone();
        document.update(cx, |document, cx| document.reload(value, cx));
        // After the editor has taken the text, which moves its cursor.
        let editor = input.clone();
        cx.defer(move |cx| {
            editor.update(cx, |editor, cx| editor.set_selections(selection.into(), cx))
        });
        let focus = input.focus_handle(cx);
        focus.focus(window);
        let blur = cx.on_blur(&focus, window, |_, _, cx| cx.emit(FieldEvent::Left));
        Self {
            label: label.into(),
            keys: "",
            input,
            _blur: blur,
        }
    }

    /// The same field, saying at its end what its keys do.
    pub(crate) fn with_keys(mut self, keys: &'static str) -> Self {
        self.keys = keys;
        self
    }

    /// What is in it.
    pub(crate) fn text(&self, cx: &gpui::App) -> String {
        self.input.read(cx).buffer().text()
    }

    fn enter(&mut self, shift: bool, cx: &mut Context<Self>) {
        let text = self.text(cx);
        cx.emit(FieldEvent::Entered { text, shift });
    }

    /// Enter and Escape, which the text field does not use, when no key binding makes
    /// them one of the editor's actions (handled in `render`).
    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "enter" => self.enter(event.keystroke.modifiers.shift, cx),
            "escape" => cx.emit(FieldEvent::Cancelled),
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for LineField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        div()
            .on_key_down(cx.listener(Self::on_key_down))
            // The field is inside a code editor, whose enter and escape these are.
            .on_action(cx.listener(|field, _: &xm_editor::Newline, _, cx| field.enter(false, cx)))
            .on_action(
                cx.listener(|_, _: &xm_editor::ClosePopup, _, cx| cx.emit(FieldEvent::Cancelled)),
            )
            .on_action(
                cx.listener(|_, _: &xm_editor::RemoveSecondaryCursors, _, cx| {
                    cx.emit(FieldEvent::Cancelled)
                }),
            )
            .h(px(28.0))
            .px_2()
            .flex()
            .items_center()
            .gap_2()
            .border_1()
            .border_color(colors.accent)
            .bg(colors.elevated_background)
            .child(
                div()
                    .flex_none()
                    .text_color(colors.text_muted)
                    .child(self.label.clone()),
            )
            .child(div().flex_1().min_w_0().child(self.input.clone()))
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(colors.text_muted)
                    .child(self.keys),
            )
    }
}

/// A field that is open: under which line of which editor, and for what.
pub(crate) struct BreakpointEdit {
    host: Entity<Editor>,
    file: PathBuf,
    line: usize,
    option: BreakpointOption,
    field: Entity<LineField>,
    _subscription: Subscription,
}

impl Workspace {
    /// A right-click on `line` in the breakpoints' lane of `editor`: the cursor goes there,
    /// and a menu opens at the pointer whose commands are about that line.
    pub(crate) fn open_breakpoint_menu(
        &mut self,
        editor: &Entity<Editor>,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = editor.entity_id();
        let mut files = self.open_files.iter();
        let Some(file) = files.find(|file| file.views.contains(&view)) else {
            return;
        };
        let toggle = match self.breakpoints.shown_on_line(&file.path, line).is_some() {
            true => "Remove Breakpoint",
            false => "Add Breakpoint",
        };
        if let Some(pane) = self.pane_of(view, cx) {
            self.activate_pane(&pane, cx);
        }
        self.update_pane(window, cx, |pane| pane.activate_view(view));
        editor.update(cx, |editor, cx| {
            let start = editor.buffer().point_to_offset(Point::new(line, 0));
            editor.set_selections(Selection::cursor(start.unwrap_or(0)).into(), cx);
        });
        let items = vec![
            ContextMenuItem::new(toggle, ToggleBreakpoint),
            ContextMenuItem::new("Edit Condition...", EditBreakpointCondition),
            ContextMenuItem::new("Edit Hit Count...", EditBreakpointHitCount),
            ContextMenuItem::new("Edit Log Message...", EditBreakpointLogMessage),
        ];
        let position = window.mouse_position();
        let menu = cx.new(|cx| ContextMenu::new(items, position, window, cx));
        let subscription =
            cx.subscribe_in(&menu, window, |this, menu, _: &DismissEvent, window, cx| {
                let open = this.breakpoint_menu.as_ref();
                if open.is_some_and(|(open, _)| open == menu) {
                    this.breakpoint_menu = None;
                    // The keyboard back to the editor, for the chosen command to act on.
                    this.focus_active_tab(window, cx);
                    cx.notify();
                }
            });
        self.breakpoint_menu = Some((menu, subscription));
        cx.notify();
    }

    /// Shows the field for `option` under the line of the cursor, with what the line's
    /// breakpoint has for it now.
    pub fn edit_breakpoint_option(
        &mut self,
        option: BreakpointOption,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((host, file, line)) = self.breakpoint_place(cx) else {
            return;
        };
        self.close_breakpoint_field(cx);
        self.close_rename_field(cx);
        self.close_change_peek(cx);
        let id = self.breakpoints.shown_on_line(&file, line);
        let mut breakpoint = id.and_then(|id| self.breakpoints.get(id));
        let mut breakpoint = breakpoint.take().map(|(_, breakpoint)| breakpoint.clone());
        let value = breakpoint
            .as_mut()
            .and_then(|breakpoint| option.of(breakpoint).take());
        let value = value.unwrap_or_default();
        let supported = !self
            .unsupported_breakpoint_options(&file, cx)
            .contains(&option);
        // It says so when what is being debugged cannot honour it.
        let label = match supported {
            true => option.label().to_string(),
            false => format!("{} ({UNSUPPORTED})", option.label()),
        };
        let (hint, end) = (option.hint(), Selection::cursor(value.len()));
        let field = cx.new(|cx| LineField::new(label, hint, &value, end, window, cx));
        let subscription = cx.subscribe_in(&field, window, Self::leave_breakpoint_field);
        host.update(cx, |host, cx| host.show_under_line(line, field.clone(), cx));
        self.breakpoint_edit = Some(BreakpointEdit {
            host,
            file,
            line,
            option,
            field,
            _subscription: subscription,
        });
    }

    /// Takes the field away, if one is open, without setting anything.
    pub(crate) fn close_breakpoint_field(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<BreakpointEdit> {
        let edit = self.breakpoint_edit.take()?;
        edit.host.update(cx, |host, cx| host.hide_under_line(cx));
        Some(edit)
    }

    /// The user is done with the field.
    fn leave_breakpoint_field(
        &mut self,
        field: &Entity<LineField>,
        event: &FieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.breakpoint_edit.as_ref();
        if open.is_none_or(|edit| edit.field != *field) {
            return;
        }
        let Some(edit) = self.close_breakpoint_field(cx) else {
            return;
        };
        if let FieldEvent::Entered { text, .. } = event {
            let id = self.breakpoints.shown_on_line(&edit.file, edit.line);
            let breakpoint = id.and_then(|id| self.breakpoints.get(id));
            let breakpoint = breakpoint.map(|(_, breakpoint)| breakpoint.clone());
            let mut breakpoint = breakpoint.unwrap_or(Breakpoint::at(edit.line));
            let text = text.trim();
            *edit.option.of(&mut breakpoint) = (!text.is_empty()).then(|| text.to_string());
            self.set_breakpoint(&edit.file, breakpoint, cx);
        }
        // Where the keyboard went by itself, it stays.
        if !matches!(event, FieldEvent::Left) {
            edit.host.focus_handle(cx).focus(window);
        }
    }

    /// What the field that is open says it is for, for tests.
    #[cfg(test)]
    pub(crate) fn breakpoint_field_label(&self, cx: &gpui::App) -> Option<String> {
        let edit = self.breakpoint_edit.as_ref()?;
        Some(edit.field.read(cx).label.to_string())
    }

    /// The labels of the breakpoint menu, if it is open, for tests.
    #[cfg(test)]
    pub(crate) fn breakpoint_menu_labels(&self, cx: &gpui::App) -> Option<Vec<String>> {
        let (menu, _) = self.breakpoint_menu.as_ref()?;
        Some(menu.read(cx).labels())
    }
}
