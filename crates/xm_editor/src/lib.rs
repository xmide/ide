//! The code editor view.
//!
//! An [`Editor`] shows the text of an `xm_text::Buffer` and scrolls through it. It has a cursor,
//! can be typed in, and text can be selected with the keyboard. Only the lines on screen are
//! built each frame, so the size of the file does not matter.
//!
//! - `settings`: font, sizes, tab key, cursor: the settings of the user, and their defaults.
//! - `platform`: what differs per operating system (the default monospace font).
//! - `display`: turning buffer lines into what is drawn (tab expansion), without any GPUI.
//! - `document`: the text itself, its saved state and undo history, shared by the editors
//!   showing it.
//! - `decorations`: colours and lines features give to stretches of the text, which follow it.
//! - `auto_close`: brackets and quotes, which are typed, deleted and put around text in pairs.
//! - `box_select`: selecting a rectangle of the text, as one selection per line.
//! - `brackets`: the bracket at the cursor and the one it goes with.
//! - `comment`: making lines, or what is selected, a comment and back.
//! - `comparison`: what one editor shows of how its text differs from another's.
//! - `completion`: asking what could be written at the cursor, and the list to choose from.
//! - `find`: the bar to find and replace in the text.
//! - `hover`: asking about the place the pointer rests on, and the popup with the answer.
//! - `indent`: what the tab key, shift-tab and Enter do.
//! - `line_changes`: which lines are not as in another version, beside their numbers.
//! - `line_view`: a view some feature shows under a line.
//! - `markers`: icons features put next to the line numbers, which follow the text.
//! - `occurrences`: selecting the other places that have what is selected.
//! - `actions`: the editor's keyboard actions and their default keys.
//! - `suggestion`: text proposed at the cursor, drawn dimmed until it is accepted.
//! - `suggestion_places`: where its rows and the rest of its line are, and what is at a point.
//! - `input`: how typed text reaches the editor, including dead keys and input methods.
//! - `focused`: the editor that has the keyboard, for what the system asks of it.
//! - `scroll`: the scroll position, its limits and the rows it makes visible, also pure.

mod actions;
mod auto_close;
mod box_select;
mod brackets;
mod comment;
mod comparison;
mod completion;
mod decorations;
mod display;
mod document;
mod editor;
mod filling;
mod find;
mod focused;
mod fold;
mod folding;
mod hover;
mod indent;
mod input;
mod line_changes;
mod line_view;
mod markers;
mod measure;
mod minimap;
mod occurrences;
mod platform;
mod popup;
mod removed;
mod row_moves;
mod scroll;
mod scrollbar;
pub mod settings;
mod signature;
mod snippet;
mod sticky;
mod suggestion;
mod suggestion_parts;
mod suggestion_places;
mod wrap;

pub use actions::*;
pub use comment::CommentMarkers;
pub use comparison::{ComparedLines, Comparison, DrawnRows, same_lines};
pub use completion::Completion;
pub use decorations::{
    DecorationClicked, DecorationOwner, InlineText, LineText, RangeDecoration, RangeStyle, ShownAt,
    TextAbove,
};
pub use document::{Change, Document, DocumentEvent};
pub use editor::{Editor, EditorEvent, Underline, ViewPosition};
pub use hover::HOVER_DELAY;
pub use input::LastWritten;
pub use line_changes::{ChangedLines, LineChange};
pub use markers::{GutterMarker, GutterPlace, MarkerIcon, MarkerLane, MarkerLook, MarkerOwner};
pub use removed::RemovedLines;
pub use settings::{
    EditorOptions, FORMAT_ON_SAVE_KEY, register_settings, set_language_indentation,
    set_window_project,
};
pub use signature::Signature;
pub use suggestion::{Suggestion, SuggestionFate};
