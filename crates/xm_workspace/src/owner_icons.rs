//! The icons of those who contribute something to the IDE, to show who did.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{App, Div, Global, Hsla, Pixels, RenderImage, SharedString, div, img, prelude::*, px};
use xm_theme::Appearance;

/// The icon of an owner of contributions, such as a plugin, for each kind of theme.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnerIcon {
    pub light: Arc<RenderImage>,
    pub dark: Arc<RenderImage>,
}

/// The icons there are, by the id their owners contribute under.
#[derive(Default)]
pub struct OwnerIcons {
    icons: HashMap<Arc<str>, OwnerIcon>,
}

impl Global for OwnerIcons {}

impl OwnerIcons {
    /// Gives `owner` an icon, in place of the one it had.
    pub fn register(&mut self, owner: impl Into<Arc<str>>, icon: OwnerIcon) {
        self.icons.insert(owner.into(), icon);
    }

    /// Forgets the icon of `owner`, as when a plugin is unloaded.
    pub fn unregister_owner(&mut self, owner: &str) {
        self.icons.remove(owner);
    }

    pub fn get(&self, owner: &str) -> Option<&OwnerIcon> {
        self.icons.get(owner)
    }
}

/// What is shown for an owner without an icon: the first letter of its name (decision-40).
fn letter(name: &str) -> SharedString {
    let first = name.trim().chars().next().unwrap_or('?');
    first.to_uppercase().to_string().into()
}

/// The icon of `owner` in a square of `size`, or the first letter of its `name` in `color`,
/// that of the text around it.
pub(crate) fn render_owner_icon(
    owner: &str,
    name: &str,
    size: Pixels,
    color: Hsla,
    cx: &App,
) -> Div {
    let icons = cx.try_global::<OwnerIcons>();
    render_icon(
        icons.and_then(|icons| icons.get(owner)),
        name,
        size,
        color,
        cx,
    )
}

/// The same for an `icon`, if there is one.
pub(crate) fn render_icon(
    icon: Option<&OwnerIcon>,
    name: &str,
    size: Pixels,
    color: Hsla,
    cx: &App,
) -> Div {
    let square = div().flex_none().size(size);
    match icon {
        Some(icon) => square.child(
            img(match xm_theme::theme(cx).appearance {
                Appearance::Dark => icon.dark.clone(),
                Appearance::Light => icon.light.clone(),
            })
            .size_full(),
        ),
        None => square
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.0))
            .border_1()
            .border_color(color.opacity(0.6))
            .text_color(color)
            .text_size(size * 0.7)
            .line_height(size)
            .child(letter(name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_letter_is_the_first_of_the_name_in_upper_case() {
        assert_eq!(letter("rust"), "R");
        assert_eq!(letter(" élan"), "É");
        assert_eq!(letter(""), "?");
    }
}
