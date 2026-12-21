//! The pictures of files: a logo for each of the most used kinds, known by the file's name
//! (decision-55).
//!
//! A table from names to pictures is data and not what a language does, so it is here and
//! not in a plugin: files are recognised with no plugin installed, and the pictures look
//! alike. Unlike an [`Icon`](crate::Icon) they have their own colours, the same in a light
//! theme and a dark one, but for those the set draws again for a light one, being too pale
//! there: its `_light` files.
//!
//! The files are those of Material Icon Theme 5.41.0
//! (<https://github.com/material-extensions/vscode-material-icon-theme>), unchanged, under
//! the MIT licence: see `file_icons/LICENSE`. The logos in them stay the marks of their
//! owners; they are used only to say what a file is. Three are not files of the set, which
//! draws them when it is built: `file`, `folder` and `folder-open` are written here as its
//! generator writes them (`src/core/generator`), with its own shapes and its grey.

use gpui::{Img, Pixels, SharedString, Styled, img};

use crate::{IconTheme, ThemeIcon};

/// Names each picture, with its file.
macro_rules! file_icons {
    ($($name:ident $file:literal,)*) => {
        /// The picture of a kind of file.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum FileIcon {
            $($name,)*
        }

        impl FileIcon {
            pub const ALL: &[Self] = &[$(Self::$name,)*];

            /// Its name in the set.
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$name => $file,)*
                }
            }

            /// What [`IconAssets`](crate::IconAssets) knows it by.
            pub const fn path(self) -> &'static str {
                match self {
                    $(Self::$name => concat!("file_icons/", $file, ".svg"),)*
                }
            }

            pub(crate) const fn file(self) -> &'static [u8] {
                match self {
                    $(Self::$name => include_bytes!(concat!("../file_icons/", $file, ".svg")),)*
                }
            }
        }
    };
}

file_icons! {
    // Any file, for what is not known, and any directory, closed and open.
    File "file",
    Folder "folder",
    FolderOpen "folder-open",
    // Languages.
    C "c",
    Cpp "cpp",
    CSharp "csharp",
    Css "css",
    Dart "dart",
    Elixir "elixir",
    FSharp "fsharp",
    Godot "godot",
    Go "go",
    H "h",
    Html "html",
    Java "java",
    JavaScript "javascript",
    Kotlin "kotlin",
    Lua "lua",
    ObjectiveC "objective-c",
    ObjectiveCpp "objective-cpp",
    Php "php",
    PowerShell "powershell",
    Python "python",
    R "r",
    Razor "razor",
    React "react",
    ReactTs "react_ts",
    Ruby "ruby",
    Rust "rust",
    Sass "sass",
    Less "less",
    Console "console",
    Swift "swift",
    TypeScript "typescript",
    WebAssembly "webassembly",
    Xaml "xaml",
    Zig "zig",
    // Data and configuration.
    Database "database",
    Jupyter "jupyter",
    Json "json",
    Settings "settings",
    Table "table",
    Toml "toml",
    Xml "xml",
    Yaml "yaml",
    // Documents, pictures and sound.
    Audio "audio",
    Document "document",
    Font "font",
    Video "video",
    Image "image",
    Model3d "3d",
    Log "log",
    Markdown "markdown",
    Pdf "pdf",
    Readme "readme",
    Svg "svg",
    Zip "zip",
    // What a project has beside its sources.
    Certificate "certificate",
    Dll "dll",
    Exe "exe",
    Hex "hex",
    VisualStudio "visualstudio",
    Docker "docker",
    Git "git",
    Lock "lock",
    Makefile "makefile",
}

/// The pictures the set draws again for a light theme: what [`IconAssets`](crate::IconAssets)
/// knows each by, and its file.
pub(crate) const LIGHT: &[(FileIcon, &str, &[u8])] = &[(
    FileIcon::Toml,
    "file_icons/toml_light.svg",
    include_bytes!("../file_icons/toml_light.svg"),
)];

impl FileIcon {
    /// The one of a file nothing is known about.
    pub const GENERIC: Self = Self::File;

    /// What [`IconAssets`](crate::IconAssets) knows it by in a light theme or a dark one:
    /// [`path`](Self::path), unless the set has another for a light one.
    pub fn path_in(self, is_light: bool) -> &'static str {
        let mut light = LIGHT.iter().filter(|_| is_light);
        let other = light.find(|(icon, ..)| *icon == self);
        other.map_or(self.path(), |(_, path, _)| path)
    }
}

/// The picture of a file or a directory: one of the built-in set, of the icon theme, or
/// the one a plugin gives the files of a language.
#[derive(Clone, Debug)]
pub enum Picture {
    BuiltIn(FileIcon),
    OfTheme(ThemeIcon),
    OfPlugin(ThemeIcon),
}

impl Picture {
    /// Its name in the set, or its file in the theme.
    pub fn name(&self) -> SharedString {
        match self {
            Self::BuiltIn(icon) => icon.name().into(),
            Self::OfTheme(icon) | Self::OfPlugin(icon) => icon.name.clone(),
        }
    }

    /// It, in a square of `size`, in its own colours: those for a light theme if `is_light`.
    pub fn image(&self, size: Pixels, is_light: bool) -> Img {
        let image = match self {
            Self::BuiltIn(icon) => img(icon.path_in(is_light)),
            Self::OfTheme(icon) | Self::OfPlugin(icon) if is_light => img(icon.light.clone()),
            Self::OfTheme(icon) | Self::OfPlugin(icon) => img(icon.dark.clone()),
        };
        image.flex_none().size(size)
    }
}

/// The picture of a directory, open or closed: the same for all of them. That of the icon
/// theme the user chose, if it has one.
pub fn folder_icon(is_open: bool, theme: Option<&IconTheme>) -> Picture {
    let of_theme = theme.and_then(|theme| theme.of_folder(is_open));
    let built_in = match is_open {
        true => FileIcon::FolderOpen,
        false => FileIcon::Folder,
    };
    of_theme.map_or(Picture::BuiltIn(built_in), |it| {
        Picture::OfTheme(it.clone())
    })
}

/// Files known by their whole name, in small letters.
const BY_NAME: &[(&str, FileIcon)] = &[
    (".dockerignore", FileIcon::Docker),
    (".editorconfig", FileIcon::Settings),
    (".env", FileIcon::Settings),
    (".gitattributes", FileIcon::Git),
    (".gitignore", FileIcon::Git),
    (".gitmodules", FileIcon::Git),
    ("cargo.lock", FileIcon::Lock),
    ("dockerfile", FileIcon::Docker),
    ("licence", FileIcon::Certificate),
    ("license", FileIcon::Certificate),
    ("license.md", FileIcon::Certificate),
    ("license.txt", FileIcon::Certificate),
    ("makefile", FileIcon::Makefile),
    ("package-lock.json", FileIcon::Lock),
    ("package.resolved", FileIcon::Lock),
    // Written in Ruby.
    ("podfile", FileIcon::Ruby),
    ("readme", FileIcon::Readme),
    ("readme.md", FileIcon::Readme),
    ("readme.txt", FileIcon::Readme),
];

/// Files known by what follows the last dot of their name, in small letters.
const BY_EXTENSION: &[(&str, FileIcon)] = &[
    ("7z", FileIcon::Zip),
    ("aac", FileIcon::Audio),
    ("avi", FileIcon::Video),
    ("bash", FileIcon::Console),
    ("bat", FileIcon::Console),
    ("bin", FileIcon::Hex),
    ("bmp", FileIcon::Image),
    // Binary JSON.
    ("bson", FileIcon::Json),
    ("c", FileIcon::C),
    ("cc", FileIcon::Cpp),
    ("cfg", FileIcon::Settings),
    ("cjs", FileIcon::JavaScript),
    ("cmd", FileIcon::Console),
    ("conf", FileIcon::Settings),
    ("config", FileIcon::Settings),
    ("cpp", FileIcon::Cpp),
    ("cs", FileIcon::CSharp),
    ("cshtml", FileIcon::Razor),
    ("csproj", FileIcon::VisualStudio),
    ("css", FileIcon::Css),
    ("csv", FileIcon::Table),
    ("cxx", FileIcon::Cpp),
    ("dart", FileIcon::Dart),
    ("db", FileIcon::Database),
    ("dll", FileIcon::Dll),
    // Lists of properties, as XML.
    ("entitlements", FileIcon::Xml),
    ("ex", FileIcon::Elixir),
    ("exe", FileIcon::Exe),
    ("exs", FileIcon::Elixir),
    ("fish", FileIcon::Console),
    ("flac", FileIcon::Audio),
    ("fs", FileIcon::FSharp),
    ("fsi", FileIcon::FSharp),
    ("fsproj", FileIcon::FSharp),
    ("fsx", FileIcon::FSharp),
    ("gd", FileIcon::Godot),
    ("gif", FileIcon::Image),
    ("glb", FileIcon::Model3d),
    ("gltf", FileIcon::Model3d),
    ("go", FileIcon::Go),
    ("gz", FileIcon::Zip),
    ("h", FileIcon::H),
    ("hpp", FileIcon::H),
    ("htm", FileIcon::Html),
    ("html", FileIcon::Html),
    ("ico", FileIcon::Image),
    ("ini", FileIcon::Settings),
    // An application for a phone: an archive.
    ("ipa", FileIcon::Zip),
    ("ipynb", FileIcon::Jupyter),
    ("java", FileIcon::Java),
    ("jpeg", FileIcon::Image),
    ("jpg", FileIcon::Image),
    ("js", FileIcon::JavaScript),
    ("json", FileIcon::Json),
    ("jsonc", FileIcon::Json),
    ("jsx", FileIcon::React),
    ("kt", FileIcon::Kotlin),
    ("kts", FileIcon::Kotlin),
    ("less", FileIcon::Less),
    ("lock", FileIcon::Lock),
    ("log", FileIcon::Log),
    ("lua", FileIcon::Lua),
    ("m", FileIcon::ObjectiveC),
    ("m4a", FileIcon::Audio),
    ("markdown", FileIcon::Markdown),
    ("md", FileIcon::Markdown),
    // Shaders, written in a kind of C++.
    ("metal", FileIcon::Cpp),
    ("mjs", FileIcon::JavaScript),
    ("mkv", FileIcon::Video),
    ("mm", FileIcon::ObjectiveCpp),
    ("mov", FileIcon::Video),
    ("mp3", FileIcon::Audio),
    ("mp4", FileIcon::Video),
    ("obj", FileIcon::Model3d),
    ("ogg", FileIcon::Audio),
    ("otf", FileIcon::Font),
    // What Xcode keeps of a project: settings, as text.
    ("pbxproj", FileIcon::Settings),
    ("pdf", FileIcon::Pdf),
    ("php", FileIcon::Php),
    ("plist", FileIcon::Xml),
    ("png", FileIcon::Image),
    ("podspec", FileIcon::Ruby),
    // What qmake builds a Qt project from.
    ("pro", FileIcon::Settings),
    ("props", FileIcon::Settings),
    ("ps1", FileIcon::PowerShell),
    ("py", FileIcon::Python),
    // Qt: objects written much like JSON, and lists of resources as XML.
    ("qml", FileIcon::Json),
    ("qrc", FileIcon::Xml),
    ("r", FileIcon::R),
    ("razor", FileIcon::Razor),
    ("rb", FileIcon::Ruby),
    ("resolved", FileIcon::Lock),
    ("resx", FileIcon::Xml),
    ("rs", FileIcon::Rust),
    ("sass", FileIcon::Sass),
    ("scss", FileIcon::Sass),
    ("sh", FileIcon::Console),
    ("sln", FileIcon::VisualStudio),
    ("slnx", FileIcon::VisualStudio),
    ("sql", FileIcon::Database),
    ("sqlite", FileIcon::Database),
    ("stl", FileIcon::Model3d),
    ("storyboard", FileIcon::Xml),
    ("strings", FileIcon::Settings),
    ("stringsdict", FileIcon::Xml),
    ("svg", FileIcon::Svg),
    ("swift", FileIcon::Swift),
    ("swiftdata", FileIcon::Database),
    ("tar", FileIcon::Zip),
    ("targets", FileIcon::Settings),
    ("tgz", FileIcon::Zip),
    ("toml", FileIcon::Toml),
    ("ts", FileIcon::TypeScript),
    ("tsv", FileIcon::Table),
    ("tsx", FileIcon::ReactTs),
    ("ttf", FileIcon::Font),
    ("txt", FileIcon::Document),
    // A window of Qt, as XML.
    ("ui", FileIcon::Xml),
    ("vb", FileIcon::VisualStudio),
    ("vbproj", FileIcon::VisualStudio),
    ("vcxproj", FileIcon::VisualStudio),
    ("wasm", FileIcon::WebAssembly),
    ("wat", FileIcon::WebAssembly),
    ("wav", FileIcon::Audio),
    ("webm", FileIcon::Video),
    ("webp", FileIcon::Image),
    ("woff", FileIcon::Font),
    ("woff2", FileIcon::Font),
    ("xaml", FileIcon::Xaml),
    ("xcconfig", FileIcon::Settings),
    ("xcstrings", FileIcon::Json),
    ("xib", FileIcon::Xml),
    ("xml", FileIcon::Xml),
    ("yaml", FileIcon::Yaml),
    ("yml", FileIcon::Yaml),
    ("zig", FileIcon::Zig),
    ("zip", FileIcon::Zip),
    ("zsh", FileIcon::Console),
];

/// The picture of the file called `name`, in either case: the one place that says it.
///
/// What comes first wins: the icon theme the user chose; `of_plugin`, the picture a plugin
/// gives the files of the language this one is in (decision-68), which goes before the
/// theme's if `plugins_first`; the built-in set, by the whole name and then by the
/// extension; then the picture of any file, the theme's if it has one or
/// [`FileIcon::GENERIC`].
pub fn file_icon(
    name: &str,
    theme: Option<&IconTheme>,
    of_plugin: Option<&ThemeIcon>,
    plugins_first: bool,
) -> Picture {
    let of_theme = |icon: &ThemeIcon| Picture::OfTheme(icon.clone());
    let chosen = || theme.and_then(|theme| theme.of_file(name)).map(of_theme);
    let given = || of_plugin.cloned().map(Picture::OfPlugin);
    let first = match plugins_first {
        true => given().or_else(chosen),
        false => chosen().or_else(given),
    };
    first
        .or_else(|| built_in(name).map(Picture::BuiltIn))
        .or_else(|| theme?.of_any_file().map(of_theme))
        .unwrap_or(Picture::BuiltIn(FileIcon::GENERIC))
}

/// The picture the built-in set has for a file with this name.
fn built_in(name: &str) -> Option<FileIcon> {
    let name = name.to_lowercase();
    let of = |table: &[(&str, FileIcon)], key: &str| {
        let found = table
            .binary_search_by(|(known, _)| (*known).cmp(key))
            .ok()?;
        Some(table[found].1)
    };
    if let Some(icon) = of(BY_NAME, &name) {
        return Some(icon);
    }
    // The settings of each place a program runs in: `.env.local`.
    if name.starts_with(".env.") {
        return Some(FileIcon::Settings);
    }
    // A name that starts with its only dot has no extension: `.zshrc`.
    let (before, extension) = name.rsplit_once('.')?;
    of(BY_EXTENSION, extension).filter(|_| !before.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_has_the_picture_of_its_whole_name_then_of_its_extension_then_any() {
        let icon = |name: &str| match file_icon(name, None, None, false) {
            Picture::BuiltIn(icon) => icon,
            Picture::OfTheme(_) | Picture::OfPlugin(_) => unreachable!("there is none"),
        };
        // The whole name comes before the extension.
        assert_eq!(icon("Cargo.lock"), FileIcon::Lock);
        assert_eq!(icon("package-lock.json"), FileIcon::Lock);
        assert_eq!(icon("package.json"), FileIcon::Json);
        assert_eq!(icon("README.md"), FileIcon::Readme);
        assert_eq!(icon("notes.md"), FileIcon::Markdown);
        assert_eq!(icon(".gitignore"), FileIcon::Git);
        assert_eq!(icon("Dockerfile"), FileIcon::Docker);
        assert_eq!(icon("LICENSE"), FileIcon::Certificate);
        // The extension is what follows the last dot, in either case.
        assert_eq!(icon("main.rs"), FileIcon::Rust);
        assert_eq!(icon("MAIN.RS"), FileIcon::Rust);
        assert_eq!(icon("archive.tar.gz"), FileIcon::Zip);
        assert_eq!(icon("app.test.tsx"), FileIcon::ReactTs);
        assert_eq!(icon("yarn.lock"), FileIcon::Lock);
        assert_eq!(icon("player.gd"), FileIcon::Godot);
        assert_eq!(icon("part.STL"), FileIcon::Model3d);
        assert_eq!(icon("View.m"), FileIcon::ObjectiveC);
        assert_eq!(icon("App.xaml.cs"), FileIcon::CSharp);
        // Kinds of file the set has no picture for have that of what they are written in.
        assert_eq!(icon("Podfile"), FileIcon::Ruby);
        assert_eq!(icon("Podfile.lock"), FileIcon::Lock);
        assert_eq!(icon("Package.resolved"), FileIcon::Lock);
        assert_eq!(icon("Info.plist"), FileIcon::Xml);
        assert_eq!(icon("Main.qml"), FileIcon::Json);
        // The settings of a place to run in, however it is called.
        assert_eq!(icon(".env"), FileIcon::Settings);
        assert_eq!(icon(".env.local"), FileIcon::Settings);
        assert_eq!(icon(".envrc"), FileIcon::GENERIC);
        // In a light theme, the picture the set has for one, if it has.
        assert_eq!(FileIcon::Toml.path_in(false), "file_icons/toml.svg");
        assert_eq!(FileIcon::Toml.path_in(true), "file_icons/toml_light.svg");
        assert_eq!(FileIcon::Rust.path_in(true), FileIcon::Rust.path());
        // Anything else is a file like any other: no dot, a dot first, a dot last.
        for name in ["notes", ".rs", ".zshrc", "odd.", "a.unknown", "rs", ""] {
            assert_eq!(icon(name), FileIcon::GENERIC, "{name:?}");
        }
    }

    #[test]
    fn the_tables_are_sorted_in_small_letters_and_use_every_picture() {
        for table in [BY_NAME, BY_EXTENSION] {
            let keys: Vec<_> = table.iter().map(|(key, _)| *key).collect();
            assert!(keys.is_sorted_by(|a, b| a < b), "sorted, each once");
            assert!(keys.iter().all(|key| **key == key.to_lowercase()));
        }
        let apart = [FileIcon::GENERIC, FileIcon::Folder, FileIcon::FolderOpen];
        let used = |icon: &FileIcon| {
            let mut all = BY_NAME.iter().chain(BY_EXTENSION);
            apart.contains(icon) || all.any(|(_, it)| it == icon)
        };
        let unused: Vec<_> = FileIcon::ALL.iter().filter(|it| !used(it)).collect();
        assert_eq!(unused, Vec::<&FileIcon>::new());
    }
}
