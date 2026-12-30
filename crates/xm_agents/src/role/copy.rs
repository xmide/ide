//! What of a role goes over to another agent, and what is lost with that (decision-128).
//!
//! Its name, when to use it and its instructions are words, and go over. Tools, models and colours
//! have other names in each agent, and what another key means is not known: none of that is
//! translated, and all of it is told.

use std::path::Path;

use super::{EmptyTools, RoleFile, RoleRules, RoleValue};

/// A role as another agent can have it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoleCopy {
    pub name: String,
    pub description: String,
    pub instructions: String,
    /// The keys that do not go over, with what they have, in the order of the file.
    pub left: Vec<(String, RoleValue)>,
    /// What its list of tools was, if a limit can be lost with it.
    pub lost_list: Option<LostList>,
    /// Those of `left` of which it is not known what they do. Each can be a limit too, as on what
    /// the role does without asking.
    pub unknown: Vec<String>,
}

/// A list of tools that does not go over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LostList {
    /// The role had only what the list names.
    Names,
    /// It is empty, and gave the role none of the agent's own tools.
    NoTools,
    /// It is empty, and what the agent makes of that is not known.
    NotKnown,
}

impl RoleRules {
    /// What the agent gives a role with `value` for its tools, if that has no name in it.
    pub fn given_by(&self, value: &RoleValue) -> Option<Option<EmptyTools>> {
        let is_empty = match value {
            RoleValue::List(names) => names.is_empty(),
            RoleValue::Empty => true,
            RoleValue::Text(text) => text.chars().all(|it| it == ',' || it.is_whitespace()),
            _ => false,
        };
        is_empty.then(|| match value {
            RoleValue::List(_) => self.keys.empty_tools,
            // Nothing after the key, or an empty text, can be no list for the agent: that it gives
            // none was not said of those.
            _ => (self.keys.empty_tools).filter(|it| *it != EmptyTools::NoTools),
        })
    }

    /// What of the role in `file`, which is at `path`, goes to an agent with the rules `to`.
    pub fn copy_to(&self, to: &Self, path: &Path, file: &RoleFile) -> RoleCopy {
        let text = |key: Option<&str>| match file.value(key?)? {
            RoleValue::Text(text) | RoleValue::Other(text) => Some(text.clone()),
            _ => None,
        };
        let name_key = self.name_key_of(file);
        let what_key = self.keys.description.as_deref();
        let words_key = self.instructions_key.as_deref();
        let words_key = words_key.filter(|_| file.body().is_none());
        let has_place = to.keys.description.is_some();
        let (name, words) = (text(name_key), text(words_key));
        let description = text(what_key).filter(|_| has_place);
        let goes = [
            name_key.filter(|_| name.is_some()),
            what_key.filter(|_| description.is_some()),
            words_key.filter(|_| words.is_some()),
        ];
        // What each of these is for is known, and it limits nothing.
        let (model, colour) = (self.keys.model.as_deref(), self.keys.colour.as_deref());
        let harmless = [self.name_key.as_deref(), what_key, words_key, model, colour];

        let mut copy = RoleCopy::default();
        for field in file.fields() {
            let (key, value) = (Some(&*field.key), &field.value);
            if goes.contains(&key) {
                continue;
            }
            // As every new file of the agent has it: nothing of this one.
            let is_usual = |(its, text): &(String, String)| {
                *its == field.key && *value == RoleValue::Text(text.clone())
            };
            let is_list = matches!(
                value,
                RoleValue::List(_) | RoleValue::Text(_) | RoleValue::Empty
            );
            if is_list && key == self.keys.tools.as_deref() {
                copy.lost_list = match self.given_by(value) {
                    None => Some(LostList::Names),
                    Some(Some(EmptyTools::NoTools)) => Some(LostList::NoTools),
                    Some(None) => Some(LostList::NotKnown),
                    Some(Some(EmptyTools::AllTools)) => None,
                };
            } else if !harmless.contains(&key) && !self.new.iter().any(is_usual) {
                copy.unknown.push(field.key.clone());
            }
            copy.left.push((field.key.clone(), value.clone()));
        }
        copy.name = name.unwrap_or_else(|| self.stem(path).to_owned());
        copy.description = description.unwrap_or_default();
        copy.instructions = words.or(file.body().map(str::to_owned)).unwrap_or_default();
        copy
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RoleFormat, RoleId, RoleKeys, UserVariables};

    fn rules(format: RoleFormat) -> RoleRules {
        let key = |it: &str| Some(it.to_owned());
        RoleRules {
            format,
            user: key(".one/agents"),
            user_variables: UserVariables::default(),
            project: Vec::new(),
            has_subfolders: true,
            id: RoleId::Name,
            name_key: key("name"),
            instructions_key: key("how").filter(|_| format == RoleFormat::Toml),
            keys: RoleKeys {
                description: key("description"),
                tools: key("tools"),
                empty_tools: None,
                model: key("model"),
                colour: key("color"),
                colours: Vec::new(),
            },
            new: Vec::new(),
            path_separator: "/".into(),
            endings: vec![".md".into()],
            is_user_first: false,
            session_option: None,
        }
    }

    fn copy(from: &RoleRules, to: &RoleRules, text: &str) -> RoleCopy {
        let file = RoleFile::parse(text.into(), from.format).unwrap();
        from.copy_to(to, Path::new("/x/file.md"), &file)
    }

    fn keys(copy: &RoleCopy) -> Vec<&str> {
        copy.left.iter().map(|it| &*it.0).collect()
    }

    #[test]
    fn the_words_go_over_and_all_the_rest_is_told() {
        let [md, toml] = [RoleFormat::Markdown, RoleFormat::Toml].map(rules);
        let text = "---\nname: a b\ndescription: When\ntools: [Read]\nmodel: fast\ncolor: red\n\
                    hooks:\n  Stop: x\nmaxTurns: 3\n---\nDo it.\n";
        let its = copy(&md, &toml, text);
        let words = [&its.name, &its.description, &its.instructions];
        assert_eq!(words, ["a b", "When", "Do it.\n"]);
        assert_eq!(keys(&its), ["tools", "model", "color", "hooks", "maxTurns"]);
        let turns = RoleValue::Other("3".into());
        assert_eq!(its.left.last().unwrap().1, turns);
        assert_eq!(its.unknown, ["hooks", "maxTurns"]);
        assert_eq!(its.lost_list, Some(LostList::Names));

        // From a key, and to an agent that has no place for a description.
        let mut without = md.clone();
        without.keys.description = None;
        let text = "name = 'a'\ndescription = 'When'\nhow = 'Do it.'\n";
        let its = copy(&toml, &without, text);
        assert_eq!((&*its.instructions, &*its.description), ("Do it.", ""));
        assert_eq!(keys(&its), ["description"]);
        assert!(its.unknown.is_empty());

        // Nothing is made up of a value of another kind.
        let text = "---\nname: [a]\ndescription: {a: b}\n---\n";
        let its = copy(&md, &toml, text);
        assert_eq!((&*its.name, &*its.description), ("file", ""));
        assert_eq!(keys(&its), ["name", "description"]);
        let its = copy(&toml, &md, "name = 'a'\nhow = ['Do it.']\n");
        assert_eq!((&*its.instructions, keys(&its)), ("", vec!["how"]));

        // Where the file has the name, a key for it only says how it is shown.
        let mut by_path = md.clone();
        by_path.id = RoleId::Path;
        let its = copy(&by_path, &md, "---\nname: Shown\n---\n");
        assert_eq!((&*its.name, keys(&its)), ("file", vec!["name"]));
        assert!(its.unknown.is_empty());

        // What every new role of the agent is given says nothing of this one, and else it may.
        let mut usual = md.clone();
        usual.new = vec![("mode".into(), "subagent".into())];
        for (mode, unknown) in [("subagent", vec![]), ("primary", vec!["mode"])] {
            let its = copy(&usual, &md, &format!("---\nname: a\nmode: {mode}\n---\n"));
            assert_eq!(keys(&its), ["mode"]);
            assert_eq!(its.unknown, unknown);
        }
    }

    #[test]
    fn a_list_is_a_limit_by_what_the_agent_makes_of_it() {
        use EmptyTools::{AllTools, NoTools};
        for (header, empty, lost) in [
            ("tools: [Read]", None, Some(LostList::Names)),
            ("tools: Read, Bash(a", None, Some(LostList::Names)),
            ("tools: []", Some(NoTools), Some(LostList::NoTools)),
            ("tools: []", Some(AllTools), None),
            ("tools: []", None, Some(LostList::NotKnown)),
            // Nothing after the key is no list for some.
            ("tools:", Some(NoTools), Some(LostList::NotKnown)),
            ("model: x", Some(NoTools), None),
        ] {
            let mut its = rules(RoleFormat::Markdown);
            its.keys.empty_tools = empty;
            let copy = copy(&its, &its, &format!("---\n{header}\n---\n"));
            assert_eq!((copy.lost_list, copy.unknown), (lost, vec![]), "{header}");
        }
        // One that is no list of names can be any rule.
        let its = rules(RoleFormat::Markdown);
        let copy = copy(&its, &its, "---\ntools: {write: false}\n---\n");
        assert_eq!((copy.lost_list, &*copy.unknown[0]), (None, "tools"));
    }

    #[test]
    fn only_a_list_with_nothing_in_it_gives_what_the_agent_says() {
        let (all, none) = (Some(EmptyTools::AllTools), Some(EmptyTools::NoTools));
        let text = |it: &str| RoleValue::Text(it.into());
        let list = |names: &[&str]| RoleValue::List(names.iter().map(|it| text(it)).collect());
        let unknown = Some(None);
        for (value, with_none) in [
            (list(&[]), Some(none)),
            // For an agent these can be as no list.
            (RoleValue::Empty, unknown),
            (text(""), unknown),
            (text(" , "), unknown),
            (list(&["Read"]), None),
            (text("Read"), None),
            (RoleValue::Table(Vec::new()), None),
        ] {
            let given = |its| {
                let mut rules = rules(RoleFormat::Markdown);
                rules.keys.empty_tools = its;
                rules.given_by(&value)
            };
            assert_eq!(given(none), with_none, "{value:?}");
            assert_eq!(given(all), with_none.map(|_| all), "{value:?}");
            assert_eq!(given(None), with_none.map(|_| None), "{value:?}");
        }
    }
}
