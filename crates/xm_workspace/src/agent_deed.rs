//! What a tool of xmide would do for an agent, as the user is shown it before (decision-127): the
//! card over the prompt (`agent_question.rs`). Who asks when, and what a yes counts for, is in
//! `agent_chat/deeds.rs`.
//!
//! What is shown is what is done: a [`Deed`] is made from what xmide knows and not from what the
//! agent says of it, and the tool is given that and nothing else. So it has all that makes one run
//! another, and one that cannot be shown whole is not done at all.
//!
//! Names and commands can come from a file of the project, which the agent can write. They are quoted
//! as what an agent says is, and only the rest is in the words of xmide.

use std::path::PathBuf;

use gpui::{App, Task};
use xm_agents::ToolRequest;
use xm_icons::Icon;

use crate::Workspace;
use crate::agent_request::Request;

/// The answers there are, and what each does. No is where the keys start, and what counts for longest
/// is the furthest from it.
pub(crate) const ANSWERS: [(DeedAnswer, &str, Icon); 3] = [
    (DeedAnswer::No, "No", Icon::X),
    (DeedAnswer::Once, "Yes, this once", Icon::Check),
    (DeedAnswer::ForChat, "Yes, for this chat", Icon::Check),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeedAnswer {
    No,
    Once,
    ForChat,
}

/// How the tools of a set do something. A set without it only reads.
#[derive(Clone, Copy)]
pub(crate) struct Acts {
    /// What it would do now, or why not, in words for the agent. Nothing is done here.
    pub plan: fn(&mut Workspace, &ToolRequest, &App) -> Result<Vec<Step>, String>,
    /// Does it, and says what came out.
    pub act: fn(&mut Workspace, &Deed, &mut App) -> Task<Result<String, String>>,
}

/// One thing that is run.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Step {
    /// What it is, in the words of xmide.
    pub kind: &'static str,
    /// What the user calls it.
    pub name: String,
    pub command: String,
    pub folder: PathBuf,
    /// The user is told their names, as a value can be a secret.
    pub variables: Vec<(String, String)>,
}

/// All that is done after one yes. Two that are equal do the same.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Deed {
    pub set: String,
    pub tool: String,
    /// Where the agent works, or the subagent that asks.
    pub asked_in: PathBuf,
    /// In order. The last is what was asked for, and the others are run before it.
    pub steps: Vec<Step>,
}

impl Deed {
    /// Of what `asked` for `steps`.
    ///
    /// # Errors
    /// If the user could not be shown all of it, in words for the agent.
    pub fn new(asked: &ToolRequest, steps: Vec<Step>) -> Result<Self, String> {
        let deed = Self {
            set: asked.set.clone(),
            tool: asked.tool.clone(),
            asked_in: asked.folder.clone(),
            steps,
        };
        match deed.request("", None, false).is_cut {
            true => {
                Err("It is too long for the user to be shown all of it, so it is not run.".into())
            }
            false => Ok(deed),
        }
    }

    /// Whether it is about the same as `other`, though it may do something else by now.
    pub fn is_about(&self, other: &Self) -> bool {
        let what = |it: &Self| it.steps.last().map(|it| (it.kind, it.name.clone()));
        (&self.set, &self.tool, &self.asked_in) == (&other.set, &other.tool, &other.asked_in)
            && what(self) == what(other)
    }

    /// What is shown of it, each under what it is.
    fn quotes(&self) -> Vec<(&'static str, String)> {
        let mut quotes = Vec::new();
        // What was asked for is seen first.
        let (asked, before) = self.steps.split_last().unzip();
        let before = before
            .into_iter()
            .flatten()
            .map(|it| ("Before it runs", it));
        for (label, step) in asked.map(|it| (it.kind, it)).into_iter().chain(before) {
            let names: Vec<_> = step.variables.iter().map(|it| &*it.0).collect();
            quotes.push((label, step.name.clone()));
            quotes.push(("What runs", step.command.clone()));
            quotes.push(("In the folder", step.folder.display().to_string()));
            if !names.is_empty() {
                quotes.push((
                    "With variables. Their values are not shown, and can change what runs",
                    names.join("\n"),
                ));
            }
        }
        quotes
    }

    /// As the user is shown it, who is asked for `agent`. What it was `before`, when they saw it or
    /// said yes, and whether the agent has ended its turn and waits no more.
    pub fn request(&self, agent: &str, before: Option<&Self>, is_left: bool) -> Request {
        let quotes = self.quotes();
        let changed = before.filter(|it| *it != self).map(|it| {
            // Else the user looks for what is not there.
            let what = match it.quotes() == quotes {
                true => "The value of a variable",
                false => "This",
            };
            format!("{what} was changed since you saw this or said yes to it.")
        });
        let left = is_left.then(|| {
            format!(
                "{agent} does not wait any more. After a yes, write to it: this runs when it asks \
                 again."
            )
        });
        let quotes: Vec<_> = quotes.iter().map(|(label, it)| (*label, &**it)).collect();
        let warnings = changed.into_iter().chain(left).collect();
        Request::quoting(format!("Run this for {agent}?"), &quotes, warnings)
    }
}

/// What is to be known of all of them, a line for each.
pub(crate) fn facts(agent: &str) -> [String; 2] {
    [
        format!(
            "It can do anything that you can do on this computer, also what {agent} itself is not \
             allowed to do."
        ),
        "With a yes for this chat you are not asked again while all of this stays the same. xmide \
         does not notice when a file that it runs is changed."
            .into(),
    ]
}

#[cfg(test)]
pub(crate) mod tests;
