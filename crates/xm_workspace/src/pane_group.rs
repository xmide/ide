//! How the editor area is divided into panes. A pure model: no windows, no pixels.
//!
//! The area is a tree. A leaf is a pane; any other node is a split, which cuts its part of
//! the area in two, side by side or one above the other, and gives each half to a child.
//! Splitting a pane replaces its leaf with a split holding the old pane and the new one, so
//! any arrangement is reached by splitting again and again:
//!
//! ```text
//! +-------+-------+        split (side by side)
//! |       |   B   |        ├── A
//! |   A   +-------+        └── split (stacked)
//! |       |   C   |            ├── B
//! +-------+-------+            └── C
//! ```
//!
//! The group does not hold the panes themselves, only something that names each one (`P`,
//! an id), so it can be tested without any.

/// Where to go from a pane, or on which side of it to put a new one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// How a split cuts its area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// Two halves side by side.
    Horizontal,
    /// Two halves one above the other.
    Vertical,
}

#[derive(Clone, Debug, PartialEq)]
enum Node<P> {
    Pane(P),
    Split {
        axis: Axis,
        /// The share of the area the first child gets, between 0 and 1.
        ratio: f32,
        /// The left or top half.
        first: Box<Node<P>>,
        /// The right or bottom half.
        second: Box<Node<P>>,
    },
}

fn fold<P: Copy, T>(
    node: &Node<P>,
    pane: &mut impl FnMut(P) -> T,
    split: &mut impl FnMut(Axis, f32, T, T) -> T,
) -> T {
    match node {
        Node::Pane(id) => pane(*id),
        Node::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let (first, second) = (fold(first, pane, split), fold(second, pane, split));
            split(*axis, *ratio, first, second)
        }
    }
}

/// A part of the editor area, with the whole area being the square from (0, 0) to (1, 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// The line between the two halves of a split, which the user drags to resize them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Divider {
    /// Which split it belongs to: its number, counting the splits from the root down, each
    /// before its children and the first child's before the second's. It stays the same
    /// until a pane is added or removed.
    pub index: usize,
    pub axis: Axis,
    /// The area of the whole split, both halves.
    pub area: Area,
    /// The share of that area the first half has.
    pub ratio: f32,
}

/// The panes of the editor area and how they are arranged. There is always at least one.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneGroup<P> {
    root: Node<P>,
}

impl<P: Copy + PartialEq> PaneGroup<P> {
    /// A group with a single pane filling the area.
    pub fn new(pane: P) -> Self {
        Self {
            root: Node::Pane(pane),
        }
    }

    /// The panes, left to right and top to bottom within each split.
    pub fn panes(&self) -> Vec<P> {
        self.layout().into_iter().map(|(pane, _)| pane).collect()
    }

    pub fn contains(&self, pane: P) -> bool {
        self.panes().contains(&pane)
    }

    /// Puts `new_pane` next to `pane`, on the given side: the two share, half each, the
    /// space `pane` had. Returns false, changing nothing, if `pane` is not in the group or
    /// `new_pane` already is.
    pub fn split(&mut self, pane: P, side: Direction, new_pane: P) -> bool {
        if self.contains(new_pane) {
            return false;
        }
        let Some(leaf) = find(&mut self.root, pane) else {
            return false;
        };
        let (old, new) = (Box::new(Node::Pane(pane)), Box::new(Node::Pane(new_pane)));
        let (axis, first, second) = match side {
            Direction::Right => (Axis::Horizontal, old, new),
            Direction::Left => (Axis::Horizontal, new, old),
            Direction::Down => (Axis::Vertical, old, new),
            Direction::Up => (Axis::Vertical, new, old),
        };
        *leaf = Node::Split {
            axis,
            ratio: 0.5,
            first,
            second,
        };
        true
    }

    /// Takes `pane` out. The split that held it goes away too, and the pane (or split) that
    /// was its other half takes the whole of its space. Returns false, changing nothing, if
    /// `pane` is not in the group or is the only one left.
    pub fn remove(&mut self, pane: P) -> bool {
        remove(&mut self.root, pane)
    }

    /// Reads the arrangement from the panes up: `pane` says what a pane is, and `split` what
    /// two parts are, given their axis, the share of the first and what each part is. The
    /// splits are told in the order their dividers are numbered in, backwards.
    pub fn fold<T>(
        &self,
        pane: &mut impl FnMut(P) -> T,
        split: &mut impl FnMut(Axis, f32, T, T) -> T,
    ) -> T {
        fold(&self.root, pane, split)
    }

    /// Where each pane is, in the order of [`Self::panes`].
    pub fn layout(&self) -> Vec<(P, Area)> {
        let whole = Area {
            left: 0.0,
            top: 0.0,
            right: 1.0,
            bottom: 1.0,
        };
        let mut placed = Vec::new();
        place(&self.root, whole, &mut placed, &mut Vec::new());
        placed
    }

    /// The pane in the top right corner.
    pub fn top_right(&self) -> Option<P> {
        let corner = |(_, area): &(P, Area)| area.top <= 0.0 && area.right >= 1.0;
        self.layout().into_iter().find(corner).map(|(pane, _)| pane)
    }

    /// One per split, in the order of their [`Divider::index`].
    pub fn dividers(&self) -> Vec<Divider> {
        let whole = Area {
            left: 0.0,
            top: 0.0,
            right: 1.0,
            bottom: 1.0,
        };
        let mut dividers = Vec::new();
        place(&self.root, whole, &mut Vec::new(), &mut dividers);
        dividers
    }

    /// Gives the first half of a split this share of it, kept between 5% and 95% so that
    /// neither half disappears. Returns false if there is no split with that index.
    pub fn set_ratio(&mut self, index: usize, ratio: f32) -> bool {
        fn nth_split<'a, P>(node: &'a mut Node<P>, skip: &mut usize) -> Option<&'a mut f32> {
            let Node::Split {
                ratio,
                first,
                second,
                ..
            } = node
            else {
                return None;
            };
            if *skip == 0 {
                return Some(ratio);
            }
            *skip -= 1;
            nth_split(first, skip).or_else(|| nth_split(second, skip))
        }
        let mut skip = index;
        match nth_split(&mut self.root, &mut skip) {
            Some(current) => {
                *current = ratio.clamp(0.05, 0.95);
                true
            }
            None => false,
        }
    }

    /// The pane touching `pane` on the given side, or `None` if that side is the edge of
    /// the area (or `pane` is not in the group). When several panes touch that side, it is
    /// the one sharing the longest stretch of it; the upper or left one if they tie.
    pub fn neighbour(&self, pane: P, direction: Direction) -> Option<P> {
        let layout = self.layout();
        let (_, from) = layout.iter().find(|(other, _)| *other == pane)?;
        let touching = |a: f32, b: f32| (a - b).abs() < 1e-4;
        let shared = |a: (f32, f32), b: (f32, f32)| a.1.min(b.1) - a.0.max(b.0);
        let mut best: Option<(P, f32)> = None;
        for (other, area) in &layout {
            let (touches, length) = match direction {
                Direction::Right => (
                    touching(area.left, from.right),
                    shared((from.top, from.bottom), (area.top, area.bottom)),
                ),
                Direction::Left => (
                    touching(area.right, from.left),
                    shared((from.top, from.bottom), (area.top, area.bottom)),
                ),
                Direction::Down => (
                    touching(area.top, from.bottom),
                    shared((from.left, from.right), (area.left, area.right)),
                ),
                Direction::Up => (
                    touching(area.bottom, from.top),
                    shared((from.left, from.right), (area.left, area.right)),
                ),
            };
            // Touching only at a corner is not being next to each other.
            let is_better = best.is_none_or(|(_, longest)| length > longest + 1e-4);
            if touches && length > 1e-4 && is_better {
                best = Some((*other, length));
            }
        }
        best.map(|(pane, _)| pane)
    }
}

/// The leaf holding `pane`.
fn find<P: Copy + PartialEq>(node: &mut Node<P>, pane: P) -> Option<&mut Node<P>> {
    match node {
        Node::Pane(other) if *other == pane => Some(node),
        Node::Pane(_) => None,
        Node::Split { first, second, .. } => find(first, pane).or_else(|| find(second, pane)),
    }
}

/// Removes `pane` from under `node`; see [`PaneGroup::remove`]. A leaf cannot remove itself:
/// it is the split above that replaces itself with its other child.
fn remove<P: Copy + PartialEq>(node: &mut Node<P>, pane: P) -> bool {
    let Node::Split { first, second, .. } = node else {
        return false;
    };
    let is = |child: &Node<P>| matches!(child, Node::Pane(other) if *other == pane);
    if is(first) {
        *node = (**second).clone();
        true
    } else if is(second) {
        *node = (**first).clone();
        true
    } else {
        remove(first, pane) || remove(second, pane)
    }
}

/// Walks the tree giving each node its area: panes go to `placed`, splits to `dividers`.
fn place<P: Copy>(
    node: &Node<P>,
    area: Area,
    placed: &mut Vec<(P, Area)>,
    dividers: &mut Vec<Divider>,
) {
    match node {
        Node::Pane(pane) => placed.push((*pane, area)),
        Node::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            dividers.push(Divider {
                index: dividers.len(),
                axis: *axis,
                area,
                ratio: *ratio,
            });
            let (mut first_area, mut second_area) = (area, area);
            match axis {
                Axis::Horizontal => {
                    let cut = area.left + (area.right - area.left) * ratio;
                    (first_area.right, second_area.left) = (cut, cut);
                }
                Axis::Vertical => {
                    let cut = area.top + (area.bottom - area.top) * ratio;
                    (first_area.bottom, second_area.top) = (cut, cut);
                }
            }
            place(first, first_area, placed, dividers);
            place(second, second_area, placed, dividers);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Direction::{Down, Left, Right, Up};
    use super::*;

    /// The group drawn in the module's documentation, with one more pane under A:
    ///
    /// ```text
    /// +-------+-------+
    /// |   a   |   b   |
    /// +-------+-------+
    /// |   d   |   c   |
    /// +-------+-------+
    /// ```
    fn four_panes() -> PaneGroup<char> {
        let mut group = PaneGroup::new('a');
        assert!(group.split('a', Right, 'b'));
        assert!(group.split('b', Down, 'c'));
        assert!(group.split('a', Down, 'd'));
        group
    }

    fn area(left: f32, top: f32, right: f32, bottom: f32) -> Area {
        Area {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn a_new_group_is_one_pane_filling_the_area() {
        let group = PaneGroup::new('a');
        assert_eq!(group.panes(), ['a']);
        assert_eq!(group.layout(), [('a', area(0.0, 0.0, 1.0, 1.0))]);
        for direction in [Left, Right, Up, Down] {
            assert_eq!(group.neighbour('a', direction), None);
        }
    }

    #[test]
    fn one_pane_is_in_the_top_right_corner() {
        let mut group = PaneGroup::new('a');
        assert_eq!(group.top_right(), Some('a'));
        group.split('a', Direction::Right, 'b');
        assert_eq!(group.top_right(), Some('b'));
        group.split('b', Direction::Down, 'c');
        assert_eq!(group.top_right(), Some('b'));
        group.split('b', Direction::Up, 'd');
        assert_eq!(group.top_right(), Some('d'));
    }

    #[test]
    fn splitting_shares_the_space_of_the_pane_that_was_split() {
        let mut group = PaneGroup::new('a');
        assert!(group.split('a', Right, 'b'));
        assert_eq!(
            group.layout(),
            [
                ('a', area(0.0, 0.0, 0.5, 1.0)),
                ('b', area(0.5, 0.0, 1.0, 1.0))
            ]
        );
        // Only b gives up space for c.
        assert!(group.split('b', Down, 'c'));
        assert_eq!(
            group.layout(),
            [
                ('a', area(0.0, 0.0, 0.5, 1.0)),
                ('b', area(0.5, 0.0, 1.0, 0.5)),
                ('c', area(0.5, 0.5, 1.0, 1.0)),
            ]
        );
        // The new pane goes on the side asked for.
        assert!(group.split('a', Left, 'd'));
        assert!(group.split('c', Up, 'e'));
        assert_eq!(group.panes(), ['d', 'a', 'b', 'e', 'c']);

        // A pane that is not there cannot be split, and a pane cannot be there twice.
        let before = group.clone();
        assert!(!group.split('z', Right, 'y'));
        assert!(!group.split('a', Right, 'b'));
        assert!(!group.split('a', Right, 'a'));
        assert_eq!(group, before);
    }

    #[test]
    fn each_split_has_a_divider_that_moves_its_ratio() {
        let mut group = four_panes();
        // The root split, then the left half (a over d), then the right one (b over c).
        let dividers = group.dividers();
        assert_eq!(dividers.len(), 3);
        assert_eq!(
            dividers[0],
            Divider {
                index: 0,
                axis: Axis::Horizontal,
                area: area(0.0, 0.0, 1.0, 1.0),
                ratio: 0.5
            }
        );
        assert_eq!((dividers[1].index, dividers[1].axis), (1, Axis::Vertical));
        assert_eq!(dividers[1].area, area(0.0, 0.0, 0.5, 1.0));
        assert_eq!(dividers[2].area, area(0.5, 0.0, 1.0, 1.0));

        // Moving the right one only resizes b and c.
        assert!(group.set_ratio(2, 0.25));
        let layout = group.layout();
        assert_eq!(layout[0], ('a', area(0.0, 0.0, 0.5, 0.5)));
        assert_eq!(layout[2], ('b', area(0.5, 0.0, 1.0, 0.25)));
        assert_eq!(layout[3], ('c', area(0.5, 0.25, 1.0, 1.0)));
        // Moving the root one resizes everything across.
        assert!(group.set_ratio(0, 0.8));
        assert_eq!(group.layout()[2], ('b', area(0.8, 0.0, 1.0, 0.25)));

        // A half never disappears, and there is no fourth split.
        group.set_ratio(0, 7.0);
        assert_eq!(group.dividers()[0].ratio, 0.95);
        group.set_ratio(0, -1.0);
        assert_eq!(group.dividers()[0].ratio, 0.05);
        assert!(!group.set_ratio(3, 0.5));
        assert!(PaneGroup::new('a').dividers().is_empty());
    }

    #[test]
    fn neighbours_are_the_panes_touching_each_side() {
        let group = four_panes();
        assert_eq!(group.neighbour('a', Right), Some('b'));
        assert_eq!(group.neighbour('a', Down), Some('d'));
        assert_eq!(group.neighbour('a', Left), None);
        assert_eq!(group.neighbour('a', Up), None);
        assert_eq!(group.neighbour('c', Left), Some('d'));
        assert_eq!(group.neighbour('c', Up), Some('b'));
        assert_eq!(group.neighbour('c', Right), None);
        assert_eq!(group.neighbour('c', Down), None);
        // a and c only meet at the centre point, so neither is the other's neighbour (seen
        // above). A pane that is not in the group has none.
        assert_eq!(group.neighbour('z', Right), None);
    }

    #[test]
    fn with_several_panes_on_a_side_the_one_sharing_most_of_it_is_the_neighbour() {
        // a on the left, full height; on the right b over c, and c split again into c over
        // e: b has the top half, c and e a quarter each.
        let mut group = PaneGroup::new('a');
        group.split('a', Right, 'b');
        group.split('b', Down, 'c');
        group.split('c', Down, 'e');
        assert_eq!(group.neighbour('a', Right), Some('b'));
        assert_eq!(group.neighbour('b', Left), Some('a'));
        assert_eq!(group.neighbour('e', Left), Some('a'));
        assert_eq!(group.neighbour('e', Up), Some('c'));

        // Two that share the same length: the upper one.
        let mut group = PaneGroup::new('a');
        group.split('a', Right, 'b');
        group.split('b', Down, 'c');
        assert_eq!(group.neighbour('a', Right), Some('b'));
    }

    #[test]
    fn removing_a_pane_gives_its_space_to_the_other_half_of_its_split() {
        let mut group = four_panes();
        // d goes: a is the whole left half again.
        assert!(group.remove('d'));
        assert_eq!(
            group.layout(),
            [
                ('a', area(0.0, 0.0, 0.5, 1.0)),
                ('b', area(0.5, 0.0, 1.0, 0.5)),
                ('c', area(0.5, 0.5, 1.0, 1.0)),
            ]
        );
        // a goes: its other half was a split, which now fills the area.
        assert!(group.remove('a'));
        assert_eq!(
            group.layout(),
            [
                ('b', area(0.0, 0.0, 1.0, 0.5)),
                ('c', area(0.0, 0.5, 1.0, 1.0))
            ]
        );
        assert!(!group.remove('a'), "it is not there any more");

        // Down to one pane, which cannot be removed.
        assert!(group.remove('b'));
        assert_eq!(group, PaneGroup::new('c'));
        assert!(!group.remove('c'));
        assert_eq!(group.panes(), ['c']);
        // And it can be split again.
        assert!(group.split('c', Left, 'a'));
        assert_eq!(group.panes(), ['a', 'c']);
    }
}
