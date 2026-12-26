//! The rows of the Source Control view: the repositories of the window, their groups of
//! changes and the files of each, as a list or as a tree of folders.
//!
//! A worktree and a submodule come after the repository they belong to, one level in; if
//! that one is not in the window they stand among the others, and say what they belong to.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;

use xm_project::{ChangesPlace, SourceControlLayout};
use xm_scm::{ChangeGroup, ChangedFile, Repository, RepositoryId, RepositoryInfo, RepositoryKind};

/// What a row is about: by its place in what it was made from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RowKind {
    Repository,
    /// One of those that the message box of the repository is over, from 0.
    Message(usize),
    Group(usize),
    /// A folder of the tree, with what is shown of it: the part after the folder it is in.
    Folder(usize, String),
    File(usize, usize),
    /// A list of other things of the repository.
    List(usize),
    Item(usize, usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    /// Where it is, however the others change. A file and a folder with one name, as when
    /// one took the place of the other, have the same.
    pub(crate) place: ChangesPlace,
    /// The repository, among those of the window.
    pub(crate) repository: usize,
    pub(crate) kind: RowKind,
    pub(crate) depth: usize,
    /// Whether what it has is shown under it. `None` if it can have nothing.
    pub(crate) is_open: Option<bool>,
}

/// What the provider said that it is: nothing of what is no repository.
pub(crate) fn info(repository: &Repository) -> Option<&RepositoryInfo> {
    repository.info.as_ref()
}

/// Where a repository is among what is shown.
pub(crate) fn place(repository: &Repository) -> ChangesPlace {
    ChangesPlace::of_repository(&repository.owner, &repository.root)
}

/// What a repository belongs to, in words: `None` for one that stands on its own.
pub(crate) fn belongs_to(repository: &Repository, all: &[&Repository]) -> Option<String> {
    let info = info(repository)?;
    let kind = match info.kind {
        RepositoryKind::Main => return None,
        RepositoryKind::Worktree => "worktree",
        RepositoryKind::Submodule => "submodule",
    };
    let Some(parent) = &info.parent else {
        return Some(kind.to_owned());
    };
    let is_it = |it: &&&Repository| it.root == *parent && it.owner == repository.owner;
    let known = all.iter().find(is_it);
    let name = known.and_then(|it| info_name(it));
    let folder = || parent.file_name().map(|name| name.to_string_lossy());
    let name = name.map(Into::into).or_else(folder);
    Some(format!("{kind} of {}", name.unwrap_or_default()))
}

fn info_name(repository: &Repository) -> Option<&str> {
    info(repository).map(|info| info.name.as_str())
}

/// The repositories to show, in order, each with how many it is under. Those that no provider
/// said anything of are not, nor those that are hidden.
pub(crate) fn shown(all: &[&Repository], hidden: &BTreeSet<ChangesPlace>) -> Vec<(usize, usize)> {
    let is_shown = |it: &usize| info(all[*it]).is_some() && !hidden.contains(&place(all[*it]));
    let shown: Vec<usize> = (0..all.len()).filter(is_shown).collect();
    let parent = |it: usize| {
        let parent = info(all[it])?.parent.as_ref()?;
        let is_it = |other: &Repository| other.root == *parent && other.owner == all[it].owner;
        let found = shown.iter().find(|other| is_it(all[**other]));
        found.copied().filter(|found| *found != it)
    };
    let mut rows = Vec::new();
    let mut left: Vec<usize> = shown.clone();
    // Those that go under nothing, each with those that go under it, and so on.
    let mut next: Vec<(usize, usize)> = Vec::new();
    loop {
        let (at, depth) = match next.pop() {
            Some(next) => next,
            None => match left.iter().find(|it| parent(**it).is_none()) {
                Some(first) => (*first, 0),
                // What is left says that it is inside itself, one way or another.
                None => {
                    rows.extend(left.iter().map(|it| (*it, 0)));
                    return rows;
                }
            },
        };
        left.retain(|it| *it != at);
        rows.push((at, depth));
        let under = left.iter().rev().filter(|it| parent(**it) == Some(at));
        next.extend(under.map(|it| (*it, depth + 1)));
    }
}

/// How many repositories a provider spoke of are hidden.
pub(crate) fn hidden_count(all: &[&Repository], hidden: &BTreeSet<ChangesPlace>) -> usize {
    let is_hidden = |it: &&&Repository| info(it).is_some() && hidden.contains(&place(it));
    all.iter().filter(is_hidden).count()
}

/// Every row, but for what is under a closed one. The row of the only repository closes
/// nothing, and nothing is moved in under it. `boxes` says how many rows the message box of
/// each repository that has one takes.
pub(crate) fn rows(
    all: &[&Repository],
    layout: &SourceControlLayout,
    boxes: &HashMap<RepositoryId, usize>,
) -> Vec<Row> {
    let shown = shown(all, &layout.hidden);
    let is_only = shown.len() == 1;
    let mut rows = Vec::new();
    for (repository, depth) in shown {
        let place = place(all[repository]);
        let is_open = is_only || !layout.closed.contains(&place);
        rows.push(Row {
            place,
            repository,
            kind: RowKind::Repository,
            depth,
            is_open: (!is_only).then_some(is_open),
        });
        if !is_open {
            continue;
        }
        let depth = match is_only {
            true => 0,
            false => depth + 1,
        };
        let of_box = boxes.get(&all[repository].id).copied().unwrap_or(0);
        rows.extend((0..of_box).map(|at| Row {
            // Of no group: no other row has it.
            place: ChangesPlace {
                path: Some(at.to_string()),
                ..self::place(all[repository])
            },
            repository,
            kind: RowKind::Message(at),
            depth,
            is_open: None,
        }));
        for (index, group) in all[repository].groups.iter().enumerate() {
            let within = Within {
                of: all[repository],
                repository,
                index,
                group,
                layout,
            };
            within.push(depth, &mut rows);
        }
        push_lists(all[repository], repository, layout, depth, &mut rows);
    }
    rows
}

/// The rows of what else a repository has, the one with the index `at`.
fn push_lists(
    of: &Repository,
    at: usize,
    layout: &SourceControlLayout,
    depth: usize,
    rows: &mut Vec<Row>,
) {
    for (index, list) in of.shown_lists() {
        let place = ChangesPlace {
            group: Some(list.id.clone()),
            ..place(of)
        };
        let is_open = layout.opened.contains(&place);
        rows.push(Row {
            place: place.clone(),
            repository: at,
            kind: RowKind::List(index),
            depth,
            is_open: Some(is_open),
        });
        let items = list.items.iter().enumerate().filter(|_| is_open);
        rows.extend(items.map(|(item, it)| Row {
            place: ChangesPlace {
                path: Some(it.id.clone()),
                ..place.clone()
            },
            repository: at,
            kind: RowKind::Item(index, item),
            depth: depth + 1,
            is_open: None,
        }));
    }
}

/// Opens or closes a row.
pub(crate) fn set_open(layout: &mut SourceControlLayout, row: &Row, open: bool) {
    let (places, is_there) = match row.kind {
        RowKind::List(_) => (&mut layout.opened, open),
        _ => (&mut layout.closed, !open),
    };
    match is_there {
        true => places.insert(row.place.clone()),
        false => places.remove(&row.place),
    };
}

/// A group whose rows are made.
struct Within<'a> {
    of: &'a Repository,
    repository: usize,
    index: usize,
    group: &'a ChangeGroup,
    layout: &'a SourceControlLayout,
}

impl Within<'_> {
    fn row(&self, kind: RowKind, path: Option<&str>, depth: usize) -> Row {
        let place = ChangesPlace {
            group: Some(self.group.id.clone()),
            path: path.map(ToOwned::to_owned),
            ..place(self.of)
        };
        let can_open = !matches!(kind, RowKind::File(..));
        let is_open = can_open.then(|| !self.layout.closed.contains(&place));
        Row {
            place,
            repository: self.repository,
            kind,
            depth,
            is_open,
        }
    }

    fn push(&self, depth: usize, rows: &mut Vec<Row>) {
        let row = self.row(RowKind::Group(self.index), None, depth);
        let is_open = row.is_open == Some(true);
        rows.push(row);
        if !is_open {
            return;
        }
        let files = &self.group.files;
        let paths: Vec<&str> = files.iter().map(|it| it.path.as_str()).collect();
        if !self.layout.is_tree {
            let files = paths.into_iter().enumerate();
            rows.extend(files.map(|(at, path)| {
                let kind = RowKind::File(self.index, at);
                self.row(kind, Some(path), depth + 1)
            }));
            return;
        }
        let mut place = self.row(RowKind::Group(self.index), None, depth).place;
        let is_closed = |path: &str| {
            place.path = Some(path.to_owned());
            self.layout.closed.contains(&place)
        };
        let its = tree(&paths, is_closed).into_iter().map(|(under, it)| {
            let (kind, path) = match it {
                TreeRow::Folder { name, path } => {
                    (RowKind::Folder(self.index, name.to_owned()), path)
                }
                TreeRow::File(at) => (RowKind::File(self.index, at), paths[at]),
            };
            self.row(kind, Some(path), depth + 1 + under)
        });
        rows.extend(its);
    }
}

/// What a row of a tree of files is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TreeRow<'a> {
    /// A folder: what is shown of it, the part after the folder it is in, and its path.
    Folder { name: &'a str, path: &'a str },
    /// The file with this place among the paths.
    File(usize),
}

/// The rows of the files at `paths` as a tree of folders, each with how many it is under, but
/// for what is in a folder that is closed. Folders come before the files beside them, and those
/// with nothing but another folder are one row.
pub(crate) fn tree<'a>(
    paths: &[&'a str],
    mut is_closed: impl FnMut(&str) -> bool,
) -> Vec<(usize, TreeRow<'a>)> {
    // By their folders: those of one are together, whatever else its name starts with.
    let mut order: Vec<usize> = (0..paths.len()).collect();
    order.sort_by(|a, b| paths[*a].split('/').cmp(paths[*b].split('/')));
    let mut rows = Vec::new();
    push_folder(paths, &order, (0, 0), &mut is_closed, &mut rows);
    rows
}

/// The rows of the files `order`, which are all in the folder that ends at `from` in their paths:
/// its folders first, and then those right in it.
fn push_folder<'a>(
    paths: &[&'a str],
    order: &[usize],
    (from, depth): (usize, usize),
    is_closed: &mut impl FnMut(&str) -> bool,
    rows: &mut Vec<(usize, TreeRow<'a>)>,
) {
    let path = |at: usize| paths[order[at]];
    // The next folder on the way to a file.
    let next = |at: usize| path(at)[from..].split_once('/').map(|(name, _)| name);
    let mut at = 0;
    while at < order.len() {
        let Some(name) = next(at) else {
            at += 1;
            continue;
        };
        let same = (at..order.len()).take_while(|it| next(*it) == Some(name));
        let inside: Range<usize> = at..at + same.count();
        // Folders with nothing but another folder are one row.
        let end = common_folder(path(inside.start), path(inside.end - 1), from);
        let folder = &path(at)[..end - 1];
        let name = &folder[from..];
        rows.push((depth, TreeRow::Folder { name, path: folder }));
        if !is_closed(folder) {
            let its = &order[inside.clone()];
            push_folder(paths, its, (end, depth + 1), is_closed, rows);
        }
        at = inside.end;
    }
    let files = order.iter().enumerate();
    let files = files.filter(|(at, _)| next(*at).is_none());
    rows.extend(files.map(|(_, file)| (depth, TreeRow::File(*file))));
}

/// Forgets the closed folders that have no change in them any more, of the repositories that
/// are in the window: they would be kept for ever. A group stays closed while it is not
/// there: it comes and goes with its last file.
pub(crate) fn forget_closed(all: &[&Repository], layout: &mut SourceControlLayout) {
    let mut folders = HashSet::new();
    for repository in all {
        for group in &repository.groups {
            for file in &group.files {
                let ends = file.path.match_indices('/').map(|(at, _)| at);
                let within = ends.map(|end| &file.path[..end]);
                folders.extend(within.map(|it| (&*repository.root, &*group.id, it)));
            }
        }
    }
    let roots: HashSet<_> = all.iter().map(|it| &*it.root).collect();
    layout.closed.retain(|it| {
        let (Some(group), Some(path)) = (&it.group, &it.path) else {
            return true;
        };
        let root = &*it.repository;
        !roots.contains(root) || folders.contains(&(root, &**group, &**path))
    });
}

/// Where the last folder that both paths are in ends, with its `/`, which is after `from`:
/// they share one there.
fn common_folder(first: &str, last: &str, from: usize) -> usize {
    let mut end = from;
    let pairs = first[from..]
        .split_inclusive('/')
        .zip(last[from..].split_inclusive('/'));
    for (one, other) in pairs {
        if one != other || !one.ends_with('/') {
            break;
        }
        end += one.len();
    }
    end
}

/// The name of a changed file, and the folder it is in from that of the repository.
pub(crate) fn name_and_folder(file: &ChangedFile) -> (&str, &str) {
    let split = file.path.rsplit_once('/');
    split.map_or((&file.path, ""), |(folder, name)| (name, folder))
}

#[cfg(test)]
mod tests {
    use super::*;
    use xm_scm::{FileState, RepositoryId};

    fn repository(root: &str, parent: Option<(&str, RepositoryKind)>) -> Repository {
        let name = root.rsplit('/').next().unwrap().to_owned();
        let kind = parent.map_or(RepositoryKind::Main, |(_, kind)| kind);
        Repository {
            ignored: Default::default(),
            revision: 0,
            has_told_changes: true,
            id: RepositoryId(0),
            owner: "acme".into(),
            root: root.into(),
            marker: ".deck".into(),
            info: Some(RepositoryInfo {
                name,
                kind,
                parent: parent.map(|(parent, _)| parent.into()),
                head: None,
                watched: Vec::new(),
                offers: Vec::new(),
                base: None,
                versions: Vec::new(),
                history: None,
            }),
            groups: Vec::new(),
            lists: Vec::new(),
        }
    }

    fn group(id: &str, files: &[&str]) -> ChangeGroup {
        let file = |path: &&str| ChangedFile {
            path: path.to_string(),
            state: FileState::Modified,
            original_path: None,
        };
        ChangeGroup {
            id: id.into(),
            label: id.into(),
            files: files.iter().map(file).collect(),
            compare: None,
        }
    }

    fn told(all: &[Repository], layout: &SourceControlLayout) -> Vec<String> {
        let all: Vec<&Repository> = all.iter().collect();
        let told = |row: Row| {
            let mark = match row.is_open {
                Some(true) => "- ",
                Some(false) => "+ ",
                None => "",
            };
            let of = all[row.repository];
            let text = match &row.kind {
                RowKind::Message(at) => format!("message {at}"),
                RowKind::Repository => {
                    let info = info(of).unwrap();
                    let parent = belongs_to(of, &all).map(|it| format!(" ({it})"));
                    format!("{}{}", info.name, parent.unwrap_or_default())
                }
                RowKind::Group(at) => of.groups[*at].label.clone(),
                RowKind::List(at) => of.lists[*at].label.clone(),
                RowKind::Item(list, at) => of.lists[*list].items[*at].title.clone(),
                RowKind::Folder(_, name) => format!("{name}/"),
                RowKind::File(group, at) => {
                    let file = &of.groups[*group].files[*at];
                    match layout.is_tree {
                        true => name_and_folder(file).0.to_owned(),
                        false => file.path.clone(),
                    }
                }
            };
            format!("{}{mark}{text}", "  ".repeat(row.depth))
        };
        rows(&all, layout, &HashMap::new())
            .into_iter()
            .map(told)
            .collect()
    }

    #[test]
    fn a_worktree_and_a_submodule_are_under_what_they_belong_to() {
        let work = RepositoryKind::Worktree;
        let inside = RepositoryKind::Submodule;
        let mut only_marker = repository("/w/looks", None);
        only_marker.info = None;
        let mut all = vec![
            repository("/a/tree", Some(("/w/main", work))),
            repository("/w/alone", Some(("/elsewhere/big", work))),
            only_marker,
            repository("/w/main", None),
            repository("/w/main/lib", Some(("/w/main", inside))),
            repository("/w/main/lib/deep", Some(("/w/main/lib", inside))),
        ];
        let mut layout = SourceControlLayout::default();
        let expected = [
            "- alone (worktree of big)",
            "- main",
            "  - tree (worktree of main)",
            "  - lib (submodule of main)",
            "    - deep (submodule of lib)",
        ];
        assert_eq!(told(&all, &layout), expected);
        // Without the one they belong to they are among the others.
        layout.hidden.insert(place(&all[3]));
        let expected = [
            "- tree (worktree of main)",
            "- alone (worktree of big)",
            "- lib (submodule of main)",
            "  - deep (submodule of lib)",
        ];
        assert_eq!(told(&all, &layout), expected);
        let refs: Vec<&Repository> = all.iter().collect();
        assert_eq!(hidden_count(&refs, &layout.hidden), 1);
        // Two that say they are inside each other are there all the same.
        all = vec![
            repository("/a", Some(("/b", inside))),
            repository("/b", Some(("/a", inside))),
        ];
        assert_eq!(told(&all, &SourceControlLayout::default()).len(), 2);
    }

    #[test]
    fn changes_are_a_list_or_a_tree_and_the_only_repository_is_no_level() {
        let mut main = repository("/w/main", None);
        let files = ["src/deep/er/x", "a", "src/z", "src-2/b", "src/deep/er/y"];
        main.groups = vec![group("staged", &["a"]), group("changes", &files)];
        let mut layout = SourceControlLayout::default();
        let expected = [
            "main",
            "- staged",
            "  a",
            "- changes",
            "  src/deep/er/x",
            "  a",
            "  src/z",
            "  src-2/b",
            "  src/deep/er/y",
        ];
        assert_eq!(told(std::slice::from_ref(&main), &layout), expected);
        layout.is_tree = true;
        let expected = [
            "main",
            "- staged",
            "  a",
            "- changes",
            "  - src/",
            "    - deep/er/",
            "      x",
            "      y",
            "    z",
            "  - src-2/",
            "    b",
            "  a",
        ];
        assert_eq!(told(std::slice::from_ref(&main), &layout), expected);

        // Closed: a group, and a folder of the other. With another repository they are a
        // level in, and can be closed whole.
        let in_main = |group: &str, path: Option<&str>| ChangesPlace {
            owner: "acme".into(),
            repository: "/w/main".into(),
            group: Some(group.into()),
            path: path.map(Into::into),
        };
        layout.closed.insert(in_main("staged", None));
        layout.closed.insert(in_main("changes", Some("src")));
        let other = repository("/w/other", None);
        let all = [main, other];
        let expected = [
            "- main",
            "  + staged",
            "  - changes",
            "    + src/",
            "    - src-2/",
            "      b",
            "    a",
            "- other",
        ];
        assert_eq!(told(&all, &layout), expected);
        layout.closed.insert(place(&all[0]));
        assert_eq!(told(&all, &layout), ["+ main", "- other"]);
        // On its own it cannot be opened again, so it is.
        assert_eq!(told(&all[..1], &layout)[0], "main");
        assert_eq!(told(&all[..1], &layout).len(), 7);

        // A folder with no change is not kept as closed; a group with none is.
        layout.closed.insert(in_main("changes", Some("gone")));
        layout.closed.insert(in_main("gone", None));
        let refs: Vec<&Repository> = all.iter().collect();
        forget_closed(&refs, &mut layout);
        let kept = [
            place(&all[0]),
            in_main("changes", Some("src")),
            in_main("gone", None),
            in_main("staged", None),
        ];
        assert_eq!(layout.closed, kept.into());
    }

    #[test]
    fn two_providers_in_one_folder_have_each_their_own() {
        let mut main = repository("/w/main", None);
        main.groups = vec![group("changes", &["a"])];
        let mut other = main.clone();
        other.owner = "other".into();
        let mut part = repository("/w/part", Some(("/w/main", RepositoryKind::Submodule)));
        part.owner = "other".into();
        let all = [main, other, part];
        let mut layout = SourceControlLayout::default();
        layout.closed.insert(place(&all[0]));
        let expected = [
            "+ main",
            "- main",
            "  - changes",
            "    a",
            "  - part (submodule of main)",
        ];
        assert_eq!(told(&all, &layout), expected);
        layout.hidden.insert(place(&all[1]));
        assert_eq!(told(&all, &layout)[1], "- part (submodule of main)");
    }
}
