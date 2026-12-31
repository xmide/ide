//! The files of settings of agents that a project has, as [`Value`]: what is looked for in them is the same
//! in each form (`agent_chat/project_commands.rs`).

use std::path::Path;

use serde_json::Value;

/// All of the text of `file`, whose ending says what it is: TOML, or else JSON. Nothing of an empty one.
///
/// # Errors
/// Why it cannot be read, without a word of what is in it, which can be a secret.
pub(crate) fn settings_in(text: &str, file: &Path) -> Result<Value, String> {
    let text = text.trim_start_matches('\u{feff}');
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    let not_right = |form: &str, line: usize| format!("it is not {form}: line {line} is not right");
    if file.extension().is_some_and(|it| it == "toml") {
        return toml::from_str(text).map_err(|error| {
            let start = error.span().map_or(0, |it| it.start).min(text.len());
            let before = &text.as_bytes()[..start];
            not_right("TOML", before.iter().filter(|it| **it == b'\n').count() + 1)
        });
    }
    serde_json::from_str(text).map_err(|error| not_right("JSON", error.line()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_ending_says_what_it_is() {
        let read = |text: &str, file: &str| settings_in(text, Path::new(file));
        let its = json!({"a": {"b": "c"}, "d": [{"e": true}, {"e": 1}]});
        assert_eq!(read(&its.to_string(), "a.json"), Ok(its.clone()));
        let toml = "\u{feff}# no\na.b = 'c'\n[[d]]\ne = true\n[[d]]\ne = 1";
        assert_eq!(read(toml, "a.toml"), Ok(its));
        for file in ["a.toml", "a.json"] {
            assert_eq!(read(" \n", file), Ok(Value::Null));
        }
        let why = |line| Err(format!("it is not TOML: line {line} is not right"));
        assert_eq!(read("a = 1\nhush", "a.toml"), why(2));
        // A key twice is an error there, and no way to show another value than the one that counts.
        assert_eq!(read("a = 1\n\na = 2", "a.toml"), why(3));
        assert!(read(toml, "a.json").is_err());
    }
}
