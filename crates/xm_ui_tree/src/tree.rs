//! The current tree of a view, and the rules it always satisfies.

use std::collections::{BTreeMap, HashMap};
use std::{fmt, ops::Range};

use crate::{Node, NodeId, NodeKind, Patch, Tree};

/// Why a tree or a batch of patches was refused. Nothing was changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeError {
    /// Two nodes of a `set-tree` have the same id.
    DuplicateNode(NodeId),
    /// The root is not among the nodes.
    MissingRoot(NodeId),
    /// A node lists a child that does not exist.
    MissingChild { parent: NodeId, child: NodeId },
    /// A node that is not a container has children.
    ChildrenOnLeaf(NodeId),
    /// A node is the child of two nodes, or twice of the same one.
    SeveralParents(NodeId),
    /// A node is below itself.
    Cycle(NodeId),
    /// A `remove-node` names a node that does not exist.
    UnknownNode(NodeId),
    /// A `set-rows` names a node that is not a table.
    NotATable(NodeId),
    /// A `set-rows` gives a row the table does not have.
    RowOutOfRange {
        node: NodeId,
        row: u64,
        row_count: u64,
    },
}

impl fmt::Display for TreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateNode(id) => write!(f, "node {id} is given twice"),
            Self::MissingRoot(id) => write!(f, "the root, node {id}, does not exist"),
            Self::MissingChild { parent, child } => {
                write!(
                    f,
                    "node {parent} has a child that does not exist, node {child}"
                )
            }
            Self::ChildrenOnLeaf(id) => {
                write!(f, "node {id} has children but is not a column, row or list")
            }
            Self::SeveralParents(id) => write!(f, "node {id} has more than one parent"),
            Self::Cycle(id) => write!(f, "node {id} is below itself"),
            Self::UnknownNode(id) => write!(f, "node {id} cannot be removed: it does not exist"),
            Self::NotATable(id) => write!(f, "node {id} is given rows but is not a table"),
            Self::RowOutOfRange {
                node,
                row,
                row_count,
            } => write!(f, "node {node} is given row {row} but has {row_count} rows"),
        }
    }
}

impl std::error::Error for TreeError {}

/// The tree a view shows now. Always well formed: the root exists, every child exists and has
/// one parent, only containers have children, and every node is reachable from the root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiTree {
    root: NodeId,
    nodes: HashMap<NodeId, Node>,
    /// The rows each table node was given so far. Not part of the nodes: there can be many,
    /// and they stay when the node is set again with the same version.
    rows: HashMap<NodeId, TableRows>,
}

/// The rows a table was given, for one version of its data.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableRows {
    version: u64,
    rows: BTreeMap<u64, Vec<String>>,
}

impl TableRows {
    /// The cells of a row, if it was given.
    #[must_use]
    pub fn row(&self, row: u64) -> Option<&[String]> {
        self.rows.get(&row).map(Vec::as_slice)
    }

    /// How many rows are held.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The part of `range` from its first row that is not held to its last: what to ask
    /// for to have the whole range. `None` if every row of it is held.
    #[must_use]
    pub fn missing(&self, range: Range<u64>) -> Option<Range<u64>> {
        let missing = |row: &u64| !self.rows.contains_key(row);
        let first = range.clone().find(missing)?;
        let last = range.rev().find(missing)?;
        Some(first..last + 1)
    }

    /// Forgets the rows outside `keep`: they are asked for again when they are needed.
    pub fn forget_outside(&mut self, keep: Range<u64>) {
        self.rows.retain(|row, _| keep.contains(row));
    }
}

impl UiTree {
    /// # Errors
    /// If the tree is malformed. Nodes not reachable from the root are dropped, not refused.
    pub fn new(tree: Tree) -> Result<Self, TreeError> {
        let mut draft = Draft::from_tree(tree)?;
        draft.finish()?;
        let mut tree = Self {
            root: draft.root,
            nodes: draft.nodes,
            rows: HashMap::new(),
        };
        tree.give_rows(Vec::new());
        Ok(tree)
    }

    /// The rows a table node was given so far. `None` for a node that is not a table.
    #[must_use]
    pub fn rows(&self, id: NodeId) -> Option<&TableRows> {
        self.rows.get(&id)
    }

    /// [`UiTree::rows`], to forget the rows that are far from what is shown.
    pub fn rows_mut(&mut self, id: NodeId) -> Option<&mut TableRows> {
        self.rows.get_mut(&id)
    }

    /// The cells of a row of a table node, if it was given.
    #[must_use]
    pub fn row(&self, id: NodeId, row: u64) -> Option<&[String]> {
        self.rows.get(&id)?.row(row)
    }

    /// Brings the rows in line with the nodes as they are now, then stores `pages`, which
    /// were checked against these nodes: every table has its rows, of its version and
    /// within its count, and nothing else has any.
    fn give_rows(&mut self, pages: Vec<(NodeId, u64, Vec<Vec<String>>)>) {
        let nodes = &self.nodes;
        self.rows.retain(|id, _| {
            let node = nodes.get(id);
            node.is_some_and(|node| matches!(node.kind, NodeKind::Table(_)))
        });
        for node in self.nodes.values() {
            let NodeKind::Table(table) = &node.kind else {
                continue;
            };
            let held = self.rows.entry(node.id).or_default();
            if held.version != table.version {
                held.rows.clear();
                held.version = table.version;
            }
            let _past_the_end = held.rows.split_off(&table.row_count);
        }
        for (node, first, rows) in pages {
            let held = self.rows.entry(node).or_default();
            held.rows.extend((first..).zip(rows));
        }
    }

    #[must_use]
    pub fn root(&self) -> &Node {
        &self.nodes[&self.root]
    }

    #[must_use]
    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(&id)
    }

    /// The children of a node, in display order. None for an unknown node or a leaf.
    pub fn children(&self, id: NodeId) -> impl Iterator<Item = &Node> {
        let ids = self.nodes.get(&id).map_or(&[][..], |node| &node.children);
        ids.iter().map(|child| &self.nodes[child])
    }

    /// Every node, in no particular order.
    pub fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.nodes.values()
    }

    /// How many nodes the tree has.
    #[must_use]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Never true: a tree has at least its root.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Applies a batch of patches, in order. The tree only has to be well formed once the
    /// whole batch is applied; nodes left unreachable from the root are then dropped.
    ///
    /// # Errors
    /// If the result would be malformed. The tree is then left exactly as it was.
    pub fn apply(&mut self, patches: impl IntoIterator<Item = Patch>) -> Result<(), TreeError> {
        let mut draft = Draft {
            root: self.root,
            nodes: self.nodes.clone(),
        };
        let mut pages = Vec::new();
        for patch in patches {
            match patch {
                Patch::SetTree(tree) => draft = Draft::from_tree(tree)?,
                Patch::SetNode(node) => {
                    draft.nodes.insert(node.id, node);
                }
                Patch::RemoveNode(id) => draft.remove_subtree(id)?,
                Patch::SetRows { node, first, rows } => pages.push((node, first, rows)),
            }
        }
        draft.finish()?;
        // The rows are for the tables as the batch leaves them.
        for (node, first, rows) in &pages {
            let kind = draft.nodes.get(node).map(|node| &node.kind);
            let Some(NodeKind::Table(table)) = kind else {
                return Err(TreeError::NotATable(*node));
            };
            let end = first.saturating_add(rows.len() as u64);
            if end > table.row_count {
                let (node, row_count) = (*node, table.row_count);
                let row = (*first).max(row_count);
                return Err(TreeError::RowOutOfRange {
                    node,
                    row,
                    row_count,
                });
            }
        }
        self.root = draft.root;
        self.nodes = draft.nodes;
        self.give_rows(pages);
        Ok(())
    }
}

/// A tree being put together: not checked yet.
struct Draft {
    root: NodeId,
    nodes: HashMap<NodeId, Node>,
}

impl Draft {
    fn from_tree(tree: Tree) -> Result<Self, TreeError> {
        let mut nodes = HashMap::with_capacity(tree.nodes.len());
        for node in tree.nodes {
            let id = node.id;
            if nodes.insert(id, node).is_some() {
                return Err(TreeError::DuplicateNode(id));
            }
        }
        Ok(Self {
            root: tree.root,
            nodes,
        })
    }

    /// Removes a node and what is below it now. Children that do not exist (yet, or any
    /// more) are skipped: the final check is what judges the tree.
    fn remove_subtree(&mut self, id: NodeId) -> Result<(), TreeError> {
        let node = self.nodes.remove(&id).ok_or(TreeError::UnknownNode(id))?;
        let mut pending = node.children;
        while let Some(id) = pending.pop() {
            if let Some(node) = self.nodes.remove(&id) {
                pending.extend(node.children);
            }
        }
        Ok(())
    }

    /// Checks every rule from the root down and drops the nodes that walk did not reach.
    fn finish(&mut self) -> Result<(), TreeError> {
        if !self.nodes.contains_key(&self.root) {
            return Err(TreeError::MissingRoot(self.root));
        }
        // Each node is `false` while the walk is below it and `true` once it is done with it.
        let mut done: HashMap<NodeId, bool> = HashMap::with_capacity(self.nodes.len());
        // The nodes the walk is below, each with how many of its children were visited.
        let mut path: Vec<(NodeId, usize)> = vec![(self.root, 0)];
        done.insert(self.root, false);
        while let Some((id, visited)) = path.last_mut() {
            let node = &self.nodes[id];
            if !node.kind.is_container() && !node.children.is_empty() {
                return Err(TreeError::ChildrenOnLeaf(node.id));
            }
            let Some(&child) = node.children.get(*visited) else {
                done.insert(node.id, true);
                path.pop();
                continue;
            };
            *visited += 1;
            if !self.nodes.contains_key(&child) {
                let parent = node.id;
                return Err(TreeError::MissingChild { parent, child });
            }
            match done.insert(child, false) {
                None => path.push((child, 0)),
                Some(false) => return Err(TreeError::Cycle(child)),
                Some(true) => return Err(TreeError::SeveralParents(child)),
            }
        }
        self.nodes.retain(|id, _| done.contains_key(id));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NodeKind, TextInput};

    fn node(id: NodeId, kind: NodeKind, children: &[NodeId]) -> Node {
        Node {
            id,
            kind,
            children: children.to_vec(),
        }
    }

    fn text(id: NodeId, text: &str) -> Node {
        node(id, NodeKind::Text(text.into()), &[])
    }

    /// A column (1) with a text input (2), a button (3) and a list (4) of two texts (5, 6).
    fn sample() -> Tree {
        let input = TextInput {
            value: String::new(),
            placeholder: Some("Name".into()),
        };
        Tree {
            root: 1,
            nodes: vec![
                node(1, NodeKind::Column, &[2, 3, 4]),
                node(2, NodeKind::TextInput(input), &[]),
                node(3, NodeKind::Button("Greet".into()), &[]),
                node(4, NodeKind::List, &[5, 6]),
                text(5, "one"),
                text(6, "two"),
            ],
        }
    }

    fn ids<'a>(nodes: impl Iterator<Item = &'a Node>) -> Vec<NodeId> {
        nodes.map(|node| node.id).collect()
    }

    /// The batch is refused with `error` and the tree is as it was.
    fn refused(patches: Vec<Patch>, error: TreeError) {
        let mut tree = UiTree::new(sample()).unwrap();
        let before = tree.clone();
        assert_eq!(tree.apply(patches), Err(error));
        assert_eq!(tree, before);
    }

    #[test]
    fn a_tree_answers_for_its_root_nodes_and_children() {
        let tree = UiTree::new(sample()).unwrap();
        assert_eq!(tree.root().id, 1);
        assert_eq!(tree.len(), 6);
        assert_eq!(ids(tree.children(1)), [2, 3, 4]);
        assert_eq!(ids(tree.children(4)), [5, 6]);
        assert!(ids(tree.children(3)).is_empty());
        assert!(ids(tree.children(99)).is_empty());
        assert_eq!(tree.node(6), Some(&text(6, "two")));
        assert_eq!(tree.node(99), None);
    }

    #[test]
    fn a_malformed_tree_is_refused() {
        let with = |change: fn(&mut Tree)| {
            let mut tree = sample();
            change(&mut tree);
            UiTree::new(tree).unwrap_err()
        };
        assert_eq!(with(|tree| tree.root = 9), TreeError::MissingRoot(9));
        assert_eq!(
            with(|tree| tree.nodes.push(text(5, "again"))),
            TreeError::DuplicateNode(5)
        );
        assert_eq!(
            with(|tree| tree.nodes[3].children.push(7)),
            TreeError::MissingChild {
                parent: 4,
                child: 7
            }
        );
        assert_eq!(
            with(|tree| tree.nodes[2].children.push(5)),
            TreeError::ChildrenOnLeaf(3)
        );
        assert_eq!(
            with(|tree| tree.nodes[0].children.push(5)),
            TreeError::SeveralParents(5)
        );
        assert_eq!(
            with(|tree| tree.nodes[3].children.push(5)),
            TreeError::SeveralParents(5)
        );
        assert_eq!(
            with(|tree| tree.nodes[3].children.push(1)),
            TreeError::Cycle(1)
        );
        assert_eq!(
            with(|tree| tree.nodes[3].children.push(4)),
            TreeError::Cycle(4)
        );

        // A node nothing points to is not an error: it is dropped.
        let mut tree = sample();
        tree.nodes.push(text(7, "stray"));
        assert_eq!(UiTree::new(tree).unwrap(), UiTree::new(sample()).unwrap());
    }

    #[test]
    fn set_node_adds_and_replaces() {
        let mut tree = UiTree::new(sample()).unwrap();
        // Replace a leaf; add an item to the list, child first or parent first.
        tree.apply([Patch::SetNode(text(5, "uno"))]).unwrap();
        tree.apply([
            Patch::SetNode(node(4, NodeKind::List, &[5, 6, 7])),
            Patch::SetNode(text(7, "three")),
        ])
        .unwrap();
        assert_eq!(tree.node(5), Some(&text(5, "uno")));
        assert_eq!(ids(tree.children(4)), [5, 6, 7]);

        // A node taken out of its parent's children is dropped with what is below it.
        tree.apply([Patch::SetNode(node(1, NodeKind::Column, &[2, 3]))])
            .unwrap();
        assert_eq!(tree.len(), 3);
        assert_eq!(tree.node(4), None);
        assert_eq!(tree.node(6), None);
    }

    #[test]
    fn remove_node_takes_the_subtree() {
        let mut tree = UiTree::new(sample()).unwrap();
        tree.apply([
            Patch::RemoveNode(4),
            Patch::SetNode(node(1, NodeKind::Column, &[2, 3])),
        ])
        .unwrap();
        assert_eq!(ids(tree.children(1)), [2, 3]);
        assert_eq!(tree.len(), 3);

        // Moving a node: out of one parent and into another within a batch.
        let mut tree = UiTree::new(sample()).unwrap();
        tree.apply([
            Patch::SetNode(node(4, NodeKind::List, &[6])),
            Patch::SetNode(node(1, NodeKind::Column, &[5, 2, 3, 4])),
        ])
        .unwrap();
        assert_eq!(ids(tree.children(1)), [5, 2, 3, 4]);
        assert_eq!(ids(tree.children(4)), [6]);
    }

    #[test]
    fn set_tree_replaces_everything() {
        let mut tree = UiTree::new(sample()).unwrap();
        let other = Tree {
            root: 10,
            nodes: vec![node(10, NodeKind::Row, &[11]), text(11, "new")],
        };
        tree.apply([Patch::SetTree(other), Patch::SetNode(text(11, "newer"))])
            .unwrap();
        assert_eq!(tree.root().id, 10);
        assert_eq!(tree.len(), 2);
        assert_eq!(tree.node(11), Some(&text(11, "newer")));
        assert_eq!(tree.node(1), None);
    }

    #[test]
    fn a_refused_batch_changes_nothing() {
        // Still referenced by its parent.
        refused(
            vec![Patch::RemoveNode(5)],
            TreeError::MissingChild {
                parent: 4,
                child: 5,
            },
        );
        refused(vec![Patch::RemoveNode(99)], TreeError::UnknownNode(99));
        refused(vec![Patch::RemoveNode(1)], TreeError::MissingRoot(1));
        // The first patch alone is fine; the second makes the batch wrong.
        refused(
            vec![
                Patch::SetNode(text(5, "changed")),
                Patch::SetNode(node(3, NodeKind::Button("Greet".into()), &[6])),
            ],
            TreeError::ChildrenOnLeaf(3),
        );
        refused(
            vec![Patch::SetNode(node(1, NodeKind::Column, &[2, 3, 4, 6]))],
            TreeError::SeveralParents(6),
        );
        refused(
            vec![Patch::SetNode(node(4, NodeKind::List, &[5, 6, 1]))],
            TreeError::Cycle(1),
        );
        let duplicate = Tree {
            root: 1,
            nodes: vec![text(1, "a"), text(1, "b")],
        };
        refused(vec![Patch::SetTree(duplicate)], TreeError::DuplicateNode(1));
    }

    /// A column (1) with a text (2) and a table (3) of `row_count` rows of `version`.
    fn with_table(row_count: u64, version: u64) -> Tree {
        let table = crate::Table {
            columns: vec![crate::TableColumn::default(); 2],
            row_count,
            header: true,
            version,
            ..Default::default()
        };
        Tree {
            root: 1,
            nodes: vec![
                node(1, NodeKind::Column, &[2, 3]),
                text(2, "Results"),
                node(3, NodeKind::Table(table), &[]),
            ],
        }
    }

    fn rows(node: NodeId, first: u64, count: u64) -> Patch {
        let row = |row: u64| vec![row.to_string(), format!("row {row}")];
        Patch::SetRows {
            node,
            first,
            rows: (first..first + count).map(row).collect(),
        }
    }

    #[test]
    fn a_table_keeps_the_rows_it_is_given_while_its_version_stays() {
        let mut tree = UiTree::new(with_table(1_000_000, 1)).unwrap();
        let held = |tree: &UiTree| tree.rows(3).unwrap().len();
        assert_eq!((held(&tree), tree.rows(2)), (0, None));

        // Pages arrive in any order, and say what is still missing of a range.
        tree.apply([rows(3, 100, 50), rows(3, 999_990, 10)])
            .unwrap();
        assert_eq!(held(&tree), 60);
        assert_eq!(tree.row(3, 120).unwrap(), ["120", "row 120"]);
        assert_eq!(tree.row(3, 150), None);
        let missing = |tree: &UiTree, range| tree.rows(3).unwrap().missing(range);
        assert_eq!(missing(&tree, 110..140), None);
        assert_eq!(missing(&tree, 90..160), Some(90..160));
        assert_eq!(missing(&tree, 120..160), Some(150..160));

        // The node set again with the same version keeps them, also in a whole new tree;
        // fewer rows drop those past the end.
        tree.apply([Patch::SetTree(with_table(999_995, 1))])
            .unwrap();
        assert_eq!(held(&tree), 55);
        // Another version: the data changed, so every row goes, but those of the batch.
        let table = with_table(999_995, 2).nodes.remove(2);
        tree.apply([rows(3, 0, 5), Patch::SetNode(table)]).unwrap();
        assert_eq!(held(&tree), 5);

        // Rows far from what is shown can be forgotten; a table that goes takes its rows.
        tree.rows_mut(3).unwrap().forget_outside(2..4);
        assert_eq!(
            (held(&tree), tree.row(3, 1), tree.row(3, 4)),
            (2, None, None)
        );
        tree.apply([Patch::SetNode(text(3, "No results"))]).unwrap();
        assert_eq!(tree.rows(3), None);
    }

    #[test]
    fn rows_for_what_is_not_a_table_or_past_its_end_are_refused() {
        let mut tree = UiTree::new(with_table(10, 1)).unwrap();
        tree.apply([rows(3, 0, 2)]).unwrap();
        let before = tree.clone();

        assert_eq!(tree.apply([rows(2, 0, 1)]), Err(TreeError::NotATable(2)));
        assert_eq!(tree.apply([rows(9, 0, 1)]), Err(TreeError::NotATable(9)));
        // The error names the first row the table does not have.
        let past_the_end = |row| TreeError::RowOutOfRange {
            node: 3,
            row,
            row_count: 10,
        };
        assert_eq!(tree.apply([rows(3, 8, 3)]), Err(past_the_end(10)));
        assert_eq!(tree.apply([rows(3, 12, 1)]), Err(past_the_end(12)));
        // Refused with the rest of its batch: nothing changed.
        let batch = [Patch::SetNode(text(2, "Changed")), rows(3, 9, 2)];
        assert!(tree.apply(batch).is_err());
        assert_eq!(tree, before);
        tree.apply([rows(3, 8, 2)]).unwrap();
        assert_eq!(tree.rows(3).unwrap().len(), 4);
    }
}
