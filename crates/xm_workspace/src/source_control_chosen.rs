//! The rows of the Source Control view that are chosen together, with Cmd or Shift and a
//! click: what is done to one of them is done to all. Only what is seen is chosen: a row that
//! goes, or is hidden by one that is closed, is not chosen any more.

use std::collections::HashSet;
use std::rc::Rc;

use xm_project::ChangesPlace;

use crate::source_control_rows::{Row, RowKind};

/// What names a row, whatever its index: its place, and whether it is a folder, since a file
/// may have been where a folder is now.
pub(crate) type RowKey = (ChangesPlace, bool);

pub(crate) fn row_key(row: &Row) -> RowKey {
    (row.place.clone(), matches!(row.kind, RowKind::Folder(..)))
}

#[derive(Default)]
pub(crate) struct Chosen {
    keys: HashSet<RowKey>,
    /// The rows they were last found in, and where.
    rows: Rc<Vec<Row>>,
    at: Vec<usize>,
}

impl Chosen {
    /// The rows are these now. To be called before the rest, with the same ones.
    pub(crate) fn follow(&mut self, rows: &Rc<Vec<Row>>) {
        if !Rc::ptr_eq(&self.rows, rows) {
            self.rows = rows.clone();
            self.find();
        }
    }

    fn find(&mut self) {
        self.at.clear();
        if self.keys.is_empty() {
            return;
        }
        let rows = self.rows.iter().enumerate();
        let found = rows.filter(|(_, row)| self.keys.contains(&row_key(row)));
        self.at = found.map(|(at, _)| at).collect();
        self.keys = self.at.iter().map(|at| row_key(&self.rows[*at])).collect();
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub(crate) fn clear(&mut self) {
        self.keys.clear();
        self.at.clear();
    }

    /// The row at `index` joins them, or leaves them. The selected one is the first.
    pub(crate) fn toggle(&mut self, index: usize, selected: usize) {
        if self.keys.is_empty() {
            self.keys.insert(row_key(&self.rows[selected]));
        }
        let key = row_key(&self.rows[index]);
        if !self.keys.remove(&key) {
            self.keys.insert(key);
        }
        self.find();
    }

    /// All from one row to the other, of the kind of the first: files with the folders that
    /// are closed, or groups, or repositories. An open folder is not: it would bring files
    /// that are not among them.
    pub(crate) fn choose_range(&mut self, first: usize, last: usize) {
        let kind = |row: &Row| match row.kind {
            RowKind::Repository => 0,
            RowKind::Group(_) => 1,
            RowKind::Folder(..) | RowKind::File(..) => 2,
            RowKind::Message(_) => 3,
            RowKind::List(_) => 4,
            RowKind::Item(..) => 5,
        };
        let of = kind(&self.rows[first]);
        let is_open = |row: &Row| of == 2 && row.is_open == Some(true);
        let range = &self.rows[first.min(last)..=first.max(last)];
        let range = range.iter().filter(|row| kind(row) == of && !is_open(row));
        self.keys = range.map(row_key).collect();
        self.find();
    }

    /// Whether the row at `index` is one, or is in a folder that is.
    pub(crate) fn has(&self, index: usize) -> bool {
        if self.at.is_empty() {
            return false;
        }
        let Some(row) = self.rows.get(index) else {
            return false;
        };
        let in_folder = |path: &String| {
            path.match_indices('/').any(|(end, _)| {
                let folder = ChangesPlace {
                    path: Some(path[..end].to_owned()),
                    ..row.place.clone()
                };
                self.keys.contains(&(folder, true))
            })
        };
        self.at.binary_search(&index).is_ok() || row.place.path.as_ref().is_some_and(in_folder)
    }

    /// The rows that something done to the one at `index` is for: all of them if it is one.
    pub(crate) fn with(&self, index: usize) -> Vec<usize> {
        match self.has(index) {
            true => self.at.clone(),
            false => vec![index],
        }
    }
}
