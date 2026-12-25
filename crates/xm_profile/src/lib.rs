//! What a profiler found: where a program spent its time, or its memory, whatever measured it
//! (decision-92).
//!
//! Every profiler ends in the same thing, stacks of calls with a weight. A [`Builder`] takes
//! them as a plugin says them and keeps no stack: those that start alike are merged as they
//! come, into the tree a flame graph draws. A [`Profile`] is that tree when nothing more
//! comes, with what each function weighs.
//!
//! Which plugin records what, and what the user sees of it, is not here.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::PathBuf;

/// The most calls the tree has: more are refused. A flame graph of so many shows nothing, and
/// they take about a hundred megabytes.
pub const MAX_CALLS: usize = 1_000_000;

/// The most frames a profile is given.
pub const MAX_FRAMES: usize = 1_000_000;

/// What the weights of a profile are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// Time.
    Microseconds,
    /// Memory.
    Bytes,
    /// How often something happened.
    Count,
}

/// A place in a stack, as the profiler says it. Frames of the same name, module and file are
/// the same function, at whichever line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub name: String,
    /// The library or package it is in.
    pub module: Option<String>,
    /// Its source, as an absolute path.
    pub file: Option<PathBuf>,
    /// A line of the function in `file`; the first is 0. Where the function starts, or, from a
    /// profiler that does not say that, a line of it that ran.
    pub line: Option<u32>,
}

/// Why something said of a profile is not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileError {
    /// A stack names a frame that was not given.
    UnknownFrame(u32),
    /// There are more than [`MAX_FRAMES`] or [`MAX_CALLS`].
    TooLarge,
}

impl std::fmt::Display for ProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownFrame(frame) => write!(f, "there is no frame {frame}"),
            Self::TooLarge => write!(f, "the profile is too large"),
        }
    }
}

impl std::error::Error for ProfileError {}

/// One call in the tree: a function, called by its parent, in all the stacks in which the same
/// functions led to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    /// The index in [`Profile::functions`].
    pub function: usize,
    /// The index in [`Profile::calls`] of what called it. `None` for the outermost.
    pub parent: Option<usize>,
    /// What it called, the heaviest first.
    pub children: Vec<usize>,
    /// The weight of the samples that were in it and in nothing it called.
    pub own: u64,
    /// With what it called.
    pub total: u64,
}

/// A function, and what it weighs wherever it was called from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    /// Of the lines its frames said, the first in the file.
    pub frame: Frame,
    /// The weight of the samples that were in it and in nothing it called.
    pub own: u64,
    /// Of the samples it was in at all: once for each, also where it called itself.
    pub total: u64,
}

/// A profile that is being said.
#[derive(Debug)]
pub struct Builder {
    unit: Unit,
    functions: Vec<Function>,
    /// By name, module and file.
    known: HashMap<(String, Option<String>, Option<PathBuf>), usize>,
    /// The function of each frame, in the order in which they were given.
    frames: Vec<usize>,
    calls: Vec<Call>,
    /// The calls by what called them and their function.
    called: HashMap<(Option<usize>, usize), usize>,
}

impl Builder {
    #[must_use]
    pub fn new(unit: Unit) -> Self {
        Self {
            unit,
            functions: Vec::new(),
            known: HashMap::new(),
            frames: Vec::new(),
            calls: Vec::new(),
            called: HashMap::new(),
        }
    }

    /// Adds frames for the stacks to name by their index: that of the first of them, which the
    /// others follow.
    ///
    /// # Errors
    /// [`ProfileError::TooLarge`] if they are too many; none of them is added.
    pub fn add_frames(&mut self, frames: Vec<Frame>) -> Result<u32, ProfileError> {
        let first = self.frames.len();
        if frames.len() > MAX_FRAMES - first {
            return Err(ProfileError::TooLarge);
        }
        for frame in frames {
            let key = (frame.name.clone(), frame.module.clone(), frame.file.clone());
            let function = *self.known.entry(key).or_insert_with(|| {
                self.functions.push(Function {
                    frame: frame.clone(),
                    own: 0,
                    total: 0,
                });
                self.functions.len() - 1
            });
            let line = &mut self.functions[function].frame.line;
            *line = match (*line, frame.line) {
                (Some(known), Some(new)) => Some(known.min(new)),
                (known, new) => known.or(new),
            };
            self.frames.push(function);
        }
        Ok(first as u32)
    }

    /// Adds a sample: the indexes of its frames, the outermost first, and its weight. One
    /// without frames or without weight says nothing and is left out.
    ///
    /// # Errors
    /// [`ProfileError::UnknownFrame`] for a frame that was not given, and
    /// [`ProfileError::TooLarge`] if the tree would have too many calls; the sample is then
    /// not counted.
    pub fn add_sample(&mut self, stack: &[u32], weight: u64) -> Result<(), ProfileError> {
        let unknown = |frame: &&u32| **frame as usize >= self.frames.len();
        if let Some(frame) = stack.iter().find(unknown) {
            return Err(ProfileError::UnknownFrame(*frame));
        }
        if weight == 0 {
            return Ok(());
        }
        let mut last = None;
        for frame in stack {
            let function = self.frames[*frame as usize];
            let call = match self.called.get(&(last, function)) {
                Some(call) => *call,
                // Those added for this stack until here stay, without a weight.
                None if self.calls.len() == MAX_CALLS => return Err(ProfileError::TooLarge),
                None => {
                    let call = self.calls.len();
                    self.calls.push(Call {
                        function,
                        parent: last,
                        children: Vec::new(),
                        own: 0,
                        total: 0,
                    });
                    self.called.insert((last, function), call);
                    call
                }
            };
            last = Some(call);
        }
        if let Some(call) = last {
            let own = &mut self.calls[call].own;
            *own = own.saturating_add(weight);
        }
        Ok(())
    }

    /// The profile: nothing more is added.
    #[must_use]
    pub fn finish(self) -> Profile {
        let Self {
            unit,
            mut functions,
            mut calls,
            ..
        } = self;

        // A call comes after the one that called it, so from the last to the first the total
        // of each is known when it is added to that of its parent.
        let mut roots = Vec::new();
        for at in (0..calls.len()).rev() {
            let call = &mut calls[at];
            call.total = call.total.saturating_add(call.own);
            let (total, parent) = (call.total, call.parent);
            match parent {
                // Left by a stack that was not taken.
                _ if total == 0 => {}
                Some(parent) => {
                    let parent = &mut calls[parent];
                    parent.total = parent.total.saturating_add(total);
                    parent.children.push(at);
                }
                None => roots.push(at),
            }
        }
        let totals: Vec<u64> = calls.iter().map(|call| call.total).collect();
        let heaviest_first = |at: &usize| (Reverse(totals[*at]), *at);
        roots.sort_unstable_by_key(heaviest_first);
        for call in &mut calls {
            call.children.sort_unstable_by_key(heaviest_first);
        }

        // Down each branch and back, to know which functions a call is within.
        let mut within = vec![0_usize; functions.len()];
        let mut steps: Vec<(usize, bool)> = roots.iter().map(|root| (*root, false)).collect();
        while let Some((at, left)) = steps.pop() {
            let call = &calls[at];
            let inside = &mut within[call.function];
            if left {
                *inside -= 1;
                continue;
            }
            let function = &mut functions[call.function];
            function.own = function.own.saturating_add(call.own);
            if *inside == 0 {
                function.total = function.total.saturating_add(call.total);
            }
            *inside += 1;
            steps.push((at, true));
            steps.extend(call.children.iter().map(|child| (*child, false)));
        }

        let of_roots = roots.iter().map(|root| totals[*root]);
        Profile {
            unit,
            total: of_roots.fold(0, u64::saturating_add),
            functions,
            calls,
            roots,
        }
    }
}

/// What a profiler found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    unit: Unit,
    total: u64,
    functions: Vec<Function>,
    calls: Vec<Call>,
    roots: Vec<usize>,
}

impl Profile {
    #[must_use]
    pub fn unit(&self) -> Unit {
        self.unit
    }

    /// The weight of all the samples.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.total
    }

    /// In the order in which they were first said.
    #[must_use]
    pub fn functions(&self) -> &[Function] {
        &self.functions
    }

    /// The tree: each names its parent and its children by their index here. A parent comes
    /// before its children.
    #[must_use]
    pub fn calls(&self) -> &[Call] {
        &self.calls
    }

    /// The outermost calls, the heaviest first.
    #[must_use]
    pub fn roots(&self) -> &[usize] {
        &self.roots
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(name: &str, line: Option<u32>) -> Frame {
        Frame {
            name: name.into(),
            module: None,
            file: Some("/cards/deck.rs".into()),
            line,
        }
    }

    /// The tree, a line for each call: how deep, its function, own and total.
    fn tree(profile: &Profile) -> Vec<String> {
        let mut lines = Vec::new();
        let mut next: Vec<(usize, usize)> = profile.roots.iter().map(|it| (*it, 0)).collect();
        next.reverse();
        while let Some((at, depth)) = next.pop() {
            let call = &profile.calls[at];
            let name = &profile.functions[call.function].frame.name;
            let (own, total) = (call.own, call.total);
            lines.push(format!("{}{name} {own}/{total}", "  ".repeat(depth)));
            next.extend(call.children.iter().rev().map(|it| (*it, depth + 1)));
        }
        lines
    }

    fn weights(profile: &Profile) -> Vec<(&str, u64, u64)> {
        let functions = profile.functions.iter();
        let weight = |it: &'_ Function| (it.own, it.total);
        functions
            .map(|it| (it.frame.name.as_str(), weight(it).0, weight(it).1))
            .collect()
    }

    #[test]
    fn stacks_that_start_alike_are_one_branch_and_the_heaviest_comes_first() {
        let mut builder = Builder::new(Unit::Microseconds);
        let frames = ["main", "deal", "shuffle"].map(|name| frame(name, None));
        assert_eq!(builder.add_frames(frames.into()), Ok(0));
        // More frames go on from there.
        assert_eq!(builder.add_frames(vec![frame("score", None)]), Ok(3));
        for (stack, weight) in [
            (&[0, 1][..], 2),
            (&[0, 1, 2], 3),
            (&[0, 3], 9),
            (&[0, 1, 2], 1),
            (&[3], 4),
            // These say nothing.
            (&[], 7),
            (&[2], 0),
        ] {
            builder.add_sample(stack, weight).unwrap();
        }
        let profile = builder.finish();
        assert_eq!(profile.unit(), Unit::Microseconds);
        assert_eq!(profile.total(), 19);
        let expected = [
            "main 0/15",
            "  score 9/9",
            "  deal 2/6",
            "    shuffle 4/4",
            "score 4/4",
        ];
        assert_eq!(tree(&profile), expected);
        // A function weighs what it does wherever it is called from.
        let expected = [
            ("main", 0, 15),
            ("deal", 2, 6),
            ("shuffle", 4, 4),
            ("score", 13, 13),
        ];
        assert_eq!(weights(&profile), expected);
    }

    #[test]
    fn a_function_that_calls_itself_counts_each_sample_once() {
        let mut builder = Builder::new(Unit::Count);
        let frames = ["sort", "merge"].map(|name| frame(name, None));
        builder.add_frames(frames.into()).unwrap();
        // Straight, and through another one.
        builder.add_sample(&[0, 0, 0], 5).unwrap();
        builder.add_sample(&[0, 1, 0], 2).unwrap();
        builder.add_sample(&[1, 0], 1).unwrap();
        let profile = builder.finish();
        assert_eq!(profile.total(), 8);
        assert_eq!(weights(&profile), [("sort", 8, 8), ("merge", 0, 3)]);
    }

    #[test]
    fn frames_at_several_lines_of_a_function_are_that_function() {
        let mut builder = Builder::new(Unit::Bytes);
        let other_file = Frame {
            file: None,
            ..frame("deal", Some(1))
        };
        let frames = vec![
            frame("deal", None),
            frame("deal", Some(12)),
            frame("deal", Some(7)),
            other_file.clone(),
        ];
        builder.add_frames(frames).unwrap();
        for at in 0..4 {
            builder.add_sample(&[at], 1).unwrap();
        }
        let profile = builder.finish();
        let functions = profile.functions();
        assert_eq!(functions.len(), 2);
        assert_eq!(functions[0].frame, frame("deal", Some(7)));
        assert_eq!((functions[0].own, functions[0].total), (3, 3));
        assert_eq!(functions[1].frame, other_file);
        assert_eq!(profile.calls().len(), 2);
    }

    #[test]
    fn what_cannot_be_is_refused_and_the_rest_stays() {
        let mut builder = Builder::new(Unit::Count);
        builder.add_frames(vec![frame("deal", None)]).unwrap();
        builder.add_sample(&[0], 1).unwrap();
        let unknown = ProfileError::UnknownFrame(1);
        assert_eq!(builder.add_sample(&[0, 1], 1), Err(unknown));

        // As deep as the tree may be large, and no deeper.
        let deep = vec![0; MAX_CALLS + 1];
        assert_eq!(builder.add_sample(&deep, 5), Err(ProfileError::TooLarge));
        builder.add_sample(&deep[1..], 3).unwrap();
        let many = vec![frame("deal", None); MAX_FRAMES];
        assert_eq!(builder.add_frames(many), Err(ProfileError::TooLarge));

        let profile = builder.finish();
        assert_eq!(profile.total(), 4);
        assert_eq!(weights(&profile), [("deal", 4, 4)]);
        assert_eq!(profile.roots().len(), 1);
        // Weights that are too much to add up stay at the most there can be.
        let mut builder = Builder::new(Unit::Count);
        builder.add_frames(vec![frame("deal", None)]).unwrap();
        builder.add_sample(&[0], u64::MAX).unwrap();
        builder.add_sample(&[0, 0], u64::MAX).unwrap();
        assert_eq!(builder.finish().total(), u64::MAX);
    }

    #[test]
    fn a_profile_of_nothing_is_empty() {
        let profile = Builder::new(Unit::Count).finish();
        assert_eq!((profile.total(), profile.roots()), (0, &[][..]));
    }
}
