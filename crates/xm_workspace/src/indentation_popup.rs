//! The popup of the indentation item of the status bar: how the language of the active file
//! is indented, to choose it. The choice is a setting of that language.

use std::collections::BTreeSet;
use std::sync::Arc;

use gpui::{AnyElement, App, Context, SharedString, Window, div, prelude::*, px};
use xm_text::Indentation;

use crate::{GrammarRegistry, Notification, NotificationLevel, Workspace, notify};

/// What can be chosen for the active file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct IndentationChoices {
    /// The id of the language it is for, and what the language is called.
    pub(crate) language: Arc<str>,
    pub(crate) language_name: SharedString,
    /// How wide a tab is in the file.
    pub(crate) tab_size: usize,
    pub(crate) current: Indentation,
}

impl IndentationChoices {
    /// The usual ones, and how the file is indented if that is none of them.
    pub(crate) fn all(&self) -> Vec<Indentation> {
        let mut counts = BTreeSet::from([2, 4, 8]);
        if let Indentation::Spaces(count) = self.current {
            counts.insert(count);
        }
        let spaces = counts.into_iter().map(Indentation::Spaces);
        spaces.chain([Indentation::Tab]).collect()
    }
}

/// How an indentation is called in the status bar.
pub(crate) fn indentation_name(indentation: Indentation) -> SharedString {
    match indentation {
        Indentation::Tab => "Tab".into(),
        Indentation::Spaces(1) => "1 space".into(),
        Indentation::Spaces(count) => format!("{count} spaces").into(),
    }
}

impl Workspace {
    /// `None` if the active file is in no known language, which can have no settings.
    pub(crate) fn indentation_choices(&self, cx: &App) -> Option<IndentationChoices> {
        let editor = self.active_editor(cx)?.read(cx);
        let document = editor.document().read(cx);
        let language = document.language()?.clone();
        let grammars = cx.try_global::<GrammarRegistry>();
        let name = grammars.and_then(|grammars| grammars.language_name(&language));
        Some(IndentationChoices {
            language_name: name.unwrap_or(&language).to_owned().into(),
            language,
            tab_size: editor.options().tab_size,
            current: document.indentation(),
        })
    }

    fn choose_indentation(
        &mut self,
        language: &str,
        chosen: Indentation,
        tab_size: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_status_popup(window, cx);
        let set = xm_editor::set_language_indentation(language, chosen, tab_size, window, cx);
        if let Err(reason) = set {
            let text = format!("The indentation was not changed: {reason}");
            notify(
                Notification::new(NotificationLevel::Error, "Settings", text),
                cx,
            );
        }
    }

    /// What the popup shows.
    pub(crate) fn indentation_lines(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let colors = xm_theme::colors(cx);
        let heading = div().px(px(10.0)).py_1().text_color(colors.text_muted);
        let row = |name: String, cx: &App| {
            let selector = name.clone();
            xm_theme::popup_row(false, cx)
                .id(SharedString::from(name))
                .debug_selector(move || selector)
                .py_1()
                .gap_2()
                .hover(|row| row.bg(colors.list_selection_background))
        };
        let mut lines = Vec::new();
        match self.indentation_choices(cx) {
            None => lines.push(heading.child("No known language").into_any_element()),
            Some(choices) => {
                let title = format!("{} Code Style", choices.language_name);
                lines.push(heading.child(title).into_any_element());
                for one in choices.all() {
                    let (name, label) = match one {
                        Indentation::Tab => ("tab".into(), format!("Tab ({})", choices.tab_size)),
                        Indentation::Spaces(count) => {
                            (count.to_string(), indentation_name(one).to_string())
                        }
                    };
                    let is_current = one == choices.current;
                    let mark = if is_current { "\u{2713}" } else { "" };
                    let (language, tab_size) = (choices.language.clone(), choices.tab_size);
                    let choose = cx.listener(move |this, _, window, cx| {
                        this.choose_indentation(&language, one, tab_size, window, cx)
                    });
                    let row = row(format!("indentation-{name}"), cx).on_click(choose);
                    let row = row.child(div().w(px(12.0)).child(mark)).child(label);
                    lines.push(row.into_any_element());
                }
            }
        }
        let separator = div().h(px(1.0)).my_1().bg(colors.elevated_border);
        lines.push(separator.into_any_element());
        let configure = cx.listener(|this, _, window, cx| {
            this.close_status_popup(window, cx);
            // What the settings of the indentation have in common.
            this.open_settings_at("indent", window, cx);
        });
        let row = row("indentation-configure".into(), cx).on_click(configure);
        let row = row.child(div().w(px(12.0))).child("Configure Indents...");
        lines.push(row.into_any_element());
        lines
    }
}
