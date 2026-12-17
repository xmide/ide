//! The icons of the user interface: line drawings, all of one set and drawn the same way.
//!
//! An [`Icon`] is named after its drawing, not after what it is used for, and [`icon`] draws
//! it in any size and colour. The application has to be started with [`IconAssets`], which
//! are built into it; without them an icon leaves its place empty.
//!
//! The files are those of Lucide 1.94.0 (<https://lucide.dev>), unchanged, under the ISC
//! licence, and MIT for some: see `icons/LICENSE`. To add one, copy its file from there and
//! name it here, and in the list of `xm_plugin_api`: plugins use the icons by name
//! (decision-47), so one that is here stays.

use std::borrow::Cow;

use gpui::{AssetSource, Hsla, Pixels, Result, SharedString, Styled, Svg, svg};

/// Names each icon, with its file.
macro_rules! icons {
    ($($name:ident $file:literal,)*) => {
        /// A drawing of the set.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Icon {
            $($name,)*
        }

        impl Icon {
            pub const ALL: &[Self] = &[$(Self::$name,)*];

            /// Its name in Lucide, which plugins call it by.
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$name => $file,)*
                }
            }

            /// The icon with this name, if it is in the set.
            pub fn named(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|icon| icon.name() == name)
            }

            /// What [`IconAssets`] knows it by.
            pub const fn path(self) -> &'static str {
                match self {
                    $(Self::$name => concat!("icons/", $file, ".svg"),)*
                }
            }

            const fn file(self) -> &'static [u8] {
                match self {
                    $(Self::$name => include_bytes!(concat!("../icons/", $file, ".svg")),)*
                }
            }
        }
    };
}

icons! {
    // Panels, and the bottom of the rail.
    Files "files",
    Search "search",
    Bug "bug",
    FlaskConical "flask-conical",
    GitBranch "git-branch",
    Logs "logs",
    Terminal "terminal",
    Ellipsis "ellipsis",
    Plug "plug",
    Sun "sun",
    Moon "moon",
    Settings "settings",
    // The title bar.
    Menu "menu",
    ArrowLeft "arrow-left",
    ArrowRight "arrow-right",
    PanelLeft "panel-left",
    PanelRight "panel-right",
    // Run and debug.
    Play "play",
    Pause "pause",
    StepForward "step-forward",
    RedoDot "redo-dot",
    ArrowDownToDot "arrow-down-to-dot",
    ArrowUpFromDot "arrow-up-from-dot",
    RotateCw "rotate-cw",
    Square "square",
    // Buttons and marks of the docks and the tabs.
    FilePlus "file-plus",
    FolderOpen "folder-open",
    ChevronsDownUp "chevrons-down-up",
    ChevronRight "chevron-right",
    ChevronDown "chevron-down",
    Plus "plus",
    Minus "minus",
    X "x",
    CircleX "circle-x",
    TriangleAlert "triangle-alert",
    Info "info",
}

/// An icon in a square of `size`, in `color`: one of the theme's.
pub fn icon(icon: Icon, size: Pixels, color: Hsla) -> Svg {
    svg()
        .path(icon.path())
        .flex_none()
        .size(size)
        .text_color(color)
}

/// The files of the icons, for [`gpui::Application::with_assets`].
pub struct IconAssets;

impl AssetSource for IconAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let icon = Icon::ALL.iter().find(|icon| icon.path() == path);
        Ok(icon.map(|icon| Cow::Borrowed(icon.file())))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let paths = Icon::ALL.iter().map(|icon| icon.path());
        let inside = paths.filter(|icon| icon.starts_with(path));
        Ok(inside.map(SharedString::from).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use resvg::{tiny_skia, usvg};

    #[test]
    fn every_icon_is_found_by_its_path_and_draws_something() {
        for (index, icon) in Icon::ALL.iter().enumerate() {
            let file = IconAssets.load(icon.path()).unwrap().expect("a file");
            let drawing = usvg::Tree::from_data(&file, &usvg::Options::default()).unwrap();
            let mut pixels = tiny_skia::Pixmap::new(24, 24).unwrap();
            let in_place = tiny_skia::Transform::identity();
            resvg::render(&drawing, in_place, &mut pixels.as_mut());
            let drawn = pixels.pixels().iter().filter(|it| it.alpha() > 0).count();
            assert!(drawn > 10, "{icon:?} draws {drawn} pixels");
            let twice = Icon::ALL[..index].iter().find(|it| it.file() == &*file);
            assert_eq!(twice, None, "{icon:?} is another's file");
        }
        assert!(IconAssets.load("icons/none.svg").unwrap().is_none());
        assert_eq!(IconAssets.list("icons/").unwrap().len(), Icon::ALL.len());
    }
}
