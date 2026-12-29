//! Reading a file as text an editor can show, and writing it back.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;
use std::time::SystemTime;

use crate::platform;

/// Files larger than this are not opened: the editor keeps the whole text in memory.
pub const MAX_FILE_SIZE: u64 = 50 * 1024 * 1024;

/// How large one of settings can be. The window waits while it is taken apart, some of them each
/// time that files change: one of 50 MB can take seconds.
pub(crate) const MAX_SMALL: u64 = 1024 * 1024;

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
pub(crate) fn file_stamp(path: impl AsRef<Path>) -> Option<FileStamp> {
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

impl OpenError {
    /// Whether it says nothing of the file, as when the connection to its machine is gone:
    /// another try may have it. Else its machine said that it cannot be read.
    pub fn did_not_come(&self) -> bool {
        use io::ErrorKind::{InvalidInput, PermissionDenied};
        matches!(self, Self::Io(why) if !matches!(why.kind(), InvalidInput | PermissionDenied))
    }
}

/// Reads a file to show in an editor. Files over [`MAX_FILE_SIZE`] and files that are not
/// UTF-8 are refused.
pub(crate) fn read_text_file(path: impl AsRef<Path>) -> Result<TextFile, OpenError> {
    read_with_limit(path.as_ref(), MAX_FILE_SIZE)
}

fn read_with_limit(path: &Path, limit: u64) -> Result<TextFile, OpenError> {
    TextFile::from_bytes(read_bytes(path, limit)?)
}

/// Fails, and says what it is, if something with this mode, in the numbers of POSIX, is no file.
/// One that does not say what it is counts as a file.
pub fn check_is_file(mode: u32) -> io::Result<()> {
    let what = match mode & 0o170_000 {
        0o040_000 => "a folder",
        0o010_000 => "a named pipe",
        0o140_000 => "a socket",
        0o020_000 | 0o060_000 => "a device",
        _ => return Ok(()),
    };
    let why = format!("it is {what}, not a file");
    Err(io::Error::new(io::ErrorKind::InvalidInput, why))
}

/// Opens a file of this machine to read. What is no file, also by a link, is refused: opening a
/// pipe waits for somebody who writes in it, and some devices never end.
pub fn open_file(path: &Path) -> io::Result<File> {
    // Before, as to open a device can do something, and what was opened: it may be another by then.
    check_is_file(platform::mode_of(&fs::metadata(path)?))?;
    let file = platform::open_at_once(path)?;
    check_is_file(platform::mode_of(&file.metadata()?))?;
    platform::let_wait(&file)?;
    Ok(file)
}

/// The text of a small file of this machine, as one of settings. It can be of a project, and so of
/// somebody else: what is no file, or has more than [`MAX_SMALL`], is refused.
pub fn read_whole(path: &Path) -> io::Result<String> {
    let bytes = read_bytes(path, MAX_SMALL).map_err(|error| match error {
        OpenError::Io(error) => error,
        _ => io::Error::other("it has more than 1 MB"),
    })?;
    let not_text = |_| io::Error::new(io::ErrorKind::InvalidData, "it is not text in UTF-8");
    String::from_utf8(bytes).map_err(not_text)
}

/// The bytes of a file, unless it has more than `limit`.
pub(crate) fn read_bytes(path: &Path, limit: u64) -> Result<Vec<u8>, OpenError> {
    // The size is checked first, so that a huge file is never read into memory.
    let file = open_file(path).map_err(OpenError::Io)?;
    let size = file.metadata().map_err(OpenError::Io)?.len();
    if size > limit {
        return Err(OpenError::TooLarge { size, limit });
    }
    let mut bytes = Vec::with_capacity(size as usize);
    // It may grow while it is read, and some files of the system do not say how much they have.
    let read = file.take(limit + 1).read_to_end(&mut bytes);
    match read.map_err(OpenError::Io)? as u64 {
        size if size > limit => Err(OpenError::TooLarge { size, limit }),
        _ => Ok(bytes),
    }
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

/// What a file holding `text` has, written as `format` says. Every line break is
/// written as its line ending, whichever way it is in `text`: lines typed into a `\r\n`
/// file get `\r\n` too.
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
pub(crate) mod tests {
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
            fs::write(path, encode("ONE\ntwo\n", file.format)).unwrap();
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
            fs::write(path, encode("héllo\nworld\n", format)).unwrap();
            fs::read(path).unwrap()
        });
        assert_eq!(written, "héllo\r\nworld\r\n".as_bytes());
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

    /// What `ask` answers. Fails if it waits for something.
    #[cfg(unix)]
    pub(crate) fn soon<T: Send + 'static>(ask: impl FnOnce() -> T + Send + 'static) -> T {
        let (send, answer) = std::sync::mpsc::channel();
        std::thread::spawn(move || send.send(ask()));
        let answer = answer.recv_timeout(std::time::Duration::from_secs(10));
        answer.expect("it waits")
    }

    #[cfg(unix)]
    #[test]
    fn what_is_no_file_is_not_waited_for_and_says_what_it_is() {
        use std::os::unix::{fs::symlink, net::UnixListener};

        let root = std::env::temp_dir().join(format!("xm_pipe-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("own-agents")).unwrap();
        let pipe = root.join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        let _socket = UnixListener::bind(root.join("socket")).unwrap();
        for (name, leads) in [
            ("to-pipe", &*pipe),
            ("to-device", Path::new("/dev/null")),
            ("to-folder", &*root),
            ("own-agents/1.toml", &*pipe),
        ] {
            symlink(leads, root.join(name)).unwrap();
        }
        for (name, what) in [
            ("pipe", "a named pipe"),
            ("to-pipe", "a named pipe"),
            ("socket", "a socket"),
            ("to-device", "a device"),
            ("own-agents", "a folder"),
            ("to-folder", "a folder"),
        ] {
            let path = root.join(name);
            let read = soon(move || read_text_file(path));
            let why = format!("This file could not be read: it is {what}, not a file.");
            assert_eq!(read.unwrap_err().to_string(), why, "{name}");
        }
        // Nor what is one only when it is opened.
        let at = pipe.clone();
        assert!(soon(move || platform::open_at_once(&at)).is_ok());
        // Nor an agent of the user's own, nor the changes to another.
        let at = root.clone();
        let mut own = soon(move || crate::KeptOwnAgents::new(&at).all());
        let why = own.remove(0).1.unwrap_err();
        assert!(why.ends_with("it is a named pipe, not a file"), "{why}");
        let kept = crate::KeptAgentOptions::new(&root);
        let options = crate::AgentOptions {
            command: Some("/bin/one".into()),
            ..Default::default()
        };
        kept.write("plugin", "one", &options).unwrap();
        let mut files = fs::read_dir(root.join("agents")).unwrap();
        let file = files.next().unwrap().unwrap().path();
        fs::remove_file(&file).unwrap();
        symlink(&pipe, &file).unwrap();
        let why = soon(move || kept.read("plugin", "one")).unwrap_err();
        assert!(why.ends_with("it is a named pipe, not a file"), "{why}");
        // A search leaves them out without a word.
        fs::write(root.join("file"), "pipe").unwrap();
        let (at, query) = (
            root.clone(),
            crate::SearchQuery {
                text: "pipe".into(),
                ..Default::default()
            },
        );
        let found = soon(move || {
            let search =
                crate::TextSearch::start(at, &query, &Default::default(), Default::default());
            search.unwrap().map(|it| it.path).collect::<Vec<_>>()
        });
        assert_eq!(found, ["file"]);
        // Nor is one taken to another disk, as nothing would come out of it.
        let (from, to) = (pipe.clone(), root.join("copy"));
        let copied = soon(move || crate::files::copy(&from, &to));
        assert!(copied.unwrap_err().to_string().contains("a named pipe"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn what_becomes_a_pipe_while_it_is_looked_at_is_not_waited_for() {
        use std::os::unix::fs::symlink;
        use std::time::{Duration, Instant};

        let root = std::env::temp_dir().join(format!("xm_pipe-turns-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("text"), "text").unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(root.join("pipe"))
            .status();
        assert!(made.unwrap().success());
        let turn = |at: &Path, leads: &str| {
            symlink(leads, at.join("next")).unwrap();
            fs::rename(at.join("next"), at.join("link")).unwrap();
        };
        turn(&root, "text");
        let (at, start) = (root.clone(), Instant::now());
        let turns = std::thread::spawn(move || {
            while start.elapsed() < Duration::from_millis(500) {
                turn(&at, "pipe");
                turn(&at, "text");
            }
        });
        let link = root.join("link");
        let wrong = soon(move || {
            let reads = std::iter::repeat_with(|| read_whole(&link).map_err(|it| it.to_string()));
            let is_right = |it: &Result<String, String>| match it {
                Ok(text) => text == "text",
                Err(why) => why == "it is a named pipe, not a file",
            };
            let mut reads = reads.take_while(|_| start.elapsed() < Duration::from_millis(500));
            reads.find(|it| !is_right(it))
        });
        assert_eq!(wrong, None);
        turns.join().unwrap();
        // The file waits for its disk as any other.
        let flags = rustix::fs::fcntl_getfl(open_file(&root.join("text")).unwrap());
        assert!(!flags.unwrap().contains(rustix::fs::OFlags::NONBLOCK));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_small_file_is_read_whole_unless_it_is_too_large_or_no_text() {
        let read = with_file("whole", b"0123456789", |path| {
            assert_eq!(read_whole(path).unwrap(), "0123456789");
            (read_bytes(path, 10).unwrap(), read_bytes(path, 9))
        });
        assert_eq!(read.0, b"0123456789");
        assert!(matches!(
            read.1,
            Err(OpenError::TooLarge { size: 10, limit: 9 })
        ));
        let not_text = with_file("whole-bytes", &[0xff], read_whole).unwrap_err();
        assert_eq!(not_text.to_string(), "it is not text in UTF-8");
        let of_size = |size: u64| {
            with_file("whole-large", b"", |path| {
                fs::write(path, vec![b'#'; size as usize]).unwrap();
                read_whole(path).map(|it| it.len() as u64)
            })
        };
        assert_eq!(of_size(MAX_SMALL).unwrap(), MAX_SMALL);
        let why = of_size(MAX_SMALL + 1).unwrap_err();
        assert_eq!(why.to_string(), "it has more than 1 MB");
    }
}
