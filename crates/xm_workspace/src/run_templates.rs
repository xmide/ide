//! Add Run Configuration: the user's file of run configurations is text they write (see
//! `user_run_configurations.rs`), and this writes the start of an entry for them.
//!
//! What can be added: a program to run, the same with each installed debugger that has an
//! adapter, and what each debugger says it can be started on (its named configurations).
//! The one chosen is added at the end of the file, in its editor, so it is undone like
//! anything typed and saved when the user is done with it.

use std::fmt::Write;

use gpui::{App, AppContext, Context, Entity, SharedString, Window};
use serde_json::Value;
use xm_editor::Editor;

use crate::debug_sessions::{DebugStart, DebuggerRegistry, DeclaredDebugger};
use crate::user_run_configurations::USER_RUN_FILE;
use crate::{CommandPalette, Notification, NotificationLevel, PaletteEvent, Workspace, notify};

/// Something that can be added to the file.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RunTemplate {
    /// What the list to choose from says.
    pub title: String,
    /// How it is debugged, if it is: the debugger and, for one of its named
    /// configurations, the request and what the adapter is told.
    debug: Option<TemplateDebug>,
}

#[derive(Clone, Debug, PartialEq)]
struct TemplateDebug {
    debugger: String,
    /// Whether the debugger fills in the program that is run (decision-56): then nothing
    /// has to be said to its adapter.
    takes_program: bool,
    named: Option<(DebugStart, Value)>,
}

/// What can be added with these debuggers installed, a plain run first.
pub(crate) fn run_templates(debuggers: &[DeclaredDebugger]) -> Vec<RunTemplate> {
    let mut templates = vec![RunTemplate {
        title: "Run a program".into(),
        debug: None,
    }];
    for debugger in debuggers {
        let takes_program = debugger.launch.program.is_some();
        let of = |named| TemplateDebug {
            debugger: debugger.id.to_string(),
            takes_program,
            named,
        };
        templates.push(RunTemplate {
            title: format!(
                "Run and debug with {} ({})",
                debugger.id, debugger.owner_name
            ),
            debug: Some(of(None)),
        });
        for configuration in &debugger.configurations {
            // The file being edited is not known in the user's file: a place to fill in.
            let arguments = (configuration.arguments)(&|variable| match variable {
                "root" => "${root}".into(),
                _ => "${root}/FILE".into(),
            });
            templates.push(RunTemplate {
                title: format!("{}: {}", debugger.id, configuration.name),
                debug: Some(of(Some((configuration.start, arguments)))),
            });
        }
    }
    templates
}

/// A name for a new entry that `file`, the text of the user's file, does not use.
pub(crate) fn unused_run_name(file: &str) -> String {
    let lines = || file.lines().map(str::trim_start);
    let is_used = |name: &str| {
        let written = format!("name = {}", toml_text(name));
        lines().any(|line| line.starts_with(&written))
    };
    let base = "New Configuration";
    let numbered = (2..).map(|number| format!("{base} {number}"));
    let mut names = std::iter::once(base.to_owned()).chain(numbered);
    names.find(|name| !is_used(name)).unwrap_or_default()
}

impl RunTemplate {
    /// The text of the entry, called `name`.
    pub(crate) fn text(&self, name: &str) -> String {
        let mut text = format!("[[run]]\nname = {}\n", toml_text(name));
        let Some(debug) = &self.debug else {
            text += "program = \"echo\"               # a name in the PATH, or a path from this folder\n";
            text += "args = [\"hello\"]\n";
            return text;
        };
        text += "program = \"path/to/program\"    # what Run starts";
        text += match (&debug.named, debug.takes_program) {
            (None, true) => ", and Debug debugs\n",
            _ => "\n",
        };
        text += "args = []\n\n[run.debug]\n";
        let _ = writeln!(text, "debugger = {}", toml_text(&debug.debugger));
        match &debug.named {
            Some((start, arguments)) => {
                let request = match start {
                    DebugStart::Launch => "launch",
                    DebugStart::Attach => "attach",
                };
                let _ = writeln!(text, "request = \"{request}\"");
                let told = inline(arguments);
                let _ = writeln!(text, "arguments = {told}   # what its adapter is told");
            }
            // The program, its arguments, its folder and its environment are filled in.
            None if debug.takes_program => {}
            None => text += "arguments = {}   # what its adapter is told, in its own terms\n",
        }
        text
    }
}

/// A text as TOML writes it.
fn toml_text(text: &str) -> String {
    toml::Value::String(text.to_owned()).to_string()
}

/// A JSON value as TOML writes it on one line. TOML has no null: it is left out of a
/// table, and is an empty text elsewhere.
fn inline(value: &Value) -> String {
    match value {
        Value::Null => "\"\"".into(),
        Value::Bool(_) | Value::Number(_) => value.to_string(),
        Value::String(text) => toml_text(text),
        Value::Array(items) => {
            let items: Vec<_> = items.iter().map(inline).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Object(fields) => {
            let fields = fields.iter().filter(|(_, value)| !value.is_null());
            let is_bare = |key: &str| {
                let allowed = |it: char| it.is_ascii_alphanumeric() || it == '_' || it == '-';
                !key.is_empty() && key.chars().all(allowed)
            };
            let field = |(key, value): (&String, &Value)| match is_bare(key) {
                true => format!("{key} = {}", inline(value)),
                false => format!("{} = {}", toml_text(key), inline(value)),
            };
            let fields: Vec<_> = fields.map(field).collect();
            match fields.is_empty() {
                true => "{}".into(),
                false => format!("{{ {} }}", fields.join(", ")),
            }
        }
    }
}

impl Workspace {
    /// Run: Add Run Configuration, or the button of the panel: the user chooses what to
    /// add, among what there is with the debuggers installed.
    pub fn add_run_configuration(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project().is_none() {
            let text = "Open a folder first: run configurations are kept in it.";
            let told = Notification::new(NotificationLevel::Info, "Run", text);
            return notify(told, cx);
        }
        let registry = cx.try_global::<DebuggerRegistry>();
        let templates = run_templates(registry.map_or(&[][..], DebuggerRegistry::debuggers));
        let item = |(index, it): (usize, &RunTemplate)| {
            (
                index.to_string().into(),
                SharedString::from(it.title.clone()),
            )
        };
        let items: Vec<(SharedString, SharedString)> =
            templates.iter().enumerate().map(item).collect();
        self.file_finder = None;
        let picker =
            cx.new(|cx| CommandPalette::pick(items, "Add which configuration", window, cx));
        let subscription = cx.subscribe_in(
            &picker,
            window,
            move |this, _, event: &PaletteEvent, window, cx| {
                this.close_command_palette(window, cx);
                let chosen = match event {
                    PaletteEvent::Confirmed(id) => {
                        id.parse().ok().and_then(|it: usize| templates.get(it))
                    }
                    PaletteEvent::Dismissed => None,
                };
                if let Some(template) = chosen {
                    this.add_run_template(template, window, cx);
                }
            },
        );
        self.command_palette = Some((picker, subscription));
        cx.notify();
    }

    /// Adds `template` at the end of the user's file, in its editor, and leaves the cursor
    /// on the new entry.
    pub(crate) fn add_run_template(
        &mut self,
        template: &RunTemplate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let template = template.clone();
        self.with_user_run_file(window, cx, move |this, path, window, cx| {
            this.open_file(&path, window, cx);
            // In its editor: now, or once the file is read from the machine it is on.
            let add = move |_: &mut Self, editor: &Entity<Editor>, cx: &mut Context<Self>| {
                add_to_run_file(&template, editor, cx);
            };
            let reading = |this: &Self, cx: &App| {
                let view = this.area.pane.read(cx).active_view().cloned();
                let message =
                    view.and_then(|view| view.downcast::<crate::file_tab::FileMessage>().ok());
                message.is_some_and(|message| message.read(cx).is_reading())
            };
            let waits = reading(this, cx);
            if !this.in_active_editor(cx, add) && !waits {
                let text = format!("{USER_RUN_FILE} is not shown as text: nothing was added.");
                notify(Notification::new(NotificationLevel::Error, "Run", text), cx);
            }
        });
    }
}

/// Adds `template` at the end of the text of `editor`, and leaves the cursor on it.
fn add_to_run_file(template: &RunTemplate, editor: &Entity<Editor>, cx: &mut Context<Workspace>) {
    {
        let document = editor.read(cx).document().clone();
        let line = document.update(cx, |document, cx| {
            let before = document.buffer().text();
            // After what is there, a line apart.
            let gap = match before.trim_end_matches(' ') {
                text if text.is_empty() || text.ends_with("\n\n") => "",
                text if text.ends_with('\n') => "\n",
                _ => "\n\n",
            };
            let entry = template.text(&unused_run_name(&before));
            let end = before.len();
            document.replace(&[(end..end, &format!("{gap}{entry}"))], cx);
            format!("{before}{gap}").lines().count()
        });
        // Once its editor has the new text: until then the line is past its end.
        let editor = editor.clone();
        cx.defer(move |cx| {
            editor.update(cx, |editor, cx| {
                let buffer = editor.buffer();
                let line = line.min(buffer.line_count() - 1);
                if let Ok(offset) = buffer.point_to_offset(xm_text::Point::new(line, 0)) {
                    editor.set_selections(xm_text::Selection::cursor(offset).into(), cx);
                }
            });
        });
    }
}
