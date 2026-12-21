//! The settings a server asks for (`workspace/configuration`).

use serde_json::Value;

/// The answer to a server that asks for its settings: for each item it asks for, in the same
/// order, what `settings` have under the section it names (`python.analysis`: what is under
/// `analysis` of what is under `python`), and null where they have nothing. An item without a
/// section is all of them.
///
/// The place an item is for (`scopeUri`) is not looked at: a server works on one project, and
/// has the same settings in all of it.
pub fn configuration_answer(settings: Option<&Value>, params: &Value) -> Value {
    let items = params["items"].as_array().into_iter().flatten();
    let answers = items.map(|item| {
        let section = item["section"].as_str().unwrap_or_default();
        let mut names = section.split('.').filter(|name| !name.is_empty());
        let found = names.try_fold(settings?, |value, name| value.get(name));
        found.cloned()
    });
    answers.map(Option::unwrap_or_default).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn each_section_asked_for_is_answered_in_order_and_with_null_if_not_set() {
        let settings = json!({
            "python": {"analysis": {"mode": "strict", "paths": ["lib"]}, "path": null},
            "size": 3,
        });
        let asked = json!({"items": [
            {"section": "size"},
            {"scopeUri": "file:///p/a.py", "section": "python.analysis.mode"},
            {"section": "python.analysis"},
            {"section": "python.nothing.here"},
            {"section": "size.of"},
            {"section": "python.path"},
            {},
        ]});
        let expected = json!([
            3,
            "strict",
            {"mode": "strict", "paths": ["lib"]},
            null,
            null,
            null,
            settings,
        ]);
        assert_eq!(configuration_answer(Some(&settings), &asked), expected);
        // Without settings, all is null; and there are as many answers as questions.
        let none = configuration_answer(None, &json!({"items": [{"section": "size"}, {}]}));
        assert_eq!(none, json!([null, null]));
        assert_eq!(configuration_answer(None, &json!({})), json!([]));
    }
}
