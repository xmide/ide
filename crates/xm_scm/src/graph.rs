//! The lines between the commits of a history: which lane each commit is in and which lines
//! pass beside it, worked out one commit after the other from the parents of each.

use crate::Commit;

/// A line in a row, by its lane and by the number of its colour. A line has the same colour
/// from where it begins to where it ends, however many commits are on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    pub lane: u16,
    pub color: u16,
}

/// What is drawn beside a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphRow {
    /// Where the commit is.
    pub commit: Line,
    /// Lines from the row above that end at the commit, and lines from it to the row under.
    pub from_above: Box<[Line]>,
    pub to_below: Box<[Line]>,
    /// Lines that only pass.
    pub beside: Box<[Line]>,
}

impl GraphRow {
    /// How many lanes it is wide.
    pub fn width(&self) -> usize {
        let lines = [&self.from_above, &self.to_below, &self.beside];
        let lines = lines.into_iter().flat_map(|it| it.iter());
        let lanes = lines.chain([&self.commit]).map(|it| usize::from(it.lane));
        lanes.max().map_or(0, |last| last + 1)
    }
}

/// The lanes after the last commit that was added.
#[derive(Clone, Debug, Default)]
pub struct Graph {
    lanes: Vec<Option<Lane>>,
    /// How many lines were begun.
    lines: u16,
}

/// A line on its way to a commit that is still to come.
#[derive(Clone, Debug)]
struct Lane {
    to: String,
    color: u16,
}

impl Graph {
    /// What is drawn beside the next commit of the history.
    pub fn add(&mut self, commit: &Commit) -> GraphRow {
        let lines = |lanes: &[Option<Lane>], ends: bool| -> Box<[Line]> {
            let lanes = lanes.iter().enumerate();
            let lanes = lanes.filter_map(|(at, lane)| Some((at, lane.as_ref()?)));
            let lanes = lanes.filter(|(_, lane)| (lane.to == commit.id) == ends);
            lanes.map(|(at, lane)| line(at, lane.color)).collect()
        };
        let from_above = lines(&self.lanes, true);
        let beside = lines(&self.lanes, false);
        for lane in &mut self.lanes {
            lane.take_if(|lane| lane.to == commit.id);
        }

        // It goes on in the first of the lines that lead to it. One that nothing leads to
        // begins a line.
        let place = match from_above.first() {
            Some(first) => *first,
            None => {
                let (lane, color) = (self.free_lane(), self.new_color());
                line(lane, color)
            }
        };
        let mut to_below = Vec::with_capacity(commit.parents.len());
        for (index, parent) in commit.parents.iter().enumerate() {
            let own = usize::from(place.lane);
            let (lane, color) = match self.lane_to(parent) {
                // The line of the commit goes on beside others to the same parent, and joins
                // them there. What was merged into it joins at once.
                Some(there) if index > 0 => there,
                _ if index == 0 => (own, place.color),
                _ => (self.free_lane(), self.new_color()),
            };
            let to = parent.clone();
            self.put(lane, Lane { to, color });
            let new = line(lane, color);
            if !to_below.contains(&new) {
                to_below.push(new);
            }
        }
        while self.lanes.last().is_some_and(Option::is_none) {
            self.lanes.pop();
        }
        GraphRow {
            commit: place,
            from_above,
            to_below: to_below.into(),
            beside,
        }
    }

    fn lane_to(&self, id: &str) -> Option<(usize, u16)> {
        let mut lanes = self.lanes.iter().enumerate();
        lanes.find_map(|(at, lane)| {
            let lane = lane.as_ref().filter(|lane| lane.to == id)?;
            Some((at, lane.color))
        })
    }

    fn free_lane(&self) -> usize {
        let free = self.lanes.iter().position(Option::is_none);
        free.unwrap_or(self.lanes.len())
    }

    fn new_color(&mut self) -> u16 {
        self.lines = self.lines.wrapping_add(1);
        self.lines.wrapping_sub(1)
    }

    fn put(&mut self, at: usize, lane: Lane) {
        if at >= self.lanes.len() {
            self.lanes.resize(at + 1, None);
        }
        self.lanes[at] = Some(lane);
    }
}

fn line(lane: usize, color: u16) -> Line {
    let lane = u16::try_from(lane).unwrap_or(u16::MAX);
    Line { lane, color }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(id: &str, parents: &str) -> Commit {
        Commit {
            id: id.into(),
            short_id: id.into(),
            parents: parents.split_whitespace().map(Into::into).collect(),
            author: String::new(),
            email: String::new(),
            time: 0,
            summary: String::new(),
            body: String::new(),
            names: Vec::new(),
            is_head: false,
            is_unsent: false,
        }
    }

    /// Each row as `lane: lines from above | beside | to below`, a line as its lane and the
    /// letter of its colour.
    fn drawn(history: &[(&str, &str)]) -> Vec<String> {
        let mut graph = Graph::default();
        let one = |it: &Line| format!("{}{}", it.lane, char::from(b'a' + it.color as u8));
        let all = |lines: &[Line]| lines.iter().map(one).collect::<Vec<_>>().join(" ");
        let rows = history.iter().map(|(id, parents)| {
            let row = graph.add(&commit(id, parents));
            let lines = [&row.from_above, &row.beside, &row.to_below].map(|it| all(it));
            format!("{}: {}", one(&row.commit), lines.join(" | "))
        });
        rows.collect()
    }

    #[test]
    fn commits_one_after_the_other_are_in_one_lane() {
        assert_eq!(
            drawn(&[("c", "b"), ("b", "a"), ("a", "")]),
            ["0a:  |  | 0a", "0a: 0a |  | 0a", "0a: 0a |  | "]
        );
    }

    #[test]
    fn a_merge_begins_a_line_that_ends_where_the_branch_began() {
        assert_eq!(
            drawn(&[
                ("merge", "main side"),
                ("side", "root"),
                ("main", "root"),
                ("root", ""),
            ]),
            [
                "0a:  |  | 0a 1b",
                "1b: 1b | 0a | 1b",
                "0a: 0a | 1b | 0a",
                "0a: 0a 1b |  | ",
            ]
        );
    }

    #[test]
    fn a_lane_that_ended_is_used_again_with_another_colour() {
        assert_eq!(
            drawn(&[
                ("tip", "a"),
                ("other", ""),
                ("third", "a"),
                ("a", ""),
                ("alone", ""),
            ]),
            [
                "0a:  |  | 0a",
                "1b:  | 0a | ",
                "1c:  | 0a | 1c",
                "0a: 0a 1c |  | ",
                "0d:  |  | ",
            ]
        );
    }

    #[test]
    fn what_was_merged_joins_a_line_that_goes_there_already() {
        // Two merges of the same commit, one of three parents, and one named twice.
        assert_eq!(
            drawn(&[
                ("two", "one x"),
                ("one", "root x y"),
                ("y", "root root"),
                ("x", "root"),
                ("root", ""),
            ]),
            [
                "0a:  |  | 0a 1b",
                "0a: 0a | 1b | 0a 1b 2c",
                "2c: 2c | 0a 1b | 2c 0a",
                "1b: 1b | 0a 2c | 1b",
                "0a: 0a 1b 2c |  | ",
            ]
        );
    }

    #[test]
    fn a_hundred_thousand_commits_with_many_branches_are_laid_out_fast() {
        // Forty lines of work at a time, each merged and begun again.
        let id = |at: usize| format!("{at:040}");
        let mut graph = Graph::default();
        let start = std::time::Instant::now();
        let mut widest = 0;
        for at in 0..100_000_usize {
            let parents = match at % 40 {
                0 => format!("{} {}", id(at + 40), id(at + 41)),
                _ => id(at + 40),
            };
            widest = widest.max(graph.add(&commit(&id(at), &parents)).width());
        }
        println!("{widest} lanes in {:?}", start.elapsed());
        assert!((40..=42).contains(&widest), "{widest}");
    }
}
