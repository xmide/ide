//! `contributes.suggestions`: the plugin suggests what to write next (decision-126).

use std::collections::HashSet;

use serde::Deserialize;

use super::{Capability, ManifestError, check_local_id, invalid};

/// The files the plugin suggests text in, while the user writes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SuggestionsContribution {
    /// The ids of languages, whichever plugin declares them. Empty for every file.
    pub languages: Vec<String>,
}

impl SuggestionsContribution {
    /// Whether the plugin is asked about files written in `language`, if the IDE knows a
    /// language for them.
    #[must_use]
    pub fn suggests_in(&self, language: Option<&str>) -> bool {
        let is_its = |language: &str| self.languages.iter().any(|id| id == language);
        self.languages.is_empty() || language.is_some_and(is_its)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawSuggestions {
    languages: Option<Vec<String>>,
}

/// Checks the suggestions of a manifest that declares `capabilities`.
pub(super) fn check_suggestions(
    raw: RawSuggestions,
    capabilities: &[Capability],
) -> Result<SuggestionsContribution, ManifestError> {
    if !capabilities.contains(&Capability::Text) {
        let message = "contributes.suggestions needs the capability 'text'";
        return Err(invalid("capabilities", message));
    }
    let languages = match raw.languages {
        Some(languages) if languages.is_empty() => {
            let message = "must name a language, or be left out for every file";
            return Err(invalid("contributes.suggestions.languages", message));
        }
        languages => languages.unwrap_or_default(),
    };
    let mut seen = HashSet::new();
    for (at, id) in languages.iter().enumerate() {
        let field = format!("contributes.suggestions.languages[{at}]");
        check_local_id(field, id, &mut seen)?;
    }
    Ok(SuggestionsContribution { languages })
}

#[cfg(test)]
mod tests {
    use super::super::{Manifest, ManifestError};

    const HEAD: &str = "id = \"acme.guess\"\nname = \"Guess\"\nversion = \"1.0.0\"\n\
                        api_version = \"0.1\"\nentry = \"guess.wasm\"\n";

    fn parse(capabilities: &str, suggestions: &str) -> Result<Manifest, ManifestError> {
        Manifest::parse(&format!(
            "{HEAD}capabilities = [{capabilities}]\n[contributes.suggestions]\n{suggestions}\n"
        ))
    }

    #[test]
    fn suggestions_are_for_some_languages_or_for_every_file() {
        let of = |languages: &str| parse("\"text\"", languages).unwrap().suggestions.unwrap();
        let every = of("");
        assert!(every.suggests_in(None) && every.suggests_in(Some("rust")));
        let some = of("languages = [\"rust\", \"go\"]");
        assert_eq!(some.languages, ["rust", "go"]);
        assert!(some.suggests_in(Some("go")));
        assert!(!some.suggests_in(None) && !some.suggests_in(Some("toml")));
        assert_eq!(Manifest::parse(HEAD).unwrap().suggestions, None);
    }

    #[test]
    fn wrong_suggestions_are_refused_with_their_field() {
        let field = |capabilities: &str, suggestions: &str| match parse(capabilities, suggestions)
            .unwrap_err()
        {
            ManifestError::Invalid { field, .. } => field,
            other => panic!("{other}"),
        };
        // The user is told that it is given the text of what they write.
        assert_eq!(field("\"process\"", ""), "capabilities");
        let languages = "contributes.suggestions.languages";
        assert_eq!(field("\"text\"", "languages = []"), languages);
        let twice = field("\"text\"", "languages = [\"go\", \"go\"]");
        assert_eq!(twice, format!("{languages}[1]"));
        let without_code = HEAD.replace("entry = \"guess.wasm\"\n", "");
        let without_code =
            format!("{without_code}capabilities = [\"text\"]\n[contributes.suggestions]\n");
        let refused = Manifest::parse(&without_code).unwrap_err().to_string();
        assert!(
            refused.contains("entry: contributes.suggestions"),
            "{refused}"
        );
    }
}
