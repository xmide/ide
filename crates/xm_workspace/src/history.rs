//! The history of a repository as far as it was read from its provider (decision-102): from the
//! last commit on, a page at a time, and again from there when the provider says that it is
//! another.

use gpui::{App, Context, EventEmitter, Subscription, Task};
use xm_scm::{Commit, CommitName, HistoryPage, HistoryQuery, RepositoryId};

use crate::asked::ask_provider;
use crate::{SourceControl, SourceControlRequest};

/// How many commits are asked for at once: several screens of them.
const PAGE: u32 = 500;

/// And how many at most at once when it is read again.
const MOST: usize = 20_000;

/// Names what was asked, one time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryRequest(pub u64);

/// Names what was asked, one time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NamesRequest(pub u64);

/// The commits of a repository that a query is for, as many as were read.
pub struct History {
    repository: RepositoryId,
    query: HistoryQuery,
    commits: Vec<Commit>,
    /// Those that take their place, while they do not reach as far as the ones that are used.
    fresh: Option<Vec<Commit>>,
    next: Next,
    /// What the provider called the history when it was last read from the top.
    read_of: Option<String>,
    error: Option<String>,
    /// How many of the first commits have one that is in view or is chosen.
    used: usize,
    /// The commits are still those of the query before.
    is_of_before: bool,
    /// The file that they are the history of.
    file: Option<String>,
    reading: Option<Task<()>>,
    _changes: Subscription,
}

/// Where to read on.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Next {
    /// From the first commit. Those that are here are of before, until others come.
    Top,
    After(String),
    End,
}

/// What a [`History`] tells whoever shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryEvent {
    /// There are more commits after those there were, or the end was found.
    Grew,
    /// All of them are others.
    Replaced,
    Failed,
}

impl EventEmitter<HistoryEvent> for History {}

impl History {
    /// Begins to read the history of an open repository.
    pub fn new(repository: RepositoryId, query: HistoryQuery, cx: &mut Context<Self>) -> Self {
        let mut history = Self {
            repository,
            query,
            commits: Vec::new(),
            fresh: None,
            next: Next::Top,
            read_of: None,
            error: None,
            used: 0,
            is_of_before: false,
            file: None,
            reading: None,
            _changes: cx.observe_global::<SourceControl>(Self::follow),
        };
        history.read_more(cx);
        history
    }

    pub fn repository(&self) -> RepositoryId {
        self.repository
    }

    /// The repository has this number now, for being closed and opened again.
    pub fn set_repository(&mut self, repository: RepositoryId, cx: &mut Context<Self>) {
        if repository != self.repository {
            (self.repository, self.read_of) = (repository, None);
            self.read_again(cx);
        }
    }

    /// The commits up to `end` are in view: more are read if fewer than `ahead` follow them.
    /// The first `used` stay until others as far down take their place.
    pub fn look_at(&mut self, end: usize, ahead: usize, used: usize, cx: &mut Context<Self>) {
        // How far down the ones of another query were looked at says nothing of these.
        self.used = if self.is_of_before { 0 } else { used.max(end) };
        if end + ahead >= self.commits.len() && self.error.is_none() {
            self.read_more(cx);
        }
    }

    pub fn commits(&self) -> &[Commit] {
        &self.commits
    }

    pub fn query(&self) -> &HistoryQuery {
        &self.query
    }

    /// The file that [`Self::commits`] are the history of, if they are that of one. The query may
    /// be for another already.
    pub fn file(&self) -> Option<&str> {
        self.file.as_deref()
    }

    /// Why the last page could not be read.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether the last commit is here.
    pub fn is_whole(&self) -> bool {
        self.next == Next::End
    }

    pub fn is_reading(&self) -> bool {
        self.reading.is_some()
    }

    /// Shows another part of the history, from the top.
    pub fn set_query(&mut self, query: HistoryQuery, cx: &mut Context<Self>) {
        if query != self.query {
            self.query = query;
            (self.used, self.is_of_before) = (0, true);
            self.read_again(cx);
        }
    }

    /// Reads the next page, or tries again the one that failed. Nothing happens while one is
    /// read, at the end, and in a repository without a history.
    pub fn read_more(&mut self, cx: &mut Context<Self>) {
        let after = match &self.next {
            _ if self.reading.is_some() => return,
            Next::End => return,
            Next::Top => None,
            Next::After(place) => Some(place.clone()),
        };
        if after.is_none() {
            self.read_of = self.held(cx);
            if self.read_of.is_none() {
                return;
            }
        }
        let count = match (&after, &self.fresh) {
            (Some(_), None) => PAGE,
            // With room for those that came before them.
            (_, fresh) => {
                let there = fresh.as_ref().map_or(0, Vec::len);
                let left = self.used.saturating_sub(there).min(MOST);
                PAGE.max(left as u32 + PAGE / 2)
            }
        };
        let (repository, query) = (self.repository, self.query.clone());
        let request = |request| SourceControlRequest::ReadHistory {
            request: HistoryRequest(request),
            repository,
            query,
            after,
            count,
        };
        let page = ask_provider(repository, |all| all.histories_asked.clone(), request, cx);
        self.reading = Some(cx.spawn(async move |this, cx| {
            let page = page.await;
            let _ = this.update(cx, |this, cx| this.take(page, cx));
        }));
        cx.notify();
    }

    fn take(&mut self, page: Result<HistoryPage, String>, cx: &mut Context<Self>) {
        self.reading = None;
        self.error = None;
        let mut is_empty = false;
        let is_of_before = std::mem::take(&mut self.is_of_before);
        let event = match page {
            Err(error) => {
                self.error = Some(error);
                if is_of_before {
                    self.commits.clear();
                    self.file.clone_from(&self.query.file);
                    cx.emit(HistoryEvent::Replaced);
                }
                HistoryEvent::Failed
            }
            Ok(page) => {
                is_empty = page.commits.is_empty();
                let is_first = self.next == Next::Top;
                self.next = page.next.map_or(Next::End, Next::After);
                let fresh = if is_first {
                    Some(Vec::new())
                } else {
                    self.fresh.take()
                };
                match fresh {
                    Some(mut fresh) => {
                        fresh.extend(page.commits);
                        let used = self.used.min(self.commits.len());
                        if fresh.len() < used && !self.is_whole() {
                            self.fresh = Some(fresh);
                            return self.read_more(cx);
                        }
                        self.commits = fresh;
                        self.file.clone_from(&self.query.file);
                        HistoryEvent::Replaced
                    }
                    None => {
                        self.commits.extend(page.commits);
                        HistoryEvent::Grew
                    }
                }
            }
        };
        cx.emit(event);
        cx.notify();
        // It may have changed while its first page was read.
        self.follow(cx);
        // The provider looks for some, and has not come to the end: nobody can scroll there.
        if is_empty {
            self.read_more(cx);
        }
    }

    /// What the provider calls what the history holds now.
    fn held(&self, cx: &App) -> Option<String> {
        let all = cx.try_global::<SourceControl>()?.repositories();
        all.get(self.repository)?.info.as_ref()?.history.clone()
    }

    /// Reads it again if it is another. What was asked from the top on is waited for all the
    /// same, or one that changes all the time would never be shown.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let is_fresh = self.next == Next::Top || self.fresh.is_some();
        let is_at_top = is_fresh && self.reading.is_some();
        // One that is not there any more, or is not known yet, is not another.
        if !is_at_top && self.held(cx).is_some_and(|it| self.read_of != Some(it)) {
            self.read_again(cx);
        }
    }

    fn read_again(&mut self, cx: &mut Context<Self>) {
        (self.next, self.reading, self.fresh) = (Next::Top, None, None);
        self.error = None;
        self.read_more(cx);
    }
}

/// Asks the provider of a repository for all the names that point at its commits.
pub(crate) fn read_names(
    repository: RepositoryId,
    cx: &mut App,
) -> Task<Result<Vec<CommitName>, String>> {
    let request = |request| SourceControlRequest::ReadNames {
        request: NamesRequest(request),
        repository,
    };
    ask_provider(repository, |all| all.names_asked.clone(), request, cx)
}

/// `owner` gives the names it was asked for, or says why it cannot, as [`give_history`].
pub fn give_names(
    owner: &str,
    request: NamesRequest,
    names: Result<Vec<CommitName>, String>,
    cx: &App,
) {
    if let Some(all) = cx.try_global::<SourceControl>() {
        all.names_asked.borrow_mut().answer(owner, request.0, names);
    }
}

/// `owner` gives a page it was asked for, or says why it cannot. Nothing happens for what it
/// was not asked, or has answered.
pub fn give_history(
    owner: &str,
    request: HistoryRequest,
    page: Result<HistoryPage, String>,
    cx: &App,
) {
    if let Some(all) = cx.try_global::<SourceControl>() {
        let mut asked = all.histories_asked.borrow_mut();
        asked.answer(owner, request.0, page);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{AppContext, Entity, TestAppContext};
    use xm_scm::{RepositoryInfo, RepositoryKind};

    use super::*;

    /// What the provider was asked: the number of the question, where to go on and the text.
    type Asked = Rc<RefCell<Vec<(u64, Option<String>, Option<String>)>>>;

    fn info(history: &str) -> RepositoryInfo {
        RepositoryInfo {
            name: "w".into(),
            kind: RepositoryKind::Main,
            parent: None,
            head: None,
            watched: Vec::new(),
            offers: Vec::new(),
            base: None,
            versions: Vec::new(),
            history: Some(history.into()),
        }
    }

    fn holds(history: &str, cx: &mut TestAppContext) {
        cx.update(|cx| {
            let all = cx.global_mut::<SourceControl>().repositories_mut();
            all.set_info("acme", RepositoryId(1), info(history));
        });
        cx.run_until_parked();
    }

    fn page(ids: &[&str], next: Option<&str>) -> Result<HistoryPage, String> {
        let commit = |id: &&str| Commit {
            id: (*id).into(),
            short_id: (*id).into(),
            parents: Vec::new(),
            author: String::new(),
            email: String::new(),
            time: 0,
            summary: String::new(),
            body: String::new(),
            names: Vec::new(),
            is_head: false,
            is_unsent: false,
        };
        Ok(HistoryPage {
            commits: ids.iter().map(commit).collect(),
            next: next.map(Into::into),
        })
    }

    fn give(request: u64, page: Result<HistoryPage, String>, cx: &mut TestAppContext) {
        cx.update(|cx| give_history("acme", HistoryRequest(request), page, cx));
        cx.run_until_parked();
    }

    fn open(cx: &mut TestAppContext) -> (Entity<History>, Asked) {
        let asked = Asked::default();
        let said = asked.clone();
        let ask = move |request: SourceControlRequest, _: &mut App| {
            if let SourceControlRequest::ReadHistory {
                request,
                query,
                after,
                ..
            } = request
            {
                said.borrow_mut().push((request.0, after, query.text));
            }
        };
        cx.update(|cx| {
            let all = cx.default_global::<SourceControl>();
            let marks = |name: &str| name == ".acme";
            all.register("acme", "Acme", vec![".acme".into()], marks, ask)
                .unwrap();
            let id = all.repositories_mut().open("acme", "/w".as_ref(), ".acme");
            assert_eq!(id, Some(RepositoryId(1)));
        });
        holds("one", cx);
        let query = HistoryQuery::default();
        let history = cx.new(|cx| History::new(RepositoryId(1), query, cx));
        (history, asked)
    }

    fn ids(history: &Entity<History>, cx: &mut TestAppContext) -> String {
        history.read_with(cx, |it, _| {
            let ids = it.commits().iter().map(|it| it.id.as_str());
            ids.collect::<Vec<_>>().join(" ")
        })
    }

    #[gpui::test]
    fn a_history_is_read_on_and_again_when_it_changed(cx: &mut TestAppContext) {
        let (history, asked) = open(cx);
        let more = |cx: &mut TestAppContext| history.update(cx, |it, cx| it.read_more(cx));
        let last = || asked.borrow().last().cloned().unwrap();
        let on = |place: &str| Some(place.to_owned());
        assert_eq!(last(), (1, None, None));
        // Not twice at once.
        more(cx);
        assert_eq!(asked.borrow().len(), 1);
        give(1, page(&["d", "c"], Some("c")), cx);
        assert_eq!(asked.borrow().len(), 1);
        more(cx);
        assert_eq!(last(), (2, on("c"), None));

        // One that cannot be read says why, and is tried again when it is wanted.
        give(2, Err("the disk is full".into()), cx);
        assert_eq!(ids(&history, cx), "d c");
        history.read_with(cx, |it, _| assert_eq!(it.error(), Some("the disk is full")));
        more(cx);
        assert_eq!(last(), (3, on("c"), None));

        // The provider says something else of the repository, and then another history: what
        // was asked of the old one is not waited for, and it stays until there is a new one.
        holds("one", cx);
        assert_eq!(last().0, 3);
        holds("two", cx);
        assert_eq!(last(), (4, None, None));
        give(3, page(&["b", "a"], None), cx);
        assert_eq!(ids(&history, cx), "d c");
        // One that changes meanwhile is shown all the same, and read again.
        holds("three", cx);
        assert_eq!(last().0, 4);
        give(4, page(&["e", "d"], Some("d")), cx);
        assert_eq!(ids(&history, cx), "e d");
        assert_eq!(last(), (5, None, None));
        give(5, page(&["f", "e"], Some("e")), cx);
        assert_eq!(ids(&history, cx), "f e");
        more(cx);
        assert_eq!(last(), (6, on("e"), None));
        give(6, page(&["d"], None), cx);
        assert_eq!(ids(&history, cx), "f e d");
        assert!(history.read_with(cx, |it, _| it.is_whole() && !it.is_reading()));
        more(cx);
        assert_eq!(last().0, 6);

        // Those that are looked at stay until as many others are there, also if it changes
        // again meanwhile; a page may be empty, or fail.
        history.update(cx, |it, cx| it.look_at(2, 0, 3, cx));
        holds("four", cx);
        assert_eq!(last(), (7, None, None));
        give(7, page(&[], Some("0")), cx);
        assert_eq!(last(), (8, on("0"), None));
        holds("five", cx);
        give(8, page(&["g", "f"], Some("f")), cx);
        assert_eq!((ids(&history, cx).as_str(), last().0), ("f e d", 9));
        give(9, Err("the disk is full".into()), cx);
        // It is another by now: from the top again.
        assert_eq!(last(), (10, None, None));
        give(10, page(&["g", "f"], Some("f")), cx);
        give(11, page(&["e", "d"], Some("d")), cx);
        assert_eq!((ids(&history, cx).as_str(), last().0), ("g f e d", 11));

        // Another query is read from the top.
        let query = HistoryQuery {
            text: Some("sort".into()),
            ..HistoryQuery::default()
        };
        history.update(cx, |it, cx| it.set_query(query, cx));
        assert_eq!(last(), (12, None, Some("sort".into())));
        // How far down the others are looked at meanwhile does not count.
        history.update(cx, |it, cx| it.look_at(4, 0, 4, cx));
        give(12, page(&["c"], Some("c")), cx);
        assert_eq!((ids(&history, cx).as_str(), last().0), ("c", 12));
        // One that fails does not leave those of another.
        let query = HistoryQuery {
            text: Some("sorted".into()),
            ..HistoryQuery::default()
        };
        history.update(cx, |it, cx| it.set_query(query, cx));
        give(13, Err("the disk is full".into()), cx);
        assert_eq!(ids(&history, cx), "");

        // While it finds nothing it is asked on.
        let query = HistoryQuery::default();
        history.update(cx, |it, cx| it.set_query(query, cx));
        give(14, page(&[], Some("400")), cx);
        assert_eq!(last(), (15, on("400"), None));
        give(15, page(&["a"], None), cx);
        assert_eq!((ids(&history, cx).as_str(), last().0), ("a", 15));

        // One that has no history any more is not asked.
        let none = RepositoryInfo {
            history: None,
            ..info("")
        };
        cx.update(|cx| {
            let all = cx.global_mut::<SourceControl>().repositories_mut();
            all.set_info("acme", RepositoryId(1), none);
        });
        let query = HistoryQuery {
            author: Some("bob".into()),
            ..HistoryQuery::default()
        };
        history.update(cx, |it, cx| it.set_query(query, cx));
        assert_eq!(last().0, 15);

        // The provider goes away while it is asked.
        holds("six", cx);
        assert_eq!(last().0, 16);
        cx.update(|cx| cx.global_mut::<SourceControl>().unregister_owner("acme"));
        cx.run_until_parked();
        history.read_with(cx, |it, _| {
            assert!(it.error().is_some() && !it.is_reading());
        });
    }
}
