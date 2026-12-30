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

use std::collections::BTreeSet;
use std::path::PathBuf;

use gpui::{App, Context, Task};
use xm_agents::ToolRequest;
use xm_icons::Icon;
use xm_project::may_be_secret_variable;

use crate::Workspace;
use crate::agent_request::Request;
use crate::agent_runs::{ForAgent, Place};
use crate::agents::shown_name;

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

type Act =
    fn(&mut Workspace, &Deed, &ForAgent, &mut Context<Workspace>) -> Task<Result<String, String>>;

/// How the tools of a set do something that the user is asked about.
#[derive(Clone, Copy)]
pub(crate) struct Acts {
    /// The names of those tools. The others of the set ask nobody.
    pub tools: &'static [&'static str],
    /// Which folders the disk is to be asked for, where they really are, before each plan.
    pub folders: fn(&Workspace, &ToolRequest, &App) -> Vec<PathBuf>,
    /// What it would do now, or why not, in words for the agent. Nothing is done here.
    pub plan: fn(&mut Workspace, &ToolRequest, &App) -> Result<Vec<Step>, String>,
    /// Does it, and says what came out.
    pub act: Act,
}

/// One thing that is run.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Step {
    /// What it is, in the words of xmide.
    pub kind: &'static str,
    /// Which one it is, as two can be called the same.
    pub place: Place,
    /// What the user calls it.
    pub name: String,
    pub program: String,
    pub args: Vec<String>,
    /// Where it really is, so that a link that leads elsewhere since makes it another.
    pub folder: PathBuf,
    /// The user is shown them, but of one that may be a secret only the name.
    pub variables: Vec<(String, String)>,
}

/// How many variables that changed are named.
const MOST_NAMES: usize = 5;

impl Step {
    /// Its words, so that each is seen where it ends: `a b` is not the same as `'a b'`.
    pub fn command(&self) -> String {
        command_of(&self.program, &self.args)
    }
}

/// A program and its arguments as the user is shown them, and the agent.
pub(crate) fn command_of(program: &str, args: &[String]) -> String {
    let words = std::iter::once(program).chain(args.iter().map(String::as_str));
    words.map(word).collect::<Vec<_>>().join(" ")
}

/// One word, so that it is seen where it ends.
fn word(text: &str) -> String {
    let is_plain = |it: char| it.is_alphanumeric() || "-_=+./:,@%".contains(it);
    match !text.is_empty() && text.chars().all(is_plain) {
        true => text.to_owned(),
        false => format!("'{}'", text.replace('\'', r"'\''")),
    }
}

/// The same in one line.
fn line(text: &str) -> String {
    let line = word(text).replace("\r\n", "\n");
    line.replace(['\n', '\r'], "\u{21b5}")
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
        let what = |it: &Self| it.steps.last().map(|it| (it.kind, it.place.clone()));
        (&self.set, &self.tool, &self.asked_in) == (&other.set, &other.tool, &other.asked_in)
            && what(self) == what(other)
    }

    fn is_same_but_variables(&self, other: &Self) -> bool {
        let without = |it: &Self| {
            let mut it = it.clone();
            it.steps.iter_mut().for_each(|it| it.variables.clear());
            it
        };
        without(self) == without(other)
    }

    /// The names of the variables that `before` had not, had with another value or had besides.
    fn changed_variables(&self, before: &Self) -> String {
        let all = |it: &Self| {
            let steps = it.steps.iter();
            let its = steps.flat_map(|step| {
                let of = |it: &(String, String)| (step.name.clone(), it.0.clone(), it.1.clone());
                step.variables.iter().map(of)
            });
            its.collect::<BTreeSet<_>>()
        };
        let (now, before) = (all(self), all(before));
        let names: BTreeSet<_> = now.symmetric_difference(&before).map(|it| &it.1).collect();
        let shown = names.iter().take(MOST_NAMES);
        let shown: Vec<_> = shown.map(|it| shown_name(&line(it))).collect();
        match names.len().saturating_sub(MOST_NAMES) {
            0 => shown.join(", "),
            more => format!("{} and {more} more", shown.join(", ")),
        }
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
            let variables = step.variables.iter();
            let (hidden, shown): (Vec<_>, Vec<_>) =
                variables.partition(|(name, value)| may_be_secret_variable(name, value));
            quotes.push((label, step.name.clone()));
            quotes.push(("What runs", step.command()));
            quotes.push(("In the folder", step.folder.display().to_string()));
            if !shown.is_empty() {
                let lines = shown.iter();
                let lines = lines.map(|(name, value)| format!("{}={}", line(name), line(value)));
                quotes.push((
                    "With variables, which can change what runs",
                    lines.collect::<Vec<_>>().join("\n"),
                ));
            }
            if !hidden.is_empty() {
                let names: Vec<_> = hidden.iter().map(|it| line(&it.0)).collect();
                quotes.push((
                    "With variables that look like a secret. Their values are not shown, and can \
                     change what runs",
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
            // By their names, as the value of one may not be shown.
            let variables = self.changed_variables(it);
            let what = match (variables.is_empty(), self.is_same_but_variables(it)) {
                (true, _) => "This was changed".into(),
                (false, true) => format!("The variables of what runs were changed ({variables})"),
                (false, false) => format!("This was changed, also its variables ({variables}),"),
            };
            format!("{what} since you saw this or said yes to it.")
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
