//! Between the view types of the plugin API as the WebAssembly runtime gives them
//! (`xm_plugin_host::view`) and the ones `xm_ui_tree` holds and draws. The two sets say the
//! same thing; they are separate so `xm_ui_tree` does not need the runtime.

use std::collections::HashMap;
use std::ops::Range;

use gpui::MouseButton;
use xm_editor::{
    GutterMarker, InlineText, LineText, MarkerIcon, MarkerLook, RangeDecoration, RangeStyle,
    ShownAt,
};
use xm_icons::Icon;
use xm_plugin_api::{ScmAction, ScmActionOn, ScmName};
use xm_plugin_host::language_servers::CommandOutcome;
use xm_plugin_host::view as wit;
use xm_plugin_host::{decorations, drawing, questions, run, scm, tests};
use xm_scm::{
    AboutFile, ChangeGroup, ChangeSet, ChangedFile, Commit, CommitName, Comparison, FileState,
    FileVersion, Head, HistoryPage, HistoryQuery, ItemList, ListItem, NameKind, RepositoryInfo,
    RepositoryKind, SetEvent, SetSwitch,
};
use xm_text::SyntaxKind;
use xm_ui_tree as ui;
use xm_workspace::{
    ActionOn, ActionTarget, Answer, Choice, DocumentDecorations, HistoryTarget, ProviderAction,
    Question, TestState,
};

/// A question of a plugin, to choose from a list.
pub(crate) fn choice_question(asked: questions::ChoiceQuestion) -> Question {
    let choices = asked.choices.into_iter().map(|choice| Choice {
        id: choice.id.into(),
        label: choice.label.into(),
        note: choice.note.map(Into::into),
        detail: choice.detail.map(Into::into),
        icon: choice.icon.and_then(|name| Icon::named(&name)),
        is_chosen: choice.chosen,
    });
    Question::Choose {
        title: asked.title.into(),
        choices: choices.collect(),
        several: asked.several,
    }
}

/// A question of a plugin, to type a text.
pub(crate) fn text_question(asked: questions::TextQuestion) -> Question {
    Question::Type {
        title: asked.title.into(),
        value: asked.value,
        placeholder: asked.placeholder.unwrap_or_default().into(),
    }
}

/// What the user answered, for the plugin.
pub(crate) fn answer(answer: Answer) -> questions::Answer {
    match answer {
        Answer::None => questions::Answer::None,
        Answer::Chosen(ids) => {
            questions::Answer::Chosen(ids.into_iter().map(|id| id.to_string()).collect())
        }
        Answer::Text(text) => questions::Answer::Text(text),
    }
}

/// What a provider of source control says a repository is.
pub(crate) fn repository(said: scm::Repository) -> RepositoryInfo {
    RepositoryInfo {
        name: said.name,
        kind: match said.kind {
            scm::RepositoryKind::Main => RepositoryKind::Main,
            scm::RepositoryKind::Worktree => RepositoryKind::Worktree,
            scm::RepositoryKind::Submodule => RepositoryKind::Submodule,
        },
        parent: said.parent.map(Into::into),
        head: said.head.map(|head| Head {
            name: head.name,
            is_detached: head.detached,
            upstream: head.upstream,
            ahead: head.ahead,
            behind: head.behind,
            operation: head.operation,
        }),
        watched: said.watch.into_iter().map(Into::into).collect(),
        offers: said.offers,
        base: said.base.map(file_version),
        versions: said.versions.into_iter().map(file_version).collect(),
        history: said.history,
    }
}

fn file_version(said: scm::FileVersion) -> FileVersion {
    FileVersion {
        id: said.id,
        title: said.title,
        stamp: said.stamp,
    }
}

/// What else a repository has.
pub(crate) fn item_list(said: scm::ItemList) -> ItemList {
    let item = |it: scm::ListItem| ListItem {
        id: it.id,
        title: it.title,
        note: it.note,
        icon: it.icon,
    };
    ItemList {
        id: said.id,
        label: said.label,
        items: said.items.into_iter().map(item).collect(),
    }
}

/// What the user chose to have an action done to.
pub(crate) fn action_target(chosen: ActionTarget) -> scm::ActionTarget {
    let version = |it: FileVersion| scm::FileVersion {
        id: it.id,
        title: it.title,
        stamp: it.stamp,
    };
    // An editor holds no text with more lines.
    let range = |it: Range<usize>| scm::LineRange {
        start: it.start.try_into().unwrap_or(u32::MAX),
        end: it.end.try_into().unwrap_or(u32::MAX),
    };
    scm::ActionTarget {
        group: chosen.group,
        files: chosen.files,
        items: chosen.items,
        lines: chosen.lines.map(|lines| scm::ChosenLines {
            compare: scm::Comparison {
                old: version(lines.compare.old),
                new: lines.compare.new.map(version),
            },
            blocks: lines
                .blocks
                .into_iter()
                .map(|[old, new]| scm::LineBlock {
                    old: range(old),
                    new: range(new),
                })
                .collect(),
        }),
    }
}

/// A set of changes: what is known of a file is kept by the path it is known by here.
pub(crate) fn change_set(said: scm::ChangeSet) -> ChangeSet {
    let mut about = HashMap::new();
    let mut files = Vec::new();
    for it in said.files {
        let known = AboutFile {
            counts: it.lines.map(|it| [it.removed as usize, it.added as usize]),
            is_generated: it.is_generated,
        };
        about.entry(it.file.path.clone()).or_insert(known);
        files.push(it.file);
    }
    let changes = change_group(scm::ChangeGroup {
        id: said.id,
        label: said.title,
        files,
        compare: Some(said.compare),
    });
    ChangeSet {
        changes,
        note: said.note,
        about,
        switches: said
            .switches
            .into_iter()
            .map(|it| SetSwitch {
                id: it.id,
                label: it.label,
                is_on: it.is_on,
            })
            .collect(),
    }
}

/// What the user did with one.
pub(crate) fn set_event(event: SetEvent) -> scm::SetEvent {
    match event {
        SetEvent::Closed => scm::SetEvent::Closed,
        SetEvent::Switched(it) => scm::SetEvent::Switched(scm::SetSwitch {
            id: it.id,
            label: it.label,
            is_on: it.is_on,
        }),
    }
}

/// Which commits of a history are asked for.
pub(crate) fn history_query(asked: HistoryQuery) -> scm::HistoryQuery {
    scm::HistoryQuery {
        names: asked.names,
        file: asked.file,
        lines: asked.lines.map(|it| scm::LineRange {
            start: it.start,
            end: it.end,
        }),
        author: asked.author,
        text: asked.text,
    }
}

/// A name that points at a commit.
pub(crate) fn commit_name(said: scm::CommitName) -> CommitName {
    CommitName {
        id: said.id,
        title: said.title,
        kind: match said.kind {
            scm::NameKind::Branch => NameKind::Branch,
            scm::NameKind::RemoteBranch => NameKind::RemoteBranch,
            scm::NameKind::Tag => NameKind::Tag,
            scm::NameKind::Other => NameKind::Other,
        },
        is_current: said.is_current,
    }
}

/// Some of the commits of a history.
pub(crate) fn history_page(said: scm::HistoryPage) -> HistoryPage {
    let commit = |said: scm::Commit| Commit {
        id: said.id,
        short_id: said.short_id,
        parents: said.parents,
        author: said.author,
        email: said.email,
        time: said.time,
        summary: said.summary,
        body: said.body,
        names: said.names.into_iter().map(commit_name).collect(),
        is_head: said.is_head,
        is_unsent: said.is_unsent,
    };
    HistoryPage {
        commits: said.commits.into_iter().map(commit).collect(),
        next: said.next,
    }
}

fn named(kind: ScmName) -> (NameKind, bool) {
    match kind {
        ScmName::CurrentBranch => (NameKind::Branch, true),
        ScmName::Branch => (NameKind::Branch, false),
        ScmName::RemoteBranch => (NameKind::RemoteBranch, false),
        ScmName::Tag => (NameKind::Tag, false),
        ScmName::Other => (NameKind::Other, false),
    }
}

/// What the user chose of a history to have an action done to.
pub(crate) fn history_target(chosen: HistoryTarget) -> scm::HistoryTarget {
    match chosen {
        HistoryTarget::Commits(ids) => scm::HistoryTarget::Commits(ids),
        HistoryTarget::Name(id) => scm::HistoryTarget::Name(id),
    }
}

/// What a provider of source control says in its manifest that it can do.
pub(crate) fn provider_action(declared: &ScmAction) -> ProviderAction {
    ProviderAction {
        id: declared.id.clone().into(),
        title: declared.title.clone().into(),
        on: match declared.on {
            ScmActionOn::Repository => ActionOn::Repository,
            ScmActionOn::Group => ActionOn::Group,
            ScmActionOn::File => ActionOn::Files,
            ScmActionOn::Message => ActionOn::Message,
            ScmActionOn::Head => ActionOn::Head,
            ScmActionOn::Upstream => ActionOn::Upstream,
            ScmActionOn::Lines => ActionOn::Lines,
            ScmActionOn::Commit => ActionOn::Commit,
            ScmActionOn::Commits => ActionOn::Commits,
            ScmActionOn::Name => ActionOn::Name,
            ScmActionOn::Item => ActionOn::Items,
        },
        groups: declared.groups.clone(),
        names: declared.names.iter().map(|it| named(*it)).collect(),
        opens: declared.opens,
        button: declared.button.as_deref().and_then(Icon::named),
        when_offered: declared.when_offered,
        of_file: declared.of_file,
    }
}

/// Files that changed in the same way.
pub(crate) fn change_group(said: scm::ChangeGroup) -> ChangeGroup {
    let file = |said: scm::ChangedFile| ChangedFile {
        path: said.path,
        state: match said.state {
            scm::FileState::Modified => FileState::Modified,
            scm::FileState::TypeChanged => FileState::TypeChanged,
            scm::FileState::Added => FileState::Added,
            scm::FileState::Deleted => FileState::Deleted,
            scm::FileState::Renamed => FileState::Renamed,
            scm::FileState::Copied => FileState::Copied,
            scm::FileState::Untracked => FileState::Untracked,
            scm::FileState::Conflict => FileState::Conflict,
        },
        original_path: said.original_path,
    };
    ChangeGroup {
        id: said.id,
        label: said.label,
        files: said.files.into_iter().map(file).collect(),
        compare: said.compare.map(|it| Comparison {
            old: file_version(it.old),
            new: it.new.map(file_version),
        }),
    }
}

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
        wit::NodeKind::Canvas(canvas) => ui::NodeKind::Canvas(ui::Canvas {
            width: canvas.width,
            height: canvas.height,
            commands: canvas.commands.into_iter().map(command).collect(),
            pointer: canvas.pointer,
            navigable: canvas.navigable,
        }),
        wit::NodeKind::Markdown(text) => ui::NodeKind::Markdown(text),
        wit::NodeKind::Code(code) => ui::NodeKind::Code(ui::Code {
            text: code.text.into(),
            language: code.language,
        }),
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
        ui::Event::CanvasResized {
            node,
            width,
            height,
            character_width,
        } => wit::Event::CanvasResized(wit::CanvasSize {
            node,
            width,
            height,
            character_width,
        }),
        ui::Event::CanvasPointer {
            node,
            action,
            position: ui::Position { x, y },
            button,
            click_count,
            modifiers,
        } => {
            let mut held = wit::Modifiers::empty();
            for (down, modifier) in [
                (modifiers.shift, wit::Modifiers::SHIFT),
                (modifiers.alt, wit::Modifiers::ALT),
                (modifiers.secondary(), wit::Modifiers::PRIMARY),
            ] {
                if down {
                    held |= modifier;
                }
            }
            wit::Event::CanvasPointer(wit::PointerEvent {
                node,
                action: match action {
                    ui::PointerAction::Moved => wit::PointerAction::Moved,
                    ui::PointerAction::Left => wit::PointerAction::Left,
                    ui::PointerAction::Pressed => wit::PointerAction::Pressed,
                    ui::PointerAction::Released => wit::PointerAction::Released,
                },
                position: drawing::Point { x, y },
                button: button.map(|button| match button {
                    MouseButton::Right => wit::PointerButton::Secondary,
                    MouseButton::Middle => wit::PointerButton::Middle,
                    _ => wit::PointerButton::Primary,
                }),
                click_count: u32::try_from(click_count).unwrap_or(u32::MAX),
                modifiers: held,
            })
        }
    }
}

/// A colour of the plugin API, by its role in the theme.
fn role(color: decorations::Color) -> ui::Color {
    use decorations::ThemeColor as Theme;
    let kind = match color {
        decorations::Color::Rgba(rgba) => return ui::Color::Rgba(rgba),
        decorations::Color::Theme(theme) => match theme {
            Theme::Text => return ui::Color::Text,
            Theme::Muted => return ui::Color::Muted,
            Theme::Accent => return ui::Color::Accent,
            Theme::Info => return ui::Color::Info,
            Theme::Warning => return ui::Color::Warning,
            Theme::Error => return ui::Color::Error,
            Theme::Border => return ui::Color::Border,
            Theme::Surface => return ui::Color::Surface,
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
    ui::Color::Syntax(kind)
}

fn position(point: drawing::Point) -> ui::Position {
    let drawing::Point { x, y } = point;
    ui::Position { x, y }
}

fn stroke(stroke: drawing::Stroke) -> ui::Stroke {
    ui::Stroke {
        color: role(stroke.color),
        width: stroke.width,
        dashed: stroke.dashed,
    }
}

fn path_step(step: drawing::PathStep) -> ui::PathStep {
    match step {
        drawing::PathStep::MoveTo(to) => ui::PathStep::MoveTo(position(to)),
        drawing::PathStep::LineTo(to) => ui::PathStep::LineTo(position(to)),
        drawing::PathStep::QuadraticTo(curve) => ui::PathStep::QuadraticTo {
            control: position(curve.control),
            to: position(curve.to),
        },
        drawing::PathStep::CubicTo(curve) => ui::PathStep::CubicTo {
            controls: [curve.first_control, curve.second_control].map(position),
            to: position(curve.to),
        },
        drawing::PathStep::Close => ui::PathStep::Close,
    }
}

fn command(command: drawing::Command) -> ui::Command {
    match command {
        drawing::Command::Line(line) => {
            let mut points = line.points.into_iter().map(position);
            let first = points.next().map(ui::PathStep::MoveTo);
            let rest = points.map(ui::PathStep::LineTo);
            ui::Command::Path {
                steps: first.into_iter().chain(rest).collect(),
                fill: None,
                stroke: Some(stroke(line.stroke)),
            }
        }
        drawing::Command::Rectangle(it) => ui::Command::Rectangle {
            origin: position(it.origin),
            width: it.width,
            height: it.height,
            radius: it.radius,
            fill: it.fill.map(role),
            stroke: it.stroke.map(stroke),
        },
        drawing::Command::Circle(it) => ui::Command::Rectangle {
            origin: ui::Position {
                x: it.center.x - it.radius,
                y: it.center.y - it.radius,
            },
            width: it.radius * 2.0,
            height: it.radius * 2.0,
            radius: it.radius,
            fill: it.fill.map(role),
            stroke: it.stroke.map(stroke),
        },
        drawing::Command::Path(it) => ui::Command::Path {
            steps: it.steps.into_iter().map(path_step).collect(),
            fill: it.fill.map(role),
            stroke: it.stroke.map(stroke),
        },
        drawing::Command::Text(it) => ui::Command::Text {
            at: position(it.at),
            content: it.content,
            align: match it.align {
                drawing::TextAlign::Start => ui::TextAlign::Start,
                drawing::TextAlign::Middle => ui::TextAlign::Middle,
                drawing::TextAlign::End => ui::TextAlign::End,
            },
            size: it.size,
            color: role(it.color),
            bold: it.bold,
            monospace: it.monospace,
        },
    }
}

/// What a plugin answered for a command of its language server, as the workspace does it.
pub(crate) fn command_outcome(outcome: CommandOutcome) -> xm_workspace::CommandOutcome {
    use xm_workspace::CommandOutcome as Done;
    match outcome {
        CommandOutcome::Done => Done::Done,
        CommandOutcome::RunTests(tests) => Done::RunTests(tests),
        CommandOutcome::DebugTest(test) => Done::DebugTest(test),
        CommandOutcome::Run(id) => Done::Run(id),
        CommandOutcome::Debug(id) => Done::Debug(id),
        CommandOutcome::ShowLocations(places) => Done::ShowLocations {
            title: places.title,
            places: places.places,
        },
    }
}

/// A set of decorations of the plugin API as the workspace takes it.
pub(crate) fn decorations(set: decorations::DecorationSet) -> DocumentDecorations {
    let range = |range: decorations::RangeDecoration| RangeDecoration {
        range: range.start as usize..range.end as usize,
        style: RangeStyle {
            foreground: range.style.foreground.map(role),
            background: range.style.background.map(role),
            underline: range.style.underline.map(role),
            ..RangeStyle::default()
        },
        hover: range.hover.map(Into::into),
    };
    let line_text = |text: decorations::LineText| LineText {
        line: text.line as usize,
        text: text.text.into(),
        color: text.color.map(role),
        hover: text.hover.map(Into::into),
        action: text.action.map(Into::into),
        shown: match text.only_at_cursor {
            true => ShownAt::BareCursor,
            false => ShownAt::EveryLine,
        },
    };
    let inline_text = |text: decorations::InlineText| InlineText {
        offset: text.offset as usize,
        text: text.text.into(),
        color: text.color.map(role),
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
        let look = MarkerLook {
            icon,
            color: role(marker.color),
            tooltip: marker.hover.map(Into::into),
            line_background: None,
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
pub(crate) fn run_debug(it: run::RunDebug) -> Result<xm_workspace::RunDebug, String> {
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
        build: it.build.map(|build| xm_workspace::BuildStep {
            program: build.program,
            args: build.args,
            cwd: build.cwd.map(Into::into),
            env: build.env,
        }),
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

/// What a profiler of a manifest measures.
pub(crate) fn measure(it: &xm_plugin_api::ProfileMeasure) -> xm_workspace::ProfileMeasure {
    match it {
        xm_plugin_api::ProfileMeasure::Cpu => xm_workspace::ProfileMeasure::Cpu,
        xm_plugin_api::ProfileMeasure::Memory => xm_workspace::ProfileMeasure::Memory,
    }
}

/// The other way: something that can be run as a plugin is told of it, to record it.
pub(crate) fn run_configuration_told(it: xm_workspace::RunConfiguration) -> run::RunConfiguration {
    let folder = |cwd: Option<std::path::PathBuf>| cwd.map(|it| it.to_string_lossy().into_owned());
    run::RunConfiguration {
        id: it.id,
        label: it.label,
        program: it.program,
        args: it.args,
        cwd: folder(it.cwd),
        env: it.env,
        debug: it.debug.map(|debug| run::RunDebug {
            debugger: debug.debugger,
            request: match debug.start {
                xm_workspace::DebugStart::Launch => run::DebugRequest::Launch,
                xm_workspace::DebugStart::Attach => run::DebugRequest::Attach,
            },
            arguments: debug.arguments.to_string(),
            build: debug.build.map(|build| run::BuildStep {
                program: build.program,
                args: build.args,
                cwd: folder(build.cwd),
                env: build.env,
            }),
        }),
    }
}

/// A setting of a plugin, called `key` in the files, as the IDE's settings have it. Without a
/// bound, a number can be any.
pub(crate) fn setting(
    key: String,
    contributed: &xm_plugin_api::SettingContribution,
) -> xm_settings::Setting {
    use xm_plugin_api::SettingKind;
    use xm_settings::Kind;
    let kind = match &contributed.kind {
        SettingKind::Bool => Kind::Bool,
        SettingKind::Integer { min, max } => Kind::Integer {
            min: min.unwrap_or(i64::MIN),
            max: max.unwrap_or(i64::MAX),
        },
        SettingKind::Number { min, max } => Kind::Number {
            min: min.unwrap_or(f64::MIN),
            max: max.unwrap_or(f64::MAX),
        },
        SettingKind::Text => Kind::Text,
        SettingKind::Choice(values) => {
            Kind::Choice(values.iter().cloned().map(Into::into).collect())
        }
        SettingKind::List => Kind::List,
    };
    let default = settings_value(contributed.default.clone());
    xm_settings::Setting {
        key: key.into(),
        kind,
        default,
        description: contributed.description.clone().into(),
        per_language: false,
    }
}

/// A value that a plugin gives a setting, as the IDE's settings have it.
pub(crate) fn settings_value(value: xm_plugin_api::SettingValue) -> xm_settings::Value {
    use xm_plugin_api::SettingValue;
    use xm_settings::Value;
    match value {
        SettingValue::Bool(it) => Value::Bool(it),
        SettingValue::Integer(it) => Value::Integer(it),
        SettingValue::Number(it) => Value::Number(it),
        SettingValue::Text(it) => Value::Text(it),
        SettingValue::List(it) => Value::List(it),
    }
}

/// A value of the IDE's settings as a plugin is given it.
pub(crate) fn setting_value(value: &xm_settings::Value) -> xm_plugin_api::SettingValue {
    use xm_plugin_api::SettingValue;
    use xm_settings::Value;
    match value {
        Value::Bool(it) => SettingValue::Bool(*it),
        Value::Integer(it) => SettingValue::Integer(*it),
        Value::Number(it) => SettingValue::Number(*it),
        Value::Text(it) => SettingValue::Text(it.clone()),
        Value::List(it) => SettingValue::List(it.clone()),
        // Not one a plugin can declare, so none is ever asked for.
        Value::Map(_) => SettingValue::List(Vec::new()),
    }
}

#[cfg(test)]
mod convert_tests {
    use super::*;

    #[test]
    fn a_set_of_changes_keeps_what_is_known_of_its_files() {
        let file = |path: &str, lines: Option<u32>| scm::SetFile {
            file: scm::ChangedFile {
                path: path.into(),
                state: scm::FileState::Modified,
                original_path: None,
            },
            lines: lines.map(|added| scm::LineCounts { removed: 1, added }),
            is_generated: lines.is_none(),
        };
        let version = |id: &str| scm::FileVersion {
            id: id.into(),
            title: id.into(),
            stamp: None,
        };
        let said = scm::ChangeSet {
            id: "one".into(),
            title: "A commit".into(),
            note: Some("a note".into()),
            compare: scm::Comparison {
                old: version("before"),
                new: Some(version("after")),
            },
            files: vec![file("src/a", Some(2)), file("src/lock", None)],
            switches: vec![scm::SetSwitch {
                id: "all".into(),
                label: "All".into(),
                is_on: true,
            }],
        };
        let set = change_set(said);
        let group = &set.changes;
        assert_eq!((&*group.id, &*group.label), ("one", "A commit"));
        let compare = group.compare.as_ref().unwrap();
        assert_eq!(compare.old.id, "before");
        assert_eq!(compare.new.as_ref().unwrap().id, "after");
        let paths: Vec<_> = group.files.iter().map(|it| it.path.as_str()).collect();
        assert_eq!(paths, ["src/a", "src/lock"]);
        assert_eq!(set.about["src/a"].counts, Some([1, 2]));
        assert!(!set.about["src/a"].is_generated && set.about["src/lock"].is_generated);
        assert_eq!(set.note.as_deref(), Some("a note"));
        assert!(set.switches[0].is_on && set.switches[0].id == "all");
    }

    #[test]
    fn the_versions_a_provider_names_reach_the_model() {
        let version = |id: &str, stamp: Option<&str>| scm::FileVersion {
            id: id.into(),
            title: format!("the {id}"),
            stamp: stamp.map(Into::into),
        };
        let expected = |id: &str, stamp: Option<&str>| FileVersion {
            id: id.into(),
            title: format!("the {id}"),
            stamp: stamp.map(Into::into),
        };
        let group = |new| scm::ChangeGroup {
            id: "staged".into(),
            label: "Staged".into(),
            files: Vec::new(),
            compare: Some(scm::Comparison {
                old: version("head", Some("abc")),
                new,
            }),
        };
        let old = expected("head", Some("abc"));
        let compare = change_group(group(Some(version("index", None)))).compare;
        let new = Some(expected("index", None));
        assert_eq!(
            compare,
            Some(Comparison {
                old: old.clone(),
                new
            })
        );
        // The file on disk.
        let compare = change_group(group(None)).compare;
        assert_eq!(compare, Some(Comparison { old, new: None }));

        let said = scm::Repository {
            name: "ide".into(),
            kind: scm::RepositoryKind::Main,
            parent: None,
            head: None,
            watch: Vec::new(),
            offers: Vec::new(),
            base: Some(version("index", None)),
            versions: vec![version("head", Some("1"))],
            history: Some("8f3a".into()),
        };
        let info = repository(said);
        assert_eq!(info.base, Some(expected("index", None)));
        assert_eq!(info.versions, [expected("head", Some("1"))]);
    }
}
