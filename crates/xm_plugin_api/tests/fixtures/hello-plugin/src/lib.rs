//! The smallest xmide plugin: one command that greets the user, one view that does the same
//! for a name typed in it, two commands that run a process and say what it printed, and a
//! custom editor for `*.greeting` files that counts the signatures put on each open card:
//! they are its unsaved changes, which it saves to the file, undoes and reads back when asked.
//! Three commands open such a card in a tab of its own, go to it and close it.
//! The same editor declared with `text = true` shows the card's text and signs it by editing.
//! One command asks the user a question in a notification with buttons; two more show work
//! in progress, which the user can cancel. While a greeting is written it suggests its end.

use std::sync::Mutex;

use xm_plugin_api::guest::{
    self, FolderWindow, LogLevel, MessageLevel, Plugin, SettingValue,
    decorations::{
        self, Color, DecorationSet, DocumentId, GutterMarker, LineText, MarkerIcon,
        RangeDecoration, RangeStyle, ThemeColor,
    },
    drawing::{
        Canvas, Circle, Command, CubicCurve, Line, Path, PathStep, Point, Rectangle, Stroke, Text,
        TextAlign,
    },
    editor::{self, InstanceId, Request, TextEdit},
    files,
    language_servers::{self, CommandOutcome, Locations},
    process::{self, OutputStream, ProcessId, SpawnOptions},
    profiling::{self, Frame, ProfileId, ProfileRequest, Sample},
    questions,
    run::{self, BuildStep, DebugRequest, RunConfiguration, RunDebug},
    scm::{
        self, ActionRun, ActionTarget, ChangeGroup, ChangeSet, ChangedFile, ChosenLines, Commit,
        CommitName, Comparison, FileState, FileVersion, Head, HistoryPage, HistoryQuery,
        HistoryRequest, HistoryTarget, LineCounts, NameKind, NamesRequest, Repository, RepositoryChanges,
        RepositoryId, RepositoryKind, SetEvent, SetFile, SetSwitch, VersionRequest,
    },
    suggestions::{self, FileId, Suggestion, SuggestionOutcome, SuggestionRequest},
    tab,
    tests::{self, TestItem, TestResult, TestState},
    view::{
        Code, Event, Image, Node, NodeId, NodeKind, Patch, PointerAction, PointerEvent, RowPage,
        Table, TableColumn, TableSort, TextInput, Tree,
    },
};

/// The projects it was asked what can be run in: where its language server, if the manifest
/// has one, is told what to greet with.
static ROOTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Gives the server `cards-ls` the plugin's greeting in the project at `root`. The manifest of
/// most tests has no such server, which is no news.
fn tell_server(root: &str) {
    if let Some(SettingValue::Text(greeting)) = guest::get_setting("greeting", Some(root)) {
        let settings = format!(r#"{{"cards": {{"greeting": "{greeting}"}}}}"#);
        let _ = language_servers::set_settings("cards-ls", root, &settings);
    }
}

/// The repositories it looks after, and those it was told are closed: it goes on saying what
/// changed in all of them, which the IDE takes only for the first.
static DECKS: Mutex<Vec<(RepositoryId, String)>> = Mutex::new(Vec::new());
static CLOSED_DECKS: Mutex<Vec<RepositoryId>> = Mutex::new(Vec::new());
/// The shuffling the user asked for that goes on.
static SHUFFLED: Mutex<Vec<ActionRun>> = Mutex::new(Vec::new());

/// How cards were printed, asked for and not answered.
static FORGOTTEN: Mutex<Vec<VersionRequest>> = Mutex::new(Vec::new());

/// Says what the deck in `root` is: a pile is a worktree of the deck in the folder above it.
fn report_deck(repository: RepositoryId, root: &str, marker: &str) {
    let (above, name) = root.rsplit_once('/').unwrap_or(("", root));
    let pile = marker != ".deck";
    let info = Repository {
        name: name.into(),
        kind: match pile {
            true => RepositoryKind::Worktree,
            false => RepositoryKind::Main,
        },
        parent: pile.then(|| above.into()),
        head: Some(Head {
            name: if pile { "spare" } else { "main" }.into(),
            detached: false,
            upstream: (!pile).then(|| "table/main".into()),
            ahead: if pile { 0 } else { 2 },
            behind: if pile { 0 } else { 1 },
            operation: pile.then(|| "Shuffling 1/3".into()),
        }),
        // The cards of a spare are in the box of its deck.
        watch: pile.then(|| format!("{above}/box")).into_iter().collect(),
        offers: pile.then(|| "stop-shuffling".into()).into_iter().collect(),
        base: Some(version("dealt", "As Dealt")),
        versions: vec![version("printed", "As Printed")],
        history: (!pile).then(|| "5 games".into()),
    };
    scm::set_repository(repository, &info);
}

fn version(id: &str, title: &str) -> FileVersion {
    FileVersion {
        id: id.into(),
        title: title.into(),
        stamp: (id == "printed").then(|| "1st edition".into()),
    }
}

/// Says what changed in a deck: `drawn` cards more than the two it always has.
fn report_changes(repository: RepositoryId, drawn: u32) {
    let file = |path: &str, state, from: Option<&str>| ChangedFile {
        path: path.into(),
        state,
        original_path: from.map(Into::into),
    };
    let mut hand = vec![
        file("hearts/queen.greeting", FileState::Modified, None),
        file(
            "spades/ace.greeting",
            FileState::Renamed,
            Some("ace.greeting"),
        ),
    ];
    hand.extend((0..drawn).map(|at| file(&format!("drawn-{at}.greeting"), FileState::Added, None)));
    let groups = [
        ChangeGroup {
            id: "hand".into(),
            label: "In Hand".into(),
            files: hand,
            compare: Some(Comparison {
                old: version("printed", "As Printed"),
                new: Some(version("dealt", "As Dealt")),
            }),
        },
        ChangeGroup {
            id: "table".into(),
            label: "On the Table".into(),
            files: vec![file("joker.greeting", FileState::TypeChanged, None)],
            compare: Some(Comparison {
                old: version("dealt", "As Dealt"),
                new: None,
            }),
        },
    ];
    scm::set_changes(repository, &groups);
}

/// What is not the same in the hands of two games, with or without the joker.
fn hands(with_joker: bool) -> ChangeSet {
    let file = |path: &str, state, from: Option<&str>| SetFile {
        file: ChangedFile {
            path: path.into(),
            state,
            original_path: from.map(Into::into),
        },
        lines: Some(LineCounts {
            removed: 1,
            added: 1,
        }),
        is_generated: path == "score.greeting",
    };
    let mut files = vec![
        file("hearts/queen.greeting", FileState::Modified, None),
        file("score.greeting", FileState::Modified, None),
        file(
            "spades/ace.greeting",
            FileState::Renamed,
            Some("ace.greeting"),
        ),
    ];
    if with_joker {
        files.push(file("joker.greeting", FileState::Added, None));
    }
    ChangeSet {
        id: "hands".into(),
        title: "Two Hands".into(),
        note: Some("2 games apart".into()),
        compare: Comparison {
            old: version("half", "Half"),
            new: Some(version("dealt", "As Dealt")),
        },
        files,
        switches: vec![SetSwitch {
            id: "joker".into(),
            label: "With the Joker".into(),
            is_on: with_joker,
        }],
    }
}

/// What is not the same after a game, or between two.
fn changes_of(games: &[String]) -> ChangeSet {
    ChangeSet {
        id: games.join(" to "),
        title: games.join(" to "),
        ..hands(false)
    }
}

/// The games of a deck, the last first: it was cut in two halves that were put together.
const GAMES: [(&str, &[&str], &str); 5] = [
    ("game-5", &["game-4", "game-3"], "Put the halves together"),
    ("game-4", &["game-2"], "Sort the hearts\n\nBy hand."),
    ("game-3", &["game-2"], "Sort the spades"),
    ("game-2", &["game-1"], "Cut the deck"),
    ("game-1", &[], "Open the box"),
];

fn game(&(id, parents, message): &(&str, &[&str], &str)) -> Commit {
    let (summary, body) = message.split_once("\n\n").unwrap_or((message, ""));
    let number = id.trim_start_matches("game-");
    let name = |id: &str, title: &str, kind, is_current| CommitName {
        id: id.into(),
        title: title.into(),
        kind,
        is_current,
    };
    Commit {
        id: id.into(),
        short_id: number.into(),
        parents: parents.iter().map(|it| (*it).into()).collect(),
        author: if id == "game-3" { "Bob" } else { "Alice" }.into(),
        email: "deck@example.com".into(),
        time: 1_700_000_000 + number.parse::<i64>().unwrap() * 3600,
        summary: summary.into(),
        body: body.into(),
        names: match id {
            "game-5" => vec![name("decks/main", "main", NameKind::Branch, true)],
            "game-3" => vec![
                name("decks/half", "half", NameKind::Branch, false),
                name("table/main", "table/main", NameKind::RemoteBranch, false),
            ],
            "game-1" => vec![name("marks/new", "new", NameKind::Tag, false)],
            _ => Vec::new(),
        },
        is_head: id == "game-5",
        is_unsent: matches!(id, "game-5" | "game-4"),
    }
}

/// The games that a query is for.
fn games(query: &HistoryQuery) -> Vec<Commit> {
    let all: Vec<Commit> = GAMES.iter().map(game).collect();
    let is_named = |it: &&Commit| it.names.iter().any(|name| query.names.contains(&name.id));
    let mut reached: Vec<String> = all
        .iter()
        .filter(is_named)
        .map(|it| it.id.clone())
        .collect();
    if query.names.is_empty() {
        reached.push("game-5".into());
    }
    // Each comes before its parents.
    for game in &all {
        if reached.contains(&game.id) {
            reached.extend(game.parents.iter().cloned());
        }
    }
    let has = |all: &str, part: &Option<String>| {
        let part = part.as_deref().unwrap_or_default().to_lowercase();
        all.to_lowercase().contains(&part)
    };
    let hearts = |it: &Commit| it.id == "game-4";
    all.into_iter()
        .filter(|it| reached.contains(&it.id))
        .filter(|it| query.file.is_none() || hearts(it))
        .filter(|it| has(&format!("{} {}", it.author, it.email), &query.author))
        .filter(|it| {
            let said = format!("{}\n{}\n{}\n{}", it.id, it.author, it.summary, it.body);
            has(&said, &query.text)
        })
        .collect()
}

/// Which lines were chosen, and since when.
fn chosen_lines(lines: &ChosenLines) -> String {
    let blocks = lines.blocks.iter().map(|it| {
        let [old, new] = [it.old, it.new].map(|it| format!("{}..{}", it.start, it.end));
        format!("{old} as {new}")
    });
    let blocks: Vec<_> = blocks.collect();
    let old = &lines.compare.old;
    let stamp = old.stamp.as_deref().unwrap_or_default();
    format!(" {} since {} {stamp}", blocks.join(", "), old.id)
}

// Node ids of the view. They never change, so the IDE keeps the typed text across updates.
const ROOT: NodeId = 1;
const NAME: NodeId = 2;
const GREET: NodeId = 3;
const GREETING: NodeId = 4;

/// The tabs showing the table of squares, each with what it shows of it, and how many rows
/// that table has unfiltered.
static SQUARES: Mutex<Vec<(InstanceId, Squares)>> = Mutex::new(Vec::new());
const SQUARES_ROWS: u64 = 1_000_000;

/// What the canvas of the drawing shows now.
struct Shown {
    width: f32,
    character_width: f32,
    /// Where along the chart its point is, from 0 to 1: it follows the pointer.
    marked: f32,
    /// The corner of the first box, and how far in it is held while it is dragged.
    orders: Point,
    held: Option<Point>,
}

static SHOWN: Mutex<Shown> = Mutex::new(Shown {
    width: 400.0,
    character_width: 0.6,
    marked: 0.12,
    orders: Point { x: 40.0, y: 230.0 },
    held: None,
});

impl Shown {
    /// Takes what the pointer did: a box of the diagram is dragged, or the chart read.
    fn point(&mut self, event: &PointerEvent) {
        let Point { x, y } = event.position;
        let inside = Point {
            x: x - self.orders.x,
            y: y - self.orders.y,
        };
        match event.action {
            PointerAction::Pressed
                if (0.0..70.0).contains(&inside.x) && (0.0..40.0).contains(&inside.y) =>
            {
                self.held = Some(inside);
            }
            PointerAction::Released => self.held = None,
            PointerAction::Moved => match self.held {
                Some(held) => {
                    self.orders = Point {
                        x: x - held.x,
                        y: y - held.y,
                    };
                }
                None if y < 200.0 => {
                    self.marked = ((x - 20.0) / (self.width - 40.0)).clamp(0.0, 1.0);
                }
                None => {}
            },
            _ => {}
        }
    }
}

/// A chart as wide as the canvas with a dashed line at its middle, and two boxes as wide as
/// their names joined by a curve.
fn drawing(shown: &Shown) -> Canvas {
    let &Shown {
        width,
        character_width,
        marked,
        orders,
        ..
    } = shown;
    const FONT_SIZE: f32 = 13.0;
    let right = width - 20.0;
    let at = |x, y| Point { x, y };
    let stroke = |color, width, dashed| Stroke {
        color: Color::Theme(color),
        width,
        dashed,
    };
    let text = |x, y, content: &str, monospace: bool| {
        Command::Text(Text {
            at: at(x, y),
            content: content.into(),
            align: TextAlign::Middle,
            size: Some(FONT_SIZE),
            color: Color::Theme(ThemeColor::Text),
            bold: !monospace,
            monospace,
        })
    };
    let wave = |x: f32| {
        at(
            20.0 + x / 100.0 * (right - 20.0),
            110.0 - 60.0 * (x / 8.0).sin(),
        )
    };
    let points: Vec<Point> = (0..=100u8).map(|x| wave(x.into())).collect();
    let mut area = vec![PathStep::MoveTo(at(20.0, 110.0))];
    area.extend(points.iter().copied().map(PathStep::LineTo));
    area.extend([PathStep::LineTo(at(right, 110.0)), PathStep::Close]);
    let mut commands = vec![
        text(width / 2.0, 24.0, "A chart", false),
        Command::Path(Path {
            steps: area,
            fill: Some(Color::Rgba(0x3a8f_d040)),
            stroke: None,
        }),
        Command::Line(Line {
            points: vec![at(20.0, 110.0), at(right, 110.0)],
            stroke: stroke(ThemeColor::Muted, 1.0, true),
        }),
        Command::Line(Line {
            points,
            stroke: stroke(ThemeColor::Accent, 2.0, false),
        }),
        Command::Circle(Circle {
            center: wave(marked * 100.0),
            radius: 5.0,
            fill: Some(Color::Theme(ThemeColor::Surface)),
            stroke: Some(stroke(ThemeColor::Error, 2.0, false)),
        }),
        Command::Path(Path {
            steps: vec![
                PathStep::MoveTo(at(orders.x + 50.0, orders.y + 20.0)),
                PathStep::CubicTo(CubicCurve {
                    first_control: at(220.0, 250.0),
                    second_control: at(220.0, 310.0),
                    to: at(300.0, 310.0),
                }),
            ],
            fill: None,
            stroke: Some(stroke(ThemeColor::Muted, 1.5, false)),
        }),
    ];
    for (x, y, name) in [(orders.x, orders.y, "orders"), (300.0, 290.0, "customers")] {
        let width = name.len() as f32 * FONT_SIZE * character_width + 24.0;
        commands.push(Command::Rectangle(Rectangle {
            origin: at(x, y),
            width,
            height: 40.0,
            radius: 6.0,
            fill: Some(Color::Theme(ThemeColor::Surface)),
            stroke: Some(stroke(ThemeColor::Border, 1.0, false)),
        }));
        commands.push(text(x + width / 2.0, y + 20.0, name, true));
    }
    Canvas {
        width: None,
        height: None,
        commands,
        pointer: true,
        navigable: true,
    }
}

/// What a tab shows of the table of squares: the multiples of `step` (the filter of the
/// first column), in the order asked for.
struct Squares {
    step: u64,
    sort: Option<TableSort>,
    version: u64,
}

impl Squares {
    fn row_count(&self) -> u64 {
        (SQUARES_ROWS - 1) / self.step + 1
    }

    fn table(&self) -> Table {
        let column = |title: &str, width| TableColumn {
            title: title.into(),
            width,
        };
        Table {
            columns: vec![column("n", Some(80)), column("n squared", None)],
            row_count: self.row_count(),
            header: true,
            version: self.version,
            sortable: true,
            sorted_by: self.sort,
            filterable: true,
        }
    }

    /// The cells of a row. Both columns grow with n, so either sorts the same way.
    fn row(&self, at: u64) -> Vec<String> {
        let descending = self.sort.is_some_and(|sort| sort.descending);
        let place = if descending {
            self.row_count() - 1 - at
        } else {
            at
        };
        let n = place * self.step;
        vec![n.to_string(), (n * n).to_string()]
    }
}

/// The name typed so far.
static TYPED: Mutex<String> = Mutex::new(String::new());

// Node ids of an editor: every open card has the same four.
const CARD: NodeId = 1;
const SIGN: NodeId = 2;
const SIGNED: NodeId = 3;
const OPEN: NodeId = 4;

/// The open greeting cards, each with how many times it was signed.
static CARDS: Mutex<Vec<(InstanceId, u32)>> = Mutex::new(Vec::new());

/// The cards open in tabs of their own, oldest first.
static TABS: Mutex<Vec<InstanceId>> = Mutex::new(Vec::new());

/// The open cards that were given their text: its version and how long it is.
static TEXTS: Mutex<Vec<(InstanceId, u64, u32)>> = Mutex::new(Vec::new());

/// The last project the IDE asked the tests of.
static PROJECT: Mutex<String> = Mutex::new(String::new());

/// The process that writes when it is interrupted, while it was not.
static WRITER: Mutex<Option<ProcessId>> = Mutex::new(None);

/// What the processes started so far have printed, both outputs together.
static PRINTED: Mutex<Vec<(ProcessId, Vec<u8>)>> = Mutex::new(Vec::new());

/// Starts a program found in `PATH`, with nothing else set.
fn spawn(program: &str, args: &[&str]) -> Result<ProcessId, String> {
    process::spawn(&options(program, args))
}

fn options(program: &str, args: &[&str]) -> SpawnOptions {
    SpawnOptions {
        program: program.into(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        cwd: None,
        env: Vec::new(),
    }
}

fn leaf(id: NodeId, kind: NodeKind) -> Node {
    Node {
        id,
        kind,
        children: Vec::new(),
    }
}

/// Looks for what a plugin without capabilities must not have.
fn probe_sandbox() -> Result<(), String> {
    if let Some((name, _)) = std::env::vars().next() {
        return Err(format!("sees the environment variable {name}"));
    }
    if std::env::args().next().is_some() {
        return Err("sees program arguments".into());
    }
    for folder in ["/", "."] {
        if std::fs::read_dir(folder).is_ok() {
            return Err(format!("can list the folder {folder}"));
        }
    }
    if std::net::TcpStream::connect("127.0.0.1:80").is_ok() {
        return Err("can open a network connection".into());
    }
    // No editor is open under this number: there is no file to reach through it.
    if editor::read_file(u64::MAX).is_ok() || editor::write_file(u64::MAX, b"x").is_ok() {
        return Err("reaches a file through an editor that is not open".into());
    }
    Ok(())
}

/// The count on the badges of the views.
static BADGE: Mutex<u32> = Mutex::new(0);

/// The profiles being recorded, each with the folder of its files.
static PROFILES: Mutex<Vec<(ProfileId, String)>> = Mutex::new(Vec::new());

/// Says a profile written as profilers often do, a line for each stack: `main;deal 42`. A name
/// may have the line it is at after a colon; `#` starts a comment.
fn say_profile(profile: ProfileId, stacks: &str) -> Result<(), String> {
    for line in stacks.lines().filter(|line| !line.starts_with('#')) {
        let (stack, weight) = line.rsplit_once(' ').ok_or("a line without a weight")?;
        let frames = stack.split(';').map(|name| {
            let (name, line) = name.split_once(':').unwrap_or((name, ""));
            Frame {
                name: name.into(),
                module: Some("cards".into()),
                file: Some("/cards/deck.card".into()),
                line: line.parse().ok(),
            }
        });
        let frames: Vec<_> = frames.collect();
        let first = profiling::add_frames(profile, &frames)?;
        let sample = Sample {
            stack: (first..).take(frames.len()).collect(),
            weight: weight.parse().map_err(|_| "a weight that is no number")?,
        };
        profiling::add_samples(profile, &[sample])?;
    }
    Ok(())
}

struct Hello;

impl Plugin for Hello {
    fn activate() {
        guest::log(LogLevel::Info, "hello plugin activated");
        // Only with the default that a test gives it.
        if let Some(SettingValue::Text(it)) = guest::get_setting("greeting", None)
            && it == "SHOUT"
        {
            let _ = guest::set_setting("loud", &SettingValue::Boolean(true));
        }
    }

    // The commands of its language server: each answers with one of the things the IDE
    // can do next, made of what it was given.
    fn run_server_command(
        server: String,
        root: String,
        command: String,
        arguments: String,
    ) -> Result<CommandOutcome, String> {
        match command.as_str() {
            "cards.run" => Ok(CommandOutcome::RunTests(vec![server, root, arguments])),
            "cards.debug" => Ok(CommandOutcome::DebugTest(arguments)),
            "cards.start" => Ok(CommandOutcome::Run(arguments)),
            "cards.debug-start" => Ok(CommandOutcome::Debug(arguments)),
            "cards.uses" => Ok(CommandOutcome::ShowLocations(Locations {
                title: "uses".into(),
                places: arguments,
            })),
            "cards.nothing" => Ok(CommandOutcome::Done),
            _ => Err(format!("{server} has no command {command}")),
        }
    }

    fn run_command(id: String) -> Result<(), String> {
        match id.as_str() {
            "say-hello" => {
                guest::show_message(MessageLevel::Info, "Hello from a plugin");
                Ok(())
            }
            // Not in the manifest: what the IDE answers to settings it does not take.
            "refused-settings" => {
                let tries = [
                    ("cards-ls", "/elsewhere", "{}"),
                    ("nobody", "/cards", "{}"),
                    ("plain-ls", "/cards", "{}"),
                    ("cards-ls", "/cards", "[1]"),
                    ("cards-ls", "/cards", "{"),
                ];
                for (server, root, settings) in tries {
                    let refused = language_servers::set_settings(server, root, settings);
                    guest::show_message(MessageLevel::Info, &format!("{refused:?}"));
                }
                Ok(())
            }
            // Not in the manifest: it is woken after a second, and not for the one it takes back.
            "nap" => {
                let refused = guest::wake_after(0);
                guest::show_message(MessageLevel::Info, &format!("{refused:?}"));
                let taken_back = guest::wake_after(1)?;
                guest::wake_after(1)?;
                guest::cancel_wake(taken_back);
                Ok(())
            }
            // Not in the manifest: the second is loud from now on, and the others are refused.
            "shout" => {
                let text = |it: &str| SettingValue::Text(it.into());
                for (key, value) in [
                    ("other", text("x")),
                    ("loud", SettingValue::Boolean(true)),
                    ("loud", text("very")),
                    ("greeting", text(&"x".repeat(64 * 1024 + 1))),
                    ("greeting", text("One")),
                    ("greeting", text("Two")),
                ] {
                    let set = guest::set_setting(key, &value);
                    guest::show_message(MessageLevel::Info, &format!("{key}: {set:?}"));
                }
                Ok(())
            }
            // Not in the manifest: a card is drawn in every deck it ever looked after, closed
            // or not, and in one it was never given.
            "draw-a-card" => {
                let open: Vec<_> = DECKS.lock().unwrap().iter().map(|(id, _)| *id).collect();
                let closed = CLOSED_DECKS.lock().unwrap().clone();
                for repository in open.into_iter().chain(closed).chain([999]) {
                    report_changes(repository, 1);
                }
                Ok(())
            }
            // The folder of a deck, on the machine that it is on.
            "open-deck" | "open-deck-here" => {
                let decks = DECKS.lock().unwrap();
                let (_, root) = decks.last().ok_or("There is no deck")?;
                let window = match id.as_str() {
                    "open-deck" => FolderWindow::New,
                    _ => FolderWindow::This,
                };
                guest::open_folder(root, Some(root), window)
            }
            // Not in the manifest: the IDE does not take a folder that is nowhere, nor a root
            // it did not ask about.
            "refused-folders" => {
                for (folder, root) in [("cards", None), ("/cards", Some("/elsewhere"))] {
                    let refused = guest::open_folder(folder, root, FolderWindow::New);
                    guest::show_message(MessageLevel::Info, &format!("{refused:?}"));
                }
                Ok(())
            }
            // Not in the manifest: nothing outside the folder of a deck is thrown away.
            "refused-bin" => {
                let deck = DECKS.lock().unwrap().last().map(|(id, _)| *id);
                for (repository, path) in [(deck.unwrap_or(0), "../cards"), (999, "cards")] {
                    let has_bin = scm::has_bin(repository);
                    let refused = scm::move_to_bin(repository, &[path.to_owned()]);
                    guest::show_message(MessageLevel::Info, &format!("{has_bin} {refused:?}"));
                }
                Ok(())
            }
            // A card of a deck of many, or several of a hand: the answer comes to
            // handle_question_answered.
            "ask-card" | "ask-cards" => {
                let several = id == "ask-cards";
                let suits = [("hearts", "red"), ("spades", "black")];
                let cards = (1..=if several { 2 } else { 2500 }).flat_map(|number| {
                    suits.map(|(suit, color)| questions::Choice {
                        id: format!("{suit}-{number}"),
                        label: format!("{number} of {suit}"),
                        note: Some(color.into()),
                        detail: several.then(|| format!("Worth {number}")),
                        icon: several.then(|| "play".into()),
                        chosen: number == 2,
                    })
                });
                questions::ask_choice(&questions::ChoiceQuestion {
                    title: "Which card".into(),
                    choices: cards.collect(),
                    several,
                });
                Ok(())
            }
            // Not in the manifest: the folders of the window, and another that the user chooses.
            "ask-folder" => {
                let open = guest::open_folders();
                guest::show_message(MessageLevel::Info, &format!("{open:?}"));
                questions::ask_folder("Deal Here");
                Ok(())
            }
            // The name of a deck, which may not have a space.
            "ask-name" => {
                questions::ask_text(&questions::TextQuestion {
                    title: "The name of the deck".into(),
                    value: "red".into(),
                    placeholder: Some("Without spaces".into()),
                });
                Ok(())
            }
            // One that is taken away at once, and what is said of one that is over.
            "ask-and-close" => {
                let question = questions::ask_choice(&questions::ChoiceQuestion {
                    title: "Never seen".into(),
                    choices: Vec::new(),
                    several: false,
                });
                questions::set_text_message(question, None);
                questions::close_question(question);
                questions::close_question(question);
                Ok(())
            }
            // A question: the answer comes to handle_notification_closed.
            "ask" => {
                let actions = ASK_ACTIONS.map(String::from).to_vec();
                guest::show_notification(MessageLevel::Info, "Do you like cards?", &actions);
                Ok(())
            }
            // A badge on each of the three views, and on one that is not in the manifest.
            "count-badges" => {
                let mut badge = BADGE.lock().unwrap();
                *badge += 1;
                for view in ["greeter", "companion", "footnote", "nowhere"] {
                    guest::set_view_badge(view, *badge);
                }
                Ok(())
            }
            "clear-badges" => {
                *BADGE.lock().unwrap() = 0;
                for view in ["greeter", "companion", "footnote"] {
                    guest::set_view_badge(view, 0);
                }
                Ok(())
            }
            // Work in four steps, shown as progress; how long it takes is not known at first.
            "start-work" => {
                let id = guest::show_progress("Counting cards", None, None, true);
                *WORK.lock().unwrap() = Some((id, 0));
                Ok(())
            }
            "step-work" => {
                let mut work = WORK.lock().unwrap();
                let Some((id, done)) = work.as_mut() else {
                    return Err("no work in progress".into());
                };
                *done += 1;
                if *done == WORK_STEPS {
                    guest::close_progress(*id);
                    guest::show_message(MessageLevel::Info, "Counted the cards");
                    *work = None;
                } else {
                    let message = format!("{done} of {WORK_STEPS}");
                    // In u16: three steps of 100 do not fit in a u8.
                    let percentage = u16::from(*done) * 100 / u16::from(WORK_STEPS);
                    let percentage = u8::try_from(percentage).ok();
                    guest::update_progress(*id, Some(&message), percentage);
                }
                Ok(())
            }
            // The files of the last project its tests were asked of, and what is in one.
            "read-cards" => {
                let root = PROJECT.lock().unwrap().clone();
                let names = files::list_files(&root, &["*.toml".into()])?;
                let names: Vec<_> = names.into_iter().map(|file| file.path).collect();
                let text = files::read_file(&root, "cards.toml")?;
                let text = String::from_utf8_lossy(&text);
                let message = format!("{}: {text}", names.join(", "));
                guest::show_message(MessageLevel::Info, &message);
                files::read_file(&root, "../secret").map(|_| ())
            }
            // For the host's tests: lists them again and again, for half a second.
            "read-for-long" => {
                let root = PROJECT.lock().unwrap().clone();
                let start = std::time::Instant::now();
                while start.elapsed().as_millis() < 500 {
                    files::list_files(&root, &["*.toml".into()])?;
                }
                Ok(())
            }
            "write-output" => {
                guest::write_output("The deck has ");
                guest::write_output("52 cards\n");
                Ok(())
            }
            // A process that prints and ends by itself.
            "run-echo" => spawn("echo", &["hello from a sidecar"]).map(|_| ()),
            "run-background-echo" => {
                let options = options("echo", &["hello from the background"]);
                process::spawn_background(&options).map(|_| ())
            }
            // It asks for a name and a password, and says no more of them than how long they
            // are.
            "ask-password" => {
                let script = r#"name=$("$CARDS_ASKPASS" "Username for 'the deck': ") || exit 3
word=$("$CARDS_ASKPASS" "Password for '$name': ") || exit 4
echo "${#name} and ${#word}""#;
                let options = options("sh", &["-c", script]);
                process::spawn_asking(&options, &["CARDS_ASKPASS".into()]).map(|_| ())
            }
            // A process in the folder of the window, or of the last project its tests were asked
            // of.
            "run-in-project" => {
                let mut options = options("echo", &["hello from the project"]);
                let open = guest::open_folders().into_iter().next();
                options.cwd = open.or_else(|| Some(PROJECT.lock().unwrap().clone()));
                process::spawn_background(&options).map(|_| ())
            }
            // A program that is in that folder, by its path, run in it.
            "run-tool-of-project" => {
                let project = PROJECT.lock().unwrap().clone();
                let mut options = options(&format!("{project}/tool"), &[]);
                options.cwd = Some(project);
                process::spawn_background(&options).map(|_| ())
            }
            // A process that is given input, and ends when the input does.
            "run-cat" => {
                let cat = spawn("cat", &[])?;
                process::write_stdin(cat, b"ping\n")?;
                process::close_stdin(cat);
                Ok(())
            }
            // For the host's tests: a process that does not end by itself.
            // It prints its process id first, so a test can see whether it is still there.
            "run-sleep" => spawn("sh", &["-c", "echo $$; exec sleep 600"]).map(|_| ()),
            // A process that writes what it has when it is asked to end; and asking it.
            "run-writer" => {
                let script = "trap 'echo written; exit 0' INT; echo ready; \
                              while kill -0 $PPID; do sleep 0.05; done";
                *WRITER.lock().unwrap() = Some(spawn("sh", &["-c", script])?);
                Ok(())
            }
            "interrupt-writer" => {
                let writer = WRITER.lock().unwrap().take().ok_or("it does not run")?;
                process::interrupt(writer);
                Ok(())
            }
            // For the host's tests: what a plugin that fails looks like from outside.
            "crash" => panic!("the crash command always panics"),
            // For the host's tests: a plugin that never answers.
            "spin" => loop {
                std::hint::spin_loop();
            },
            // For the host's tests: a plugin that takes memory until it is refused.
            "hog-memory" => {
                let mut hoard = Vec::new();
                loop {
                    hoard.push(vec![1u8; 1024 * 1024]);
                }
            }
            // For the host's tests: an error if anything of the machine is visible.
            "probe-sandbox" => probe_sandbox(),
            "open-card" => {
                let mut cards = CARDS.lock().unwrap();
                let tree = card_tree("A card of its own".into(), cards.len() + 1);
                let instance = tab::open("Card", &tree);
                cards.push((instance, 0));
                TABS.lock().unwrap().push(instance);
                Ok(())
            }
            "focus-card" => {
                let tabs = TABS.lock().unwrap();
                let last = tabs.last().ok_or("no card is open in a tab")?;
                tab::focus(*last);
                Ok(())
            }
            // The tab goes, and `close_editor` forgets the card.
            "close-card" => {
                let last = TABS.lock().unwrap().pop();
                tab::close(last.ok_or("no card is open in a tab")?);
                Ok(())
            }
            // A table too long to send whole: its rows are given as the IDE asks for them.
            "open-pictures" => {
                let picture = |data: &[u8], width| {
                    let data = data.to_vec();
                    NodeKind::Image(Image { data, width })
                };
                tab::open(
                    "Pictures",
                    &Tree {
                        root: 1,
                        nodes: vec![
                            Node {
                                id: 1,
                                kind: NodeKind::Column,
                                children: vec![2, 3, 4, 5],
                            },
                            leaf(2, picture(include_bytes!("../picture.png"), None)),
                            leaf(3, picture(include_bytes!("../picture.jpg"), Some(240))),
                            leaf(4, picture(include_bytes!("../picture.svg"), Some(240))),
                            leaf(5, picture(b"not a picture", None)),
                        ],
                    },
                );
                Ok(())
            }
            "open-notes" => {
                let text = NodeKind::Markdown(include_str!("../notes.md").into());
                let tree = Tree {
                    root: 1,
                    nodes: vec![leaf(1, text)],
                };
                tab::open("Notes", &tree);
                Ok(())
            }
            // A long text, to be read as in an editor.
            "open-listing" => {
                let lines = (0..100_000).map(|n| match n % 5 {
                    0 => format!("/// What the function {n} says, which is \"hello\".\n"),
                    1 => format!("fn say_{n}(times: usize) -> String {{\n"),
                    2 => format!("    let text = \"hello {n}\"; // {n} times\n"),
                    3 => "    text.repeat(times)\n".into(),
                    _ => "}\n".into(),
                });
                let code = Code {
                    text: lines.collect(),
                    language: Some("rust".into()),
                };
                let tree = Tree {
                    root: 1,
                    nodes: vec![
                        Node {
                            id: 1,
                            kind: NodeKind::Column,
                            children: vec![2, 3],
                        },
                        leaf(2, NodeKind::Text("A hundred thousand lines".into())),
                        leaf(3, NodeKind::Code(code)),
                    ],
                };
                tab::open("Listing", &tree);
                Ok(())
            }
            "open-drawing" => {
                let tree = Tree {
                    root: 1,
                    nodes: vec![leaf(1, NodeKind::Canvas(drawing(&SHOWN.lock().unwrap())))],
                };
                tab::open("Drawing", &tree);
                Ok(())
            }
            "open-squares" => {
                let shown = Squares {
                    step: 1,
                    sort: None,
                    version: 1,
                };
                let tree = Tree {
                    root: ROOT,
                    nodes: vec![leaf(ROOT, NodeKind::Table(shown.table()))],
                };
                let tab = tab::open("Squares", &tree);
                SQUARES.lock().unwrap().push((tab, shown));
                Ok(())
            }
            _ => Err(format!("unknown command: {id}")),
        }
    }

    fn render_view(_view_id: String) -> Tree {
        let name = TextInput {
            value: TYPED.lock().unwrap().clone(),
            placeholder: Some("Your name".into()),
        };
        Tree {
            root: ROOT,
            nodes: vec![
                Node {
                    id: ROOT,
                    kind: NodeKind::Column,
                    children: vec![NAME, GREET, GREETING],
                },
                leaf(NAME, NodeKind::TextInput(name)),
                leaf(GREET, NodeKind::Button("Greet".into())),
                leaf(GREETING, NodeKind::Text(String::new())),
            ],
        }
    }

    fn handle_event(view_id: String, event: Event) {
        match event {
            Event::InputChanged(change) if change.node == NAME => {
                *TYPED.lock().unwrap() = change.value;
            }
            Event::Click(GREET) => {
                let greeting = format!("Hello, {}", TYPED.lock().unwrap());
                let patch = Patch::SetNode(leaf(GREETING, NodeKind::Text(greeting)));
                // Both views show the same tree; the one that was clicked is answered.
                guest::update_view(&view_id, &[patch]);
            }
            Event::CanvasPointer(event) => {
                let Point { x, y } = event.position;
                guest::log(LogLevel::Info, &format!("{:?} at {x}, {y}", event.action));
            }
            _ => {}
        }
    }

    fn open_editor(editor_id: String, instance: InstanceId, path: String) -> Tree {
        let mut cards = CARDS.lock().unwrap();
        cards.push((instance, 0));
        card_tree(format!("{editor_id}: {path}"), cards.len())
    }

    fn handle_editor_event(instance: InstanceId, event: Event) {
        let mut shown = SHOWN.lock().unwrap();
        let canvas = match &event {
            Event::CanvasResized(size) => {
                (shown.width, shown.character_width) = (size.width, size.character_width);
                Some(size.node)
            }
            Event::CanvasPointer(event) => {
                shown.point(event);
                Some(event.node)
            }
            _ => None,
        };
        if let Some(node) = canvas {
            let canvas = leaf(node, NodeKind::Canvas(drawing(&shown)));
            editor::update(instance, &[Patch::SetNode(canvas)]);
            return;
        }
        drop(shown);
        // A link of the notes that is not for the system: the tab takes its name.
        if let Event::LinkClicked(link) = &event {
            tab::set_title(instance, &link.target);
            return;
        }
        let mut squares = SQUARES.lock().unwrap();
        if let Some((_, shown)) = squares.iter_mut().find(|(open, _)| *open == instance) {
            let node = match &event {
                Event::RowsNeeded(range) => {
                    let last = (range.first + u64::from(range.count)).min(shown.row_count());
                    let page = RowPage {
                        node: range.node,
                        first: range.first,
                        rows: (range.first..last).map(|at| shown.row(at)).collect(),
                    };
                    editor::update(instance, &[Patch::SetRows(page)]);
                    return;
                }
                Event::SortRequested(request) => {
                    shown.sort = request.sort;
                    request.node
                }
                // A number in the filter of the first column leaves its multiples.
                Event::FilterRequested(request) if request.column == 0 => {
                    let step = request.text.trim().parse().ok();
                    shown.step = step.filter(|step| *step > 0).unwrap_or(1);
                    request.node
                }
                _ => return,
            };
            // Other rows, or the same in another order: another version of the data.
            shown.version += 1;
            let table = leaf(node, NodeKind::Table(shown.table()));
            editor::update(instance, &[Patch::SetNode(table)]);
            return;
        }
        drop(squares);
        let texts = TEXTS.lock().unwrap();
        let text = texts.iter().find(|(open, ..)| *open == instance);
        if let (Event::Click(SIGN), Some(&(_, version, end))) = (&event, text) {
            // A card with a text is signed in the text, for the version last seen.
            let signature = TextEdit {
                start: end,
                end,
                text: " -- signed".into(),
            };
            editor::edit_text(instance, version, &[signature]);
            return;
        }
        let mut cards = CARDS.lock().unwrap();
        let card = cards.iter_mut().find(|(open, _)| *open == instance);
        if let (Event::Click(SIGN), Some((_, signatures))) = (event, card) {
            *signatures += 1;
            show_signatures(instance, *signatures);
            // A signature is a change that is not in the file.
            editor::set_modified(instance, true);
            // A card in a tab of its own says so in its title.
            if TABS.lock().unwrap().contains(&instance) {
                tab::set_title(instance, &format!("Card ({signatures})"));
                // Its signatures are what it comes back with after a restart.
                let _ = tab::set_state(instance, Some(&signatures.to_string()));
            }
        }
    }

    fn handle_editor_request(instance: InstanceId, request: Request) -> Result<(), String> {
        let mut cards = CARDS.lock().unwrap();
        let card = cards.iter_mut().find(|(open, _)| *open == instance);
        let (_, signatures) = card.ok_or_else(|| format!("no card {instance} is open"))?;
        match request {
            Request::Save if *signatures > 2 => {
                return Err("a card takes two signatures at most".into());
            }
            // The card's file is its signatures.
            Request::Save => {
                let saved = format!("Signed {signatures} times\n");
                return editor::write_file(instance, saved.as_bytes());
            }
            Request::Undo if *signatures == 0 => return Ok(()),
            Request::Undo => *signatures -= 1,
            Request::Redo => *signatures += 1,
            Request::Reload => {
                let saved = String::from_utf8_lossy(&editor::read_file(instance)?).into_owned();
                let count = saved.trim().strip_prefix("Signed ");
                let count = count.and_then(|rest| rest.strip_suffix(" times"));
                *signatures = count.and_then(|count| count.parse().ok()).unwrap_or(0);
            }
        }
        show_signatures(instance, *signatures);
        if request != Request::Reload {
            editor::set_modified(instance, *signatures > 0);
        }
        Ok(())
    }

    fn handle_editor_text(instance: InstanceId, version: u64, text: String) {
        let mut texts = TEXTS.lock().unwrap();
        texts.retain(|(open, ..)| *open != instance);
        texts.push((instance, version, text.len() as u32));
        let shown = format!("v{version}: {text}");
        editor::update(
            instance,
            &[Patch::SetNode(leaf(SIGNED, NodeKind::Text(shown)))],
        );
    }

    fn handle_editor_moved(instance: InstanceId, path: String) {
        guest::log(LogLevel::Debug, &format!("card {instance} moved to {path}"));
    }

    /// A card in a tab of its own comes back with the signatures it had.
    fn restore_tab(instance: InstanceId, state: String) -> Result<Tree, String> {
        let signatures: u32 = state
            .parse()
            .map_err(|_| format!("{state:?} is not the state of a card"))?;
        let mut cards = CARDS.lock().unwrap();
        cards.push((instance, signatures));
        TABS.lock().unwrap().push(instance);
        Ok(card_tree(format!("Signed {signatures} times"), cards.len()))
    }

    fn close_editor(instance: InstanceId) {
        TEXTS.lock().unwrap().retain(|(open, ..)| *open != instance);
        CARDS.lock().unwrap().retain(|(open, _)| *open != instance);
        TABS.lock().unwrap().retain(|open| *open != instance);
        SQUARES
            .lock()
            .unwrap()
            .retain(|(open, _)| *open != instance);
        guest::log(LogLevel::Debug, &format!("card {instance} closed"));
    }

    fn handle_process_output(process: ProcessId, output: OutputStream, bytes: Vec<u8>) {
        let text = String::from_utf8_lossy(&bytes);
        let line = format!("process {process} printed {:?} on {output:?}", text.trim());
        guest::log(LogLevel::Debug, &line);
        let mut printed = PRINTED.lock().unwrap();
        match printed.iter_mut().find(|(id, _)| *id == process) {
            Some((_, so_far)) => so_far.extend(bytes),
            None => printed.push((process, bytes)),
        }
    }

    fn handle_process_exit(process: ProcessId, exit_code: Option<i32>) {
        let mut printed = PRINTED.lock().unwrap();
        let index = printed.iter().position(|(id, _)| *id == process);
        let bytes = index
            .map(|index| printed.remove(index).1)
            .unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        let message = format!(
            "The process printed {:?} and ended with {exit_code:?}",
            text.trim()
        );
        guest::show_message(MessageLevel::Info, &message);
    }

    fn handle_document_opened(document: DocumentId, path: String, language: Option<String>) {
        let language = language.unwrap_or_else(|| "no language".into());
        let message = format!("document {document} opened: {path} ({language})");
        guest::log(LogLevel::Debug, &message);
    }

    /// Decorates a greeting card: its first word, how long it is after its first line, who wrote
    /// each and a marker by the first. An empty card has nothing to decorate.
    fn handle_document_text(document: DocumentId, version: u64, text: String) {
        if text.is_empty() {
            decorations::clear(document, "card");
            decorations::clear(document, "authors");
            return;
        }
        let word = text.find(char::is_whitespace).unwrap_or(text.len());
        let accent = Some(Color::Theme(ThemeColor::Accent));
        let set = DecorationSet {
            ranges: vec![RangeDecoration {
                start: 0,
                end: word as u32,
                style: RangeStyle {
                    foreground: None,
                    background: None,
                    underline: accent,
                },
                hover: Some("The greeting".into()),
            }],
            line_texts: vec![LineText {
                line: 0,
                text: format!("{} bytes", text.len()),
                color: None,
                hover: None,
                action: Some("count".into()),
                only_at_cursor: false,
            }],
            inline_texts: Vec::new(),
            gutter_markers: vec![GutterMarker {
                line: 0,
                icon: MarkerIcon::Glyph("✉".into()),
                color: Color::Rgba(0x3399_ffff),
                hover: Some("A card".into()),
                action: None,
            }],
        };
        decorations::set(document, version, "card", &set);

        // Who wrote each line is said where the cursor is.
        let authors = (0..text.lines().count()).map(|line| LineText {
            line: line as u32,
            text: if line % 2 == 0 { "Alice" } else { "Bob" }.into(),
            color: None,
            hover: Some("Wrote this line".into()),
            action: None,
            only_at_cursor: true,
        });
        let set = DecorationSet {
            ranges: Vec::new(),
            line_texts: authors.collect(),
            inline_texts: Vec::new(),
            gutter_markers: Vec::new(),
        };
        decorations::set(document, version, "authors", &set);
    }

    fn handle_document_visible(document: DocumentId, first: u32, last: u32) {
        let message = format!("document {document} shows lines {first} to {last}");
        guest::log(LogLevel::Debug, &message);
    }

    fn handle_document_action(document: DocumentId, action: String) {
        let message = format!("Clicked {action} in document {document}");
        guest::show_message(MessageLevel::Info, &message);
    }

    /// Too late to decorate it: the IDE drops this.
    fn handle_document_closed(document: DocumentId) {
        decorations::clear(document, "card");
        guest::log(LogLevel::Debug, &format!("document {document} closed"));
    }

    /// Suggests the end of the line for one that begins as "Dear", with the line in place of
    /// what it has, as many sources do; nothing for any other. For "Later" it does not answer. The
    /// manifest of most tests does not contribute this.
    fn suggest(request: SuggestionRequest) {
        let SuggestionRequest { id, file, version, language, .. } = &request;
        let cursor = request.cursor as usize;
        let start = request.text[..cursor].rfind('\n').map_or(0, |at| at + 1);
        let line = &request.text[start..cursor];
        let message = format!("suggest {id} in {file} v{version} ({language:?}) after {line:?}");
        guest::log(LogLevel::Debug, &message);
        let text = match line {
            _ if line.starts_with("Later") => return,
            _ if line.len() < 2 => None,
            _ => ["Dear friend,\nhow are you?"].iter().find(|it| it.starts_with(line)),
        };
        let suggestion = text.map(|text| Suggestion {
            start: start as u32,
            end: request.cursor,
            text: text.to_string(),
        });
        suggestions::give(request.id, suggestion.as_ref());
        // Said already: this one is dropped.
        suggestions::give(request.id, None);
    }

    fn cancel_suggestion(request: suggestions::RequestId) {
        guest::log(LogLevel::Debug, &format!("suggestion {request} is not wanted"));
        suggestions::give(request, None);
    }

    fn handle_suggestion_outcome(request: suggestions::RequestId, outcome: SuggestionOutcome) {
        guest::log(LogLevel::Debug, &format!("suggestion {request}: {outcome:?}"));
    }

    fn handle_suggestion_file_closed(file: FileId) {
        guest::log(LogLevel::Debug, &format!("no more suggestions in {file}"));
    }

    /// A project of cards has a deck with two tests, written in its `cards.toml`.
    fn discover_tests(root: String, project: String) {
        PROJECT.lock().unwrap().clone_from(&root);
        guest::log(LogLevel::Debug, &format!("tests of {project} in {root}"));
        let item = |id: &str, parent: Option<&str>, label: &str, line| TestItem {
            id: id.into(),
            parent: parent.map(Into::into),
            label: label.into(),
            file: Some(format!("{root}/cards.toml")),
            line,
        };
        let items = [
            item("deck", None, "Deck", None),
            item("deck::ace", Some("deck"), "Ace", Some(1)),
            item("deck::king", Some("deck"), "King", Some(2)),
        ];
        // What is said of a root nobody asked about is dropped.
        tests::set_items("/elsewhere", &items);
        tests::set_items(&root, &items);
    }

    /// The ace passes and the king fails. A run of `deck::slow` does not end until it is
    /// cancelled.
    fn run_tests(run: tests::RunId, root: String, ids: Vec<String>) {
        // A run with coverage: the first line of the deck was run twice and its third
        // never, said in two goes of which the last counts; a file outside the project is
        // not taken.
        if tests::with_coverage(run) {
            let lines = |all: &[(u32, u64)]| {
                let line = |&(line, hits)| tests::LineCoverage { line, hits };
                all.iter().map(line).collect::<Vec<_>>()
            };
            let file = |file: String, all: &[(u32, u64)]| tests::FileCoverage {
                file,
                lines: lines(all),
            };
            tests::coverage(run, &[file(format!("{root}/deck.card"), &[(0, 9)])]);
            tests::coverage(
                run,
                &[
                    file(format!("{root}/deck.card"), &[(0, 2), (2, 0)]),
                    file("/elsewhere/other.card".into(), &[(0, 1)]),
                ],
            );
        }
        if ids.iter().any(|id| id == "deck::slow") {
            tests::output(run, "shuffling\n");
            return;
        }
        tests::output(run, "dealing\n");
        let result = |state, message: Option<&str>, duration_ms| TestResult {
            state,
            message: message.map(Into::into),
            file: None,
            line: None,
            duration_ms,
        };
        let outcomes = [
            ("deck::ace", result(TestState::Passed, None, Some(3))),
            (
                "deck::king",
                result(TestState::Failed, Some("The king is missing"), None),
            ),
        ];
        let asked = |id: &str| ids.is_empty() || ids.iter().any(|it| it == id || it == "deck");
        for (id, _) in outcomes.iter().filter(|(id, _)| asked(id)) {
            tests::report(run, id, &result(TestState::Running, None, None));
        }
        for (id, outcome) in outcomes.iter().filter(|(id, _)| asked(id)) {
            tests::report(run, id, outcome);
        }
        tests::finish(run);
        // What is said of a run after its end is dropped.
        tests::output(run, "late\n");
    }

    /// A card is debugged once it is printed: said twice, and only the first counts. The
    /// king cannot be debugged.
    fn debug_test(run: tests::RunId, root: String, test: String) {
        tests::output(run, &format!("printing {test}\n"));
        if test != "deck::king" {
            let how = |arguments: String| RunDebug {
                debugger: "cards-debug".into(),
                request: DebugRequest::Launch,
                arguments,
                build: None,
            };
            tests::debug(run, &how(format!(r#"{{"card": "{root}/{test}"}}"#)));
            tests::debug(run, &how("{}".into()));
        }
        tests::finish(run);
    }

    fn cancel_test_run(run: tests::RunId) {
        tests::output(run, "cancelled\n");
        tests::finish(run);
    }

    /// Says which settings changed and what they are now: the user's, and in the project in
    /// /work/a. Another plugin's cannot be read.
    fn handle_settings_changed(keys: Vec<String>) {
        ROOTS
            .lock()
            .unwrap()
            .iter()
            .for_each(|root| tell_server(root));
        let text = |value: Option<SettingValue>| match value {
            Some(SettingValue::Text(it)) => it,
            Some(SettingValue::Boolean(it)) => it.to_string(),
            Some(_) => "something else".into(),
            None => "none".into(),
        };
        let values = keys.iter().map(|key| {
            let user = text(guest::get_setting(key, None));
            let project = text(guest::get_setting(key, Some("/work/a/b.txt")));
            format!("{key} = {user} / {project}")
        });
        let values: Vec<_> = values.collect();
        let other = text(guest::get_setting("xmide.other.greeting", None));
        let text = format!(
            "Settings changed: {}; another's: {other}",
            values.join(", ")
        );
        guest::show_message(MessageLevel::Info, &text);
    }

    /// Says which project is closed, and whether its files can still be listed.
    fn handle_project_closed(root: String, project: String) {
        ROOTS.lock().unwrap().retain(|it| *it != root);
        let files = match files::list_files(&root, &[]) {
            Ok(_) => "still there",
            Err(_) => "out of reach",
        };
        let text = format!("Closed the {project} in {root}: its files are {files}");
        guest::show_message(MessageLevel::Info, &text);
    }

    /// A deck is looked after: what it is and what changed in it are said at once.
    fn open_repository(repository: RepositoryId, root: String, marker: String) {
        report_deck(repository, &root, &marker);
        report_changes(repository, 0);
        scm::set_ignored(repository, &["discards".into(), "rules.toml".into()]);
        let pile = scm::ListItem {
            id: "pile-1".into(),
            title: "The first pile".into(),
            note: Some("7 cards".into()),
            icon: Some("archive".into()),
        };
        let piles = scm::ItemList {
            id: "piles".into(),
            label: "Piles".into(),
            items: vec![pile],
        };
        scm::set_lists(repository, &[piles]);
        DECKS.lock().unwrap().push((repository, root));
    }

    /// Another card is drawn for each part of it that changed.
    fn repository_changed(repository: RepositoryId, changes: RepositoryChanges) {
        let drawn = u32::from(changes.files) + 2 * u32::from(changes.state);
        report_changes(repository, drawn);
    }

    /// A card that is played is gone from the hand, at once. To shuffle goes on until it is
    /// stopped, no card can be torn up, and what is over is over.
    fn run_repository_action(
        run: ActionRun,
        repository: RepositoryId,
        action: String,
        targets: Vec<ActionTarget>,
        message: Option<String>,
    ) {
        // A bid that is made leaves the box empty, but for what was written since.
        if let Some(message) = message {
            guest::log(
                LogLevel::Debug,
                &format!("{action} in {repository}: {message:?}"),
            );
            scm::set_message(repository, "", Some(&message));
            return scm::finish_action(run, None);
        }
        let chosen = targets.iter().map(|it| {
            let lines = it.lines.as_ref().map(chosen_lines).unwrap_or_default();
            let items = it.items.iter().map(|it| format!(" and {it}"));
            let items: String = items.collect();
            format!("{} {:?}{lines}{items}", it.group, it.files)
        });
        let chosen: Vec<_> = chosen.collect();
        guest::log(
            LogLevel::Debug,
            &format!("{action} in {repository}: {chosen:?}"),
        );
        match action.as_str() {
            "play" | "turn" => scm::finish_action(run, None),
            "compare" => {
                scm::show_changes(repository, &hands(false));
                scm::finish_action(run, None);
            }
            "shuffle" => SHUFFLED.lock().unwrap().push(run),
            "stop-shuffling" => {
                for shuffled in SHUFFLED.lock().unwrap().drain(..) {
                    scm::finish_action(shuffled, Some("it was stopped"));
                }
                scm::finish_action(run, None);
                scm::finish_action(run, Some("said twice"));
            }
            _ => scm::finish_action(run, Some("the cards are too thick")),
        }
    }

    /// Every card is known as it was dealt, but the joker is in no version, and nobody
    /// remembers how they were printed: that is answered when the next is asked for.
    fn read_file_version(
        request: VersionRequest,
        repository: RepositoryId,
        version: String,
        path: String,
    ) {
        if path == "crash" {
            panic!("the card is on fire");
        }
        if version == "printed" {
            return FORGOTTEN.lock().unwrap().push(request);
        }
        for printed in FORGOTTEN.lock().unwrap().drain(..) {
            scm::give_file_version(printed, Err("nobody remembers"));
        }
        let card = format!("{path} of {repository}, {version}\n");
        let is_there = path != "joker.greeting";
        scm::give_file_version(request, Ok(is_there.then_some(card.as_bytes())));
        scm::give_file_version(request, Ok(Some(b"said twice")));
    }
    fn run_history_action(
        run: ActionRun,
        repository: RepositoryId,
        action: String,
        target: HistoryTarget,
        file: Option<String>,
    ) {
        let of = file.map_or_else(String::new, |it| format!(" for {it}"));
        guest::log(
            LogLevel::Debug,
            &format!("{action} in {repository}: {target:?}{of}"),
        );
        match (action.as_str(), target) {
            ("show" | "compare", HistoryTarget::Commits(games)) => {
                scm::show_changes(repository, &changes_of(&games));
                scm::finish_action(run, None);
            }
            ("crash", _) => panic!("the game fell off the table"),
            _ => scm::finish_action(run, Some("the cards are too thick")),
        }
    }

    /// A page is said to go on from its last game.
    fn read_history(
        request: HistoryRequest,
        _repository: RepositoryId,
        query: HistoryQuery,
        after: Option<String>,
        count: u32,
    ) {
        if query.text.as_deref() == Some("crash") {
            panic!("the book of games is on fire");
        }
        let games = games(&query);
        let start = match &after {
            Some(last) => games.iter().position(|it| it.id == *last).map(|at| at + 1),
            None => Some(0),
        };
        let Some(start) = start else {
            return scm::give_history(request, Err("no such game"));
        };
        let end = games.len().min(start + count as usize);
        let commits = games[start..end].to_vec();
        let last = commits.last().filter(|_| end < games.len());
        let next = last.map(|it| it.id.clone());
        let page = HistoryPage { commits, next };
        scm::give_history(request, Ok(&page));
        scm::give_history(request, Err("said twice"));
    }

    fn read_names(request: NamesRequest, _repository: RepositoryId) {
        let games = GAMES.iter().map(game);
        let names: Vec<CommitName> = games.flat_map(|it| it.names).collect();
        scm::give_names(request, Ok(&names));
        scm::give_names(request, Err("said twice"));
    }

    fn handle_change_set(repository: RepositoryId, set: String, event: SetEvent) {
        match event {
            SetEvent::Closed => {
                let line = format!("{set} of {repository} was closed");
                guest::log(LogLevel::Debug, &line);
            }
            SetEvent::Switched(it) => scm::update_changes(repository, &hands(it.is_on)),
        }
    }

    fn close_repository(repository: RepositoryId) {
        let mut decks = DECKS.lock().unwrap();
        let root = decks.iter().find(|(id, _)| *id == repository);
        let root = root.map(|(_, root)| root.clone()).unwrap_or_default();
        decks.retain(|(id, _)| *id != repository);
        CLOSED_DECKS.lock().unwrap().push(repository);
        // Said too late: the IDE has closed it already.
        report_deck(repository, &root, ".deck");
        guest::show_message(MessageLevel::Info, &format!("Closed the deck in {root}"));
    }

    /// The first configuration is recorded at once. The second goes on until it is stopped, and
    /// what was recorded is then in its folder. Others fail, one of them badly.
    fn start_profile(profile: ProfileId, request: ProfileRequest) {
        let (what, folder) = (&request.configuration, request.folder);
        let line = format!(
            "records {} with {} into {folder}",
            what.id, request.profiler
        );
        guest::log(LogLevel::Debug, &line);
        match what.id.as_str() {
            "deal" => {
                // A frame that was not added is refused, and what came before it counts.
                let wrong = Sample {
                    stack: vec![7],
                    weight: 1,
                };
                let said = say_profile(profile, "main;deal:7 3\nmain;deal:4;shuffle 5");
                let refused = profiling::add_samples(profile, &[wrong]);
                guest::log(LogLevel::Debug, &format!("{said:?} {refused:?}"));
                profiling::finish(profile);
                // It is over: nothing more is taken.
                let late = say_profile(profile, "main 100");
                guest::log(LogLevel::Debug, &format!("{late:?}"));
            }
            "shuffle" => PROFILES.lock().unwrap().push((profile, folder)),
            "crash" => panic!("the profiler panics"),
            _ => profiling::fail(profile, "only cards are counted"),
        }
    }

    fn stop_profile(profile: ProfileId) {
        let mut profiles = PROFILES.lock().unwrap();
        let Some(at) = profiles.iter().position(|(id, _)| *id == profile) else {
            return;
        };
        let (_, folder) = profiles.remove(at);
        let said = files::read_file(&folder, "stacks.txt")
            .and_then(|stacks| say_profile(profile, &String::from_utf8_lossy(&stacks)));
        match said {
            Ok(()) => profiling::finish(profile),
            Err(error) => profiling::fail(profile, &error),
        }
    }

    /// A project of cards can be dealt and shuffled.
    fn discover_run_configurations(root: String, project: String) {
        guest::log(
            LogLevel::Debug,
            &format!("what runs of {project} in {root}"),
        );
        tell_server(&root);
        let mut roots = ROOTS.lock().unwrap();
        if !roots.contains(&root) {
            roots.push(root.clone());
        }
        drop(roots);
        let deal = RunConfiguration {
            id: "deal".into(),
            label: "Deal the cards".into(),
            program: "deal".into(),
            args: vec!["--from".into(), format!("{root}/cards.toml")],
            cwd: None,
            env: vec![("DECK".into(), "full".into())],
            debug: Some(RunDebug {
                debugger: "cards-debug".into(),
                request: DebugRequest::Attach,
                arguments: format!(r#"{{"deck": "{root}/cards.toml"}}"#),
                build: Some(BuildStep {
                    program: "print".into(),
                    args: vec!["cards.toml".into()],
                    cwd: None,
                    env: Vec::new(),
                }),
            }),
        };
        let shuffle = RunConfiguration {
            id: "shuffle".into(),
            label: "Shuffle".into(),
            program: "bin/shuffle".into(),
            args: Vec::new(),
            cwd: Some(format!("{root}/tools")),
            env: Vec::new(),
            debug: None,
        };
        // What is said of a root nobody asked about is dropped.
        run::set_configurations("/elsewhere", &[deal.clone()]);
        run::set_configurations(&root, &[deal, shuffle]);
    }

    /// The name of a deck has no spaces.
    fn handle_question_text(question: questions::QuestionId, text: String) {
        let message = text.contains(' ').then(|| questions::TextMessage {
            level: MessageLevel::Error,
            text: format!("\"{text}\" has a space"),
        });
        questions::set_text_message(question, message.as_ref());
    }

    fn handle_question_answered(_: questions::QuestionId, answer: questions::Answer) {
        let message = format!("Answered: {answer:?}");
        guest::show_message(MessageLevel::Info, &message);
    }

    fn handle_wake(_: guest::WakeId) {
        guest::show_message(MessageLevel::Info, "Woken");
    }

    /// Says what the user answered to `ask`.
    fn handle_notification_closed(notification: guest::NotificationId, action: Option<u32>) {
        let mut work = WORK.lock().unwrap();
        if work.is_some_and(|(id, _)| id == notification) {
            *work = None;
            guest::show_message(MessageLevel::Info, "Stopped counting the cards");
            return;
        }
        let answer = action
            .and_then(|action| ASK_ACTIONS.get(usize::try_from(action).ok()?))
            .map_or("no answer".to_owned(), |label| format!("answer {label}"));
        let message = format!("Notification {notification}: {answer}");
        guest::show_message(MessageLevel::Info, &message);
    }
}

/// The work of `start-work` in progress: its notification and how many steps are done.
static WORK: Mutex<Option<(guest::NotificationId, u8)>> = Mutex::new(None);
const WORK_STEPS: u8 = 4;

/// The buttons of the question `ask` shows.
const ASK_ACTIONS: [&str; 2] = ["Yes", "No"];

/// The tree of a card: a button to sign it, a line, and how many cards are open, this one
/// included (which shows that closed ones were forgotten).
fn card_tree(line: String, open: usize) -> Tree {
    Tree {
        root: CARD,
        nodes: vec![
            Node {
                id: CARD,
                kind: NodeKind::Column,
                children: vec![SIGN, SIGNED, OPEN],
            },
            leaf(SIGN, NodeKind::Button("Sign".into())),
            leaf(SIGNED, NodeKind::Text(line)),
            leaf(OPEN, NodeKind::Text(format!("{open} open"))),
        ],
    }
}

/// Shows on a card how many times it was signed.
fn show_signatures(instance: InstanceId, signatures: u32) {
    let text = format!("Signed {signatures} times");
    editor::update(
        instance,
        &[Patch::SetNode(leaf(SIGNED, NodeKind::Text(text)))],
    );
}

xm_plugin_api::export_plugin!(Hello);
