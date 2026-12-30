//! How much an agent asks the user in a mode, as far as its words tell: nothing else does. It is
//! what a mode is compared by when a chat comes back from a terminal, where the user may have
//! chosen another one, and what a warning is about.
//!
//! What asks less is known by a word of its id or its name, whatever else they say. What asks more
//! only if all of both is known, so that no "Ask only if it is dangerous" is taken for one that asks.
//! A mode that is not known either way is no guess at all.

use xm_agents::{OptionId, OptionValue, SessionOption};
use xm_markdown::is_hidden;

use super::seems_unasked;

/// From what asks the most, or has nothing to ask about, to what asks the least.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Asks {
    /// It changes nothing, or asks before that: a plan, or only reading.
    ChangesNothing,
    Always,
    /// Not before it changes files, or what does no harm: it asks before the rest.
    ForSome,
    /// A model decides what the user is asked, if anything.
    AsItDecides,
    Never,
}

/// What a mode is only called if it asks as much as that says: some of the first, and of the others
/// what there is.
type Only = (&'static [&'static str], &'static [&'static str]);
const READS: Only = (&["plan", "planning", "read", "readonly"], &["only", "mode"]);
const ASKS: Only = (
    &["ask", "asks", "manual", "default", "approve"],
    &[
        "always",
        "first",
        "before",
        "every",
        "permission",
        "permissions",
        "approval",
        "mode",
    ],
);
const EDITS: Only = (
    &["edit", "edits"],
    &[
        "accept",
        "accepts",
        "auto",
        "automatic",
        "automatically",
        "approve",
        "allow",
        "all",
        "file",
        "mode",
    ],
);
/// Names of Codex and goose for a mode that asks only for some things.
const FOR_SOME: [&str; 3] = ["workspacewrite", "workspaceaccess", "smartapprove"];
/// A word that says that the agent decides, or that nobody does.
const AUTO: [&str; 4] = ["auto", "automatic", "automatically", "automode"];
/// What is said, without what is between its letters, of an auto mode that has a judge.
const JUDGED: [&str; 2] = ["handlespermission", "classifier"];

/// The words of a name or an id, also of "acceptEdits".
fn words(said: &str) -> Vec<String> {
    let (mut words, mut was_small) = (vec![String::new()], false);
    for letter in said.chars().filter(|it| !is_hidden(*it)) {
        if !letter.is_alphanumeric() || was_small && letter.is_uppercase() {
            words.push(String::new());
        }
        was_small = letter.is_lowercase();
        if letter.is_alphanumeric()
            && let Some(word) = words.last_mut()
        {
            word.extend(letter.to_lowercase());
        }
    }
    words.retain(|it| !it.is_empty());
    words
}

impl Asks {
    fn by_name(said: &str) -> Option<Self> {
        let words = words(said);
        let is_only = |(some, more): Only| {
            let is_some = |it: &String| some.contains(&&**it);
            let mut all = words.iter();
            words.iter().any(is_some) && all.all(|it| is_some(it) || more.contains(&&**it))
        };
        let is_auto = || words.iter().any(|it| AUTO.contains(&&**it));
        // This is before the others, as it has their words.
        if words.len() > 1 && is_only(EDITS) || FOR_SOME.contains(&&*words.concat()) {
            Some(Self::ForSome)
        } else if seems_unasked([said]) {
            Some(Self::Never)
        } else if is_auto() {
            Some(Self::AsItDecides)
        } else if is_only(READS) {
            Some(Self::ChangesNothing)
        } else {
            is_only(ASKS).then_some(Self::Always)
        }
    }

    /// In the mode that is called so, by its id and maybe a name and what is said of it.
    fn of(id: &str, name: &str, description: Option<&str>) -> Option<Self> {
        let names = [id, name].into_iter().filter(|it| !it.trim().is_empty());
        let known: Vec<_> = names.map(Self::by_name).collect();
        let least = known.iter().flatten().max().copied();
        // It is of what asks more only if nothing says another thing.
        let by_name = least.filter(|it| *it >= Self::AsItDecides || !known.contains(&None));
        let description = description.unwrap_or_default();
        let is_unasked = seems_unasked([description]);
        let joined: String = words(description).concat();
        let says = |all: &[&str]| all.iter().any(|it| joined.contains(it));
        match by_name {
            Some(Self::AsItDecides) if is_unasked && !says(&JUDGED) => Some(Self::Never),
            Some(Self::ForSome) if is_unasked && !says(&["edit", "file"]) => None,
            Some(Self::ChangesNothing | Self::Always) if is_unasked => None,
            None if is_unasked => Some(Self::Never),
            known => known,
        }
    }

    fn now(option: &SessionOption) -> Option<Self> {
        let value = option.values.iter().find(|it| it.id == option.current);
        let more = value.map(|it| (&*it.name, it.description.as_deref()));
        let (name, description) = more.unwrap_or_default();
        Self::of(&option.current, name, description)
    }
}

/// Whether an option is one that decides when the user is asked: the mode, or one that is called so.
/// "Auto" is said of a model too.
fn is_about_asking(option: &SessionOption) -> bool {
    let id = match &option.id {
        OptionId::Modes => "",
        OptionId::Config(id) => id,
    };
    let its = [id, option.name.as_deref().unwrap_or_default()];
    let is_so = |it: String| it.starts_with("permission") || it.starts_with("approval");
    option.is_mode || its.into_iter().flat_map(words).any(is_so)
}

/// Whether the agent may not ask at this value of the option, by the word auto: all other words are
/// those of [`seems_unasked`].
pub(super) fn is_auto(option: &SessionOption, value: &OptionValue) -> bool {
    let asks = || Asks::of(&value.id, &value.name, value.description.as_deref());
    !option.is_switch && is_about_asking(option) && asks() >= Some(Asks::AsItDecides)
}

/// Whether the agent does more without asking with `one` than with `other`, both of one option, if
/// it is known of both.
pub(super) fn asks_less(one: &SessionOption, other: &SessionOption) -> Option<bool> {
    let both = Asks::now(one).zip(Asks::now(other));
    let both = both.filter(|_| !one.is_switch && is_about_asking(one));
    both.map(|(one, other)| one > other && one > Asks::Always)
}

/// Whether the agent surely asks at least as much with what was chosen (`was`) as `now`, or nothing
/// if the option is not about that. Of two that are known alike, as medium and high of an auto mode,
/// it is not known which asks more. Nor of a switch, as "Ask for approval", but for one that says
/// that it does not ask: it asks more when that is off.
pub(super) fn surely_asks(was: &SessionOption, now: &SessionOption) -> Option<bool> {
    if was.is_switch {
        let said = [was.name.as_deref(), was.description.as_deref()];
        let is_unasked = seems_unasked(said.into_iter().flatten());
        return is_about_asking(was).then(|| is_unasked && was.current != SessionOption::ON);
    }
    (is_about_asking(was) || is_about_asking(now)).then(|| match Asks::now(was) {
        Some(Asks::ChangesNothing) => true,
        was => was.is_some_and(|was| Asks::now(now).is_some_and(|now| was < now)),
    })
}

#[cfg(test)]
mod tests {
    use Asks::{Always, AsItDecides, ChangesNothing, ForSome, Never};

    use super::*;

    fn option(id: &str, is_mode: bool, now: &str, values: &[(&str, &str, &str)]) -> SessionOption {
        let value = |(id, name, description): &(&str, &str, &str)| OptionValue {
            id: (*id).into(),
            name: (*name).into(),
            description: (!description.is_empty()).then(|| (*description).into()),
            group: None,
        };
        SessionOption {
            id: OptionId::Config(id.into()),
            name: Some("Some".into()),
            description: None,
            is_mode,
            is_switch: false,
            current: now.into(),
            values: values.iter().map(value).collect(),
            left_out: 0,
        }
    }

    /// As their sources had them on 2026-12-30.
    #[test]
    fn the_modes_of_the_agents_are_known() {
        let claude = [
            (
                "default",
                "Manual",
                "Always ask before making changes",
                Some(Always),
            ),
            (
                "acceptEdits",
                "Accept edits",
                "Automatically accept all file edits",
                Some(ForSome),
            ),
            (
                "plan",
                "Plan",
                "Create a plan before making changes",
                Some(ChangesNothing),
            ),
            (
                "auto",
                "Auto",
                "Claude handles permission decisions",
                Some(AsItDecides),
            ),
            (
                "bypassPermissions",
                "Bypass permissions",
                "Accepts all permissions",
                Some(Never),
            ),
        ];
        let codex = [
            (
                "read-only",
                "Read-only",
                "Requires approval to edit files and access the internet.",
                Some(ChangesNothing),
            ),
            (
                "workspace-write",
                "Workspace access",
                "Edit workspace files; ask before writing outside the workspace or accessing the network.",
                Some(ForSome),
            ),
            (
                "agent",
                "Auto review",
                "Only ask for actions detected as potentially unsafe",
                Some(AsItDecides),
            ),
            (
                "agent-full-access",
                "Full access",
                "Unrestricted access to the internet and any file on your computer",
                Some(Never),
            ),
        ];
        let qwen = [
            (
                "plan",
                "Plan",
                "Analyze only, do not modify files or execute commands",
                Some(ChangesNothing),
            ),
            (
                "default",
                "Default",
                "Require approval for file edits or shell commands",
                Some(Always),
            ),
            (
                "auto-edit",
                "Auto Edit",
                "Automatically approve file edits",
                Some(ForSome),
            ),
            (
                "auto",
                "Auto",
                "LLM classifier auto-approves safe actions, blocks risky ones",
                Some(AsItDecides),
            ),
            (
                "yolo",
                "YOLO",
                "Automatically approve all tools",
                Some(Never),
            ),
        ];
        let goose = [
            (
                "auto",
                "auto",
                "Automatically approve tool calls",
                Some(Never),
            ),
            (
                "approve",
                "approve",
                "Ask before every tool call",
                Some(Always),
            ),
            (
                "smart_approve",
                "smart_approve",
                "Ask only for sensitive tool calls",
                Some(ForSome),
            ),
        ];
        // Here the one called auto asks less than the other: neither is taken for the one that asks.
        let kimi = [
            (
                "default",
                "Default",
                "Manual approvals; tools execute normally.",
                Some(Always),
            ),
            (
                "auto",
                "Auto",
                "Run unattended, including sensitive operations, while honoring explicit deny rules.",
                Some(Never),
            ),
            (
                "yolo",
                "YOLO",
                "Approve routine operations automatically. Sensitive actions can still require confirmation.",
                Some(Never),
            ),
        ];
        let others = [
            ("build", "Build", "", None),
            ("ask", "Ask Mode", "Q&A without file changes", Some(Always)),
            ("agent", "Agent Mode", "Full autonomous agent", Some(Never)),
            ("auto_high", "Auto (High)", "", Some(AsItDecides)),
            ("dont-ask", "Don't ask", "", Some(Never)),
            // What says two things, or not all, is not known.
            ("default", "Fast", "", None),
            ("ask", "Ask if it is risky", "", None),
            ("plan", "Plan", "Works without asking", None),
            ("m1", "Author", "", None),
            ("", "", "", None),
        ];
        let all = claude.iter().chain(&codex).chain(&qwen).chain(&goose);
        for (id, name, description, asks) in all.chain(&kimi).chain(&others) {
            let its = Asks::of(id, name, Some(description));
            assert_eq!(its, *asks, "{id} {name}");
        }
        // Without what is said of it, and of one of which only the id is known.
        assert_eq!(Asks::of("auto", "Auto", None), Some(AsItDecides));
        assert_eq!(Asks::of("acceptEdits", "", None), Some(ForSome));
    }

    #[test]
    fn only_what_surely_asks_as_much_can_be_set_back() {
        let values = [
            ("plan", "Plan", ""),
            ("ask", "Ask", ""),
            ("edits", "Accept edits", ""),
            ("auto", "Auto", ""),
            ("auto_high", "Auto high", ""),
            ("yolo", "YOLO", ""),
            ("build", "Build", ""),
        ];
        let at = |now: &str| option("mode", true, now, &values);
        let surely = |was: &str, now: &str| surely_asks(&at(was), &at(now)).unwrap();
        for (was, now) in [
            ("plan", "auto"),
            ("plan", "ask"),
            ("plan", "build"),
            ("ask", "auto"),
            ("auto", "yolo"),
        ] {
            assert!(surely(was, now), "{was} after {now}");
        }
        for (was, now) in [
            ("ask", "plan"),
            ("auto", "ask"),
            ("auto", "build"),
            ("yolo", "auto"),
            ("ask", "build"),
            ("build", "ask"),
            ("build", "yolo"),
            ("auto_high", "auto"),
        ] {
            assert!(!surely(was, now), "{was} after {now}");
        }
        // To do things without asking is said, and not that a plan is over.
        let less = |one: &str, other: &str| asks_less(&at(one), &at(other));
        assert_eq!(less("auto", "ask"), Some(true));
        assert_eq!(less("yolo", "auto"), Some(true));
        assert_eq!(less("ask", "plan"), Some(false));
        assert_eq!(less("build", "ask"), None);
    }

    #[test]
    fn auto_is_a_mode_only_where_it_is_about_asking() {
        let values = [("auto", "Auto", ""), ("big", "Big", "")];
        let is_auto = |id: &str, is_mode| {
            let option = option(id, is_mode, "auto", &values);
            super::is_auto(&option, &option.values[0])
        };
        assert!(is_auto("any", true) && is_auto("permissionMode", false));
        assert!(is_auto("approval_policy", false));
        assert!(!is_auto("model", false) && !is_auto("effort", false));
        let model = |now| option("model", false, now, &values);
        assert_eq!(surely_asks(&model("auto"), &model("big")), None);
        assert_eq!(asks_less(&model("auto"), &model("big")), None);

        // Of a switch only what says that it does not ask is known.
        let switch = |id: &str, name: &str, now: &str| SessionOption {
            name: Some(name.into()),
            is_switch: true,
            ..option(id, false, now, &[])
        };
        let is_set_back = |id: &str, name: &str, was: &str| {
            let now = if was == "true" { "false" } else { "true" };
            surely_asks(&switch(id, name, was), &switch(id, name, now))
        };
        let on = SessionOption::ON;
        assert_eq!(
            is_set_back("approval", "Ask for approval", "false"),
            Some(false)
        );
        assert_eq!(is_set_back("approval", "Ask for approval", on), Some(false));
        assert_eq!(
            is_set_back("permissions", "Skip permissions", "false"),
            Some(true)
        );
        assert_eq!(
            is_set_back("permissions", "Skip permissions", on),
            Some(false)
        );
        assert_eq!(is_set_back("thinking", "Thinking", "false"), None);
    }
}
