//! What an agent does without asking the user first, as its plugin says it (decision-159): told before
//! it is installed and on its page.
//!
//! They are the words of a plugin, and shown as that. Where a plugin says nothing, that is told: it is
//! not known that such an agent asks.

use super::{DeclaredAgent, shown_name};
use crate::shown_folder::seen;

impl DeclaredAgent {
    /// What it does without asking, for the user.
    pub(crate) fn unasked_in_words(&self) -> String {
        let name = shown_name(&self.name);
        match &self.unasked {
            Some(words) => {
                // Nothing of them ends the quotation, to go on as if it were xmide.
                let words = seen(words).replace(['\u{201c}', '\u{201d}'], "\"");
                format!(
                    "What {name} does without asking you, as its plugin says: \u{201c}{words}\u{201d}"
                )
            }
            None if self.key.is_custom() => {
                format!("xmide does not know what {name} does without asking you.")
            }
            None => format!(
                "The plugin of {name} does not say what it does without asking you. It may run \
                 commands and change files."
            ),
        }
    }
}
