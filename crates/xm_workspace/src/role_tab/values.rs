//! What the form of a role has: the parts of its file that the agent has, as texts, and what is
//! asked for when some of them are others.

use std::collections::HashMap;

use xm_agents::{RoleField, RoleFormat, RoleRules, RoleStart, RoleValue};

/// A part of a role that has a field in the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Part {
    Name,
    Description,
    Tools,
    Model,
    Colour,
    Instructions,
    /// No part of the file, and not in [`Self::ALL`]: what a new role starts from.
    Template,
    /// Nor these: the agent a role is copied to, and where the copy will be.
    Agent,
    Place,
}

impl Part {
    pub(super) const ALL: [Self; 6] = [
        Self::Name,
        Self::Description,
        Self::Tools,
        Self::Model,
        Self::Colour,
        Self::Instructions,
    ];

    /// What it is called in the form.
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Description => "When to use it",
            Self::Tools => "Tools",
            Self::Model => "Model",
            Self::Colour => "Colour",
            Self::Instructions => "Instructions",
            Self::Template => "Start from",
            Self::Agent => "Copy to",
            Self::Place => "Save it in",
        }
    }

    /// The key the agent has it in. `None` if it has no such part, or not in a key.
    pub(super) fn key(self, rules: &RoleRules) -> Option<&str> {
        let its = &rules.keys;
        let key = match self {
            Self::Name => &rules.name_key,
            Self::Description => &its.description,
            Self::Tools => &its.tools,
            Self::Model => &its.model,
            Self::Colour => &its.colour,
            Self::Instructions if rules.format == RoleFormat::Toml => &rules.instructions_key,
            Self::Instructions | Self::Template | Self::Agent | Self::Place => &None,
        };
        key.as_deref()
    }
}

/// What a role has when the form begins.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Given {
    /// The parts that can be changed in the form. Of the tools a name in each line.
    pub(super) texts: HashMap<Part, String>,
    /// Whether it has a list of tools, which may be empty: for some agents without one it has
    /// all of them.
    pub(super) has_tools: bool,
    /// The keys that are not in the form, with what each has. They stay as they are.
    pub(super) others: Vec<(String, String)>,
}

/// What the user asks for: the name, the values and the instructions that are to be others.
pub(super) type Asked = (
    Option<String>,
    Vec<(String, Option<RoleValue>)>,
    Option<String>,
);

impl Given {
    pub(super) fn read(rules: &RoleRules, start: &RoleStart) -> Self {
        let mut this = Self::default();
        let file = start.file();
        let field = |key: &str| file?.fields().iter().find(|it| it.key == key);
        let mut known = Vec::new();
        for part in Part::ALL {
            let key = part.key(rules);
            let text = match part {
                Part::Name => {
                    let its = file.and_then(|it| field(rules.name_key_of(it)?));
                    known.extend(its.map(|it| &*it.key));
                    let in_file = || start.role().map(|it| rules.stem(&it.path).to_owned());
                    let name = its.map_or_else(in_file, text_of);
                    Some(name.unwrap_or_default())
                }
                Part::Instructions if key.is_none() => {
                    Some(file.and_then(|it| it.body()).unwrap_or_default().to_owned())
                }
                _ => match key.map(|key| (key, field(key))) {
                    // The agent has no such part.
                    None => None,
                    Some((_, None)) => Some(String::new()),
                    Some((key, Some(its))) => {
                        let text = match part {
                            Part::Tools => names_of(its).map(|it| it.join("\n")),
                            Part::Description | Part::Instructions => text_of(its),
                            // Their fields show only one line.
                            _ => text_of(its).filter(|it| !it.contains(['\n', '\r'])),
                        };
                        this.has_tools |= part == Part::Tools && text.is_some();
                        known.extend(text.is_some().then_some(key));
                        text
                    }
                },
            };
            this.texts.extend(text.map(|text| (part, text)));
        }
        let fields = file.iter().flat_map(|it| it.fields());
        let others = fields.filter(|it| !known.contains(&&*it.key));
        this.others = others
            .map(|it| (it.key.clone(), shown(&it.value)))
            .collect();
        this
    }

    /// What is asked for when the form has these texts now.
    ///
    /// # Errors
    /// Why one of them cannot be.
    pub(super) fn asked(
        &self,
        rules: &RoleRules,
        start: &RoleStart,
        now: &HashMap<Part, String>,
        has_tools: bool,
    ) -> Result<Asked, String> {
        let is_new = start.role().is_none();
        let changed = |part: Part| {
            let text = now.get(&part)?;
            (self.texts.get(&part)? != text).then_some(&**text)
        };
        let name = match is_new {
            true => now.get(&Part::Name).map(|it| it.trim().to_owned()),
            false => changed(Part::Name).map(str::to_owned),
        };
        let mut fields = Vec::new();
        for part in [Part::Description, Part::Model, Part::Colour] {
            let (Some(key), Some(text)) = (part.key(rules), changed(part)) else {
                continue;
            };
            let text = text.trim();
            if part == Part::Colour && rules.keys.colours.is_empty() && !is_colour(text) {
                return Err(format!("{text} is not a colour as #1a2b3c"));
            }
            let value = (!text.is_empty()).then(|| RoleValue::Text(text.into()));
            fields.push((key.to_owned(), value));
        }
        let tools = changed(Part::Tools).or_else(|| {
            let has_others = has_tools != self.has_tools;
            now.get(&Part::Tools).filter(|_| has_others).map(|it| &**it)
        });
        if let (Some(key), Some(text)) = (Part::Tools.key(rules), tools) {
            // One that is not a text for the file, as a number, stays what it was.
            let old = match start.file().and_then(|it| it.value(key)) {
                Some(RoleValue::List(old)) => &**old,
                _ => &[],
            };
            let names = text.lines().map(str::trim).filter(|it| !it.is_empty());
            let names = names.map(|name| {
                let same = |it: &&RoleValue| matches!(it, RoleValue::Other(it) if it == name);
                let old = old.iter().find(same).cloned();
                old.unwrap_or_else(|| RoleValue::Text(name.into()))
            });
            fields.push((
                key.to_owned(),
                has_tools.then(|| RoleValue::List(names.collect())),
            ));
        }
        let words = changed(Part::Instructions).map(|text| match is_new && !text.ends_with('\n') {
            true => format!("{text}\n"),
            false => text.to_owned(),
        });
        Ok((name, fields, words))
    }
}

fn is_colour(text: &str) -> bool {
    let code = text.strip_prefix('#');
    let is_code = |it: &str| it.len() == 6 && it.chars().all(|it| it.is_ascii_hexdigit());
    text.is_empty() || code.is_some_and(is_code)
}

/// The text of a value that a field can have. `None` if only the file can.
fn text_of(field: &RoleField) -> Option<String> {
    field.at.as_ref()?;
    match &field.value {
        RoleValue::Empty => Some(String::new()),
        RoleValue::Text(text) | RoleValue::Other(text) => Some(text.clone()),
        _ => None,
    }
}

/// The names a value has: a list of them, or one text with commas. `None` if it has anything else.
fn names_of(field: &RoleField) -> Option<Vec<String>> {
    field.at.as_ref()?;
    let names = match &field.value {
        RoleValue::Empty => Some(Vec::new()),
        RoleValue::Text(text) => names_in(text),
        RoleValue::List(names) => names
            .iter()
            .map(|it| match it {
                RoleValue::Text(name) | RoleValue::Other(name) => Some(name.clone()),
                _ => None,
            })
            .collect(),
        _ => None,
    };
    // Each has a line of its own in the form.
    names.filter(|all| {
        let is_line = |it: &String| !it.is_empty() && it.trim() == it && it.lines().count() == 1;
        all.iter().all(is_line)
    })
}

/// The names of a text with commas, as `Read, Bash(a, b)`: one in brackets ends none. `None` if a
/// bracket is not closed.
fn names_in(text: &str) -> Option<Vec<String>> {
    let (mut names, mut depth) = (vec![String::new()], 0_usize);
    for it in text.chars() {
        match it {
            '(' => depth += 1,
            ')' => depth = depth.checked_sub(1)?,
            ',' if depth == 0 => {
                names.push(String::new());
                continue;
            }
            _ => {}
        }
        names.last_mut()?.push(it);
    }
    let names = names.iter().map(|it| it.trim().to_owned());
    let names = names.filter(|it| !it.is_empty()).collect();
    (depth == 0).then_some(names)
}

/// A value as the user reads it, in one line.
pub(crate) fn shown(value: &RoleValue) -> String {
    let all = |all: Vec<String>| all.join(", ");
    match value {
        RoleValue::Empty => String::new(),
        RoleValue::Text(text) | RoleValue::Other(text) => text.clone(),
        RoleValue::Flag(flag) => flag.to_string(),
        RoleValue::List(values) => format!("[{}]", all(values.iter().map(shown).collect())),
        RoleValue::Table(values) => {
            let values = values.iter();
            let values = values.map(|(key, value)| format!("{key}: {}", shown(value)));
            format!("{{{}}}", all(values.collect()))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use xm_agents::{RoleFile, RoleFolder, RoleId, RoleKeys, RoleList, UserVariables};

    use super::*;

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
            instructions_key: key("words").filter(|_| format == RoleFormat::Toml),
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

    fn folder(rules: &RoleRules) -> RoleFolder {
        let at = Ok("/no/such/agents".into());
        RoleList::look(rules, Some(at), &[], None).folders.remove(0)
    }

    fn start(rules: &RoleRules, text: &str) -> RoleStart {
        let file = RoleFile::parse(text.into(), rules.format).unwrap();
        RoleStart::Copy(folder(rules), Arc::new(file))
    }

    fn header(lines: &str) -> String {
        format!("---\n{lines}\n---\nDo it.\n")
    }

    #[test]
    fn only_what_the_agent_has_is_in_the_form() {
        let mut its = rules(RoleFormat::Markdown);
        its.keys = RoleKeys::default();
        let new = RoleStart::New(folder(&its));
        let given = Given::read(&its, &new);
        let mut parts: Vec<_> = given.texts.into_keys().collect();
        parts.sort_by_key(|it| *it as usize);
        assert_eq!(parts, [Part::Name, Part::Instructions]);
        let given = Given::read(&rules(RoleFormat::Toml), &new);
        assert_eq!(given.texts.len(), 6);
    }

    #[test]
    fn what_the_form_does_not_know_is_told_apart() {
        let its = rules(RoleFormat::Markdown);
        let lines = "name: a\ncolor: [1]\nhooks:\n  Stop:\n    - run: x\ntools: {a: true}\n\
                     model: 4.5\nbackground: true";
        let given = Given::read(&its, &start(&its, &header(lines)));
        let text = |part| given.texts.get(&part).map(|it: &String| &**it);
        assert_eq!(text(Part::Model), Some("4.5"));
        assert_eq!(text(Part::Description), Some(""));
        assert_eq!(text(Part::Instructions), Some("Do it.\n"));
        // Both have something that no field can have.
        assert_eq!((text(Part::Colour), text(Part::Tools)), (None, None));
        assert!(!given.has_tools);
        let others = [
            ("color", "[1]"),
            ("hooks", "{Stop: [{run: x}]}"),
            ("tools", "{a: true}"),
            ("background", "true"),
        ];
        let others = others.map(|(key, value)| (key.to_owned(), value.to_owned()));
        assert_eq!(given.others, others);

        // Nor is a line under the one that a field has.
        let lines = "name: a\nmodel: \"x\\ny\"\ndescription: \"x\\ny\"";
        let given = Given::read(&its, &start(&its, &header(lines)));
        assert_eq!(given.texts.get(&Part::Model), None);
        assert_eq!(given.others, [("model".into(), "x\ny".into())]);

        let toml = rules(RoleFormat::Toml);
        let given = Given::read(&toml, &start(&toml, "name = 'a'\nwords = 'Do it.'\n"));
        assert_eq!(given.texts[&Part::Instructions], "Do it.");
        assert_eq!(given.others, []);
    }

    #[test]
    fn the_names_of_tools_are_read_in_each_way_they_are_written() {
        let its = rules(RoleFormat::Markdown);
        for (written, names, has) in [
            (
                "tools: Read, Bash(a, b(c)),",
                Some("Read\nBash(a, b(c))"),
                true,
            ),
            ("tools:\n  - Read\n  - 12", Some("Read\n12"), true),
            ("tools: []", Some(""), true),
            ("tools:", Some(""), true),
            ("tools: Bash(a, b", None, false),
            ("tools: [[a]]", None, false),
            ("tools: [\"a\\nb\"]", None, false),
            ("model: x", Some(""), false),
        ] {
            let given = Given::read(&its, &start(&its, &header(written)));
            let text = given.texts.get(&Part::Tools).map(|it| &**it);
            assert_eq!((text, given.has_tools), (names, has), "{written}");
        }
    }

    #[test]
    fn only_what_is_another_is_asked_for() {
        let its = rules(RoleFormat::Markdown);
        let lines = "name: a\ndescription: x\nmodel: fast\ntools: [Read, 12]";
        let start = start(&its, &header(lines));
        let given = Given::read(&its, &start);
        let ask = |changed: &[(Part, &str)], has_tools: bool| {
            let mut now = given.texts.clone();
            now.extend(changed.iter().map(|(part, text)| (*part, (*text).into())));
            given.asked(&its, &start, &now, has_tools)
        };
        let some = |text: &str| Some(RoleValue::Text(text.into()));
        let name = || Some("a".to_owned());
        assert_eq!(ask(&[], true), Ok((name(), vec![], None)));
        // One with nothing is taken out, and not written as an empty text.
        let changed = [(Part::Model, " "), (Part::Description, "y\nz\n")];
        let fields = vec![
            ("description".to_owned(), some("y\nz")),
            ("model".to_owned(), None),
        ];
        assert_eq!(ask(&changed, true), Ok((name(), fields, None)));
        for (names, has, value) in [
            ("Read\n\n12\nEdit", true, Some(vec!["Read", "#", "Edit"])),
            // An empty list is not the same as none.
            ("", true, Some(vec![])),
            ("Read\n12", false, None),
        ] {
            let value = value.map(|names| {
                let names = names.into_iter().map(|it| match it {
                    "#" => RoleValue::Other("12".into()),
                    name => RoleValue::Text(name.into()),
                });
                RoleValue::List(names.collect())
            });
            let (_, fields, _) = ask(&[(Part::Tools, names)], has).unwrap();
            assert_eq!(fields, [("tools".to_owned(), value)]);
        }
        for (colour, is_one) in [
            ("#1a2B3c", true),
            ("red", false),
            ("#12345", false),
            ("", true),
        ] {
            assert_eq!(
                ask(&[(Part::Colour, colour)], true).is_ok(),
                is_one,
                "{colour}"
            );
        }
        let words = ask(&[(Part::Instructions, "Now.")], true).unwrap().2;
        assert_eq!(words.as_deref(), Some("Now.\n"));
    }
}
