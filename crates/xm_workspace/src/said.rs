//! What a question of xmide says ([`crate::ssh_question::Words`]): its lines, some of which have a look
//! of their own, so that the eye finds what is to be read before a yes.

use std::fmt::{self, Display, Formatter};
use std::ops::Deref;

use gpui::SharedString;

/// How a line looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineLook {
    Plain,
    /// Says what the words under it are.
    Label,
    /// Where it comes from, and the like.
    Small,
}

/// Parts with an empty line between them. A text without looks is one of these too.
#[derive(Clone, Debug, Default)]
pub(crate) struct Said {
    text: SharedString,
    /// The lines that are not plain, by their number.
    looks: Vec<(usize, LineLook)>,
}

impl Said {
    /// `words` of somebody else, under a `label` of xmide. Both are one line.
    pub fn labelled(label: &str, words: &str) -> Self {
        Self {
            text: format!("{label}\n{words}").into(),
            looks: vec![(0, LineLook::Label)],
        }
    }

    pub fn small(line: String) -> Self {
        Self {
            text: line.into(),
            looks: vec![(0, LineLook::Small)],
        }
    }

    /// This, and `next` under it.
    pub fn then(self, next: impl Into<Self>) -> Self {
        let next = next.into();
        let (first, second) = (self.text.trim(), next.text.trim());
        if first.is_empty() || second.is_empty() {
            return if first.is_empty() { next } else { self };
        }
        let before = first.split('\n').count() + 1;
        let looks = next.looks.into_iter();
        let looks = looks.map(|(line, look)| (before + line, look));
        Self {
            text: format!("{first}\n\n{second}").into(),
            looks: self.looks.into_iter().chain(looks).collect(),
        }
    }

    /// Without the empty ones at its start and its end.
    pub fn lines(&self) -> impl Iterator<Item = (LineLook, &str)> {
        self.text.trim().split('\n').enumerate().map(|(at, line)| {
            let look = self.looks.iter().find(|it| it.0 == at);
            (look.map_or(LineLook::Plain, |it| it.1), line.trim_end())
        })
    }
}

impl<T: Into<SharedString>> From<T> for Said {
    fn from(text: T) -> Self {
        Self {
            text: text.into(),
            looks: Vec::new(),
        }
    }
}

impl Display for Said {
    fn fmt(&self, to: &mut Formatter<'_>) -> fmt::Result {
        to.write_str(self)
    }
}

impl Deref for Said {
    type Target = str;

    fn deref(&self) -> &str {
        &self.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_keeps_its_look_whatever_is_before_it() {
        let said = Said::default()
            .then("\nOne.\nTwo.\n")
            .then("")
            .then(Said::labelled("What it is:", "\u{201c}A thing.\u{201d}"))
            .then("Three.")
            .then(Said::small("Four.".into()));
        let lines: Vec<_> = said.lines().collect();
        let plain = |line| (LineLook::Plain, line);
        assert_eq!(
            lines,
            [
                plain("One."),
                plain("Two."),
                plain(""),
                (LineLook::Label, "What it is:"),
                plain("\u{201c}A thing.\u{201d}"),
                plain(""),
                plain("Three."),
                plain(""),
                (LineLook::Small, "Four."),
            ]
        );
        assert!(said.starts_with("One.") && said.ends_with("Four."));
    }
}
