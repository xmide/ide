//! The marks of the files of a page that the user has read, as in the review of a pull request:
//! a file that is marked is folded, and the mark goes when what it changes is something else.
//! That is told by what is read, not by its versions, for a file on disk has none to tell it by.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use gpui::{Context, MouseButton, Window, div, prelude::*};

use super::{Block, ChangesPage, PageFile, Reads, Texts};
use crate::file_versions::{FileContent, Read};
use crate::go_to_file::check_box;

/// How many files with a mark are looked at again at a time.
const AT_ONCE: usize = 4;

/// The marks of a set of changes: for the path of each file, what its two versions were. They
/// are there for longer than the page.
pub(crate) type Viewed = Rc<RefCell<HashMap<String, [u64; 2]>>>;

/// What was in a version of a file when it was last read.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum WasRead {
    /// It was not, or may be other by now.
    No,
    /// It could not be.
    Failed,
    Yes(u64),
}

fn hash_of(content: &FileContent) -> u64 {
    let mut hasher = DefaultHasher::new();
    match content {
        FileContent::Missing => 0.hash(&mut hasher),
        FileContent::Text(text) => (1, text).hash(&mut hasher),
        FileContent::NotShown(why) => (2, why).hash(&mut hasher),
    }
    hasher.finish()
}

impl Block {
    /// The text of a side may be other than the one read.
    pub(super) fn set_stale(&mut self, side: usize) {
        (self.stale[side], self.was_read[side]) = (true, WasRead::No);
        // What it reads may be from before.
        self.checking = None;
    }

    /// What was read of a file, if both of its versions are known.
    fn texts_read(&self) -> Option<[u64; 2]> {
        match self.was_read {
            [WasRead::Yes(old), WasRead::Yes(new)] => Some([old, new]),
            _ => None,
        }
    }
}

impl ChangesPage {
    /// The marks are kept in `viewed`, which may have some already.
    pub(crate) fn keep_viewed(&mut self, viewed: Viewed, cx: &mut Context<Self>) {
        self.viewed = viewed;
        for index in 0..self.blocks.len() {
            let block = &mut self.blocks[index];
            block.is_folded = self.viewed.borrow().contains_key(&block.file.path);
            // What was read already is compared with them.
            self.note_read(index, &[None, None]);
        }
        cx.notify();
    }

    pub(super) fn new_block(&self, file: PageFile) -> Block {
        let is_folded = self.viewed.borrow().contains_key(&file.path);
        Block {
            is_folded,
            ..Block::new(file)
        }
    }

    pub(crate) fn is_viewed(&self, file: &PageFile) -> bool {
        self.viewed.borrow().contains_key(&file.path)
    }

    /// How many files have no mark, if any has one.
    pub(crate) fn left_to_view(&self) -> Option<usize> {
        let left = self.blocks.iter().filter(|it| !self.is_viewed(&it.file));
        let left = left.count();
        (left < self.blocks.len()).then_some(left)
    }

    /// Marks a file as read, which folds it, or takes the mark away. One that is folded may have
    /// to be read for it, to have something to compare it with later; what is shown of another
    /// may not be what it is now, and it is not marked until it is.
    pub(crate) fn toggle_viewed(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(block) = self.blocks.get_mut(index) else {
            return;
        };
        let was_viewed = self.viewed.borrow().contains_key(&block.file.path);
        if was_viewed {
            self.viewed.borrow_mut().remove(&block.file.path);
        } else {
            let Some(texts) = block.texts_read() else {
                block.is_wanted = block.is_folded;
                return cx.notify();
            };
            let mut viewed = self.viewed.borrow_mut();
            viewed.insert(block.file.path.clone(), texts);
        }
        self.side.forget_rows();
        // One that waits to be asked for still does.
        if block.is_folded == was_viewed && !matches!(block.texts, Texts::Held(_)) {
            self.toggle(index, window, cx);
        }
        cx.notify();
    }

    /// Marks the file that is read, and goes on to the next without a mark.
    pub(super) fn view_and_go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.file_at_hand(window, cx);
        let is_left = |it: &Block| !self.is_viewed(&it.file);
        if self.blocks.get(index).is_some_and(is_left) {
            self.toggle_viewed(index, window, cx);
        }
        let mut next = self.blocks.iter().skip(index + 1);
        if let Some(on) = next.position(|it| !self.is_viewed(&it.file)) {
            self.go_to_file(index + 1 + on, cx);
        }
    }

    /// What was read of the versions of a file. If it is not what it was when it was marked, the
    /// mark goes, and the user has to read it again. Whether it went.
    pub(super) fn note_read(&mut self, index: usize, reads: &Reads) -> bool {
        let block = &mut self.blocks[index];
        for (was_read, read) in block.was_read.iter_mut().zip(reads) {
            *was_read = match read {
                None => continue,
                Some(Read::Err(_)) => WasRead::Failed,
                Some(Read::Ok(content)) => WasRead::Yes(hash_of(content)),
            };
        }
        let Some(texts) = block.texts_read() else {
            return false;
        };
        let mut viewed = self.viewed.borrow_mut();
        if std::mem::take(&mut block.is_wanted) {
            viewed.insert(block.file.path.clone(), texts);
            self.side.forget_rows();
        }
        let is_other = viewed.get(&block.file.path).is_some_and(|it| *it != texts);
        if is_other {
            viewed.remove(&block.file.path);
            block.is_folded = matches!(block.texts, Texts::Held(_));
            self.side.forget_rows();
        }
        is_other
    }

    /// What was read of a file that is folded, of the versions that were not known.
    fn take_check(&mut self, index: usize, reads: &Reads, window: &Window, cx: &mut Context<Self>) {
        cx.notify();
        let used = self.file_at_hand(window, cx);
        self.blocks[index].checking = None;
        if !self.note_read(index, reads) {
            return;
        }
        let block = &mut self.blocks[index];
        // The user has not seen that: it is read again to be shown, and can be marked then.
        block.was_read = [WasRead::No; 2];
        if matches!(block.texts, Texts::Shown(_)) {
            block.texts = Texts::Unread;
        }
        // It opens over what is read, which stays where it is.
        if !block.is_folded && (self.at.0..used).contains(&index) {
            self.at.1 += block.height;
        }
    }

    /// Reads those with a mark that may be others by now, and those that are to have one, a few
    /// at a time. They are folded, so
    /// that nothing else reads them.
    pub(super) fn check_viewed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let checking = self.blocks.iter().filter(|it| it.checking.is_some());
        let mut room = AT_ONCE.saturating_sub(checking.count());
        for index in 0..self.blocks.len() {
            if room == 0 {
                return;
            }
            let block = &self.blocks[index];
            let sides = block.was_read.map(|it| it == WasRead::No);
            let is_read = !block.is_folded || block.checking.is_some() || block.reading.is_some();
            let is_marked = block.is_wanted || self.is_viewed(&block.file);
            if is_read || sides == [false; 2] || !is_marked {
                continue;
            }
            room -= 1;
            let read = (self.read.clone())(&block.file, sides, cx);
            let path = block.file.path.clone();
            self.blocks[index].checking = Some(cx.spawn_in(window, async move |this, cx| {
                let reads = read.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    let mut blocks = this.blocks.iter();
                    if let Some(index) = blocks.position(|it| it.file.path == path) {
                        this.take_check(index, &reads, window, cx);
                    }
                });
            }));
        }
    }

    pub(super) fn render_viewed(
        &self,
        index: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let colors = xm_theme::colors(cx);
        let mark = match self.is_viewed(&self.blocks[index].file) {
            true => "✓",
            false => "",
        };
        div()
            .id(("changes-page-viewed", index))
            .debug_selector(|| format!("changes-page-viewed-{index}"))
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .text_color(colors.text_muted)
            .hover(|it| it.text_color(colors.text))
            .child(check_box(mark, cx).flex_none())
            .child("Viewed")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_viewed(index, window, cx);
                cx.stop_propagation();
            }))
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, TestAppContext, VisualTestContext};

    use super::*;
    use crate::change_tabs::tests::press;
    use crate::changes_page::tests::{file, open};
    use crate::diff_tab::DiffContent;

    /// The files with a mark, and those that are folded.
    fn state(page: &Entity<ChangesPage>, cx: &mut VisualTestContext) -> [Vec<usize>; 2] {
        cx.run_until_parked();
        page.read_with(cx, |page, _| {
            let which = |is: &dyn Fn(&Block) -> bool| {
                let all = page.blocks.iter().enumerate();
                all.filter(|(_, it)| is(it)).map(|(at, _)| at).collect()
            };
            [
                which(&|it| page.is_viewed(&it.file)),
                which(&|it| it.is_folded),
            ]
        })
    }

    #[gpui::test]
    fn a_file_is_marked_until_what_it_changes_is_something_else(cx: &mut TestAppContext) {
        let texts: Rc<RefCell<Vec<String>>> = Rc::default();
        *texts.borrow_mut() = (0..30).map(|it| format!("new {it}")).collect();
        let now = texts.clone();
        let contents = move |index: usize| {
            let new = now.borrow()[index].clone();
            [DiffContent::Nothing, DiffContent::Text(new)]
        };
        let contents = Rc::new(contents);
        let files = || (0..30).map(file).collect::<Vec<_>>();
        let marks = Viewed::default();
        let none: [Vec<usize>; 2] = Default::default();
        let its = contents.clone();
        let (page, asked, cx) = open(files(), move |it| its(it), cx);
        page.update(cx, |page, cx| page.keep_viewed(marks.clone(), cx));
        assert_eq!(state(&page, cx), none);

        // A click marks it and folds it, and it can be unfolded again; another takes it away.
        press("changes-page-viewed-1", 1, cx);
        assert_eq!(state(&page, cx), [vec![1], vec![1]]);
        press("changes-page-name-1", 1, cx);
        assert_eq!(state(&page, cx), [vec![1], vec![]]);
        press("changes-page-viewed-1", 1, cx);
        assert_eq!(state(&page, cx), none);
        // The key marks the one that is read, and goes on to the next.
        page.update_in(cx, |page, window, cx| {
            page.go_to_file(0, cx);
            page.focus_page(window);
        });
        cx.simulate_keystrokes("v v");
        // The one gone to has none yet; back at the first, it goes on past those that have.
        let at = |page: &ChangesPage| page.chosen_file;
        assert_eq!(page.read_with(cx, |page, _| at(page)), Some(2));
        page.update(cx, |page, cx| page.go_to_file(0, cx));
        cx.simulate_keystrokes("v");
        assert_eq!(page.read_with(cx, |page, _| at(page)), Some(2));
        assert_eq!(state(&page, cx), [vec![0, 1], vec![0, 1]]);
        let left = page.read_with(cx, |page, _| page.left_to_view());
        assert_eq!(left, Some(28));

        // The disk was touched, and only one of them is something else: that is shown again.
        let touch = |cx: &mut VisualTestContext| {
            asked.borrow_mut().clear();
            page.update_in(cx, |page, window, cx| {
                page.set_files(page.titles(), files(), window, cx);
            });
        };
        touch(cx);
        assert_eq!(state(&page, cx), [vec![0, 1], vec![0, 1]]);
        assert!(asked.borrow().contains(&0));
        texts.borrow_mut()[1] = "other".into();
        touch(cx);
        assert_eq!(state(&page, cx), [vec![0], vec![0]]);

        // Not one that is not read yet: there is nothing to know it by. One that is folded is
        // read for it.
        page.update_in(cx, |page, window, cx| page.toggle_viewed(29, window, cx));
        assert_eq!(state(&page, cx), [vec![0], vec![0]]);
        page.update_in(cx, |page, window, cx| {
            page.blocks[29].is_folded = true;
            page.toggle_viewed(29, window, cx);
        });
        assert_eq!(state(&page, cx), [vec![0, 29], vec![0, 29]]);

        // One over what is read opens there without moving that.
        page.update(cx, |page, cx| page.go_to_file(2, cx));
        cx.run_until_parked();
        page.update(cx, |page, cx| page.scroll_by(-30.0, cx));
        page.update_in(cx, |page, window, cx| page.toggle_viewed(1, window, cx));
        cx.run_until_parked();
        let place = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            cx.debug_bounds("changes-page-name-5").unwrap().top()
        };
        page.update(cx, |page, cx| page.go_to_file(2, cx));
        cx.run_until_parked();
        page.update(cx, |page, cx| page.scroll_by(-10.0, cx));
        page.update(cx, |page, _| page.chosen_file = Some(3));
        let before = place(cx);
        texts.borrow_mut()[1] = "one\nmore".into();
        touch(cx);
        assert_eq!(state(&page, cx), [vec![0, 29], vec![0, 29]]);
        assert_eq!(place(cx), before);

        // On a page that is opened later they are there, those that are the same.
        for index in [1, 2, 3, 4, 5, 6] {
            page.update_in(cx, |page, window, cx| {
                page.go_to_file(index, cx);
                window.refresh();
            });
            cx.run_until_parked();
            page.update_in(cx, |page, window, cx| page.toggle_viewed(index, window, cx));
        }
        assert_eq!(state(&page, cx)[0], [0, 1, 2, 3, 4, 5, 6, 29]);
        texts.borrow_mut()[5] = "other".into();
        texts.borrow_mut()[29] = "other".into();
        let (page, _, cx) = open(files(), move |it| contents(it), cx);
        page.update(cx, |page, cx| page.keep_viewed(marks, cx));
        let same = vec![0, 1, 2, 3, 4, 6];
        assert_eq!(state(&page, cx), [same.clone(), same]);
    }
}
