//! The value of the variable the pointer rests on, while the program is stopped.
//!
//! It is part of the hover popup of the editor, over what the diagnostics and the language
//! servers say of the place. The adapter is asked for it, in the frame chosen in the call
//! stack; one that does not answer for hover has it looked up among the variables it has
//! already listed. What is in the value is asked for when it is opened. It goes when the
//! program goes on or another frame is chosen, as the variables of the panel do.

use gpui::{AsyncApp, Context, Entity, IntoElement, Render, SharedString, WeakEntity, Window};
use gpui::{div, prelude::*};
use serde_json::{Value, json};
use xm_editor::Editor;
use xm_project::DebugSessionId;
use xm_theme::OneLine;

use crate::debug_panel::render_variable;
use crate::debug_variables::{DebugVariable, DebugVariables, names_of, variable, variables_in};
use crate::{Workspace, language_id};

/// The most characters of a value that are shown.
const MAX_VALUE: usize = 2000;

/// The most parts of a value that are listed: all are laid out each time the editor is
/// drawn. The panel lists them all.
const MAX_PARTS: usize = 200;

/// What the value itself is in, among the parts that are known: no adapter gives this
/// reference to anything.
const TOP: i64 = 0;

/// The frame of the stopped program that a value is of.
#[derive(Clone, Copy, PartialEq, Eq)]
struct StoppedFrame {
    session: DebugSessionId,
    /// Which of its stops.
    stop: u64,
    frame: i64,
}

/// A value in the hover popup, with what is in it as the user opens it.
pub(crate) struct ValueHover {
    workspace: WeakEntity<Workspace>,
    of: StoppedFrame,
    /// Its type, where the adapter says it.
    type_name: Option<SharedString>,
    /// The value, in [`TOP`], and what is in it and its parts, where they are open.
    values: DebugVariables,
}

impl ValueHover {
    /// Opens the part the adapter knows by `reference`, or closes it.
    fn open(&mut self, reference: i64, cx: &mut Context<Self>) {
        cx.notify();
        if self.values.children.remove(&reference).is_some() {
            return;
        }
        self.values.children.insert(reference, Vec::new());
        let of = self.of;
        let answer = self.workspace.read_with(cx, |workspace, _| {
            let arguments = json!({"variablesReference": reference});
            workspace.ask_frame(of, "variables", arguments)
        });
        let Ok(Some(answer)) = answer else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let body = answer.recv().await.ok();
            let _ = this.update(cx, |this, cx| {
                // Unless it was closed meanwhile.
                if let Some(parts) = this.values.children.get_mut(&reference) {
                    *parts = first_parts(variables_in(body.as_ref()));
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

impl Render for ValueHover {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let rows = self.values.rows_in(TOP, 0).into_iter().enumerate();
        let rows = rows.map(|(index, row)| {
            let kind = self.type_name.clone().filter(|_| index == 0);
            let reference = row.reference;
            let open = cx.listener(move |this, _, _, cx| this.open(reference, cx));
            // A long name of a type is cut before the value is.
            let kind = kind.map(|kind| {
                let mut shown = div().min_w_0().text_color(colors.text_muted);
                shown.style().flex_shrink = Some(1000.0);
                shown
                    .debug_selector(|| "hover-value-type".into())
                    .one_line(kind)
            });
            render_variable("hover-value", index, &row, open, cx).children(kind)
        });
        div().flex().flex_col().children(rows.collect::<Vec<_>>())
    }
}

impl Workspace {
    /// Asks what the variable at `place` of `editor` contains, if the
    /// program is stopped. The answer is shown in the hover popup, if that place is still
    /// the one it is about.
    pub(crate) fn request_value(
        &mut self,
        editor: &Entity<Editor>,
        place: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.selected_session() else {
            return;
        };
        let view = editor.entity_id();
        let file = self
            .open_files
            .iter()
            .find(|file| file.views.contains(&view));
        let language = file.and_then(|file| language_id(&file.path, cx));
        if !language.is_some_and(|language| session.debugs(&language)) {
            return;
        }
        let Some((serial, stop)) = &session.stop else {
            return;
        };
        let Some(frame) = stop.variables.frame else {
            return;
        };
        let expression = editor.read_with(cx, |editor, _| {
            let buffer = editor.buffer();
            let point = buffer.offset_to_point(place).ok()?;
            let line = buffer.line_text(point.line).ok()?;
            expression_at(&line, point.column).map(ToOwned::to_owned)
        });
        let Some(expression) = expression else {
            return;
        };
        let of = StoppedFrame {
            session: session.id,
            stop: *serial,
            frame,
        };
        if !session.adapter.supports("supportsEvaluateForHovers") {
            if let Some(known) = stop.variables.find(&expression).cloned() {
                self.show_value(editor, place, of, &expression, known, cx);
            }
            return;
        }
        let editor = editor.downgrade();
        cx.spawn(async move |workspace, cx| {
            let Some(value) = value_of(&workspace, of, &expression, cx).await else {
                return;
            };
            let _ = workspace.update(cx, |workspace, cx| {
                if let Some(editor) = editor.upgrade() {
                    workspace.show_value(&editor, place, of, &expression, value, cx);
                }
            });
        })
        .detach();
    }

    fn show_value(
        &mut self,
        editor: &Entity<Editor>,
        place: usize,
        of: StoppedFrame,
        expression: &str,
        mut value: DebugVariable,
        cx: &mut Context<Self>,
    ) {
        // The program can have gone on since it was asked.
        if !self.is_stopped_in(of) {
            return;
        }
        expression.clone_into(&mut value.name);
        shorten(&mut value.value);
        let text = format!("{} = {}", value.name, value.value);
        let type_name = value.type_name.clone().map(Into::into);
        let mut values = DebugVariables::default();
        values.children.insert(TOP, vec![value]);
        let workspace = cx.weak_entity();
        let view = cx.new(|_| ValueHover {
            workspace,
            of,
            type_name,
            values,
        });
        let shown = editor.update(cx, |editor, cx| {
            editor.show_hover_view(place, &text, view.into(), cx)
        });
        if shown {
            self.value_shown = Some(editor.downgrade());
        }
    }

    /// Takes the value away from the hover popup it is in, if it still is.
    pub(crate) fn hide_value(&mut self, cx: &mut Context<Self>) {
        let editor = self.value_shown.take().and_then(|editor| editor.upgrade());
        if let Some(editor) = editor {
            editor.update(cx, |editor, cx| editor.remove_hover_views(cx));
        }
    }

    /// Whether the program is still stopped where it was, with that frame chosen.
    fn is_stopped_in(&self, of: StoppedFrame) -> bool {
        let session = self.selected_session();
        session.filter(|it| it.id == of.session).is_some_and(|it| {
            let stop = it.stop.as_ref();
            stop.is_some_and(|(serial, stop)| {
                *serial == of.stop && stop.variables.frame == Some(of.frame)
            })
        })
    }

    /// Asks the adapter something about a frame. What it answers comes in the channel,
    /// which is closed with nothing in it if it refuses. `None` if the program went on.
    fn ask_frame(
        &self,
        of: StoppedFrame,
        command: &str,
        arguments: Value,
    ) -> Option<async_channel::Receiver<Value>> {
        let session = self.selected_session().filter(|_| self.is_stopped_in(of))?;
        let (sender, answer) = async_channel::bounded(1);
        session.adapter.request(command, arguments, move |body| {
            if let Ok(body) = body {
                let _ = sender.send_blocking(body);
            }
        });
        Some(answer)
    }
}

/// Asks the adapter for the value of `expression` in a frame. Where it does not take a field
/// of something as it is written (lldb wants `->` for what is behind a reference of Rust),
/// the field is looked up in what is in that something. `None` if there is no value.
async fn value_of(
    workspace: &WeakEntity<Workspace>,
    of: StoppedFrame,
    expression: &str,
    cx: &mut AsyncApp,
) -> Option<DebugVariable> {
    let ask = async |command: &str, arguments: Value, cx: &mut AsyncApp| {
        let asked = workspace.read_with(cx, |it, _| it.ask_frame(of, command, arguments));
        asked.ok()??.recv().await.ok()
    };
    let evaluate = async |expression: &str, cx: &mut AsyncApp| {
        let arguments = json!({"expression": expression, "frameId": of.frame, "context": "hover"});
        let body = ask("evaluate", arguments, cx).await?;
        let value = body["result"].as_str().filter(|value| !value.is_empty())?;
        Some(DebugVariable {
            value: value.to_owned(),
            ..variable(&body)
        })
    };
    if let Some(value) = evaluate(expression, cx).await {
        return Some(value);
    }
    let mut names = names_of(expression);
    let (first, mut names) = (names.next()?, names.peekable());
    names.peek()?;
    let mut value = evaluate(first, cx).await?;
    for name in names {
        let arguments = json!({"variablesReference": value.reference});
        let body = ask("variables", arguments, cx).await?;
        let mut parts = variables_in(Some(&body)).into_iter();
        value = parts.find(|part| part.name == name)?;
    }
    Some(value)
}

/// Cuts a value that is too long to show.
fn shorten(value: &mut String) {
    if let Some((end, _)) = value.char_indices().nth(MAX_VALUE) {
        value.truncate(end);
        value.push('…');
    }
}

/// Those of `parts` that are listed, cut where they are long: where some are left out, the
/// last one says how many.
fn first_parts(mut parts: Vec<DebugVariable>) -> Vec<DebugVariable> {
    let left_out = parts.len().saturating_sub(MAX_PARTS);
    if left_out > 0 {
        parts.truncate(MAX_PARTS);
        parts.push(DebugVariable {
            name: "…".into(),
            value: format!("{left_out} more"),
            type_name: None,
            reference: 0,
        });
    }
    for part in &mut parts {
        shorten(&mut part.value);
    }
    parts
}

/// The variable, or the field of one, whose name is at the byte `column` of `line`: with a
/// field, what it is of too (`a.b` at the `b`), and not what comes after. `None` where there
/// is no name, and for a field of something else, like what a call gives: to ask for it
/// could do again what the call does.
fn expression_at(line: &str, column: usize) -> Option<&str> {
    let named = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let start_of = |end: usize| line[..end].trim_end_matches(named).len();
    let after = line.get(column..)?;
    let end = column + (after.len() - after.trim_start_matches(named).len());
    if end == column {
        return None;
    }
    let mut start = start_of(end);
    loop {
        let before = &line[..start];
        // What spreads or a range (`..b`) is not a field.
        let links = ["?.", "->", "::", "."];
        let link = links.iter().find(|link| before.ends_with(**link));
        let Some(link) = link.filter(|_| !before.ends_with("..")) else {
            break;
        };
        let end = start - link.len();
        start = start_of(end);
        if start == end {
            return None;
        }
    }
    let expression = &line[start..end];
    let first = expression.chars().next();
    (!first.is_some_and(char::is_numeric)).then_some(expression)
}

#[cfg(test)]
mod tests {
    use super::{DebugVariable, MAX_PARTS, MAX_VALUE, expression_at, first_parts};

    #[test]
    fn a_long_list_says_how_many_parts_are_left_out() {
        let parts = |count: usize| {
            let part = |index: usize| DebugVariable {
                name: format!("[{index}]"),
                value: "0".into(),
                type_name: None,
                reference: 0,
            };
            first_parts((0..count).map(part).collect())
        };
        assert_eq!(parts(MAX_PARTS).len(), MAX_PARTS);
        assert_eq!(parts(MAX_PARTS).last().unwrap().value, "0");
        let many = parts(MAX_PARTS + 7);
        assert_eq!(many.len(), MAX_PARTS + 1);
        assert_eq!(many.last().unwrap().value, "7 more");
        let mut long = parts(1);
        long[0].value = "é".repeat(MAX_VALUE + 1);
        let cut = first_parts(long).remove(0).value;
        assert_eq!(cut, "é".repeat(MAX_VALUE) + "…");
    }

    #[test]
    fn the_expression_is_the_name_with_what_it_is_a_field_of() {
        // `^` is where the pointer is, before the character it is on.
        for (line, expected) in [
            ("let ^count = 1;", Some("count")),
            ("let cou^nt = 1;", Some("count")),
            ("let count^ = 1;", None),
            ("a.^b.c", Some("a.b")),
            ("^a.b.c", Some("a")),
            ("a.b.^c + d", Some("a.b.c")),
            ("(self->po^int)", Some("self->point")),
            ("cards::LI^MIT", Some("cards::LIMIT")),
            ("$deck?.^top", Some("$deck?.top")),
            ("0..^end", Some("end")),
            ("f(...^rest)", Some("rest")),
            ("deal().^top", None),
            ("cards[0].^top", None),
            ("1^2", None),
            ("1.^5", None),
            (" ^ ", None),
            ("^", None),
            ("né^e.x", Some("née")),
        ] {
            let column = line.find('^').unwrap();
            let text = line.replace('^', "");
            assert_eq!(expression_at(&text, column), expected, "{line}");
        }
    }
}
