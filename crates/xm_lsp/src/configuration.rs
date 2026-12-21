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

/// The settings `over` laid over those of `base`: where both have an object under a name it is
/// made of both, and anything else of `over` is in place of what `base` has there.
pub fn settings_over(mut base: Value, over: &Value) -> Value {
    match (&mut base, over) {
        (Value::Object(under), Value::Object(over)) => {
            for (name, value) in over {
                let old = under.remove(name).unwrap_or_default();
                under.insert(name.clone(), settings_over(old, value));
            }
            base
        }
        _ => over.clone(),
    }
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

    #[test]
    fn settings_are_laid_over_others_object_by_object() {
        let base = json!({"a": {"b": 1, "c": [1, 2]}, "d": {"e": 1}, "f": true});
        let over = json!({"a": {"c": [3], "g": {"h": 1}}, "d": null, "i": "new"});
        let both = json!({
            "a": {"b": 1, "c": [3], "g": {"h": 1}},
            "d": null,
            "f": true,
            "i": "new",
        });
        assert_eq!(settings_over(base.clone(), &over), both);
        assert_eq!(settings_over(base.clone(), &json!({})), base);
    }
}
