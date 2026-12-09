//! The Terminal panel of the bottom dock: the user's shell in the project's folder.
//!
//! The shell runs on an [`xm_terminal::Terminal`], started once the panel knows how many
//! cells fit in it. Each frame paints the terminal's screen, cell by cell. Keys that are not
//! text go through [`key_bytes`](crate::terminal_keys::key_bytes); text arrives the way it
//! does in the editor, from the system's text input (see `xm_editor`'s `input` module).

use std::ops::Range;

use gpui::{
    AnyElement, AnyView, App, Bounds, ClipboardItem, Context, DispatchPhase, ElementInputHandler,
    EntityInputHandler, FocusHandle, Font, FontStyle, FontWeight, Hsla, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, ScrollWheelEvent,
    SharedString, StrikethroughStyle, Task, TextRun, UTF16Selection, UnderlineStyle, WeakEntity,
    Window, canvas, div, fill, font, point, prelude::*, px, rgb, size,
};
use xm_editor::settings::{FONT_FAMILY, FONT_SIZE, LINE_HEIGHT};
use xm_terminal::{
    Cell, Color, DEFAULT_SCROLLBACK, Position, Screen, SelectionKind, Terminal, TerminalEvent,
    TerminalOptions,
};
use xm_theme::ThemeColors;

use crate::{Workspace, terminal_keys::key_bytes};

/// Room between the panel's edge and the text, on each side.
const PADDING: Pixels = px(8.0);

/// How wide the list of terminals is.
const LIST_WIDTH: Pixels = px(160.0);

/// One terminal of the panel: a shell, from before it starts until its tab is closed.
/// Dropping it ends the shell.
struct Session {
    /// Tells the terminals apart: their places in the list change when one is closed.
    id: u64,
    /// `None` until the panel is first measured with this terminal shown, and while a shell
    /// could not be started.
    terminal: Option<Terminal>,
    /// How the shell ended, once it has: its exit code unless a signal ended it.
    ended: Option<Option<i32>>,
    /// Why no shell could be started.
    problem: Option<String>,
    /// The title the program in the terminal gave it.
    title: Option<String>,
    _events: Option<Task<()>>,
}

pub struct TerminalPanel {
    workspace: WeakEntity<Workspace>,
    focus_handle: FocusHandle,
    /// What runs as the shell: the program and its arguments.
    shell: (String, Vec<String>),
    /// The terminals, in the order of their tabs. Never empty.
    sessions: Vec<Session>,
    /// Which of them is shown.
    active: usize,
    next_id: u64,
    /// How far the wheel has turned short of a whole line.
    wheel: Pixels,
    /// Where the screen is drawn and how big a cell is, as last measured: what turns a
    /// place under the pointer into a cell.
    origin: Point<Pixels>,
    cell: gpui::Size<Pixels>,
    /// Whether the mouse is held down after starting a selection.
    dragging: bool,
}

impl TerminalPanel {
    /// The id the panel is registered under.
    pub const ID: &'static str = "terminal";

    /// What to give [`SidePanelRegistry::register`](crate::SidePanelRegistry::register).
    pub fn build() -> impl Fn(WeakEntity<Workspace>, &mut Window, &mut App) -> AnyView + 'static {
        |workspace, _window, cx| {
            let shell = xm_terminal::user_shell();
            cx.new(|cx| Self::new(workspace, shell, cx)).into()
        }
    }

    /// What to give [`SidePanelRegistry::set_focus`](crate::SidePanelRegistry::set_focus).
    pub fn focus() -> impl Fn(&AnyView, &mut Window, &mut App) + 'static {
        |view, window, cx| {
            if let Ok(panel) = view.clone().downcast::<Self>() {
                window.focus(&panel.read(cx).focus_handle);
            }
        }
    }

    /// A panel with one terminal. Its terminals run `shell`, a program and its arguments, in
    /// the folder open in `workspace`, or in the user's home folder while none is.
    pub fn new(
        workspace: WeakEntity<Workspace>,
        shell: (String, Vec<String>),
        cx: &mut Context<Self>,
    ) -> Self {
        let mut panel = Self {
            workspace,
            focus_handle: cx.focus_handle(),
            shell,
            sessions: Vec::new(),
            active: 0,
            next_id: 0,
            wheel: px(0.0),
            origin: Point::default(),
            cell: size(px(1.0), px(1.0)),
            dragging: false,
        };
        panel.new_terminal(cx);
        panel
    }

    /// Opens another terminal and shows it. Its shell starts when it is first drawn.
    pub fn new_terminal(&mut self, cx: &mut Context<Self>) {
        self.sessions.push(Session {
            id: self.next_id,
            terminal: None,
            ended: None,
            problem: None,
            title: None,
            _events: None,
        });
        self.next_id += 1;
        self.active = self.sessions.len() - 1;
        cx.notify();
    }

    /// Shows the terminal at `index` in the list.
    pub fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.sessions.len() {
            self.active = index;
            cx.notify();
        }
    }

    /// Closes the terminal at `index` in the list, which ends its shell. The one shown stays
    /// shown, or the one after it if it was this one; after the last a new one opens.
    pub fn close(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.sessions.len() {
            return;
        }
        self.sessions.remove(index);
        if index < self.active {
            self.active -= 1;
        }
        if self.sessions.is_empty() {
            self.new_terminal(cx);
        }
        self.active = self.active.min(self.sessions.len() - 1);
        cx.notify();
    }

    /// The titles of the terminals, in the order of their tabs: what the program in each
    /// called it, or else the shell's name.
    pub fn titles(&self) -> Vec<String> {
        let shell = std::path::Path::new(&self.shell.0).file_name();
        let shell = shell.map(|name| name.to_string_lossy().into_owned());
        let shell = shell.unwrap_or_else(|| self.shell.0.clone());
        let title = |session: &Session| session.title.clone().unwrap_or_else(|| shell.clone());
        self.sessions.iter().map(title).collect()
    }

    /// Which terminal is shown: its place in the list.
    pub fn active(&self) -> usize {
        self.active
    }

    fn session(&self) -> &Session {
        &self.sessions[self.active]
    }

    /// The text on the screen of the terminal shown, one line per line.
    pub fn text(&self) -> String {
        let screen = self.session().terminal.as_ref().map(Terminal::screen);
        screen.map(|screen| screen.text()).unwrap_or_default()
    }

    /// How the shell of the terminal shown ended, once it has: its exit code unless a signal
    /// ended it.
    pub fn ended(&self) -> Option<Option<i32>> {
        self.session().ended
    }

    /// Makes the terminal shown as big as the panel, starting its shell if none runs yet.
    fn fit(&mut self, size: xm_terminal::Size, cx: &mut Context<Self>) {
        let session = self.session();
        match &session.terminal {
            Some(terminal) => terminal.resize(size),
            None if session.problem.is_none() => self.start(size, cx),
            None => {}
        }
    }

    fn start(&mut self, size: xm_terminal::Size, cx: &mut Context<Self>) {
        let project = self.workspace.read_with(cx, |workspace, _| {
            let project = workspace.project()?;
            Some(project.entry(project.root()).path().to_path_buf())
        });
        let folder = project.ok().flatten().or_else(std::env::home_dir);
        let (program, arguments) = self.shell.clone();
        let options = TerminalOptions {
            program: program.clone(),
            arguments,
            folder: folder.unwrap_or_else(std::env::temp_dir),
            environment: Vec::new(),
            size,
            scrollback: DEFAULT_SCROLLBACK,
        };
        // The terminal reports on its own thread; the task below acts on it on this one.
        let (sender, events) = async_channel::unbounded();
        let started = Terminal::start(options, move |event| {
            let _ = sender.try_send(event);
        });
        let session = &mut self.sessions[self.active];
        let id = session.id;
        match started {
            Ok(terminal) => {
                session.terminal = Some(terminal);
                session._events = Some(cx.spawn(async move |this, cx| {
                    while let Ok(event) = events.recv().await {
                        if this
                            .update(cx, |this, cx| this.apply(id, event, cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                }));
            }
            Err(error) => {
                session.problem = Some(format!("{program} could not be started: {error}"))
            }
        }
        // This runs while a frame is drawn, when a notify is not heard.
        let id = cx.entity_id();
        cx.defer(move |cx| cx.notify(id));
    }

    /// Acts on what the terminal `id` reported, if it has not been closed since.
    fn apply(&mut self, id: u64, event: TerminalEvent, cx: &mut Context<Self>) {
        let Some(session) = self.sessions.iter_mut().find(|session| session.id == id) else {
            return;
        };
        match event {
            TerminalEvent::Changed => {}
            TerminalEvent::Exited(code) => session.ended = Some(code),
            TerminalEvent::Title(title) => session.title = title,
            TerminalEvent::Bell => return,
        }
        cx.notify();
    }

    /// Sends the shell what the user typed, and shows where it goes.
    fn send(&mut self, input: Vec<u8>, cx: &mut Context<Self>) {
        let session = self.session();
        if let Some(terminal) = session
            .terminal
            .as_ref()
            .filter(|_| session.ended.is_none())
        {
            terminal.scroll_to_end();
            terminal.write(input);
            cx.notify();
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let session = &mut self.sessions[self.active];
        let Some(terminal) = &session.terminal else {
            return;
        };
        if keystroke.modifiers.platform && keystroke.key == "c" {
            // Also of a shell that has ended: what it printed is still there to copy.
            if let Some(text) = terminal.selected_text() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            cx.stop_propagation();
        } else if session.ended.is_some() {
            // Enter starts another shell, at the next frame.
            if keystroke.key == "enter" {
                (session.terminal, session.ended, session.title) = (None, None, None);
                cx.stop_propagation();
                cx.notify();
            }
        } else if keystroke.modifiers.platform && keystroke.key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                terminal.scroll_to_end();
                terminal.paste(&text);
            }
            cx.stop_propagation();
            cx.notify();
        } else if let Some(bytes) = key_bytes(keystroke, terminal.application_cursor_keys()) {
            self.send(bytes, cx);
            cx.stop_propagation();
        }
    }

    /// A press starts a selection where the pointer is: of cells, of words with a double
    /// click, of lines with a triple one. It also takes away the selection there was.
    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle);
        let at = position_at(event.position - self.origin, self.cell);
        if let Some(terminal) = &self.session().terminal {
            let kind = match event.click_count {
                0 | 1 => SelectionKind::Cells,
                2 => SelectionKind::Words,
                _ => SelectionKind::Lines,
            };
            terminal.select(kind, at);
            self.dragging = true;
            cx.notify();
        }
    }

    /// The mouse moved, anywhere in the window, while it was held down after a press here:
    /// the selection ends where the pointer is. Above or below the screen the view moves
    /// a line that way, so that a selection can grow over the scrollback.
    fn on_drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(terminal) = &self.sessions[self.active].terminal else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            // The button was released where we could not see it, outside the window.
            self.dragging = false;
            return;
        }
        let at = event.position - self.origin;
        if at.y < px(0.0) {
            terminal.scroll(1);
        } else if at.y >= self.cell.height * terminal.size().lines as f32 {
            terminal.scroll(-1);
        }
        terminal.extend_selection(position_at(at, self.cell));
        cx.notify();
    }

    fn on_scroll_wheel(
        &mut self,
        event: &ScrollWheelEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Turning the wheel towards older lines gives a positive distance.
        self.wheel += event.delta.pixel_delta(LINE_HEIGHT).y;
        let lines = (self.wheel / LINE_HEIGHT).trunc();
        self.wheel -= LINE_HEIGHT * lines;
        if let Some(terminal) = self.session().terminal.as_ref().filter(|_| lines != 0.0) {
            terminal.scroll(lines as i32);
            cx.notify();
        }
    }

    /// The terminals as a list, each with a button to close it, under a button for a new one.
    /// A click there leaves the keyboard with the terminal.
    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = xm_theme::colors(cx);
        let button = |name: String| {
            let button = div()
                .id(SharedString::from(name.clone()))
                .px_1()
                .rounded_sm();
            button
                .debug_selector(move || name)
                .hover(|button| button.bg(colors.list_selection_background))
        };
        let rows = self.titles().into_iter().enumerate().map(|(index, title)| {
            let close = button(format!("terminal-close-{index}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.close(index, cx);
                }))
                .child("\u{d7}");
            div()
                .id(SharedString::from(format!("terminal-tab-{index}")))
                .debug_selector(move || format!("terminal-tab-{index}"))
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .py_0p5()
                .when(index == self.active, |row| {
                    row.bg(colors.list_selection_background)
                        .text_color(colors.text)
                })
                .hover(|row| row.bg(colors.list_selection_background))
                .on_click(cx.listener(move |this, _, _, cx| this.select(index, cx)))
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(title),
                )
                .child(close)
        });
        let new = button("terminal-new".to_owned())
            .on_click(cx.listener(|this, _, _, cx| this.new_terminal(cx)))
            .child("+ New Terminal");
        div()
            .id("terminal-list")
            .w(LIST_WIDTH)
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .border_l_1()
            .border_color(colors.border)
            .text_xs()
            .text_color(colors.text_muted)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, _| window.focus(&this.focus_handle)),
            )
            .child(div().flex().px_1().py_0p5().child(new))
            .children(rows)
            .into_any_element()
    }
}

impl Workspace {
    /// The New Terminal command: shows the Terminal panel with the keyboard, and opens
    /// another terminal in it unless the panel is new, with its first terminal still unused.
    pub fn new_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = SharedString::from(TerminalPanel::ID);
        let built = self.bottom_panel_views.contains_key(&id);
        self.show_bottom_panel(&id, window, cx);
        let view = self
            .bottom_panel_views
            .get(&id)
            .map(|(_, view)| view.clone());
        let panel = view.and_then(|view| view.downcast::<TerminalPanel>().ok());
        if let Some(panel) = panel.filter(|_| built) {
            panel.update(cx, |panel, cx| panel.new_terminal(cx));
        }
    }
}

/// The cell at a place, given from the corner of the screen. A place before the screen is
/// on its first line or column; one after it is brought back by the terminal.
fn position_at(at: Point<Pixels>, cell: gpui::Size<Pixels>) -> Position {
    let column = (at.x / cell.width).max(0.0);
    Position {
        line: (at.y / cell.height).max(0.0) as usize,
        column: column as usize,
        right_half: column.fract() >= 0.5,
    }
}

/// How many cells of `cell` fit in `area`: at least a few, so that a dock dragged nearly
/// shut does not ask the shell for a terminal of no size.
fn grid_size(area: gpui::Size<Pixels>, cell: gpui::Size<Pixels>) -> xm_terminal::Size {
    let count = |area: Pixels, cell: Pixels, least: f32| (area / cell).floor().clamp(least, 1000.0);
    xm_terminal::Size {
        columns: count(area.width, cell.width, 10.0) as u16,
        lines: count(area.height, cell.height, 2.0) as u16,
        cell_width: f32::from(cell.width).round() as u16,
        cell_height: f32::from(cell.height).round() as u16,
    }
}

/// The colour a program asked for, in the theme. Past the theme's 16 the palette is the
/// fixed one of xterm: a 6x6x6 colour cube, then 24 greys.
fn theme_color(color: Color, colors: &ThemeColors) -> Hsla {
    let level = |step: u8| if step == 0 { 0 } else { 55 + 40 * step as u32 };
    match color {
        Color::Foreground => colors.editor_foreground,
        Color::Background => colors.bottom_dock_background,
        Color::Indexed(index @ 0..16) => colors.terminal_ansi[index as usize],
        Color::Indexed(index @ 16..232) => {
            let index = index - 16;
            let (red, green, blue) = (index / 36, index / 6 % 6, index % 6);
            rgb(level(red) << 16 | level(green) << 8 | level(blue)).into()
        }
        Color::Indexed(index) => rgb((8 + 10 * (index as u32 - 232)) * 0x010101).into(),
        Color::Rgb(red, green, blue) => {
            rgb((red as u32) << 16 | (green as u32) << 8 | blue as u32).into()
        }
    }
}

/// How a cell is painted: its text colour, its background if not the panel's, and its font.
#[derive(Clone, PartialEq)]
struct CellStyle {
    foreground: Hsla,
    background: Option<Hsla>,
    font: Font,
    underline: bool,
    strikethrough: bool,
}

/// `cursor` is whether the cursor is on the cell and, if so, whether the panel has the
/// keyboard: then the cell is a solid block, otherwise a faint one.
fn cell_style(cell: &Cell, cursor: Option<bool>, colors: &ThemeColors) -> CellStyle {
    let mut foreground = theme_color(cell.foreground, colors);
    let mut background =
        (cell.background != Color::Background).then(|| theme_color(cell.background, colors));
    if cell.inverse {
        let behind = background.unwrap_or(colors.bottom_dock_background);
        (foreground, background) = (behind, Some(foreground));
    }
    if cell.dim {
        foreground = foreground.opacity(0.6);
    }
    if cell.selected {
        background = Some(colors.editor_selection);
    }
    match cursor {
        Some(true) => {
            (foreground, background) = (colors.bottom_dock_background, Some(colors.editor_cursor));
        }
        Some(false) => background = Some(colors.editor_cursor.opacity(0.4)),
        None => {}
    }
    let mut font = font(FONT_FAMILY);
    if cell.bold {
        font.weight = FontWeight::BOLD;
    }
    if cell.italic {
        font.style = FontStyle::Italic;
    }
    CellStyle {
        foreground,
        background,
        font,
        underline: cell.underline,
        strikethrough: cell.strikethrough,
    }
}

/// Cells next to each other on a line that are painted alike, as one piece of text.
struct Piece {
    column: usize,
    columns: usize,
    text: String,
    style: CellStyle,
}

/// Cuts a line into pieces. A character that is not ASCII is a piece of its own: its glyph
/// may be wider or narrower than its cells, and must not push its neighbours off theirs.
fn pieces(cells: &[Cell], cursor: Option<(usize, bool)>, colors: &ThemeColors) -> Vec<Piece> {
    let mut pieces: Vec<Piece> = Vec::new();
    let mut alone = false;
    for (column, cell) in cells.iter().enumerate().filter(|(_, cell)| cell.width > 0) {
        let on_cursor = cursor
            .filter(|(at, _)| *at == column)
            .map(|(_, focused)| focused);
        let style = cell_style(cell, on_cursor, colors);
        let character = if cell.hidden { ' ' } else { cell.character };
        let was_alone = std::mem::replace(&mut alone, !character.is_ascii() || on_cursor.is_some());
        let last = pieces
            .last_mut()
            .filter(|last| !alone && !was_alone && last.style == style);
        let piece = match last {
            Some(piece) => piece,
            None => {
                pieces.push(Piece {
                    column,
                    columns: 0,
                    text: String::new(),
                    style,
                });
                pieces.last_mut().expect("just pushed")
            }
        };
        piece.columns += cell.width as usize;
        piece.text.push(character);
        piece.text.extend(&cell.combining);
    }
    pieces
}

fn paint_screen(
    screen: &Screen,
    origin: Point<Pixels>,
    cell: gpui::Size<Pixels>,
    focused: bool,
    colors: &ThemeColors,
    window: &mut Window,
    cx: &mut App,
) {
    for (line, cells) in screen.lines.iter().enumerate() {
        let cursor = screen.cursor.filter(|cursor| cursor.line == line);
        let cursor = cursor.map(|cursor| (cursor.column, focused));
        for piece in pieces(cells, cursor, colors) {
            let at = origin + point(cell.width * piece.column as f32, cell.height * line as f32);
            let style = piece.style;
            if let Some(background) = style.background {
                let area = size(cell.width * piece.columns as f32, cell.height);
                window.paint_quad(fill(Bounds::new(at, area), background));
            }
            if piece.text.trim().is_empty() && !style.underline && !style.strikethrough {
                continue;
            }
            let line_style = |thickness| (thickness, Some(style.foreground));
            let run = TextRun {
                len: piece.text.len(),
                font: style.font,
                color: style.foreground,
                background_color: None,
                underline: style.underline.then(|| {
                    let (thickness, color) = line_style(px(1.0));
                    UnderlineStyle {
                        thickness,
                        color,
                        wavy: false,
                    }
                }),
                strikethrough: style.strikethrough.then(|| {
                    let (thickness, color) = line_style(px(1.0));
                    StrikethroughStyle { thickness, color }
                }),
            };
            let text_system = window.text_system();
            let shaped = text_system.shape_line(piece.text.into(), FONT_SIZE, &[run], None);
            let _ = shaped.paint(at, cell.height, window, cx);
        }
    }
}

impl Render for TerminalPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        // Width of one character, as the editor measures it: the font is monospace.
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&font(FONT_FAMILY));
        let advance = text_system.ch_advance(font_id, FONT_SIZE).ok();
        let cell = size(
            advance
                .filter(|width| *width > px(0.0))
                .unwrap_or(FONT_SIZE * 0.6),
            LINE_HEIGHT,
        );

        let focus_handle = self.focus_handle.clone();
        let focused = focus_handle.is_focused(window);
        let (measured, painted) = (cx.entity(), cx.entity());
        // While dragging, the mouse is followed over the whole window: an element only hears
        // of it while the pointer is over it.
        let dragged = self.dragging.then(|| cx.entity());
        let screen = canvas(
            move |bounds, _, cx| {
                measured.update(cx, |this, cx| {
                    (this.origin, this.cell) = (bounds.origin, cell);
                    this.fit(grid_size(bounds.size, cell), cx);
                });
            },
            move |bounds, _, window, cx| {
                let input = ElementInputHandler::new(bounds, painted.clone());
                window.handle_input(&focus_handle, input, cx);
                // Read here, after the measure: the screen already has this frame's size.
                let screen = painted
                    .read(cx)
                    .session()
                    .terminal
                    .as_ref()
                    .map(Terminal::screen);
                if let Some(screen) = screen {
                    paint_screen(&screen, bounds.origin, cell, focused, &colors, window, cx);
                }
                let Some(dragged) = dragged else { return };
                let released = dragged.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        dragged.update(cx, |this, cx| this.on_drag(event, cx));
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                        released.update(cx, |this, cx| {
                            this.dragging = false;
                            cx.notify();
                        });
                    }
                });
            },
        );

        let session = self.session();
        let ended = session.ended.map(|code| match code {
            Some(code) => format!("The shell has ended (exit code {code})."),
            None => "The shell was ended by a signal.".to_owned(),
        });
        let ended = ended.map(|ended| format!("{ended} Press Enter to start another."));
        let message = ended.or_else(|| session.problem.clone()).map(|message| {
            let message_row = div()
                .flex_none()
                .py_1()
                .text_xs()
                .text_color(colors.text_muted);
            message_row
                .debug_selector(|| "terminal-message".into())
                .child(message)
        });

        let terminal = div()
            .id("terminal-panel")
            .debug_selector(|| "terminal-panel".into())
            .track_focus(&self.focus_handle)
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .p(PADDING)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
            .child(div().flex_1().min_h_0().child(screen.size_full()))
            .children(message);
        div()
            .size_full()
            .flex()
            .child(terminal)
            .child(self.render_list(cx))
    }
}

/// Text from the system's text input goes to the shell as it is. The terminal has no text
/// of its own to tell the system about, so a composition shows only once it is finished.
impl EntityInputHandler for TerminalPanel {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.send(text.as_bytes().to_vec(), cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        _: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        None
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::{Duration, Instant};

    use gpui::{Entity, TestAppContext, VisualTestContext};

    use super::*;

    fn panel<'a>(
        program: &str,
        script: &str,
        cx: &'a mut TestAppContext,
    ) -> (Entity<TerminalPanel>, &'a mut VisualTestContext) {
        cx.update(xm_theme::init);
        let shell = (program.to_owned(), vec!["-c".to_owned(), script.to_owned()]);
        let (panel, cx) =
            cx.add_window_view(|_, cx| TerminalPanel::new(WeakEntity::new_invalid(), shell, cx));
        cx.update(|window, cx| window.focus(&panel.read(cx).focus_handle));
        (panel, cx)
    }

    /// Lets the shell work until the panel is as asked.
    fn wait_for(
        panel: &Entity<TerminalPanel>,
        cx: &mut VisualTestContext,
        wanted: impl Fn(&TerminalPanel) -> bool,
    ) {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            if panel.read_with(cx, |panel, _| wanted(panel)) {
                return;
            }
            let text = panel.read_with(cx, |panel, _| panel.text());
            assert!(
                Instant::now() < end,
                "the panel never got there, it shows:\n{text}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[gpui::test]
    fn keys_text_and_pastes_reach_the_shell_and_its_end_is_told(cx: &mut TestAppContext) {
        let (panel, cx) = panel(
            "/bin/sh",
            "stty size; read a; read b; echo \"<$a|$b>\"; exit 4",
            cx,
        );
        // The shell was started at the size the panel measured, not a default one.
        wait_for(&panel, cx, |panel| panel.text().contains(' '));
        let size = panel.read_with(cx, |panel, _| panel.text());
        assert_ne!(size.lines().next(), Some("24 80"));

        cx.simulate_input("ab");
        cx.simulate_keystrokes("backspace enter");
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("pasted\n".into()));
        cx.simulate_keystrokes("cmd-v");
        wait_for(&panel, cx, |panel| panel.ended().is_some());
        panel.read_with(cx, |panel, _| {
            assert!(panel.text().contains("<a|pasted>"), "{}", panel.text());
            assert_eq!(panel.ended(), Some(Some(4)));
        });
        assert!(cx.debug_bounds("terminal-message").is_some());

        // Typing does nothing now; Enter starts the shell again.
        cx.simulate_input("x");
        cx.simulate_keystrokes("enter");
        wait_for(&panel, cx, |panel| {
            panel.ended().is_none() && !panel.text().is_empty()
        });
        cx.simulate_input("c");
        cx.simulate_keystrokes("enter");
        cx.simulate_input("d");
        cx.simulate_keystrokes("enter");
        wait_for(&panel, cx, |panel| panel.text().contains("<c|d>"));
    }

    #[gpui::test]
    fn terminals_are_opened_switched_and_closed_and_closing_ends_the_shell(
        cx: &mut TestAppContext,
    ) {
        // The first line each shell reads names its terminal; then it says which it is.
        let script = r"read name; printf '\033]0;%s\007' $name; echo $name is $$; cat";
        let (panel, cx) = panel("/bin/sh", script, cx);
        let click = |selector: &'static str, cx: &mut VisualTestContext| {
            let bounds = cx.debug_bounds(selector).expect(selector);
            cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        };
        let name = |name: &str, cx: &mut VisualTestContext| {
            cx.simulate_input(name);
            cx.simulate_keystrokes("enter");
        };
        let state = |cx: &mut VisualTestContext| {
            panel.read_with(cx, |panel, _| (panel.titles(), panel.active()))
        };
        // Until its program names it, a terminal is called as its shell.
        assert_eq!(state(cx), (vec!["sh".to_owned()], 0));
        name("one", cx);
        wait_for(&panel, cx, |panel| panel.text().contains("one is "));
        let pid = panel.read_with(cx, |panel, _| panel.text());
        let pid = pid
            .lines()
            .find_map(|line| line.strip_prefix("one is "))
            .unwrap()
            .to_owned();
        let alive = || {
            let kill = std::process::Command::new("kill")
                .args(["-0", &pid])
                .output();
            kill.expect("kill runs").status.success()
        };

        // The button opens another and shows it; what is typed goes to the one shown.
        click("terminal-new", cx);
        name("two", cx);
        wait_for(&panel, cx, |panel| panel.text().contains("two is "));
        assert_eq!(state(cx), (vec!["one".to_owned(), "two".to_owned()], 1));
        assert!(!panel.read_with(cx, |panel, _| panel.text().contains("one")));

        // A click on a tab shows that terminal, as it was left.
        click("terminal-tab-0", cx);
        assert_eq!(state(cx).1, 0);
        assert!(panel.read_with(cx, |panel, _| panel.text().contains("one is ")));

        // Closing the one shown ends its shell and shows the next.
        assert!(alive());
        click("terminal-close-0", cx);
        assert_eq!(state(cx), (vec!["two".to_owned()], 0));
        assert!(panel.read_with(cx, |panel, _| panel.text().contains("two is ")));
        let end = Instant::now() + Duration::from_secs(10);
        while alive() {
            assert!(
                Instant::now() < end,
                "the closed terminal's shell is still running"
            );
            std::thread::sleep(Duration::from_millis(20));
        }

        // Closing one before the one shown keeps that one shown.
        click("terminal-new", cx);
        click("terminal-new", cx);
        name("four", cx);
        wait_for(&panel, cx, |panel| panel.text().contains("four is "));
        click("terminal-close-1", cx);
        assert_eq!(state(cx), (vec!["two".to_owned(), "four".to_owned()], 1));

        // After the last is closed there is a new one.
        click("terminal-close-0", cx);
        click("terminal-close-0", cx);
        assert_eq!(state(cx), (vec!["sh".to_owned()], 0));
        name("five", cx);
        wait_for(&panel, cx, |panel| panel.text().contains("five is "));
    }

    #[gpui::test]
    fn dragging_selects_text_and_it_is_copied(cx: &mut TestAppContext) {
        let (panel, cx) = panel("/bin/sh", "echo hello world; echo second line; cat", cx);
        wait_for(&panel, cx, |panel| panel.text().contains("second line"));
        // The middle of the left or right half of a cell.
        let place = |line: usize, column: usize, right: bool, cx: &mut VisualTestContext| {
            let (origin, cell) = panel.read_with(cx, |panel, _| (panel.origin, panel.cell));
            let across = column as f32 + if right { 0.75 } else { 0.25 };
            origin + point(cell.width * across, cell.height * (line as f32 + 0.5))
        };
        let copied = |cx: &mut VisualTestContext| {
            cx.simulate_keystrokes("cmd-c");
            cx.read_from_clipboard().and_then(|item| item.text())
        };
        let none = gpui::Modifiers::default();
        cx.write_to_clipboard(ClipboardItem::new_string("before".into()));

        // From the w of world to the d of second, also while the pointer is off the panel.
        let (from, to) = (place(0, 6, false, cx), place(1, 5, true, cx));
        cx.simulate_mouse_down(from, MouseButton::Left, none);
        cx.simulate_mouse_move(point(px(2.0), px(2.0)), MouseButton::Left, none);
        cx.simulate_mouse_move(to, MouseButton::Left, none);
        cx.simulate_mouse_up(to, MouseButton::Left, none);
        assert_eq!(copied(cx).as_deref(), Some("world\nsecond"));
        // Once released, the mouse no longer changes it.
        cx.simulate_mouse_move(from, None, none);
        assert_eq!(copied(cx).as_deref(), Some("world\nsecond"));

        // A double click takes the word, a triple one the line.
        let press = |position, click_count, cx: &mut VisualTestContext| {
            cx.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers: none,
                click_count,
                first_mouse: false,
            });
            cx.simulate_mouse_up(position, MouseButton::Left, none);
        };
        press(place(1, 8, false, cx), 2, cx);
        assert_eq!(copied(cx).as_deref(), Some("line"));
        press(place(0, 2, false, cx), 3, cx);
        assert_eq!(copied(cx).as_deref(), Some("hello world\n"));

        // A plain click selects nothing: there is nothing to copy, and the clipboard stays.
        press(place(0, 2, false, cx), 1, cx);
        assert_eq!(copied(cx).as_deref(), Some("hello world\n"));
        assert!(!panel.read_with(cx, |panel, _| panel.dragging));
    }

    #[gpui::test]
    fn a_shell_that_cannot_start_is_told(cx: &mut TestAppContext) {
        let (panel, cx) = panel("/no/such/shell", "", cx);
        cx.run_until_parked();
        let problem = panel.read_with(cx, |panel, _| panel.session().problem.clone());
        assert!(problem.is_some_and(|problem| problem.starts_with("/no/such/shell could not")));
        assert!(cx.debug_bounds("terminal-message").is_some());
    }

    #[test]
    fn the_grid_is_what_fits_and_never_nothing() {
        let cell = size(px(8.0), px(20.0));
        let grid = grid_size(size(px(805.0), px(219.0)), cell);
        assert_eq!((grid.columns, grid.lines), (100, 10));
        assert_eq!((grid.cell_width, grid.cell_height), (8, 20));
        let grid = grid_size(size(px(0.0), px(-4.0)), cell);
        assert_eq!((grid.columns, grid.lines), (10, 2));
    }

    #[test]
    fn colours_come_from_the_theme_and_the_fixed_palette() {
        let colors = xm_theme::Theme::dark().colors;
        let hex = |color: u32| Hsla::from(rgb(color));
        assert_eq!(
            theme_color(Color::Foreground, &colors),
            colors.editor_foreground
        );
        assert_eq!(
            theme_color(Color::Indexed(1), &colors),
            colors.terminal_ansi[1]
        );
        assert_eq!(
            theme_color(Color::Indexed(15), &colors),
            colors.terminal_ansi[15]
        );
        assert_eq!(theme_color(Color::Indexed(16), &colors), hex(0x000000));
        assert_eq!(theme_color(Color::Indexed(196), &colors), hex(0xff0000));
        assert_eq!(theme_color(Color::Indexed(67), &colors), hex(0x5f87af));
        assert_eq!(theme_color(Color::Indexed(232), &colors), hex(0x080808));
        assert_eq!(theme_color(Color::Indexed(255), &colors), hex(0xeeeeee));
        assert_eq!(theme_color(Color::Rgb(1, 2, 3), &colors), hex(0x010203));
    }

    #[test]
    fn a_line_is_cut_where_its_look_changes_and_around_what_is_not_ascii() {
        let colors = xm_theme::Theme::dark().colors;
        let cell = |character, width| Cell {
            character,
            combining: Vec::new(),
            width,
            foreground: Color::Foreground,
            background: Color::Background,
            bold: false,
            dim: false,
            italic: false,
            underline: false,
            strikethrough: false,
            inverse: false,
            hidden: false,
            selected: false,
        };
        let mut cells = vec![
            cell('a', 1),
            cell('b', 1),
            cell('\u{4e2d}', 2),
            cell(' ', 0),
        ];
        cells.extend([cell('c', 1), cell('d', 1), cell('e', 1)]);
        cells[5].inverse = true;

        let cut = pieces(&cells, Some((6, true)), &colors);
        let texts: Vec<_> = cut
            .iter()
            .map(|piece| (piece.column, piece.columns, &*piece.text))
            .collect();
        assert_eq!(
            texts,
            [
                (0, 2, "ab"),
                (2, 2, "\u{4e2d}"),
                (4, 1, "c"),
                (5, 1, "d"),
                (6, 1, "e")
            ]
        );
        assert_eq!(cut[0].style.background, None);
        // Inverse swaps the colours; the cursor is a block with the text in the panel's colour.
        assert_eq!(cut[3].style.background, Some(colors.editor_foreground));
        assert_eq!(cut[3].style.foreground, colors.bottom_dock_background);
        assert_eq!(cut[4].style.background, Some(colors.editor_cursor));
    }
}
