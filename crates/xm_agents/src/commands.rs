//! The commands that an agent has in a session, as it said them last. One is run by a prompt that
//! starts with `/` and its name, which is text as any other.

use std::collections::HashSet;

use serde_json::Value;

use crate::content::{HELD, take, take_list, take_text};

/// How many are kept, and how much of them, in bytes.
const MOST: usize = 1000;
const MAX_SIZE: usize = 1024 * 1024;

/// Something that the agent does when a prompt starts with its name. All of it is in the words of
/// the agent, and can be anything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentCommand {
    /// Without the `/`. Unique among those of the session.
    pub name: String,
    pub description: String,
    /// What to write after the name, if it takes something.
    pub hint: Option<String>,
}

#[derive(Default)]
pub struct AgentCommands {
    list: Vec<AgentCommand>,
    left_out: usize,
    revision: u64,
}

impl AgentCommand {
    fn read(mut said: Value) -> Option<Self> {
        let input = take(&mut said, "input");
        Some(Self {
            name: take_text(&mut said, "name")?,
            description: take_text(&mut said, "description").unwrap_or_default(),
            hint: input.and_then(|mut it| take_text(&mut it, "hint")),
        })
    }

    fn size(&self) -> usize {
        let hint = self.hint.as_ref().map_or(0, String::len);
        HELD + self.name.len() + self.description.len() + hint
    }
}

impl AgentCommands {
    /// In the order of the agent.
    pub fn list(&self) -> &[AgentCommand] {
        &self.list
    }

    /// How many more it said, for which there was no room, or with the name of another.
    pub fn left_out(&self) -> usize {
        self.left_out
    }

    /// Another one each time that something here changes.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Takes an update of the agent's, if it is of these: they take the place of all there were.
    pub(crate) fn hear(&mut self, update: &mut Value) -> bool {
        if update["sessionUpdate"] != "available_commands_update" {
            return false;
        }
        let said = take_list(update, "availableCommands").unwrap_or_default();
        let (mut names, mut room, mut left_out) = (HashSet::new(), MAX_SIZE, 0);
        let mut list = Vec::new();
        for command in said.into_iter().filter_map(AgentCommand::read) {
            let has_room = list.len() < MOST && command.size() <= room;
            if has_room && names.insert(command.name.clone()) {
                room -= command.size();
                list.push(command);
            } else {
                left_out += 1;
            }
        }
        if (&list, left_out) != (&self.list, self.left_out) {
            (self.list, self.left_out) = (list, left_out);
            self.revision += 1;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_there_is_is_what_was_said_last() {
        let mut commands = AgentCommands::default();
        let mut hear = |said: Value| {
            let mut update = json!({"sessionUpdate": "available_commands_update"});
            update["availableCommands"] = said;
            assert!(commands.hear(&mut update));
            let names = commands.list().iter().map(|it| match &it.hint {
                Some(hint) => format!("{}({hint}): {}", it.name, it.description),
                None => format!("{}: {}", it.name, it.description),
            });
            let names = names.collect::<Vec<_>>().join(", ");
            (names, commands.left_out(), commands.revision())
        };
        let web = json!({"name": "web", "description": "Search", "input": {"hint": "what"}});
        let test = json!({"name": "test", "description": "Run", "input": null});
        // What is none is not counted, a second one with the same name is.
        let same = json!({"name": "web", "description": "Another"});
        let said = json!([web, test, 3, {"description": "no name"}, same]);
        let expected = "web(what): Search, test: Run".to_owned();
        assert_eq!(hear(said.clone()), (expected.clone(), 1, 1));
        assert_eq!(hear(said), (expected, 1, 1), "the same again");
        assert_eq!(hear(json!([{"name": "new"}])), ("new: ".into(), 0, 2));
        assert_eq!(hear(Value::Null), (String::new(), 0, 3));
        let many: Vec<_> = (0..1200)
            .map(|it| json!({"name": it.to_string()}))
            .collect();
        assert_eq!(hear(many.into()).1, 200);
        let large = json!({"name": "large", "description": "x".repeat(MAX_SIZE)});
        assert_eq!(hear(json!([large, test])), ("test: Run".into(), 1, 5));

        let mut other = json!({"sessionUpdate": "current_mode_update"});
        assert!(!commands.hear(&mut other));
    }
}
