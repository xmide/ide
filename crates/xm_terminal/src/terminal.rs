//! A program on a pseudo-terminal.

use std::{
    borrow::Cow,
    collections::HashMap,
    io,
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant},
};

use alacritty_terminal::{
    Term,
    event::{Event, EventListener, WindowSize},
    event_loop::{EventLoop, EventLoopSender, Msg},
    grid::{Dimensions, Scroll},
    index::{Column, Point, Side},
    selection::{Selection, SelectionType},
    sync::FairMutex,
    term::{ClipboardType, Config, Osc52, TermMode, viewport_to_point},
    tty,
    vte::ansi::{NamedColor, Rgb},
};

use xm_process::{STOP_TIMEOUT, hold_ending};

use crate::{Screen, platform::Leader};

/// Lines kept after they scroll off the top, unless the options say otherwise.
pub const DEFAULT_SCROLLBACK: usize = 10_000;

/// How long [`Terminal::end`] waits at most.
const END_TIMEOUT: Duration = Duration::from_secs(1);

/// How big a terminal is: its grid, and a cell in pixels for the programs that ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub columns: u16,
    pub lines: u16,
    pub cell_width: u16,
    pub cell_height: u16,
}

impl Size {
    fn window(self) -> WindowSize {
        WindowSize {
            num_lines: self.lines,
            num_cols: self.columns,
            cell_width: self.cell_width,
            cell_height: self.cell_height,
        }
    }
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }

    fn screen_lines(&self) -> usize {
        self.lines as usize
    }

    fn columns(&self) -> usize {
        self.columns as usize
    }
}

/// A place on the screen, for a selection: a cell, and which half of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    /// Counted from the top of the screen as it shows now, scrolled back or not.
    pub line: usize,
    pub column: usize,
    /// Whether the place is in the right half of the cell: a selection takes a cell at its
    /// edge only when more than half of it was passed over.
    pub right_half: bool,
}

/// What a selection is made of as it grows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionKind {
    Cells,
    Words,
    Lines,
}

/// A button of the mouse that a program can be told about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

/// What the mouse did over the screen, for a program that asked to be told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAction {
    Press(MouseButton),
    Release(MouseButton),
    /// The pointer came to another cell, with a button held down or none.
    Move(Option<MouseButton>),
    /// The wheel turned one step towards older lines.
    WheelUp,
    WheelDown,
}

/// Where the mouse did something: a cell counted from the top left of the screen, and the
/// keys held meanwhile. Shift is not among them: with it the mouse stays the user's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MousePlace {
    pub line: usize,
    pub column: usize,
    pub alt: bool,
    pub control: bool,
}

/// The colours the terminal is painted with, for the programs that ask: each is its red,
/// green and blue. Programs ask to choose colours that can be read on the background.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub foreground: (u8, u8, u8),
    pub background: (u8, u8, u8),
    pub cursor: (u8, u8, u8),
    pub indexed: [(u8, u8, u8); 256],
}

impl Palette {
    /// The colour with a number of the emulation's: the indexed ones, then the named.
    fn color(&self, number: usize) -> Option<Rgb> {
        const FOREGROUND: usize = NamedColor::Foreground as usize;
        const BACKGROUND: usize = NamedColor::Background as usize;
        const CURSOR: usize = NamedColor::Cursor as usize;
        let (r, g, b) = match number {
            FOREGROUND => self.foreground,
            BACKGROUND => self.background,
            CURSOR => self.cursor,
            _ => *self.indexed.get(number)?,
        };
        Some(Rgb { r, g, b })
    }
}

/// What to run on the terminal.
#[derive(Clone, Debug)]
pub struct TerminalOptions {
    pub program: String,
    pub arguments: Vec<String>,
    /// The folder the program starts in.
    pub folder: PathBuf,
    /// Added to the environment the program gets from this process. `TERM` and `COLORTERM`
    /// are set already.
    pub environment: Vec<(String, String)>,
    pub size: Size,
    pub palette: Palette,
    /// Lines kept after they scroll off the top.
    pub scrollback: usize,
    /// Whether the program and those it started are ended by force when the terminal is
    /// dropped, if not gently before ([`Terminal::hang_up`]). Without, the program is told that its terminal is gone, and may go on.
    pub by_force: bool,
}

/// What a terminal tells its owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalEvent {
    /// The screen is not what it was: ask for it again.
    Changed,
    /// The program named the terminal, or with `None` took its name back.
    Title(Option<String>),
    Bell,
    /// The program asks for a text to be put in the clipboard. What is there it cannot
    /// read: it may hold a password, and the program may be on another machine.
    Copy(String),
    /// The program has ended, with its exit code unless a signal ended it. Nothing follows.
    Exited(Option<i32>),
}

/// Held while a pseudo-terminal is opened: macOS refuses some, with an error of no meaning
/// (-6), when a dozen are opened at the same instant, as tests do.
static OPENING: Mutex<()> = Mutex::new(());

/// A program running on a pseudo-terminal. Dropping it hangs up on the program.
pub struct Terminal {
    term: Arc<FairMutex<Term<Listener>>>,
    sender: EventLoopSender,
    size: Arc<Mutex<Size>>,
    palette: Arc<Mutex<Palette>>,
    /// Closed when what is ended by force has ended.
    ended: Option<Receiver<()>>,
    /// To the thread that ends it: how.
    leave: Sender<Leave>,
}

/// How a program is ended once its terminal is over, if not by force at once.
enum Leave {
    /// It is told, and has [`STOP_TIMEOUT`]. Then this is called, with whether it was by force.
    Gently(Box<dyn FnOnce(bool) + Send>),
    /// Without waiting any longer.
    Now,
}

impl Terminal {
    /// Starts the program. `on_event` is called on the terminal's own thread, sometimes while
    /// the terminal is busy: it must hand the event over and return, never call the terminal.
    pub fn start(
        options: TerminalOptions,
        on_event: impl Fn(TerminalEvent) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        if !options.folder.is_dir() {
            let problem = format!("{} is not a folder", options.folder.display());
            return Err(io::Error::new(io::ErrorKind::NotFound, problem));
        }
        let size = Arc::new(Mutex::new(options.size));
        let palette = Arc::new(Mutex::new(options.palette));
        let listener = Listener {
            on_event: Arc::new(on_event),
            sender: Arc::new(OnceLock::new()),
            size: size.clone(),
            palette: palette.clone(),
            exit_code: Arc::new(Mutex::new(None)),
            is_waited_for: Arc::new(AtomicBool::new(false)),
        };
        let config = Config {
            scrolling_history: options.scrollback,
            // A request to read the clipboard gets no answer.
            osc52: Osc52::OnlyCopy,
            ..Config::default()
        };
        let term = Arc::new(FairMutex::new(Term::new(
            config,
            &options.size,
            listener.clone(),
        )));

        let mut env: HashMap<String, String> =
            [("TERM", "xterm-256color"), ("COLORTERM", "truecolor")]
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .into();
        env.extend(options.environment);
        let pty_options = tty::Options {
            shell: Some(tty::Shell::new(options.program, options.arguments)),
            working_directory: Some(options.folder),
            // What the program printed last is read even when it has already ended.
            drain_on_exit: true,
            env,
            #[cfg(target_os = "windows")]
            escape_args: true,
        };
        let pty = {
            let _alone = OPENING
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            xm_process::before_fork();
            tty::new(&pty_options, options.size.window(), 0)?
        };
        let leader = options.by_force.then(|| Leader::of(&pty));
        let event_loop = EventLoop::new(term.clone(), listener.clone(), pty, true, false)?;
        let sender = event_loop.channel();
        let _ = listener.sender.set(sender.clone());
        // The thread ends by itself when the program does, or when this terminal is dropped.
        let thread = event_loop.spawn();
        let (leave, how) = channel();
        let ended = leader.map(|leader| {
            let (ending, ended) = channel();
            std::thread::spawn(move || {
                let Ok(it) = thread.join() else { return };
                // Only that thread waits for the program, and it is over. If it did not, nobody
                // else has the program's id, which is its group's too, until `it` is dropped.
                let gently = match how.try_recv() {
                    Ok(Leave::Gently(then)) => Some(then),
                    Ok(Leave::Now) | Err(_) => None,
                };
                let mut by_force = false;
                if !listener.is_waited_for.load(Ordering::Acquire) {
                    if gently.is_none() {
                        leader.kill();
                    } else {
                        let until = Instant::now() + STOP_TIMEOUT;
                        by_force = !leader.hang_up(|| {
                            Instant::now() < until && !matches!(how.try_recv(), Ok(Leave::Now))
                        });
                    }
                }
                drop((it, ending));
                if let Some(then) = gently {
                    then(by_force);
                }
                // Until here somebody may tell it how.
                drop(how);
            });
            ended
        });
        Ok(Self {
            term,
            sender,
            size,
            palette,
            ended,
            leave,
        })
    }

    /// Ends one that is ended by force ([`TerminalOptions::by_force`]) gently first: the program is
    /// told that its terminal is gone, and has [`STOP_TIMEOUT`] to write what it has. Returns at once.
    /// When it has ended `then` is called, on another thread, with whether that was by force, or it is
    /// dropped if the program was just ending by itself. The IDE waits for it when it quits
    /// ([`xm_process::finish_ending`]). What is on the screen stays, and nothing reaches the program.
    ///
    /// To be called once; [`Self::end_now`] is for who does not want to wait any longer.
    pub fn hang_up(&self, then: impl FnOnce(bool) + Send + 'static) {
        let held = hold_ending();
        let then = move |by_force| {
            then(by_force);
            drop(held);
        };
        if let Err(over) = self.leave.send(Leave::Gently(Box::new(then)))
            && let Leave::Gently(then) = over.0
        {
            then(false);
        }
        let _ = self.sender.send(Msg::Shutdown);
    }

    /// Ends one by force that has a moment to end since [`Self::hang_up`].
    pub fn end_now(&self) {
        let _ = self.leave.send(Leave::Now);
    }

    /// Drops it, and returns when what is ended by force ([`TerminalOptions::by_force`]) has
    /// ended, which takes some milliseconds: for a process that is about to end itself.
    pub fn end(mut self) {
        let ended = self.ended.take();
        drop(self);
        if let Some(ended) = ended {
            // It never says anything: that it is closed is the news.
            let _ = ended.recv_timeout(END_TIMEOUT);
        }
    }

    /// Sends the program what the user typed or pasted.
    pub fn write(&self, input: impl Into<Cow<'static, [u8]>>) {
        let input = input.into();
        if !input.is_empty() {
            let _ = self.sender.send(Msg::Input(input));
        }
    }

    /// Sends the program text that was pasted: lines end as the Enter key ends them, and a
    /// program that asked to be told about pastes (a shell, so that a pasted line is not run
    /// before the user has seen it) is told.
    pub fn paste(&self, text: &str) {
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        if self.term.lock().mode().contains(TermMode::BRACKETED_PASTE) {
            // What would end the paste early is taken out of it.
            let text = text.replace('\x1b', "");
            self.write(format!("\x1b[200~{text}\x1b[201~").into_bytes());
        } else {
            self.write(text.into_bytes());
        }
    }

    /// Whether the program asked for the arrow keys in their application form (`ESC O A`
    /// where it is otherwise `ESC [ A`), as editors and pagers do.
    pub fn application_cursor_keys(&self) -> bool {
        self.term.lock().mode().contains(TermMode::APP_CURSOR)
    }

    pub fn size(&self) -> Size {
        *self
            .size
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Gives the terminal another size, and tells the program. A size without columns or lines
    /// is ignored.
    pub fn resize(&self, size: Size) {
        if size.columns == 0 || size.lines == 0 || size == self.size() {
            return;
        }
        *self
            .size
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = size;
        self.term.lock().resize(size);
        let _ = self.sender.send(Msg::Resize(size.window()));
    }

    /// The terminal is painted with other colours now: programs that ask are told these.
    pub fn set_palette(&self, palette: Palette) {
        *self
            .palette
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = palette;
    }

    /// What the terminal shows now.
    pub fn screen(&self) -> Screen {
        Screen::of(&self.term.lock())
    }

    /// Starts a selection at a place on the screen, replacing the one there was. Of cells
    /// it is empty until extended; of words or lines it has the one at the place already.
    pub fn select(&self, kind: SelectionKind, at: Position) {
        let kind = match kind {
            SelectionKind::Cells => SelectionType::Simple,
            SelectionKind::Words => SelectionType::Semantic,
            SelectionKind::Lines => SelectionType::Lines,
        };
        let mut term = self.term.lock();
        let (point, side) = grid_place(&term, at);
        term.selection = Some(Selection::new(kind, point, side));
    }

    /// Moves the end of the selection to a place on the screen. The selection stays on its
    /// text when the view scrolls, so it can be extended over the scrollback.
    pub fn extend_selection(&self, to: Position) {
        let mut term = self.term.lock();
        let (point, side) = grid_place(&term, to);
        if let Some(selection) = term.selection.as_mut() {
            selection.update(point, side);
        }
    }

    pub fn clear_selection(&self) {
        self.term.lock().selection = None;
    }

    /// The selected text, lines that were wrapped by the terminal joined again. `None` when
    /// nothing is selected.
    pub fn selected_text(&self) -> Option<String> {
        self.term
            .lock()
            .selection_to_string()
            .filter(|text| !text.is_empty())
    }

    /// Whether the program asked to be told what the mouse does, as editors and monitors do.
    pub fn wants_mouse(&self) -> bool {
        self.term.lock().mode().intersects(TermMode::MOUSE_MODE)
    }

    /// Tells the program what the mouse did, if it asked for that kind of news, in the form
    /// it asked for. Says whether it was told.
    pub fn mouse(&self, action: MouseAction, place: MousePlace) -> bool {
        let mode = *self.term.lock().mode();
        let wanted = match action {
            MouseAction::Move(Some(_)) => TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION,
            MouseAction::Move(None) => TermMode::MOUSE_MOTION,
            _ => TermMode::MOUSE_MODE,
        };
        let size = self.size();
        let place = MousePlace {
            line: place.line.min(size.lines as usize - 1),
            column: place.column.min(size.columns as usize - 1),
            ..place
        };
        let report = (mode.intersects(wanted))
            .then(|| mouse_report(mode, action, place))
            .flatten();
        let told = report.is_some();
        self.write(report.unwrap_or_default());
        told
    }

    /// The wheel turned by `lines`, towards older lines with a positive number. A program
    /// that asked for the mouse is told; a full-screen one that did not (a pager) gets arrow
    /// keys, as it has no scrollback to show; otherwise the view moves over the scrollback.
    pub fn wheel(&self, lines: i32, place: MousePlace) {
        let mode = *self.term.lock().mode();
        let count = lines.unsigned_abs() as usize;
        if mode.intersects(TermMode::MOUSE_MODE) {
            let action = if lines > 0 {
                MouseAction::WheelUp
            } else {
                MouseAction::WheelDown
            };
            (0..count).for_each(|_| _ = self.mouse(action, place));
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            let key = match (mode.contains(TermMode::APP_CURSOR), lines > 0) {
                (false, true) => "\x1b[A",
                (false, false) => "\x1b[B",
                (true, true) => "\x1bOA",
                (true, false) => "\x1bOB",
            };
            self.write(key.repeat(count).into_bytes());
        } else {
            self.scroll(lines);
        }
    }

    /// Moves the view over the scrollback: up, to older lines, with a positive number.
    pub fn scroll(&self, lines: i32) {
        self.term.lock().scroll_display(Scroll::Delta(lines));
    }

    /// Shows the newest lines again.
    pub fn scroll_to_end(&self) {
        self.term.lock().scroll_display(Scroll::Bottom);
    }
}

/// A place on the screen as the emulation counts it: lines from the top of the newest
/// screen, negative in the scrollback. A place off the screen is brought to its edge.
fn grid_place<T>(term: &Term<T>, at: Position) -> (Point, Side) {
    let grid = term.grid();
    let line = at.line.min(grid.screen_lines() - 1);
    let column = Column(at.column.min(grid.columns() - 1));
    let side = if at.right_half {
        Side::Right
    } else {
        Side::Left
    };
    (
        viewport_to_point(grid.display_offset(), Point::new(line, column)),
        side,
    )
}

/// What tells a program of the mouse: in the form with numbers (SGR) if it asked for it,
/// else in the old one of single bytes, which cannot name a cell past the 223rd unless the
/// program asked for them as UTF-8.
fn mouse_report(mode: TermMode, action: MouseAction, place: MousePlace) -> Option<Vec<u8>> {
    let button = |button| match button {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
    };
    let (code, release) = match action {
        MouseAction::Press(pressed) => (button(pressed), false),
        MouseAction::Release(released) => (button(released), true),
        MouseAction::Move(held) => (32 + held.map_or(3, button), false),
        MouseAction::WheelUp => (64, false),
        MouseAction::WheelDown => (65, false),
    };
    let code: u8 = code + 8 * place.alt as u8 + 16 * place.control as u8;
    if mode.contains(TermMode::SGR_MOUSE) {
        let (column, line) = (place.column + 1, place.line + 1);
        let end = if release { 'm' } else { 'M' };
        return Some(format!("\x1b[<{code};{column};{line}{end}").into_bytes());
    }
    // The old form does not say which button was released.
    let code = if release { code | 3 } else { code };
    let mut report = vec![0x1b, b'[', b'M', 32 + code];
    for place in [place.column, place.line] {
        let value = 33 + place as u32;
        if mode.contains(TermMode::UTF8_MOUSE) && value >= 128 {
            let mut bytes = [0; 4];
            report.extend(char::from_u32(value)?.encode_utf8(&mut bytes).bytes());
        } else {
            report.push(u8::try_from(value).ok()?);
        }
    }
    Some(report)
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.sender.send(Msg::Shutdown);
    }
}

/// Receives what the emulation cannot do alone, on the terminal's thread.
#[derive(Clone)]
struct Listener {
    on_event: Arc<dyn Fn(TerminalEvent) + Send + Sync>,
    /// Set once the terminal's thread exists: the way to answer the program's questions.
    sender: Arc<OnceLock<EventLoopSender>>,
    size: Arc<Mutex<Size>>,
    palette: Arc<Mutex<Palette>>,
    exit_code: Arc<Mutex<Option<i32>>>,
    /// Whether the program has ended and was waited for: its id can be another's from then on.
    is_waited_for: Arc<AtomicBool>,
}

impl Listener {
    fn answer(&self, text: String) {
        if let Some(sender) = self.sender.get() {
            let _ = sender.send(Msg::Input(text.into_bytes().into()));
        }
    }
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let event = match event {
            Event::Wakeup => TerminalEvent::Changed,
            Event::Title(title) => TerminalEvent::Title(Some(title)),
            Event::ResetTitle => TerminalEvent::Title(None),
            Event::Bell => TerminalEvent::Bell,
            Event::ChildExit(status) => {
                *self
                    .exit_code
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = status.code();
                return;
            }
            Event::Exit => {
                self.is_waited_for.store(true, Ordering::Release);
                TerminalEvent::Exited(
                    *self
                        .exit_code
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()),
                )
            }
            Event::PtyWrite(text) => return self.answer(text),
            Event::TextAreaSizeRequest(format) => {
                let size = *self
                    .size
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                return self.answer(format(size.window()));
            }
            // Answered here, not by the owner: a program often asks something that every
            // terminal answers right after, and takes that answer first for a refusal.
            Event::ColorRequest(number, format) => {
                let palette = self
                    .palette
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some(color) = palette.color(number) {
                    self.answer(format(color));
                }
                return;
            }
            // The other clipboard, of what is selected, is one only some systems have.
            Event::ClipboardStore(ClipboardType::Clipboard, text) => TerminalEvent::Copy(text),
            _ => return,
        };
        (self.on_event)(event);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::{os::fd::AsRawFd, process::Command, time::Instant};

    use rustix::io::{FdFlags, fcntl_setfd};

    use super::*;
    use crate::{Color, Cursor};

    const TIMEOUT: Duration = Duration::from_secs(10);

    fn size(columns: u16, lines: u16) -> Size {
        Size {
            columns,
            lines,
            cell_width: 8,
            cell_height: 16,
        }
    }

    fn palette(background: (u8, u8, u8)) -> Palette {
        Palette {
            foreground: (0xd4, 0xd4, 0xd4),
            background,
            cursor: (0xae, 0xaf, 0xad),
            indexed: std::array::from_fn(|index| (index as u8, 0, 0)),
        }
    }

    fn start(script: &str, size: Size) -> (Terminal, Receiver<TerminalEvent>) {
        start_with(script, size, false)
    }

    fn start_with(script: &str, size: Size, by_force: bool) -> (Terminal, Receiver<TerminalEvent>) {
        let (sender, events) = channel();
        let options = TerminalOptions {
            program: "/bin/sh".to_owned(),
            arguments: vec!["-c".to_owned(), script.to_owned()],
            folder: std::env::temp_dir(),
            environment: vec![("XM_TEST".to_owned(), "from the options".to_owned())],
            size,
            palette: palette((0x1e, 0x1e, 0x1e)),
            scrollback: 100,
            by_force,
        };
        let terminal = Terminal::start(options, move |event| {
            let _ = sender.send(event);
        })
        .expect("the shell starts");
        (terminal, events)
    }

    /// Waits until the screen is as asked, and gives it back.
    fn wait_for(
        terminal: &Terminal,
        events: &Receiver<TerminalEvent>,
        wanted: impl Fn(&Screen) -> bool,
    ) -> Screen {
        let end = Instant::now() + TIMEOUT;
        loop {
            let screen = terminal.screen();
            if wanted(&screen) {
                return screen;
            }
            let left = end.saturating_duration_since(Instant::now());
            assert!(
                !left.is_zero(),
                "the screen never came, it shows:\n{}",
                screen.text()
            );
            let _ = events.recv_timeout(left.min(Duration::from_millis(50)));
        }
    }

    #[test]
    fn a_program_runs_in_the_folder_with_the_environment_and_reports_its_exit() {
        let (terminal, events) = start("pwd -P; echo $XM_TEST $TERM; exit 3", size(80, 10));
        let folder = std::env::temp_dir().canonicalize().unwrap();

        let screen = wait_for(&terminal, &events, |screen| {
            screen.line_text(1).contains("xterm")
        });
        assert_eq!(screen.line_text(0), folder.to_string_lossy());
        assert_eq!(screen.line_text(1), "from the options xterm-256color");

        let end = Instant::now() + TIMEOUT;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            match events.recv_timeout(left).expect("the exit is reported") {
                TerminalEvent::Exited(code) => break assert_eq!(code, Some(3)),
                _ => continue,
            }
        }
    }

    #[test]
    fn a_program_inherits_nothing_but_its_terminal() {
        // As a pipe is on macOS for a moment after it was made.
        let (reader, _writer) = std::io::pipe().unwrap();
        fcntl_setfd(&reader, FdFlags::empty()).unwrap();
        let file = reader.as_raw_fd();
        let script = format!("[ -e /dev/fd/{file} ] && echo it has it || echo it has not");
        let (terminal, events) = start(&script, size(80, 10));
        let screen = wait_for(&terminal, &events, |it| it.line_text(0).starts_with("it"));
        // On Linux none is so for a moment, and nothing is done.
        let expected = match cfg!(target_os = "macos") {
            true => "it has not",
            false => "it has it",
        };
        assert_eq!(screen.line_text(0), expected);
    }

    fn is_there(process: &str) -> bool {
        let asked = Command::new("kill").args(["-0", process]).output();
        asked.unwrap().status.success()
    }

    /// Has it run a script that says two processes, and gives them.
    fn two_processes(script: &str) -> (Terminal, Receiver<TerminalEvent>, [String; 2]) {
        let (terminal, events) = start_with(script, size(80, 10), true);
        let screen = wait_for(&terminal, &events, |it| it.line_text(0).ends_with('.'));
        let said = screen.line_text(0);
        let (one, other) = said.trim_end_matches('.').split_once(' ').unwrap();
        (terminal, events, [one.to_owned(), other.to_owned()])
    }

    #[test]
    fn by_force_one_that_ignores_the_end_of_its_terminal_ends_with_those_it_started() {
        // Not longer than what it started, if the test ended before it ended them.
        let script = "trap '' HUP INT TERM; sleep 60 & echo \"$$ $!.\"; \
                      while kill -0 $! 2>/dev/null; do wait; done";
        // The first is waited for by whoever drops it, the second not.
        for is_awaited in [true, false] {
            let (terminal, _events, its) = two_processes(script);
            assert!(its.iter().all(|it| is_there(it)));
            match is_awaited {
                true => {
                    terminal.end();
                    assert!(!is_there(&its[0]));
                }
                false => drop(terminal),
            }
            let end = Instant::now() + TIMEOUT;
            while its.iter().any(|it| is_there(it)) {
                assert!(Instant::now() < end, "{its:?} go on");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    /// How it ended after it was told to: whether by force. `None` if nothing is said of it.
    fn hang_up(terminal: &Terminal) -> Receiver<bool> {
        let (tell, told) = channel();
        terminal.hang_up(move |by_force| tell.send(by_force).unwrap());
        told
    }

    #[test]
    fn one_that_is_told_to_end_writes_what_it_has_and_nothing_of_it_is_left() {
        let file = std::env::temp_dir().join(format!("xm-terminal-end-{}", std::process::id()));
        // It says more than a terminal takes that nobody reads, and what it started stays.
        let script = format!(
            "(trap '' HUP; exec sleep 60) & trap 'i=0; while [ $i -lt 5000 ]; do echo goodbye $i; \
             i=$((i+1)); done; echo all > {}; exit' HUP; echo \"$$ $!.\"; \
             while kill -0 $! 2>/dev/null; do wait; done",
            file.display()
        );
        let (terminal, _events, its) = two_processes(&script);
        assert_eq!(hang_up(&terminal).recv_timeout(TIMEOUT), Ok(false));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "all\n");
        std::fs::remove_file(file).unwrap();
        assert!(!its.iter().any(|it| is_there(it)), "{its:?} go on");
        // What it said last is there to be read.
        assert!(terminal.screen().line_text(0).ends_with('.'));
    }

    #[test]
    fn one_that_another_program_started_and_waits_for_has_the_same_time() {
        let file = std::env::temp_dir().join(format!("xm-terminal-inner-{}", std::process::id()));
        // The outer one does nothing about the signal, and is gone at once, as a script is.
        let script = |then: &str| {
            format!(
                "sh -c 'trap \"{then}\" HUP; echo \"$PPID $$.\"; \
                 i=0; while [ $i -lt 600 ]; do sleep 0.1; i=$((i+1)); done'; true"
            )
        };
        let writes = script(&format!("sleep 0.3; echo all > {}; exit", file.display()));
        let (terminal, _events, its) = two_processes(&writes);
        assert_eq!(hang_up(&terminal).recv_timeout(TIMEOUT), Ok(false));
        let said = std::fs::read_to_string(&file);
        let _ = std::fs::remove_file(file);
        assert_eq!(said.unwrap(), "all\n");
        assert!(!its.iter().any(|it| is_there(it)), "{its:?} go on");

        let (terminal, _events, its) = two_processes(&script(""));
        let told = hang_up(&terminal);
        assert!(told.recv_timeout(Duration::from_millis(500)).is_err());
        assert!(is_there(&its[1]));
        terminal.end_now();
        assert_eq!(told.recv_timeout(TIMEOUT), Ok(true));
        assert!(!its.iter().any(|it| is_there(it)), "{its:?} go on");
    }

    #[test]
    fn one_that_does_not_end_when_it_is_told_to_is_ended_by_force() {
        let script = "trap '' HUP; sleep 60 & echo \"$$ $!.\"; \
                      while kill -0 $! 2>/dev/null; do wait; done";
        for is_waited_for in [true, false] {
            let (terminal, _events, its) = two_processes(script);
            let started = Instant::now();
            let told = hang_up(&terminal);
            if !is_waited_for {
                assert!(told.recv_timeout(Duration::from_millis(50)).is_err());
                assert!(is_there(&its[0]));
                terminal.end_now();
            }
            // Who has it can be gone.
            drop(terminal);
            assert_eq!(told.recv_timeout(TIMEOUT), Ok(true));
            assert_eq!(started.elapsed() >= STOP_TIMEOUT, is_waited_for);
            assert!(!its.iter().any(|it| is_there(it)), "{its:?} go on");
        }
    }

    #[test]
    fn nothing_is_ended_with_the_id_of_a_program_that_was_waited_for() {
        // What it leaves has the group of the program still, so a signal to that would show.
        let script = "trap '' HUP; sleep 600 & echo \"$$ $!.\"; read line";
        let (terminal, events, [_, left]) = two_processes(script);
        terminal.write(&b"\r"[..]);
        while !matches!(events.recv_timeout(TIMEOUT), Ok(TerminalEvent::Exited(_))) {}
        // Or nothing is said, as it was just ending.
        assert_ne!(hang_up(&terminal).recv_timeout(TIMEOUT), Ok(true));
        terminal.end();
        let goes_on = is_there(&left);
        let _ = Command::new("kill").args(["-KILL", &left]).output();
        assert!(goes_on);
    }

    #[test]
    fn a_folder_that_does_not_exist_is_an_error() {
        let options = TerminalOptions {
            program: "/bin/sh".to_owned(),
            arguments: Vec::new(),
            folder: std::env::temp_dir().join("xm-terminal-no-such-folder"),
            environment: Vec::new(),
            size: size(80, 10),
            palette: palette((0, 0, 0)),
            scrollback: 100,
            by_force: false,
        };
        let error = Terminal::start(options, |_| {}).err().expect("no terminal");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn input_reaches_the_program_and_the_cursor_follows() {
        let (terminal, events) = start("read word; echo \"got $word\"; sleep 30", size(40, 5));
        terminal.write(&b"hello\r"[..]);

        let screen = wait_for(&terminal, &events, |screen| {
            screen.line_text(1) == "got hello"
        });
        // The terminal echoed what was typed, then the program answered.
        assert_eq!(screen.line_text(0), "hello");
        assert_eq!(screen.cursor, Some(Cursor { line: 2, column: 0 }));
    }

    #[test]
    fn a_paste_ends_lines_like_enter_and_is_bracketed_when_the_program_asks() {
        let (terminal, events) = start("read a; read b; echo \"<$a|$b>\"; sleep 30", size(40, 6));
        terminal.paste("one\r\ntwo\n");
        wait_for(&terminal, &events, |screen| {
            screen.text().contains("<one|two>")
        });
        assert!(!terminal.application_cursor_keys());

        // `cat -v` shows the escape character as `^[`.
        let script = r"printf '\033[?2004h\033[?1hready\n'; cat -v";
        let (terminal, events) = start(script, size(40, 6));
        wait_for(&terminal, &events, |screen| screen.line_text(0) == "ready");
        assert!(terminal.application_cursor_keys());
        terminal.paste("a\x1bb\n");
        wait_for(&terminal, &events, |screen| {
            screen.text().contains("^[[200~ab")
        });
    }

    #[test]
    fn text_is_selected_by_cells_words_and_lines_also_over_the_scrollback() {
        let script = "i=1; while [ $i -le 20 ]; do echo line $i of twenty; i=$((i+1)); done; cat";
        let (terminal, events) = start(script, size(40, 5));
        wait_for(&terminal, &events, |screen| {
            screen.line_text(3) == "line 20 of twenty"
        });
        let at = |line, column, right_half| Position {
            line,
            column,
            right_half,
        };
        let selected = |screen: &Screen, line: usize| -> String {
            let cells = screen.lines[line].iter().filter(|cell| cell.selected);
            cells.map(|cell| cell.character).collect()
        };
        assert_eq!(terminal.selected_text(), None);

        // A click selects nothing; dragging takes the cells passed over by more than half.
        terminal.select(SelectionKind::Cells, at(2, 5, false));
        assert_eq!(terminal.selected_text(), None);
        terminal.extend_selection(at(3, 6, true));
        assert_eq!(
            terminal.selected_text().as_deref(),
            Some("19 of twenty\nline 20")
        );
        let screen = terminal.screen();
        assert_eq!(selected(&screen, 2).trim_end(), "19 of twenty");
        assert_eq!(selected(&screen, 3), "line 20");
        assert_eq!(selected(&screen, 1), "");

        // The selection stays on its text while the view scrolls, and grows over it.
        terminal.scroll(10);
        assert_eq!(selected(&terminal.screen(), 2), "");
        terminal.extend_selection(at(0, 0, false));
        let text = terminal.selected_text().unwrap();
        assert!(
            text.starts_with("line 7 of twenty\nline 8 of twenty\n"),
            "{text}"
        );
        assert!(text.ends_with("line 18 of twenty\nline "), "{text}");

        terminal.select(SelectionKind::Words, at(1, 5, false));
        assert_eq!(terminal.selected_text().as_deref(), Some("8"));
        terminal.extend_selection(at(1, 8, false));
        assert_eq!(terminal.selected_text().as_deref(), Some("8 of"));
        terminal.select(SelectionKind::Lines, at(1, 6, false));
        assert_eq!(
            terminal.selected_text().as_deref(),
            Some("line 8 of twenty\n")
        );
        // A place off the screen counts as its edge.
        terminal.extend_selection(at(99, 99, true));
        assert_eq!(terminal.selected_text().unwrap().lines().count(), 4);

        terminal.clear_selection();
        assert_eq!(terminal.selected_text(), None);
        assert!(
            terminal
                .screen()
                .lines
                .iter()
                .flatten()
                .all(|cell| !cell.selected)
        );
    }

    #[test]
    fn a_program_is_told_of_the_mouse_only_what_it_asked_for() {
        let place = |line, column| MousePlace {
            line,
            column,
            ..MousePlace::default()
        };
        let left = MouseButton::Left;
        // `cat -v` shows the escape character as `^[`.
        let (terminal, events) = start("echo ready; cat -v", size(40, 8));
        wait_for(&terminal, &events, |screen| screen.line_text(0) == "ready");
        assert!(!terminal.wants_mouse());
        assert!(!terminal.mouse(MouseAction::Press(left), place(0, 0)));

        // Presses and what is dragged, as numbers.
        let script = r"printf '\033[?1002h\033[?1006hready\n'; cat -v";
        let (terminal, events) = start(script, size(40, 8));
        wait_for(&terminal, &events, |screen| screen.line_text(0) == "ready");
        assert!(terminal.wants_mouse());
        assert!(terminal.mouse(MouseAction::Press(left), place(2, 4)));
        assert!(terminal.mouse(MouseAction::Move(Some(left)), place(3, 99)));
        assert!(!terminal.mouse(MouseAction::Move(None), place(3, 5)));
        assert!(terminal.mouse(MouseAction::Release(left), place(3, 5)));
        let held = MousePlace {
            control: true,
            ..place(0, 0)
        };
        assert!(terminal.mouse(MouseAction::Press(MouseButton::Right), held));
        terminal.wheel(-2, place(1, 1));
        terminal.write(&b"\r"[..]);
        let reports = "^[[<0;5;3M^[[<32;40;4M^[[<0;6;4m^[[<18;1;1M^[[<65;2;2M^[[<65;2;2M";
        wait_for(&terminal, &events, |screen| {
            screen.text().replace('\n', "").matches(reports).count() == 2
        });

        // Every move, in the old form: a byte each for what happened, the column and the line.
        let script = r"printf '\033[?1003hready\n'; cat -v";
        let (terminal, events) = start(script, size(40, 8));
        wait_for(&terminal, &events, |screen| screen.line_text(0) == "ready");
        assert!(terminal.mouse(MouseAction::Move(None), place(1, 2)));
        assert!(terminal.mouse(MouseAction::Release(left), place(1, 2)));
        terminal.write(&b"\r"[..]);
        wait_for(&terminal, &events, |screen| {
            screen.text().matches("^[[MC#\"^[[M##\"").count() == 2
        });
    }

    #[test]
    fn the_wheel_sends_arrow_keys_to_a_full_screen_program_and_else_scrolls() {
        let script = "i=1; while [ $i -le 20 ]; do echo line $i; i=$((i+1)); done; read go; \
            printf '\\033[?1049hfull\\n'; cat -v";
        let (terminal, events) = start(script, size(40, 5));
        wait_for(&terminal, &events, |screen| {
            screen.line_text(3) == "line 20"
        });
        terminal.wheel(3, MousePlace::default());
        assert_eq!(terminal.screen().offset, 3);

        terminal.write(&b"\r"[..]);
        wait_for(&terminal, &events, |screen| screen.text().contains("full"));
        terminal.wheel(2, MousePlace::default());
        terminal.wheel(-1, MousePlace::default());
        terminal.write(&b"\r"[..]);
        wait_for(&terminal, &events, |screen| {
            screen.text().matches("^[[A^[[A^[[B").count() == 2
        });
    }

    #[test]
    fn a_program_that_asks_for_the_colours_is_told_them_in_turn() {
        // The background, the colour 9, and what kind of terminal it is, at the start and
        // again after a line; `cat -v` shows the escape character as `^[`.
        let script =
            r"ask() { printf '\033]11;?\033\\\033]4;9;?\033\\\033[c'; }; ask; read go; ask; cat -v";
        let (terminal, events) = start(script, size(80, 8));
        let answer =
            |background| format!("^[]11;rgb:{background}^[\\^[]4;9;rgb:0909/0000/0000^[\\^[[?6c");
        let dark = answer("1e1e/1e1e/1e1e");
        wait_for(&terminal, &events, |screen| screen.text().contains(&dark));

        terminal.set_palette(palette((0xff, 0xff, 0xff)));
        terminal.write(&b"\r"[..]);
        let light = answer("ffff/ffff/ffff");
        wait_for(&terminal, &events, |screen| screen.text().contains(&light));
    }

    #[test]
    fn a_program_can_set_the_clipboard_and_not_read_it() {
        // It sets the clipboard, then that of the selection, asks for what is in the first,
        // and then what kind of terminal it is, which is answered.
        let script = r"printf '\033]52;c;aGVsbG8=\007\033]52;p;b3RoZXI=\007\033]52;c;?\007\033[c'; exec cat -v";
        let (terminal, events) = start(script, size(80, 8));
        let mut told = Vec::new();
        let end = Instant::now() + TIMEOUT;
        while !terminal.screen().text().contains("^[[?6c") {
            assert!(Instant::now() < end, "no answer came");
            told.extend(events.recv_timeout(Duration::from_millis(50)));
        }
        told.extend(events.try_iter());
        told.retain(|event| matches!(event, TerminalEvent::Copy(_)));
        assert_eq!(told, [TerminalEvent::Copy("hello".to_owned())]);
        assert_eq!(terminal.screen().text().trim_end(), "^[[?6c");
    }

    #[test]
    fn dropping_the_terminal_ends_the_program() {
        let (terminal, events) = start("echo pid $$; sleep 30", size(40, 5));
        let screen = wait_for(&terminal, &events, |screen| {
            screen.line_text(0).starts_with("pid ")
        });
        let pid = screen.line_text(0)[4..].to_owned();
        let alive = || {
            let kill = std::process::Command::new("kill")
                .args(["-0", &pid])
                .output();
            kill.expect("kill runs").status.success()
        };
        assert!(alive());

        drop(terminal);
        let end = Instant::now() + TIMEOUT;
        while alive() {
            assert!(Instant::now() < end, "the program is still running");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_resize_reaches_the_program_and_the_grid() {
        let (terminal, events) = start("stty size; read go; stty size; sleep 30", size(40, 5));
        wait_for(&terminal, &events, |screen| screen.line_text(0) == "5 40");

        terminal.resize(size(60, 8));
        terminal.resize(size(0, 8));
        terminal.write(&b"\r"[..]);

        let screen = wait_for(&terminal, &events, |screen| screen.text().contains("8 60"));
        assert_eq!(terminal.size(), size(60, 8));
        assert_eq!(screen.lines.len(), 8);
        assert!(screen.lines.iter().all(|line| line.len() == 60));
    }

    #[test]
    fn cells_keep_their_colours_and_attributes() {
        let script = r"printf 'a\033[1;31mb\033[0;4;48;5;200mc\033[0;38;2;1;2;3md\033[0;7me\033[0m\344\270\255e\314\201\n'; sleep 30";
        let (terminal, events) = start(script, size(40, 5));

        let screen = wait_for(&terminal, &events, |screen| {
            screen.cursor.is_some_and(|c| c.line == 1)
        });
        let cells = &screen.lines[0];
        assert_eq!(screen.line_text(0), "abcde\u{4e2d}e\u{301}");

        assert_eq!(
            (cells[0].foreground, cells[0].background),
            (Color::Foreground, Color::Background)
        );
        assert!(!cells[0].bold);
        assert_eq!(cells[1].foreground, Color::Indexed(1));
        assert!(cells[1].bold);
        assert_eq!(cells[2].background, Color::Indexed(200));
        assert!(cells[2].underline && !cells[2].bold);
        assert_eq!(cells[3].foreground, Color::Rgb(1, 2, 3));
        assert!(cells[4].inverse);
        // A wide character takes two cells; an accent stays on its letter.
        assert_eq!((cells[5].width, cells[6].width), (2, 0));
        assert_eq!(
            (cells[7].character, cells[7].combining.as_slice()),
            ('e', &['\u{301}'][..])
        );
    }

    #[test]
    fn lines_that_scroll_away_are_kept_up_to_the_limit_and_can_be_shown_again() {
        let script = "i=1; while [ $i -le 150 ]; do echo line $i; i=$((i+1)); done; sleep 30";
        let (terminal, events) = start(script, size(40, 5));

        let screen = wait_for(&terminal, &events, |screen| {
            screen.line_text(3) == "line 150"
        });
        assert_eq!(screen.scrollback, 100);
        assert_eq!(
            (screen.offset, screen.cursor),
            (0, Some(Cursor { line: 4, column: 0 }))
        );

        terminal.scroll(10);
        let screen = terminal.screen();
        assert_eq!((screen.offset, screen.cursor), (10, None));
        assert_eq!(screen.line_text(0), "line 137");

        terminal.scroll(1000);
        assert_eq!(terminal.screen().line_text(0), "line 47");

        terminal.scroll_to_end();
        let screen = terminal.screen();
        assert_eq!(
            (screen.offset, screen.line_text(3)),
            (0, "line 150".to_owned())
        );
    }
}
