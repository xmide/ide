//! The current tree of a view, and the rules it always satisfies.

use std::{collections::HashMap, fmt};

use crate::{Node, NodeId, Patch, Tree};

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
}

impl UiTree {
    /// # Errors
    /// If the tree is malformed. Nodes not reachable from the root are dropped, not refused.
    pub fn new(tree: Tree) -> Result<Self, TreeError> {
        let mut draft = Draft::from_tree(tree)?;
        draft.finish()?;
        Ok(Self {
            root: draft.root,
            nodes: draft.nodes,
        })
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
        for patch in patches {
            match patch {
                Patch::SetTree(tree) => draft = Draft::from_tree(tree)?,
                Patch::SetNode(node) => {
                    draft.nodes.insert(node.id, node);
                }
                Patch::RemoveNode(id) => draft.remove_subtree(id)?,
            }
        }
        draft.finish()?;
        self.root = draft.root;
        self.nodes = draft.nodes;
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
}
