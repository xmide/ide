//! Where the cards of the tree are: the subagents of the chat in columns, as many as there is room
//! for, each card right under the one before it.
//!
//! One that the chat started is at the start of a branch, and all that are under it follow it in
//! its column, each after the one that started it and a step to the right. So no card can be over
//! another, a parent is always over its children, and one that comes moves only what is under it in
//! that column, down. A branch stays in its column, and a new one goes to the end of the shortest,
//! where it moves nothing.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::ops::Range;

/// How many steps to the right there are at most: deeper ones are where the last is.
pub(super) const MOST_LEVELS: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Cell<K> {
    pub key: K,
    /// Which it is of those that were given to be placed.
    pub at: usize,
    pub level: usize,
    /// For each level up to its own, as a bit, whether the line there goes on to one further down.
    pub goes_on: u8,
    /// How many are under it.
    pub under: usize,
}

pub(super) struct Placement<K> {
    /// The cards of each, from the top.
    pub columns: Vec<Vec<Cell<K>>>,
    /// The column of each branch, by the card at its start.
    pub branches: HashMap<K, usize>,
    /// How many have no place as they are not kept.
    pub left_out: usize,
}

impl<K> Default for Placement<K> {
    fn default() -> Self {
        Self {
            columns: Vec::new(),
            branches: HashMap::new(),
            left_out: 0,
        }
    }
}

impl<K> Placement<K> {
    /// The columns from the first that has something to the last: with nothing, the first.
    pub fn used(&self) -> Range<usize> {
        let mut used = (0..self.columns.len()).filter(|it| !self.columns[*it].is_empty());
        let first = used.next().unwrap_or(0);
        first..used.next_back().unwrap_or(first) + 1
    }

    pub fn rows(&self) -> usize {
        self.columns.iter().map(Vec::len).max().unwrap_or(0)
    }
}

/// Places `rows`, each with how many are over it, right after the one it is under or those under
/// that. What is under one that is `folded` has no place. If there are some to be `kept`, nor have
/// others, unless one of those is under them. The branches that are in `before` stay in
/// their columns.
pub(super) fn place<K: Copy + Eq + Hash>(
    rows: &[(K, usize)],
    folded: &HashSet<K>,
    kept: Option<&HashSet<K>>,
    columns: usize,
    before: &HashMap<K, usize>,
) -> Placement<K> {
    let mut cells: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(at, (key, depth))| Cell {
            key: *key,
            at,
            level: (*depth).min(MOST_LEVELS),
            goes_on: 0,
            under: 0,
        })
        .collect();
    // Those that may have more under them, the deepest last.
    let mut open: Vec<usize> = Vec::new();
    for at in 0..=rows.len() {
        let depth = rows.get(at).map_or(0, |it| it.1);
        while let Some(over) = open.pop_if(|it| rows[*it].1 >= depth) {
            cells[over].under = at - over - 1;
        }
        open.push(at);
    }
    if let Some(kept) = kept {
        // The next one that is kept, from the end.
        let mut next = usize::MAX;
        let is_shown = |it: &Cell<K>| {
            if kept.contains(&it.key) {
                next = it.at;
            }
            next <= it.at + it.under
        };
        let shown: Vec<_> = cells.iter().rev().map(is_shown).collect();
        cells.retain(|it| shown[rows.len() - 1 - it.at]);
    }
    let left_out = rows.len() - cells.len();
    let mut next = 0;
    cells.retain(|it| {
        let is_placed = it.at >= next;
        if is_placed && folded.contains(&it.key) {
            next = it.at + it.under + 1;
        }
        is_placed
    });
    let mut placed = Placement {
        columns: vec![Vec::new(); columns.max(1)],
        branches: HashMap::new(),
        left_out,
    };
    let branches = || cells.chunk_by(|_, next| rows[next.at].1 > 0);
    let kept = |it: &[Cell<K>]| before.get(&it[0].key).copied().filter(|it| *it < columns);
    let mut lengths = vec![0; placed.columns.len()];
    for branch in branches() {
        if let Some(column) = kept(branch) {
            lengths[column] += branch.len();
            placed.branches.insert(branch[0].key, column);
        }
    }
    for branch in branches().filter(|it| kept(it).is_none()) {
        let shortest = (0..lengths.len()).min_by_key(|it| lengths[*it]);
        let column = shortest.unwrap_or(0);
        lengths[column] += branch.len();
        placed.branches.insert(branch[0].key, column);
    }
    // One that comes in can be before others: it is there at once, not at the next change.
    for branch in branches() {
        placed.columns[placed.branches[&branch[0].key]].extend(branch);
    }
    for column in &mut placed.columns {
        let mut below = 0_u8;
        for cell in column.iter_mut().rev() {
            let its = 1 << cell.level;
            cell.goes_on = below & (its | (its - 1));
            below = below & (its - 1) | its;
        }
    }
    placed
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    /// With nothing folded.
    fn place(
        rows: &[(u32, usize)],
        columns: usize,
        before: &HashMap<u32, usize>,
    ) -> Placement<u32> {
        super::place(rows, &HashSet::new(), None, columns, before)
    }

    /// The key of each card, by its column and row.
    fn drawn(it: &Placement<u32>) -> Vec<Vec<u32>> {
        let keys = |it: &Vec<Cell<u32>>| it.iter().map(|it| it.key).collect();
        it.columns.iter().map(keys).collect()
    }

    fn cell(it: &Placement<u32>, key: u32) -> Cell<u32> {
        *it.columns
            .iter()
            .flatten()
            .find(|it| it.key == key)
            .unwrap()
    }

    #[test]
    fn who_was_started_is_under_who_started_it_and_the_others_stay() {
        let mut rows = vec![(1, 0), (2, 0), (3, 0), (4, 0)];
        let first = place(&rows, 3, &HashMap::new());
        assert_eq!(drawn(&first), [vec![1, 4], vec![2], vec![3]]);
        assert_eq!((first.used(), first.rows()), (0..3, 2));

        // Two under the second, and one under the first of them: only its column changes.
        rows.splice(2..2, [(5, 1), (6, 2), (7, 1)]);
        let next = place(&rows, 3, &first.branches);
        assert_eq!(drawn(&next), [vec![1, 4], vec![2, 5, 6, 7], vec![3]]);
        assert_eq!(
            [2, 5, 6, 7, 1].map(|it| cell(&next, it).under),
            [3, 1, 0, 0, 0]
        );
        assert_eq!(
            [2, 5, 6, 7, 3].map(|it| cell(&next, it).level),
            [0, 1, 2, 1, 0]
        );

        // A new one moves nobody.
        rows.push((8, 0));
        let next = place(&rows, 3, &next.branches);
        assert_eq!(drawn(&next), [vec![1, 4], vec![2, 5, 6, 7], vec![3, 8]]);
        // From the start the fourth would be elsewhere now: it stays, with nothing over it too.
        rows.retain(|it| it.0 != 1);
        let next = place(&rows, 3, &next.branches);
        assert_eq!(drawn(&next), [vec![4], vec![2, 5, 6, 7], vec![3, 8]]);

        // With less room all are placed anew where there is none for them.
        let next = place(&rows, 1, &next.branches);
        assert_eq!(drawn(&next), [[2, 5, 6, 7, 3, 4, 8]]);
        assert_eq!(drawn(&place(&rows, 0, &HashMap::new())).len(), 1);
        assert_eq!(place(&[], 3, &HashMap::new()).used(), 0..1);
        // Those that are left in the middle are all there is.
        let left = place(&[(2, 0)], 3, &HashMap::from([(1, 0), (2, 1), (3, 2)]));
        assert_eq!(left.used(), 1..2);
    }

    #[test]
    fn a_line_goes_on_to_the_last_that_it_is_for() {
        let rows = [(1, 0), (2, 1), (3, 2), (4, 2), (5, 1), (6, 2), (7, 0)];
        let placed = place(&rows, 1, &HashMap::new());
        let lines = placed.columns[0].iter().map(|it| it.goes_on);
        let expected = [0b1, 0b11, 0b111, 0b11, 0b1, 0b1, 0];
        assert_eq!(lines.collect::<Vec<_>>(), expected);
        // However deep.
        let rows: Vec<_> = (0..1000).map(|it| (it, it as usize)).collect();
        let placed = place(&rows, 4, &HashMap::new());
        assert_eq!(cell(&placed, 999).level, MOST_LEVELS);
        assert_eq!([0, 998].map(|it| cell(&placed, it).under), [999, 1]);
    }

    /// Many trees that grow, with one that goes now and then.
    #[test]
    fn whatever_comes_all_are_placed_once_and_only_what_is_under_it_moves() {
        let mut random = 7_u64;
        let mut below = |most: usize| {
            random = random
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (random >> 33) as usize % most
        };
        let mut rows: Vec<(u32, usize)> = Vec::new();
        let mut before = Placement::default();
        for key in 0..600 {
            let changed = match rows.len() {
                len if len > 0 && below(10) == 0 => {
                    let at = below(len);
                    // With those under it.
                    let depth = rows[at].1;
                    let rest = rows[at + 1..].iter().take_while(|it| it.1 > depth).count();
                    rows.drain(at..=at + rest).next().unwrap().0
                }
                len if len > 0 && below(3) > 0 => {
                    let at = below(len);
                    let depth = rows[at].1;
                    let rest = rows[at + 1..].iter().take_while(|it| it.1 > depth).count();
                    rows.insert(at + rest + 1, (key, depth + 1));
                    key
                }
                _ => {
                    rows.push((key, 0));
                    key
                }
            };
            let placed = place(&rows, 4, &before.branches);
            let keys: Vec<_> = placed.columns.iter().flatten().map(|it| it.key).collect();
            assert_eq!(keys.len(), rows.len());
            assert_eq!(keys.iter().collect::<HashSet<_>>().len(), rows.len());
            // One column at most is another, and there all that is over what changed is as it was.
            let (old, new) = (drawn(&before), drawn(&placed));
            let others = old.iter().zip(&new).filter(|(old, new)| old != new);
            for (count, (old, new)) in others.enumerate() {
                assert_eq!(count, 0);
                let place = |it: &[u32]| it.iter().position(|it| *it == changed);
                let at = place(old).or(place(new)).unwrap();
                assert_eq!(old[..at], new[..at]);
            }
            before = placed;
        }
    }

    #[test]
    fn what_is_under_a_folded_one_has_no_place_and_is_counted() {
        let rows = [(1, 0), (2, 1), (3, 2), (4, 2), (5, 1), (6, 0), (7, 1)];
        let folded = |keys: &[u32]| {
            let keys = keys.iter().copied().collect();
            super::place(&rows, &keys, None, 1, &HashMap::new())
        };
        let placed = folded(&[2]);
        assert_eq!(drawn(&placed), [[1, 2, 5, 6, 7]]);
        // Each is known by where it is among all, and the line goes on to what is after it.
        let two = cell(&placed, 2);
        assert_eq!((two.at, two.under, two.goes_on), (1, 2, 0b11));
        assert_eq!((cell(&placed, 5).at, cell(&placed, 1).under), (4, 4));
        // One that is folded in another, one with nothing under it, and all.
        assert_eq!(drawn(&folded(&[1, 2, 7])), [[1, 6, 7]]);
        assert_eq!(drawn(&folded(&[1, 6])), [[1, 6]]);
    }

    #[test]
    fn those_that_are_kept_have_a_place_with_all_over_them() {
        let rows = [(1, 0), (2, 1), (3, 2), (4, 2), (5, 1), (6, 0), (7, 1)];
        let kept = |keys: &[u32], folded: &[u32]| {
            let [keys, folded] = [keys, folded].map(|it| it.iter().copied().collect());
            let placed = super::place(&rows, &folded, Some(&keys), 1, &HashMap::new());
            (drawn(&placed).concat(), placed.left_out)
        };
        assert_eq!(kept(&[4], &[]), (vec![1, 2, 4], 4));
        assert_eq!(kept(&[2, 6], &[]), (vec![1, 2, 6], 4));
        assert_eq!(kept(&[], &[]), (vec![], 7));
        // What is folded is not left out.
        assert_eq!(kept(&[3, 7], &[1]), (vec![1, 6, 7], 2));
    }

    #[test]
    fn one_that_comes_in_is_at_once_where_it_stays() {
        let rows = [(1, 0), (2, 0), (3, 0), (4, 0)];
        let kept = |keys: &[u32], before: &Placement<u32>| {
            let keys = keys.iter().copied().collect();
            super::place(&rows, &HashSet::new(), Some(&keys), 2, &before.branches)
        };
        let two = kept(&[3, 4], &Placement::default());
        assert_eq!(drawn(&two), [[3], [4]]);
        let three = kept(&[1, 3, 4], &two);
        assert_eq!(drawn(&three), [vec![1, 3], vec![4]]);
        assert_eq!(drawn(&kept(&[1, 3, 4], &three)), drawn(&three));
    }
}
