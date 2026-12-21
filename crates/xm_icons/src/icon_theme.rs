//! An icon theme: pictures of the user for files and directories, in a folder with a file
//! that says what each is for. They go before the built-in set, which has what the theme does
//! not.
//!
//! ```toml
//! # SVG or PNG, from this folder. All of it can be left out.
//! file = "any.svg"
//! folder = "folder.svg"
//! folder_open = "folder-open.svg"
//!
//! # By the whole name, and then by what follows a dot of it: the longest there is. The case
//! # does not count.
//! [names]
//! "Cargo.lock" = "lock.svg"
//!
//! [extensions]
//! rs = "rust.svg"
//! "d.ts" = "types.svg"
//!
//! # What is drawn in a light theme in place of another.
//! [light]
//! "rust.svg" = "rust-light.svg"
//! ```

use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, ErrorKind};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use gpui::{RenderImage, SharedString};
use image::{DynamicImage, Frame, ImageDecoder, RgbaImage, codecs::png::PngDecoder};
use resvg::{tiny_skia, usvg};

/// The file of a theme, in its folder.
const THEME_FILE: &str = "icons.toml";

/// The largest the file of a picture may be, in bytes.
const MAX_FILE: u64 = 1024 * 1024;

/// How many pixels the longest side of an SVG is drawn with, and the most a PNG may have.
const DRAWN_SIZE: f32 = 64.0;
const MAX_PNG_SIZE: u32 = 512;

/// A picture of a theme: as it is in a dark theme and in a light one.
#[derive(Clone, Debug)]
pub struct ThemeIcon {
    /// Its file.
    pub name: SharedString,
    pub dark: Arc<RenderImage>,
    pub light: Arc<RenderImage>,
}

#[derive(Clone, Debug, Default)]
pub struct IconTheme {
    names: HashMap<String, ThemeIcon>,
    extensions: HashMap<String, ThemeIcon>,
    /// Of any file, and of any directory, closed and open.
    file: Option<ThemeIcon>,
    folder: Option<ThemeIcon>,
    folder_open: Option<ThemeIcon>,
    images: Vec<Arc<RenderImage>>,
}

/// What there is in the folder of a theme.
pub enum ReadIconTheme {
    /// Nothing: there is no theme there.
    Missing,
    /// Why it cannot be read, for the user.
    Wrong(String),
    /// The theme, and what is wrong in it: as if it were not written.
    Theme(Arc<IconTheme>, Vec<String>),
}

/// What a theme was read from, to know whether it is another now.
pub struct IconThemeSources {
    folder: PathBuf,
    text: Result<String, ErrorKind>,
    pictures: Vec<(PathBuf, Option<Stamp>)>,
}

/// When a file was last written, and its size.
type Stamp = (SystemTime, u64);

fn stamp(file: &Path) -> Option<Stamp> {
    let about = std::fs::metadata(file).ok()?;
    Some((about.modified().ok()?, about.len()))
}

fn read_text(folder: &Path) -> Result<String, ErrorKind> {
    std::fs::read_to_string(folder.join(THEME_FILE)).map_err(|error| error.kind())
}

impl IconThemeSources {
    /// Whether the files are as they were read.
    pub fn are_current(&self) -> bool {
        let is_same = |(file, read): &(PathBuf, Option<Stamp>)| stamp(file) == *read;
        read_text(&self.folder) == self.text && self.pictures.iter().all(is_same)
    }
}

impl IconTheme {
    /// Reads the theme in `folder`, with all its pictures: not for the interface's thread.
    pub fn read(folder: &Path) -> (IconThemeSources, ReadIconTheme) {
        let mut sources = IconThemeSources {
            folder: folder.to_path_buf(),
            text: read_text(folder),
            pictures: Vec::new(),
        };
        let table = match &sources.text {
            Ok(text) => toml::from_str::<toml::Table>(text).map_err(|error| {
                let before = error.span().and_then(|span| text.get(..span.start));
                let line = before.map_or(1, |before| before.matches('\n').count() + 1);
                format!("line {line}: {}", error.message())
            }),
            Err(ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                return (sources, ReadIconTheme::Missing);
            }
            Err(error) => Err(error.to_string()),
        };
        let read = match table {
            Ok(table) => {
                let mut reader = Reader {
                    sources: &mut sources,
                    read: BTreeMap::new(),
                    light: HashMap::new(),
                    problems: Vec::new(),
                };
                let theme = reader.theme(&table);
                ReadIconTheme::Theme(Arc::new(theme), reader.problems)
            }
            Err(reason) => ReadIconTheme::Wrong(reason),
        };
        (sources, read)
    }

    /// Whether `folder` is the one of a theme, whatever it says.
    pub fn is_in(folder: &Path) -> bool {
        folder.join(THEME_FILE).is_file()
    }

    /// The picture for the file called `name`, if the theme knows it.
    pub(crate) fn of_file(&self, name: &str) -> Option<&ThemeIcon> {
        let name = name.to_lowercase();
        let mut dots = name.match_indices('.').map(|(dot, _)| dot);
        // A name that starts with its only dot has no extension: `.zshrc`.
        let extension = |dot: usize| self.extensions.get(&name[dot + 1..]).filter(|_| dot > 0);
        self.names.get(&name).or_else(|| dots.find_map(extension))
    }

    pub(crate) fn of_any_file(&self) -> Option<&ThemeIcon> {
        self.file.as_ref()
    }

    /// The picture for a directory. One that is open has that of the closed ones if the theme
    /// has no other, and the other way round.
    pub(crate) fn of_folder(&self, is_open: bool) -> Option<&ThemeIcon> {
        let (one, other) = match is_open {
            true => (&self.folder_open, &self.folder),
            false => (&self.folder, &self.folder_open),
        };
        one.as_ref().or(other.as_ref())
    }

    /// Every image of the theme, to be forgotten when it is not used any more.
    pub fn images(&self) -> &[Arc<RenderImage>] {
        &self.images
    }
}

struct Reader<'a> {
    sources: &'a mut IconThemeSources,
    /// The pictures read, by file: `None` for those that cannot be.
    read: BTreeMap<String, Option<Arc<RenderImage>>>,
    /// The file that is drawn in a light theme in place of each.
    light: HashMap<String, String>,
    problems: Vec<String>,
}

impl Reader<'_> {
    fn theme(&mut self, table: &toml::Table) -> IconTheme {
        let mut theme = IconTheme::default();
        // First, as the others look in it.
        if let Some(toml::Value::Table(light)) = table.get("light") {
            for (file, other) in light {
                if let Some(other) = self.text(&format!("light.{file}"), other) {
                    self.light.insert(file.clone(), other);
                }
            }
        }
        for (key, value) in table {
            match (key.as_str(), value) {
                ("light", toml::Value::Table(_)) => {}
                ("file", _) => theme.file = self.icon(key, value),
                ("folder", _) => theme.folder = self.icon(key, value),
                ("folder_open", _) => theme.folder_open = self.icon(key, value),
                ("names", toml::Value::Table(all)) => theme.names = self.icons(key, all),
                ("extensions", toml::Value::Table(all)) => theme.extensions = self.icons(key, all),
                _ => self.ignore(key, "an icon theme has no such thing"),
            }
        }
        theme.images = self.read.values().flatten().cloned().collect();
        theme
    }

    fn icons(&mut self, group: &str, all: &toml::Table) -> HashMap<String, ThemeIcon> {
        let mut icons = HashMap::new();
        for (key, value) in all {
            if let Some(icon) = self.icon(&format!("{group}.{key}"), value) {
                icons.insert(key.trim_start_matches('.').to_lowercase(), icon.clone());
                // `.gitignore` is a whole name, dot and all.
                icons.insert(key.to_lowercase(), icon);
            }
        }
        icons
    }

    fn icon(&mut self, key: &str, value: &toml::Value) -> Option<ThemeIcon> {
        let file = self.text(key, value)?;
        let dark = self.picture(&file)?;
        let light = self.light.get(&file).cloned();
        let light = light.and_then(|light| self.picture(&light));
        Some(ThemeIcon {
            name: file.into(),
            light: light.unwrap_or_else(|| dark.clone()),
            dark,
        })
    }

    fn text(&mut self, key: &str, value: &toml::Value) -> Option<String> {
        let text = value.as_str().map(str::to_owned);
        if text.is_none() {
            self.ignore(key, "expected the name of a picture in quotes");
        }
        text
    }

    /// The picture in the file `name`, read once. What is wrong with it is told once too.
    fn picture(&mut self, name: &str) -> Option<Arc<RenderImage>> {
        if let Some(read) = self.read.get(name) {
            return read.clone();
        }
        let mut parts = Path::new(name).components();
        let picture = if parts.all(|part| matches!(part, Component::Normal(_))) {
            let file = self.sources.folder.join(name);
            // Before it is read: written again meanwhile, it is read again.
            self.sources.pictures.push((file.clone(), stamp(&file)));
            read_picture(&file)
        } else {
            Err("it is not in the folder of the theme".into())
        };
        let picture = picture.map_err(|reason| self.problems.push(format!("{name}: {reason}")));
        self.read.insert(name.to_owned(), picture.clone().ok());
        picture.ok()
    }

    fn ignore(&mut self, key: &str, reason: &str) {
        self.problems.push(format!("'{key}' is ignored: {reason}"));
    }
}

fn read_picture(file: &Path) -> Result<Arc<RenderImage>, String> {
    let told = |error: std::io::Error| match error.kind() {
        ErrorKind::NotFound => "there is no such file".to_owned(),
        _ => error.to_string(),
    };
    let size = std::fs::metadata(file).map_err(told)?.len();
    if size > MAX_FILE {
        let (size, most) = (size.div_ceil(1024), MAX_FILE / 1024);
        return Err(format!("it is {size} KB; the limit is {most} KB"));
    }
    let bytes = std::fs::read(file).map_err(told)?;
    let is_png = file
        .extension()
        .is_some_and(|it| it.eq_ignore_ascii_case("png"));
    let mut pixels = if is_png {
        decode_png(&bytes)?
    } else {
        draw_svg(&bytes)?
    };
    // GPUI wants blue first.
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(Arc::new(RenderImage::new(vec![Frame::new(pixels)])))
}

fn decode_png(bytes: &[u8]) -> Result<RgbaImage, String> {
    let not_png = |error| format!("it is not a PNG image: {error}");
    let decoder = PngDecoder::new(Cursor::new(bytes)).map_err(not_png)?;
    // Looked at before the pixels are read: a small file can hold a huge image.
    let (width, height) = decoder.dimensions();
    if width.max(height) > MAX_PNG_SIZE {
        return Err(format!(
            "it is {width} x {height} pixels; the limit is {MAX_PNG_SIZE} a side"
        ));
    }
    let image = DynamicImage::from_decoder(decoder).map_err(not_png)?;
    Ok(image.into_rgba8())
}

fn draw_svg(bytes: &[u8]) -> Result<RgbaImage, String> {
    let mut options = usvg::Options::default();
    // An image of another file is left out: a picture does not reach the disk.
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let drawing = usvg::Tree::from_data(bytes, &options)
        .map_err(|error| format!("it is not an SVG image: {error}"))?;
    let size = drawing.size();
    let scale = DRAWN_SIZE / size.width().max(size.height());
    let side = |side: f32| ((side * scale).round() as u32).max(1);
    let (width, height) = (side(size.width()), side(size.height()));
    let mut pixels = tiny_skia::Pixmap::new(width, height).ok_or("it has no size")?;
    let in_place = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&drawing, in_place, &mut pixels.as_mut());
    let rgba = pixels.pixels().iter().flat_map(|pixel| {
        let colour = pixel.demultiply();
        [colour.red(), colour.green(), colour.blue(), colour.alpha()]
    });
    RgbaImage::from_raw(width, height, rgba.collect()).ok_or_else(|| "it has no size".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FileIcon, Picture, file_icon, folder_icon};

    /// A folder with a theme, deleted with it.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str, theme: &str) -> Self {
            let name = format!("xm-icons-{name}-{}", std::process::id());
            let folder = Self(std::env::temp_dir().join(name));
            let _ = std::fs::remove_dir_all(&folder.0);
            std::fs::create_dir_all(&folder.0).unwrap();
            folder.write(THEME_FILE, theme.as_bytes());
            folder
        }

        fn write(&self, file: &str, bytes: &[u8]) {
            std::fs::write(self.0.join(file), bytes).unwrap();
        }

        /// A picture of one colour, twice as wide as it is high.
        fn draw(&self, file: &str, colour: &str) {
            let svg = format!(
                "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 8 4'>\
                 <rect width='8' height='4' fill='{colour}'/></svg>"
            );
            self.write(file, svg.as_bytes());
        }

        fn read(&self) -> (IconThemeSources, Arc<IconTheme>, Vec<String>) {
            match IconTheme::read(&self.0) {
                (sources, ReadIconTheme::Theme(theme, problems)) => (sources, theme, problems),
                _ => panic!("there is a theme"),
            }
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_theme_goes_before_the_built_in_set_which_has_the_rest() {
        let folder = Folder::new(
            "order",
            "file = 'any.svg'\nfolder = 'dir.svg'\n[names]\n'Cargo.lock' = 'lock.svg'\n\
             '.gitignore' = 'lock.svg'\n[extensions]\nrs = 'rust.svg'\n'.TS' = 'ts.svg'\n\
             'd.ts' = 'types.svg'\n[light]\n'rust.svg' = 'pale.svg'\n",
        );
        for file in ["any", "dir", "lock", "rust", "ts", "types"] {
            folder.draw(&format!("{file}.svg"), "#ff0000");
        }
        folder.draw("pale.svg", "#0000ff");
        let (_, theme, problems) = folder.read();
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(theme.images().len(), 7);
        let of = |name: &str| file_icon(name, Some(&theme), None, false).name();
        for (name, picture) in [
            ("cargo.lock", "lock.svg"),
            (".gitignore", "lock.svg"),
            ("main.rs", "rust.svg"),
            ("a.b.RS", "rust.svg"),
            ("a.ts", "ts.svg"),
            ("a.d.ts", "types.svg"),
            // The theme's picture of any file is for those the set does not know either.
            ("notes.md", "markdown"),
            ("odd", "any.svg"),
            (".rs", "any.svg"),
        ] {
            assert_eq!(of(name), picture, "{name}");
        }
        assert_eq!(folder_icon(false, Some(&theme)).name(), "dir.svg");
        assert_eq!(folder_icon(true, Some(&theme)).name(), "dir.svg");
        assert_eq!(folder_icon(true, None).name(), "folder-open");
        assert_eq!(
            file_icon("odd", None, None, false).name(),
            FileIcon::GENERIC.name()
        );

        // Blue goes first; its shape is the one of the file.
        let Picture::OfTheme(rust) = file_icon("main.rs", Some(&theme), None, false) else {
            panic!("the theme has it");
        };
        // A plugin's picture for the file: after what the theme has for its name, before
        // the built-in set and the theme's picture of any file.
        let plugin = ThemeIcon {
            name: "of-plugin".into(),
            ..rust.clone()
        };
        let with = |name: &str, theme| file_icon(name, theme, Some(&plugin), false).name();
        assert_eq!(with("main.rs", Some(&theme)), "rust.svg");
        assert_eq!(with("notes.md", Some(&theme)), "of-plugin");
        assert_eq!(with("odd", Some(&theme)), "of-plugin");
        assert_eq!(with("main.rs", None), "of-plugin");
        let of_plugin = file_icon("odd", None, Some(&plugin), false);
        assert!(matches!(of_plugin, Picture::OfPlugin(_)));
        // With the plugins first, theirs goes before the theme's too. Where a plugin has
        // none the order is as it was: the built-in set comes after both either way.
        let first = |name: &str, plugin| file_icon(name, Some(&theme), plugin, true).name();
        assert_eq!(first("main.rs", Some(&plugin)), "of-plugin");
        assert_eq!(first("main.rs", None), "rust.svg");
        assert_eq!(first("notes.md", None), "markdown");
        assert_eq!(first("odd", None), "any.svg");
        assert_eq!(rust.dark.as_bytes(0).unwrap()[..4], [0, 0, 255, 255]);
        assert_eq!(rust.light.as_bytes(0).unwrap()[..4], [255, 0, 0, 255]);
        let size = rust.dark.size(0);
        assert_eq!((size.width.0, size.height.0), (64, 32));
    }

    #[test]
    fn what_is_wrong_is_told_once_and_a_change_in_any_file_is_seen() {
        let folder = Folder::new(
            "wrong",
            "colour = 1\nfile = 3\n[extensions]\na = 'none.svg'\nb = 'none.svg'\n\
             c = '../out.svg'\nd = 'text.svg'\ne = 'big.png'\nf = 'good.png'\n",
        );
        folder.write("text.svg", b"hello");
        let png = |side| {
            let mut bytes = Cursor::new(Vec::new());
            let pixels = RgbaImage::new(side, side);
            let png = image::ImageFormat::Png;
            pixels.write_to(&mut bytes, png).unwrap();
            bytes.into_inner()
        };
        folder.write("big.png", &png(513));
        folder.write("good.png", &png(16));
        let (sources, theme, mut problems) = folder.read();
        problems.sort();
        let wrong = [
            "'colour' is ignored",
            "'file' is ignored: expected the name of a picture",
            "../out.svg: it is not in the folder",
            "big.png: it is 513 x 513 pixels",
            "none.svg: there is no such file",
            "text.svg: it is not an SVG image",
        ];
        assert_eq!(problems.len(), wrong.len(), "{problems:#?}");
        for (problem, start) in problems.iter().zip(wrong) {
            assert!(problem.starts_with(start), "{problem}");
        }
        assert!(theme.of_file("x.f").is_some() && theme.of_file("x.a").is_none());

        assert!(sources.are_current());
        folder.draw("none.svg", "red");
        assert!(!sources.are_current(), "one that was not there");
        let (sources, theme, _) = folder.read();
        assert!(sources.are_current() && theme.of_file("x.b").is_some());
        folder.write(THEME_FILE, b"[names");
        assert!(!sources.are_current());
        let (_, read) = IconTheme::read(&folder.0);
        assert!(matches!(read, ReadIconTheme::Wrong(reason) if reason.starts_with("line 1")));
        std::fs::remove_file(folder.0.join(THEME_FILE)).unwrap();
        let (sources, read) = IconTheme::read(&folder.0);
        assert!(matches!(read, ReadIconTheme::Missing) && sources.are_current());
    }
}
