//! A tab with two versions of a file side by side: the old one on the left and the new one on
//! the right, each in an editor of its own, in the colours of its language. Or in one column,
//! which is the editor of the new one with the lines that were removed drawn between its own.
//!
//! What differs has a colour and a sign, and the words that differ inside a block another
//! colour. Rows are left empty where the other side has more, so what is the same is beside
//! itself, however each side wraps or folds its lines; and the two scroll as one.
//!
//! A version is a text, or that of an open document, which is compared again as it is
//! edited. There may be none, of a file that was added or deleted. When the new version is
//! that of a file open as text, its side is one more editor of the file: the tab is known by
//! it, and is edited, saved and asked about as a tab of the file. The rest is read only.

use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, AppContext, Context, Div, Entity, FocusHandle, Focusable, MouseButton, Pixels,
    SharedString, Subscription, Task, Window, canvas, div, prelude::*, px,
};
use xm_diff::{WhiteSpace, compare, compare_words};
use xm_editor::{ComparedLines, Comparison, Document, DocumentEvent, DrawnRows, Editor};
use xm_settings::{Kind, RegisterError, Setting, Settings, SettingsRegistry, Value};
use xm_text::{Buffer, HighlightSpan, Point, Selection};
use xm_theme::OneLine;

use crate::compared_text::{ADDED, ADDED_WORDS, Lines, REMOVED, REMOVED_WORDS};
use crate::custom_editors::CustomEditorView;
use crate::file_tab::tab_title;
use crate::icon_button::sign_row_button;
use crate::line_actions::{
    ActOnLines, LineAction, LineBlock, WantActOnLines, chosen_blocks, selected_lines,
};
use crate::{GrammarRegistry, Workspace};

/// How many lines that are the same are shown on each side of those that differ.
const AROUND: usize = 3;
/// How many there have to be further away to be left out.
const LEAST_CUT: usize = 4;
/// With less than this there is no room for two texts beside each other.
const NARROW: Pixels = px(640.0);

/// How high a line is of what the block of a page has to say in place of texts, and what is
/// around it.
const MESSAGE_LINE: Pixels = px(21.0);
const MESSAGE_AROUND: Pixels = px(32.0);

const ONE_COLUMN_KEY: &str = "diff.one_column";

/// What a button of the header does.
type Act = fn(&mut DiffTab, &mut Context<DiffTab>);

/// One of the two versions.
pub struct DiffSide {
    /// Which version it is, for the user: "Saved", the name of a commit.
    pub title: SharedString,
    /// Where the file is, or was, in that version.
    pub path: PathBuf,
    pub content: DiffContent,
}

/// What a file is in a version.
pub enum DiffContent {
    /// It is not in it: the file was added after, or is deleted.
    Nothing,
    Text(String),
    /// What is in its editors now, saved or not.
    Edited(Entity<Document>),
    /// What was last saved of it.
    Saved(Entity<Document>),
    /// It cannot be shown, for this reason: it is not text, or is too large.
    NotShown(SharedString),
}

/// What was found of two texts.
#[derive(Default)]
struct Found {
    /// The lines that differ, on each side: no line is in two.
    blocks: Vec<[Range<usize>; 2]>,
    /// The words that differ in them, in each text.
    words: [Vec<Range<usize>>; 2],
    /// The colours of the language of each text. `None` for one that has its own already.
    spans: [Option<Vec<HighlightSpan>>; 2],
    /// See [`DiffTab::has_other_lines`].
    has_other_lines: bool,
}

pub(crate) struct DiffTab {
    sides: [DiffSide; 2],
    pub(crate) editors: [Entity<Editor>; 2],
    pub(crate) blocks: Vec<LineBlock>,
    /// The versions of the documents that `blocks` are of.
    compared: Option<[u64; 2]>,
    /// The version of the new text when the tab was opened.
    opened: u64,
    /// The versions of the documents that have the colours of their language.
    coloured: [Option<u64>; 2],
    /// The rows of the editors that were last put side by side.
    aligned: Option<[u64; 2]>,
    /// How far each is scrolled, as last known.
    scrolled: [gpui::Point<Pixels>; 2],
    comparing: Option<Task<()>>,
    /// The new version is an open file, whose tabs all have the same colours: they are not
    /// made here.
    is_file: bool,
    /// The lines left out on each side, for being the same and far from those that differ.
    cuts: Vec<[Range<usize>; 2]>,
    /// The user wants lines left out.
    leaves_out: bool,
    /// Also those that were shown before: when it was opened, or that was asked for.
    cuts_again: bool,
    white_space: WhiteSpace,
    /// What the user chose for this tab, one column or side by side: while there is room for
    /// two, and while there is not.
    chosen: [Option<bool>; 2],
    /// How it was last drawn.
    in_one_column: bool,
    /// How wide it was then; nothing before the first time.
    width: Pixels,
    /// It is a block of a page, which says how it is drawn. See `changes_page.rs`.
    in_page: bool,
    /// What the provider of the file's repository can do to the lines that differ, and how it
    /// is asked for.
    line_actions: Vec<LineAction>,
    act: Option<WantActOnLines>,
    /// A text has a carriage return alone, where a line ends in an editor and not in a file:
    /// the lines have other numbers for its provider.
    has_other_lines: bool,
    /// The languages are others since the texts being compared were taken.
    is_stale: bool,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for DiffTab {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        // The new version, unless there is none.
        let side = match self.sides[1].content {
            DiffContent::Nothing => 0,
            _ => 1,
        };
        self.editors[side].focus_handle(cx)
    }
}

impl DiffTab {
    /// `is_file` is whether the new version is an open file, and may be edited.
    pub(crate) fn new(
        sides: [DiffSide; 2],
        is_file: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subscriptions = vec![
            // The colours of its language may be there now.
            cx.observe_global::<GrammarRegistry>(|this, cx| {
                this.coloured = [None; 2];
                this.compare(cx);
            }),
        ];
        if let Some(settings) = Settings::global(cx) {
            subscriptions.push(cx.subscribe(&settings, |_, _, _, cx| cx.notify()));
        }
        let editors = [0, 1].map(|side| {
            let content = &sides[side].content;
            let editor = cx.new(|cx| {
                let mut editor = match content {
                    DiffContent::Edited(document) => {
                        Editor::for_document(document.clone(), window, cx)
                    }
                    DiffContent::Text(text) => Editor::new(Buffer::from(text.as_str()), window, cx),
                    _ => Editor::new(Buffer::new(), window, cx),
                };
                editor.set_read_only(!(is_file && side == 1));
                if editor.shows_minimap() {
                    editor.toggle_minimap(cx);
                }
                editor.set_comparison(Some(Comparison::default()), cx);
                editor
            });
            if let DiffContent::Edited(document) | DiffContent::Saved(document) = content {
                subscriptions.push(cx.subscribe(document, |this, _, event, cx| match event {
                    DocumentEvent::Changed(_) => this.compare_after(cx),
                    DocumentEvent::SavedChanged => {
                        this.take_saved(cx);
                        this.compare_after(cx);
                    }
                    _ => {}
                }));
            }
            subscriptions.push(cx.observe(&editor, move |this, _, cx| {
                this.scroll_the_other(side, cx);
            }));
            editor
        });
        let mut this = Self {
            sides,
            editors,
            blocks: Vec::new(),
            compared: None,
            opened: 0,
            coloured: [None; 2],
            aligned: None,
            scrolled: Default::default(),
            comparing: None,
            cuts: Vec::new(),
            leaves_out: true,
            cuts_again: true,
            white_space: WhiteSpace::Counts,
            chosen: [None; 2],
            in_one_column: false,
            width: px(0.0),
            in_page: false,
            line_actions: Vec::new(),
            act: None,
            has_other_lines: false,
            is_stale: false,
            is_file,
            _subscriptions: subscriptions,
        };
        this.take_saved(cx);
        this.opened = this.editors[1].read(cx).document().read(cx).version();
        this.compare(cx);
        this
    }

    /// One with only the two texts, for a page that draws a part of them.
    pub(crate) fn in_page(
        sides: [DiffSide; 2],
        one_column: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self::new(sides, false, window, cx);
        this.in_page = true;
        this.set_one_column(one_column);
        for editor in &this.editors {
            editor.update(cx, |editor, _| editor.show_in_page());
        }
        this
    }

    pub(crate) fn set_one_column(&mut self, one: bool) {
        self.chosen = [Some(one); 2];
    }

    /// How high all of it is, as it is drawn next. `None` before it was compared.
    pub(crate) fn height_in_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Pixels> {
        if let Some(message) = self.message(cx) {
            return Some(MESSAGE_AROUND + MESSAGE_LINE * message.lines().count() as f32);
        }
        self.compared?;
        self.arrange(window, cx);
        let rows = [0, 1].map(|side| {
            let editor = &self.editors[side];
            match self.is_drawn(side) {
                true => editor.update(cx, |editor, _| editor.rows_drawn(window)),
                false => 0,
            }
        });
        let line_height = self.editors[1].read(cx).options().line_height;
        Some(line_height * rows[0].max(rows[1]) as f32)
    }

    /// In one column the old version is only among the lines of the new one, if there is one.
    fn hides_old(&self) -> bool {
        self.in_one_column && !self.sides[1].is_nothing()
    }

    fn is_drawn(&self, side: usize) -> bool {
        !self.sides[side].is_nothing() && !(side == 0 && self.hides_old())
    }

    /// Is drawn next from `down` on, and this high.
    pub(crate) fn scroll_in_page(
        &mut self,
        (down, height): (Pixels, Pixels),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.arrange(window, cx);
        for (editor, scrolled) in self.editors.iter().zip(&mut self.scrolled) {
            editor.update(cx, |editor, _| {
                editor.scroll_down_to(down);
                editor.set_height(height);
            });
            *scrolled = editor.read(cx).scrolled();
        }
    }

    /// How far one of its texts went from `down` by itself, to show a cursor.
    pub(crate) fn went_in_page(&self, down: Pixels, cx: &App) -> Pixels {
        let drawn = [1, 0].into_iter().filter(|side| self.is_drawn(*side));
        let mut went = drawn.map(|side| self.editors[side].read(cx).scrolled().y - down);
        went.find(|went| *went != px(0.0)).unwrap_or_default()
    }

    /// Whether one of its texts has the keyboard.
    pub(crate) fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        let mut editors = self.editors.iter();
        editors.any(|it| it.focus_handle(cx).contains_focused(window, cx))
    }

    /// How many lines were removed and added, if they were compared.
    pub(crate) fn counts_in_page(&self) -> Option<[usize; 2]> {
        self.compared.map(|_| self.counts())
    }

    /// What can be done to the lines that differ now, with `act`.
    pub(crate) fn offer_line_actions(
        &mut self,
        actions: Vec<LineAction>,
        act: WantActOnLines,
        cx: &mut Context<Self>,
    ) {
        self.act = Some(act);
        if self.line_actions != actions {
            self.line_actions = actions;
            cx.notify();
        }
    }

    /// Which lines of those that differ are selected, on the side with the keyboard or else
    /// the other.
    fn selected_blocks(&self, window: &Window, cx: &App) -> Vec<LineBlock> {
        let side = self.side_in_use(window, cx);
        let sides = [side, 1 - side].into_iter().filter(|it| self.is_drawn(*it));
        let mut selected = sides.map(|side| (side, selected_lines(self.editors[side].read(cx))));
        let Some((side, lines)) = selected.find(|(_, lines)| !lines.is_empty()) else {
            return Vec::new();
        };
        let count = self.editors[side].read(cx).buffer().line_count();
        chosen_blocks(&self.blocks, side, &lines, count)
    }

    /// The buttons of the blocks in view: those of one are there while the pointer is on it or
    /// the cursor in it. Where lines are selected, those for them take their place.
    fn render_line_actions(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(compared) = self.compared.filter(|_| !self.has_other_lines) else {
            return Vec::new();
        };
        if self.line_actions.is_empty() || self.is_being_compared(cx) {
            return Vec::new();
        }
        let side = usize::from(!self.sides[1].is_nothing());
        let editor = self.editors[side].read(cx);
        let (line_height, scrolled) = (editor.options().line_height, editor.scrolled().y);
        let rows = |block: &LineBlock| {
            let rows = editor.rows_of_block(&block[side]);
            [rows.start, rows.end].map(|row| line_height * row as f32 - scrolled)
        };
        let bottom = window.viewport_size().height;
        let places = self.blocks.iter().map(rows).enumerate();
        let places = places.skip_while(|(_, [_, end])| *end <= px(0.0));
        let places: Vec<_> = places.take_while(|(_, [top, _])| *top < bottom).collect();

        let selected = self.selected_blocks(window, cx);
        // The buttons for them are on the first in view.
        let is_selected = |index: usize| {
            let block = &self.blocks[index];
            let is_in = |side: usize, its: &LineBlock| {
                block[side].start <= its[side].start && its[side].end <= block[side].end
            };
            selected.iter().any(|its| is_in(0, its) && is_in(1, its))
        };
        let mut of_selected = places.iter().map(|(index, _)| *index);
        let of_selected = of_selected.find(|index| is_selected(*index));
        let used = self.side_in_use(window, cx);
        let last = self.editors[used].read(cx).buffer().line_count() - 1;
        let cursor = {
            let buffer = self.editors[used].read(cx).buffer();
            let head = buffer.clip_offset(self.editors[used].read(cx).selection().head());
            buffer.offset_to_point(head).unwrap_or_default().line
        };
        let blocks = places.into_iter().map(|(index, [top, end])| {
            let own = &self.blocks[index][used];
            // What was removed after the last line is at that.
            let has_cursor =
                own.contains(&cursor) || own.is_empty() && own.start.min(last) == cursor;
            let is_selected = of_selected == Some(index);
            let chosen = match is_selected {
                true => selected.clone(),
                false => vec![self.blocks[index].clone()],
            };
            let of = if is_selected {
                "selected".to_owned()
            } else {
                index.to_string()
            };
            let group = SharedString::from(format!("diff-block-{index}"));
            let colors = xm_theme::colors(cx);
            let buttons = self.line_actions.iter().map(|action| {
                let id = SharedString::from(format!("diff-lines-{}-{of}", action.id));
                let title = match is_selected {
                    true => format!("{} Selected Lines", action.title),
                    false => action.title.to_string(),
                };
                let button = div().id(id.clone()).debug_selector(|| id.into());
                let button = button.px_1p5().rounded_sm().cursor_pointer().child(title);
                let (action, blocks) = (action.id.clone(), chosen.clone());
                button
                    .hover(|it| it.bg(colors.list_selection_background))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        // They may be of texts that are others since it was drawn.
                        if this.compared == Some(compared) && !this.is_being_compared(cx) {
                            this.act_on(action.clone(), blocks.clone(), window, cx);
                        }
                    }))
            });
            // On the first of its rows in view.
            let down = (-top)
                .max(px(0.0))
                .min(end - top - line_height)
                .max(px(0.0));
            let buttons = div()
                .absolute()
                .top(down)
                .right(px(16.0))
                .h(line_height)
                .flex()
                .items_center()
                // The press is not the text's. What is over the block still is, as the wheel.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .text_size(px(11.0))
                .rounded_sm()
                .border_1()
                .border_color(colors.surface_border)
                .bg(colors.elevated_background)
                .text_color(colors.text)
                .children(buttons.collect::<Vec<_>>())
                .when(!(has_cursor || is_selected), |it| {
                    it.invisible().group_hover(group.clone(), |it| it.visible())
                });
            let block = div().absolute().left_0().right_0().top(top).h(end - top);
            let block = block.debug_selector(|| group.to_string());
            block.group(group).child(buttons).into_any_element()
        });
        blocks.collect()
    }

    fn act_on(
        &mut self,
        action: SharedString,
        mut blocks: Vec<LineBlock>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (side, other) in [(0, 1), (1, 0)] {
            // A text with nothing in it has a line, which goes with the last of the other: one
            // that does not end with a line break gets none.
            let count = self.editors[other].read(cx).buffer().line_count();
            let last = blocks.last_mut().filter(|it| it[other].end == count);
            if let Some(last) = last.filter(|_| self.sides[side].is_nothing()) {
                last[side] = 0..1;
            }
        }
        let Some((act, [_, version])) = self.act.clone().zip(self.compared) else {
            return;
        };
        let document = match &self.sides[1].content {
            DiffContent::Edited(document) => Some((document.clone(), version)),
            _ => None,
        };
        let wanted = ActOnLines {
            action,
            blocks,
            document,
        };
        // Whoever does it looks at this tab.
        window.defer(cx, move |window, cx| act(wanted, window, cx));
    }

    /// A text changed. While two are being compared that is seen when it is done.
    fn compare_after(&mut self, cx: &mut Context<Self>) {
        if self.comparing.is_none() {
            self.compare(cx);
        }
    }

    /// Shows what is saved now of a document whose saved text is a side.
    fn take_saved(&mut self, cx: &mut Context<Self>) {
        for (side, editor) in self.sides.iter().zip(&self.editors) {
            if let DiffContent::Saved(document) = &side.content {
                let saved = document.read(cx).saved().clone();
                let shown = editor.read(cx).document().clone();
                if *shown.read(cx).buffer() != saved {
                    shown.update(cx, |shown, cx| shown.reload(&saved.text(), cx));
                }
            }
        }
    }

    /// Works out what differs, away from this thread. What is shown follows the text until
    /// then. Texts that change meanwhile are compared again after.
    fn compare(&mut self, cx: &mut Context<Self>) {
        if self.comparing.is_some() {
            self.is_stale = true;
            return;
        }
        if self.sides.iter().any(DiffSide::is_not_shown) {
            return;
        }
        let documents = self.editors.each_ref().map(|it| it.read(cx).document());
        let versions = documents.map(|it| it.read(cx).version());
        let buffers = documents.map(|it| it.read(cx).buffer().clone());
        let languages = self
            .sides
            .each_ref()
            .map(|side| crate::grammars::wanted_language(&side.path, cx));
        let is_nothing = self.sides.each_ref().map(DiffSide::is_nothing);
        let is_coloured = [0, 1]
            .map(|side| self.coloured[side] == Some(versions[side]) || self.is_file && side == 1);
        let white_space = self.white_space;
        let work = cx.background_spawn(async move {
            let counts = buffers.each_ref().map(Buffer::line_count);
            let texts = buffers.map(|buffer| buffer.text());
            let mut found = find(&texts, is_nothing, white_space);
            found.has_other_lines = texts
                .iter()
                .zip(counts)
                .any(|(text, count)| text.split('\n').count() != count);
            found.spans = [0, 1].map(|side| {
                let language = languages[side].as_ref();
                let spans = || {
                    let spans = language.map(|it| xm_syntax::highlight(it, &texts[side]));
                    spans.unwrap_or_default()
                };
                (!is_coloured[side]).then(spans)
            });
            found
        });
        self.comparing = Some(cx.spawn(async move |this, cx| {
            let found = work.await;
            let _ = this.update(cx, |this, cx| {
                this.comparing = None;
                let editors = this.editors.each_ref();
                let now = editors.map(|it| it.read(cx).document().read(cx).version());
                if now == versions {
                    this.show(found, versions, cx);
                }
                if std::mem::take(&mut this.is_stale) || now != versions {
                    this.compare(cx);
                }
            });
        }));
    }

    fn show(&mut self, found: Found, versions: [u64; 2], cx: &mut Context<Self>) {
        let Found {
            blocks,
            words,
            spans,
            has_other_lines,
        } = found;
        self.has_other_lines = has_other_lines;
        let looks = [(REMOVED, REMOVED_WORDS, "−"), (ADDED, ADDED_WORDS, "+")];
        for (side, ((words, spans), look)) in words.into_iter().zip(spans).zip(looks).enumerate() {
            let (color, behind_words, sign) = look;
            let lines = blocks.iter().map(|block| block[side].clone());
            let lines = lines.filter(|lines| !lines.is_empty());
            let lines = lines.map(|lines| ComparedLines {
                lines,
                color,
                sign: sign.into(),
            });
            let comparison = Comparison {
                lines: lines.collect(),
                words: words.into_iter().map(|it| (it, behind_words)).collect(),
            };
            self.editors[side].update(cx, |editor, cx| {
                editor.set_comparison(Some(comparison), cx);
                if let Some(spans) = spans {
                    editor.set_highlights(spans, cx);
                }
            });
            // After a change of the languages these are of the last, and are made again.
            self.coloured[side] = (!self.is_stale).then_some(versions[side]);
        }
        // The user may be somewhere by now, or have typed.
        let new = self.editors[1].read(cx);
        let is_untouched = versions[1] == self.opened && new.selection().range() == (0..0);
        let is_first = self.compared.is_none() && is_untouched;
        (self.blocks, self.compared, self.aligned) = (blocks, Some(versions), None);
        self.cut(cx);
        if is_first && !self.blocks.is_empty() && !self.in_page {
            self.go_to(0, cx);
        }
        cx.notify();
    }

    /// Leaves out the lines that are the same and far from those that differ. What the user
    /// was shown of them stays, and what differs now is shown too: nothing goes away while
    /// typing.
    fn cut(&mut self, cx: &mut Context<Self>) {
        let editors = self.editors.each_ref();
        let counts = editors.map(|it| it.read(cx).buffer().line_count());
        let cuts = cuts(&self.blocks, counts);
        self.cuts = match self.cuts_again {
            true => cuts,
            false => {
                let [old, new] = editors.map(|it| it.read(cx).cuts());
                within(&within(&cuts, 1, new), 0, old)
            }
        };
        // What was found is not always what was asked for last.
        self.cuts_again &= self.is_stale;
        self.set_cuts(cx);
    }

    fn set_cuts(&mut self, cx: &mut Context<Self>) {
        for (side, editor) in self.editors.iter().enumerate() {
            let cuts = self.cuts.iter().map(|cut| cut[side].clone()).collect();
            editor.update(cx, |editor, cx| editor.set_cuts(cuts, cx));
        }
    }

    /// Lines were shown on one side, with a click or by going to one: the other shows them
    /// too.
    fn follow_cuts(&mut self, cx: &mut Context<Self>) {
        let mut is_new = false;
        for side in [0, 1] {
            let now = self.editors[side].read(cx).cuts();
            if !now.iter().eq(self.cuts.iter().map(|cut| &cut[side])) {
                self.cuts = within(&self.cuts, side, now);
                is_new = true;
            }
        }
        if is_new {
            self.set_cuts(cx);
        }
    }

    /// Shows all the lines, or leaves out those that are the same again.
    fn toggle_cuts(&mut self, cx: &mut Context<Self>) {
        self.leaves_out = self.cuts.is_empty();
        self.cuts_again = self.leaves_out;
        match self.leaves_out {
            // Done with what is being found, or else now.
            true if self.comparing.is_some() => {}
            true => self.cut(cx),
            false => {
                self.cuts.clear();
                self.set_cuts(cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn toggle_white_space(&mut self, cx: &mut Context<Self>) {
        self.white_space = match self.white_space {
            WhiteSpace::Ignored => WhiteSpace::Counts,
            _ => WhiteSpace::Ignored,
        };
        // What is the same is other lines now.
        self.cuts_again = self.leaves_out;
        self.compare(cx);
        cx.notify();
    }

    /// Whether it is to be in one column: as the user chose for this tab, or else as the
    /// settings say, or because there is no room for two.
    fn wants_one_column(&self, cx: &App) -> bool {
        let chosen = self.chosen[usize::from(is_narrow(self.width))];
        chosen.unwrap_or_else(|| begins_in_one_column(self.width, cx))
    }

    pub(crate) fn toggle_columns(&mut self, cx: &mut Context<Self>) {
        self.chosen[usize::from(is_narrow(self.width))] = Some(!self.wants_one_column(cx));
        cx.notify();
    }

    fn set_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        let before = self.wants_one_column(cx);
        self.width = width;
        if self.wants_one_column(cx) != before {
            cx.notify();
        }
    }

    /// Puts the two texts together before they are drawn: in one column or side by side.
    fn arrange(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let one = self.wants_one_column(cx);
        if one != self.in_one_column {
            self.in_one_column = one;
            self.aligned = None;
            let old = self.editors[0].focus_handle(cx);
            // It is not drawn any more, nor what is over it.
            let is_gone = one && !self.sides[1].is_nothing();
            if is_gone && old.contains_focused(window, cx) {
                self.focus_handle(cx).focus(window);
            }
        }
        if self.sides.iter().any(DiffSide::is_nothing) {
            // There may have been two before.
            for editor in &self.editors {
                editor.update(cx, |editor, cx| {
                    editor.show_removed(None, cx);
                    editor.set_gaps(&[], 0);
                });
            }
            return;
        }
        if !one {
            return self.align(window, cx);
        }
        if self.is_being_compared(cx) {
            return;
        }
        // A line that a cursor went to is shown with the rows.
        self.editors[1].update(cx, |editor, _| editor.rows_made(window));
        self.follow_cuts(cx);
        if self.aligned.is_some() {
            return;
        }
        let blocks = self.blocks.iter();
        let blocks = blocks.map(|[old, new]| (new.start, old.clone())).collect();
        let removed = self.editors[0].read(cx).removed_lines(blocks);
        self.editors[1].update(cx, |new, cx| {
            new.show_removed(Some(removed), cx);
        });
        self.aligned = Some([0, 0]);
    }

    /// Whether what is known of the two is not of the texts as they are.
    fn is_being_compared(&self, cx: &App) -> bool {
        let editors = self.editors.each_ref();
        let versions = editors.map(|it| it.read(cx).document().read(cx).version());
        self.compared != Some(versions)
    }

    /// Leaves rows empty where the other side has more, if the rows are others than when that
    /// was last done.
    fn align(&mut self, window: &Window, cx: &mut Context<Self>) {
        let editors = self.editors.clone();
        editors[1].update(cx, |new, cx| new.show_removed(None, cx));
        // Of a text that is being compared the empty rows go with it.
        if self.is_being_compared(cx) {
            return;
        }
        let made = |cx: &mut Context<Self>| {
            let made = editors.each_ref();
            made.map(|it| it.update(cx, |editor, _| editor.rows_made(window)))
        };
        // A line that a cursor went to is shown with the rows.
        made(cx);
        self.follow_cuts(cx);
        if self.aligned == Some(made(cx)) {
            return;
        }
        let rows = editors.each_ref();
        let rows = rows.map(|it| it.update(cx, |editor, _| editor.rows_of_lines(window).1));
        for (editor, (gaps, tail)) in editors.iter().zip(gaps(&self.blocks, &rows)) {
            editor.update(cx, |editor, _| editor.set_gaps(&gaps, tail));
        }
        self.aligned = Some(made(cx));
        // Each kept the line it had at the top, and they are to be beside each other: the
        // other goes where the one in use is.
        let leading = self.side_in_use(window, cx);
        let down = editors[leading].read(cx).scrolled().y;
        editors[1 - leading].update(cx, |editor, _| editor.scroll_down_to(down));
        self.scrolled = editors.each_ref().map(|it| it.read(cx).scrolled());
    }

    /// The editor of `side` was drawn again, or will be: the other goes where it went.
    fn scroll_the_other(&mut self, side: usize, cx: &mut Context<Self>) {
        let now = self.editors[side].read(cx).scrolled();
        let before = self.scrolled[side];
        // In one column the other is not drawn, and goes with this one when it is.
        if now == before || self.in_one_column {
            return;
        }
        let other = 1 - side;
        self.editors[other].update(cx, |editor, cx| {
            // Only the way it went: this side may be the narrower, and not be as far across.
            let mut to = editor.scrolled();
            if now.x != before.x {
                to.x = now.x;
            }
            if now.y != before.y {
                to.y = now.y;
            }
            editor.scroll_to(to, cx);
        });
        self.scrolled[side] = now;
        self.scrolled[other] = self.editors[other].read(cx).scrolled();
    }

    pub(crate) fn has_text(&self, side: usize) -> bool {
        matches!(self.sides[side].content, DiffContent::Text(_))
    }

    /// Whether what the file is in the version of `side` is `text`, and that is shown.
    pub(crate) fn has_this_text(&self, side: usize, text: &str, cx: &App) -> bool {
        self.has_text(side) && self.text(side, cx) == text
    }

    /// What the file is in the version of `side` is another now, or was not known.
    pub(crate) fn set_content(
        &mut self,
        side: usize,
        content: DiffContent,
        cx: &mut Context<Self>,
    ) {
        let text = match &content {
            DiffContent::Text(text) => text.as_str(),
            _ => "",
        };
        let shown = self.editors[side].read(cx).document().clone();
        if shown.read(cx).buffer().text() != text {
            shown.update(cx, |shown, cx| shown.reload(text, cx));
        }
        self.sides[side].content = content;
        self.coloured[side] = None;
        self.compare(cx);
        cx.notify();
    }

    /// The text of a side, as it is shown.
    pub(crate) fn text(&self, side: usize, cx: &App) -> String {
        self.editors[side].read(cx).buffer().text()
    }

    /// Whether it compares what is saved of `document` with what is in its editors.
    fn is_of_saved(&self, document: &Entity<Document>) -> bool {
        let [old, new] = self.sides.each_ref().map(|side| &side.content);
        let saved = matches!(old, DiffContent::Saved(its) if its == document);
        saved && matches!(new, DiffContent::Edited(its) if its == document)
    }

    /// Whether it compares these texts, called the same.
    fn is_of_texts(&self, sides: &[DiffSide; 2]) -> bool {
        self.sides.iter().zip(sides).all(|(its, side)| {
            let is_same = match (&its.content, &side.content) {
                (DiffContent::Text(its), DiffContent::Text(text)) => its == text,
                _ => false,
            };
            is_same && its.title == side.title && its.path == side.path
        })
    }

    /// Where the file is in the new version.
    pub(crate) fn path(&self) -> &Path {
        &self.sides[1].path
    }

    /// What its tab says.
    fn title(&self) -> String {
        let [old, new] = &self.sides;
        match old.path == new.path {
            true => format!("{} ({} ↔ {})", tab_title(&new.path), old.title, new.title),
            false => format!("{} ↔ {}", tab_title(&old.path), tab_title(&new.path)),
        }
    }

    /// The file that is the new version is at `path` now, and so is what is saved of it.
    /// Returns what the tab says then.
    pub(crate) fn file_moved(&mut self, path: &Path, cx: &mut Context<Self>) -> String {
        let DiffContent::Edited(file) = &self.sides[1].content else {
            return self.title();
        };
        let file = file.clone();
        for side in &mut self.sides {
            let its = match &side.content {
                DiffContent::Edited(its) | DiffContent::Saved(its) => Some(its),
                _ => None,
            };
            if its == Some(&file) {
                side.path = path.to_path_buf();
            }
        }
        // It may be of another language.
        self.coloured = [None; 2];
        self.compare(cx);
        self.title()
    }

    /// How many lines were removed and added.
    fn counts(&self) -> [usize; 2] {
        [0, 1].map(|side| self.blocks.iter().map(|block| block[side].len()).sum())
    }

    pub(crate) fn has_changes(&self) -> bool {
        !self.blocks.is_empty()
    }

    /// Puts the cursor in the next block that differs, or the one before: after the last is
    /// the first.
    pub(crate) fn step(&mut self, forward: bool, window: &Window, cx: &mut Context<Self>) {
        let side = self.side_in_use(window, cx);
        let found = self.next_block(side, forward, cx);
        let wrapped = match forward {
            true => 0,
            false => self.blocks.len().saturating_sub(1),
        };
        if self.has_changes() {
            self.go_to_on(side, found.unwrap_or(wrapped), cx);
        }
    }

    /// The block after the cursor of a side, or before it.
    fn next_block(&self, side: usize, forward: bool, cx: &App) -> Option<usize> {
        let line = self.cursor_line(side, cx);
        let last = self.editors[side].read(cx).buffer().line_count() - 1;
        let mut starts = self.blocks.iter().map(|block| block[side].start.min(last));
        match forward {
            true => starts.position(|start| start > line),
            false => starts.rposition(|start| start < line),
        }
    }

    fn cursor_line(&self, side: usize, cx: &App) -> usize {
        let editor = self.editors[side].read(cx);
        let head = editor.buffer().clip_offset(editor.selection().head());
        let point = editor.buffer().offset_to_point(head).unwrap_or_default();
        point.line
    }

    /// As [`Self::step`] for a block of a page: returns whether there is one more that way.
    pub(crate) fn step_in_page(
        &mut self,
        forward: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let side = self.side_in_use(window, cx);
        let found = self.next_block(side, forward, cx);
        if let Some(block) = found {
            self.go_to_on(side, block, cx);
        }
        found.is_some()
    }

    /// The first block that differs, or the last. With `past`, how far down in the texts, the
    /// first from there on, or the last before it.
    pub(crate) fn end_in_page(
        &self,
        forward: bool,
        past: Option<Pixels>,
        cx: &App,
    ) -> Option<usize> {
        let side = usize::from(!self.sides[1].is_nothing());
        let editor = self.editors[side].read(cx);
        let line_height = editor.options().line_height;
        let is_after = |block: &LineBlock| {
            let top = line_height * editor.rows_of_block(&block[side]).start as f32;
            past.is_none_or(|past| top >= past)
        };
        let mut blocks = self.blocks.iter();
        match forward {
            true => blocks.position(is_after),
            false => blocks.rposition(|block| past.is_none() || !is_after(block)),
        }
    }

    /// Goes to a block with the keyboard.
    pub(crate) fn enter_in_page(
        &mut self,
        block: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go_to(block, cx);
        self.focus_handle(cx).focus(window);
    }

    /// The line of the new version that the cursor is at, or the one in the place of that of
    /// the old. Without the keyboard, the first that differs.
    pub(crate) fn new_line_in_page(&self, window: &Window, cx: &App) -> usize {
        if !self.has_keyboard(window, cx) {
            return self.blocks.first().map_or(0, |[_, new]| new.start);
        }
        match self.side_in_use(window, cx) {
            0 => new_line_of(&self.blocks, self.cursor_line(0, cx)),
            _ => self.cursor_line(1, cx),
        }
    }

    /// The side with the keyboard, or the one that takes it.
    fn side_in_use(&self, window: &Window, cx: &App) -> usize {
        match self.editors[0].focus_handle(cx).is_focused(window) || self.sides[1].is_nothing() {
            true => 0,
            false => 1,
        }
    }

    fn go_to(&mut self, block: usize, cx: &mut Context<Self>) {
        let side = usize::from(!self.sides[1].is_nothing());
        self.go_to_on(side, block, cx);
    }

    fn go_to_on(&mut self, side: usize, block: usize, cx: &mut Context<Self>) {
        let Some(block) = self.blocks.get(block) else {
            return;
        };
        let line = block[side].start;
        self.editors[side].update(cx, |editor, cx| {
            let line = line.min(editor.buffer().line_count() - 1);
            let start = editor.buffer().point_to_offset(Point::new(line, 0));
            editor.jump_to(Selection::cursor(start.unwrap_or(0)), cx);
        });
    }

    /// What there is to say in place of the two texts.
    pub(crate) fn message(&self, cx: &App) -> Option<SharedString> {
        let reasons = self.sides.iter().filter_map(|side| match &side.content {
            DiffContent::NotShown(why) => Some(format!("{}: {why}", side.title)),
            _ => None,
        });
        let reasons: Vec<_> = reasons.collect();
        if !reasons.is_empty() {
            return Some(reasons.join("\n").into());
        }
        // A file is typed in, also when there is nothing in it.
        if self.is_file {
            return None;
        }
        let is_empty = |editor: &Entity<Editor>| editor.read(cx).buffer().is_empty();
        let all_empty = self.editors.iter().all(is_empty);
        (all_empty && self.compared.is_some()).then(|| {
            let is_new = self.sides[0].is_nothing();
            match (is_new, self.sides[1].is_nothing()) {
                (false, false) => "The file is empty in both versions.",
                (true, false) => "The file is new, and empty.",
                (false, true) => "The file was empty, and is deleted.",
                (true, true) => "The file is in neither version.",
            }
            .into()
        })
    }

    fn render_header(&self, side: usize, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let one = self.in_one_column;
        // Only one that has another name needs to say it.
        let has_moved = self.sides[0].path != self.sides[1].path;
        let title = |side: usize| {
            let its = &self.sides[side];
            let name = has_moved.then(|| SharedString::from(tab_title(&its.path)));
            let name = name.map(|name| div().text_color(colors.text).one_line(name));
            let title = div().one_line(its.title.clone());
            name.into_iter().chain([title])
        };
        let titles: Vec<Div> = match one {
            true => title(0).chain([div().child("↔")]).chain(title(1)).collect(),
            false => title(side).collect(),
        };
        let counts = self.counts();
        let is_right = side == 1;
        let is_equal = self.compared.is_some() && !self.has_changes();
        let looks = [("−", colors.test_failed), ("+", colors.test_passed)];
        let count = |side: usize| {
            let (sign, color) = looks[side];
            let count = Some(counts[side]).filter(|count| *count > 0)?;
            Some(div().text_color(color).child(format!("{sign}{count}")))
        };
        let what: Vec<Div> = match is_equal && is_right {
            true => vec![div().child("No differences")],
            false if one => [count(0), count(1)].into_iter().flatten().collect(),
            false => count(side).into_iter().collect(),
        };
        let ignores = self.white_space == WhiteSpace::Ignored;
        let choices = is_right.then(|| {
            let choice =
                |id: &str, title: &str, sign, is_on: bool, act: Act, cx: &mut Context<_>| {
                    let button = sign_row_button(id.into(), title.into(), sign, cx);
                    let button = button.when(is_on, |it| it.text_color(colors.accent));
                    button.on_click(cx.listener(move |this, _, _, cx| act(this, cx)))
                };
            let (title, act) = ("Leave Out White Space", Self::toggle_white_space as Act);
            let white_space = choice("diff-white-space", title, "␣", ignores, act, cx);
            let is_cut = !self.cuts.is_empty();
            let (title, act) = ("Leave Out What Is the Same", Self::toggle_cuts as Act);
            let same = choice("diff-same", title, "⋯", is_cut, act, cx);
            let (title, act) = ("In One Column", Self::toggle_columns as Act);
            let columns = choice("diff-one-column", title, "▤", one, act, cx);
            div()
                .flex()
                .child(columns)
                .child(white_space)
                .when(self.has_changes(), |it| it.child(same))
        });
        let steps = (is_right && self.has_changes()).then(|| {
            let step = |id: &str, title: &str, sign, forward, cx: &mut Context<Self>| {
                let button = sign_row_button(id.into(), title.into(), sign, cx);
                button.on_click(cx.listener(move |this, _, window, cx| {
                    this.step(forward, window, cx);
                }))
            };
            let previous = step("diff-previous", "Previous Change", "↑", false, cx);
            let next = step("diff-next", "Next Change", "↓", true, cx);
            div().flex().child(previous).child(next)
        });
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .px_3()
            .flex()
            .items_center()
            .gap_2()
            .text_color(colors.text_muted)
            .children(titles)
            .children(what)
            .child(div().flex_1())
            .children(choices)
            .children(steps)
    }

    fn render_side(&self, side: usize, cx: &App) -> AnyElement {
        let colors = xm_theme::colors(cx);
        let half = div().flex_1().min_w_0().h_full();
        let half = half.when(side == 1 && !self.in_one_column, |it| {
            it.border_l_1().border_color(colors.surface_border)
        });
        if !self.sides[side].is_nothing() {
            return half.child(self.editors[side].clone()).into_any_element();
        }
        half.flex()
            .justify_center()
            .p_4()
            .text_color(colors.text_muted)
            .child("The file is not in this version.")
            .into_any_element()
    }
}

impl DiffSide {
    fn is_nothing(&self) -> bool {
        matches!(self.content, DiffContent::Nothing)
    }

    fn is_not_shown(&self) -> bool {
        matches!(self.content, DiffContent::NotShown(_))
    }
}

impl Render for DiffTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Before the editors are drawn, which is after this.
        self.arrange(window, cx);
        let one = self.in_one_column;
        let colors = xm_theme::colors(cx);
        let header = div()
            .flex_none()
            .h(px(32.0))
            .flex()
            .border_b_1()
            .border_color(colors.surface_border)
            .children((!one).then(|| self.render_header(0, cx)))
            .child(self.render_header(1, cx));
        let body = match self.message(cx) {
            Some(message) => div()
                .debug_selector(|| "diff-message".into())
                // The editors are not drawn, and keys go through what is.
                .track_focus(&self.focus_handle(cx))
                .flex_1()
                .p_4()
                .text_color(colors.text_muted)
                .child(message),
            None => {
                // Of one that is deleted there is only the old text.
                let is_gone = self.sides[1].is_nothing();
                let old = (!self.hides_old()).then(|| self.render_side(0, cx));
                let new = (!one || !is_gone).then(|| self.render_side(1, cx));
                let body = div().relative().flex_1().min_h_0().flex().overflow_hidden();
                let acts = self.render_line_actions(window, cx);
                body.children(old).children(new).children(acts)
            }
        };
        if self.in_page {
            return div().size_full().flex().flex_col().child(body);
        }
        let this = cx.weak_entity();
        let measure = canvas(
            move |bounds, _, cx| {
                // Not while it is being drawn.
                cx.defer(move |cx| {
                    let width = bounds.size.width;
                    let _ = this.update(cx, |this, cx| {
                        if this.width != width {
                            this.set_width(width, cx);
                        }
                    });
                });
            },
            |_, _, _, _| {},
        );
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.editor_background)
            .text_color(colors.text)
            .text_size(px(13.0))
            .child(measure.absolute().size_full())
            .child(header)
            .child(body)
    }
}

/// The line of the new version that is in the place of `line` of the old.
fn new_line_of(blocks: &[[Range<usize>; 2]], line: usize) -> usize {
    match blocks.iter().rfind(|[old, _]| old.start <= line) {
        None => line,
        Some([old, new]) if line < old.end => {
            new.start + (line - old.start).min(new.len().saturating_sub(1))
        }
        Some([old, new]) => new.end + (line - old.end),
    }
}

/// Whether there is no room for two texts beside each other. Nothing is said of what was not
/// drawn yet.
pub(crate) fn is_narrow(width: Pixels) -> bool {
    width > px(0.0) && width < NARROW
}

/// Whether two versions are in one column until the user chooses.
pub(crate) fn begins_in_one_column(width: Pixels, cx: &App) -> bool {
    let settings = Settings::global(cx);
    let first = settings.and_then(|it| it.read(cx).get(ONE_COLUMN_KEY, None));
    is_narrow(width) || first.unwrap_or(false)
}

/// Registers the setting for how two versions are first shown.
///
/// # Errors
/// If its key is taken.
pub(crate) fn register_setting(registry: &mut SettingsRegistry) -> Result<(), RegisterError> {
    registry.register(Setting {
        key: ONE_COLUMN_KEY.into(),
        kind: Kind::Bool,
        default: Value::Bool(false),
        description: "Whether two versions of a file are first shown in one column, with the \
                      lines that were removed above the new ones, and not side by side. A \
                      narrow tab always begins in one column."
            .into(),
        per_language: false,
    })
}

/// What differs between the two texts, of which one may be of no file: then all of the other
/// does.
fn find(texts: &[String; 2], is_nothing: [bool; 2], white_space: WhiteSpace) -> Found {
    if is_nothing.contains(&true) {
        let lines = [0, 1].map(|side| match is_nothing[side] {
            true => 0..0,
            false => 0..texts[side].lines().count(),
        });
        let has_some = lines.iter().any(|lines| !lines.is_empty());
        return Found {
            blocks: has_some.then_some(lines).into_iter().collect(),
            ..Default::default()
        };
    }
    let blocks = compare(&texts[0], &texts[1], white_space);
    let lines = texts.each_ref().map(|text| Lines::new(text, &[]));
    let mut found = Found::default();
    for block in blocks {
        let block = [block.before, block.after];
        if block.iter().all(|lines| !lines.is_empty()) {
            let at = [0, 1].map(|side| lines[side].ranges(&block[side]));
            let (old, new) = compare_words(&texts[0][at[0].clone()], &texts[1][at[1].clone()]);
            for (side, words) in [old, new].into_iter().enumerate() {
                let from = at[side].start;
                let words = words.into_iter();
                let words = words.map(|word| from + word.start..from + word.end);
                let words = words.filter(|word| {
                    let is_blank = || texts[side][word.clone()].trim().is_empty();
                    white_space == WhiteSpace::Counts || !is_blank()
                });
                found.words[side].extend(words);
            }
        }
        found.blocks.push(block);
    }
    found
}

/// The lines to leave out on each side: of those that are the same between two blocks, all
/// but the nearest to them. `counts` is how many lines each side has. With no block nothing
/// is.
fn cuts(blocks: &[[Range<usize>; 2]], counts: [usize; 2]) -> Vec<[Range<usize>; 2]> {
    let mut cuts = Vec::new();
    if blocks.is_empty() {
        return cuts;
    }
    let end = counts.map(|count| count..count);
    let mut at = [0, 0];
    for (index, block) in blocks.iter().chain([&end]).enumerate() {
        let before = if index == 0 { 0 } else { AROUND };
        let after = if index == blocks.len() { 0 } else { AROUND };
        let cut = [0, 1].map(|side| at[side] + before..block[side].start.saturating_sub(after));
        // A row says so little that it is not worth the place of a few lines.
        if cut.iter().all(|lines| lines.end >= lines.start + LEAST_CUT) {
            cuts.push(cut);
        }
        at = [block[0].end, block[1].end];
    }
    cuts
}

/// What of `cuts` is in the lines `kept` of one side. Both are in order.
fn within(
    cuts: &[[Range<usize>; 2]],
    side: usize,
    kept: &[Range<usize>],
) -> Vec<[Range<usize>; 2]> {
    let parts = cuts.iter().flat_map(|cut| {
        let first = kept.partition_point(|kept| kept.end <= cut[side].start);
        let near = kept[first..].iter();
        let near = near.take_while(|kept| kept.start < cut[side].end);
        near.filter_map(move |kept| {
            let start = kept.start.max(cut[side].start);
            let end = kept.end.min(cut[side].end);
            // As far into the other side.
            let lines = |from: usize| {
                let from = cut[from].start;
                from + start - cut[side].start..from + end.saturating_sub(cut[side].start)
            };
            (start < end).then(|| [lines(0), lines(1)])
        })
    });
    parts.collect()
}

/// The rows to leave empty on each side, before lines and after the last, for the lines that
/// are the same to be beside each other, and the first of each block; `rows` are those that
/// the lines of each side take. A line that is folded away on one side is beside nothing.
fn gaps(
    blocks: &[[Range<usize>; 2]],
    rows: &[Vec<DrawnRows>; 2],
) -> [(Vec<(usize, usize)>, usize); 2] {
    let mut gaps = [Vec::new(), Vec::new()];
    // The rows so far, and the next line, of each side.
    let (mut total, mut at) = ([0, 0], [0, 0]);
    let mut take = |lines: [Option<usize>; 2], total: &mut [usize; 2]| {
        let of = [0, 1].map(|side| {
            let line = lines[side].and_then(|line| rows[side].get(line));
            line.copied().unwrap_or_default()
        });
        if let ([Some(left), Some(right)], true) = (lines, of.iter().all(|it| it.own > 0)) {
            // Their texts, whatever is above them.
            let starts = [0, 1].map(|side| total[side] + of[side].above);
            let behind = usize::from(starts[1] < starts[0]);
            let missing = starts[0].abs_diff(starts[1]);
            if missing > 0 {
                gaps[behind].push(([left, right][behind], missing));
                total[behind] += missing;
            }
        }
        for side in [0, 1] {
            total[side] += of[side].above + of[side].own;
        }
    };
    let end = [0, 1].map(|side| rows[side].len()..rows[side].len());
    for block in blocks.iter().chain([&end]) {
        while at[0] < block[0].start && at[1] < block[1].start {
            take([Some(at[0]), Some(at[1])], &mut total);
            at = [at[0] + 1, at[1] + 1];
        }
        at = [block[0].start, block[1].start];
        if at[0] < block[0].end && at[1] < block[1].end {
            take([Some(at[0]), Some(at[1])], &mut total);
            at = [at[0] + 1, at[1] + 1];
        }
        for line in at[0]..block[0].end {
            take([Some(line), None], &mut total);
        }
        for line in at[1]..block[1].end {
            take([None, Some(line)], &mut total);
        }
        at = [block[0].end, block[1].end];
    }
    let most = total[0].max(total[1]);
    let [left, right] = gaps;
    [(left, most - total[0]), (right, most - total[1])]
}

impl Workspace {
    /// Opens a tab with two versions of a file side by side. Returns what it is known by. If
    /// the new one is what is in the editors of an open file, it is one more of them.
    pub fn open_diff(
        &mut self,
        sides: [DiffSide; 2],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::EntityId {
        let shown = match &sides[1].content {
            DiffContent::Edited(document) => self.editor_of_file(document, cx),
            _ => None,
        };
        let Some(shown) = shown else {
            let tab = cx.new(|cx| DiffTab::new(sides, false, window, cx));
            let title = tab.read(cx).title();
            return self.open_view_tab(title, CustomEditorView::new(tab, cx), window, cx);
        };
        let editor = self.open_diff_of_file(sides, window, cx);
        self.add_editor_of_file(&shown, &editor, cx);
        editor.entity_id()
    }

    /// Opens a tab with two versions of a file, of which the new one is what is in its
    /// editors, and gives the one it has for that: it is still to be made one of the file.
    pub(crate) fn open_diff_of_file(
        &mut self,
        sides: [DiffSide; 2],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Editor> {
        let tab = cx.new(|cx| DiffTab::new(sides, true, window, cx));
        let title = tab.read(cx).title();
        let editor = tab.read(cx).editors[1].clone();
        self.follow_editor(&editor, window, cx);
        let modified = editor.read(cx).is_modified(cx);
        let focus_handle = tab.focus_handle(cx);
        self.area.pane.update(cx, |pane, cx| {
            pane.open_tab_around(title, tab.into(), editor.clone(), focus_handle);
            pane.set_modified(editor.entity_id(), modified);
            cx.notify();
        });
        self.focus_active_tab(window, cx);
        editor
    }

    /// A text editor of the open file that has `document`. `None` for one shown by an editor
    /// of a plugin that works on its text: that one edits it.
    fn editor_of_file(&self, document: &Entity<Document>, cx: &App) -> Option<Entity<Editor>> {
        let editors = self.open_files.iter().filter_map(|file| {
            let view = file.views.iter().filter(|_| file.custom_editor.is_none());
            view.copied().find_map(|view| self.editor_of(view, cx))
        });
        let mut editors = editors.filter(|editor| editor.read(cx).document() == document);
        editors.next()
    }

    /// The comparison in the tab known by `view`, if it has one.
    pub(crate) fn diff_of(&self, view: gpui::EntityId, cx: &App) -> Option<Entity<DiffTab>> {
        let pane = self.pane_of(view, cx)?;
        let pane = pane.read(cx);
        pane.view(pane.index_of(view)?)?.clone().downcast().ok()
    }

    pub(crate) fn is_diff(&self, view: gpui::EntityId, cx: &App) -> bool {
        self.diff_of(view, cx).is_some()
    }

    /// Compare with Saved: what was changed in the active file since it was saved.
    pub(crate) fn compare_with_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, document)) = self.active_text_file(cx) else {
            return;
        };
        if self.show_diff(|diff| diff.is_of_saved(&document), window, cx) {
            return;
        }
        let side = |title: &'static str, content| DiffSide {
            title: title.into(),
            path: path.clone(),
            content,
        };
        let saved = side("Saved", DiffContent::Saved(document.clone()));
        let edited = side("Edited", DiffContent::Edited(document));
        self.open_diff([saved, edited], window, cx);
    }

    /// Compares two texts of a file, in the tab there is if that was asked for before.
    pub(crate) fn compare_texts(
        &mut self,
        sides: [DiffSide; 2],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.show_diff(|diff| diff.is_of_texts(&sides), window, cx) {
            self.open_diff(sides, window, cx);
        }
    }

    /// Goes to the tab with the comparison that `is_it`. Returns whether there is one.
    fn show_diff(
        &mut self,
        is_it: impl Fn(&DiffTab) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let panes = self.all_panes();
        let mut views = panes.iter().flat_map(|pane| pane.read(cx).ids());
        let there = views.find(|view| {
            let diff = self.diff_of(*view, cx);
            diff.is_some_and(|diff| is_it(diff.read(cx)))
        });
        drop(views);
        if let Some(view) = there {
            self.show_tab(view, window, cx);
        }
        there.is_some()
    }

    /// The file of the active tab and its document, if it is shown as text or by an editor
    /// that works on its text.
    pub(crate) fn active_text_file(&self, cx: &App) -> Option<(PathBuf, Entity<Document>)> {
        let view = self.area.pane.read(cx).active_id()?;
        let mut files = self.open_files.iter();
        let file = files.find(|file| file.views.contains(&view))?;
        Some((file.path.clone(), self.view_document(view, cx)?))
    }

    /// The comparison of the active tab, if it has one.
    pub(crate) fn active_diff(&self, cx: &App) -> Option<Entity<DiffTab>> {
        self.diff_of(self.area.pane.read(cx).active_id()?, cx)
    }

    /// Next Change and Previous Change.
    pub(crate) fn step_change(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(page) = self.active_changes_page(cx) {
            return page.update(cx, |page, cx| page.step(forward, window, cx));
        }
        match self.active_diff(cx) {
            Some(diff) => diff.update(cx, |diff, cx| diff.step(forward, window, cx)),
            None => self.step_changed_lines(forward, window, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(rows: &[usize]) -> Vec<DrawnRows> {
        rows.iter()
            .map(|own| DrawnRows {
                above: 0,
                own: *own,
            })
            .collect()
    }

    #[test]
    fn what_is_the_same_and_far_from_what_differs_is_left_out() {
        // Ten lines before the first block, eleven between them, and seven after.
        let blocks = [[10..11, 10..13], [22..24, 24..24]];
        let all = cuts(&blocks, [31, 31]);
        assert_eq!(all, [[0..7, 0..7], [14..19, 16..21], [27..31, 27..31]]);
        // Too few are not worth a row, and with nothing to look at nothing is left out.
        assert_eq!(cuts(&blocks, [30, 30]).len(), 2);
        assert_eq!(cuts(&[], [30, 30]).len(), 0);
        // What one side still leaves out, the other does too, as far into it.
        let kept = [0..7, 15..16, 18..30];
        let left = within(&all, 0, &kept);
        let expected = [
            [0..7, 0..7],
            [15..16, 17..18],
            [18..19, 20..21],
            [27..30, 27..30],
        ];
        assert_eq!(left, expected);
        assert_eq!(within(&all, 1, &[8..12, 13..16]).len(), 0);
    }

    #[test]
    fn rows_are_left_empty_where_the_other_side_has_more() {
        // Three lines for one, one removed, and two more at the end.
        let blocks = [[1..2, 1..4], [3..4, 5..5], [5..5, 6..8]];
        let texts = [rows(&[1; 5]), rows(&[1; 8])];
        let [left, right] = gaps(&blocks, &texts);
        assert_eq!(left, (vec![(2, 2)], 2));
        assert_eq!(right, (vec![(5, 1)], 0));
    }

    #[test]
    fn lines_that_wrap_or_are_folded_or_have_texts_above_stay_beside_theirs() {
        // The first line wraps on the left; the third is folded away on the right.
        let texts = [rows(&[3, 1, 1, 1]), rows(&[1, 1, 0, 1])];
        let [left, right] = gaps(&[], &texts);
        assert_eq!(left, (vec![], 0));
        assert_eq!(right, (vec![(1, 2), (3, 1)], 0));
        // What is above a line on one side does not move its text away from the other's.
        let mut with_text = rows(&[1, 1]);
        with_text[1].above = 1;
        let [left, right] = gaps(&[], &[rows(&[1, 1]), with_text]);
        assert_eq!((left, right), ((vec![(1, 1)], 0), (vec![], 0)));
    }

    #[test]
    fn the_words_that_differ_are_found_in_each_text() {
        let texts = [
            "a\nlet x = one;\nb".to_owned(),
            "a\nlet x = two;\nb\nc".to_owned(),
        ];
        let found = find(&texts, [false; 2], WhiteSpace::Counts);
        assert_eq!(found.blocks, [[1..2, 1..2], [3..3, 3..4]]);
        let words = |side: usize| {
            let words = found.words[side].iter();
            words.map(|at| &texts[side][at.clone()]).collect::<Vec<_>>()
        };
        assert_eq!((words(0), words(1)), (vec!["one"], vec!["two"]));
        // Of a file that is not in a version every line differs, the empty ones too.
        let texts = [String::new(), "a\n\nb".to_owned()];
        assert_eq!(
            find(&texts, [true, false], WhiteSpace::Counts).blocks,
            [[0..0, 0..3]]
        );
        assert!(
            find(&Default::default(), [true, false], WhiteSpace::Counts)
                .blocks
                .is_empty()
        );
    }

    #[gpui::test]
    fn two_versions_are_shown_in_one_column(cx: &mut gpui::TestAppContext) {
        use crate::tests::{TestFolder, open_workspace};
        use crate::{CompareWithSaved, Save, ToggleDiffColumns};
        let folder = TestFolder::new("diff-one-column", &["a.txt"]);
        let path = folder.0.join("a.txt");
        let lines: Vec<String> = (0..100).map(|line| format!("line {line}")).collect();
        std::fs::write(&path, lines.join("\n")).unwrap();
        let settings = folder.0.join("settings.toml");
        std::fs::write(&settings, "").unwrap();
        cx.update(|cx| {
            let mut registry = SettingsRegistry::default();
            crate::register_source_control_settings(&mut registry).unwrap();
            crate::init_settings(registry, Some(settings.clone()), cx);
        });
        let (workspace, cx) = open_workspace(cx);
        cx.simulate_resize(gpui::size(px(1600.0), px(800.0)));
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(&path, window, cx);
        });
        cx.run_until_parked();
        let document = workspace.read_with(cx, |it, cx| it.active_text_file(cx).unwrap().1);
        document.update(cx, |document, cx| {
            let at = document.buffer().text().find("line 50\n").unwrap();
            document.replace(&[(at..at + 16, "fifty\n")], cx);
        });
        cx.dispatch_action(CompareWithSaved);
        cx.run_until_parked();
        let diff = workspace.read_with(cx, |it, cx| it.active_diff(cx).unwrap());
        // Whether it is one column, in which row line 52 of the new text is, and the cuts.
        let state = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            diff.read_with(cx, |it, cx| {
                let new = it.editors[1].read(cx);
                (it.in_one_column, new.row_of(52), new.cuts().len())
            })
        };
        // After the row of a cut, five lines, and a row beside the second that was removed; or
        // two rows, with the two that were.
        assert_eq!(state(cx), (false, 7, 2));
        let old = diff.read_with(cx, |it, _| it.editors[0].clone());
        let is_in = |editor: &Entity<Editor>, cx: &mut gpui::VisualTestContext| {
            let editor = editor.clone();
            cx.update(|window, cx| editor.focus_handle(cx).is_focused(window))
        };
        cx.update(|window, cx| old.focus_handle(cx).focus(window));
        cx.dispatch_action(ToggleDiffColumns);
        assert_eq!(state(cx), (true, 8, 2));
        let new = diff.read_with(cx, |it, _| it.editors[1].clone());
        assert!(is_in(&new, cx) && !is_in(&old, cx));

        // It is the file: typed in, compared and saved.
        cx.dispatch_action(crate::NextChange);
        cx.simulate_input("x\n");
        cx.run_until_parked();
        let blocks = diff.read_with(cx, |it, _| it.blocks.clone());
        assert_eq!(blocks, [[50..52, 50..52]]);
        assert_eq!(state(cx), (true, 8, 2));
        cx.dispatch_action(Save);
        cx.run_until_parked();
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("line 49\nx\nfifty\nline 52")
        );
        assert!(!diff.read_with(cx, |it, _| it.has_changes()));

        // Side by side again; and where there is no room, whatever was chosen, one column.
        cx.dispatch_action(ToggleDiffColumns);
        assert!(!state(cx).0);
        let resize = |width: f32, cx: &mut gpui::VisualTestContext| {
            cx.simulate_resize(gpui::size(px(width), px(800.0)));
        };
        resize(700.0, cx);
        assert!(state(cx).0);
        let at = cx.debug_bounds("diff-one-column").unwrap().center();
        cx.simulate_click(at, gpui::Modifiers::default());
        assert!(!state(cx).0);
        // What was chosen with room is there again with it.
        cx.dispatch_action(ToggleDiffColumns);
        resize(1600.0, cx);
        assert!(!state(cx).0);

        // With nothing chosen, as the settings say, also when they change.
        diff.update(cx, |diff, _| diff.chosen = [None; 2]);
        std::fs::write(&settings, "diff.one_column = true\n").unwrap();
        cx.executor().advance_clock(xm_settings::READ_INTERVAL);
        assert!(state(cx).0);
    }

    #[gpui::test]
    fn in_one_column_the_old_lines_go_with_the_old_version(cx: &mut gpui::TestAppContext) {
        let side = |title: &'static str, text: &str| DiffSide {
            title: title.into(),
            path: "a".into(),
            content: DiffContent::Text(text.into()),
        };
        cx.update(xm_theme::init);
        let sides = [side("old", "one\ntwo\nthree"), side("new", "one\nthree")];
        let (diff, cx) = cx.add_window_view(|window, cx| DiffTab::new(sides, false, window, cx));
        // The row of the last line, after the one that was removed.
        let last = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            diff.read_with(cx, |it, cx| {
                (it.in_one_column, it.editors[1].read(cx).row_of(1))
            })
        };
        diff.update(cx, |diff, cx| diff.toggle_columns(cx));
        assert_eq!(last(cx), (true, 2));
        diff.update(cx, |diff, cx| diff.set_content(0, DiffContent::Nothing, cx));
        assert_eq!(last(cx), (true, 1));
    }
}
