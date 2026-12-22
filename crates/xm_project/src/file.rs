//! Reading a file as text an editor can show, and writing it back.

use std::fmt;
use std::fs;
use std::io;
use std::path::Path;
use std::time::SystemTime;

/// Files larger than this are not opened: the editor keeps the whole text in memory.
pub const MAX_FILE_SIZE: u64 = 50 * 1024 * 1024;

/// How the lines of a file end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineEnding {
    /// `\n`, as on macOS and Linux.
    #[default]
    Lf,
    /// `\r\n`, as on Windows.
    CrLf,
}

impl LineEnding {
    /// The ending most lines of `text` have. A text with no line break, or as many of one
    /// kind as of the other, counts as `\n`.
    pub fn detect(text: &str) -> Self {
        let line_feeds = text.bytes().filter(|byte| *byte == b'\n').count();
        let crlf = text.matches("\r\n").count();
        // Every `\r\n` was also counted as a `\n`.
        if crlf > line_feeds - crlf {
            Self::CrLf
        } else {
            Self::Lf
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
        }
    }
}

/// The character that some files in UTF-8 start with, only to say that they are.
const BYTE_ORDER_MARK: char = '\u{feff}';

/// How a text is written to its file, besides the text itself. The default is that of a new
/// file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FileFormat {
    pub line_ending: LineEnding,
    /// Whether the file starts with a byte order mark.
    pub byte_order_mark: bool,
}

/// The content of a file, and how to write it back the way it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextFile {
    /// The text exactly as it is in the file, line endings included, but without the byte
    /// order mark: that is not of the text.
    pub text: String,
    pub format: FileFormat,
}

/// How a file looks from outside, without reading it: enough to tell that someone wrote it
/// since. Two stamps of the same file are equal when it was not touched in between.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    pub(crate) modified: SystemTime,
    pub(crate) len: u64,
}

impl FileStamp {
    /// The stamp of a file that was last written at `modified` and has `len` bytes, for
    /// files that are not of this machine's disk.
    pub fn new(modified: SystemTime, len: u64) -> Self {
        Self { modified, len }
    }

    /// How many bytes the file has.
    pub fn size(&self) -> u64 {
        self.len
    }

    /// When the file was last written.
    pub fn modified(&self) -> SystemTime {
        self.modified
    }
}

/// The stamp of a file as it is now. `None` if there is no such file, or it cannot be
/// looked at.
pub fn file_stamp(path: impl AsRef<Path>) -> Option<FileStamp> {
    let metadata = fs::metadata(path).ok()?;
    Some(FileStamp {
        modified: metadata.modified().ok()?,
        len: metadata.len(),
    })
}

/// Why a file was not opened.
#[derive(Debug)]
pub enum OpenError {
    /// Bigger than the limit; both in bytes.
    TooLarge { size: u64, limit: u64 },
    /// Not text, or text in an encoding other than UTF-8.
    NotUtf8,
    /// The system refused: missing file, no permission, ...
    Io(io::Error),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const MB: u64 = 1024 * 1024;
        match self {
            Self::TooLarge { size, limit } => write!(
                f,
                "This file is too large to open ({} MB; the limit is {} MB).",
                size.div_ceil(MB),
                limit / MB
            ),
            Self::NotUtf8 => write!(
                f,
                "This file is not UTF-8 text, so it cannot be shown in the editor."
            ),
            Self::Io(error) => write!(f, "This file could not be read: {error}."),
        }
    }
}

impl std::error::Error for OpenError {}

/// Reads a file to show in an editor. Files over [`MAX_FILE_SIZE`] and files that are not
/// UTF-8 are refused.
pub fn read_text_file(path: impl AsRef<Path>) -> Result<TextFile, OpenError> {
    read_with_limit(path.as_ref(), MAX_FILE_SIZE)
}

fn read_with_limit(path: &Path, limit: u64) -> Result<TextFile, OpenError> {
    TextFile::from_bytes(read_bytes(path, limit)?)
}

/// The bytes of a file, unless it has more than `limit`.
pub(crate) fn read_bytes(path: &Path, limit: u64) -> Result<Vec<u8>, OpenError> {
    // The size is checked first, so that a huge file is never read into memory.
    let size = fs::metadata(path).map_err(OpenError::Io)?.len();
    if size > limit {
        return Err(OpenError::TooLarge { size, limit });
    }
    fs::read(path).map_err(OpenError::Io)
}

impl TextFile {
    /// The text that these bytes of a file are, if they are UTF-8.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, OpenError> {
        let mut text = String::from_utf8(bytes).map_err(|_| OpenError::NotUtf8)?;
        let byte_order_mark = text.starts_with(BYTE_ORDER_MARK);
        if byte_order_mark {
            text.remove(0);
        }
        let line_ending = LineEnding::detect(&text);
        let format = FileFormat {
            line_ending,
            byte_order_mark,
        };
        Ok(Self { text, format })
    }
}

/// Writes `text` to a file as `format` says, replacing what it had. Every line break is
/// written as its line ending, whichever way it is in `text`: lines typed into a `\r\n` file
/// get `\r\n` too.
pub fn write_text_file(path: impl AsRef<Path>, text: &str, format: FileFormat) -> io::Result<()> {
    fs::write(path, encode(text, format))
}

/// What a file holding `text` has, written as `format` says.
pub(crate) fn encode(text: &str, format: FileFormat) -> String {
    let mut text = with_line_ending(text, format.line_ending);
    if format.byte_order_mark {
        text.insert(0, BYTE_ORDER_MARK);
    }
    text
}

fn with_line_ending(text: &str, line_ending: LineEnding) -> String {
    let text = text.replace("\r\n", "\n");
    match line_ending {
        LineEnding::Lf => text,
        LineEnding::CrLf => text.replace('\n', "\r\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes `bytes` to a new temporary file, hands its path to `check`, then deletes it.
    fn with_file<R>(name: &str, bytes: &[u8], check: impl FnOnce(&Path) -> R) -> R {
        let path = std::env::temp_dir().join(format!("xm_project-{name}-{}", std::process::id()));
        fs::write(&path, bytes).unwrap();
        let result = check(&path);
        fs::remove_file(&path).unwrap();
        result
    }

    #[test]
    fn line_endings_are_detected_by_majority() {
        assert_eq!(LineEnding::detect(""), LineEnding::Lf);
        assert_eq!(LineEnding::detect("one line"), LineEnding::Lf);
        assert_eq!(LineEnding::detect("a\nb\n"), LineEnding::Lf);
        assert_eq!(LineEnding::detect("a\r\nb\r\n"), LineEnding::CrLf);
        assert_eq!(LineEnding::detect("a\r\nb\r\nc\n"), LineEnding::CrLf);
        assert_eq!(LineEnding::detect("a\r\nb\nc\n"), LineEnding::Lf);
        assert_eq!(LineEnding::detect("a\r\nb\n"), LineEnding::Lf);
    }

    #[test]
    fn a_text_file_is_read_as_it_is() {
        let file = with_file("text", "héllo\r\nworld\r\n".as_bytes(), |path| {
            read_text_file(path).unwrap()
        });
        assert_eq!(file.text, "héllo\r\nworld\r\n");
        assert_eq!(file.format.line_ending, LineEnding::CrLf);
        assert!(!file.format.byte_order_mark);
    }

    #[test]
    fn a_byte_order_mark_is_not_of_the_text_and_is_written_back() {
        let bytes = "\u{feff}one\ntwo\n".as_bytes();
        let (file, written) = with_file("bom", bytes, |path| {
            let file = read_text_file(path).unwrap();
            write_text_file(path, "ONE\ntwo\n", file.format).unwrap();
            (file, fs::read(path).unwrap())
        });
        assert_eq!(file.text, "one\ntwo\n");
        assert!(file.format.byte_order_mark);
        assert_eq!(written, "\u{feff}ONE\ntwo\n".as_bytes());
        // A file with nothing else is an empty text.
        let empty = with_file("only-bom", "\u{feff}".as_bytes(), |path| {
            read_text_file(path).unwrap()
        });
        assert_eq!(
            (empty.text.as_str(), empty.format.byte_order_mark),
            ("", true)
        );
    }

    #[test]
    fn a_file_is_written_with_one_kind_of_line_ending() {
        let mixed = "a\r\nb\nc";
        assert_eq!(with_line_ending(mixed, LineEnding::Lf), "a\nb\nc");
        assert_eq!(with_line_ending(mixed, LineEnding::CrLf), "a\r\nb\r\nc");

        let written = with_file("write", b"old content", |path| {
            let format = FileFormat {
                line_ending: LineEnding::CrLf,
                ..FileFormat::default()
            };
            write_text_file(path, "héllo\nworld\n", format).unwrap();
            fs::read(path).unwrap()
        });
        assert_eq!(written, "héllo\r\nworld\r\n".as_bytes());

        let no_such_folder = std::env::temp_dir().join("xm_project-no-such-folder/file.txt");
        assert!(write_text_file(no_such_folder, "text", FileFormat::default()).is_err());
    }

    #[test]
    fn files_that_cannot_be_shown_are_refused_with_a_reason() {
        let not_text = with_file("binary", &[0xff, 0xfe, 0x00, 0x41], |path| {
            read_text_file(path)
        });
        assert!(matches!(not_text, Err(OpenError::NotUtf8)));

        let too_large = with_file("large", b"0123456789", |path| read_with_limit(path, 9));
        assert!(matches!(
            too_large,
            Err(OpenError::TooLarge { size: 10, limit: 9 })
        ));
        // Exactly at the limit is fine.
        assert!(with_file("limit", b"0123456789", |path| read_with_limit(path, 10)).is_ok());

        let missing = read_text_file(std::env::temp_dir().join("xm_project-no-such-file"));
        assert!(matches!(missing, Err(OpenError::Io(_))));

        // Every reason reads as a sentence for the user.
        let message = OpenError::TooLarge {
            size: 60 * 1024 * 1024,
            limit: MAX_FILE_SIZE,
        }
        .to_string();
        assert_eq!(
            message,
            "This file is too large to open (60 MB; the limit is 50 MB)."
        );
    }
}
