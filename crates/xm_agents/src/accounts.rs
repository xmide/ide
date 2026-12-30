//! Who the user is signed in to an agent as, as the agent says it in `auth/status` and its update:
//! the names of the account and the address of the user. Only for showing them.
//!
//! It is private. [`Auth`](crate::Auth) alone holds it, while the agent runs and says that the user
//! is signed in. Whoever shows it has a [`Weak`](std::sync::Weak), and shows it no longer than that
//! is there. What is printed of it has no name.

use std::fmt;

use serde_json::Value;

use crate::child::cut;

/// How many are kept: an agent can use one for each provider of models.
const MOST: usize = 4;
/// How much is kept of a text, in bytes.
const TEXT_LENGTH: usize = 400;

/// The accounts that the agent uses.
#[derive(PartialEq, Eq)]
pub struct Accounts(Vec<Account>);

/// One of them, in the words of the agent, as they came.
#[derive(PartialEq, Eq)]
pub struct Account {
    /// What it is, as the name of a plan or that a key is used.
    pub label: String,
    /// The address of the user, the team or company, their name, and what more is said of the
    /// account.
    pub email: Option<String>,
    pub organization: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
}

impl Accounts {
    /// Reads those of a status. One that is there and not used is left out: the user is not signed
    /// out of it, nor is it what they work with. `None` if there is nothing to show.
    pub(crate) fn read(status: &Value) -> Option<Self> {
        let all = status["accounts"].as_array()?;
        let is_used = |it: &&Value| it["active"] == true;
        let used = all.iter().filter(is_used).filter_map(Account::read);
        let mut used: Vec<_> = used.take(MOST).collect();
        if used.is_empty() {
            // The agent does not have to say which it uses.
            let is_unsaid = |it: &&Value| !it["active"].is_boolean();
            let unsaid = all.iter().filter(is_unsaid).filter_map(Account::read);
            used = unsaid.take(MOST).collect();
        }
        (!used.is_empty()).then_some(Self(used))
    }

    /// At least one.
    pub fn all(&self) -> &[Account] {
        &self.0
    }
}

impl Account {
    fn read(account: &Value) -> Option<Self> {
        let text = |name: &str| {
            let text = account[name].as_str()?.trim();
            (!text.is_empty()).then(|| cut(text.to_owned(), TEXT_LENGTH))
        };
        Some(Self {
            label: text("label")?,
            email: text("email"),
            organization: text("organization"),
            name: text("name"),
            description: text("description"),
        })
    }
}

impl fmt::Debug for Accounts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Accounts")
    }
}

impl fmt::Debug for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Account")
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn labels(accounts: Value) -> Vec<String> {
        let read = Accounts::read(&json!({"state": "authenticated", "accounts": accounts}));
        let read = read.iter().flat_map(Accounts::all);
        read.map(|it| it.label.clone()).collect()
    }

    #[test]
    fn those_that_the_agent_uses_are_read() {
        let one = json!({"label": " Pro ", "active": true, "email": "a@b.c", "organization": "",
            "name": null, "description": 3, "_meta": {"plan": "pro"}});
        let read = Accounts::read(&json!({"accounts": [one]})).unwrap();
        let account = &read.all()[0];
        assert_eq!(
            (&*account.label, account.email.as_deref()),
            ("Pro", Some("a@b.c"))
        );
        let others = [&account.organization, &account.name, &account.description];
        assert_eq!(others, [&None; 3]);

        let kept = json!({"label": "kept", "active": false});
        let unsaid = json!({"label": "unsaid"});
        let used = json!({"label": "used", "active": true});
        assert_eq!(labels(json!([kept, unsaid, used, used])), ["used", "used"]);
        assert_eq!(labels(json!([kept, unsaid])), ["unsaid"]);
        assert_eq!(labels(json!(vec![used; 9])).len(), MOST);
        for nothing in [
            json!([kept]),
            json!([]),
            json!(null),
            json!([{"email": "a@b.c"}, 3]),
        ] {
            assert!(labels(nothing).is_empty());
        }
    }

    #[test]
    fn a_long_text_is_cut_and_none_is_printed() {
        let long = "\u{4ed5}".repeat(10_000);
        let read = Accounts::read(&json!({"accounts": [{"label": long, "email": "a@b.c"}]}));
        let read = read.unwrap();
        assert!(read.all()[0].label.len() <= TEXT_LENGTH);
        assert_eq!(format!("{read:?} {:?}", read.all()), "Accounts [Account]");
    }
}
