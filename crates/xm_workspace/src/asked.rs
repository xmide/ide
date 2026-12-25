//! What is asked of the providers of source control and answered later: what a file is in a
//! version, a page of a history.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use async_channel::{Receiver, Sender};
use futures::future::{Either, select};
use gpui::{App, AppContext, Task};
use xm_scm::RepositoryId;

use crate::{SourceControl, SourceControlRequest};

/// How long a provider has to answer. It may have to reach another machine.
const PATIENCE: Duration = Duration::from_secs(60);

/// What was asked of one kind and is not answered. Whoever looks at [`SourceControl`] is not
/// told when this changes: it may be what asks.
pub(crate) struct Asked<T> {
    all: Vec<One<T>>,
    last: u64,
}

struct One<T> {
    request: u64,
    owner: String,
    answer: Sender<Result<T, String>>,
}

impl<T> Default for Asked<T> {
    fn default() -> Self {
        let all = Vec::new();
        Self { all, last: 0 }
    }
}

impl<T> Asked<T> {
    fn add(&mut self, owner: &str) -> (u64, Receiver<Result<T, String>>) {
        let (answer, answered) = async_channel::bounded(1);
        // Nobody waits for these any more.
        self.all.retain(|it| !it.answer.is_closed());
        self.last += 1;
        self.all.push(One {
            request: self.last,
            owner: owner.into(),
            answer,
        });
        (self.last, answered)
    }

    /// Nothing happens for what `owner` was not asked, or has answered.
    pub(crate) fn answer(&mut self, owner: &str, request: u64, answer: Result<T, String>) {
        let mut its = self.all.iter();
        if let Some(at) = its.position(|it| it.request == request && it.owner == owner) {
            // Nobody may be waiting any more.
            let _ = self.all.remove(at).answer.try_send(answer);
        }
    }

    /// Whoever waits for one of `owner` is told that it is gone, by the end of the channel.
    pub(crate) fn forget_owner(&mut self, owner: &str) {
        self.all.retain(|it| it.owner != owner);
    }
}

/// Asks the provider of a repository for what `request` makes of the number of the question.
/// `kept` says where it is noted. There is always an answer, if only that the provider takes
/// too long.
pub(crate) fn ask_provider<T: Send + 'static>(
    repository: RepositoryId,
    kept: impl FnOnce(&SourceControl) -> Rc<RefCell<Asked<T>>>,
    request: impl FnOnce(u64) -> SourceControlRequest,
    cx: &mut App,
) -> Task<Result<T, String>> {
    let found = cx.try_global::<SourceControl>().and_then(|all| {
        let owner = all.repositories().get(repository)?.owner.clone();
        Some((owner, all.asker_of(repository)?, kept(all)))
    });
    let Some((owner, ask, kept)) = found else {
        return Task::ready(Err("The repository is not open any more".into()));
    };
    let (number, answered) = kept.borrow_mut().add(&owner);
    ask(request(number), cx);
    let late = cx.background_executor().timer(PATIENCE);
    cx.background_spawn(async move {
        match select(std::pin::pin!(answered.recv()), late).await {
            Either::Left((Ok(answer), _)) => answer,
            Either::Left((Err(_), _)) => {
                Err("The plugin that knows it is not running any more".into())
            }
            Either::Right(_) => Err("The plugin takes too long to say it".into()),
        }
    })
}
