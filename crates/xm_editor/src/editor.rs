use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use gpui::{
    App, ClipboardItem, Context, DispatchPhase, ElementInputHandler, Entity, EventEmitter,
    FocusHandle, Focusable, HighlightStyle, HitboxBehavior, Hsla, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, ScrollWheelEvent, SharedString, Size, StrikethroughStyle,
    StyledText, Subscription, Task, UnderlineStyle, Window, WindowId, canvas, div, font,
    pattern_slash, point, prelude::*, px, size,
};
use xm_text::{Buffer, HighlightSpan, Movement, Point, Selection, Selections};
use xm_theme::Color;

use crate::actions::{KEY_CONTEXT, handle_actions};
use crate::comparison::Compared;
use crate::decorations::RangeStyle;
use crate::display::{
    column_at, drawn_offset, expand_tabs, line_parts, line_runs, merged_runs, selected_columns,
    stop_at, with_insertions,
};
use crate::document::{Document, DocumentEvent};
use crate::folding::FOLD_COLUMN;
use crate::markers::GutterPlace;
use crate::measure::LineMeasure;
use crate::removed::RemovedRow;
use crate::scroll::{Scroll, ScrollLimits, centring, revealing, visible_rows};
use crate::settings::{EditorOptions, observe_settings};
use crate::suggestion::{Suggested, suggested_in, suggested_style};
use crate::suggestion_places::{Shift, StyledLine};
use crate::wrap::{
    WrapMap, cells_of, cells_of_last_row, columns_of_row, line_breaks_with, row_of_column,
    rows_of_line,
};

/// Empty space kept to the right of the longest line, in characters, so its end is not glued
/// to the edge when scrolled all the way right.
const RIGHT_MARGIN_COLUMNS: usize = 2;

/// Room between the end of a line and a text a feature put after it, and between two such
/// texts, in characters.
pub(crate) const LINE_TEXT_GAP: usize = 3;

/// Width of the bar drawn at the cursor.
const CURSOR_WIDTH: Pixels = px(2.0);

/// The styled runs of each line, by line, as they were last drawn.
#[cfg(test)]
type DrawnStyles =
    std::cell::RefCell<std::collections::HashMap<usize, Vec<(Range<usize>, HighlightStyle)>>>;

/// A stretch of an editor's text to draw a wavy line under. `range` is in buffer offsets
/// (bytes).
#[derive(Clone, Debug, PartialEq)]
pub struct Underline {
    pub range: Range<usize>,
    pub color: Hsla,
}

/// How much of its colour faded text loses.
const FADED: f32 = 0.45;

/// The line through text that is struck through: of the colour of the text.
const THROUGH: StrikethroughStyle = StrikethroughStyle {
    thickness: px(1.0),
    color: None,
};

/// Where an editor is in its text: what is selected (or where the cursor is) and how far the
/// text is scrolled. Taken from one editor with [`Editor::view_position`] and given to
/// another with [`Editor::set_view_position`].
#[derive(Clone, Debug, PartialEq)]
pub struct ViewPosition {
    selections: Selections,
    scroll: Scroll,
}

/// What an editor tells whoever subscribed to it (GPUI's `cx.subscribe`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorEvent {
    /// [`Editor::is_modified`] now answers differently.
    ModifiedChanged,
    /// The text may have changed: something was typed, deleted, undone or redone.
    Edited,
    /// The user wants to know about the place at this offset of the text: the pointer
    /// rested there, or a key asked. Answered with [`Editor::show_hover`].
    HoverRequested(usize),
    /// The user wants to know what could be written at this offset of the text, where
    /// the cursor is. Answered with [`Editor::show_completions`].
    CompletionsRequested(usize),
    /// The user may want to know how the call the cursor is in, at this offset of the
    /// text, can be made. Answered with [`Editor::show_signatures`].
    SignatureHelpRequested(usize),
    /// The user wants to go where the name at this offset of the text is defined: a key
    /// asked with the cursor there, or it was clicked with cmd (ctrl where that is the
    /// custom).
    DefinitionRequested(usize),
    /// The user wants to go to what implements the name at this offset of the text, where
    /// the cursor is.
    ImplementationRequested(usize),
    /// The user wants to go where the type of the name at this offset of the text, where
    /// the cursor is, is defined.
    TypeDefinitionRequested(usize),
    /// The user wants to know where the name at this offset of the text, where the cursor
    /// is, is used.
    ReferencesRequested(usize),
    /// The same, to have them all listed where they stay.
    AllReferencesRequested(usize),
    /// The user wants to know what calls the function named at this offset of the text,
    /// where the cursor is, and what it calls.
    CallHierarchyRequested(usize),
    /// The user wants to know the types the one named at this offset of the text, where
    /// the cursor is, is made from, and those made from it.
    TypeHierarchyRequested(usize),
    /// The user wants to rename the name at this offset of the text, where the cursor is.
    RenameRequested(usize),
    /// The user wants to know what can be done about this range of the text: the
    /// selection, which is empty at the cursor.
    CodeActionsRequested(Range<usize>),
    /// The left button was pressed on this lane and line of the gutter,
    /// with or without a marker there. See `markers.rs`.
    GutterClicked(GutterPlace),
    /// The left button was pressed on the mark of the lines that changed at this place of
    /// [`Document::line_changes`].
    LineChangeClicked(usize),
    /// The right button was pressed there: the user wants the menu of that place.
    GutterMenuRequested(GutterPlace),
    /// The pointer is now on this lane and line of the gutter, or on none.
    GutterHovered(Option<GutterPlace>),
    /// What became of the suggestion that was given as `id` with
    /// [`Editor::show_suggestion`].
    Suggestion {
        id: u64,
        fate: crate::suggestion::SuggestionFate,
    },
    /// The editor had the keyboard and no longer has it: it went elsewhere in the window,
    /// or the window is no longer the one in use.
    FocusLost,
}

/// How far the pointer goes from a press that ended the suggestion before it drags, and how far
/// from it a second click can be.
const DRAG_START: Pixels = px(3.0);
const SECOND_CLICK: Pixels = px(6.0);

/// A press of the button that ended the suggestion: what was pressed is no longer under the
/// pointer. In the window, and how far the text went to the left there.
#[derive(Clone, Copy)]
struct EndingPress {
    at: gpui::Point<Pixels>,
    sideways: Pixels,
}

impl EndingPress {
    fn is_near(&self, position: gpui::Point<Pixels>, distance: Pixels) -> bool {
        let away = position - self.at;
        away.x.abs() < distance && away.y.abs() < distance
    }
}

/// How far the next render scrolls to show the line of the cursor.
#[derive(Clone, Copy)]
enum Reveal {
    /// Just enough, for a cursor that moves from where it was.
    Nearest,
    /// Until it is in the middle, if it is not in view. See [`Editor::jump_to`].
    Middle,
    /// The same, although it is in view: it was put there with a guess of the height.
    MiddleAgain,
}

/// A view showing the text of a document, with line numbers and a cursor.
pub struct Editor {
    /// The text, with its saved state and undo history. Other editors may show it too; every
    /// change to the text is made through it.
    document: Entity<Document>,
    /// The document's text, as a copy this editor reads from: copying a buffer is cheap.
    /// Replaced after every change to the document, by this editor or by another.
    pub(crate) buffer: Buffer,
    /// The version of the document `buffer` was copied from.
    pub(crate) document_version: u64,
    /// Listening to the document; kept because dropping a subscription stops it.
    _document_subscription: Subscription,
    /// What the settings say, in the window this is in. See `settings.rs`.
    pub(crate) options: EditorOptions,
    window: WindowId,
    /// Listening to the settings, and to which project the window shows.
    _options_subscriptions: [Option<Subscription>; 2],
    /// A text field instead of a code editor: one line, no line numbers. See
    /// [`Editor::single_line`].
    pub(crate) single_line: bool,
    /// It is a field of several lines: see [`Editor::text_box`].
    pub(crate) in_box: bool,
    /// It is a part of a page: see [`Editor::show_in_page`].
    in_page: bool,
    /// The user cannot change the text. See [`Editor::set_read_only`].
    pub(crate) read_only: bool,
    /// What the lines have in place of their numbers. See [`Editor::set_line_labels`].
    line_labels: Option<Vec<SharedString>>,
    /// How many characters the longest of those has.
    line_label_width: usize,
    /// Shown, dimmed, while there is no text.
    placeholder: Option<SharedString>,
    /// What to colour, sorted by where each span starts. See [`Editor::set_highlights`].
    highlights: Vec<HighlightSpan>,
    /// What to underline, sorted by where each starts. See [`Editor::set_underlines`].
    underlines: Vec<Underline>,
    /// What to draw faded and what struck through, each sorted by where it starts. See
    /// [`Editor::set_faded`] and [`Editor::set_struck`].
    faded: Vec<Range<usize>>,
    struck: Vec<Range<usize>>,
    /// How each line was styled when last drawn, for tests to look at.
    #[cfg(test)]
    pub(crate) drawn_styles: DrawnStyles,
    /// The rows drawn last with a background of the whole line, from the top.
    #[cfg(test)]
    pub(crate) drawn_backgrounds: std::cell::RefCell<Vec<usize>>,
    /// The lines last drawn with texts put inside them, as drawn, for tests to look at.
    #[cfg(test)]
    pub(crate) drawn_inlaid: std::cell::RefCell<std::collections::HashMap<usize, String>>,
    /// The texts drawn after each visible line when last drawn, for tests to look at.
    #[cfg(test)]
    pub(crate) drawn_line_texts: std::cell::RefCell<std::collections::HashMap<usize, Vec<String>>>,
    /// The popup about the place the pointer rests on. See `hover.rs`.
    pub(crate) hover: crate::hover::Hover,
    /// The view a feature shows under a line. See `line_view.rs`.
    pub(crate) line_view: Option<crate::line_view::LineView>,
    /// What is looked for in the text, once something was. See `find.rs`.
    pub(crate) find: Option<crate::find::FindBar>,
    /// The open question of what could be written at the cursor, with its answers.
    pub(crate) completions: Option<crate::completion::Completions>,
    pub(crate) signature: crate::signature::SignatureHelp,
    /// See [`Editor::set_completion_triggers`].
    pub(crate) completion_triggers: Vec<char>,
    /// What is proposed at the cursor, and how many rows of its own that had when the rows
    /// were last made. See `suggestion.rs`.
    pub(crate) suggestion: Option<crate::suggestion::Suggested>,
    /// The version of the text that writing in this editor made last.
    pub(crate) written_version: Option<u64>,
    pub(crate) suggested_rows: usize,
    /// What is selected: usually one selection, several with multiple cursors. A cursor is
    /// drawn at the head of each; one with nothing selected is just a cursor. The view
    /// follows the primary one, which is what [`Self::selection`] gives.
    pub(crate) selections: Selections,
    /// Text being composed: typed but not final yet, like the accent of a dead key waiting
    /// for its letter, or the syllables an input method is turning into a character. The
    /// next thing typed replaces it. It is in the buffer and drawn underlined.
    pub(crate) marked: Option<Range<usize>>,
    /// The closing brackets and quotes that came with their opening ones and can be typed
    /// over. See `auto_close.rs`.
    pub(crate) auto_closed: crate::auto_close::AutoClosed,
    /// The snippet that is being filled in. See `filling.rs`.
    pub(crate) filling: Option<crate::filling::Filling>,
    /// The name of the file, for the snippets that write it.
    pub(crate) file_name: Option<String>,
    /// The brackets last shown. See `brackets.rs`.
    pub(crate) brackets: crate::brackets::BracketPair,
    /// What is selected, if it is words selected one after another from a cursor. See
    /// `occurrences.rs`.
    pub(crate) selected_words: Option<Selections>,
    /// The rectangle last selected. See `box_select.rs`.
    pub(crate) selected_box: Option<crate::box_select::SelectedBox>,
    /// What makes this editor the one receiving the keyboard. The cursor is only drawn
    /// while it has the focus.
    pub(crate) focus_handle: FocusHandle,
    /// The hidden half of a blink. Always false while the cursor is not blinking.
    cursor_hidden: bool,
    /// The timer that makes the cursor blink, running only while the editor has the focus.
    /// Dropping a task cancels it, so replacing or clearing this field stops the old timer.
    blink_task: Option<Task<()>>,
    /// Listening for the focus arriving and leaving; kept because dropping a subscription
    /// stops it.
    _focus_subscriptions: [Subscription; 2],
    /// Set when the cursor moved: the next render scrolls to show it. Done there because
    /// that is where the size of a character and of the view are known.
    reveal_cursor: Option<Reveal>,
    /// Set by [`Editor::scroll_to_end`]: the next render puts the last line at the bottom.
    reveal_end: bool,
    /// Width of one character, measured by the last render.
    pub(crate) char_width: Pixels,
    pub(crate) scroll: Scroll,
    /// Limits computed by the last render, used when the next wheel event arrives.
    pub(crate) scroll_limits: ScrollLimits,
    /// The lines the last render drew. See [`Editor::visible_lines`].
    visible_lines: Range<usize>,
    /// The rows of the text the last render drew.
    pub(crate) shown_rows: Range<usize>,
    /// Size of the area the text is drawn in, measured while painting. Zero until the first
    /// frame has been painted.
    pub(crate) text_area: Size<Pixels>,
    /// Where the top left corner of that area is in the window, to know which text is under
    /// the mouse.
    pub(crate) text_origin: gpui::Point<Pixels>,
    /// Width of the gutter in the last render: it is to the left of the text area.
    pub(crate) gutter_width: Pixels,
    /// Whose lane, and on which line, the pointer is over in the gutter.
    pub(crate) gutter_hover: Option<GutterPlace>,
    /// The left button went down on the text and has not been released: moving the mouse
    /// selects.
    dragging: bool,
    /// What it selects is a rectangle.
    dragging_box: bool,
    /// How far the text went up under the pointer when what was pressed or dragged ended the
    /// suggestion, whose rows were over it: until another click the pointer is taken to be as
    /// much higher. How many of those rows are still to go, in the next render. And the press
    /// that ended it, until the pointer is dragged away from there.
    pointer_shift: f32,
    rows_to_go: usize,
    /// The row that was dragged from when the suggestion before it ended, and how far to the
    /// left its text went: the pointer is taken to be as much there too.
    pointer_aside: Option<(usize, Pixels)>,
    ending_press: Option<EndingPress>,
    /// The rows of the text, as the last render made them: one for each line, or with word
    /// wrap as many as each line needs. See `wrap.rs`.
    pub(crate) rows: WrapMap,
    /// What `rows` was made for: the version of the text, the width and the tab size.
    pub(crate) rows_key: (u64, Option<usize>, usize),
    /// How many times the rows were made.
    pub(crate) rows_made: u64,
    /// What it shows of how its text differs from another.
    pub(crate) compared: Option<Compared>,
    /// The rows that are left empty are others since the rows were made.
    pub(crate) gaps_changed: bool,
    /// The texts features put inside lines, as the rows count them: for each line that
    /// has some, the byte column each is before and the cells it takes, by column. And
    /// how many times they changed.
    pub(crate) insets: Insets,
    pub(crate) insets_version: u64,
    /// The cells the texts that are always shown after a line take, with their gaps, for
    /// each line that has some: wrapped, they have a row of their own if they do not fit.
    after_cells: BTreeMap<usize, usize>,
    /// The lines whose insets changed since the rows were made, and whether any did:
    /// then the line at the top keeps its place.
    insets_changed: (BTreeSet<usize>, bool),
    /// How many rows the text of each line is, wrapped: for this version of the text,
    /// width and tab size.
    line_rows: (Option<(u64, usize, usize)>, Vec<usize>),
    /// How many lines had their rows worked out, for the tests.
    #[cfg(test)]
    pub(crate) lines_wrapped: usize,
    /// The lines features have put texts above, in order, as the document last said: each
    /// has a row before its own. See [`crate::TextAbove`].
    pub(crate) above_lines: Vec<usize>,
    /// What is folded, and the text those folds are of. See `folding.rs`.
    pub(crate) folds: crate::fold::Folds,
    pub(crate) folds_text: Buffer,
    /// The blocks that can be folded, if they were given. See `folding.rs`.
    pub(crate) given_blocks: Option<Vec<crate::fold::Block>>,
    /// Whether the pointer is over the gutter.
    pub(crate) gutter_pointed: bool,
    /// See `row_moves.rs`.
    pub(crate) row_goals: crate::row_moves::RowGoals,
    /// How many cells wide the rows are while lines are wrapped; `None` while they are not.
    pub(crate) wrap_width: Option<usize>,
    /// What Toggle Word Wrap chose for this editor, in place of what the settings say.
    wrap_override: Option<bool>,
    /// The minimap: what Toggle Minimap chose, where it is, how its band is held, and
    /// its blocks as last worked out. See `minimap.rs`.
    pub(crate) minimap_override: Option<bool>,
    pub(crate) map_bounds: gpui::Bounds<Pixels>,
    pub(crate) map_held: Option<f32>,
    pub(crate) map_blocks: crate::minimap::MapBlocks,
    #[cfg(test)]
    pub(crate) drawn_map_marks: std::cell::RefCell<Vec<(usize, bool)>>,
    /// How many times the colours of the text were given.
    pub(crate) highlights_version: u64,
    /// Where the scroll bar is, how its thumb is held, and whether it shows plainly.
    /// See `scrollbar.rs`.
    pub(crate) bar_track: gpui::Bounds<Pixels>,
    pub(crate) bar_held: Option<f32>,
    pub(crate) bar_shown: Option<gpui::Task<()>>,
    #[cfg(test)]
    pub(crate) drawn_bar: std::cell::RefCell<crate::scrollbar::DrawnBar>,
    /// What Toggle Sticky Scroll chose for this editor. See `sticky.rs`.
    pub(crate) sticky_override: Option<bool>,
    /// The blocks the fixed lines are taken from, and the text they are of.
    pub(crate) sticky_blocks: Option<((u64, bool), Vec<crate::fold::Block>)>,
    #[cfg(test)]
    pub(crate) drawn_sticky: std::cell::RefCell<Vec<crate::sticky::Fixed>>,
    /// The text of each row last drawn, for tests to look at.
    #[cfg(test)]
    pub(crate) drawn_rows: std::cell::RefCell<Vec<String>>,
    /// Width of the widest line drawn so far. Finding the widest line of a large file would
    /// mean measuring all of it, so horizontal scrolling goes as far as the widest line
    /// seen, like VS Code.
    widest_line_seen: Pixels,
}

impl Editor {
    /// An editor with a document of its own.
    pub fn new(buffer: Buffer, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let document = cx.new(|_| Document::new(buffer));
        Self::for_document(document, window, cx)
    }

    /// An editor showing `document`, which other editors may be showing too. What is typed
    /// in one appears in all; each has its own cursor and scroll position.
    pub fn for_document(
        document: Entity<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let buffer = document.read(cx).buffer().clone();
        let document_version = document.read(cx).version();
        let document_subscription = cx.subscribe(&document, Self::on_document_event);
        let focus_handle = cx.focus_handle();
        Self::note_made(&focus_handle, cx);
        let on_focus = cx.on_focus(&focus_handle, window, |editor, window, cx| {
            Self::note_focused(window.window_handle(), cx);
            editor.restart_blink(cx);
        });
        let on_blur = cx.on_blur(&focus_handle, window, |editor, _window, cx| {
            editor.stop_blink(cx);
            cx.emit(EditorEvent::FocusLost);
        });
        let window = window.window_handle().window_id();
        let language = document.read(cx).language().cloned();
        let options = EditorOptions::of_window(window, language.as_deref(), cx);
        document.update(cx, |document, _| {
            document.set_default_indentation(options.indentation, options.indentation_is_set)
        });
        let above_lines = document.read(cx).decorations.lines_above();
        let rows = WrapMap::unwrapped(buffer.line_count(), &[], &above_lines);
        let rows_key = (document_version, None, options.tab_size);
        let mut editor = Self {
            document,
            document_version,
            options,
            window,
            _options_subscriptions: observe_settings(cx, Self::update_options),
            _document_subscription: document_subscription,
            highlights: Vec::new(),
            underlines: Vec::new(),
            faded: Vec::new(),
            struck: Vec::new(),
            #[cfg(test)]
            drawn_styles: Default::default(),
            #[cfg(test)]
            drawn_backgrounds: Default::default(),
            #[cfg(test)]
            drawn_inlaid: Default::default(),
            #[cfg(test)]
            drawn_line_texts: Default::default(),
            hover: crate::hover::Hover::default(),
            line_view: None,
            find: None,
            completions: None,
            signature: crate::signature::SignatureHelp::default(),
            completion_triggers: Vec::new(),
            suggestion: None,
            written_version: None,
            suggested_rows: 0,
            single_line: false,
            in_box: false,
            in_page: false,
            read_only: false,
            line_labels: None,
            line_label_width: 0,
            placeholder: None,
            buffer,
            selections: Selections::default(),
            marked: None,
            auto_closed: Default::default(),
            filling: None,
            file_name: None,
            brackets: Default::default(),
            selected_words: None,
            selected_box: None,
            char_width: px(0.0),
            focus_handle,
            cursor_hidden: false,
            blink_task: None,
            _focus_subscriptions: [on_focus, on_blur],
            reveal_cursor: None,
            reveal_end: false,
            scroll: Scroll::default(),
            scroll_limits: ScrollLimits::default(),
            visible_lines: 0..0,
            shown_rows: 0..0,
            text_area: size(px(0.0), px(0.0)),
            text_origin: point(px(0.0), px(0.0)),
            gutter_width: px(0.0),
            gutter_hover: None,
            dragging: false,
            dragging_box: false,
            pointer_shift: 0.0,
            rows_to_go: 0,
            pointer_aside: None,
            ending_press: None,
            rows,
            rows_key,
            rows_made: 0,
            compared: None,
            gaps_changed: false,
            insets: Insets::new(),
            after_cells: BTreeMap::new(),
            insets_version: 0,
            insets_changed: Default::default(),
            line_rows: Default::default(),
            #[cfg(test)]
            lines_wrapped: 0,
            above_lines,
            row_goals: Default::default(),
            folds: Default::default(),
            folds_text: Buffer::new(),
            given_blocks: None,
            gutter_pointed: false,
            wrap_width: None,
            wrap_override: None,
            minimap_override: None,
            map_bounds: Default::default(),
            map_held: None,
            map_blocks: Default::default(),
            #[cfg(test)]
            drawn_map_marks: Default::default(),
            highlights_version: 0,
            bar_track: Default::default(),
            bar_held: None,
            bar_shown: None,
            #[cfg(test)]
            drawn_bar: Default::default(),
            sticky_override: None,
            sticky_blocks: None,
            #[cfg(test)]
            drawn_sticky: Default::default(),
            #[cfg(test)]
            drawn_rows: Default::default(),
            widest_line_seen: px(0.0),
        };
        editor.follow_insets(cx);
        editor
    }

    /// An empty editor used as a text field: a search box, the query of the command palette.
    ///
    /// It is one line high, has no line numbers and no background of its own, and line
    /// breaks typed or pasted into it become spaces. Everything else is the same editor:
    /// cursor, selection, clipboard, undo, composition. It does not handle up, down, enter
    /// and tab; whoever owns it sees those keys (GPUI's `on_key_down` on an element around
    /// it) and learns about the text with [`EditorEvent::Edited`].
    pub fn single_line(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = Self::new(Buffer::new(), window, cx);
        Self {
            single_line: true,
            options: editor.options.clone().of_field(),
            ..editor
        }
    }

    /// An empty editor used as a field for a text of several lines, as a message. It fills
    /// what it is in, whose size is its owner's to say ([`Editor::rows_drawn`]): it has only
    /// the text, wrapped, with no gutter, no background and nothing over it. What goes with
    /// code, such as the other half of a pair, is not done.
    pub fn text_box(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = Self::new(Buffer::new(), window, cx);
        Self {
            in_box: true,
            wrap_override: Some(true),
            minimap_override: Some(false),
            sticky_override: Some(false),
            options: editor.options.clone().of_box(),
            ..editor
        }
    }

    /// How many rows the text takes as it is now, at the width it was last drawn.
    pub fn rows_drawn(&mut self, window: &Window) -> usize {
        self.update_rows(window);
        self.rows.row_count()
    }

    /// Whether the line of a field is wider than it was last drawn: some of it is not seen.
    pub fn is_line_cut(&self, window: &Window, cx: &App) -> bool {
        let text = self.buffer.line_text(0).unwrap_or_default();
        let width = self.text_area.width;
        let is_drawn = self.single_line && width > px(0.0);
        is_drawn
            && self
                .measure_line(0, &text, self.char_width, window, cx)
                .width()
                > width
    }

    /// It will be drawn this high: known before it is, no line goes out of view for the one
    /// that was typed. Nothing happens before it is drawn once.
    pub fn set_height(&mut self, height: Pixels) {
        if self.text_area.height > px(0.0) {
            self.text_area.height = height;
        }
    }

    /// What the settings say for this editor.
    pub fn options(&self) -> &EditorOptions {
        &self.options
    }

    #[cfg(test)]
    pub(crate) fn cursor_is_hidden(&self) -> bool {
        self.cursor_hidden
    }

    /// Takes what the settings say now. The line at the top of the view stays there.
    fn update_options(&mut self, cx: &mut Context<Self>) {
        let language = self.document.read(cx).language().cloned();
        let mut options = EditorOptions::of_window(self.window, language.as_deref(), cx);
        if self.single_line {
            options = options.of_field();
        } else if self.in_box {
            options = options.of_box();
        }
        if options == self.options {
            return;
        }
        self.scroll.y *= options.line_height / self.options.line_height;
        self.widest_line_seen = px(0.0);
        self.document.update(cx, |document, _| {
            document.set_default_indentation(options.indentation, options.indentation_is_set)
        });
        self.options = options;
        // They are placed by lines of the old height.
        self.hide_hover(cx);
        self.hide_completions(cx);
        self.hide_signature(cx);
        if self.blink_task.is_some() {
            self.restart_blink(cx);
        }
        cx.notify();
    }

    /// Makes this an editor the user reads and cannot write in, or back. Read-only, nothing
    /// done in it changes the text: typing, deleting, pasting, cutting (which only copies),
    /// undo, redo, a completion. Moving, selecting, copying and scrolling work as ever. The
    /// text still changes when its document does: that is how its owner writes it.
    pub fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
    }

    /// Has only the text and the gutter, whatever the settings say: for a small one, as inside
    /// another.
    pub fn show_only_text(&mut self) {
        self.minimap_override = Some(false);
        self.sticky_override = Some(false);
    }

    /// Is drawn from now on as a part of a page that scrolls, with more over and under it: it
    /// has no bar to scroll it. Whoever draws the page says how far down it is.
    pub fn show_in_page(&mut self) {
        self.in_page = true;
        self.show_only_text();
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Gives each line, from the first, what it has in the gutter in place of its number:
    /// for a text whose lines come from others, as what differs between two. A line there is
    /// none for has nothing. `None`: their numbers again. They do not follow the text, so
    /// whoever changes it gives them again.
    pub fn set_line_labels(&mut self, labels: Option<Vec<SharedString>>, cx: &mut Context<Self>) {
        let widths = labels.iter().flatten().map(|label| label.chars().count());
        self.line_label_width = widths.max().unwrap_or_default();
        self.line_labels = labels;
        cx.notify();
    }

    /// What the gutter has next to `line`.
    pub(crate) fn line_label(&self, line: usize) -> SharedString {
        match &self.line_labels {
            Some(labels) => labels.get(line).cloned().unwrap_or_default(),
            None => (line + 1).to_string().into(),
        }
    }

    /// How many characters the longest of what the gutter has next to the lines has.
    fn gutter_characters(&self) -> usize {
        match &self.line_labels {
            Some(_) => self.line_label_width,
            None => {
                let removed = self.compared.as_ref().and_then(|it| it.removed.as_ref());
                let removed = removed.map_or(0, |it| it.line_count());
                self.buffer.line_count().max(removed).to_string().len()
            }
        }
    }

    /// Whether the last line of the text was in view when the editor was last drawn, or it
    /// has not been drawn yet.
    pub fn shows_end(&self) -> bool {
        let height = f32::from(self.text_area.height);
        let end = self.rows.row_count() as f32 * f32::from(self.options.line_height);
        height <= 0.0 || self.scroll.y + height >= end - 1.0
    }

    /// Scrolls until the last line of the text is at the bottom of the view, or as near as
    /// a short text gets. The cursor stays where it is.
    pub fn scroll_to_end(&mut self, cx: &mut Context<Self>) {
        self.reveal_end = true;
        self.reveal_cursor = None;
        cx.notify();
    }

    /// Sets the hint shown while there is no text.
    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>) {
        self.placeholder = Some(placeholder.into());
    }

    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    /// The primary selection: the only one, unless there are several cursors.
    pub fn selection(&self) -> Selection {
        self.selections.primary()
    }

    /// Every selection, in the order of the text.
    pub fn selections(&self) -> &Selections {
        &self.selections
    }

    /// Selects these, the way the user does: the primary cursor is shown and kept on
    /// screen. Positions that do not fit the text are brought to the nearest that do.
    pub fn set_selections(&mut self, selections: Selections, cx: &mut Context<Self>) {
        let selections = self.clipped(&selections);
        self.set_selection(selections, cx);
    }

    /// Selects these as [`Self::set_selections`] does, for a jump to another place of the
    /// text: if the line of the primary cursor is out of view it is shown in the middle, with
    /// what is around it, and not at the nearest edge.
    pub fn jump_to(&mut self, selections: impl Into<Selections>, cx: &mut Context<Self>) {
        self.set_selections(selections.into(), cx);
        self.reveal_cursor = Some(Reveal::Middle);
    }

    /// `selections` with every end at a place of this editor's text where a cursor can be.
    pub(crate) fn clipped(&self, selections: &Selections) -> Selections {
        let clip = |offset| self.buffer.clip_offset(offset);
        selections.map(|selection| Selection::new(clip(selection.anchor()), clip(selection.head())))
    }

    /// Adds a cursor on the line above (or below) every cursor. See
    /// [`Selections::added_above`].
    pub(crate) fn add_cursors(&mut self, above: bool, cx: &mut Context<Self>) {
        let selections = match above {
            true => self.selections.added_above(&self.buffer),
            false => self.selections.added_below(&self.buffer),
        };
        self.set_selection(selections, cx);
    }

    /// Goes back to one cursor: of several selections, only the primary is left.
    pub(crate) fn remove_secondary_cursors(&mut self, cx: &mut Context<Self>) {
        self.stop_filling(cx);
        self.set_selection(self.selection(), cx);
    }

    /// Where this editor is in its text, to put another editor of the same document there.
    pub fn view_position(&self) -> ViewPosition {
        ViewPosition {
            selections: self.selections.clone(),
            scroll: self.scroll,
        }
    }

    /// Goes where another editor was: the same selections, scrolled as far. Nothing is
    /// scrolled to bring the cursor into view; if it was off screen there, it is here too.
    /// A position that does not fit this editor's text is brought to the nearest that does.
    pub fn set_view_position(&mut self, position: ViewPosition, cx: &mut Context<Self>) {
        self.selections = self.clipped(&position.selections);
        // Rendering keeps the scroll within what the text and the window allow.
        self.scroll = position.scroll;
        self.reveal_cursor = None;
        self.marked = None;
        cx.notify();
    }

    /// The lines that were on screen, at least in part, when the editor was last drawn:
    /// none before it is drawn for the first time. An editor in a tab that is not in front
    /// is not drawn, and keeps the lines it had.
    pub fn visible_lines(&self) -> Range<usize> {
        self.visible_lines.clone()
    }

    /// The document this editor shows, to show it in another editor too.
    pub fn document(&self) -> &Entity<Document> {
        &self.document
    }

    /// Whether the text differs from what was opened or last saved. It compares the text,
    /// so typing a character and deleting it again leaves the editor unmodified.
    pub fn is_modified(&self, cx: &App) -> bool {
        self.document.read(cx).is_modified()
    }

    /// Says what the text is, so it is drawn in the theme's syntax colours; text no span
    /// covers keeps the plain colour. The ranges are offsets in the buffer.
    ///
    /// The editor does not move the spans when the text is edited: whoever makes them gives
    /// new ones. Until then the old ones are drawn where they were, and any that no longer
    /// fit the text (past the end, inside a character, overlapping) are cut to fit.
    pub fn highlights(&self) -> &[HighlightSpan] {
        &self.highlights
    }

    /// See [`Self::highlights`]: this replaces them.
    pub fn set_highlights(&mut self, mut spans: Vec<HighlightSpan>, cx: &mut Context<Self>) {
        spans.sort_by_key(|span| span.range.start);
        self.highlights = spans;
        self.highlights_version += 1;
        self.brackets.forget();
        cx.notify();
    }

    /// Stretches of the text drawn with a wavy line under them, as problems in it are
    /// shown. Like [`Self::highlights`] they are kept as given and cut to fit when drawn;
    /// where two overlap, the one that starts first is drawn.
    pub fn underlines(&self) -> &[Underline] {
        &self.underlines
    }

    /// See [`Self::underlines`]: this replaces them.
    pub fn set_underlines(&mut self, mut underlines: Vec<Underline>, cx: &mut Context<Self>) {
        underlines.sort_by_key(|underline| underline.range.start);
        if underlines != self.underlines {
            self.underlines = underlines;
            cx.notify();
        }
    }

    /// Stretches of the text drawn in a weaker colour, as code that is not used is shown.
    /// Kept and cut like [`Self::underlines`], over which they lie.
    pub fn faded(&self) -> &[Range<usize>] {
        &self.faded
    }

    /// See [`Self::faded`]: this replaces them.
    pub fn set_faded(&mut self, mut faded: Vec<Range<usize>>, cx: &mut Context<Self>) {
        faded.sort_by_key(|range| range.start);
        if faded != self.faded {
            self.faded = faded;
            cx.notify();
        }
    }

    /// Stretches of the text drawn with a line through them, as deprecated code is shown.
    /// Kept and cut like [`Self::underlines`], over which they lie.
    pub fn struck(&self) -> &[Range<usize>] {
        &self.struck
    }

    /// See [`Self::struck`]: this replaces them.
    pub fn set_struck(&mut self, mut struck: Vec<Range<usize>>, cx: &mut Context<Self>) {
        struck.sort_by_key(|range| range.start);
        if struck != self.struck {
            self.struck = struck;
            cx.notify();
        }
    }

    /// Takes the current text as the saved one. For whoever writes the buffer to disk.
    pub fn mark_saved(&mut self, cx: &mut Context<Self>) {
        self.document
            .update(cx, |document, cx| document.mark_saved(cx));
    }

    /// Changes the document and takes its new text. The document also tells every editor
    /// showing it, this one included: [`Self::on_document_event`] sees it is up to date.
    pub(crate) fn update_document<R>(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Document, &mut Context<Document>) -> R,
    ) -> R {
        let result = self.document.update(cx, change);
        let document = self.document.read(cx);
        self.buffer = document.buffer().clone();
        self.document_version = document.version();
        self.follow_insets(cx);
        result
    }

    /// Ends the current undo step: what is typed next is another one.
    pub(crate) fn close_undo_group(&mut self, cx: &mut Context<Self>) {
        self.document
            .update(cx, |document, _| document.close_undo_group());
    }

    /// The rows are others: they are made again when next they are needed.
    pub(crate) fn remake_rows(&mut self) {
        self.rows_key.0 = u64::MAX;
    }

    /// Takes from the document which lines have texts above them. If they are others the
    /// rows are too, and are made again when next they are needed.
    fn follow_lines_above(&mut self, cx: &App) {
        let lines = self.document.read(cx).decorations.lines_above();
        if lines != self.above_lines {
            self.above_lines = lines;
            self.remake_rows();
        }
    }

    /// Takes from the document the texts put inside its lines, as the rows count them.
    /// If they are others, the rows of their lines are too, and are made again when next
    /// they are needed.
    pub(crate) fn follow_insets(&mut self, cx: &App) {
        let document = self.document.read(cx);
        let mut insets = Insets::new();
        // A field of one line is not wrapped.
        let inline = document.decorations.all_inline();
        for text in inline.filter(|_| !self.single_line) {
            if let Ok(place) = document.buffer().offset_to_point(text.offset) {
                let of_line: &mut Vec<_> = insets.entry(place.line).or_default();
                of_line.push((place.column, cells_of(&text.text)));
            }
        }
        insets.values_mut().for_each(|of_line| of_line.sort());
        // And the parts of the suggestion around what is after the cursor.
        let others = self.other_parts();
        let without = others.map(|(line, others)| {
            let of_line: &mut Vec<_> = insets.entry(line).or_default();
            let without = of_line.clone();
            let others = others
                .iter()
                .map(|(column, part)| (*column, cells_of(part)));
            of_line.extend(others);
            of_line.sort();
            (line, without)
        });
        if let Some(suggested) = &mut self.suggestion {
            suggested.insets_without = without;
        }
        let mut after = BTreeMap::new();
        for text in document
            .decorations
            .all_after()
            .filter(|_| !self.single_line)
        {
            *after.entry(text.line).or_default() += LINE_TEXT_GAP + cells_of(&text.text);
        }
        if after != self.after_cells {
            self.after_cells = after;
            self.insets_changed.1 = true;
            self.remake_rows();
        }
        if insets == self.insets {
            return;
        }
        let lines = insets.keys().chain(self.insets.keys()).copied();
        let changed: Vec<usize> = lines
            .filter(|line| insets.get(line) != self.insets.get(line))
            .collect();
        self.insets_changed.0.extend(changed);
        self.insets_changed.1 = true;
        self.insets = insets;
        self.insets_version += 1;
        self.remake_rows();
    }

    /// The suggestion is not drawn, as it does not fit: its parts take no room in their line,
    /// until it changes.
    fn leave_out_suggested_insets(&mut self) {
        let suggested = self.suggestion.as_mut();
        if let Some((line, without)) = suggested.and_then(|it| it.insets_without.take()) {
            self.insets.insert(line, without);
            self.insets_changed.0.insert(line);
        }
    }

    /// The texts put inside `line`, as the rows count them.
    pub(crate) fn insets_of(&self, line: usize) -> &[(usize, usize)] {
        self.insets.get(&line).map_or(&[], |insets| insets)
    }

    fn on_document_event(
        &mut self,
        document: Entity<Document>,
        event: &DocumentEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            DocumentEvent::ModifiedChanged => cx.emit(EditorEvent::ModifiedChanged),
            DocumentEvent::MarkersChanged | DocumentEvent::SavedChanged => {}
            DocumentEvent::LanguageChanged => self.update_options(cx),
            DocumentEvent::DecorationsChanged => {
                self.follow_lines_above(cx);
                self.follow_insets(cx);
                cx.notify();
            }
            DocumentEvent::Changed(change) => {
                self.follow_lines_above(cx);
                if let Some(compared) = &mut self.compared {
                    compared.follow(change.as_deref());
                    self.rows_key.0 = u64::MAX;
                }
                let document = document.read(cx);
                self.follow_folds(change.as_deref(), document.buffer());
                if document.version() == self.document_version {
                    // This editor made the change, and has its text already.
                    return;
                }
                // Another editor did: take the text, and keep the selections on the same
                // text as far as possible.
                self.buffer = document.buffer().clone();
                self.document_version = document.version();
                let moved = |offset: usize| {
                    let changes = change.iter().flatten();
                    let offset = changes.fold(offset, |offset, change| change.moved(offset));
                    self.buffer.clip_offset(offset)
                };
                let moved = |selection: Selection| {
                    Selection::new(moved(selection.anchor()), moved(selection.head()))
                };
                self.selections = self.selections.map(moved);
                self.filling = None;
                self.marked = None;
                self.hide_hover(cx);
                self.hide_completions(cx);
                self.hide_signature(cx);
                self.settle_suggestion(cx);
                cx.emit(EditorEvent::Edited);
            }
        }
        cx.notify();
    }

    /// Moves every cursor and makes sure the primary is on screen afterwards, even if it did
    /// not move (pressing an arrow key brings back a cursor that was scrolled away).
    /// Cursors that end up in the same place become one.
    pub(crate) fn move_cursor(&mut self, movement: Movement, cx: &mut Context<Self>) {
        if let Some(by_rows) = self.by_rows(movement) {
            return self.move_rows(by_rows, false, cx);
        }
        let moved = self.selections.moved(movement, &self.buffer);
        self.set_selection(self.over_folds(moved, movement), cx);
    }

    /// Changes the selection the way the user does: the cursor is shown and kept on screen.
    /// Given one selection, it is the only one afterwards.
    pub(crate) fn set_selection(
        &mut self,
        selections: impl Into<Selections>,
        cx: &mut Context<Self>,
    ) {
        self.selections = selections.into();
        self.auto_closed.keep_around(&self.selections);
        self.keep_filling();
        // What is typed after moving is another undo step.
        self.close_undo_group(cx);
        self.show_cursor(cx);
    }

    /// After the cursor went somewhere: scroll to it and show it solid.
    pub(crate) fn show_cursor(&mut self, cx: &mut Context<Self>) {
        // Moving away ends a composition; what was composed so far stays as typed.
        self.marked = None;
        self.reveal_cursor = Some(Reveal::Nearest);
        self.hide_hover(cx);
        self.completions_after_cursor(cx);
        self.signature_after_cursor(cx);
        self.settle_suggestion(cx);
        self.restart_blink(cx);
    }

    /// Where the positions of `line`, whose text is `text`, are drawn across: its own
    /// characters and the texts features put inside it (see `decorations`).
    pub(crate) fn measure_line<'a>(
        &'a self,
        line: usize,
        text: &'a str,
        char_width: Pixels,
        window: &Window,
        cx: &App,
    ) -> LineMeasure<'a> {
        let document = self.document.read(cx);
        measure_line(
            &self.buffer,
            document,
            (line, text),
            char_width,
            &self.options,
            self.suggestion.as_ref(),
            window,
        )
    }

    /// The same as if there was no suggestion.
    pub(crate) fn measure_without_suggestion<'a>(
        &self,
        line: usize,
        text: &'a str,
        window: &Window,
        cx: &App,
    ) -> LineMeasure<'a> {
        let document = self.document.read(cx);
        let (buffer, options) = (&self.buffer, &self.options);
        let line = (line, text);
        measure_line(
            buffer,
            document,
            line,
            self.char_width,
            options,
            None,
            window,
        )
    }

    /// Whether long lines go on in the rows below: what the settings say, or what Toggle
    /// Word Wrap chose for this editor. Never in a text field.
    pub fn wraps(&self) -> bool {
        !self.single_line && self.wrap_override.unwrap_or(self.options.word_wrap)
    }

    /// Wraps the long lines of this editor, or no longer, whatever the settings say.
    pub fn toggle_word_wrap(&mut self, cx: &mut Context<Self>) {
        self.wrap_override = Some(!self.wraps());
        self.hide_hover(cx);
        self.hide_completions(cx);
        cx.notify();
    }

    /// The rows of the text as it is now, wrapped at `wrap_width` cells if at any, with
    /// none for the lines that are folded away.
    ///
    /// The rows of each line are kept: when only the texts put inside lines changed, those
    /// of their lines alone are worked out again, and the line at the top of the editor
    /// stays where it is, whatever happened to the rows above it.
    pub(crate) fn make_rows(&mut self, wrap_width: Option<usize>) -> WrapMap {
        let mut suggested = self.draw_suggestion(wrap_width);
        if suggested.is_none() {
            self.leave_out_suggested_insets();
        }
        let hidden = self.folds.hidden();
        // A field of one line is that line and nothing else.
        let above: &[usize] = match self.single_line {
            true => &[],
            false => &self.above_lines,
        };
        let tab_size = self.options.tab_size;
        let (changed, any_changed) = std::mem::take(&mut self.insets_changed);
        let lines = self.buffer.line_count();
        let rows = match wrap_width {
            Some(width) => {
                let key = Some((self.document_version, width, tab_size));
                let insets = |line: usize| self.insets.get(&line).map_or(&[][..], |of| of);
                // What is after a line has a row of its own if the line's last has no
                // room for it.
                let no_room = |line: usize, after: usize| {
                    let text = self.buffer.line_text(line).unwrap_or_default();
                    let insets = self.insets_without_suggestion(line);
                    let breaks = line_breaks_with(&text, width, tab_size, insets);
                    cells_of_last_row(&text, &breaks, tab_size, insets) + after > width
                };
                // In the line of the suggestion, the room is that beside it.
                let of_suggested = suggested.as_mut().and_then(|drawn| {
                    let after = *self.after_cells.get(&drawn.line)?;
                    drawn.without += usize::from(no_room(drawn.line, after));
                    Some((drawn.line, drawn.last_row + after > width))
                });
                let no_room = |line: usize, after: usize| match of_suggested {
                    Some((of, no_room)) if of == line => no_room,
                    _ => no_room(line, after),
                };
                let below = self.after_cells.iter();
                let below =
                    below.filter(|(line, after)| **line < lines && no_room(**line, **after));
                let below: Vec<usize> = below.map(|(line, _)| *line).collect();
                let rows = |line| rows_of_line(&self.buffer, line, width, tab_size, insets(line));
                let (kept, line_rows) = &mut self.line_rows;
                let again: Vec<usize> = match *kept == key && line_rows.len() == lines {
                    true => changed.into_iter().filter(|line| *line < lines).collect(),
                    false => {
                        *line_rows = vec![1; lines];
                        (0..lines).collect()
                    }
                };
                #[cfg(test)]
                {
                    self.lines_wrapped += again.len();
                }
                again
                    .into_iter()
                    .for_each(|line| line_rows[line] = rows(line));
                *kept = key;
                WrapMap::of_rows(line_rows.iter().copied(), &hidden, above, &below)
            }
            None => WrapMap::unwrapped(lines, &hidden, above),
        };
        let rows = rows.with_cuts(self.folds.rows_of_cuts(lines));
        let rows = match &mut self.compared {
            Some(compared) => {
                if let Some(removed) = &mut compared.removed {
                    removed.wrap(wrap_width, tab_size);
                }
                let (gaps, tail) = compared.gaps(&self.buffer);
                rows.with_gaps(&gaps, tail)
            }
            None => rows,
        };
        let rows = self.rows_with_suggestion(rows, suggested);
        let gaps_changed = std::mem::take(&mut self.gaps_changed);
        // What is before the first line is in view with it.
        let gaps_changed = gaps_changed && self.scroll.y > 0.0;
        let moves = any_changed && wrap_width.is_some() || gaps_changed;
        if moves && wrap_width == self.wrap_width {
            let line_height = f32::from(self.options.line_height);
            let row = (self.scroll.y / line_height) as usize;
            // With the row of a cut at the top, what is shown of the cut comes after that.
            // And with one of a suggestion, what is after its line.
            let top = match (self.rows.cut_at(row), self.rows.inserted_at(row)) {
                (Some(_), _) => self.rows.line_before(row),
                (_, Some(_)) => self.rows.line_at(row).0 + 1,
                _ => self.rows.line_at(row).0,
            };
            let moved = rows.first_row(top) as f32 - self.rows.first_row(top) as f32;
            self.scroll.y = (self.scroll.y + moved * line_height).max(0.0);
        }
        self.rows_made += 1;
        rows
    }

    /// The byte columns at which `line`, which has this text, goes on in a new row: none
    /// while lines are not wrapped.
    pub(crate) fn breaks_of(&self, line: usize, text: &str) -> Vec<usize> {
        let insets = self.insets_of(line);
        match self.wrap_width {
            Some(width) => line_breaks_with(text, width, self.options.tab_size, insets),
            None => Vec::new(),
        }
    }

    /// The row of the text the position at byte `column` of `line` is drawn in, and how
    /// far across that row. `text` is the line's and `measure` its measure.
    pub(crate) fn row_place(
        &self,
        line: usize,
        column: usize,
        text: &str,
        measure: &LineMeasure,
    ) -> (usize, Pixels) {
        if self.rest_from(line).is_some_and(|from| column > from) {
            return self.char_place(line, column, text, measure);
        }
        let wrap = (&self.rows, self.wrap_width, self.options.tab_size);
        row_place(wrap, self.insets_of(line), line, column, text, measure)
    }

    /// [`Self::row_place`] of the character at byte `column`, which at the cursor is after the
    /// suggestion.
    pub(crate) fn char_place(
        &self,
        line: usize,
        column: usize,
        text: &str,
        measure: &LineMeasure,
    ) -> (usize, Pixels) {
        let spans = self.row_spans(line, column..column + 1, text, measure);
        spans.first().map_or((0, px(0.0)), |(row, x, _)| (*row, *x))
    }

    /// The stretches of rows that the byte columns `columns` of `line` are drawn over, in
    /// order: for each, the row of the text, and from where to where across it. No columns
    /// are one stretch with no width, where they would be.
    pub(crate) fn row_spans(
        &self,
        line: usize,
        columns: Range<usize>,
        text: &str,
        measure: &LineMeasure,
    ) -> Vec<(usize, Pixels, Pixels)> {
        let first = self.rows.first_row(line);
        let breaks = match self.rows.rows_of(line) > 1 {
            true => self.breaks_of(line, text),
            false => Vec::new(),
        };
        let Some((rest, of_rest)) = self.rest_of(line).zip(measure.rest()) else {
            return spans_of_rows(first, &breaks, text.len(), columns, measure);
        };
        // What is after the cursor is at the end of the suggestion.
        let from = measure.end();
        let mut spans = Vec::new();
        if columns.start < from || columns.end <= from {
            let before = columns.start..columns.end.min(from);
            spans = spans_of_rows(first, &breaks, from, before, measure);
        }
        if columns.end > from {
            let after = rest.column(columns.start.max(from))..rest.column(columns.end);
            let (first, len) = (self.first_row_of_rest(), rest.text.len());
            spans.extend(spans_of_rows(first, &rest.breaks, len, after, of_rest));
        }
        spans
    }

    /// How far below the first row drawn the row `row` of the text is drawn: `None` if it
    /// is not one of those the last render drew.
    pub(crate) fn row_top(&self, row: usize) -> Option<Pixels> {
        let below = row.checked_sub(self.shown_rows.start)?;
        let shown = self.shown_rows.contains(&row);
        shown.then(|| self.options.line_height * below as f32)
    }

    /// The row of the text at a point of the window, the nearest if there is none, and how
    /// far across it the point is, which can be past its end.
    pub(crate) fn row_at(&self, position: gpui::Point<Pixels>) -> (usize, f32) {
        let x = f32::from(position.x - self.text_origin.x) + self.scroll.x;
        let y = f32::from(position.y - self.text_origin.y) + self.scroll.y;
        let row = (y / f32::from(self.options.line_height)).max(0.0) as usize;
        (row.min(self.rows.row_count() - 1), x)
    }

    /// The position in the text at a point of the window. `nearest` picks the closest
    /// place a cursor can be, which is what a click wants; without it the result is the
    /// start of the character under the point, to know which word was double-clicked.
    /// Points outside the text give the nearest line and end of line.
    pub(crate) fn offset_at(
        &self,
        position: gpui::Point<Pixels>,
        nearest: bool,
        window: &Window,
        cx: &App,
    ) -> usize {
        let (row, x) = self.row_at(position);
        let (line, of_line) = self.rows.line_at(row);
        // The rows are those last drawn: the text may be shorter by now.
        let line = line.min(self.buffer.line_count() - 1);
        if self.rows.inserted_at(row).is_some() || self.rest_in_row(row).is_some() {
            let start = self.buffer.point_to_offset(Point::new(line, 0));
            let column = self.column_on_rest(row, x, nearest, window, cx);
            // The suggestion goes on from the cursor.
            return match (column, start) {
                (Some(column), Ok(start)) => self.buffer.clip_offset(start + column),
                _ => self.selection().head(),
            };
        }
        // What is after the cursor is not in this row, if it is after the suggestion.
        let up_to_cursor = |offset: usize| match self.rest_of(line) {
            Some(_) => {
                let start = self.buffer.point_to_offset(Point::new(line, 0));
                offset.min(start.unwrap_or(0) + self.rest_from(line).unwrap_or(0))
            }
            None => offset,
        };
        if self.rows.rows_of(line) == 1 {
            return up_to_cursor(self.offset_on_line(line, x, nearest, window, cx));
        }
        let text = self.buffer.line_text(line).unwrap_or_default();
        let breaks = self.breaks_of(line, &text);
        let columns = columns_of_row(&breaks, text.len(), of_line);
        let measure = self.measure_line(line, &text, self.char_width, window, cx);
        let x = x + f32::from(measure.x(columns.start));
        let offset = self.offset_on_line(line, x, nearest, window, cx);
        // A place of this row: the end of a row that is not the line's last is where the
        // next begins, so the last place of such a row is before its last character.
        let end = match of_line >= breaks.len() {
            true => columns.end,
            false => text.floor_char_boundary(columns.end.saturating_sub(1)),
        };
        let start = self.buffer.point_to_offset(Point::new(line, 0));
        let start = start.unwrap_or(0);
        up_to_cursor(offset.clamp(start + columns.start, start + end.max(columns.start)))
    }

    /// The line at a point of the window, the nearest if there is none, and how far across
    /// its row the point is, which can be past the end of the line.
    pub(crate) fn place_at(&self, position: gpui::Point<Pixels>) -> (usize, f32) {
        let (row, x) = self.row_at(position);
        let (line, _) = self.rows.line_at(row);
        (line.min(self.buffer.line_count() - 1), x)
    }

    /// The position in the text `x` across the row of `line`. See [`Self::offset_at`].
    pub(crate) fn offset_on_line(
        &self,
        line: usize,
        x: f32,
        nearest: bool,
        window: &Window,
        cx: &App,
    ) -> usize {
        let line_text = self.buffer.line_text(line).unwrap_or_default();
        let line_start = self.buffer.point_to_offset(Point::new(line, 0));
        let line_start = line_start.unwrap_or(0);
        // Texts put inside the line take room that is not the text's: a point on one is
        // where it starts.
        let measure = self.measure_line(line, &line_text, self.char_width, window, cx);
        let x = f32::from(measure.without_insets(px(x)));
        let column = self.column_across((&line_text, 0, line_start), x, nearest, &measure);
        self.buffer.clip_offset(line_start + column)
    }

    /// The byte column of `text` that is `x` across it, without what is put in it. From its
    /// column `from` on it is what the text of the document has at `start`.
    pub(crate) fn column_across(
        &self,
        (text, from, start): (&str, usize, usize),
        x: f32,
        nearest: bool,
        measure: &LineMeasure,
    ) -> usize {
        if text.is_ascii() {
            // Every character is one cell (a tab, a few): the place is a matter of counting.
            let cells = x / f32::from(self.char_width).max(1.0);
            let cells = if nearest { cells } else { cells.floor() };
            return column_at(text, cells, self.options.tab_size);
        }
        // Characters of any width: look at where each place a cursor can be is drawn.
        let mut stops = Vec::new();
        let mut column = from;
        loop {
            stops.push((column, f32::from(measure.text_x(column))));
            if column >= text.len() {
                break;
            }
            let next = self.buffer.next_offset(start + column - from) - start + from;
            column = next.clamp(column + 1, text.len());
        }
        stop_at(&stops, x, nearest)
    }

    /// A press of the left button on the text: one click places the cursor (with shift, it
    /// extends the selection up to there), two select a word, three a line. With alt, in a
    /// code editor, one click adds a cursor and leaves the others; with cmd (ctrl where
    /// that is the custom) it asks for the definition of what is there. With shift and alt,
    /// it selects the rectangle from the cursor to there (see `box_select.rs`).
    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = event.position;
        let mut event = event.clone();
        let first = self.ending_press.take();
        match first.filter(|it| event.click_count > 1 && it.is_near(at, SECOND_CLICK)) {
            // The second click is on what the first was, wherever that is by now.
            Some(first) => {
                event.position -= point(first.sideways, px(self.pointer_shift));
                self.ending_press = Some(first);
            }
            None => (self.pointer_shift, self.pointer_aside) = (0.0, None),
        }
        let shift = self.shift_at(event.position, window, cx);
        self.press(&event, window, cx);
        if self.note_shift(shift) {
            let sideways = shift.map_or(px(0.0), |it| it.sideways);
            self.ending_press = Some(EndingPress { at, sideways });
        }
    }

    /// `shift` is what [`Self::shift_at`] said before something was done with the mouse. Whether
    /// that ended the suggestion.
    fn note_shift(&mut self, shift: Option<Shift>) -> bool {
        let Some(shift) = shift else {
            return false;
        };
        let ended = !self.has_suggestion();
        self.rows_to_go = if ended { shift.rows } else { 0 };
        if ended && shift.rows > 0 {
            self.pointer_aside = Some((shift.to_row, shift.sideways));
        }
        ended
    }

    /// [`Self::on_mouse_down`], at the place of the text that is meant.
    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.click_count == 1 && self.click_drawn_text(event.position, window, cx) {
            return;
        }
        let modifiers = event.modifiers;
        let rectangle = modifiers.shift && modifiers.alt && !modifiers.secondary();
        self.dragging_box = event.click_count == 1 && rectangle && !self.single_line;
        if self.dragging_box {
            self.dragging = true;
            self.select_box_to(event.position, window, cx);
            return;
        }
        let selection = match event.click_count {
            1 => {
                let offset = self.offset_at(event.position, true, window, cx);
                if event.modifiers.shift {
                    Selection::new(self.selection().anchor(), offset)
                } else {
                    Selection::cursor(offset)
                }
            }
            2 => Selection::word_at(
                self.offset_at(event.position, false, window, cx),
                &self.buffer,
            ),
            _ => Selection::line_at(
                self.offset_at(event.position, false, window, cx),
                &self.buffer,
            ),
        };
        // Only a single click starts a drag, so a shaky double click keeps its word.
        self.dragging = event.click_count == 1;
        if event.click_count == 1 && event.modifiers.alt && !self.single_line {
            let mut selections = self.selections.clone();
            selections.add(selection);
            self.set_selection(selections, cx);
        } else {
            self.set_selection(selection, cx);
        }
        if event.click_count == 1 && event.modifiers.secondary() && !self.single_line {
            // Taken somewhere else, the release of the button may never be seen.
            self.dragging = false;
            self.ask_definition(cx);
        }
    }

    /// Asks where the name at the cursor is defined.
    pub(crate) fn ask_definition(&mut self, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::DefinitionRequested(self.selection().head()));
    }

    /// Asks what implements the name at the cursor.
    pub(crate) fn ask_implementation(&mut self, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::ImplementationRequested(
            self.selection().head(),
        ));
    }

    /// Asks where the type of the name at the cursor is defined.
    pub(crate) fn ask_type_definition(&mut self, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::TypeDefinitionRequested(
            self.selection().head(),
        ));
    }

    /// Asks where the name at the cursor is used.
    pub(crate) fn ask_references(&mut self, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::ReferencesRequested(self.selection().head()));
    }

    /// Asks what calls the function named at the cursor, and what it calls.
    pub(crate) fn ask_call_hierarchy(&mut self, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::CallHierarchyRequested(self.selection().head()));
    }

    /// Asks what types the one named at the cursor is made from, and which are made from it.
    pub(crate) fn ask_type_hierarchy(&mut self, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::TypeHierarchyRequested(self.selection().head()));
    }

    /// Asks for the list of all the places the name at the cursor is used.
    pub(crate) fn ask_all_references(&mut self, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::AllReferencesRequested(self.selection().head()));
    }

    /// Asks to rename the name at the cursor.
    pub(crate) fn ask_rename(&mut self, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::RenameRequested(self.selection().head()));
    }

    /// Asks what can be done about the selection, or at the cursor.
    pub(crate) fn ask_code_actions(&mut self, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::CodeActionsRequested(self.selection().range()));
    }

    /// The mouse moved, anywhere in the window, while a drag was going on.
    fn on_drag(&mut self, event: &MouseMoveEvent, window: &Window, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            // The button was released where we could not see it, outside the window.
            self.dragging = false;
            return;
        }
        let mut position = event.position;
        // The text has moved, and not the pointer: that is not a drag yet.
        let press = self.ending_press.take();
        if press.is_some_and(|press| press.is_near(position, DRAG_START)) {
            self.ending_press = press;
            return;
        }
        let top = self.text_origin.y;
        if (top..top + self.text_area.height).contains(&position.y) {
            // Within the editor it does not scroll.
            position.y = (position.y - px(self.pointer_shift)).max(top);
            let row = self.row_at(position).0;
            if let Some((_, aside)) = self.pointer_aside.filter(|(of, _)| *of == row) {
                position.x -= aside;
            }
        } else {
            // Past an edge it does, and what is under the pointer is something else.
            (self.pointer_shift, self.pointer_aside) = (0.0, None);
        }
        let shift = self.shift_at(position, window, cx);
        self.drag_to(position, window, cx);
        self.note_shift(shift);
    }

    fn drag_to(&mut self, position: gpui::Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        if self.dragging_box {
            self.select_box_to(position, window, cx);
            return;
        }
        let head = self.offset_at(position, true, window, cx);
        if head != self.selection().head() {
            // The selection being dragged is the primary; any other stays.
            let dragged = Selection::new(self.selection().anchor(), head);
            self.set_selection(self.selections.with_primary(dragged), cx);
        }
    }

    /// Moves the cursor like [`Self::move_cursor`], selecting what it passes over.
    pub(crate) fn select(&mut self, movement: Movement, cx: &mut Context<Self>) {
        if let Some(by_rows) = self.by_rows(movement) {
            return self.move_rows(by_rows, true, cx);
        }
        let moved = self.selections.extended(movement, &self.buffer);
        self.set_selection(self.over_folds(moved, movement), cx);
    }

    /// Selects the whole text, with the cursor at the end. The view does not scroll there.
    pub(crate) fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selections = Selection::new(0, self.buffer.len()).into();
        self.close_undo_group(cx);
        self.marked = None;
        self.restart_blink(cx);
    }

    /// Replaces the text in `range` with `text` and leaves the cursor after it.
    ///
    /// With several cursors the same is done at each: `range` is taken as said of the
    /// primary, and every other selection gets the range that is at the same place from
    /// its own cursor. That is what typing needs (the range is the selection itself) and
    /// what the system asks while composing (the range is the few characters before the
    /// cursor that the next key replaces).
    pub(crate) fn replace(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let primary = self.selection();
        let ranges = self.selections.iter().map(|selection| {
            if range == primary.range() {
                return selection.range();
            }
            // As far before and after this head as `range` is from the primary's.
            let from = |offset: usize| (selection.head() + offset).saturating_sub(primary.head());
            from(range.start)..from(range.end)
        });
        let edits = ranges.map(|range| (range, text)).collect();
        self.replace_each(edits, cx);
        self.completions_after_typing(text, cx);
        self.signature_after_typing(text, cx);
    }

    /// Makes these replacements, given in the order of the text, as one undo step, and
    /// leaves a cursor after each. Every change to the text goes through here, and none is
    /// made in a read-only editor.
    pub(crate) fn replace_each(
        &mut self,
        edits: Vec<(Range<usize>, &str)>,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        // A text field stays one line whatever is pasted into it.
        let single_line = self.single_line;
        let one_line = |(_, text): &(Range<usize>, &str)| -> String {
            match single_line {
                true => text.replace(['\n', '\r'], " "),
                false => text.to_string(),
            }
        };
        let texts: Vec<String> = edits.iter().map(one_line).collect();
        // Ranges that fit the text and do not overlap: two that do become one, replaced
        // once (two cursors on a line that is cut, cut it once).
        let mut fitted: Vec<(Range<usize>, &str)> = Vec::with_capacity(edits.len());
        for ((range, _), text) in edits.iter().zip(&texts) {
            let start = self.buffer.clip_offset(range.start);
            let end = self.buffer.clip_offset(range.end).max(start);
            match fitted.last_mut() {
                Some((last, _)) if start < last.end => last.end = last.end.max(end),
                _ => fitted.push((start..end, text)),
            }
        }
        let selections = self.selections.clone();
        let version = self.document_version;
        let before = self.buffer.clone();
        let after = self.update_document(cx, |document, cx| {
            document.edit_all(&fitted, selections, cx)
        });
        self.auto_closed
            .follow(&fitted, version, self.document_version);
        self.fill_with(&fitted, version);
        self.suggestion_after_edits(&before, &fitted, cx);
        self.written_version = Some(self.document_version);
        if let Some(after) = after {
            self.selections = after;
        }
        cx.emit(EditorEvent::Edited);
        self.show_cursor(cx);
    }

    /// Takes back the last undo step and puts the selections back as they were before it.
    pub fn undo(&mut self, cx: &mut Context<Self>) {
        self.travel(Document::undo, cx);
    }

    /// Makes again the step that was last undone.
    pub fn redo(&mut self, cx: &mut Context<Self>) {
        self.travel(Document::redo, cx);
    }

    /// One step back or forward in the history.
    fn travel(
        &mut self,
        step: fn(&mut Document, &mut Context<Document>) -> Option<Selections>,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        if let Some(selections) = self.update_document(cx, step) {
            self.selections = self.clipped(&selections);
        }
        self.filling = None;
        cx.emit(EditorEvent::Edited);
        self.show_cursor(cx);
    }

    /// What copy and cut take: every selection or, where nothing is selected, the whole
    /// line the cursor is on with its line ending. A line with two cursors is taken once.
    fn clipboard_ranges(&self) -> Vec<Range<usize>> {
        let mut ranges: Vec<Range<usize>> = Vec::with_capacity(self.selections.len());
        for selection in self.selections.iter() {
            let range = match selection.is_empty() {
                true => Selection::line_at(selection.head(), &self.buffer).range(),
                false => selection.range(),
            };
            match ranges.last_mut() {
                Some(last) if range.start < last.end => last.end = last.end.max(range.end),
                _ => ranges.push(range),
            }
        }
        ranges
    }

    /// Puts the selections, or the cursors' lines, on the system clipboard: one after the
    /// other, each on a line of its own.
    pub(crate) fn copy(&mut self, cx: &mut Context<Self>) {
        let mut text = String::new();
        for range in self.clipboard_ranges() {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&self.buffer.text_in_range(range));
        }
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Copies, then deletes what was copied. Always an undo step of its own.
    pub(crate) fn cut(&mut self, cx: &mut Context<Self>) {
        self.copy(cx);
        self.close_undo_group(cx);
        let ranges = self.clipboard_ranges();
        self.replace_each(ranges.into_iter().map(|range| (range, "")).collect(), cx);
        self.close_undo_group(cx);
    }

    /// Types the text on the system clipboard: see [`Editor::replace_selection`].
    pub(crate) fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            // A field has one kind of line break, whatever file the text is from.
            let text = match self.in_box {
                true => text.replace("\r\n", "\n").replace('\r', "\n"),
                false => text,
            };
            self.replace_selection(&text, cx);
        }
    }

    /// What is selected, each selection on a line of its own. `None` if nothing is.
    pub fn selected_text(&self) -> Option<String> {
        let selected = self.selections.iter().filter(|it| !it.is_empty());
        let texts = selected.map(|it| self.buffer.text_in_range(it.range()));
        let texts: Vec<String> = texts.collect();
        (!texts.is_empty()).then(|| texts.join("\n"))
    }

    /// Types `text` in place of what is selected, as an undo step of its own. With several
    /// cursors and as many lines in the text, each cursor gets its line: what was copied
    /// from several cursors goes back to several cursors.
    pub fn replace_selection(&mut self, text: &str, cx: &mut Context<Self>) {
        self.close_undo_group(cx);
        let cursors = self.selections.len();
        if cursors > 1 && text.lines().count() == cursors {
            let ranges = self.selections.iter().map(|selection| selection.range());
            self.replace_each(ranges.zip(text.lines()).collect(), cx);
        } else {
            self.insert(text, cx);
        }
        self.close_undo_group(cx);
    }

    /// Types `text` at every cursor, in place of what is selected.
    pub(crate) fn insert(&mut self, text: &str, cx: &mut Context<Self>) {
        let ranges = self.selections.iter().map(|selection| selection.range());
        self.replace_each(ranges.map(|range| (range, text)).collect(), cx);
    }

    /// Deletes what is selected. Where nothing is selected, deletes from the cursor to where
    /// `movement` would take it: `Left` is backspace, which takes both brackets or quotes of
    /// an empty pair, and `Right` is delete. At the edge of the
    /// buffer there is nothing to delete.
    pub(crate) fn delete(&mut self, movement: Movement, cx: &mut Context<Self>) {
        let range = |selection: Selection| match selection.is_empty() {
            true if matches!(movement, Movement::Left) => self
                .empty_pair(selection.head())
                .unwrap_or_else(|| selection.extended(movement, &self.buffer).range()),
            true => selection.extended(movement, &self.buffer).range(),
            false => selection.range(),
        };
        let ranges = self.selections.iter().map(range);
        self.replace_each(ranges.map(|range| (range, "")).collect(), cx);
    }

    /// Shows the cursor and starts the blink timer from zero. Called when the editor gets
    /// the focus and on every cursor activity, so the cursor is solid while the user is
    /// doing something and only blinks once they pause.
    fn restart_blink(&mut self, cx: &mut Context<Self>) {
        self.cursor_hidden = false;
        // Runs alongside the editor, on the main thread, until the task is dropped or the
        // editor is gone (then `update` fails).
        let (blinks, interval) = (
            self.options.cursor_blink,
            self.options.cursor_blink_interval,
        );
        self.blink_task = Some(cx.spawn(async move |editor, cx| {
            loop {
                cx.background_executor().timer(interval).await;
                let toggled = editor.update(cx, |editor, cx| {
                    // A blink means nothing was typed for a whole interval: that pause
                    // ends the undo step, also for a cursor that stays as it is.
                    editor.close_undo_group(cx);
                    if blinks {
                        editor.cursor_hidden = !editor.cursor_hidden;
                        cx.notify();
                    }
                });
                if toggled.is_err() {
                    break;
                }
            }
        }));
        cx.notify();
    }

    /// Stops blinking: an editor without the focus draws no cursor, so it needs no timer.
    pub(crate) fn stop_blink(&mut self, cx: &mut Context<Self>) {
        self.blink_task = None;
        self.cursor_hidden = false;
        self.hide_completions(cx);
        self.hide_signature(cx);
        self.clear_suggestion(cx);
        self.close_undo_group(cx);
        cx.notify();
    }

    fn on_scroll_wheel(
        &mut self,
        event: &ScrollWheelEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A mouse wheel reports lines, a trackpad pixels; this gives pixels for both. The
        // delta says how the content should move: negative y moves it up, which is scrolling
        // down, so it is subtracted from our distance-scrolled position.
        self.hide_hover(cx);
        self.hide_completions(cx);
        // Another line is under the pointer now; the next move of the mouse says which.
        self.set_gutter_hover(None, cx);
        if !self.dragging {
            self.pointer_shift = 0.0;
            self.ending_press = None;
        }
        let delta = event.delta.pixel_delta(self.options.line_height);
        let scrolled =
            self.scroll
                .scrolled_by(-f32::from(delta.x), -f32::from(delta.y), self.scroll_limits);
        if scrolled != self.scroll {
            self.scroll = scrolled;
            self.show_bar(cx);
            cx.notify();
            // Not also what the box is in.
            if self.in_box {
                cx.stop_propagation();
            }
        }
    }
}

impl Editor {
    /// Makes the rows again if something they depend on is another. Whoever draws the editor
    /// needs not: it does before it is drawn.
    pub(crate) fn update_rows(&mut self, window: &Window) {
        let options = &self.options;
        let line_height = f32::from(options.line_height);
        // Width of one character. The font is monospace, so one measurement is enough.
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&font(options.font_family.clone()));
        let char_width = text_system
            .ch_advance(font_id, options.font_size)
            .ok()
            .filter(|width| *width > px(0.0))
            .unwrap_or(options.font_size * 0.6);
        self.char_width = char_width;

        // The rows of the text: one for each line, or as many as a line needs at the width
        // of the editor, less a cell for the cursor at the end of a full row.
        let wrap_width = self.wraps().then(|| {
            let width = match self.text_area.width > px(0.0) {
                true => self.text_area.width,
                false => window.viewport_size().width - self.gutter_width,
            };
            ((width / char_width).floor() as usize)
                .saturating_sub(1)
                .max(1)
        });
        // A cursor is never in a line that is folded away: what hides one is unfolded.
        self.reveal_cursors();
        let rows_key = (self.document_version, wrap_width, self.options.tab_size);
        if rows_key != self.rows_key {
            let rows = self.make_rows(wrap_width);
            // Wrapped another way, the line at the top stays there.
            if wrap_width != self.rows_key.1 {
                let (top, _) = self.rows.line_at((self.scroll.y / line_height) as usize);
                self.scroll.y = rows.first_row(top) as f32 * line_height;
            }
            (self.rows, self.rows_key, self.wrap_width) = (rows, rows_key, wrap_width);
        }
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_matches(cx);
        self.suggestion_before_draw(window, cx);
        let colors = xm_theme::colors(cx);
        let options = self.options.clone();
        let (row_height, tab_size) = (options.line_height, options.tab_size);
        let line_height = f32::from(row_height);
        let line_count = self.buffer.line_count();
        let scrolled = self.scroll;
        self.update_rows(window);
        let (char_width, wrap_width) = (self.char_width, self.wrap_width);
        let row_count = self.rows.row_count();
        // How many lines would be fixed over the cursor the view is to follow.
        let fixed_over = match self.reveal_cursor.is_some() {
            true => self.fixed_over(self.line_of(self.selection().head())),
            false => 0,
        };
        let wrap = (&self.rows, wrap_width, tab_size);
        let insets = &self.insets;
        let suggestion = self.suggestion.as_ref();

        // Before the first paint the text area has not been measured; the window is at least
        // as tall, so using its height only builds a few rows too many, once.
        let viewport = if self.text_area.height > px(0.0) {
            self.text_area
        } else {
            window.viewport_size()
        };
        let viewport_height = viewport.height;

        // Where a cursor is: its row, and how far across that row it is drawn.
        let cursor_at = |selection: Selection, window: &mut Window, cx: &App| {
            let head = self.buffer.clip_offset(selection.head());
            let cursor = self.buffer.offset_to_point(head).unwrap_or_default();
            let line_text = self.buffer.line_text(cursor.line).unwrap_or_default();
            let document = self.document.read(cx);
            let (buffer, line) = (&self.buffer, cursor.line);
            let measure = measure_line(
                buffer,
                document,
                (line, &line_text),
                char_width,
                &options,
                suggestion,
                window,
            );
            let insets = insets.get(&cursor.line).map_or(&[][..], |of_line| of_line);
            row_place(
                wrap,
                insets,
                cursor.line,
                cursor.column,
                &line_text,
                &measure,
            )
        };
        // The view follows the primary one.
        let (cursor_row, cursor_x) = cursor_at(self.selection(), window, cx);
        let reveal = self.reveal_cursor.take();
        if let Some(reveal) = reveal {
            let height = f32::from(viewport_height);
            let top = cursor_row as f32 * line_height;
            // Below the find bar and the lines fixed at the top, if the text above leaves
            // room to.
            let covered = f32::from(self.find_bar_height()).max(fixed_over as f32 * line_height);
            let covered = covered.min(top);
            let shown = |scroll| revealing(scroll, top - covered, line_height + covered, height);
            let nearest = shown(self.scroll.y);
            let jumps = match reveal {
                Reveal::Nearest => false,
                Reveal::Middle => nearest != self.scroll.y,
                Reveal::MiddleAgain => true,
            };
            self.scroll.y = match jumps {
                true => shown(centring(top, line_height, height)),
                false => nearest,
            };
            // Not measured yet: the window's height is a guess, which may be taller than the
            // editor. Reveal again on the render after the measure, with the real height.
            if self.text_area.height <= px(0.0) {
                self.reveal_cursor = Some(match jumps {
                    true => Reveal::MiddleAgain,
                    false => reveal,
                });
            }
        }

        // As for the cursor: only once the real height is known.
        if self.reveal_end && self.text_area.height > px(0.0) {
            self.reveal_end = false;
            let end = row_count as f32 * line_height;
            self.scroll.y = (end - f32::from(viewport_height)).max(0.0);
        }

        let visible = visible_rows(
            self.scroll.y,
            line_height,
            f32::from(viewport_height),
            row_count,
        );
        // The rows to draw, and the lines they are of.
        let shown_rows = visible.rows.clone();
        let (first_line, _) = self.rows.line_at(shown_rows.start);
        let (last_line, _) = self.rows.line_at(shown_rows.end.saturating_sub(1));
        let visible_lines = first_line..last_line.max(first_line) + 1;
        self.visible_lines = visible_lines.clone();
        self.shown_rows = shown_rows.clone();
        // Those hidden between them can be very many: nothing is read of them.
        let is_hidden = |line: usize| self.rows.rows_of(line) == 0;
        let line_text = |line| match is_hidden(line) {
            true => String::new(),
            false => self.buffer.line_text(line).unwrap_or_default(),
        };
        let raw_lines: Vec<String> = visible_lines.clone().map(line_text).collect();
        let lines = raw_lines.iter().map(|line| expand_tabs(line, tab_size));
        let lines: Vec<String> = lines.collect();
        let breaks: Vec<Vec<usize>> = raw_lines
            .iter()
            .zip(visible_lines.clone())
            .map(
                |(text, line)| match wrap_width.filter(|_| !is_hidden(line)) {
                    Some(width) => line_breaks_with(text, width, tab_size, self.insets_of(line)),
                    None => Vec::new(),
                },
            )
            .collect();
        let drawn_rows: Vec<DrawnRow> = shown_rows
            .clone()
            .filter_map(|row| {
                let (line, of_line) = self.rows.line_at(row);
                let at = line.checked_sub(first_line)?;
                let (text, breaks) = (raw_lines.get(at)?, breaks.get(at)?);
                let suggested = self.rows.inserted_at(row);
                if suggested.is_some() || self.rows.is_gap(row) {
                    return Some(DrawnRow {
                        line,
                        columns: 0..0,
                        first: false,
                        last: false,
                        above: false,
                        below: false,
                        gap: true,
                        suggested,
                        cut: self.rows.cut_at(row),
                    });
                }
                // The row before a line that is not of its text shows none of it.
                if self.rows.is_above(row) {
                    return Some(DrawnRow {
                        line,
                        columns: 0..0,
                        first: false,
                        last: false,
                        above: true,
                        below: false,
                        gap: false,
                        suggested: None,
                        cut: None,
                    });
                }
                // Nor does the one after it.
                if self.rows.is_below(row) {
                    return Some(DrawnRow {
                        line,
                        columns: text.len()..text.len(),
                        first: false,
                        last: false,
                        above: false,
                        below: true,
                        gap: false,
                        suggested: None,
                        cut: None,
                    });
                }
                let mut columns = columns_of_row(breaks, text.len(), of_line);
                let mut last = of_line >= breaks.len();
                if let Some(from) = self.rest_from(line)
                    && of_line + 1 == self.rows.rows_of(line)
                {
                    (columns.end, last) = (from, true);
                }
                Some(DrawnRow {
                    line,
                    columns,
                    first: of_line == 0,
                    last,
                    above: false,
                    below: false,
                    gap: false,
                    suggested: None,
                    cut: None,
                })
            })
            .collect();

        // The spans that touch the visible text, found once so each line only looks at these.
        let offset_of_line = |line: usize| {
            let line = line.min(line_count - 1);
            self.buffer
                .point_to_offset(Point::new(line, 0))
                .unwrap_or(0)
        };
        let visible_start = offset_of_line(visible_lines.start);
        let visible_end = match visible_lines.end < line_count {
            true => offset_of_line(visible_lines.end),
            false => self.buffer.len(),
        };
        // The same without what is hidden.
        let mut in_view = Vec::new();
        let mut start = visible_start;
        for hidden in self.folds.hidden() {
            if hidden.start > visible_lines.start && hidden.end < visible_lines.end {
                in_view.push(start..offset_of_line(hidden.start));
                start = offset_of_line(hidden.end);
            }
        }
        in_view.push(start..visible_end);
        let touches = |range: &Range<usize>| {
            let is_near = range.start < visible_end && range.end > visible_start;
            let touches = |it: &Range<usize>| range.start < it.end && range.end > it.start;
            is_near && in_view.iter().any(touches)
        };
        let highlights: Vec<HighlightSpan> = self
            .highlights
            .iter()
            .filter(|span| touches(&span.range))
            .cloned()
            .collect();
        let underlines: Vec<&Underline> = self
            .underlines
            .iter()
            .filter(|underline| touches(&underline.range))
            .collect();
        let shown = |ranges: &[Range<usize>]| -> Vec<Range<usize>> {
            let shown = ranges.iter().filter(|range| touches(range));
            shown.cloned().collect()
        };
        let (faded, struck) = (shown(&self.faded), shown(&self.struck));
        let plain =
            highlights.is_empty() && underlines.is_empty() && faded.is_empty() && struck.is_empty();
        let document = self.document.read(cx);
        let compared = self.compared.as_ref();
        let words: Vec<(Range<usize>, RangeStyle)> = compared
            .into_iter()
            .flat_map(|it| it.words(visible_start..visible_end))
            .map(|(range, color)| {
                let background = Some(color);
                let style = RangeStyle::default();
                (
                    range,
                    RangeStyle {
                        background,
                        ..style
                    },
                )
            })
            .collect();
        let decorated = document.decorations.has_ranges() || !words.is_empty();
        let inlaid = document.decorations.has_inline();
        #[cfg(test)]
        self.drawn_inlaid.borrow_mut().clear();
        // Selected text shows the selection, not what a decoration puts behind it.
        let mut selected: Vec<Range<usize>> = self.selections.iter().map(|s| s.range()).collect();
        selected.retain(|range| decorated && touches(range));
        selected.sort_by_key(|range| range.start);
        #[cfg(test)]
        self.drawn_styles.borrow_mut().clear();
        // Each line as it is drawn: its text, how it is styled, and the texts features put
        // inside it, which are not in that text yet.
        let mut styled_lines: Vec<StyledLine> = lines
            .iter()
            .zip(visible_lines.clone())
            .map(|(drawn, line)| {
                let suggested = self.suggested_in(line);
                // Nothing of a line that is folded away is drawn.
                if is_hidden(line) || (plain && !decorated && !inlaid && suggested.is_empty()) {
                    return (drawn.clone(), Vec::new(), Vec::new());
                }
                let text = self.buffer.line_text(line).unwrap_or_default();
                let start = offset_of_line(line);
                let coloured = line_runs(&text, start, &highlights, tab_size);
                let lined = underlines
                    .iter()
                    .map(|line| (line.range.clone(), line.color));
                let lined = line_parts(&text, start, lined, tab_size);
                let runs = merged_runs(&coloured, &lined);
                let runs: Vec<_> = runs
                    .into_iter()
                    .map(|(range, kind, line)| (range, (kind, line)))
                    .collect();
                let decorations = document.decorations.line_styles(&text, start, tab_size);
                let words = line_parts(&text, start, words.iter().cloned(), tab_size);
                let decorations = merged_runs(&words, &decorations).into_iter();
                let decorations: Vec<_> = decorations
                    .map(|(range, under, over)| {
                        let under = under.unwrap_or_default();
                        (range, under.under(over.unwrap_or_default()))
                    })
                    .collect();
                let selected = selected.iter().map(|range| (range.clone(), ()));
                let selected = line_parts(&text, start, selected, tab_size);
                let decorations = merged_runs(&decorations, &selected).into_iter();
                let decorations: Vec<_> = decorations
                    .filter_map(|(range, style, selected)| {
                        let mut style: RangeStyle = style?;
                        if selected.is_some() {
                            style.background = None;
                        }
                        Some((range, style))
                    })
                    .collect();
                let runs = merged_runs(&runs, &decorations).into_iter();
                let runs = runs.map(|(range, code, decoration)| {
                    let (kind, wavy) = code.unwrap_or_default();
                    let decoration = decoration.unwrap_or_default();
                    let resolve = |color: Color| color.resolve(&colors);
                    let line = |(color, wavy): (Hsla, bool)| UnderlineStyle {
                        thickness: px(1.0),
                        color: Some(color),
                        wavy,
                    };
                    // A problem's wavy line is drawn rather than a decoration's.
                    let straight = decoration.underline.map(|color| (resolve(color), false));
                    let style = HighlightStyle {
                        color: decoration
                            .foreground
                            .map(resolve)
                            .or(kind.map(|kind| colors.syntax.color(kind))),
                        background_color: decoration.background.map(resolve),
                        underline: wavy.map(|color| (color, true)).or(straight).map(line),
                        strikethrough: decoration.struck.then_some(THROUGH),
                        ..HighlightStyle::default()
                    };
                    (range, style)
                });
                let mut runs: Vec<_> = runs.collect();
                // Over whatever else the text has.
                let faint = HighlightStyle {
                    fade_out: Some(FADED),
                    ..HighlightStyle::default()
                };
                let through = HighlightStyle {
                    strikethrough: Some(THROUGH),
                    ..HighlightStyle::default()
                };
                for (ranges, over) in [(&faded, faint), (&struck, through)] {
                    let ranges = ranges.iter().map(|range| (range.clone(), ()));
                    let ranges = line_parts(&text, start, ranges, tab_size);
                    if ranges.is_empty() {
                        continue;
                    }
                    let merged = merged_runs(&runs, &ranges).into_iter();
                    let laid =
                        |(range, style, is_over): (_, Option<HighlightStyle>, Option<()>)| {
                            let style = style.unwrap_or_default();
                            let style = match is_over {
                                Some(()) => style.highlight(over),
                                None => style,
                            };
                            (range, style)
                        };
                    runs = merged.map(laid).collect();
                }
                #[cfg(test)]
                self.drawn_styles.borrow_mut().insert(line, runs.clone());
                // The texts features put inside the line: drawn with it, in its row.
                let inline = document.decorations.inline_owned_in(start, text.len());
                let insertions = inline.iter().map(|(owner, inline)| {
                    let color = inline.color.map(|color| color.resolve(&colors));
                    let color = match self.on_clickable_inside(owner, inline.offset) {
                        true => colors.text,
                        false => color.unwrap_or(colors.text_muted),
                    };
                    let style = HighlightStyle {
                        color: Some(color),
                        ..HighlightStyle::default()
                    };
                    let at = drawn_offset(&text, inline.offset.saturating_sub(start), tab_size);
                    (at, inline.text.to_string(), style)
                });
                let mut insertions: Vec<_> = insertions.collect();
                for (column, suggested) in suggested {
                    // Before what else is there: it goes on from the cursor.
                    let at = drawn_offset(&text, column, tab_size);
                    let first = insertions.partition_point(|(place, ..)| *place < at);
                    let suggested = suggested.to_owned();
                    insertions.insert(first, (at, suggested, suggested_style(&colors)));
                }
                #[cfg(test)]
                if !insertions.is_empty() {
                    let texts = insertions.iter();
                    let texts = texts.map(|(at, text, style)| (*at, text.as_str(), *style));
                    let (drawn, _) = with_insertions(drawn, &runs, &texts.collect::<Vec<_>>());
                    self.drawn_inlaid.borrow_mut().insert(line, drawn);
                }
                (drawn.clone(), runs, insertions)
            })
            .collect();

        // What the line of the cursor has after it, if that is after the suggestion.
        let line_of_rest = self
            .line_of_rest()
            .filter(|line| visible_lines.contains(line));
        let rest = line_of_rest.and_then(|line| {
            let (at, rest) = (line - first_line, self.rest_of(line)?);
            let is_before = |(at, _): &(usize, &str)| Some(*at) == self.rest_from(line);
            let inline = usize::from(self.suggested_in(line).iter().any(is_before));
            let (text, styled) = (&raw_lines[at], &mut styled_lines[at]);
            let drawn = rest.styled(text, styled, inline, suggested_style(&colors), tab_size);
            Some((rest, drawn))
        });

        // Those of the empty rows that show what an old version had there.
        let removed = compared.and_then(|it| it.removed.as_ref());
        let mut last = None;
        let removed_rows: Vec<Option<RemovedRow>> = shown_rows
            .clone()
            .map(|row| {
                let (line, of_gap) = self.rows.place_in_gap(row)?;
                let above = line.map(|line| {
                    let start = offset_of_line(line);
                    start..=start + self.buffer.line_len(line).unwrap_or_default()
                });
                removed?.row(above, of_gap, &colors, &mut last)
            })
            .collect();
        let removed_look = removed.map(|it| (it.color().resolve(&colors), it.sign().clone()));

        // The part of its line each row shows.
        #[cfg(test)]
        self.drawn_rows.borrow_mut().clear();
        let row_texts = drawn_rows.iter().zip(&removed_rows).map(|(row, removed)| {
            if let Some(removed) = removed {
                #[cfg(test)]
                self.drawn_rows
                    .borrow_mut()
                    .push(format!("- {}", removed.text));
                let text = StyledText::new(removed.text.clone());
                return text.with_highlights(removed.runs.iter().cloned());
            }
            let rows = self.suggested_rows();
            if let Some(at) = row.suggested.and_then(|at| at.checked_sub(rows.len())) {
                let Some((rest, drawn)) = &rest else {
                    return StyledText::new(String::new());
                };
                let columns = columns_of_row(&rest.breaks, rest.text.len(), at);
                let last = at == rest.breaks.len();
                let (text, runs) = part_of_line(&rest.text, drawn, columns, last, tab_size);
                #[cfg(test)]
                self.drawn_rows.borrow_mut().push(format!("~ {text}"));
                return StyledText::new(text).with_highlights(runs);
            }
            if let Some(at) = row.suggested {
                let suggested = rows[at].clone();
                #[cfg(test)]
                self.drawn_rows.borrow_mut().push(format!("~ {suggested}"));
                let whole = 0..suggested.len();
                let text = StyledText::new(suggested);
                return text.with_highlights([(whole, suggested_style(&colors))]);
            }
            if row.gap {
                #[cfg(test)]
                {
                    let cut = row.cut.map(|at| self.folds.cuts()[at].len());
                    let drawn = cut.map_or("/".into(), crate::same_lines);
                    self.drawn_rows.borrow_mut().push(drawn);
                }
                return StyledText::new(String::new());
            }
            if row.above {
                #[cfg(test)]
                {
                    let above = document.decorations.above(row.line);
                    let above: Vec<&str> = above.map(|(_, text)| text.text.as_ref()).collect();
                    let drawn = format!("^ {}", above.join(" | "));
                    self.drawn_rows.borrow_mut().push(drawn);
                }
                return StyledText::new(String::new());
            }
            if row.below {
                #[cfg(test)]
                {
                    let after = self.texts_after(&document.decorations, row.line);
                    let after: Vec<&str> = after.map(|(_, text)| text.text.as_ref()).collect();
                    let drawn = format!("> {}", after.join(" "));
                    self.drawn_rows.borrow_mut().push(drawn);
                }
                return StyledText::new(String::new());
            }
            let at = row.line - first_line;
            let (raw, columns) = (&raw_lines[at], row.columns.clone());
            let (text, runs) = part_of_line(raw, &styled_lines[at], columns, row.last, tab_size);
            #[cfg(test)]
            self.drawn_rows.borrow_mut().push(text.clone());
            match runs.is_empty() {
                true => StyledText::new(text),
                false => StyledText::new(text).with_highlights(runs),
            }
        });
        let row_texts: Vec<StyledText> = row_texts.collect();

        // The texts features put after the end of lines: elements of their own next to the
        // line's text, which nothing that works on the text ever sees.
        let mut line_texts: Vec<Vec<gpui::Div>> = visible_lines
            .clone()
            .map(|line| {
                if is_hidden(line) {
                    return Vec::new();
                }
                let after = self.texts_after(&document.decorations, line);
                let after = after.map(|(_, after)| {
                    let color = after.color.map(|color| color.resolve(&colors));
                    let plain = colors.text;
                    div()
                        .flex_none()
                        .ml(char_width * LINE_TEXT_GAP as f32)
                        .text_color(color.unwrap_or(colors.text_muted))
                        .when(after.action.is_some(), |shown| {
                            shown.hover(move |shown| shown.text_color(plain))
                        })
                        .child(after.text.clone())
                });
                // A folded line says that there is more, before anything else.
                let folded = self.folds.fold_at(line).map(|_| {
                    div()
                        .debug_selector(|| format!("fold-mark-{line}"))
                        .flex_none()
                        .ml(char_width)
                        .px_1()
                        .rounded_sm()
                        .border_1()
                        .border_color(colors.border)
                        .text_color(colors.text_muted)
                        .child("⋯")
                });
                folded.into_iter().chain(after).collect()
            })
            .collect();
        #[cfg(test)]
        {
            let drawn = visible_lines.clone().map(|line| {
                let after = self.texts_after(&document.decorations, line);
                (
                    line,
                    after.map(|(_, after)| after.text.to_string()).collect(),
                )
            });
            *self.drawn_line_texts.borrow_mut() = drawn.collect();
        }

        // The texts features put above lines, for the rows that are theirs.
        let rows_above: Vec<Vec<gpui::Div>> = drawn_rows
            .iter()
            .map(|drawn| match drawn.above {
                true => {
                    let line = &raw_lines[drawn.line - first_line];
                    let above = document.decorations.above(drawn.line);
                    let indent = char_width * indent_cells(line, tab_size) as f32;
                    texts_above(above.map(|(_, text)| text), indent, char_width, &colors)
                }
                false => Vec::new(),
            })
            .collect();

        // How wide each visible line is drawn. Counting cells is enough for a line of only
        // ASCII; any other is measured, because its characters can be of any width.
        let widths = lines
            .iter()
            .zip(visible_lines.clone())
            .filter(|(_, line)| !is_hidden(*line))
            .map(|(drawn, line)| {
                // What features put after the line is drawn too, and can be scrolled to.
                let after = self.texts_after(&document.decorations, line);
                let after = after.map(|(_, after)| LINE_TEXT_GAP + after.text.chars().count());
                let after = char_width * after.sum::<usize>() as f32;
                let has_rest = line_of_rest == Some(line);
                let suggested = has_rest || !self.suggested_in(line).is_empty();
                if drawn.is_ascii() && !inlaid && !suggested {
                    return char_width * drawn.len() as f32 + after;
                }
                let text = self.buffer.line_text(line).unwrap_or_default();
                let measure = self.measure_line(line, &text, char_width, window, cx);
                match measure.rest() {
                    Some(rest) => measure.width().max(rest.width() + after),
                    None => measure.width() + after,
                }
            });
        // Wrapped lines are never wider than the editor: there is nothing to scroll across.
        let content_width = match wrap_width {
            Some(_) => px(0.0),
            None => {
                let removed = removed_rows.iter().flatten();
                let removed = removed.map(|it| char_width * cells_of(&it.text) as f32);
                let suggested = drawn_rows.iter().filter_map(|row| row.suggested);
                let suggested = suggested.filter_map(|at| self.suggested_rows().get(at));
                let suggested = suggested.map(|text| char_width * cells_of(text) as f32);
                let widths = widths.chain(removed).chain(suggested);
                let widest_visible = widths.fold(px(0.0), |widest, width| widest.max(width));
                self.widest_line_seen = self.widest_line_seen.max(widest_visible);
                self.widest_line_seen + char_width * RIGHT_MARGIN_COLUMNS as f32
            }
        };
        if reveal.is_some() && wrap_width.is_none() {
            // One character of room, so the cursor is not glued to the edge.
            self.scroll.x = revealing(
                self.scroll.x,
                f32::from(cursor_x),
                f32::from(char_width),
                f32::from(viewport.width),
            );
        }
        self.scroll_limits = ScrollLimits::new(
            row_count,
            line_height,
            f32::from(content_width),
            f32::from(self.text_area.width),
        );
        if self.in_box {
            // It is no larger than its text, and ends with it.
            let height = row_count as f32 * line_height;
            self.scroll_limits.max_y = (height - f32::from(viewport_height)).max(0.0);
        }
        if self.in_page {
            // As far as the page goes, which knows where the text ends.
            self.scroll_limits.max_y = row_count as f32 * line_height;
        }
        // The limits may have shrunk since the last wheel event (window resized).
        self.scroll = self.scroll.clamped(self.scroll_limits);
        let gone = match self.suggested_rows {
            0 => std::mem::take(&mut self.rows_to_go),
            _ => 0,
        };
        if gone > 0 {
            // Less what the text was scrolled the other way for it.
            self.pointer_shift += gone as f32 * line_height + self.scroll.y - scrolled.y;
            let across = px(self.scroll.x - scrolled.x);
            self.pointer_aside = self.pointer_aside.map(|(row, aside)| (row, aside + across));
            if let Some(press) = &mut self.ending_press {
                press.sideways += across;
            }
        }
        // Whoever scrolls another with it hears of what drawing it did.
        if self.compared.is_some() && self.scroll != scrolled {
            let id = cx.entity_id();
            cx.defer(move |cx| cx.notify(id));
        }

        // Every row, in both columns, has the same fixed height, which keeps a number next
        // to its line even when the line is empty.
        let row = || div().h(row_height).flex_none();
        // Both columns are drawn shifted up by the hidden part of the first row.
        let shift_up = px(-visible.offset);

        // The gutter fits the largest line number of the whole file, so it does not change
        // width while scrolling. It is not affected by horizontal scrolling. Left of the
        // numbers it has the lanes of the markers.
        let digits = self.gutter_characters();
        // One more for the signs of the lines that differ.
        let digits = digits + usize::from(self.compared.is_some());
        self.gutter_width = match self.in_box {
            true => px(0.0),
            false => self.lanes_width(cx) + char_width * digits as f32 + FOLD_COLUMN,
        };
        // The lines that differ from another text, with the row each is in.
        let differ = |row: &DrawnRow| {
            let shown = !row.above && !row.gap;
            let compared = self.compared.as_ref().filter(|_| shown)?;
            compared.line(offset_of_line(row.line))
        };
        let behind_gutter: Vec<_> = drawn_rows
            .iter()
            .zip(&removed_rows)
            .enumerate()
            .filter_map(|(at, (row, removed))| {
                let behind = div().absolute().left_0().w_full().h(row_height);
                let color = match (row.cut, removed) {
                    (Some(_), _) => colors.elevated_background,
                    (_, Some(_)) => removed_look.as_ref()?.0,
                    _ => differ(row)?.0.resolve(&colors),
                };
                Some(behind.top(row_height * at as f32).bg(color))
            })
            .collect();
        // A comparison says it with the signs of its own.
        let changes = match self.compared {
            Some(_) => Vec::new(),
            None => {
                let rows = drawn_rows.iter().map(|row| {
                    let shown = !row.above && !row.below && !row.gap;
                    shown.then_some((row.line, row.first, row.last))
                });
                let rows: Vec<_> = rows.collect();
                self.render_line_changes(&rows, row_height, line_count, cx)
            }
        };
        let foldable = self.foldable_lines();
        let rows = drawn_rows.iter().map(|row| (row.line, row.first));
        let markers = self.render_markers(&rows.collect::<Vec<_>>(), cx);
        let marker_tooltip = self.gutter_tooltip(cx).and_then(|(line, text)| {
            let row = drawn_rows
                .iter()
                .position(|row| row.first && row.line == line)?;
            // Beside the gutter: it does not cover what it is about.
            let tooltip = xm_theme::tooltip(cx)
                .absolute()
                .left(self.gutter_width)
                .top(row_height * row as f32 + shift_up)
                .child(text);
            Some(tooltip)
        });
        let gutter = Self::follow_gutter_pointer(div().id("gutter"), cx)
            .flex_none()
            .flex()
            .w(self.gutter_width)
            .overflow_hidden()
            .text_color(colors.editor_line_number)
            .child(markers.relative().top(shift_up))
            .child(
                div()
                    .relative()
                    .top(shift_up)
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_end()
                    .children(behind_gutter)
                    // A line has its number on its first row, and after it what folds it.
                    .children(
                        drawn_rows
                            .iter()
                            .zip(&removed_rows)
                            .map(|(drawn, removed)| {
                                if let Some(number) = removed.as_ref().and_then(|it| it.number) {
                                    let sign = removed_look.as_ref().map(|(_, sign)| sign.clone());
                                    let sign = div().w(char_width).children(sign);
                                    let number = SharedString::from((number + 1).to_string());
                                    let end = div().w(FOLD_COLUMN);
                                    return row().flex().child(number).child(sign).child(end);
                                }
                                let number = drawn.first.then(|| self.line_label(drawn.line));
                                let fold = match drawn.first && !self.single_line {
                                    true => self.fold_chevron(drawn.line, &foldable, cx),
                                    false => div().id("no-fold").w(FOLD_COLUMN),
                                };
                                let sign = self.compared.as_ref().map(|_| {
                                    let sign = differ(drawn).filter(|_| drawn.first);
                                    let sign = sign.map(|(_, sign)| sign.clone());
                                    div().w(char_width).children(sign)
                                });
                                row().flex().children(number).children(sign).child(fold)
                            }),
                    )
                    .children(changes),
            );

        // A canvas is an element that only runs code while the window is laid out and
        // painted. This one remembers the size of the text area for the next frame, and
        // tells the system that typed text goes to this editor (see `input.rs`); GPUI wants
        // that said on every paint, and only listens while the editor has the focus.
        let editor = cx.entity();
        let input_target = cx.entity();
        let focus_handle = self.focus_handle.clone();
        // While dragging, the mouse is followed over the whole window: an element only hears
        // about the mouse over itself, and a selection must keep growing when the pointer
        // leaves the editor. These listeners last one frame, so they go away with the drag.
        let drag_target = self.dragging.then(|| cx.entity());
        // The pointer over the text of a code editor: resting on a word asks about it.
        let hover_target = (!self.single_line).then(|| cx.entity());
        let measure = canvas(
            move |bounds, window, cx| {
                editor.update(cx, |editor, cx| {
                    let first_measure = editor.text_area.height <= px(0.0);
                    // Lines wrapped at another width are wrapped again.
                    if editor.wrap_width.is_some() && editor.text_area.width != bounds.size.width {
                        let id = cx.entity_id();
                        cx.defer(move |cx| cx.notify(id));
                    }
                    editor.text_area = bounds.size;
                    editor.text_origin = bounds.origin;
                    // A reveal waits for this measure: render again to do it, once this
                    // frame is drawn (a notify while drawing is not heard).
                    if first_measure && (editor.reveal_cursor.is_some() || editor.reveal_end) {
                        let id = cx.entity_id();
                        cx.defer(move |cx| cx.notify(id));
                    }
                });
                window.insert_hitbox(bounds, HitboxBehavior::Normal)
            },
            move |bounds, hitbox, window, cx| {
                let input_handler = ElementInputHandler::new(bounds, input_target);
                window.handle_input(&focus_handle, input_handler, cx);
                if let Some(editor) = hover_target {
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble {
                            // Not if something is drawn over the text there.
                            let over = hitbox.is_hovered(window);
                            let at =
                                (over && event.pressed_button.is_none()).then_some(event.position);
                            editor.update(cx, |editor, cx| {
                                if !editor.on_hover_popup(event.position) {
                                    editor.pointer_moved(at, window, cx);
                                }
                            });
                        }
                    });
                }
                let Some(editor) = drag_target else { return };
                let released = editor.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        editor.update(cx, |editor, cx| editor.on_drag(event, window, cx));
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _window, cx| {
                    if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                        released.update(cx, |editor, cx| {
                            editor.dragging = false;
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .size_full();

        // Only the selections that touch the visible text are drawn.
        let in_view = |selection: &Selection| {
            let range = selection.range();
            range.start <= visible_end && range.end >= visible_start
        };
        let in_view: Vec<Selection> = self.selections.iter().filter(in_view).collect();

        // A cursor is a thin bar over the text, placed by row and distance across. It lives
        // inside the scrolled content, so it moves with the text. There is one at the head
        // of every selection.
        let cursors_shown = self.focus_handle.is_focused(window) && !self.cursor_hidden;
        let cursors = in_view.iter().filter(|_| cursors_shown);
        let cursor_bars: Vec<_> = cursors
            .map(|selection| cursor_at(*selection, window, cx))
            .filter(|(row, _)| shown_rows.contains(row))
            .map(|(row, x)| {
                div()
                    .absolute()
                    .top(row_height * (row - shown_rows.start) as f32)
                    .left(x)
                    .w(CURSOR_WIDTH)
                    .h(row_height)
                    .bg(colors.editor_cursor)
            })
            .collect();

        // One rectangle per visible row each selection covers.
        let mut selection_rows = Vec::new();
        for (row, drawn) in drawn_rows.iter().enumerate() {
            let (line, line_text) = (drawn.line, &raw_lines[drawn.line - first_line]);
            let line_start = offset_of_line(line);
            let mut measure = None;
            for selection in in_view.iter().filter(|selection| !selection.is_empty()) {
                let selected = selection.range();
                let columns = selected_columns(line_text, line_start, &selected);
                let Some((columns, line_ending)) = columns else {
                    continue;
                };
                // What of it is in this row; the line ending is after the last.
                let from = columns.start.max(drawn.columns.start);
                let to = columns.end.min(drawn.columns.end);
                let line_ending = line_ending && drawn.last;
                if from > to || (from == to && !line_ending) {
                    continue;
                }
                // Measured once per row, and only for a row with something selected.
                let measure = measure.get_or_insert_with(|| {
                    self.measure_line(line, line_text, char_width, window, cx)
                });
                let origin = measure.x(drawn.columns.start);
                let (left, right) = (measure.x(from) - origin, measure.x(to) - origin);
                // A selected line ending shows as one more cell.
                let line_ending = if line_ending { char_width } else { px(0.0) };
                selection_rows.push(
                    div()
                        .absolute()
                        .top(row_height * row as f32)
                        .left(left)
                        .w(right - left + line_ending)
                        .h(row_height)
                        .bg(colors.editor_selection),
                );
            }
        }

        // Behind a whole line, not only its text: these do not go with the horizontal scroll.
        // A row before the line, with what features put above it, is not of it.
        let document = self.document.read(cx);
        let markers = &document.markers;
        let of_ranges = document
            .decorations
            .line_backgrounds(visible_start..visible_end);
        let of_range = |line: usize| {
            let start = offset_of_line(line);
            let end = start + self.buffer.line_len(line).unwrap_or_default();
            let mut ranges = of_ranges.iter();
            let on_line = ranges.find(|(range, _)| range.start <= end && range.end > start);
            on_line.map(|(_, color)| *color)
        };
        let line_backgrounds: Vec<(usize, Color)> = drawn_rows
            .iter()
            .enumerate()
            .filter(|(_, drawn)| {
                let has_rest = |at| at >= self.suggested_rows().len();
                !drawn.above && (!drawn.gap || drawn.suggested.is_some_and(has_rest))
            })
            .filter_map(|(row, drawn)| {
                let of_marker = markers.line_background(drawn.line);
                let differs = || differ(drawn).map(|(color, _)| color);
                let color = of_marker.or_else(differs);
                Some((row, color.or_else(|| of_range(drawn.line))?))
            })
            .collect();
        #[cfg(test)]
        {
            let rows = line_backgrounds.iter().map(|(row, _)| *row);
            *self.drawn_backgrounds.borrow_mut() = rows.collect();
        }
        let line_backgrounds = line_backgrounds.into_iter().map(|(row, color)| {
            div()
                .debug_selector(|| format!("line-background-{row}"))
                .absolute()
                .top(row_height * row as f32 + shift_up)
                .left_0()
                .w_full()
                .h(row_height)
                .bg(color.resolve(&colors))
        });

        let cuts = drawn_rows.iter().enumerate();
        let cuts = cuts.filter_map(|(row, drawn)| Some((row, drawn.cut?)));
        let cuts: Vec<_> = cuts
            .map(|(row, at)| {
                let top = row_height * row as f32 + shift_up;
                let cut = self.render_cut(at, cx).absolute().top(top).left_0();
                cut.w_full().h(row_height)
            })
            .collect();
        let gaps = drawn_rows.iter().zip(&removed_rows).enumerate();
        let is_empty = |row: &DrawnRow| row.gap && row.cut.is_none() && row.suggested.is_none();
        let gaps = gaps.filter(|(_, (row, _))| is_empty(row));
        let hatched = pattern_slash(colors.text_muted.opacity(0.2), 1.0, 5.0);
        let gaps: Vec<_> = gaps
            .map(|(row, (_, removed))| {
                let top = row_height * row as f32 + shift_up;
                let gap = div().absolute().top(top).left_0().w_full();
                let gap = gap.h(row_height);
                match removed_look.as_ref().filter(|_| removed.is_some()) {
                    Some((color, _)) => gap.bg(*color),
                    None => gap.bg(hatched),
                }
            })
            .collect();

        let matches = self.render_matches(visible_lines.clone(), char_width, window, cx);
        let brackets = self.render_brackets(visible_lines.clone(), char_width, window, cx);

        // Text being composed is underlined, the way macOS shows it everywhere.
        let marked_underline = self.marked.clone().and_then(|marked| {
            let start = self.buffer.offset_to_point(marked.start).ok()?;
            let line = self.buffer.line_text(start.line).ok()?;
            let measure = self.measure_line(start.line, &line, char_width, window, cx);
            let columns = start.column..start.column + marked.len();
            let spans = self.row_spans(start.line, columns, &line, &measure);
            let lines = spans.into_iter().filter_map(|(row, from, to)| {
                let top = self.row_top(row)? + row_height - px(2.0);
                let line = div().absolute().top(top).left(from);
                Some(line.w(to - from).h(px(1.0)).bg(colors.editor_foreground))
            });
            Some(lines.collect::<Vec<_>>())
        });
        let marked_underline = marked_underline.unwrap_or_default();

        let placeholder = self
            .placeholder
            .clone()
            .filter(|_| self.buffer.is_empty())
            .map(|hint| div().absolute().text_color(colors.text_muted).child(hint));

        let rows = row_texts.into_iter().zip(&drawn_rows).zip(rows_above);
        // Each row is drawn by itself, cut where `wrap.rs` says. The rows are moved left by the horizontal scroll and
        // what falls outside the column is clipped by `overflow_hidden`.
        let text = div()
            .flex_1()
            .min_w_0()
            .relative()
            .overflow_hidden()
            .map(|text| match self.on_clickable() {
                true => text.cursor_pointer(),
                false => text.cursor_text(),
            })
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .child(measure)
            .children(gaps)
            .children(line_backgrounds)
            .child(
                div()
                    .relative()
                    .top(shift_up)
                    .left(px(-self.scroll.x))
                    .flex()
                    .flex_col()
                    .whitespace_nowrap()
                    // Children are painted in order: the selection goes first, so the text
                    // is drawn over it, and the matches before it.
                    .children(matches)
                    .children(selection_rows)
                    .children(brackets)
                    .children(placeholder)
                    // What features put after a line is after its last row, or in the
                    // one after it that is there when it does not fit.
                    .children(rows.map(|((text, drawn), above)| {
                        if drawn.above {
                            return row().flex().children(above);
                        }
                        let own_row = self.rows.has_below(drawn.line);
                        let ends_line = match line_of_rest == Some(drawn.line) {
                            true => drawn.suggested.map(|at| at + 1) == Some(self.suggested_rows),
                            false => drawn.last,
                        };
                        let after = match drawn.below || (ends_line && !own_row) {
                            true => std::mem::take(&mut line_texts[drawn.line - first_line]),
                            false => Vec::new(),
                        };
                        row().flex().child(text).children(after)
                    }))
                    .children(marked_underline)
                    .children(cursor_bars),
            )
            .children(cuts);

        // `track_focus` ties the element to the focus handle: a click on it gives the editor
        // the focus. The key context is what the editor's key bindings are scoped to.
        let single_line = self.single_line;
        // Escape also leaves a snippet that is being filled in.
        let several = self.selections.len() > 1 || self.fills_snippet();
        let hover = self.render_hover(window, cx);
        let line_view = self.render_line_view(visible_lines.clone());
        let completions = self.render_completions(window, cx);
        let signature = self.render_signature(window, cx);
        let popup = self.has_hover() || self.has_completions() || self.has_signature();
        let popup = popup || self.has_suggestion();
        if shown_rows.contains(&cursor_row) {
            self.suggestion_is_drawn(cx);
        }
        let find_bar = self.render_find_bar(cx);
        let sticky = match single_line {
            true => None,
            false => self.render_sticky(shift_up, wrap_width, cx),
        };
        let is_code = !single_line && !self.in_box;
        let has_bar = is_code && !self.in_page;
        let scrollbar = has_bar.then(|| self.render_scrollbar(cx));
        let minimap = self.shows_minimap().then(|| self.render_minimap(cx));
        let root = handle_actions(div(), (!single_line, self.in_box), several, popup, cx);
        let root = match is_code {
            true => self.handle_suggestion_actions(self.handle_find_actions(root, cx), cx),
            false => root,
        };
        root.children(line_view)
            .children(hover)
            .children(signature)
            .children(completions)
            .track_focus(&self.focus_handle)
            .group(crate::scrollbar::EDITOR_GROUP)
            .key_context(KEY_CONTEXT)
            .w_full()
            .flex()
            .overflow_hidden()
            // A text field is one row, drawn on whatever is behind it; a code editor fills
            // its area and has line numbers.
            .map(|root| match single_line {
                true => root.h(row_height),
                false if !is_code => root.h_full(),
                false => root.h_full().bg(colors.editor_background).child(gutter),
            })
            .text_color(colors.editor_foreground)
            .font_family(options.font_family)
            .text_size(options.font_size)
            .line_height(row_height)
            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
            .child(text)
            .children(minimap)
            .children(scrollbar)
            .children(sticky)
            .children(marker_tooltip)
            .children(find_bar)
    }
}

/// One row of the text as it is drawn: the line it is of, the byte columns of the line it
/// shows, and whether it is the first and the last row of the line. Or the row before a
/// line, `above` it, which shows what features put there and nothing of the text.
struct DrawnRow {
    line: usize,
    columns: Range<usize>,
    first: bool,
    last: bool,
    above: bool,
    below: bool,
    /// It is left empty, for the text to be beside another.
    gap: bool,
    /// Or it shows this one of the rows of the suggestion at the cursor.
    suggested: Option<usize>,
    /// And it is in the place of lines that are cut out: which of the cuts.
    cut: Option<usize>,
}

/// The part of a line that a row shows, its byte columns `columns` of the text `raw`, and how it
/// is styled. After the `last` row there is no more of the line.
fn part_of_line(
    raw: &str,
    (drawn, runs, insertions): &StyledLine,
    columns: Range<usize>,
    last: bool,
    tab_size: usize,
) -> (String, Vec<(Range<usize>, HighlightStyle)>) {
    let from = drawn_offset(raw, columns.start, tab_size);
    let to = match last && columns.end >= raw.len() {
        true => drawn.len(),
        false => drawn_offset(raw, columns.end, tab_size),
    };
    let runs = runs
        .iter()
        .filter(|(run, _)| run.start < to && run.end > from);
    let cut = |run: &Range<usize>| run.start.max(from) - from..run.end.min(to) - from;
    let runs: Vec<_> = runs.map(|(run, style)| (cut(run), *style)).collect();
    // A text put where a row begins is in that row, not at the end of the one before.
    let inside = |at: usize| from <= at && (at < to || last);
    let insertions = insertions.iter().filter(|(at, ..)| inside(*at));
    let insertions: Vec<_> = insertions
        .map(|(at, text, style)| (*at - from, text.as_str(), *style))
        .collect();
    with_insertions(&drawn[from..to], &runs, &insertions)
}

/// What is between two texts above a line.
pub(crate) const ABOVE_SEPARATOR: &str = " | ";

/// How many cells the white space a line starts with takes: the texts above the line
/// start there too.
pub(crate) fn indent_cells(line: &str, tab_size: usize) -> usize {
    let indent = line.len() - line.trim_start().len();
    crate::display::display_column(line, indent, tab_size)
}

/// The texts above a line as they are drawn: after `indent`, one after another with
/// [`ABOVE_SEPARATOR`] between them, muted. One that can be clicked says so.
fn texts_above<'a>(
    texts: impl Iterator<Item = &'a crate::TextAbove>,
    indent: Pixels,
    char_width: Pixels,
    colors: &xm_theme::ThemeColors,
) -> Vec<gpui::Div> {
    let gap = char_width * ABOVE_SEPARATOR.chars().count() as f32;
    let text = |(index, text): (usize, &crate::TextAbove)| {
        let left = if index == 0 { indent } else { gap };
        let (muted, plain) = (colors.text_muted, colors.text);
        let shown = div().flex_none().text_color(muted).child(text.text.clone());
        let shown = match text.action.is_some() {
            true => shown
                .cursor_pointer()
                .hover(move |shown| shown.text_color(plain)),
            false => shown,
        };
        // The separator is drawn in the gap, which is exactly its width.
        let separator = (index > 0).then(|| {
            div()
                .absolute()
                .left(-gap)
                .text_color(muted)
                .child(ABOVE_SEPARATOR)
        });
        div()
            .flex_none()
            .relative()
            .ml(left)
            .children(separator)
            .child(shown)
    };
    texts.enumerate().map(text).collect()
}

/// The row of the text the position at byte `column` of `line` is drawn in, and how far
/// across that row: `text` is the line's, `measure` its measure and `insets` the texts put
/// inside it. With the rows of the text, the width they are wrapped at if they are, and
/// the tab size.
fn row_place(
    (rows, wrap_width, tab_size): (&WrapMap, Option<usize>, usize),
    insets: &[(usize, usize)],
    line: usize,
    column: usize,
    text: &str,
    measure: &LineMeasure,
) -> (usize, Pixels) {
    let first = rows.first_row(line);
    let Some(width) = wrap_width.filter(|_| rows.rows_of(line) > 1) else {
        return (first, measure.x(column));
    };
    let breaks = line_breaks_with(text, width, tab_size, insets);
    let row = row_of_column(&breaks, column);
    let start = columns_of_row(&breaks, text.len(), row).start;
    (first + row, measure.x(column) - measure.x(start))
}

/// [`Editor::row_spans`] of a line `len` bytes long whose first row is `first` and that goes on in
/// new rows at `breaks`.
fn spans_of_rows(
    first: usize,
    breaks: &[usize],
    len: usize,
    columns: Range<usize>,
    measure: &LineMeasure,
) -> Vec<(usize, Pixels, Pixels)> {
    let from = row_of_column(breaks, columns.start);
    let to = row_of_column(breaks, columns.end.max(columns.start));
    let spans = (from..=to).filter_map(|row| {
        let of_row = columns_of_row(breaks, len, row);
        let start = columns.start.max(of_row.start);
        let end = columns.end.min(of_row.end).max(start);
        // Columns that end where a row begins have nothing in that row.
        if start == end && row != from {
            return None;
        }
        let origin = measure.x(of_row.start);
        // What is drawn there begins after the suggestion, if that is there too.
        let pushed = match start < end {
            true => measure.pushed(start),
            false => px(0.0),
        };
        Some((
            first + row,
            measure.x(start) + pushed - origin,
            measure.x(end) - origin,
        ))
    });
    spans.collect()
}

/// [`Editor::measure_line`], for an editor showing `buffer`, the text of `document`.
fn measure_line<'a>(
    buffer: &Buffer,
    document: &Document,
    (line, text): (usize, &'a str),
    char_width: Pixels,
    options: &EditorOptions,
    suggestion: Option<&'a Suggested>,
    window: &Window,
) -> LineMeasure<'a> {
    let measured = |text| LineMeasure::new(text, char_width, options, window);
    let decorations = &document.decorations;
    let drawn = suggestion.and_then(|it| it.drawn.as_ref());
    let drawn = drawn.filter(|it| it.line == line);
    if !decorations.has_inline() && drawn.is_none() {
        return measured(text);
    }
    let start = buffer.point_to_offset(Point::new(line, 0)).unwrap_or(0);
    let inline = decorations.inline_in(start, text.len()).into_iter();
    let insets = inline.map(|inline| {
        let column = text.floor_char_boundary(inline.offset.saturating_sub(start));
        // Measured like a line of its own: in the same font, at the same size.
        let width = LineMeasure::new(&inline.text, char_width, options, window).width();
        (column.min(text.len()), width)
    });
    let mut insets: Vec<_> = insets.collect();
    let Some(drawn) = drawn else {
        return measured(text).with_insets(insets);
    };
    let main = text.floor_char_boundary(drawn.column.min(text.len()));
    let width = |part: &str| LineMeasure::new(part, char_width, options, window).width();
    let (before, after): (Vec<_>, Vec<_>) = suggested_in(suggestion, line)
        .into_iter()
        .map(|(column, part)| (column.min(text.len()), width(part)))
        .partition(|(column, _)| drawn.rest.is_none() || *column <= main);
    let rest = drawn.rest.as_ref().map(|rest| {
        let from = insets.partition_point(|(column, _)| *column < main);
        let texts = insets.split_off(from).into_iter();
        let texts = texts.map(|(column, width)| (rest.column(column), width));
        let measure = measured(&rest.text).with_insets(texts.collect());
        after.iter().fold(measure, |measure, (column, width)| {
            measure.with_suggestion(rest.column(*column), *width)
        })
    });
    let own = if rest.is_some() { &text[..main] } else { text };
    let measure = measured(own).with_insets(insets);
    let measure = before.iter().fold(measure, |measure, (column, width)| {
        measure.with_suggestion(*column, *width)
    });
    match rest {
        Some(rest) => measure.with_rest(rest),
        None => measure,
    }
}

/// The texts put inside lines, as the rows count them: see [`Editor::insets`].
pub(crate) type Insets = BTreeMap<usize, Vec<(usize, usize)>>;

impl EventEmitter<EditorEvent> for Editor {}
impl EventEmitter<crate::decorations::DecorationClicked> for Editor {}

impl Focusable for Editor {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::settings::{CURSOR_BLINK_INTERVAL, LINE_HEIGHT};
    use gpui::{
        Entity, Modifiers, ScrollDelta, TestAppContext, TouchPhase, VisualTestContext, point,
    };

    const SOURCE: &str =
        "fn main() {\n\tlet greeting = \"hello\";\n\n\tprintln!(\"{greeting}\");\n}\n";

    pub(crate) fn open_editor<'a>(
        text: &str,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Editor>, &'a mut VisualTestContext) {
        let buffer = Buffer::from(text);
        open(cx, |window, cx| Editor::new(buffer, window, cx))
    }

    /// Opens a window showing the editor that `build` makes, with the theme and the real
    /// key bindings in place.
    fn open(
        cx: &mut TestAppContext,
        build: impl FnOnce(&mut Window, &mut Context<Editor>) -> Editor,
    ) -> (Entity<Editor>, &mut VisualTestContext) {
        init(cx);
        // Opening a window draws the view once; a panic while rendering fails the test.
        cx.add_window_view(build)
    }

    /// The theme and the real key bindings, as the app has them.
    fn init(cx: &mut TestAppContext) {
        cx.update(|cx| {
            xm_theme::init(cx);
            let mut registry = xm_actions::ActionRegistry::new();
            crate::register_actions(&mut registry).unwrap();
            crate::bind_default_keys(xm_actions::Keymap::new())
                .install(&registry, cx)
                .unwrap();
        });
    }

    /// An editor in a box shorter than the window, like a pane under a split or above the
    /// bottom dock.
    struct ShortBox(Entity<Editor>);

    impl Render for ShortBox {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(div().h(px(200.0)).flex().child(self.0.clone()))
        }
    }

    #[gpui::test]
    fn an_editor_opened_at_a_line_shows_it_in_a_box_shorter_than_the_window(
        cx: &mut TestAppContext,
    ) {
        init(cx);
        let line = 30;
        let (short_box, cx) = cx.add_window_view(|window, cx| {
            ShortBox(cx.new(|cx| {
                let mut editor = Editor::new(Buffer::from("x\n".repeat(100).as_str()), window, cx);
                // Where Go to File or a Search result puts the cursor, before any render.
                let offset = line * 2;
                editor.jump_to(Selection::cursor(offset), cx);
                editor
            }))
        });
        cx.run_until_parked();
        let editor = short_box.read_with(cx, |short_box, _| short_box.0.clone());
        let (area, (_, y)) = (
            editor.read_with(cx, |e, _| e.text_area),
            scroll_of(&editor, cx),
        );
        assert!(area.height < px(201.0), "the box is {area:?}");
        let (top, height) = (line as f32 * f32::from(LINE_HEIGHT), f32::from(LINE_HEIGHT));
        // In the middle of the box, not of the window.
        let middle = y + f32::from(area.height) / 2.0;
        assert!((top + height / 2.0 - middle).abs() < 1.0);
    }

    /// Scrolls like a trackpad would: `dy` pixels down, `dx` pixels right.
    fn scroll_by(dx: f32, dy: f32, cx: &mut VisualTestContext) {
        cx.simulate_event(ScrollWheelEvent {
            position: point(px(200.0), px(200.0)),
            delta: ScrollDelta::Pixels(point(px(-dx), px(-dy))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
        });
        cx.run_until_parked();
    }

    fn scroll_of(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> (f32, f32) {
        editor.read_with(cx, |editor, _| (editor.scroll.x, editor.scroll.y))
    }

    /// Gives the editor the focus with a click on the line numbers, which does not move
    /// the cursor.
    pub(crate) fn click_in_the_editor(cx: &mut VisualTestContext) {
        cx.simulate_click(point(px(5.0), px(200.0)), Modifiers::default());
    }

    /// The point of the window `cells` cells into line `line` of an editor that is not
    /// scrolled: `(1, 4.5)` is the middle of the fifth cell of the second line.
    pub(crate) fn at(
        line: usize,
        cells: f32,
        editor: &Entity<Editor>,
        cx: &mut VisualTestContext,
    ) -> gpui::Point<Pixels> {
        editor.read_with(cx, |editor, _| {
            editor.text_origin + point(editor.char_width * cells, LINE_HEIGHT * (line as f32 + 0.5))
        })
    }

    /// A press and release of the left button, as the `clicks`-th click in a row.
    fn click(
        position: gpui::Point<Pixels>,
        clicks: usize,
        modifiers: Modifiers,
        cx: &mut VisualTestContext,
    ) {
        cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers,
            click_count: clicks,
            first_mouse: false,
        });
        cx.simulate_mouse_up(position, MouseButton::Left, modifiers);
    }

    const MOUSE_TEXT: &str = "one two\n\tthree four\nfive";
    // Offsets: `one two` 0..7; the tab at 8, `three` 9..14, `four` 15..19; `five` 20..24.
    // Cells of the second line: the tab fills 0..4, `three` 4..9, `four` 10..14.

    /// Wraps the lines of an editor, as the key does, and gives how many cells its rows are.
    fn wrap(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> usize {
        click_in_the_editor(cx);
        cx.simulate_keystrokes("alt-z");
        cx.run_until_parked();
        editor.read_with(cx, |editor, _| editor.wrap_width.unwrap())
    }

    fn drawn_rows(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<String> {
        editor.read_with(cx, |editor, _| editor.drawn_rows.borrow().clone())
    }

    #[gpui::test]
    fn a_long_line_is_drawn_in_rows_when_lines_are_wrapped(cx: &mut TestAppContext) {
        let long = "word ".repeat(300);
        let (editor, cx) = open_editor(&format!("{long}\n\tend"), cx);
        assert_eq!(drawn_rows(&editor, cx), [long.as_str(), "    end"]);
        scroll_by(500.0, 0.0, cx);
        assert_eq!(scroll_of(&editor, cx).0, 500.0);

        // As wide as the editor, and nothing to scroll across.
        let width = wrap(&editor, cx);
        let area = editor.read_with(cx, |editor, _| editor.text_area.width / editor.char_width);
        assert!(width > 20 && (width as f32) < area && area < width as f32 + 2.0);
        let rows = drawn_rows(&editor, cx);
        let of_line = 1500usize.div_ceil(width - width % 5);
        assert_eq!(rows.len(), of_line + 1);
        assert!(rows.iter().all(|row| row.len() <= width));
        assert_eq!(
            (rows[..of_line].concat(), rows[of_line].as_str()),
            (long, "    end")
        );
        assert_eq!(scroll_of(&editor, cx), (0.0, 0.0));
        scroll_by(500.0, 0.0, cx);
        assert_eq!(scroll_of(&editor, cx).0, 0.0);
        // Down, the last row can be brought to the top, as the last line can.
        scroll_by(0.0, 1e6, cx);
        assert_eq!(
            scroll_of(&editor, cx).1,
            of_line as f32 * f32::from(LINE_HEIGHT)
        );
        assert_eq!(drawn_rows(&editor, cx), ["    end"]);
        assert_eq!(
            editor.read_with(cx, |editor, _| editor.visible_lines()),
            1..2
        );

        // And back: the line at the top stays there.
        cx.simulate_keystrokes("alt-z");
        cx.run_until_parked();
        assert_eq!(scroll_of(&editor, cx).1, f32::from(LINE_HEIGHT));
        assert_eq!(drawn_rows(&editor, cx), ["    end"]);
    }

    #[gpui::test]
    fn a_click_on_a_wrapped_line_goes_to_the_character_under_it(cx: &mut TestAppContext) {
        let long = "word ".repeat(300);
        let (editor, cx) = open_editor(&format!("{long}\nend"), cx);
        let width = wrap(&editor, cx);
        // How many bytes a row of the long line is: whole words.
        let row = width - width % 5;
        let after = |row, cells, clicks, cx: &mut VisualTestContext| {
            click(
                at(row, cells, &editor, cx),
                clicks,
                Modifiers::default(),
                cx,
            );
            selected(&editor, cx)
        };
        assert_eq!(after(0, 2.2, 1, cx), (2, 2));
        assert_eq!(after(1, 2.2, 1, cx), (row + 2, row + 2));
        assert_eq!(after(2, 0.0, 1, cx), (2 * row, 2 * row));
        // Past the end of a row is its last place, not the start of the next row.
        assert_eq!(
            after(1, width as f32 + 0.5, 1, cx),
            (2 * row - 1, 2 * row - 1)
        );
        assert_eq!(after(3, 6.5, 2, cx), (3 * row + 5, 3 * row + 9));
        // With shift, from there to the row below: the selection goes over the break.
        let down = at(4, 1.0, &editor, cx);
        click(down, 1, Modifiers::shift(), cx);
        assert_eq!(selected(&editor, cx), (3 * row + 5, 4 * row + 1));
        // The line after it is where its rows end.
        let rows = 1500usize.div_ceil(row);
        assert_eq!(after(rows, 1.2, 1, cx), (1502, 1502));
        assert_eq!(after(rows + 5, 1.2, 1, cx), (1502, 1502));
    }

    #[gpui::test]
    fn a_stretch_of_a_wrapped_line_is_a_stretch_of_each_of_its_rows(cx: &mut TestAppContext) {
        let long = "word ".repeat(300);
        let (editor, cx) = open_editor(&format!("{long}\nend"), cx);
        let width = wrap(&editor, cx);
        let row = width - width % 5;
        let rows = 1500usize.div_ceil(row);
        let spans = |line: usize, columns: Range<usize>, cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                let editor = editor.read(cx);
                let text = editor.buffer.line_text(line).unwrap();
                let measure = editor.measure_line(line, &text, editor.char_width, window, cx);
                let spans = editor.row_spans(line, columns, &text, &measure);
                let cells = |x: Pixels| (x / editor.char_width).round() as usize;
                let spans = spans.into_iter();
                spans
                    .map(|(row, from, to)| (row, cells(from), cells(to)))
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(spans(0, 2..4, cx), [(0, 2, 4)]);
        // Over a break: the end of one row and the start of the next.
        assert_eq!(
            spans(0, row - 3..row + 4, cx),
            [(0, row - 3, row), (1, 0, 4)]
        );
        // Up to a break is all in the row before it; from it, all in the row it begins.
        assert_eq!(spans(0, row - 3..row, cx), [(0, row - 3, row)]);
        assert_eq!(spans(0, row..row + 1, cx), [(1, 0, 1)]);
        assert_eq!(spans(0, 2 * row..2 * row, cx), [(2, 0, 0)]);
        assert_eq!(spans(0, 0..2 * row + 1, cx).len(), 3);
        // The line after it begins where its rows end.
        assert_eq!(spans(1, 1..3, cx), [(rows, 1, 3)]);
        // Only the rows that are drawn have a place.
        let tops = editor.read_with(cx, |editor, _| (editor.row_top(1), editor.row_top(9999)));
        assert_eq!(tops, (Some(LINE_HEIGHT), None));
    }

    #[gpui::test]
    fn the_view_follows_the_cursor_to_its_row(cx: &mut TestAppContext) {
        let line = "word ".repeat(300);
        let (editor, cx) = open_editor(&format!("{line}\n").repeat(20), cx);
        let width = wrap(&editor, cx);
        let rows = 1500usize.div_ceil(width - width % 5);
        // The end of the sixteenth line is in its last row, far below what sixteen lines take.
        editor.update(cx, |editor, cx| {
            editor.jump_to(Selection::cursor(16 * 1501 - 1), cx)
        });
        cx.run_until_parked();
        let (height, y) = (
            editor.read_with(cx, |editor, _| f32::from(editor.text_area.height)),
            scroll_of(&editor, cx).1,
        );
        let top = (16 * rows - 1) as f32 * f32::from(LINE_HEIGHT);
        assert!(y <= top && top + f32::from(LINE_HEIGHT) <= y + height);
        assert!(top > height, "the text is too short for this test");
    }

    #[gpui::test]
    fn a_click_on_a_character_of_several_code_points_goes_to_its_nearer_edge(
        cx: &mut TestAppContext,
    ) {
        // A flag is two code points of four bytes. The text system of the tests draws such
        // a code point two cells wide, so the flag is cells 0..4 and `x` is cell 4.
        let (editor, cx) = open_editor("🇪🇸x", cx);
        let mut after = |cells, clicks| {
            click(at(0, cells, &editor, cx), clicks, Modifiers::default(), cx);
            selected(&editor, cx)
        };
        assert_eq!(after(1.8, 1), (0, 0));
        assert_eq!(after(2.2, 1), (8, 8));
        assert_eq!(after(4.6, 1), (9, 9));
        assert_eq!(after(60.0, 1), (9, 9));
        // A double click anywhere on the flag selects the flag.
        assert_eq!(after(3.0, 2), (0, 8));
    }

    #[gpui::test]
    fn a_click_with_cmd_or_the_key_asks_for_the_definition(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor(MOUSE_TEXT, cx);
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        cx.update(|_, cx| {
            let asked = asked.clone();
            cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
                if let EditorEvent::DefinitionRequested(place) = event {
                    asked.borrow_mut().push(*place);
                }
            })
            .detach();
        });
        // The click puts the cursor there too; a plain one asks nothing.
        click(at(1, 6.1, &editor, cx), 1, Modifiers::default(), cx);
        click(at(0, 4.8, &editor, cx), 1, Modifiers::secondary_key(), cx);
        assert_eq!(selected(&editor, cx), (5, 5));
        assert_eq!(*asked.borrow(), [5]);
        // The key asks where the cursor is.
        cx.simulate_keystrokes("right f12");
        assert_eq!(*asked.borrow(), [5, 6]);
    }

    #[gpui::test]
    fn a_click_places_the_cursor_and_shift_click_extends(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor(MOUSE_TEXT, cx);
        let none = Modifiers::default();
        let mut after = |line, cells, modifiers| {
            click(at(line, cells, &editor, cx), 1, modifiers, cx);
            selected(&editor, cx)
        };
        // The nearest place between two characters.
        assert_eq!(after(0, 4.2, none), (4, 4));
        assert_eq!(after(0, 4.8, none), (5, 5));
        // A tab is one character, four cells wide.
        assert_eq!(after(1, 1.0, none), (8, 8));
        assert_eq!(after(1, 3.0, none), (9, 9));
        assert_eq!(after(1, 6.1, none), (11, 11));
        // Past the end of a line, and below the last line.
        assert_eq!(after(0, 60.0, none), (7, 7));
        assert_eq!(after(9, 2.1, none), (22, 22));

        assert_eq!(after(0, 1.1, none), (1, 1));
        assert_eq!(after(1, 6.1, Modifiers::shift()), (1, 11));
        assert_eq!(after(0, 0.0, Modifiers::shift()), (1, 0));
        // The click also gave the editor the focus.
        cx.simulate_input("x");
        assert_eq!(
            editor.read_with(cx, |editor, _| editor.buffer.text().len()),
            24
        );
    }

    #[gpui::test]
    fn dragging_selects_even_outside_the_editor(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor(MOUSE_TEXT, cx);
        let none = Modifiers::default();
        let left = MouseButton::Left;

        let inside = at(1, 6.1, &editor, cx);
        let start = at(0, 1.1, &editor, cx);

        // Moving without a button pressed does nothing.
        cx.simulate_mouse_move(inside, None, none);
        assert_eq!(selected(&editor, cx), (0, 0));

        cx.simulate_mouse_down(start, left, none);
        cx.simulate_mouse_move(inside, left, none);
        assert_eq!(selected(&editor, cx), (1, 11));
        // Over the line numbers, then above and left of the whole window.
        cx.simulate_mouse_move(point(px(2.0), px(50.0)), left, none);
        assert_eq!(selected(&editor, cx), (1, 20));
        cx.simulate_mouse_move(point(px(-40.0), px(-40.0)), left, none);
        assert_eq!(selected(&editor, cx), (1, 0));

        // After the release, the mouse is free again.
        cx.simulate_mouse_up(point(px(-40.0), px(-40.0)), left, none);
        cx.simulate_mouse_move(inside, None, none);
        assert_eq!(selected(&editor, cx), (1, 0));
    }

    #[gpui::test]
    fn a_double_click_selects_a_word_and_a_triple_click_a_line(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor(MOUSE_TEXT, cx);
        let mut after = |line, cells, clicks| {
            click(
                at(line, cells, &editor, cx),
                clicks,
                Modifiers::default(),
                cx,
            );
            selected(&editor, cx)
        };
        assert_eq!(after(1, 5.0, 2), (9, 14));
        // The word is the one under the pointer, even on the far half of its last letter,
        // where a single click would put the cursor after it.
        assert_eq!(after(1, 8.9, 2), (9, 14));
        assert_eq!(after(1, 9.5, 2), (14, 15)); // the space
        assert_eq!(after(1, 60.0, 2), (15, 19)); // past the end: the last word
        // Three clicks: the line and its ending; the last line has none.
        assert_eq!(after(1, 5.0, 3), (8, 20));
        assert_eq!(after(2, 1.0, 3), (20, 24));
    }

    /// Presses the keys and returns where the cursor ends up.
    fn head_after(keys: &str, editor: &Entity<Editor>, cx: &mut VisualTestContext) -> usize {
        cx.simulate_keystrokes(keys);
        editor.read_with(cx, |editor, _| editor.selection().head())
    }

    #[gpui::test]
    fn clicking_focuses_the_editor_and_keys_only_work_with_focus(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor(SOURCE, cx);
        let is_focused = |cx: &mut VisualTestContext| {
            editor.update_in(cx, |editor, window, _| {
                editor.focus_handle.is_focused(window)
            })
        };
        assert!(!is_focused(cx));
        assert_eq!(head_after("right down", &editor, cx), 0);

        click_in_the_editor(cx);
        assert!(is_focused(cx));
        assert_eq!(head_after("right", &editor, cx), 1);
    }

    /// GPUI's test clock only moves when told to, so this takes no real time.
    #[gpui::test]
    fn the_cursor_blinks_while_the_editor_has_the_focus(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor(SOURCE, cx);
        // (is the blink timer running, is the cursor in the hidden half of a blink)
        let state = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, _| {
                (editor.blink_task.is_some(), editor.cursor_hidden)
            })
        };
        let wait = |milliseconds: u64, cx: &mut VisualTestContext| {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(milliseconds));
            cx.run_until_parked();
        };
        assert_eq!(CURSOR_BLINK_INTERVAL.as_millis(), 500);
        // Focus changes are only reported in the active window; a test window starts
        // inactive.
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        assert_eq!(state(cx), (false, false));

        click_in_the_editor(cx);
        assert_eq!(state(cx), (true, false));
        wait(500, cx);
        assert_eq!(state(cx), (true, true));
        wait(500, cx);
        assert_eq!(state(cx), (true, false));

        // Halfway through the hidden half, a key shows the cursor at once...
        wait(750, cx);
        assert_eq!(state(cx), (true, true));
        cx.simulate_keystrokes("right");
        assert_eq!(state(cx), (true, false));
        // ...and it stays solid for a whole interval from the key press, not from the old
        // rhythm (which would have flipped it 250 ms later).
        wait(400, cx);
        assert_eq!(state(cx), (true, false));
        wait(100, cx);
        assert_eq!(state(cx), (true, true));

        // Without the focus there is no timer, and nothing changes any more.
        cx.update(|window, _| window.blur());
        cx.run_until_parked();
        assert_eq!(state(cx), (false, false));
        wait(2000, cx);
        assert_eq!(state(cx), (false, false));
    }

    #[gpui::test]
    fn the_editor_reports_when_it_becomes_modified_or_unmodified(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("ab", cx);
        click_in_the_editor(cx);
        // Every event received, as the answer of `is_modified` at that moment.
        let reported = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let _subscription = cx.update(|_, cx| {
            let reported = reported.clone();
            cx.subscribe(&editor, move |editor, event: &EditorEvent, cx| {
                if *event == EditorEvent::ModifiedChanged {
                    reported.borrow_mut().push(editor.read(cx).is_modified(cx));
                }
            })
        });
        let mut after = |act: &dyn Fn(&mut VisualTestContext)| {
            act(cx);
            cx.run_until_parked();
            let modified = editor.read_with(cx, |editor, cx| editor.is_modified(cx));
            (modified, std::mem::take(&mut *reported.borrow_mut()))
        };
        let no_event = Vec::<bool>::new();

        // Moving the cursor changes nothing.
        assert_eq!(
            after(&|cx| cx.simulate_keystrokes("right")),
            (false, no_event.clone())
        );
        // The first change is reported, the following ones are not.
        assert_eq!(after(&|cx| cx.simulate_input("x")), (true, vec![true]));
        assert_eq!(
            after(&|cx| cx.simulate_input("y")),
            (true, no_event.clone())
        );
        // Back to the opened text by hand: not modified any more.
        assert_eq!(
            after(&|cx| cx.simulate_keystrokes("backspace")),
            (true, no_event.clone())
        );
        assert_eq!(
            after(&|cx| cx.simulate_keystrokes("backspace")),
            (false, vec![false])
        );

        // Saving makes the current text the reference.
        assert_eq!(after(&|cx| cx.simulate_input("z")), (true, vec![true]));
        let save =
            |cx: &mut VisualTestContext| editor.update(cx, |editor, cx| editor.mark_saved(cx));
        assert_eq!(after(&save), (false, vec![false]));
        assert_eq!(after(&save), (false, no_event));
        assert_eq!(
            after(&|cx| cx.simulate_keystrokes("backspace")),
            (true, vec![true])
        );
    }

    #[gpui::test]
    fn editors_of_the_same_document_show_the_same_text(cx: &mut TestAppContext) {
        let (first, cx) = open_editor("one two", cx);
        click_in_the_editor(cx);
        // A second editor on the same document, with its cursor before "two".
        let second = cx.update(|window, cx| {
            let document = first.read(cx).document().clone();
            cx.new(|cx| {
                let mut editor = Editor::for_document(document, window, cx);
                editor.selections = Selection::cursor(4).into();
                editor
            })
        });
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let _subscription = cx.update(|_, cx| {
            let events = events.clone();
            cx.subscribe(&second, move |_, event: &EditorEvent, _| {
                events.borrow_mut().push(event.clone())
            })
        });
        // (text, cursor, modified) of an editor.
        let state = |editor: &Entity<Editor>, cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, cx| {
                let text = editor.buffer().text();
                (text, editor.selection().head(), editor.is_modified(cx))
            })
        };
        let state_of = |text: &str, cursor, modified| (text.to_string(), cursor, modified);

        // Typed in the first: the second has it too, and its cursor stays before "two".
        cx.simulate_keystrokes("cmd-left");
        cx.simulate_input("0 ");
        assert_eq!(state(&first, cx), state_of("0 one two", 2, true));
        assert_eq!(state(&second, cx), state_of("0 one two", 6, true));
        use EditorEvent::{Edited, ModifiedChanged};
        assert_eq!(events.take(), [ModifiedChanged, Edited, Edited]);

        // Typed in the second, after the first's cursor: that cursor does not move.
        second.update(cx, |editor, cx| editor.insert("and ", cx));
        cx.run_until_parked();
        assert_eq!(state(&first, cx), state_of("0 one and two", 2, true));
        assert_eq!(state(&second, cx), state_of("0 one and two", 10, true));

        // The history is the document's: the first undoes what the second typed. An undo
        // can be several changes, so the other cursor is only kept inside the text.
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(state(&first, cx).0, "0 one two");
        assert_eq!(state(&second, cx), state_of("0 one two", 9, true));
        // Saving through either makes both unmodified.
        second.update(cx, |editor, cx| editor.mark_saved(cx));
        cx.run_until_parked();
        assert!(!state(&first, cx).2 && !state(&second, cx).2);
    }

    #[gpui::test]
    fn keys_move_the_cursor(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("one two\nthree four\nfive", cx);
        //                               0       8           19
        click_in_the_editor(cx);
        let mut after = |keys| head_after(keys, &editor, cx);
        assert_eq!(after("right right"), 2);
        assert_eq!(after("left"), 1);
        assert_eq!(after("alt-right"), 3);
        assert_eq!(after("alt-right"), 7);
        assert_eq!(after("alt-left"), 4);
        assert_eq!(after("down"), 12);
        assert_eq!(after("up"), 4);
        assert_eq!(after("cmd-right"), 7);
        assert_eq!(after("cmd-left"), 0);
        assert_eq!(after("end"), 7);
        assert_eq!(after("home"), 0);
        assert_eq!(after("cmd-down"), 23);
        assert_eq!(after("cmd-up"), 0);
    }

    /// (anchor, head) of the selection.
    fn selected(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> (usize, usize) {
        editor.read_with(cx, |editor, _| {
            (editor.selection().anchor(), editor.selection().head())
        })
    }

    #[gpui::test]
    fn shift_with_a_movement_key_extends_the_selection(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("one two\nthree four\nfive", cx);
        //                               0       8           19
        click_in_the_editor(cx);
        let mut after = |keys| {
            cx.simulate_keystrokes(keys);
            selected(&editor, cx)
        };
        assert_eq!(after("right shift-right shift-right"), (1, 3));
        assert_eq!(after("shift-left"), (1, 2));
        assert_eq!(after("alt-shift-right"), (1, 3));
        assert_eq!(after("shift-down"), (1, 11));
        assert_eq!(after("shift-end"), (1, 18));
        assert_eq!(after("shift-home"), (1, 8));
        assert_eq!(after("cmd-shift-right"), (1, 18));
        assert_eq!(after("alt-shift-left"), (1, 14));
        assert_eq!(after("cmd-shift-down"), (1, 23));
        // The head can cross the anchor: the selection is then backwards.
        assert_eq!(after("cmd-shift-up"), (1, 0));
        assert_eq!(after("shift-up"), (1, 0));
        assert_eq!(after("cmd-shift-left"), (1, 0));
        // A plain arrow ends the selection, at the edge on that side.
        assert_eq!(after("shift-right shift-right shift-right right"), (3, 3));
    }

    #[gpui::test]
    fn typing_and_deleting_replace_the_selection(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("hello world", cx);
        click_in_the_editor(cx);
        let text =
            |cx: &mut VisualTestContext| editor.read_with(cx, |editor, _| editor.buffer.text());

        cx.simulate_keystrokes("alt-shift-right");
        cx.simulate_input("X");
        assert_eq!(
            (text(cx), selected(&editor, cx)),
            ("X world".into(), (1, 1))
        );

        // Backspace and delete remove what is selected and nothing more, whichever way it
        // was selected.
        cx.simulate_keystrokes("shift-right shift-right backspace");
        assert_eq!((text(cx), selected(&editor, cx)), ("Xorld".into(), (1, 1)));
        cx.simulate_keystrokes("shift-left delete");
        assert_eq!((text(cx), selected(&editor, cx)), ("orld".into(), (0, 0)));
        cx.simulate_keystrokes("shift-right shift-right enter");
        assert_eq!((text(cx), selected(&editor, cx)), ("\nld".into(), (1, 1)));
    }

    #[gpui::test]
    fn select_all_selects_everything_without_scrolling(cx: &mut TestAppContext) {
        let text = "line\n".repeat(500);
        let (editor, cx) = open_editor(&text, cx);
        click_in_the_editor(cx);

        cx.simulate_keystrokes("cmd-a");
        assert_eq!(selected(&editor, cx), (0, text.len()));
        assert_eq!(scroll_of(&editor, cx), (0.0, 0.0));

        cx.simulate_input("x");
        assert_eq!(editor.read_with(cx, |editor, _| editor.buffer.text()), "x");
    }

    /// (text, anchor, head)
    fn text_and_selection(
        editor: &Entity<Editor>,
        cx: &mut VisualTestContext,
    ) -> (String, usize, usize) {
        let (anchor, head) = selected(editor, cx);
        (
            editor.read_with(cx, |editor, _| editor.buffer.text()),
            anchor,
            head,
        )
    }

    fn pause(cx: &mut VisualTestContext) {
        cx.executor().advance_clock(CURSOR_BLINK_INTERVAL);
        cx.run_until_parked();
    }

    #[gpui::test]
    fn undo_and_redo_go_through_typing_step_by_step(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("", cx);
        click_in_the_editor(cx);
        let after = |keys: &str, cx: &mut VisualTestContext| {
            cx.simulate_keystrokes(keys);
            text_and_selection(&editor, cx)
        };
        // Nothing to undo yet.
        assert_eq!(after("cmd-z", cx), ("".into(), 0, 0));

        // Three steps: typing, typing after a pause, typing after moving the cursor.
        cx.simulate_input("one");
        pause(cx);
        cx.simulate_input("two");
        cx.simulate_keystrokes("left right");
        cx.simulate_input("3");
        assert_eq!(after("cmd-z", cx), ("onetwo".into(), 6, 6));
        assert_eq!(after("cmd-z", cx), ("one".into(), 3, 3));
        assert_eq!(after("cmd-shift-z", cx), ("onetwo".into(), 6, 6));
        assert_eq!(after("cmd-z cmd-z", cx), ("".into(), 0, 0));
        // Back to the text it was opened with: not modified any more.
        assert!(!editor.read_with(cx, |editor, cx| editor.is_modified(cx)));
        assert_eq!(
            after("cmd-shift-z cmd-shift-z cmd-shift-z", cx),
            ("onetwo3".into(), 7, 7)
        );
        assert_eq!(after("cmd-shift-z", cx), ("onetwo3".into(), 7, 7));

        // Typing over a selection: undo brings back the text and the selection.
        cx.simulate_keystrokes("shift-left shift-left");
        cx.simulate_input("x");
        assert_eq!(after("cmd-z", cx), ("onetwo3".into(), 7, 5));
    }

    #[gpui::test]
    fn a_composed_character_is_undone_with_the_typing_around_it(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("", cx);
        click_in_the_editor(cx);
        cx.simulate_input("caf");
        editor.update_in(cx, |editor, window, cx| {
            use gpui::EntityInputHandler;
            editor.replace_and_mark_text_in_range(None, "´", Some(1..1), window, cx);
            editor.replace_text_in_range(None, "é", window, cx);
        });
        cx.simulate_input("s");
        assert_eq!(text_and_selection(&editor, cx), ("cafés".into(), 6, 6));
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_and_selection(&editor, cx), ("".into(), 0, 0));
    }

    #[gpui::test]
    fn copy_cut_and_paste_use_the_system_clipboard(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("one two\nthree\n", cx);
        click_in_the_editor(cx);
        let clipboard =
            |cx: &mut VisualTestContext| cx.read_from_clipboard().and_then(|item| item.text());
        let after = |keys: &str, cx: &mut VisualTestContext| {
            cx.simulate_keystrokes(keys);
            text_and_selection(&editor, cx)
        };

        // Copy leaves the text and the selection alone.
        assert_eq!(
            after("alt-shift-right cmd-c", cx),
            ("one two\nthree\n".into(), 0, 3)
        );
        assert_eq!(clipboard(cx), Some("one".into()));
        // Paste replaces the selection, here the word after it.
        assert_eq!(
            after("right alt-shift-right cmd-v", cx),
            ("oneone\nthree\n".into(), 6, 6)
        );
        assert_eq!(after("cmd-v", cx), ("oneoneone\nthree\n".into(), 9, 9));
        // Each paste is undone by itself.
        assert_eq!(after("cmd-z", cx), ("oneone\nthree\n".into(), 6, 6));

        assert_eq!(
            after("shift-left shift-left shift-left cmd-x", cx),
            ("one\nthree\n".into(), 3, 3)
        );
        assert_eq!(clipboard(cx), Some("one".into()));
        assert_eq!(after("cmd-z", cx), ("oneone\nthree\n".into(), 6, 3));

        // With nothing selected, copy and cut take the whole line and its ending.
        assert_eq!(after("down cmd-c", cx), ("oneone\nthree\n".into(), 10, 10));
        assert_eq!(clipboard(cx), Some("three\n".into()));
        assert_eq!(after("up cmd-x", cx), ("three\n".into(), 0, 0));
        assert_eq!(clipboard(cx), Some("oneone\n".into()));
        assert_eq!(
            after("cmd-v cmd-v", cx),
            ("oneone\noneone\nthree\n".into(), 14, 14)
        );

        // An empty line at the end has nothing to copy: the clipboard keeps what it had.
        assert_eq!(
            after("cmd-down cmd-c", cx),
            ("oneone\noneone\nthree\n".into(), 20, 20)
        );
        assert_eq!(clipboard(cx), Some("oneone\n".into()));
    }

    #[gpui::test]
    fn the_selection_is_given_and_replaced_in_one_step(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("one two\nthree\n", cx);
        click_in_the_editor(cx);
        let selected =
            |cx: &mut VisualTestContext| editor.read_with(cx, |editor, _| editor.selected_text());
        let replace = |text: &str, cx: &mut VisualTestContext| {
            editor.update(cx, |editor, cx| editor.replace_selection(text, cx));
            text_and_selection(&editor, cx).0
        };
        assert_eq!(selected(cx), None);
        cx.simulate_input("x");
        cx.simulate_keystrokes("alt-shift-right");
        assert_eq!(selected(cx).as_deref(), Some("one"));
        assert_eq!(replace("ONE", cx), "xONE two\nthree\n");
        // What was typed before is another step.
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_and_selection(&editor, cx).0, "xone two\nthree\n");

        // Several selections: a line each, both ways.
        let mut two = Selections::from(Selection::new(0, 1));
        two.add(Selection::new(9, 14));
        editor.update(cx, |editor, cx| editor.set_selections(two, cx));
        assert_eq!(selected(cx).as_deref(), Some("x\nthree"));
        assert_eq!(replace("X\nTHREE", cx), "Xone two\nTHREE\n");
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_and_selection(&editor, cx).0, "xone two\nthree\n");
    }

    #[gpui::test]
    fn lines_have_labels_in_place_of_their_numbers(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("one\ntwo\nthree", cx);
        let width = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| editor.gutter_width)
        };
        let labels = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |it, _| {
                [0, 1, 2].map(|line| it.line_label(line).to_string())
            })
        };
        assert_eq!(labels(cx), ["1", "2", "3"]);
        let numbers = width(cx);
        let given = vec!["12   ".into(), "   13".into()];
        editor.update(cx, |editor, cx| editor.set_line_labels(Some(given), cx));
        assert_eq!(labels(cx), ["12   ", "   13", ""]);
        assert!(width(cx) > numbers);
        editor.update(cx, |editor, cx| editor.set_line_labels(None, cx));
        assert_eq!(
            (labels(cx), width(cx)),
            (["1", "2", "3"].map(String::from), numbers)
        );
    }

    #[gpui::test]
    fn a_read_only_editor_is_read_selected_and_copied_but_not_written(cx: &mut TestAppContext) {
        let text = "one two\nthree\n";
        let (editor, cx) = open_editor(text, cx);
        editor.update(cx, |editor, _| editor.set_read_only(true));
        click_in_the_editor(cx);
        let clipboard =
            |cx: &mut VisualTestContext| cx.read_from_clipboard().and_then(|item| item.text());
        let after = |keys: &str, cx: &mut VisualTestContext| {
            cx.simulate_keystrokes(keys);
            text_and_selection(&editor, cx)
        };

        // The cursor moves and selects, and what is selected can be copied.
        assert_eq!(after("cmd-up alt-shift-right", cx), (text.into(), 0, 3));
        assert_eq!(after("cmd-c", cx), (text.into(), 0, 3));
        assert_eq!(clipboard(cx), Some("one".into()));
        // Nothing writes: keys that type or delete, paste, undo. Cut copies.
        assert_eq!(
            after("x enter backspace delete tab", cx),
            (text.into(), 0, 3)
        );
        assert_eq!(after("cmd-v cmd-z cmd-shift-z", cx), (text.into(), 0, 3));
        cx.simulate_input("typed");
        assert_eq!(
            after("right alt-shift-right cmd-x", cx),
            (text.into(), 3, 7)
        );
        assert_eq!(clipboard(cx), Some(" two".into()));
        assert_eq!(after("cmd-a", cx), (text.into(), 0, text.len()));
        editor.read_with(cx, |editor, cx| assert!(!editor.is_modified(cx)));

        // Its owner writes through the document, and it shows that.
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        document.update(cx, |document, cx| {
            document.reload("one two\nthree\nfour\n", cx)
        });
        assert_eq!(after("cmd-down", cx).0, "one two\nthree\nfour\n");

        // Written in again once it is no longer read-only.
        editor.update(cx, |editor, _| editor.set_read_only(false));
        assert_eq!(after("x", cx).0, "one two\nthree\nfour\nx");
    }

    #[gpui::test]
    fn the_view_can_be_kept_at_the_end_of_a_growing_text(cx: &mut TestAppContext) {
        let lines = |count: usize| "line\n".repeat(count);
        init(cx);
        let (boxed, cx) = cx.add_window_view(|window, cx| {
            let buffer = Buffer::from(lines(3).as_str());
            ShortBox(cx.new(|cx| Editor::new(buffer, window, cx)))
        });
        let editor = boxed.read_with(cx, |boxed, _| boxed.0.clone());
        let grow = |count: usize, cx: &mut VisualTestContext| {
            let document = editor.read_with(cx, |editor, _| editor.document().clone());
            document.update(cx, |document, cx| document.reload(&lines(count), cx));
            cx.run_until_parked();
        };
        let state = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| (editor.shows_end(), editor.scroll.y))
        };
        // The box is 200 high: ten lines. A short text shows its end without scrolling.
        let line = f32::from(LINE_HEIGHT);
        assert_eq!(state(cx), (true, 0.0));
        editor.update(cx, |editor, cx| editor.scroll_to_end(cx));
        assert_eq!(state(cx), (true, 0.0));

        // Grown past the box, its end is out of view until it is asked for: then the last
        // line, the empty one after the last line end, is the bottom one.
        grow(50, cx);
        assert_eq!(state(cx), (false, 0.0));
        editor.update(cx, |editor, cx| editor.scroll_to_end(cx));
        assert_eq!(state(cx), (true, 51.0 * line - 200.0));
        // Scrolled back by the user, it no longer shows the end.
        scroll_by(0.0, -3.0 * line, cx);
        assert_eq!(state(cx), (false, 48.0 * line - 200.0));
    }

    #[gpui::test]
    fn a_single_line_editor_stays_on_one_line(cx: &mut TestAppContext) {
        let (field, cx) = open(cx, Editor::single_line);
        let edits = std::rc::Rc::new(std::cell::Cell::new(0));
        let _subscription = cx.update(|_, cx| {
            let edits = edits.clone();
            cx.subscribe(&field, move |_, event: &EditorEvent, _| {
                if *event == EditorEvent::Edited {
                    edits.set(edits.get() + 1);
                }
            })
        });
        // It is one row at the top of the window: a click there gives it the focus.
        let first_cell = at(0, 0.0, &field, cx);
        click(first_cell, 1, Modifiers::default(), cx);

        cx.simulate_input("ab");
        assert_eq!(text_and_selection(&field, cx), ("ab".into(), 2, 2));
        assert_eq!(edits.get(), 2);
        // Enter, tab, up and down are not for a text field: nothing happens here.
        cx.simulate_keystrokes("enter tab up down shift-up");
        assert_eq!(text_and_selection(&field, cx), ("ab".into(), 2, 2));
        // The rest works as in any editor.
        cx.simulate_keystrokes("left shift-left backspace");
        assert_eq!(text_and_selection(&field, cx), ("b".into(), 0, 0));
        // Pasted lines are joined.
        cx.write_to_clipboard(ClipboardItem::new_string("one\ntwo\r\n".into()));
        cx.simulate_keystrokes("cmd-v");
        assert_eq!(text_and_selection(&field, cx), ("one two  b".into(), 9, 9));
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_and_selection(&field, cx), ("b".into(), 0, 0));
    }

    #[gpui::test]
    fn the_view_scrolls_to_keep_the_cursor_visible(cx: &mut TestAppContext) {
        let line_height = f32::from(LINE_HEIGHT);
        let text = format!("{}\n{}", "short\n".repeat(500), "x".repeat(2000));
        let (editor, cx) = open_editor(&text, cx);
        click_in_the_editor(cx);
        let viewport = editor.read_with(cx, |editor, _| editor.text_area);
        // Whether the cursor's line is fully inside the view, for a line number.
        let line_is_visible = |line: usize, (_, y): (f32, f32)| {
            let top = line as f32 * line_height;
            top >= y && top + line_height <= y + f32::from(viewport.height)
        };

        // Down, one line at a time, past the bottom of the view.
        cx.simulate_keystrokes(&"down ".repeat(100));
        let scroll = scroll_of(&editor, cx);
        assert!(scroll.1 > 0.0 && line_is_visible(100, scroll));

        // To the end of the buffer, which is also the end of a very long line.
        cx.simulate_keystrokes("cmd-down");
        let scroll = scroll_of(&editor, cx);
        assert!(line_is_visible(500, scroll));
        assert!(scroll.0 > 0.0);

        // And back: the start of the line, then the start of the buffer.
        cx.simulate_keystrokes("cmd-left");
        assert_eq!(scroll_of(&editor, cx).0, 0.0);
        cx.simulate_keystrokes("cmd-up");
        assert_eq!(scroll_of(&editor, cx), (0.0, 0.0));

        // The wheel can leave the cursor off screen; a key brings the view back to it.
        scroll_by(0.0, 3000.0, cx);
        cx.simulate_keystrokes("right");
        assert_eq!(scroll_of(&editor, cx), (0.0, 0.0));
    }

    #[gpui::test]
    fn a_jump_shows_its_line_in_the_middle_if_it_was_out_of_view(cx: &mut TestAppContext) {
        let line_height = f32::from(LINE_HEIGHT);
        let (editor, cx) = open_editor(&"x\n".repeat(500), cx);
        click_in_the_editor(cx);
        let jump = |line: usize, cx: &mut VisualTestContext| {
            editor.update(cx, |it, cx| it.jump_to(Selection::cursor(line * 2), cx));
            cx.run_until_parked();
            scroll_of(&editor, cx).1
        };
        let height = f32::from(editor.read_with(cx, |editor, _| editor.text_area).height);
        let middle = |line: usize| (line as f32 + 0.5) * line_height - height / 2.0;
        // Down, up, and to the end, which leaves room below.
        for line in [300, 100, 499] {
            assert!((jump(line, cx) - middle(line)).abs() < 1.0, "{line}");
        }
        // Not when it is in view already, nor above the start.
        let scroll = jump(300, cx);
        assert_eq!(jump(303, cx), scroll);
        assert_eq!(jump(1, cx), 0.0);
        // The keys go on row by row from there: past the edge, only as far as needed.
        let scroll = jump(300, cx);
        cx.simulate_keystrokes("down");
        assert_eq!(scroll_of(&editor, cx).1, scroll);
        cx.simulate_keystrokes(&"down ".repeat(60));
        let after = scroll_of(&editor, cx).1;
        assert!((after - (362.0 * line_height - height)).abs() < 1.0);
    }

    #[gpui::test]
    fn editor_opens_on_a_multi_line_string(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor(SOURCE, cx);
        editor.read_with(cx, |editor, _| {
            assert_eq!(editor.buffer().line_count(), 6);
            assert_eq!(editor.buffer().text(), SOURCE);
        });
    }

    #[gpui::test]
    fn empty_editor_renders(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("", cx);
        editor.read_with(cx, |editor, _| assert!(editor.buffer().is_empty()));
        // Nothing to scroll.
        scroll_by(50.0, 50.0, cx);
        assert_eq!(scroll_of(&editor, cx), (0.0, 0.0));
    }

    #[gpui::test]
    fn wheel_scrolls_a_large_buffer_vertically_within_limits(cx: &mut TestAppContext) {
        let line_count = 100_000;
        let text = "let x = 1;\n".repeat(line_count - 1);
        let (editor, cx) = open_editor(&text, cx);
        let line_height = f32::from(LINE_HEIGHT);

        scroll_by(0.0, 250.0, cx);
        assert_eq!(scroll_of(&editor, cx), (0.0, 250.0));

        // Far past the end: stops with the last line at the top.
        scroll_by(0.0, 1.0e9, cx);
        assert_eq!(
            scroll_of(&editor, cx).1,
            (line_count - 1) as f32 * line_height
        );

        // And back past the start.
        scroll_by(0.0, -2.0e9, cx);
        assert_eq!(scroll_of(&editor, cx), (0.0, 0.0));
    }

    #[gpui::test]
    fn wheel_scrolls_horizontally_only_as_far_as_the_longest_line(cx: &mut TestAppContext) {
        // Short lines fit: no horizontal scrolling at all.
        let (editor, cx) = open_editor(SOURCE, cx);
        scroll_by(300.0, 0.0, cx);
        assert_eq!(scroll_of(&editor, cx), (0.0, 0.0));
    }

    #[gpui::test]
    fn a_long_line_can_be_scrolled_into_view(cx: &mut TestAppContext) {
        let text = format!("short\n{}\nshort", "x".repeat(5000));
        let (editor, cx) = open_editor(&text, cx);

        scroll_by(300.0, 0.0, cx);
        assert_eq!(scroll_of(&editor, cx), (300.0, 0.0));

        // Clamped where the end of the line reaches the right edge: further scrolling
        // changes nothing.
        scroll_by(1.0e9, 0.0, cx);
        let (max_x, _) = scroll_of(&editor, cx);
        assert!(max_x > 300.0);
        scroll_by(500.0, 0.0, cx);
        assert_eq!(scroll_of(&editor, cx), (max_x, 0.0));
    }

    #[gpui::test]
    fn a_long_line_of_wide_characters_can_be_scrolled_to_its_end(cx: &mut TestAppContext) {
        // The text system of the tests draws an emoji two cells wide: this line is 600
        // cells of 300 characters, and scrolling goes as far as what is drawn.
        let (editor, cx) = open_editor(&"🙂".repeat(300), cx);
        scroll_by(1.0e9, 0.0, cx);
        let (max_x, _) = scroll_of(&editor, cx);
        let expected = editor.read_with(cx, |editor, _| {
            let cells = 600 + RIGHT_MARGIN_COLUMNS;
            f32::from(editor.char_width * cells as f32 - editor.text_area.width)
        });
        assert!((max_x - expected).abs() < 0.5, "{max_x} is not {expected}");
    }

    #[gpui::test]
    fn underlines_are_drawn_with_and_without_highlights(cx: &mut TestAppContext) {
        use xm_text::SyntaxKind::{Keyword, String};
        let (editor, cx) = open_editor("fn main() {\n\tlet ñ = \"hi\"; // done\n}\n", cx);
        let line = |range: Range<usize>, hue: f32| Underline {
            range,
            color: gpui::hsla(hue, 1.0, 0.5, 1.0),
        };
        // As for highlights, drawing must never panic, whatever the underlines are.
        #[allow(clippy::reversed_empty_ranges)]
        let lines = vec![
            line(20..30, 0.1),   // from inside the string into the comment
            line(1..5, 0.0),     // across the end of `fn`
            line(17..18, 0.2),   // inside `ñ`
            line(3..9, 0.3),     // overlaps the first
            line(9..5, 0.4),     // backwards
            line(35..5000, 0.5), // past the end
            line(11..12, 0.6),   // the end of a line
        ];
        editor.update(cx, |editor, cx| editor.set_underlines(lines, cx));
        cx.run_until_parked();
        let first = editor.read_with(cx, |editor, _| editor.underlines()[0].clone());
        assert_eq!(first, line(1..5, 0.0), "underlines are kept sorted");

        let span = |range, kind| HighlightSpan::new(range, kind);
        let spans = vec![span(0..2, Keyword), span(22..26, String)];
        editor.update(cx, |editor, cx| editor.set_highlights(spans, cx));
        cx.run_until_parked();

        // The text changes under them.
        click_in_the_editor(cx);
        cx.simulate_keystrokes("cmd-a backspace");
        cx.run_until_parked();
        cx.simulate_input("é");
        cx.run_until_parked();
        editor.update(cx, |editor, cx| editor.set_underlines(Vec::new(), cx));
        cx.run_until_parked();
        assert!(editor.read_with(cx, |editor, _| editor.underlines().is_empty()));
    }

    #[gpui::test]
    fn faded_and_struck_text_keeps_what_else_it_has(cx: &mut TestAppContext) {
        use xm_text::SyntaxKind::Keyword;
        let (editor, cx) = open_editor("let one\ntwo\n", cx);
        let red = gpui::hsla(0.0, 1.0, 0.5, 1.0);
        editor.update(cx, |editor, cx| {
            editor.set_highlights(vec![HighlightSpan::new(0..3, Keyword)], cx);
            let line = Underline {
                range: 4..7,
                color: red,
            };
            editor.set_underlines(vec![line], cx);
            // Over both lines, given out of order and one inside the other.
            editor.set_faded(vec![5..6, 1..10], cx);
            editor.set_struck(vec![6..7, 5000..5001], cx);
        });
        cx.run_until_parked();
        // Each run of a line: whether it has a colour of its own, a line under it, is faded
        // and has a line through it.
        let drawn = |line: usize, cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, _| {
                let styles = editor.drawn_styles.borrow();
                let runs = styles.get(&line).cloned().unwrap_or_default().into_iter();
                let short = |(range, style): (Range<usize>, HighlightStyle)| {
                    let (own, under) = (style.color.is_some(), style.underline.is_some());
                    let faded = style.fade_out == Some(FADED);
                    (range, [own, under, faded, style.strikethrough.is_some()])
                };
                runs.map(short).collect::<Vec<_>>()
            })
        };
        let first = [
            (0..1, [true, false, false, false]),
            (1..3, [true, false, true, false]),
            (3..4, [false, false, true, false]),
            (4..6, [false, true, true, false]),
            (6..7, [false, true, true, true]),
        ];
        assert_eq!(drawn(0, cx), first);
        assert_eq!(drawn(1, cx), [(0..2, [false, false, true, false])]);
    }

    #[gpui::test]
    fn highlights_are_drawn_whatever_state_they_are_in(cx: &mut TestAppContext) {
        use xm_text::SyntaxKind::{Comment, Keyword, Number, String};
        let (editor, cx) = open_editor("fn main() {\n\tlet ñ = \"hi\"; // done\n}\n", cx);
        let span = |range, kind| HighlightSpan::new(range, kind);
        // Drawing must never panic: a debug build of GPUI asserts that runs are in order,
        // do not overlap and sit on character boundaries.
        #[allow(clippy::reversed_empty_ranges)]
        let spans = vec![
            span(30..37, Comment),
            span(0..2, Keyword),
            span(13..16, Keyword),
            span(17..18, Number), // inside `ñ`
            span(22..26, String),
            span(24..33, Number),    // overlaps the string and the comment
            span(9..5, Keyword),     // backwards
            span(35..5000, Comment), // past the end
        ];
        editor.update(cx, |editor, cx| editor.set_highlights(spans, cx));
        cx.run_until_parked();
        assert_eq!(
            editor.read_with(cx, |editor, _| editor.highlights[0].clone()),
            span(0..2, Keyword),
            "spans are kept sorted"
        );

        // The text changes under the spans, which are now all in the wrong place.
        click_in_the_editor(cx);
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input("é");
        cx.run_until_parked();
        cx.simulate_keystrokes("backspace");
        cx.run_until_parked();
        assert_eq!(editor.read_with(cx, |editor, _| editor.buffer().text()), "");
    }

    /// (anchor, head) of every selection, and which is the primary.
    fn selections_of(
        editor: &Entity<Editor>,
        cx: &mut VisualTestContext,
    ) -> (Vec<(usize, usize)>, usize) {
        editor.read_with(cx, |editor, _| {
            let ends = |selection: Selection| (selection.anchor(), selection.head());
            let selections = editor.selections();
            (
                selections.iter().map(ends).collect(),
                selections.primary_index(),
            )
        })
    }

    /// Puts a cursor at each of `offsets`, the one at index `primary` being the primary.
    fn set_cursors(
        offsets: &[usize],
        primary: usize,
        editor: &Entity<Editor>,
        cx: &mut VisualTestContext,
    ) {
        let cursors = Selections::cursors(offsets.iter().copied(), primary).unwrap();
        editor.update(cx, |editor, cx| editor.set_selections(cursors, cx));
        cx.run_until_parked();
    }

    #[gpui::test]
    fn several_cursors_move_and_select_together(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("one two\nthree\n", cx);
        click_in_the_editor(cx);
        // A cursor in `one`, in `two` and in `three`; one past the end is brought back.
        set_cursors(&[1, 5, 10, 99], 1, &editor, cx);
        let cursors = [(1, 1), (5, 5), (10, 10), (14, 14)];
        assert_eq!(selections_of(&editor, cx), (cursors.to_vec(), 1));

        cx.simulate_keystrokes("right");
        let cursors = [(2, 2), (6, 6), (11, 11), (14, 14)];
        assert_eq!(selections_of(&editor, cx), (cursors.to_vec(), 1));
        cx.simulate_keystrokes("shift-left shift-left");
        let selected = [(2, 0), (6, 4), (11, 9), (14, 12)];
        assert_eq!(selections_of(&editor, cx), (selected.to_vec(), 1));

        // Those that come to the same place become one.
        cx.simulate_keystrokes("cmd-left");
        let cursors = [(0, 0), (8, 8)];
        assert_eq!(selections_of(&editor, cx), (cursors.to_vec(), 0));
        cx.simulate_keystrokes("cmd-shift-down");
        assert_eq!(selections_of(&editor, cx), (vec![(0, 14)], 0));
    }

    #[gpui::test]
    fn escape_and_a_click_go_back_to_one_cursor(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor(MOUSE_TEXT, cx);
        click_in_the_editor(cx);
        set_cursors(&[1, 5, 21], 1, &editor, cx);
        cx.simulate_keystrokes("shift-right");
        assert_eq!(selections_of(&editor, cx).0, [(1, 2), (5, 6), (21, 22)]);

        // Escape leaves the primary, as it is.
        cx.simulate_keystrokes("escape");
        assert_eq!(selections_of(&editor, cx), (vec![(5, 6)], 0));

        // A click puts the one cursor there.
        set_cursors(&[1, 5, 21], 1, &editor, cx);
        click(at(2, 2.0, &editor, cx), 1, Modifiers::default(), cx);
        assert_eq!(selections_of(&editor, cx), (vec![(22, 22)], 0));
        // And so does selecting everything.
        set_cursors(&[1, 5], 0, &editor, cx);
        cx.simulate_keystrokes("cmd-a");
        assert_eq!(selections_of(&editor, cx), (vec![(0, 24)], 0));
    }

    #[gpui::test]
    fn several_cursors_follow_what_another_editor_types(cx: &mut TestAppContext) {
        let (first, cx) = open_editor("one two three", cx);
        click_in_the_editor(cx);
        let second = cx.update(|window, cx| {
            let document = first.read(cx).document().clone();
            cx.new(|cx| Editor::for_document(document, window, cx))
        });
        // The second has `one` selected and a cursor before `three`; a split takes both.
        let selections = {
            let mut selections = Selections::from(Selection::new(0, 3));
            selections.add(Selection::cursor(8));
            selections
        };
        second.update(cx, |editor, cx| editor.set_selections(selections, cx));
        let position = second.read_with(cx, |editor, _| editor.view_position());
        let third = cx.update(|window, cx| {
            let document = first.read(cx).document().clone();
            cx.new(|cx| {
                let mut editor = Editor::for_document(document, window, cx);
                editor.set_view_position(position, cx);
                editor
            })
        });

        // The first types before `two`: what is after it moves, in both.
        cx.simulate_keystrokes("alt-right right");
        cx.simulate_input("2 ");
        assert_eq!(
            first.read_with(cx, |editor, _| editor.buffer().text()),
            "one 2 two three"
        );
        assert_eq!(selections_of(&second, cx), (vec![(0, 3), (10, 10)], 1));
        assert_eq!(selections_of(&third, cx), (vec![(0, 3), (10, 10)], 1));
    }

    #[gpui::test]
    fn cursors_are_added_from_the_keyboard_and_with_alt_click(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor(MOUSE_TEXT, cx);
        click_in_the_editor(cx);
        // From the end of `three`, six characters into its line: one line up at the same
        // column, one line down as far as that line goes.
        click(at(1, 9.0, &editor, cx), 1, Modifiers::default(), cx);
        cx.simulate_keystrokes("cmd-alt-up");
        assert_eq!(selections_of(&editor, cx), (vec![(6, 6), (14, 14)], 0));
        cx.simulate_keystrokes("cmd-alt-down");
        assert_eq!(
            selections_of(&editor, cx),
            (vec![(6, 6), (14, 14), (24, 24)], 1)
        );
        // They move together.
        cx.simulate_keystrokes("cmd-left");
        assert_eq!(selections_of(&editor, cx).0, [(0, 0), (8, 8), (20, 20)]);

        // Alt-click adds one where clicked, and a drag from there selects with it only.
        let alt = Modifiers {
            alt: true,
            ..Modifiers::default()
        };
        let (from, to) = (at(0, 4.0, &editor, cx), at(0, 7.0, &editor, cx));
        cx.simulate_mouse_down(from, MouseButton::Left, alt);
        assert_eq!(
            selections_of(&editor, cx),
            (vec![(0, 0), (4, 4), (8, 8), (20, 20)], 1)
        );
        cx.simulate_mouse_move(to, MouseButton::Left, alt);
        cx.simulate_mouse_up(to, MouseButton::Left, alt);
        assert_eq!(
            selections_of(&editor, cx),
            (vec![(0, 0), (4, 7), (8, 8), (20, 20)], 1)
        );
        // On a cursor that is there, it adds nothing.
        click(at(2, 0.0, &editor, cx), 1, alt, cx);
        assert_eq!(
            selections_of(&editor, cx),
            (vec![(0, 0), (4, 7), (8, 8), (20, 20)], 3)
        );

        // A plain click is one cursor again.
        click(at(2, 2.0, &editor, cx), 1, Modifiers::default(), cx);
        assert_eq!(selections_of(&editor, cx), (vec![(22, 22)], 0));
    }

    #[gpui::test]
    fn a_text_field_has_one_cursor(cx: &mut TestAppContext) {
        let (field, cx) = open(cx, Editor::single_line);
        click(at(0, 0.0, &field, cx), 1, Modifiers::default(), cx);
        cx.simulate_input("one two");
        let alt = Modifiers {
            alt: true,
            ..Modifiers::default()
        };
        click(at(0, 2.0, &field, cx), 1, alt, cx);
        cx.simulate_keystrokes("cmd-alt-up cmd-alt-down");
        assert_eq!(selections_of(&field, cx), (vec![(2, 2)], 0));
    }

    /// The text of an editor and the head of each of its cursors.
    fn text_and_cursors(
        editor: &Entity<Editor>,
        cx: &mut VisualTestContext,
    ) -> (String, Vec<usize>) {
        let text = editor.read_with(cx, |editor, _| editor.buffer().text());
        let heads = selections_of(editor, cx)
            .0
            .into_iter()
            .map(|(_, head)| head);
        (text, heads.collect())
    }

    #[gpui::test]
    fn typing_and_deleting_apply_at_every_cursor(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("one\ntwo\nthrée", cx);
        click_in_the_editor(cx);
        // At the end of each line.
        set_cursors(&[3, 7, 14], 2, &editor, cx);
        let state = |text: &str, cursors: &[usize]| (text.to_string(), cursors.to_vec());

        cx.simulate_input(";!");
        assert_eq!(
            text_and_cursors(&editor, cx),
            state("one;!\ntwo;!\nthrée;!", &[5, 11, 20])
        );
        // Each cursor deletes a character of its own size.
        cx.simulate_keystrokes("backspace backspace backspace backspace");
        assert_eq!(
            text_and_cursors(&editor, cx),
            state("o\nt\nthr", &[1, 3, 7])
        );

        // What was typed is one undo step and what was deleted another; both give every
        // selection back, and redo every cursor.
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(
            text_and_cursors(&editor, cx),
            state("one;!\ntwo;!\nthrée;!", &[5, 11, 20])
        );
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(
            text_and_cursors(&editor, cx),
            state("one\ntwo\nthrée", &[3, 7, 14])
        );
        assert_eq!(selections_of(&editor, cx).1, 2);
        cx.simulate_keystrokes("cmd-shift-z");
        assert_eq!(
            text_and_cursors(&editor, cx),
            state("one;!\ntwo;!\nthrée;!", &[5, 11, 20])
        );
        cx.simulate_keystrokes("cmd-z");

        // Typing replaces what each one has selected; enter and delete work at each too.
        cx.simulate_keystrokes("alt-shift-left");
        cx.simulate_input("x");
        assert_eq!(text_and_cursors(&editor, cx), state("x\nx\nx", &[1, 3, 5]));
        cx.simulate_keystrokes("enter left left delete");
        assert_eq!(
            text_and_cursors(&editor, cx),
            state("\n\n\n\n\n", &[0, 2, 4])
        );
        // Cursors that the deleting brings together are one: the next key is typed once.
        cx.simulate_keystrokes("delete delete");
        cx.simulate_input("a");
        assert_eq!(text_and_cursors(&editor, cx), state("a", &[1]));
    }

    #[gpui::test]
    fn the_clipboard_takes_and_gives_every_selection(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("one two\nthree\nfour", cx);
        click_in_the_editor(cx);
        let clipboard =
            |cx: &mut VisualTestContext| cx.read_from_clipboard().and_then(|item| item.text());
        let state = |text: &str, cursors: &[usize]| (text.to_string(), cursors.to_vec());

        // `one` and `three` selected: copied one per line, and pasted back one per cursor.
        set_cursors(&[0, 8], 0, &editor, cx);
        cx.simulate_keystrokes("alt-shift-right cmd-c");
        assert_eq!(clipboard(cx).as_deref(), Some("one\nthree"));
        cx.simulate_keystrokes("cmd-x");
        assert_eq!(
            text_and_cursors(&editor, cx),
            state(" two\n\nfour", &[0, 5])
        );
        cx.simulate_keystrokes("cmd-v cmd-v");
        assert_eq!(
            text_and_cursors(&editor, cx),
            state("oneone two\nthreethree\nfour", &[6, 21])
        );
        // The paste is one undo step.
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(
            text_and_cursors(&editor, cx),
            state("one two\nthree\nfour", &[3, 13])
        );

        // Something else on the clipboard is pasted whole at each cursor.
        cx.write_to_clipboard(ClipboardItem::new_string("-".into()));
        cx.simulate_keystrokes("cmd-v");
        assert_eq!(
            text_and_cursors(&editor, cx),
            state("one- two\nthree-\nfour", &[4, 15])
        );

        // With nothing selected, cut takes the lines: once each, even with two cursors on
        // one, and a cursor is left where each was.
        set_cursors(&[1, 5, 18], 0, &editor, cx);
        cx.simulate_keystrokes("cmd-x");
        assert_eq!(clipboard(cx).as_deref(), Some("one- two\nfour"));
        assert_eq!(text_and_cursors(&editor, cx), state("three-\n", &[0, 7]));
    }

    #[gpui::test]
    fn another_editor_follows_edits_made_at_several_cursors(cx: &mut TestAppContext) {
        let (first, cx) = open_editor("one two three", cx);
        click_in_the_editor(cx);
        let second = cx.update(|window, cx| {
            let document = first.read(cx).document().clone();
            cx.new(|cx| Editor::for_document(document, window, cx))
        });
        // The second has `two` selected and a cursor at the end.
        let selections = {
            let mut selections = Selections::from(Selection::new(4, 7));
            selections.add(Selection::cursor(13));
            selections
        };
        second.update(cx, |editor, cx| editor.set_selections(selections, cx));

        // The first types before each word.
        set_cursors(&[0, 4, 8], 0, &first, cx);
        cx.simulate_input("<<");
        assert_eq!(
            first.read_with(cx, |editor, _| editor.buffer().text()),
            "<<one <<two <<three"
        );
        assert_eq!(selections_of(&second, cx).0, [(6, 11), (19, 19)]);
    }
}
