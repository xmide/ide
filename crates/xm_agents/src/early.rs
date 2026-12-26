//! What an agent says of a session before it has answered that it made it.

use serde_json::Value;

/// How much is kept, in bytes of the messages.
const MAX_SIZE: usize = 4 * 1024 * 1024;

/// The updates of sessions that are not known, in the order they came. They may be of one that
/// is being made.
#[derive(Default)]
pub(crate) struct EarlyUpdates {
    updates: Vec<Early>,
    size: usize,
}

struct Early {
    /// The agent's name for the session.
    session: String,
    update: Value,
    size: usize,
}

impl EarlyUpdates {
    /// Keeps an update, if there is room for it.
    pub fn keep(&mut self, session: String, update: Value) {
        let size = session.len() + update.to_string().len();
        if self.size + size <= MAX_SIZE {
            self.size += size;
            self.updates.push(Early {
                session,
                update,
                size,
            });
        }
    }

    /// Takes out those of a session.
    pub fn take(&mut self, session: &str) -> Vec<Value> {
        let updates = std::mem::take(&mut self.updates).into_iter();
        let (its, others): (Vec<_>, Vec<_>) = updates.partition(|it| it.session == session);
        self.size -= its.iter().map(|it| it.size).sum::<usize>();
        self.updates = others;
        its.into_iter().map(|it| it.update).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_taken_out_makes_room() {
        let mut early = EarlyUpdates::default();
        let half = Value::from("x".repeat(MAX_SIZE / 2 - 100));
        for session in ["a", "b", "c"] {
            early.keep(session.into(), half.clone());
        }
        assert!(early.take("c").is_empty(), "there was room for it");
        assert_eq!(early.take("a"), std::slice::from_ref(&half));
        early.keep("c".into(), half.clone());
        assert_eq!(early.take("c"), std::slice::from_ref(&half));
        assert_eq!(early.take("b"), [half]);
        assert_eq!(early.size, 0);
    }
}
