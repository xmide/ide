//! A set of changes on one page that scrolls, as a pull request is read: each file is a block
//! with what it is called, what happened to it and its two versions compared under that, side
//! by side or in one column for the whole page.
//!
//! The page knows nothing of source control: whoever opens it gives the files, and reads the
//! versions of one when they are asked for. That is when a block comes near what is in view:
//! only then is it read, compared and drawn, so that hundreds of files cost what a few do. How
//! high a block is is not known before; the place of the page is therefore a block and how
//! much of it is over the top, and nothing in view moves as the others get their size.
//!
//! A block is a [`DiffTab`] of which only the part in view is drawn: its editors are as high as
//! that part, and scrolled as far as what is over it. The page does the scrolling, and follows
//! an editor that scrolled by itself, to its cursor.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Context, Entity, EntityId, FocusHandle, Focusable, Hitbox,
    HitboxBehavior, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Render, ScrollWheelEvent, SharedString, Task, Window, canvas, div, prelude::*, px,
};
use xm_icons::{Icon, icon};
use xm_scm::{FileState, SetSwitch};
use xm_theme::{OneLine, ThemeColors};

use crate::Workspace;
use crate::change_tabs::{Versions, content};
use crate::changes_files::FilesSide;
use crate::custom_editors::CustomEditorView;
use crate::diff_tab::{DiffContent, DiffSide, DiffTab, begins_in_one_column, is_narrow};
use crate::file_versions::Read;
use crate::go_to_file::check_box;
use crate::icon_button::{row_button, sign_row_button};
use crate::line_actions::{ActOnLines, LineAction, WantActOnLines};
use crate::source_control_panel::state_mark;

mod viewed;

pub(crate) use viewed::Viewed;
use viewed::WasRead;

/// How high the name of a file is, and what is under its block.
const HEADER: f32 = 32.0;
const UNDER: f32 = 10.0;
/// How high a block is taken to be until it is known.
const UNREAD: f32 = 240.0;
/// How many blocks before those in view, and after them, are read too.
const AHEAD: usize = 3;
/// Texts of more bytes than this are shown when that is asked for, and so are those with a
/// longer line: no person wrote it.
const LARGE: usize = 200_000;
const LONG_LINE: usize = 5_000;
/// How many blocks keep their texts when they are out of view.
const KEPT: usize = 60;
/// How wide the bar at the right is, and how high its thumb at least.
const BAR: Pixels = px(12.0);
const THUMB: f32 = 24.0;

/// A file of a set of changes.
#[derive(Clone, Debug)]
pub(crate) struct PageFile {
    /// Where it is, and where it was if that is another place.
    pub path: String,
    pub old_path: Option<String>,
    /// The file to be opened for it, if there is one.
    pub on_disk: Option<PathBuf>,
    pub state: FileState,
    /// How many lines were removed and added, if that is known before it is read.
    pub counts: Option<[usize; 2]>,
    /// A program wrote it: it is shown when that is asked for.
    pub is_generated: bool,
    /// What is compared: it is read again when this is other.
    pub versions: Option<Versions>,
}

/// Reads those of the two versions of a file that are asked for.
pub(crate) type ReadChange = Rc<dyn Fn(&PageFile, [bool; 2], &mut App) -> Task<Reads>>;
type Reads = [Option<Read>; 2];

/// Does what the user wants to lines of a file, whose new version was this text when they
/// were seen.
pub(crate) type ActInPage = Rc<dyn Fn(&PageFile, String, ActOnLines, &mut Window, &mut App)>;

/// The user turned something on or off.
pub(crate) type TurnSwitch = Rc<dyn Fn(SetSwitch, &mut App)>;

/// Opens a file at a line.
type OpenAt = Rc<dyn Fn(&Path, usize, &mut Window, &mut App)>;

/// On the way to the first change of a file, or the last, past those without any.
#[derive(Clone, Copy)]
struct Going {
    forward: bool,
    /// The block it is at, and how many more to look at.
    at: usize,
    left: usize,
    /// How far down in it what is seen begins, for the first one.
    past: Option<f32>,
}

impl Going {
    /// The block of lines to go to in a file.
    fn block_in(&self, tab: &DiffTab, cx: &App) -> Option<usize> {
        tab.end_in_page(self.forward, self.past.map(px), cx)
    }
}

/// What there is of the texts of a block.
enum Texts {
    Unread,
    /// For the first time.
    Reading,
    /// They are read again and compared when the user asks for them, for this reason.
    Held(SharedString),
    Shown(Entity<DiffTab>),
}

struct Block {
    file: PageFile,
    texts: Texts,
    /// Which of the texts that are shown are not those of now, for the versions being others
    /// or because they could not be read, and the reading of them.
    stale: [bool; 2],
    failed: [bool; 2],
    reading: Option<Task<()>>,
    /// The document of the editor that has the file, if there was one, and its version.
    document: Option<(EntityId, u64)>,
    was_read: [WasRead; 2],
    /// It is to be marked as read, once it is known what it is.
    is_wanted: bool,
    /// Whether it is what it was when it was marked is being looked at.
    checking: Option<Task<()>>,
    is_folded: bool,
    /// The user asked for it: it is shown however large it is.
    is_asked: bool,
    /// Its height is that of its texts.
    is_measured: bool,
    /// How high what is under the name is, as last known.
    height: f32,
    /// How many lines were removed and added, as last known.
    counts: Option<[usize; 2]>,
    /// How often the page had been drawn when it was last in view.
    seen: u64,
}

pub(crate) struct ChangesPage {
    titles: [SharedString; 2],
    blocks: Vec<Block>,
    read: ReadChange,
    open: OpenAt,
    /// What can be done to lines, and how.
    line_actions: Option<(Vec<LineAction>, ActInPage)>,
    /// Said beside the names of the versions.
    note: Option<SharedString>,
    switches: Vec<SetSwitch>,
    turned: Option<TurnSwitch>,
    /// The list of the files beside them.
    pub(crate) side: FilesSide,
    /// Those that the user marked as read.
    viewed: Viewed,
    /// The file that the user went to, without going into its texts.
    chosen_file: Option<usize>,
    going: Option<Going>,
    /// The block at the top, and how much of it is over that.
    pub(crate) at: (usize, f32),
    /// The block that was gone to: it stays at the top while those in view get their size.
    top: Option<usize>,
    /// Sent to its end, where it stays while the last blocks get their size.
    is_at_end: bool,
    /// What the user chose, one column or side by side: while there is room for two, and
    /// while there is not.
    chosen: [Option<bool>; 2],
    in_one_column: bool,
    /// How large the part with the blocks is; nothing before it is drawn once.
    bounds: Bounds<Pixels>,
    /// The blocks whose texts are drawn, and how far down each was scrolled for that.
    scrolled: Vec<(usize, Pixels)>,
    /// Where in the thumb of the bar it is held.
    held: Option<f32>,
    /// How often it was drawn.
    drawn: u64,
    focus: FocusHandle,
}

impl Focusable for ChangesPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The place `at`, moved to where there is something: inside a block, and with the last one
/// not over the bottom while there are more above.
fn clamped(at: (usize, f32), heights: &[f32], view: f32) -> (usize, f32) {
    let (mut index, mut over) = at;
    while over < 0.0 && index > 0 {
        index -= 1;
        over += heights[index];
    }
    while index < heights.len() && over >= heights[index] {
        over -= heights[index];
        index += 1;
    }
    // The last that can be at the top, for the page to end at the bottom.
    let (mut last, mut left) = (heights.len(), view);
    while last > 0 && left > 0.0 {
        last -= 1;
        left -= heights[last];
    }
    let end = (last, (-left).max(0.0));
    match index > end.0 || index == end.0 && over > end.1 {
        true => end,
        false => (index, over.max(0.0)),
    }
}

/// The blocks in view, and where the top of each is.
fn places(at: (usize, f32), heights: &[f32], view: f32) -> Vec<(usize, f32)> {
    let mut top = -at.1;
    let from = heights.iter().enumerate().skip(at.0);
    let all = from.map(|(index, height)| {
        let place = (index, top);
        top += height;
        place
    });
    all.take_while(|(_, top)| *top < view).collect()
}

/// Why a file is not shown at once, if so.
fn held_for(file: &PageFile, contents: &[DiffContent; 2]) -> Option<SharedString> {
    let texts = contents.iter().filter_map(|it| match it {
        DiffContent::Text(text) => Some(text.as_str()),
        _ => None,
    });
    let largest = texts.clone().max_by_key(|it| it.len()).unwrap_or_default();
    let is_long = |text: &str| text.split('\n').any(|line| line.len() > LONG_LINE);
    let kind = match () {
        () if file.is_generated => "Generated",
        () if largest.len() > LARGE => "Large",
        () if texts.clone().any(is_long) => "Long lines",
        () => return None,
    };
    let lines = largest.lines().count();
    let size = largest.len().div_ceil(1000);
    Some(format!("{kind}: {lines} lines, {size} KB").into())
}

impl Block {
    fn new(file: PageFile) -> Self {
        Self {
            texts: Texts::Unread,
            stale: [false; 2],
            failed: [false; 2],
            document: None,
            reading: None,
            was_read: [WasRead::No; 2],
            checking: None,
            is_wanted: false,
            is_folded: false,
            is_asked: false,
            is_measured: false,
            height: UNREAD,
            counts: file.counts,
            seen: 0,
            file,
        }
    }

    /// Whether what is shown is what its versions are now.
    fn is_as_it_says(&self) -> bool {
        self.reading.is_none() && self.stale == [false; 2] && self.failed == [false; 2]
    }

    /// Where the file is, if the new text is the one there.
    fn disk_path(&self) -> Option<&Path> {
        let is_there = self
            .file
            .versions
            .as_ref()
            .is_some_and(Versions::is_on_disk);
        self.file.on_disk.as_deref().filter(|_| is_there)
    }

    /// The file is this one now.
    fn set_file(&mut self, file: PageFile) {
        let is_other = match (&self.file.versions, &file.versions) {
            (Some(before), Some(now)) if self.file.old_path == file.old_path => {
                now.others_than(before)
            }
            _ => [true; 2],
        };
        for (side, is_other) in is_other.into_iter().enumerate() {
            if is_other || self.failed[side] || self.was_read[side] == WasRead::Failed {
                self.set_stale(side);
            }
        }
        // Those of what is shown are counted.
        let is_shown = matches!(self.texts, Texts::Shown(_));
        self.counts = file.counts.or(self.counts.filter(|_| is_shown));
        if self.file.is_generated && !file.is_generated && matches!(self.texts, Texts::Held(_)) {
            (self.texts, self.is_folded) = (Texts::Unread, false);
        }
        self.file = file;
    }
}

impl ChangesPage {
    fn new(
        titles: [SharedString; 2],
        files: Vec<PageFile>,
        read: ReadChange,
        open: OpenAt,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            titles,
            blocks: files.into_iter().map(Block::new).collect(),
            read,
            open,
            line_actions: None,
            note: None,
            switches: Vec::new(),
            turned: None,
            side: FilesSide::default(),
            viewed: Viewed::default(),
            chosen_file: None,
            going: None,
            top: None,
            at: (0, 0.0),
            chosen: [None; 2],
            in_one_column: false,
            is_at_end: false,
            bounds: Bounds::default(),
            scrolled: Vec::new(),
            held: None,
            drawn: 0,
            focus: cx.focus_handle(),
        }
    }

    /// Its files are these now. Of those that were there already what is shown stays, until
    /// it is read again where it is other; and what the user looks at stays where it is.
    pub(crate) fn set_files(
        &mut self,
        titles: [SharedString; 2],
        files: Vec<PageFile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path_of = |at: usize| self.blocks.get(at).map(|it| it.file.path.clone());
        let used = self.current(window, cx);
        let had_keyboard = used.filter(|at| match &self.blocks[*at].texts {
            Texts::Shown(tab) => tab.read(cx).has_keyboard(window, cx),
            _ => false,
        });
        let had_keyboard = had_keyboard.and_then(path_of);
        let chosen = self.chosen_file.and_then(path_of);
        let going = self.going.and_then(|it| Some((it, path_of(it.at)?)));
        let gone_to = self.top.and_then(path_of);
        // What is at the top, and what comes after it.
        let below = self.blocks.iter().skip(self.at.0);
        let below: Vec<String> = below.map(|it| it.file.path.clone()).collect();
        let before = self.blocks.drain(..);
        let mut before: HashMap<_, _> = before.map(|it| (it.file.path.clone(), it)).collect();
        let blocks = files
            .into_iter()
            .map(|file| match before.remove(&file.path) {
                Some(mut block) => {
                    block.set_file(file);
                    block
                }
                None => self.new_block(file),
            });
        self.blocks = blocks.collect();
        self.side.forget_rows();
        self.titles = titles;
        let places = self.blocks.iter().enumerate();
        let places = places.map(|(at, it)| (it.file.path.as_str(), at));
        let places: HashMap<&str, usize> = places.collect();
        let find = |path: Option<String>| places.get(path?.as_str()).copied();
        let had_keyboard = had_keyboard.map(|it| find(Some(it)));
        let mut left = below.into_iter().enumerate();
        self.at = match left.find_map(|(nth, path)| Some((nth, find(Some(path))?))) {
            Some((0, top)) => (top, self.at.1),
            Some((_, next)) => (next, 0.0),
            None => (self.blocks.len(), 0.0),
        };
        let count = self.blocks.len();
        let going = going.and_then(|(going, path)| {
            let (at, left) = (find(Some(path))?, going.left.min(count));
            Some(Going { at, left, ..going })
        });
        (self.chosen_file, self.going, self.top) = (find(chosen), going, find(gone_to));
        self.scrolled.clear();
        if had_keyboard == Some(None) {
            self.focus.focus(window);
        }
        cx.notify();
    }

    /// The files at `paths` on the disk may be others: their texts are read again.
    pub(crate) fn read_again(&mut self, paths: &HashSet<&Path>, cx: &mut Context<Self>) {
        for block in &mut self.blocks {
            if block.disk_path().is_some_and(|it| paths.contains(it)) {
                block.set_stale(1);
                cx.notify();
            }
        }
    }

    /// Reads again what could not be read.
    pub(crate) fn try_again(&mut self, cx: &mut Context<Self>) {
        for block in &mut self.blocks {
            for side in 0..2 {
                if block.failed[side] || block.was_read[side] == WasRead::Failed {
                    block.set_stale(side);
                }
            }
        }
        cx.notify();
    }

    /// The files whose texts are shown as they are on the disk, or in their editors, and those
    /// with a mark that goes with these.
    pub(crate) fn shown_from_disk(&self) -> Vec<PathBuf> {
        let shown = self.blocks.iter();
        let is_shown =
            |it: &&Block| matches!(it.texts, Texts::Shown(_)) || self.is_viewed(&it.file);
        let shown = shown.filter(is_shown);
        let shown = shown.filter_map(|it| it.disk_path().map(Path::to_owned));
        shown.collect()
    }

    /// The documents that the editors of these files have now, each with its version.
    pub(crate) fn set_documents(
        &mut self,
        documents: Vec<(PathBuf, Option<(EntityId, u64)>)>,
        cx: &mut Context<Self>,
    ) {
        let documents: HashMap<PathBuf, _> = documents.into_iter().collect();
        for block in &mut self.blocks {
            let document = block.disk_path().and_then(|it| documents.get(it));
            if let Some(document) = document.copied().filter(|it| block.document != *it) {
                block.document = document;
                block.set_stale(1);
                cx.notify();
            }
        }
    }

    /// What can be done to the lines that differ now, with `act`.
    pub(crate) fn offer_line_actions(
        &mut self,
        actions: Vec<LineAction>,
        act: ActInPage,
        cx: &mut Context<Self>,
    ) {
        self.line_actions = Some((actions, act));
        for index in 0..self.blocks.len() {
            self.offer_in_block(index, cx);
        }
    }

    fn offer_in_block(&self, index: usize, cx: &mut Context<Self>) {
        let block = &self.blocks[index];
        let (Some((actions, _)), Texts::Shown(tab)) = (&self.line_actions, &block.texts) else {
            return;
        };
        let (this, path) = (cx.weak_entity(), block.file.path.clone());
        let act: WantActOnLines = Rc::new(move |wanted, window, cx| {
            let seen = this.read_with(cx, |this, cx| {
                let (_, act) = this.line_actions.as_ref()?;
                let block = this.blocks.iter().find(|it| it.file.path == path)?;
                let Texts::Shown(tab) = &block.texts else {
                    return None;
                };
                let text = block.is_as_it_says().then(|| tab.read(cx).text(1, cx))?;
                Some((act.clone(), block.file.clone(), text))
            });
            if let Ok(Some((act, file, text))) = seen {
                act(&file, text, wanted, window, cx);
            }
        });
        let actions = actions.clone();
        tab.update(cx, |tab, cx| tab.offer_line_actions(actions, act, cx));
    }

    /// What is at the top besides the names of the versions: a note, and what the user can turn
    /// on and off, which is told to `turned`.
    pub(crate) fn set_about(
        &mut self,
        note: Option<SharedString>,
        switches: Vec<SetSwitch>,
        turned: TurnSwitch,
        cx: &mut Context<Self>,
    ) {
        (self.note, self.switches, self.turned) = (note, switches, Some(turned));
        cx.notify();
    }

    fn turn(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut switches = self.switches.iter_mut();
        let Some(switch) = switches.find(|it| it.id == id) else {
            return;
        };
        switch.is_on = !switch.is_on;
        let switch = switch.clone();
        if let Some(turned) = self.turned.clone() {
            // Whoever is told may look at this page.
            cx.defer(move |cx| turned(switch, cx));
        }
        cx.notify();
    }

    /// How high each block is.
    fn heights(&self) -> Vec<f32> {
        let height = |it: &Block| match it.is_folded {
            true => HEADER + UNDER,
            false => HEADER + it.height + UNDER,
        };
        self.blocks.iter().map(height).collect()
    }

    fn view(&self) -> f32 {
        self.bounds.size.height.into()
    }

    pub(crate) fn scroll_by(&mut self, down: f32, cx: &mut Context<Self>) {
        let at = (self.at.0, self.at.1 + down);
        let at = clamped(at, &self.heights(), self.view());
        if at != self.at {
            self.leave();
            (self.at, self.is_at_end) = (at, false);
            cx.notify();
        }
    }

    /// The user goes elsewhere than where the keys were to go.
    fn leave(&mut self) {
        (self.chosen_file, self.going, self.top) = (None, None, None);
    }

    /// The texts of each file, for tests.
    #[cfg(test)]
    pub(crate) fn texts(&self, cx: &App) -> Vec<(String, [String; 2])> {
        let texts = self.blocks.iter().map(|block| {
            let texts = match &block.texts {
                Texts::Shown(tab) => [0, 1].map(|side| tab.read(cx).text(side, cx)),
                _ => Default::default(),
            };
            (block.file.path.clone(), texts)
        });
        texts.collect()
    }

    pub(crate) fn titles(&self) -> [SharedString; 2] {
        self.titles.clone()
    }

    pub(crate) fn has_files(&self) -> bool {
        !self.blocks.is_empty()
    }

    pub(crate) fn toggle_columns(&mut self, cx: &mut Context<Self>) {
        let is_narrow = is_narrow(self.bounds.size.width);
        self.chosen[usize::from(is_narrow)] = Some(!self.in_one_column);
        cx.notify();
    }

    fn toggle(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let block = &mut self.blocks[index];
        block.is_folded = !block.is_folded;
        if matches!(block.texts, Texts::Held(_)) {
            (block.texts, block.is_asked) = (Texts::Unread, true);
        }
        // Its name was kept in view: it still is.
        if self.at.0 == index && self.blocks[index].is_folded {
            self.at.1 = 0.0;
        }
        self.leave();
        (self.chosen_file, self.is_at_end) = (Some(index), false);
        self.focus.focus(window);
        cx.notify();
    }

    /// The file that the user is in: whose text has the keyboard, or that was gone to.
    fn current(&self, window: &Window, cx: &App) -> Option<usize> {
        let has_keyboard = |block: &Block| match &block.texts {
            Texts::Shown(tab) => tab.read(cx).has_keyboard(window, cx),
            _ => false,
        };
        self.blocks
            .iter()
            .position(has_keyboard)
            .or(self.chosen_file)
    }

    /// The cursor goes to the next change, or the one before, in this file or in another:
    /// around and around. Files that are folded are passed by.
    pub(crate) fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.blocks.len();
        if count == 0 {
            return;
        }
        let on = |at: usize| match forward {
            true => (at + 1) % count,
            false => (at + count - 1) % count,
        };
        let going = |at, past| Going {
            forward,
            at,
            past,
            left: count,
        };
        // Pressed again while a file is read.
        if let Some(before) = self.going {
            if before.forward != forward {
                self.going = Some(going(on(before.at), None));
                cx.notify();
            }
            return;
        }
        let current = self.current(window, cx);
        let block = current.map(|index| &self.blocks[index].texts);
        let its = match block {
            Some(Texts::Shown(tab)) if tab.read(cx).has_keyboard(window, cx) => Some(tab.clone()),
            _ => None,
        };
        if its
            .as_ref()
            .is_some_and(|tab| tab.update(cx, |tab, cx| tab.step_in_page(forward, window, cx)))
        {
            return;
        }
        let from = current.unwrap_or(self.at.0).min(count - 1);
        self.going = Some(match forward {
            // What is seen is somewhere in the file.
            _ if current.is_none() && self.at.1 > HEADER => going(from, Some(self.at.1)),
            // Into the file that was gone to, or on from the one it was in.
            true if its.is_none() => going(from, None),
            _ => going(on(from), None),
        });
        self.chosen_file = Some(from);
        // It is gone to when it is read, unless the user went elsewhere meanwhile.
        self.focus.focus(window);
        cx.notify();
    }

    /// Finds the file with the change that is wanted as far as the texts are known, and puts
    /// it at the top, where it is read if it was not.
    fn go_on(&mut self, window: &Window, cx: &App) {
        if !self.focus.is_focused(window) {
            self.going = None;
        }
        let count = self.blocks.len();
        while let Some(going) = self.going {
            let block = &self.blocks[going.at];
            let is_wanted = !block.is_folded
                && match &block.texts {
                    Texts::Shown(tab) => {
                        !block.is_measured || going.block_in(tab.read(cx), cx).is_some()
                    }
                    Texts::Unread | Texts::Reading => true,
                    Texts::Held(_) => false,
                };
            if is_wanted {
                self.top = Some(going.at);
                return;
            }
            let next = if going.forward { 1 } else { count - 1 };
            self.going = (going.left > 1).then_some(Going {
                at: (going.at + next) % count,
                past: None,
                left: going.left - 1,
                ..going
            });
        }
    }

    /// Everything in view has its size: the cursor goes where it was to go.
    fn arrive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.top = None;
        let Some(going) = self.going else {
            return;
        };
        let Texts::Shown(tab) = &self.blocks[going.at].texts else {
            return;
        };
        let Some(block) = going.block_in(tab.read(cx), cx) else {
            // It is known now that there is none: on to the next file.
            return cx.notify();
        };
        tab.clone()
            .update(cx, |tab, cx| tab.enter_in_page(block, window, cx));
        (self.going, self.chosen_file) = (None, None);
    }

    /// The next file, or the one before, goes to the top.
    pub(crate) fn step_file(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.blocks.len();
        if count == 0 {
            return;
        }
        let current = self.current(window, cx);
        let from = current.unwrap_or(self.at.0).min(count - 1);
        let index = match forward {
            true => (from + 1) % count,
            // First to the name of the one that is read.
            false if self.at > (from, 0.0) => from,
            false => (from + count - 1) % count,
        };
        self.go_to_file(index, cx);
        self.focus.focus(window);
    }

    /// The name of a file goes to the top.
    pub(crate) fn go_to_file(&mut self, index: usize, cx: &mut Context<Self>) {
        // It was clicked in a list that is not drawn again yet.
        if index >= self.blocks.len() {
            return;
        }
        self.leave();
        self.is_at_end = false;
        (self.chosen_file, self.top) = (Some(index), Some(index));
        cx.notify();
    }

    /// The file that is read: that with the keyboard in its text, that the user went to, or
    /// the one at the top.
    pub(crate) fn file_at_hand(&self, window: &Window, cx: &App) -> usize {
        self.current(window, cx).unwrap_or(self.at.0)
    }

    /// The files, each with how many lines were removed and added if that is known.
    pub(crate) fn files(&self) -> impl ExactSizeIterator<Item = (&PageFile, Option<[usize; 2]>)> {
        self.blocks.iter().map(|it| (&it.file, it.counts))
    }

    pub(crate) fn file(&self, index: usize) -> Option<(&PageFile, Option<[usize; 2]>)> {
        self.blocks.get(index).map(|it| (&it.file, it.counts))
    }

    /// How wide the part with the texts is.
    pub(crate) fn width(&self) -> Pixels {
        self.bounds.size.width
    }

    pub(crate) fn focus_page(&self, window: &mut Window) {
        self.focus.focus(window);
    }

    /// The file on disk of a block, and the line to open it at.
    fn place_of(&self, index: usize, window: &Window, cx: &App) -> Option<(PathBuf, usize)> {
        let block = self.blocks.get(index)?;
        let line = match &block.texts {
            Texts::Shown(tab) => tab.read(cx).new_line_in_page(window, cx),
            _ => 0,
        };
        Some((block.file.on_disk.clone()?, line))
    }

    /// That of the file that the user is in, or of the one at the top.
    pub(crate) fn place(&self, window: &Window, cx: &App) -> Option<(PathBuf, usize)> {
        let index = self.current(window, cx).unwrap_or(self.at.0);
        self.place_of(index, window, cx)
    }

    fn open_file(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((path, line)) = self.place_of(index, window, cx) {
            let open = self.open.clone();
            // Whoever does it looks at this tab.
            window.defer(cx, move |window, cx| open(&path, line, window, cx));
        }
    }

    fn fold_all(&mut self, cx: &mut Context<Self>) {
        let folds = self.blocks.iter().any(|it| !it.is_folded);
        for block in &mut self.blocks {
            // One that waits to be asked for still does.
            block.is_folded = folds || matches!(block.texts, Texts::Held(..));
        }
        self.leave();
        (self.at.1, self.is_at_end) = (0.0, false);
        cx.notify();
    }

    fn compare(
        &mut self,
        index: usize,
        sides: [DiffSide; 2],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let one = self.in_one_column;
        let tab = cx.new(|cx| DiffTab::in_page(sides, one, window, cx));
        // It was compared, or something in it was folded. It ends with the tab.
        cx.observe(&tab, |_, _, cx| cx.notify()).detach();
        let block = &mut self.blocks[index];
        (block.texts, block.is_measured) = (Texts::Shown(tab), false);
        self.offer_in_block(index, cx);
    }

    /// Has the texts of a block read, if they were not or are others by now.
    fn want(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let block = &mut self.blocks[index];
        let sides = match &block.texts {
            _ if block.is_folded || block.reading.is_some() => return,
            Texts::Unread => [true; 2],
            Texts::Shown(_) if block.stale != [false; 2] => block.stale,
            _ => return,
        };
        let read = (self.read.clone())(&block.file, sides, cx);
        let path = block.file.path.clone();
        block.stale = [false; 2];
        block.reading = Some(cx.spawn_in(window, async move |this, cx| {
            let reads = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let mut blocks = this.blocks.iter();
                if let Some(index) = blocks.position(|it| it.file.path == path) {
                    this.blocks[index].reading = None;
                    this.take(index, reads, window, cx);
                }
            });
        }));
        if matches!(block.texts, Texts::Unread) {
            block.texts = Texts::Reading;
        }
    }

    /// Shows what was read of a block.
    fn take(&mut self, index: usize, reads: Reads, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        self.note_read(index, &reads);
        let block = &mut self.blocks[index];
        for (was_read, is_stale) in block.was_read.iter_mut().zip(block.stale) {
            if is_stale {
                *was_read = WasRead::No;
            }
        }
        // Of one that was not read it is as it was.
        for (failed, read) in block.failed.iter_mut().zip(&reads) {
            *failed = read.as_ref().map_or(*failed, Result::is_err);
        }
        if let Texts::Shown(tab) = &block.texts {
            let contents = reads.map(|read| read.map(|read| (read.is_err(), content(read))));
            let text = |it: &Option<(bool, DiffContent)>| match it {
                Some((_, DiffContent::Text(text))) => DiffContent::Text(text.clone()),
                _ => DiffContent::Nothing,
            };
            // It may have grown.
            let why = held_for(&block.file, &contents.each_ref().map(text));
            if let Some(why) = why.filter(|_| !block.is_asked) {
                (block.is_folded, block.texts) = (true, Texts::Held(why));
                return;
            }
            for (side, read) in contents.into_iter().enumerate() {
                let Some((is_error, content)) = read else {
                    continue;
                };
                // What it was is better than nothing.
                if is_error && tab.read(cx).has_text(side) {
                    continue;
                }
                let is_known = matches!(&content, DiffContent::Text(text)
                    if tab.read(cx).has_this_text(side, text, cx));
                if !is_known {
                    tab.update(cx, |tab, cx| tab.set_content(side, content, cx));
                }
            }
            return;
        }
        let contents = reads.map(|read| read.map_or(DiffContent::Nothing, content));
        let why = held_for(&block.file, &contents).filter(|_| !block.is_asked);
        if let Some(why) = why {
            (block.is_folded, block.texts) = (true, Texts::Held(why));
            return;
        }
        let new = &block.file.path;
        let old = block.file.old_path.as_ref().unwrap_or(new);
        let [before, after] = contents;
        let sides = [(old, before), (new, after)];
        let mut titles = self.titles.iter();
        let sides = sides.map(|(path, content)| DiffSide {
            title: titles.next().cloned().unwrap_or_default(),
            path: path.into(),
            content,
        });
        self.compare(index, sides, window, cx);
    }

    /// Learns how high the blocks in view are, which may bring others there, and says which
    /// they are.
    fn arrange(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<(usize, f32)> {
        let one = self.chosen[usize::from(is_narrow(self.bounds.size.width))];
        self.in_one_column =
            one.unwrap_or_else(|| begins_in_one_column(self.bounds.size.width, cx));
        self.drawn += 1;
        self.go_on(window, cx);
        let view = self.view();
        loop {
            let heights = self.heights();
            if self.is_at_end {
                self.at = (heights.len(), 0.0);
            } else if let Some(top) = self.top {
                self.at = (top, 0.0);
            }
            self.at = clamped(self.at, &heights, view);
            let places = places(self.at, &heights, view);
            // Those that were looked at are as high as they are; others may be in view for that.
            let new = places.iter().map(|(index, _)| *index);
            let new: Vec<_> = new
                .filter(|it| self.blocks[*it].seen != self.drawn)
                .collect();
            for index in &new {
                self.want(*index, window, cx);
                self.measure(*index, window, cx);
            }
            if !new.is_empty() {
                continue;
            }
            if places.iter().all(|(index, _)| self.is_known(*index)) {
                self.is_at_end = false;
                self.arrive(window, cx);
            }
            let last = places.last().map_or(0, |it| it.0);
            let before = self.at.0.saturating_sub(AHEAD)..self.at.0;
            let after = last + 1..(last + 1 + AHEAD).min(self.blocks.len());
            for near in before.chain(after) {
                self.want(near, window, cx);
                self.measure(near, window, cx);
            }
            return places;
        }
    }

    /// Whether a block is as high as it will be.
    fn is_known(&self, index: usize) -> bool {
        let block = &self.blocks[index];
        block.is_folded || block.is_measured
    }

    fn measure(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let one = self.in_one_column;
        let block = &mut self.blocks[index];
        block.seen = self.drawn;
        let Texts::Shown(tab) = &block.texts else {
            return;
        };
        if block.is_folded {
            return;
        }
        let made = tab.update(cx, |tab, cx| {
            tab.set_one_column(one);
            Some((tab.height_in_page(window, cx)?, tab.counts_in_page()))
        });
        let Some((height, counts)) = made else {
            return;
        };
        let height = f32::from(height);
        let before = std::mem::replace(&mut block.height, height);
        block.counts = counts.or(block.counts);
        // What is after it stays where it is, if the user came to it from there.
        let is_new = !std::mem::replace(&mut block.is_measured, true);
        if is_new && index == self.at.0 && self.at.1 > 0.0 {
            self.at.1 += height - before;
        }
    }

    /// Lets go of the texts that were not in view for longest, and of what is being read of
    /// those that the page went past: they can be read again.
    fn forget(&mut self, window: &Window, cx: &App) {
        for block in &mut self.blocks {
            if block.reading.is_some() && block.seen < self.drawn {
                block.reading = None;
                match block.texts {
                    Texts::Reading => block.texts = Texts::Unread,
                    _ => block.stale = [true; 2],
                }
            }
        }
        let has_texts = |it: &Block| matches!(it.texts, Texts::Shown(..));
        let mut seen: Vec<_> = self.blocks.iter().filter(|it| has_texts(it)).collect();
        if seen.len() <= KEPT {
            return;
        }
        seen.sort_by_key(|it| std::cmp::Reverse(it.seen));
        let oldest = seen[KEPT - 1].seen;
        for block in &mut self.blocks {
            let Texts::Shown(tab) = &block.texts else {
                continue;
            };
            // Only those out of view, and not one that the user is in.
            let is_old = block.seen < oldest && block.seen < self.drawn;
            if is_old && !tab.focus_handle(cx).contains_focused(window, cx) {
                block.texts = Texts::Unread;
            }
        }
    }

    /// Keys while no text has the keyboard.
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) || event.keystroke.modifiers.modified() {
            return;
        }
        let page = self.view() - HEADER;
        match event.keystroke.key.as_str() {
            "up" => self.scroll_by(-40.0, cx),
            "down" => self.scroll_by(40.0, cx),
            "pageup" => self.scroll_by(-page, cx),
            "pagedown" | "space" => self.scroll_by(page, cx),
            "home" => (self.at, self.is_at_end) = ((0, 0.0), false),
            "end" => self.is_at_end = true,
            "v" => {
                self.view_and_go_on(window, cx);
                return cx.stop_propagation();
            }
            _ => return,
        }
        self.leave();
        cx.notify();
        cx.stop_propagation();
    }

    /// The wheel anywhere over the page scrolls it, but what goes across is the text's.
    fn on_wheel(&mut self, event: &ScrollWheelEvent, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(px(20.0));
        if delta.y.abs() >= delta.x.abs() {
            self.scroll_by(-f32::from(delta.y), cx);
            cx.stop_propagation();
        }
    }

    /// Goes where the texts went by themselves when they were drawn, to show a cursor.
    fn follow(&mut self, cx: &mut Context<Self>) {
        for (index, down) in self.scrolled.clone() {
            let Texts::Shown(tab) = &self.blocks[index].texts else {
                continue;
            };
            let went = tab.read(cx).went_in_page(down, cx);
            if went != px(0.0) {
                return self.scroll_by(went.into(), cx);
            }
        }
    }

    /// How high the thumb of the bar is and where, if there is something to scroll.
    fn thumb(&self) -> Option<(f32, f32)> {
        let (heights, view) = (self.heights(), self.view());
        let all: f32 = heights.iter().sum();
        if all <= view || view <= 0.0 {
            return None;
        }
        let height = (view / all * view).max(THUMB).min(view);
        let over = heights[..self.at.0].iter().sum::<f32>() + self.at.1;
        Some((height, over / (all - view) * (view - height)))
    }

    /// Goes where the thumb begins at `top`.
    fn drag(&mut self, top: f32, cx: &mut Context<Self>) {
        let Some((height, _)) = self.thumb() else {
            return;
        };
        let all: f32 = self.heights().iter().sum();
        let room = (self.view() - height).max(1.0);
        let part = (top / room).clamp(0.0, 1.0);
        let over = part * (all - self.view());
        self.at = clamped((0, over), &self.heights(), self.view());
        self.is_at_end = part == 1.0;
        self.leave();
        cx.notify();
    }

    fn render_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let colors = xm_theme::colors(cx);
        let (height, thumb_top) = self.thumb()?;
        let press = cx.listener(move |this, event: &MouseDownEvent, _, cx| {
            let at = f32::from(event.position.y - this.bounds.top());
            let is_on = (thumb_top..thumb_top + height).contains(&at);
            let held = if is_on { at - thumb_top } else { height / 2.0 };
            this.held = Some(held);
            this.drag(at - held, cx);
            cx.stop_propagation();
        });
        let bar = div().id("changes-page-bar").absolute().top_0().right_0();
        let bar = bar.w(BAR).h_full().on_mouse_down(MouseButton::Left, press);
        let thumb = div().absolute().top(px(thumb_top)).h(px(height));
        let thumb = thumb.right(px(2.0)).w(px(8.0)).rounded(px(4.0));
        let thumb = thumb.bg(colors.text_muted.opacity(0.35));
        Some(bar.child(thumb).into_any_element())
    }

    fn render_name(
        &self,
        index: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let colors = xm_theme::colors(cx);
        let block = &self.blocks[index];
        let chevron = match block.is_folded {
            true => Icon::ChevronRight,
            false => Icon::ChevronDown,
        };
        let (letter, color) = state_mark(block.file.state, &colors);
        let name = match &block.file.old_path {
            Some(old) if *old != block.file.path => format!("{old} → {}", block.file.path),
            _ => block.file.path.clone(),
        };
        let note = match &block.texts {
            Texts::Held(why) => Some(why.clone()),
            _ => None,
        };
        let counts = render_counts(block.counts, &colors);
        let open = block.file.on_disk.as_ref().map(|_| {
            let id = format!("changes-page-open-{index}");
            let button = row_button(id, "Open File".into(), Icon::Files, cx);
            let button = button.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
            button.on_click(cx.listener(move |this, _, window, cx| {
                this.open_file(index, window, cx);
                cx.stop_propagation();
            }))
        });
        let background = match self.current(window, cx) == Some(index) {
            true => colors
                .elevated_background
                .blend(colors.list_selection_background),
            false => colors.elevated_background,
        };
        div()
            .id(("changes-page-name", index))
            .debug_selector(|| format!("changes-page-name-{index}"))
            .h(px(HEADER))
            .px_2()
            .flex()
            .items_center()
            .gap_2()
            .border_y_1()
            .border_color(colors.surface_border)
            .bg(background)
            .cursor_pointer()
            .child(icon(chevron, px(12.0), colors.text_muted))
            .child(div().flex_none().text_color(color).child(letter))
            .child(div().min_w_0().one_line(name))
            .children(counts)
            .child(div().flex_1())
            .children(note.map(|note| div().flex_none().text_color(colors.text_muted).child(note)))
            .child(self.render_viewed(index, cx))
            .children(open)
            .on_click(cx.listener(move |this, _, window, cx| this.toggle(index, window, cx)))
    }

    /// The part in view of a block whose top is at `top`: its name, which stays while there is
    /// something of its texts, and that.
    fn render_block(
        &mut self,
        (index, top): (usize, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let block = &self.blocks[index];
        let height = if block.is_folded { 0.0 } else { block.height };
        let end = top + HEADER + height;
        let name_top = top.max(0.0).min(end - HEADER);
        let mut parts = Vec::new();
        let from = name_top + HEADER;
        let seen = end.min(self.view()) - from;
        if seen > 0.0 {
            let part = div().absolute().left_0().right(BAR);
            let part = part.top(px(from)).h(px(seen)).overflow_hidden();
            let colors = xm_theme::colors(cx);
            let part = match &block.texts {
                Texts::Shown(tab) => {
                    let down = px(from - top - HEADER);
                    tab.update(cx, |tab, cx| {
                        tab.scroll_in_page((down, px(seen)), window, cx)
                    });
                    self.scrolled.push((index, down));
                    part.child(tab.clone())
                }
                _ => part.p_4().text_color(colors.text_muted).child("Reading…"),
            };
            parts.push(part.into_any_element());
        }
        let name = self.render_name(index, window, cx);
        let name = name.absolute().left_0().right(BAR).top(px(name_top));
        parts.push(name.into_any_element());
        parts
    }

    fn render_header(&self, cx: &mut Context<Self>) -> gpui::Div {
        let colors = xm_theme::colors(cx);
        let files = match self.blocks.len() {
            1 => "1 file".to_owned(),
            count => format!("{count} files"),
        };
        let files = match self.left_to_view() {
            Some(left) => format!("{files}, {left} to view"),
            None => files,
        };
        let [old, new] = &self.titles;
        let note = self.note.as_ref();
        let note = note.map_or_else(String::new, |note| format!("   {note}"));
        let switches: Vec<_> = self
            .switches
            .iter()
            .enumerate()
            .map(|(at, switch)| {
                let mark = if switch.is_on { "✓" } else { "" };
                let id = switch.id.clone();
                let turn = cx.listener(move |this, _, _, cx| this.turn(&id, cx));
                div()
                    .id(("changes-switch", at))
                    .debug_selector(|| format!("changes-switch-{at}"))
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .hover(|it| it.text_color(colors.text))
                    .child(check_box(mark, cx).flex_none())
                    .child(div().min_w_0().one_line(switch.label.clone()))
                    .on_click(turn)
            })
            .collect();
        let columns = sign_row_button("changes-one-column".into(), "In One Column".into(), "▤", cx);
        let columns = columns.when(self.in_one_column, |it| it.text_color(colors.accent));
        let fold = sign_row_button(
            "changes-fold-all".into(),
            "Fold All, or None".into(),
            "⋯",
            cx,
        );
        div()
            .flex_none()
            .h(px(32.0))
            .px_3()
            .flex()
            .items_center()
            .gap_2()
            .text_color(colors.text_muted)
            .child(self.render_side_button(cx))
            .child(div().flex_none().child(files))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .one_line(format!("{old} ↔ {new}{note}")),
            )
            .children(switches)
            .child(columns.on_click(cx.listener(|this, _, _, cx| this.toggle_columns(cx))))
            .child(fold.on_click(cx.listener(|this, _, _, cx| this.fold_all(cx))))
    }
}

impl Render for ChangesPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let places = self.arrange(window, cx);
        self.check_viewed(window, cx);
        self.forget(window, cx);
        self.scrolled.clear();
        let blocks = places.into_iter();
        let blocks: Vec<_> = blocks
            .flat_map(|it| self.render_block(it, window, cx))
            .collect();
        // What has the keyboard has to be drawn.
        let is_lost = self.blocks.iter().enumerate().any(|(index, block)| {
            let Texts::Shown(tab) = &block.texts else {
                return false;
            };
            let is_drawn = self.scrolled.iter().any(|it| it.0 == index);
            !is_drawn && tab.read(cx).has_keyboard(window, cx)
        });
        if is_lost {
            self.focus.focus(window);
        }

        let colors = xm_theme::colors(cx);
        let (measured, wheeled) = (cx.entity(), cx.entity());
        let is_held = self.held.is_some();
        let over = canvas(
            move |bounds, window, cx| {
                // Not while it is being drawn.
                cx.defer(move |cx| {
                    measured.update(cx, |this, cx| {
                        let before = std::mem::replace(&mut this.bounds, bounds);
                        match before.size == bounds.size {
                            true => this.follow(cx),
                            false => cx.notify(),
                        }
                    });
                });
                window.insert_hitbox(bounds, HitboxBehavior::Normal)
            },
            move |bounds, hitbox: Hitbox, window, _| {
                let this = wheeled.clone();
                window.on_mouse_event(move |event: &ScrollWheelEvent, phase, window, cx| {
                    // Before the texts, which would scroll by themselves.
                    if phase.capture() && hitbox.should_handle_scroll(window) {
                        this.update(cx, |this, cx| this.on_wheel(event, cx));
                    }
                });
                if !is_held {
                    return;
                }
                // The thumb is followed over the whole window.
                let this = wheeled.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase.bubble() {
                        let at = f32::from(event.position.y - bounds.origin.y);
                        let is_pressed = event.pressed_button == Some(MouseButton::Left);
                        this.update(cx, |this, cx| {
                            match this.held {
                                Some(held) if is_pressed => this.drag(at - held, cx),
                                // It was let go of where that is not heard.
                                _ => this.held = None,
                            }
                        });
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase.bubble() {
                        wheeled.update(cx, |this, cx| {
                            this.held = None;
                            cx.notify();
                        });
                    }
                });
            },
        );
        let header = self.render_header(cx);
        let bar = self.render_bar(cx);
        let side = self.render_side(window, cx);
        let texts = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .children(blocks)
            .children(bar)
            .child(over.absolute().size_full());
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.editor_background)
            .text_color(colors.text)
            .text_size(px(13.0))
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .children(side)
                    .child(texts),
            )
    }
}

/// How many lines were removed and added, but for none.
pub(crate) fn render_counts(counts: Option<[usize; 2]>, colors: &ThemeColors) -> Vec<gpui::Div> {
    let looks = [("−", colors.test_failed), ("+", colors.test_passed)];
    let counts = counts.unwrap_or_default().into_iter().zip(looks);
    let counts = counts.filter(|(count, _)| *count > 0);
    let counts = counts.map(|(count, (sign, color))| {
        let count = format!("{sign}{count}");
        div().flex_none().text_color(color).child(count)
    });
    counts.collect()
}

impl Workspace {
    /// Opens a tab with what changed in `files`, whose versions are called `titles` and read
    /// with `read` as they are needed.
    pub(crate) fn open_changes_page(
        &mut self,
        title: impl Into<SharedString>,
        titles: [SharedString; 2],
        files: Vec<PageFile>,
        read: ReadChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ChangesPage> {
        let this = cx.weak_entity();
        let open: OpenAt = Rc::new(move |path, line, window, cx| {
            let _ = this.update(cx, |this, cx| this.show_line(path, line, window, cx));
        });
        let page = cx.new(|cx| ChangesPage::new(titles, files, read, open, cx));
        self.open_view_tab(title, CustomEditorView::new(page.clone(), cx), window, cx);
        page
    }

    /// Next Changed File and Previous Changed File.
    pub(crate) fn step_changed_file(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(page) = self.active_changes_page(cx) {
            page.update(cx, |page, cx| page.step_file(forward, window, cx));
        }
    }

    /// Opens the file of the page that the cursor is in, at its line.
    pub(crate) fn open_changed_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.active_changes_page(cx);
        if let Some((path, line)) = page.and_then(|page| page.read(cx).place(window, cx)) {
            self.show_line(&path, line, window, cx);
        }
    }

    /// The page of the active tab, if it has one.
    pub(crate) fn active_changes_page(&self, cx: &App) -> Option<Entity<ChangesPage>> {
        let pane = self.area.pane.read(cx);
        let view = pane.view(pane.index_of(pane.active_id()?)?)?;
        view.clone().downcast().ok()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;

    use gpui::{Modifiers, ScrollDelta, TestAppContext, VisualTestContext, point, size};

    use super::*;
    use crate::file_versions::FileContent;

    #[test]
    fn the_place_of_the_page_is_inside_a_block_and_ends_with_the_last() {
        let heights = [100.0, 50.0, 200.0, 30.0];
        assert_eq!(clamped((0, 120.0), &heights, 100.0), (1, 20.0));
        assert_eq!(clamped((2, -60.0), &heights, 100.0), (0, 90.0));
        assert_eq!(clamped((0, -5.0), &heights, 100.0), (0, 0.0));
        // The last hundred pixels: thirty of the last, and seventy of the one before it.
        assert_eq!(clamped((3, 10.0), &heights, 100.0), (2, 130.0));
        assert_eq!(clamped((9, 0.0), &heights, 100.0), (2, 130.0));
        // All of it in view, or nothing at all.
        assert_eq!(clamped((1, 10.0), &heights, 900.0), (0, 0.0));
        assert_eq!(clamped((1, 10.0), &[], 900.0), (0, 0.0));
        let seen = places((1, 20.0), &heights, 100.0);
        assert_eq!(seen, [(1, -20.0), (2, 30.0)]);
    }

    /// Lines of a file, of which some are not as in the version before.
    pub(crate) fn versions(index: usize, lines: usize) -> [DiffContent; 2] {
        let text = |is_new: bool| {
            let line = |at: usize| match is_new && at % 20 == 3 {
                true => format!("let line_{at} = changed({index});"),
                false => format!("let line_{at} = {index};"),
            };
            (0..lines).map(line).collect::<Vec<_>>().join("\n")
        };
        [
            DiffContent::Text(text(false)),
            DiffContent::Text(text(true)),
        ]
    }

    pub(crate) fn file(index: usize) -> PageFile {
        PageFile {
            path: format!("src/file_{index}.txt"),
            old_path: None,
            on_disk: Some(format!("/w/{index}").into()),
            state: FileState::Modified,
            counts: None,
            is_generated: false,
            versions: None,
        }
    }

    /// The number that a file was made with, if it has one.
    fn index_of(file: &PageFile) -> usize {
        let name = file.path.strip_prefix("src/file_");
        let number = name.and_then(|name| name.strip_suffix(".txt"));
        number.map_or(0, |number| number.parse().unwrap())
    }

    /// As a provider says it, those of the two that were asked for.
    fn as_read(contents: [DiffContent; 2], sides: [bool; 2]) -> Reads {
        let mut sides = sides.into_iter();
        contents.map(|content| {
            let read = match content {
                DiffContent::Text(text) => Ok(FileContent::Text(text)),
                DiffContent::Nothing => Ok(FileContent::Missing),
                _ => Err("it cannot be read".into()),
            };
            sides.next().unwrap().then_some(read)
        })
    }

    pub(crate) type Asked = Rc<RefCell<Vec<usize>>>;

    pub(crate) fn open(
        files: Vec<PageFile>,
        contents: impl Fn(usize) -> [DiffContent; 2] + 'static,
        cx: &mut TestAppContext,
    ) -> (Entity<ChangesPage>, Asked, &mut VisualTestContext) {
        let asked = Asked::default();
        let read: ReadChange = Rc::new({
            let asked = asked.clone();
            move |file, sides, _| {
                let index = index_of(file);
                asked.borrow_mut().push(index);
                Task::ready(as_read(contents(index), sides))
            }
        });
        cx.update(xm_theme::init);
        let titles = ["Old", "New"].map(SharedString::from);
        let (page, cx) =
            cx.add_window_view(|_, cx| ChangesPage::new(titles, files, read, opened(), cx));
        cx.simulate_resize(size(px(1000.0), px(632.0)));
        cx.run_until_parked();
        (page, asked, cx)
    }

    fn wheel(down: f32, cx: &mut VisualTestContext) {
        cx.simulate_event(ScrollWheelEvent {
            position: point(px(300.0), px(300.0)),
            delta: ScrollDelta::Pixels(point(px(0.0), px(-down))),
            ..Default::default()
        });
        cx.run_until_parked();
    }

    #[gpui::test]
    fn only_the_files_in_view_and_the_next_are_read(cx: &mut TestAppContext) {
        let files = (0..500).map(file).collect();
        let (page, asked, cx) = open(files, |index| versions(index, 100), cx);
        let first = asked.borrow().clone();
        assert!(first.len() < 8, "{first:?}");
        // Five blocks of one line in a hundred, with those around: its height is known.
        let state = |cx: &mut VisualTestContext| {
            page.read_with(cx, |it, _| {
                (it.at, it.blocks[0].height, it.blocks[0].counts)
            })
        };
        let (at, height, counts) = state(cx);
        assert_eq!((at, counts), ((0, 0.0), Some([5, 5])));
        assert!(height > 400.0 && height < 1200.0, "{height}");

        // The page scrolls, and not the text under the pointer.
        wheel(100.0, cx);
        assert_eq!(state(cx).0, (0, 100.0));
        let down = page.read_with(cx, |it, _| it.scrolled.clone());
        assert_eq!(down[0], (0, px(100.0)));
        // Its name stays while its text is in view.
        let name = cx.debug_bounds("changes-page-name-0").unwrap();
        assert_eq!(name.top(), px(32.0));

        // To the end, with what is between never read.
        page.update_in(cx, |it, window, _| it.focus.focus(window));
        cx.simulate_keystrokes("end");
        cx.run_until_parked();
        assert!(asked.borrow().contains(&499) && !asked.borrow().contains(&250));
        let last = cx.debug_bounds("changes-page-name-499").unwrap();
        assert!(last.top() >= px(32.0) && last.top() < px(632.0));
        // All of the last is above the end, now that it has its size.
        let (end, view) = page.read_with(cx, |it, _| {
            let rest: f32 = it.heights()[it.at.0..].iter().sum();
            (rest - it.at.1, it.view())
        });
        assert!((end - view).abs() < 1.0, "{end} {view}");
        cx.simulate_keystrokes("home");
        cx.run_until_parked();
        assert_eq!(state(cx).0, (0, 0.0));

        // The bar: its thumb is held where it is pressed, and anywhere else it goes there.
        let drag = |from: f32, to: f32, cx: &mut VisualTestContext| {
            let [from, to] = [from, to].map(|y| point(px(996.0), px(y)));
            cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
            cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
            cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
            cx.run_until_parked();
        };
        drag(34.0, 34.0, cx);
        assert_eq!(state(cx).0, (0, 0.0));
        drag(34.0, 334.0, cx);
        let middle = state(cx).0.0;
        assert!((200..320).contains(&middle), "{middle}");
        drag(34.0, 34.0, cx);
        assert_eq!(state(cx).0, (0, 0.0));

        // Through all of them each is read once, and most are let go of.
        asked.take();
        for index in 0..500 {
            page.update(cx, |it, cx| {
                it.at = (index, 0.0);
                cx.notify();
            });
            cx.run_until_parked();
        }
        assert!(asked.borrow().len() <= 500, "{}", asked.borrow().len());
        let texts = page.read_with(cx, |it, _| {
            let texts = it
                .blocks
                .iter()
                .filter(|it| matches!(it.texts, Texts::Shown(_)));
            texts.count()
        });
        assert!(texts <= KEPT + AHEAD, "{texts}");
    }

    #[gpui::test]
    fn a_block_folds_and_what_is_large_waits_to_be_asked_for(cx: &mut TestAppContext) {
        let mut files: Vec<_> = (0..4).map(file).collect();
        files[1].is_generated = true;
        files[1].counts = Some([1, 2]);
        files[3].state = FileState::Deleted;
        let contents = |index| match index {
            2 => versions(index, 20_000),
            3 => [DiffContent::Text("gone\naway".into()), DiffContent::Nothing],
            _ => versions(index, 10),
        };
        let (page, _, cx) = open(files, contents, cx);
        let blocks = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            page.read_with(cx, |it, _| {
                let block = |it: &Block| {
                    let note = match &it.texts {
                        Texts::Held(why) => why.to_string(),
                        Texts::Shown(_) => "shown".into(),
                        _ => "unread".into(),
                    };
                    (it.is_folded, note, it.counts)
                };
                it.blocks.iter().map(block).collect::<Vec<_>>()
            })
        };
        let shown = |counts| (false, "shown".to_owned(), Some(counts));
        let now = blocks(cx);
        assert_eq!(now[0], shown([1, 1]));
        let generated = "Generated: 10 lines, 1 KB".to_owned();
        assert_eq!(now[1], (true, generated, Some([1, 2])));
        assert!(
            now[2].0 && now[2].1.starts_with("Large: 20000 lines, "),
            "{now:?}"
        );
        assert_eq!(now[3], shown([2, 0]));

        // Asked for, it is compared; and folded again it is only its name.
        let click = |name: &'static str, cx: &mut VisualTestContext| {
            let at = cx.debug_bounds(name).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
        };
        click("changes-page-name-1", cx);
        assert_eq!(blocks(cx)[1], shown([1, 1]));
        let top =
            |cx: &mut VisualTestContext| cx.debug_bounds("changes-page-name-2").unwrap().top();
        let before = top(cx);
        click("changes-page-name-1", cx);
        assert!(blocks(cx)[1].0);
        assert!(top(cx) < before);

        // One column for all of them, and a narrow page begins in it.
        let columns = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            page.read_with(cx, |it, _| (it.in_one_column, it.blocks[0].height))
        };
        let (one, two) = (columns(cx), {
            click("changes-one-column", cx);
            columns(cx)
        });
        assert!(!one.0 && two.0);
        assert!(two.1 > one.1, "{one:?} {two:?}");
        click("changes-one-column", cx);
        cx.simulate_resize(size(px(500.0), px(632.0)));
        assert!(columns(cx).0);
    }

    #[gpui::test]
    fn the_page_goes_where_the_cursor_of_a_text_goes(cx: &mut TestAppContext) {
        let files = (0..5).map(file).collect();
        let (page, _, cx) = open(files, |index| versions(index, 100), cx);
        let tab = page.read_with(cx, |it, _| match &it.blocks[0].texts {
            Texts::Shown(tab) => tab.clone(),
            _ => panic!("not shown"),
        });
        let editor = tab.read_with(cx, |it, _| it.editors[1].clone());
        // To the last line that differs, which is out of view.
        editor.update(cx, |it, cx| {
            let at = it.buffer().text().find("line_83").unwrap();
            it.set_selections(xm_text::Selection::cursor(at).into(), cx);
        });
        cx.run_until_parked();
        let at = page.read_with(cx, |it, _| it.at);
        assert!(at.0 == 0 && at.1 > 0.0, "{at:?}");
        // And that of the version before, back at the first line.
        let old = tab.read_with(cx, |it, _| it.editors[0].clone());
        old.update(cx, |it, cx| {
            it.set_selections(xm_text::Selection::cursor(1).into(), cx);
        });
        cx.run_until_parked();
        assert_eq!(page.read_with(cx, |it, _| it.at), (0, 0.0));
        // Its keyboard is the page's when it goes out of view.
        cx.update(|window, cx| editor.focus_handle(cx).focus(window));
        page.update(cx, |it, cx| {
            it.at = (4, 0.0);
            cx.notify();
        });
        cx.run_until_parked();
        let has_it = page.update_in(cx, |it, window, _| it.focus.is_focused(window));
        assert!(has_it);
    }

    #[gpui::test]
    fn what_is_in_view_stays_as_the_blocks_get_their_size(cx: &mut TestAppContext) {
        // Of a few lines, less high than a block is taken to be; and one far higher.
        let files = (0..40).map(file).collect();
        let lines = |index| if index == 20 { 400 } else { 4 };
        let (page, _, cx) = open(files, move |index| versions(index, lines(index)), cx);
        let is_shown = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            page.read_with(cx, |it, _| {
                let places = places(it.at, &it.heights(), it.view());
                places.iter().all(|(index, _)| it.is_known(*index))
            })
        };
        page.update_in(cx, |it, window, _| it.focus.focus(window));
        cx.simulate_keystrokes("end");
        assert!(is_shown(cx));
        // It is not held there once all is known.
        assert!(!page.read_with(cx, |it, _| it.is_at_end));

        // Up, into the end of the high one: a step goes as far as a step goes.
        let name = |index: usize, cx: &mut VisualTestContext| {
            cx.debug_bounds(Box::leak(format!("changes-page-name-{index}").into()))
                .map(|it| it.top())
        };
        page.update(cx, |it, cx| {
            it.at = (21, 10.0);
            it.blocks[20].texts = Texts::Unread;
            (it.blocks[20].height, it.blocks[20].is_measured) = (UNREAD, false);
            cx.notify();
        });
        assert!(is_shown(cx));
        let before = name(22, cx).unwrap();
        wheel(-60.0, cx);
        assert!(is_shown(cx));
        assert_eq!(name(22, cx).unwrap() - before, px(60.0));
        assert_eq!(page.read_with(cx, |it, _| it.at.0), 20);
    }

    /// Which file was opened last, and at which line.
    #[derive(Default)]
    struct Opened(Option<(PathBuf, usize)>);

    impl gpui::Global for Opened {}

    fn opened() -> OpenAt {
        Rc::new(|path, line, _, cx| cx.set_global(Opened(Some((path.to_owned(), line)))))
    }

    #[gpui::test]
    fn the_keys_go_through_the_changes_and_the_files(cx: &mut TestAppContext) {
        // Three files with a change at lines 3 and 23, one the same in both, and a large one.
        let files = (0..6).map(file).collect();
        let contents = |index| match index {
            1 => ["same\n"; 2].map(|it| DiffContent::Text(it.into())),
            4 => versions(index, 20_000),
            5 => [DiffContent::Text("gone\naway".into()), DiffContent::Nothing],
            _ => versions(index, 40),
        };
        let (page, asked, cx) = open(files, contents, cx);
        // The block with the cursor, and its line.
        let place = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            page.update_in(cx, |it, window, cx| {
                let index = it.current(window, cx)?;
                Some((index, it.place_of(index, window, cx)?.1))
            })
        };
        let step = |forward: bool, cx: &mut VisualTestContext| {
            page.update_in(cx, |it, window, cx| it.step(forward, window, cx));
            place(cx)
        };
        let step_file = |forward: bool, cx: &mut VisualTestContext| {
            page.update_in(cx, |it, window, cx| it.step_file(forward, window, cx));
            place(cx)
        };
        assert_eq!(place(cx), None);
        let places = [(0, 3), (0, 23), (2, 3), (2, 23), (3, 3), (3, 23)];
        for place in places {
            assert_eq!(step(true, cx), Some(place));
            // Its line is in view.
            let at = page.read_with(cx, |it, _| it.at);
            assert!(at.0 <= place.0, "{at:?} {place:?}");
        }
        // The large one is passed by, and that which is gone is one change; then around.
        assert_eq!(step(true, cx), Some((5, 0)));
        assert_eq!(step(true, cx), Some((0, 3)));
        assert_eq!(step(false, cx), Some((5, 0)));
        assert_eq!(step(false, cx), Some((3, 23)));

        // Files: first to the start of the one it is in.
        assert_eq!(step(false, cx), Some((3, 3)));
        assert_eq!(step(false, cx), Some((2, 23)));
        page.update(cx, |it, cx| {
            it.at = (2, 40.0);
            cx.notify();
        });
        cx.run_until_parked();
        assert_eq!(step_file(false, cx).map(|it| it.0), Some(2));
        assert_eq!(step_file(false, cx).map(|it| it.0), Some(1));
        assert_eq!(step_file(true, cx).map(|it| it.0), Some(2));
        // And into it from there.
        assert_eq!(step(true, cx), Some((2, 3)));
        // Of one that is folded nothing is gone to.
        page.update_in(cx, |it, window, cx| it.toggle(3, window, cx));
        assert_eq!(step(false, cx), Some((2, 23)));
        assert_eq!(step(true, cx), Some((5, 0)));
        assert!(asked.borrow().len() < 20);

        // Its file is opened at the line of the cursor, and another at its first change.
        page.update_in(cx, |it, window, cx| it.step_file(true, window, cx));
        cx.run_until_parked();
        assert_eq!(step(true, cx), Some((0, 3)));
        assert_eq!(step(true, cx), Some((0, 23)));
        for (name, line) in [("changes-page-open-0", 23), ("changes-page-open-2", 3)] {
            page.update(cx, |it, cx| {
                it.at = (if line == 3 { 2 } else { 0 }, 0.0);
                cx.notify();
            });
            cx.run_until_parked();
            let at = cx.debug_bounds(name).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
            let opened = cx.update(|_, cx| cx.global::<Opened>().0.clone());
            let path = PathBuf::from(format!("/w/{}", &name["changes-page-open-".len()..]));
            assert_eq!(opened, Some((path, line)));
        }
        // It was not folded by that.
        assert!(!page.read_with(cx, |it, _| it.blocks[2].is_folded));
    }

    #[gpui::test]
    fn what_is_gone_to_is_waited_for_and_stays_in_view(cx: &mut TestAppContext) {
        // Much larger than they are thought to be before they are read.
        let open_new = |cx: &mut TestAppContext| {
            let files = (0..8).map(file).collect();
            let titles = ["Old", "New"].map(SharedString::from);
            let (send, wait) = async_channel::unbounded::<()>();
            let read: ReadChange = Rc::new(move |file, sides, cx| {
                let (wait, index) = (wait.clone(), index_of(file));
                cx.background_spawn(async move {
                    let _ = wait.recv().await;
                    as_read(versions(index, 400), sides)
                })
            });
            let (page, cx) =
                cx.add_window_view(|_, cx| ChangesPage::new(titles, files, read, opened(), cx));
            cx.simulate_resize(size(px(1000.0), px(632.0)));
            cx.run_until_parked();
            (page, send, cx.clone())
        };
        cx.update(xm_theme::init);
        type Page = Entity<ChangesPage>;
        let read = |send: &async_channel::Sender<()>, cx: &mut VisualTestContext| {
            for _ in 0..20 {
                send.try_send(()).unwrap();
                cx.run_until_parked();
            }
        };
        let step = |page: &Page, forward: bool, cx: &mut VisualTestContext| {
            page.update_in(cx, |it, window, cx| it.step(forward, window, cx));
            cx.run_until_parked();
        };
        let place = |page: &Page, cx: &mut VisualTestContext| {
            page.update_in(cx, |it, window, cx| {
                let index = it.current(window, cx)?;
                Some((index, it.place_of(index, window, cx)?.1))
            })
        };

        // The last change of the last file, while those before it get their size.
        let (page, send, mut cx1) = open_new(cx);
        step(&page, false, &mut cx1);
        assert_eq!(place(&page, &mut cx1), Some((0, 0)));
        // Again is not once more.
        step(&page, false, &mut cx1);
        read(&send, &mut cx1);
        assert_eq!(place(&page, &mut cx1), Some((7, 383)));

        // The file before the first one is the last, with its name at the top.
        let (page, send, mut cx1) = open_new(cx);
        page.update_in(&mut cx1, |it, window, cx| it.step_file(false, window, cx));
        read(&send, &mut cx1);
        assert_eq!(page.read_with(&cx1, |it, _| it.at), (7, 0.0));

        // The other way is back to where it was.
        let (page, send, mut cx1) = open_new(cx);
        step(&page, false, &mut cx1);
        step(&page, true, &mut cx1);
        read(&send, &mut cx1);
        assert_eq!(place(&page, &mut cx1), Some((0, 3)));
        // From the middle of what is seen, not from the cursor that was left behind.
        let [after, before] = [true, false].map(|forward| {
            page.update_in(&mut cx1, |it, window, cx| {
                it.focus.focus(window);
                it.at = (0, HEADER + it.blocks[0].height / 2.0);
                it.chosen_file = None;
                cx.notify();
            });
            cx1.run_until_parked();
            step(&page, forward, &mut cx1);
            let (index, line) = place(&page, &mut cx1).unwrap();
            assert_eq!(index, 0);
            line
        });
        assert!((150..250).contains(&after), "{after}");
        assert_eq!(after, before + 20);

        // One who went elsewhere while it was read is left there.
        let (page, send, mut cx1) = open_new(cx);
        step(&page, false, &mut cx1);
        cx1.update(|window, _| window.blur());
        read(&send, &mut cx1);
        assert!(cx1.update(|window, cx| window.focused(cx).is_none()));
        assert!(page.read_with(&cx1, |it, _| it.going.is_none()));
    }

    #[gpui::test]
    fn other_files_leave_what_is_looked_at_in_place(cx: &mut TestAppContext) {
        let now = Rc::new(std::cell::Cell::new(40));
        let lines = now.clone();
        let files = (0..6).map(file).collect();
        let (page, asked, cx) = open(files, move |index| versions(index, lines.get()), cx);
        let set = |of: &[usize], cx: &mut VisualTestContext| {
            asked.borrow_mut().clear();
            page.update_in(cx, |it, window, cx| {
                let files = of.iter().map(|it| file(*it)).collect();
                it.set_files(it.titles(), files, window, cx);
            });
            cx.run_until_parked();
        };
        // With the cursor in the second change of the third file.
        let step = |cx: &mut VisualTestContext| {
            page.update_in(cx, |it, window, cx| it.step(true, window, cx));
            cx.run_until_parked();
        };
        page.update_in(cx, |it, window, cx| {
            it.step_file(true, window, cx);
            it.step_file(true, window, cx);
        });
        step(cx);
        step(cx);
        let place = |cx: &mut VisualTestContext| {
            page.update_in(cx, |it, window, cx| {
                let index = it.current(window, cx)?;
                let (path, line) = it.place_of(index, window, cx)?;
                Some((index, path.display().to_string(), line))
            })
        };
        assert_eq!(place(cx), Some((2, "/w/2".into(), 23)));
        let at = page.read_with(cx, |it, _| it.at);
        // One before it goes and two come: what is read again begins with those in
        // view.
        now.set(60);
        set(&[7, 0, 8, 2, 3, 4, 5], cx);
        assert_eq!(place(cx), Some((3, "/w/2".into(), 23)));
        assert_eq!(page.read_with(cx, |it, _| it.at), (at.0 + 1, at.1));
        let read = asked.borrow().clone();
        assert_eq!(read[..2], [2, 3], "{read:?}");
        let text = page.read_with(cx, |it, cx| match &it.blocks[3].texts {
            Texts::Shown(tab) => tab.read(cx).text(1, cx),
            _ => String::new(),
        });
        assert_eq!(text.lines().count(), 60);

        // The one at the top goes with one before it: the next is there.
        page.update(cx, |it, _| it.at = (4, 5.0));
        set(&[7, 8, 2, 4, 5], cx);
        assert_eq!(page.read_with(cx, |it, _| it.at), (3, 0.0));
        page.update(cx, |it, _| it.at = (0, 0.0));

        // The one with the cursor goes: the keyboard is the page's.
        set(&[7, 0, 8, 3], cx);
        assert!(page.update_in(cx, |it, window, _| it.focus.is_focused(window)));
        set(&[], cx);
        assert!(!page.read_with(cx, |it, _| it.has_files()));
        set(&[1], cx);
        assert_eq!(*asked.borrow(), [1]);
    }

    /// Not a test of what is right: how long it takes. `cargo test --release -p xm_workspace
    /// how_long_a_page_takes -- --ignored --nocapture`.
    #[gpui::test]
    #[ignore = "it only measures"]
    fn how_long_a_page_takes(cx: &mut TestAppContext) {
        let start = std::time::Instant::now();
        let files = (0..500).map(file).collect();
        let (page, asked, cx) = open(files, |index| versions(index, 1000), cx);
        println!(
            "opened in {:?}, {} read",
            start.elapsed(),
            asked.borrow().len()
        );
        let mut times = Vec::new();
        while page.read_with(cx, |it, _| it.at.0 < 490) && times.len() < 12_000 {
            let start = std::time::Instant::now();
            wheel(120.0, cx);
            times.push(start.elapsed());
        }
        times.sort();
        let at = |part: f64| times[(times.len() as f64 * part) as usize];
        let (half, most, worst) = (at(0.5), at(0.99), times[times.len() - 1]);
        println!(
            "{} steps: half in {half:?}, 99 % in {most:?}, all in {worst:?}",
            times.len()
        );
    }
}
