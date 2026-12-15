//! Between the view types of the plugin API as the WebAssembly runtime gives them
//! (`xm_plugin_host::view`) and the ones `xm_ui_tree` holds and draws. The two sets say the
//! same thing; they are separate so `xm_ui_tree` does not need the runtime.

use gpui::App;
use xm_editor::{
    DecorationColor, GutterMarker, InlineText, LineText, MarkerIcon, MarkerLook, RangeDecoration,
    RangeStyle,
};
use xm_plugin_host::view as wit;
use xm_plugin_host::{decorations, run, tests};
use xm_text::SyntaxKind;
use xm_ui_tree as ui;
use xm_workspace::{DocumentDecorations, TestState};

fn column(column: wit::TableColumn) -> ui::TableColumn {
    ui::TableColumn {
        title: column.title,
        width: column.width,
    }
}

fn node(node: wit::Node) -> ui::Node {
    let kind = match node.kind {
        wit::NodeKind::Column => ui::NodeKind::Column,
        wit::NodeKind::Row => ui::NodeKind::Row,
        wit::NodeKind::Text(text) => ui::NodeKind::Text(text),
        wit::NodeKind::Button(label) => ui::NodeKind::Button(label),
        wit::NodeKind::TextInput(input) => ui::NodeKind::TextInput(ui::TextInput {
            value: input.value,
            placeholder: input.placeholder,
        }),
        wit::NodeKind::List => ui::NodeKind::List,
        wit::NodeKind::Table(table) => ui::NodeKind::Table(ui::Table {
            columns: table.columns.into_iter().map(column).collect(),
            row_count: table.row_count,
            header: table.header,
            version: table.version,
            sortable: table.sortable,
            sorted_by: table.sorted_by.map(|sort| ui::TableSort {
                column: sort.column,
                descending: sort.descending,
            }),
            filterable: table.filterable,
        }),
        wit::NodeKind::Image(image) => ui::NodeKind::Image(ui::Image {
            data: image.data.into(),
            width: image.width,
        }),
        wit::NodeKind::Markdown(text) => ui::NodeKind::Markdown(text),
    };
    ui::Node {
        id: node.id,
        kind,
        children: node.children,
    }
}

pub(crate) fn tree(tree: wit::Tree) -> ui::Tree {
    ui::Tree {
        root: tree.root,
        nodes: tree.nodes.into_iter().map(node).collect(),
    }
}

pub(crate) fn patch(patch: wit::Patch) -> ui::Patch {
    match patch {
        wit::Patch::SetTree(new) => ui::Patch::SetTree(tree(new)),
        wit::Patch::SetNode(new) => ui::Patch::SetNode(node(new)),
        wit::Patch::RemoveNode(id) => ui::Patch::RemoveNode(id),
        wit::Patch::SetRows(page) => ui::Patch::SetRows {
            node: page.node,
            first: page.first,
            rows: page.rows,
        },
    }
}

pub(crate) fn event(event: ui::Event) -> wit::Event {
    match event {
        ui::Event::Click(id) => wit::Event::Click(id),
        ui::Event::InputChanged { node, value } => {
            wit::Event::InputChanged(wit::InputChange { node, value })
        }
        ui::Event::RowsNeeded { node, first, count } => {
            wit::Event::RowsNeeded(wit::RowRange { node, first, count })
        }
        ui::Event::SortRequested { node, sort } => {
            let sort = sort.map(|sort| wit::TableSort {
                column: sort.column,
                descending: sort.descending,
            });
            wit::Event::SortRequested(wit::SortRequest { node, sort })
        }
        ui::Event::FilterRequested { node, column, text } => {
            wit::Event::FilterRequested(wit::FilterRequest { node, column, text })
        }
        ui::Event::LinkClicked { node, target } => {
            wit::Event::LinkClicked(wit::LinkClick { node, target })
        }
    }
}

/// A colour of the plugin API as the editor takes it. The colours of syntax highlighting
/// follow the theme; the others are those of the theme as it is now.
fn color(color: decorations::Color, cx: &App) -> DecorationColor {
    use decorations::ThemeColor as Theme;
    let colors = xm_theme::colors(cx);
    let kind = match color {
        decorations::Color::Rgba(rgba) => return DecorationColor::Color(gpui::rgba(rgba).into()),
        decorations::Color::Theme(theme) => match theme {
            Theme::Text => return DecorationColor::Color(colors.text),
            Theme::Muted => return DecorationColor::Color(colors.text_muted),
            Theme::Accent => return DecorationColor::Color(colors.accent),
            Theme::Info => return DecorationColor::Color(colors.notification_info),
            Theme::Warning => return DecorationColor::Color(colors.notification_warning),
            Theme::Error => return DecorationColor::Color(colors.notification_error),
            Theme::Comment => SyntaxKind::Comment,
            Theme::Keyword => SyntaxKind::Keyword,
            Theme::String => SyntaxKind::String,
            Theme::Number => SyntaxKind::Number,
            Theme::Constant => SyntaxKind::Constant,
            Theme::Type => SyntaxKind::Type,
            Theme::Function => SyntaxKind::Function,
            Theme::Variable => SyntaxKind::Variable,
            Theme::Property => SyntaxKind::Property,
            Theme::Operator => SyntaxKind::Operator,
            Theme::Punctuation => SyntaxKind::Punctuation,
            Theme::Attribute => SyntaxKind::Attribute,
        },
    };
    DecorationColor::Syntax(kind)
}

/// A set of decorations of the plugin API as the workspace takes it.
pub(crate) fn decorations(set: decorations::DecorationSet, cx: &App) -> DocumentDecorations {
    let color = |given: Option<decorations::Color>| given.map(|given| color(given, cx));
    let range = |range: decorations::RangeDecoration| RangeDecoration {
        range: range.start as usize..range.end as usize,
        style: RangeStyle {
            foreground: color(range.style.foreground),
            background: color(range.style.background),
            underline: color(range.style.underline),
        },
        hover: range.hover.map(Into::into),
    };
    let line_text = |text: decorations::LineText| LineText {
        line: text.line as usize,
        text: text.text.into(),
        color: color(text.color),
        hover: text.hover.map(Into::into),
        action: text.action.map(Into::into),
    };
    let inline_text = |text: decorations::InlineText| InlineText {
        offset: text.offset as usize,
        text: text.text.into(),
        color: color(text.color),
        hover: text.hover.map(Into::into),
        action: text.action.map(Into::into),
    };
    let marker = |marker: decorations::GutterMarker| {
        let icon = match marker.icon {
            decorations::MarkerIcon::Dot => MarkerIcon::Dot,
            decorations::MarkerIcon::Ring => MarkerIcon::Ring,
            // A glyph is one character: more would not fit the lane.
            decorations::MarkerIcon::Glyph(glyph) => {
                MarkerIcon::Glyph(glyph.chars().take(1).collect::<String>().into())
            }
        };
        let color = match self::color(marker.color, cx) {
            DecorationColor::Color(color) => color,
            DecorationColor::Syntax(kind) => xm_theme::colors(cx).syntax.color(kind),
        };
        let look = MarkerLook {
            icon,
            color,
            tooltip: marker.hover.map(Into::into),
        };
        let line = marker.line as usize;
        (GutterMarker { line, look }, marker.action.map(Into::into))
    };
    DocumentDecorations {
        markers: set.gutter_markers.into_iter().map(marker).collect(),
        ranges: set.ranges.into_iter().map(range).collect(),
        line_texts: set.line_texts.into_iter().map(line_text).collect(),
        inline_texts: set.inline_texts.into_iter().map(inline_text).collect(),
    }
}

/// A test as a plugin describes it, as the test explorer keeps it.
pub(crate) fn test_item(item: tests::TestItem) -> xm_workspace::TestItem {
    xm_workspace::TestItem {
        id: item.id,
        parent: item.parent,
        label: item.label,
        file: item.file.map(Into::into),
        line: item.line,
    }
}

/// What a plugin reports of a test, as the test explorer keeps it.
pub(crate) fn test_result(result: tests::TestResult) -> xm_workspace::TestResult {
    let state = match result.state {
        tests::TestState::Running => TestState::Running,
        tests::TestState::Passed => TestState::Passed,
        tests::TestState::Failed => TestState::Failed,
        tests::TestState::Skipped => TestState::Skipped,
    };
    xm_workspace::TestResult {
        state,
        message: result.message,
        file: result.file.map(Into::into),
        line: result.line,
        duration_ms: result.duration_ms,
    }
}

/// What a plugin says a run configuration is debugged with, as the IDE keeps it
/// (decision-37).
///
/// # Errors
/// What is wrong with its arguments: they are not a JSON object.
fn run_debug(it: run::RunDebug) -> Result<xm_workspace::RunDebug, String> {
    let arguments = match it.arguments.trim() {
        "" => serde_json::Value::Object(serde_json::Map::new()),
        text => serde_json::from_str(text).map_err(|error| error.to_string())?,
    };
    if !arguments.is_object() {
        return Err("they are not a JSON object".to_string());
    }
    Ok(xm_workspace::RunDebug {
        debugger: it.debugger,
        start: match it.request {
            run::DebugRequest::Launch => xm_workspace::DebugStart::Launch,
            run::DebugRequest::Attach => xm_workspace::DebugStart::Attach,
        },
        arguments,
    })
}

/// Something that can be run as a plugin describes it, as the IDE keeps it, and what is
/// wrong with the arguments it is debugged with, if they cannot be taken: it is kept
/// then as something that cannot be debugged.
pub(crate) fn run_configuration(
    it: run::RunConfiguration,
) -> (xm_workspace::RunConfiguration, Option<String>) {
    let (debug, wrong) = match it.debug.map(run_debug) {
        None => (None, None),
        Some(Ok(debug)) => (Some(debug), None),
        Some(Err(wrong)) => (None, Some(wrong)),
    };
    let kept = xm_workspace::RunConfiguration {
        id: it.id,
        label: it.label,
        program: it.program,
        args: it.args,
        cwd: it.cwd.map(Into::into),
        env: it.env,
        debug,
    };
    (kept, wrong)
}
