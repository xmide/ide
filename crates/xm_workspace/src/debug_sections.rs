//! How the Debug panel looks: its sections, each with a header that folds it, and the
//! colours of what the variables have.

use gpui::{AnyElement, App, Context, FontWeight, Hsla, div, prelude::*, px};
use xm_icons::{Icon, icon};
use xm_theme::{OneLine, ThemeColors};

use crate::DebugPanel;

/// The parts of the panel, in their order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Section {
    Run,
    Sessions,
    Variables,
    CallStack,
    Breakpoints,
}

impl Section {
    fn title(self) -> &'static str {
        match self {
            Self::Run => "RUN",
            Self::Sessions => "DEBUGGING",
            Self::Variables => "VARIABLES",
            Self::CallStack => "CALL STACK",
            Self::Breakpoints => "BREAKPOINTS",
        }
    }

    /// What tests find its header as.
    fn name(self) -> &'static str {
        match self {
            Self::Run => "debug-section-run",
            Self::Sessions => "debug-section-sessions",
            Self::Variables => "debug-section-variables",
            Self::CallStack => "debug-section-call-stack",
            Self::Breakpoints => "debug-section-breakpoints",
        }
    }
}

impl DebugPanel {
    pub(crate) fn is_folded(&self, section: Section) -> bool {
        self.folded.contains(&section)
    }

    /// The header of a section, which a click folds or opens, with its buttons at the end;
    /// and under it, unless it is folded, what is in it. They go straight in the panel: the
    /// height of the variables is a part of its height.
    pub(crate) fn render_section(
        &self,
        section: Section,
        buttons: Vec<AnyElement>,
        content: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let colors = xm_theme::colors(cx);
        let is_folded = self.is_folded(section);
        let mark = match is_folded {
            true => Icon::ChevronRight,
            false => Icon::ChevronDown,
        };
        let fold = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            match this.folded.iter().position(|it| *it == section) {
                Some(index) => drop(this.folded.remove(index)),
                None => this.folded.push(section),
            }
            cx.notify();
        });
        let header = div()
            .id(section.name())
            .debug_selector(move || section.name().into())
            .h(px(28.0))
            .border_t_1()
            .border_color(colors.border)
            .pl_1()
            .pr_1()
            .flex()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .hover(|header| header.bg(colors.list_selection_background))
            .on_click(fold)
            .child(icon(mark, px(14.0), colors.text_muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .one_line()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(section.title()),
            )
            .children(buttons);
        let mut section = vec![header.into_any_element()];
        if !is_folded {
            section.extend(content);
            section.push(div().h_1().into_any_element());
        }
        section
    }
}

/// The colour of a value, by how the adapter writes it, which is much the same in every
/// language: a text in quotes, a number, a word for yes, no or nothing. `None` for any
/// other, as what a structure has in short.
pub(crate) fn value_color(value: &str, colors: &ThemeColors) -> Option<Hsla> {
    const WORDS: [&str; 10] = [
        "true",
        "false",
        "null",
        "nil",
        "none",
        "nullptr",
        "undefined",
        "nan",
        "inf",
        "infinity",
    ];
    let value = value.trim();
    // `"text"`, `b'bytes'`, and a character as lldb writes it: `U+0078 U'x'`.
    let quote = value.find(['"', '\'', '`']);
    let is_prefix = |at: usize| at <= 2 && value[..at].chars().all(|it| it.is_ascii_alphabetic());
    if quote.is_some_and(is_prefix) || (value.starts_with("U+") && quote.is_some()) {
        return Some(colors.syntax.string);
    }
    // One of Go has its type before: `error nil`.
    if value.ends_with(" nil") {
        return Some(colors.syntax.keyword);
    }
    let mut parts = value.split_whitespace();
    let first = parts.next()?.trim_start_matches(['-', '+']);
    // `97 'a'` is a character for some. But what a pointer goes to can follow its address.
    if parts.next().is_some_and(|next| !next.starts_with('\'')) {
        return None;
    }
    if WORDS.contains(&first.to_lowercase().as_str()) {
        return Some(colors.syntax.keyword);
    }
    is_number(first).then_some(colors.syntax.number)
}

/// Whether it is a number with no sign: `42`, `1.5e-3`, `0x7f`, `1_000u64`; not an address
/// of a network, a date or a range.
fn is_number(text: &str) -> bool {
    let mut before = ' ';
    let is_part = |it: char| {
        let is_exponent = matches!(before, 'e' | 'E');
        before = it;
        it.is_ascii_alphanumeric() || "._".contains(it) || ("+-".contains(it) && is_exponent)
    };
    let start = text.strip_prefix('.').unwrap_or(text);
    start.starts_with(|it: char| it.is_ascii_digit())
        && text.matches('.').count() <= 1
        && text.chars().all(is_part)
}

/// The colour of the name of a variable.
pub(crate) fn name_color(cx: &App) -> Hsla {
    xm_theme::colors(cx).syntax.attribute
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_has_the_colour_of_what_it_looks_like() {
        let colors = xm_theme::Theme::dark().colors;
        let (string, number, word) = (
            Some(colors.syntax.string),
            Some(colors.syntax.number),
            Some(colors.syntax.keyword),
        );
        let expected = [
            ("\"two words\"", string),
            ("'a'", string),
            ("42", number),
            ("-1.5e3", number),
            ("0x00007ff7", number),
            ("1_000u64", number),
            ("97 'a'", number),
            ("true", word),
            ("None", word),
            ("undefined", word),
            ("Point { x: 1 }", None),
            ("size=1", None),
            ("0x00007ff7 {x:1}", None),
            ("{x:1}", None),
            ("127.0.0.1:80", None),
            ("127.0.0.1", None),
            ("2026-12-25", None),
            ("0..10", None),
            ("b'bytes'", string),
            ("U+0078 U+0078 U'x'", string),
            ("(1, \"Ada\")", None),
            (".5", number),
            ("2.5e-3", number),
            ("error nil", word),
            ("-Infinity", word),
            ("Nonexistent", None),
            ("", None),
        ];
        for (value, color) in expected {
            assert_eq!(value_color(value, &colors), color, "{value}");
        }
    }
}
