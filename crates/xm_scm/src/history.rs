//! What a provider says of the history of a repository (decision-102): its commits, in pages.

use std::ops::Range;

/// Which commits of a history: those for which all that is given holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryQuery {
    /// Those reached from these names, by [`CommitName::id`]; without any, from all.
    pub names: Vec<String>,
    /// Those that changed this file: from the folder of the repository, with `/`.
    pub file: Option<String>,
    /// Those that changed these lines of the file, as it is in the base of the repository, or at
    /// the head without one.
    pub lines: Option<Range<u32>>,
    /// Those by an author with this in the name or the address.
    pub author: Option<String>,
    /// Those with this in the message, the author or at the start of the id.
    pub text: Option<String>,
}

impl HistoryQuery {
    /// Whether commits may be left out between two that are given, and not only after them: no
    /// lines can be drawn between those.
    pub fn leaves_gaps(&self) -> bool {
        self.file.is_some() || self.author.is_some() || self.text.is_some()
    }
}

/// Commits that follow one another in a history.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryPage {
    /// Never one after one of its parents.
    pub commits: Vec<Commit>,
    /// Where the next page goes on, in the provider's words; `None` at the end.
    pub next: Option<String>,
}

/// A version of all the files of a repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub id: String,
    /// What the user reads for it.
    pub short_id: String,
    /// The first is the one that the others were put into. They may be commits that the query
    /// leaves out.
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    /// In seconds since the start of 1970 in UTC.
    pub time: i64,
    /// The first line of the message, and the rest.
    pub summary: String,
    pub body: String,
    pub names: Vec<CommitName>,
    pub is_head: bool,
    /// The head has it and its upstream does not.
    pub is_unsent: bool,
}

/// A name that points at a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitName {
    pub id: String,
    pub title: String,
    pub kind: NameKind,
    /// The head is on this branch.
    pub is_current: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameKind {
    Branch,
    RemoteBranch,
    Tag,
    Other,
}
