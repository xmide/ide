//! The themes the user can choose: the built-in ones and those of their folders, for a menu to
//! list. Choosing one writes it in the user's settings, which put it in use.

use gpui::{Action, App, Global, SharedString};
use xm_settings::{Settings, Value};

use crate::themes::tell;

/// Puts in use the colour theme with this name.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = theme, no_json)]
pub struct ChooseTheme(pub SharedString);

/// Puts in use the icon theme with this name.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = theme, no_json)]
pub struct ChooseIconTheme(pub SharedString);

/// The themes of one sort, by name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThemeList {
    pub built_in: Vec<SharedString>,
    pub of_user: Vec<SharedString>,
    pub in_use: SharedString,
}

/// The themes there are now. A global: what shows them observes it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThemeChoices {
    pub colors: ThemeList,
    pub icons: ThemeList,
}

impl Global for ThemeChoices {}

impl ThemeChoices {
    /// Changes them, and tells the observers if they are others.
    pub(crate) fn update(cx: &mut App, change: impl FnOnce(&mut Self)) {
        let last = cx.try_global::<Self>().cloned().unwrap_or_default();
        let mut now = last.clone();
        change(&mut now);
        if now != last || !cx.has_global::<Self>() {
            cx.set_global(now);
        }
    }
}

/// Writes what the user chose in their settings.
pub(crate) fn write_choice(values: &[(&str, &str)], cx: &mut App) {
    let Some(settings) = Settings::global(cx) else {
        return;
    };
    let written = settings.update(cx, |settings, cx| {
        let mut values = values.iter();
        values.try_for_each(|(key, value)| {
            settings.set(key, Some(&Value::Text((*value).into())), None, cx)
        })
    });
    if let Err(reason) = written {
        tell(format!("The theme could not be chosen: {reason}."), cx);
    }
}
