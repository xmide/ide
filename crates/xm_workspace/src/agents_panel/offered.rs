//! Which agents the panel offers, and when that changes: the user is about to click on one.
//!
//! Those that this machine has, and those that the user made or changed, are rows. The others
//! of a catalog are many, and a number at first: the Agents screen has them, with a search and
//! how to get each.

use std::path::Path;
use std::time::{Duration, Instant};

use gpui::App;

use crate::agents::Standing;
use crate::{AgentKey, Agents, NoLaunch};

/// How long a click on the rows is not taken after they changed: it was meant for what was
/// there before.
pub(super) const NOT_YET: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct Offered {
    /// In the order of [`Agents::listed`], each with why it cannot be started, if so.
    pub rows: Vec<(AgentKey, Option<NoLaunch>)>,
    /// How many more there are.
    pub others: usize,
    changed: Option<Instant>,
}

impl Offered {
    /// To be called as they are drawn. While it is not known of some where they go, there are
    /// no others than before, so that they do not come in one by one between the rows.
    pub fn update(&mut self, agents: &Agents, cx: &App) {
        let keys: Vec<_> = if agents.is_all_known() {
            let all = agents.listed();
            let rows = all.iter().filter(|(standing, agent)| {
                *standing <= Standing::Incomplete || agents.is_of_the_user(agent)
            });
            let keys: Vec<_> = rows.map(|(_, agent)| agent.key.clone()).collect();
            self.others = all.len() - keys.len();
            keys
        } else {
            let before = self.rows.iter().map(|(key, _)| key);
            let there = before.filter(|key| agents.agent(key).is_some());
            there.cloned().collect()
        };
        // What it would say in any folder.
        let missing = |key: AgentKey| {
            let missing = agents.launch(&key, Path::new("")).err();
            (key, missing)
        };
        let rows: Vec<_> = keys.into_iter().map(missing).collect();
        if rows != self.rows {
            self.rows = rows;
            self.changed = Some(cx.background_executor().now());
        }
    }

    /// What is said over the rows, to choose one for `folder`.
    pub fn heading(&self, folder: Option<String>, is_looking: bool) -> Option<String> {
        if self.rows.is_empty() {
            // While they are looked for, that is said under the rows.
            return (!is_looking).then(|| "No agent was found on this machine.".into());
        }
        if self.rows.iter().all(|(_, missing)| missing.is_some()) {
            return Some("None of these can be started now.".into());
        }
        Some(match folder {
            Some(folder) => format!("Choose an agent to work with in {folder}"),
            None => "Choose an agent".into(),
        })
    }

    /// The line for those that are not rows.
    pub fn others_in_words(&self) -> Option<String> {
        Some(match (self.others, self.rows.is_empty()) {
            (0, _) => return None,
            (1, true) => "See the one that xmide knows".into(),
            (others, true) => format!("See the {others} that xmide knows"),
            (1, false) => "1 more is not installed".into(),
            (others, false) => format!("{others} more are not installed"),
        })
    }

    /// Whether there are no agents at all, as far as is known when all was read and looked for.
    pub fn is_nothing(&self, agents: &Agents) -> bool {
        let is_known = agents.is_all_known() && !agents.is_looking();
        is_known && self.rows.is_empty() && self.others == 0
    }

    /// Whether they changed so recently that a click may be for another.
    pub fn is_new(&self, cx: &App) -> bool {
        let now = cx.background_executor().now();
        self.changed
            .is_some_and(|it| now.duration_since(it) < NOT_YET)
    }
}
