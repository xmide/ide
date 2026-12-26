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

mod file_icons;
mod icon_theme;

use std::borrow::Cow;

use gpui::{AssetSource, Hsla, Pixels, Result, SharedString, Styled, Svg, svg};

pub use file_icons::{FileIcon, Picture, file_icon, folder_icon};
pub use icon_theme::{IconTheme, IconThemeSources, ReadIconTheme, ThemeIcon};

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
    FileDiff "file-diff",
    History "history",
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
    UndoDot "undo-dot",
    StepBack "step-back",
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
    // What is done with source control.
    Undo2 "undo-2",
    Check "check",
    GitMerge "git-merge",
    GitCommitHorizontal "git-commit-horizontal",
    Tag "tag",
    CloudUpload "cloud-upload",
    CloudDownload "cloud-download",
    Archive "archive",
    Trash2 "trash-2",
}

/// An icon in a square of `size`, in `color`: one of the theme's.
pub fn icon(icon: Icon, size: Pixels, color: Hsla) -> Svg {
    svg()
        .path(icon.path())
        .flex_none()
        .size(size)
        .text_color(color)
}

/// The files of the icons and of the pictures of files, for
/// [`gpui::Application::with_assets`].
pub struct IconAssets;

impl AssetSource for IconAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let icon = Icon::ALL.iter().find(|icon| icon.path() == path);
        let of_file = || FileIcon::ALL.iter().find(|icon| icon.path() == path);
        let file = icon.map(|icon| icon.file());
        let of_light = || {
            file_icons::LIGHT
                .iter()
                .find(|(_, light, _)| *light == path)
        };
        Ok(file
            .or_else(|| of_file().map(|icon| icon.file()))
            .or_else(|| of_light().map(|(_, _, file)| *file))
            .map(Cow::Borrowed))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let paths = Icon::ALL.iter().map(|icon| icon.path());
        let paths = paths.chain(FileIcon::ALL.iter().map(|icon| icon.path()));
        let paths = paths.chain(file_icons::LIGHT.iter().map(|(_, light, _)| *light));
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

    #[test]
    fn every_picture_of_a_file_is_found_by_its_path_and_draws_in_a_row() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/file_icons");
        let files = std::fs::read_dir(folder).unwrap().count();
        assert_eq!(
            files,
            FileIcon::ALL.len() + file_icons::LIGHT.len() + 1,
            "each file is named, and the licence"
        );
        let light = file_icons::LIGHT.iter().map(|(icon, ..)| (icon, true));
        for (icon, is_light) in FileIcon::ALL.iter().map(|icon| (icon, false)).chain(light) {
            let path = icon.path_in(is_light);
            assert_eq!(
                path != icon.path(),
                is_light,
                "{icon:?} has its own for light"
            );
            let file = IconAssets.load(path).unwrap().expect("a file");
            let drawing = usvg::Tree::from_data(&file, &usvg::Options::default()).unwrap();
            // As small as in a row of the Explorer.
            let mut pixels = tiny_skia::Pixmap::new(16, 16).unwrap();
            let size = drawing.size();
            let in_place =
                tiny_skia::Transform::from_scale(16.0 / size.width(), 16.0 / size.height());
            resvg::render(&drawing, in_place, &mut pixels.as_mut());
            let drawn = pixels.pixels().iter().filter(|it| it.alpha() > 127).count();
            assert!(drawn > 20, "{icon:?} draws {drawn} pixels");
        }
        let all = IconAssets.list("file_icons/").unwrap();
        assert_eq!(all.len(), FileIcon::ALL.len() + file_icons::LIGHT.len());
    }
}
