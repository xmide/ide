//! One message on the wire.
//!
//! The protocols of language servers and debug adapters send each message as headers, an empty line and a body, with `\r\n` after
//! every header:
//!
//! ```text
//! Content-Length: 52\r\n
//! \r\n
//! {"jsonrpc":"2.0","method":"initialized","params":{}}
//! ```
//!
//! `Content-Length` is the size of the body in bytes and the only header that matters; a
//! `Content-Type` may come too and is ignored, the body being UTF-8 JSON either way.
//!
//! That of coding agents sends each as a line, with no newline inside. [`Framing`] is which of
//! the two.

use std::fmt;
use std::io::{self, BufRead, Read, Write};

/// Why a conversation cannot go on.
#[derive(Debug)]
pub enum Error {
    /// Reading or writing failed.
    Io(io::Error),
    /// What arrived is not a message: the reason, for a log.
    Malformed(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Malformed(reason) => write!(f, "malformed message: {reason}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// The longest header line taken. Real ones have some thirty bytes; what is longer is not a
/// header, and reading on would only fill the memory.
pub const MAX_HEADER_SIZE: usize = 4096;

/// The largest body taken. Far above any real message, and low enough that a wrong number
/// in the header does not ask for all the memory there is.
pub const MAX_BODY_SIZE: usize = 256 * 1024 * 1024;

/// The longest line taken as a message. What an agent sends in one can be a picture, never this
/// much; and one that never ends its line does not fill the memory.
pub const MAX_LINE_SIZE: usize = 64 * 1024 * 1024;

/// How the messages of a conversation are told apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    /// Each with its length before it, for language servers and debug adapters. What is not a
    /// message leaves no way to find where the next one starts.
    Headers,
    /// Each on a line of its own, for coding agents. After a line that is not a message the
    /// next one may be.
    Lines,
}

impl Framing {
    /// Writes `body` as one message. Does not flush.
    pub(crate) fn write(self, writer: &mut impl Write, body: &[u8]) -> io::Result<()> {
        match self {
            Self::Headers => write_frame(writer, body),
            Self::Lines => write_line(writer, body),
        }
    }

    /// Reads one message, as [`read_frame`] does.
    pub(crate) fn read(self, reader: &mut impl BufRead) -> Result<Option<Vec<u8>>, Error> {
        match self {
            Self::Headers => read_frame(reader),
            Self::Lines => read_line(reader),
        }
    }
}

/// Writes `body` as a line. It has no newline inside: JSON has none, unless it is written to
/// be read by a person. Does not flush.
pub fn write_line(writer: &mut impl Write, body: &[u8]) -> io::Result<()> {
    writer.write_all(body)?;
    writer.write_all(b"\n")
}

/// Reads one line that is not blank, without its end, waiting for as much as it needs. `None`
/// when the other side has closed. What it wrote last counts also if the line has no end.
pub fn read_line(reader: &mut impl BufRead) -> Result<Option<Vec<u8>>, Error> {
    read_line_up_to(MAX_LINE_SIZE, reader)
}

/// [`read_line`], with another limit.
pub(crate) fn read_line_up_to(
    most: usize,
    reader: &mut impl BufRead,
) -> Result<Option<Vec<u8>>, Error> {
    loop {
        let mut line = Vec::new();
        // One byte more than allowed, for the newline.
        let mut limited = reader.take(most as u64 + 1);
        if limited.read_until(b'\n', &mut line)? == 0 {
            return Ok(None);
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        } else if line.len() > most {
            return Err(malformed(format!("a line of more than {most} bytes")));
        }
        if !line.trim_ascii().is_empty() {
            return Ok(Some(line));
        }
    }
}

/// Writes `body` as one message, with its length before it. Does not flush.
pub fn write_frame(writer: &mut impl Write, body: &[u8]) -> io::Result<()> {
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(body)
}

/// Reads one message and returns its body, waiting for as much as it needs. `None` when
/// the other side has closed between two messages: the orderly end.
pub fn read_frame(reader: &mut impl BufRead) -> Result<Option<Vec<u8>>, Error> {
    let mut length = None;
    let mut first = true;
    loop {
        let Some(line) = read_header_line(reader)? else {
            return match first {
                true => Ok(None),
                false => Err(malformed("the headers end in the middle")),
            };
        };
        first = false;
        if line.is_empty() {
            break;
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(malformed(format!("header without a colon: {line:?}")));
        };
        if name.trim().eq_ignore_ascii_case("Content-Length") {
            let value = value.trim();
            let size = value.parse::<usize>();
            let size = size.map_err(|_| malformed(format!("Content-Length is {value:?}")))?;
            length = Some(size);
        }
    }
    let length = length.ok_or_else(|| malformed("no Content-Length header"))?;
    if length > MAX_BODY_SIZE {
        return Err(malformed(format!("a body of {length} bytes is too large")));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(Some(body))
}

/// One line of the headers without its end, empty for the line that ends them. `None` if
/// there is nothing more to read.
fn read_header_line(reader: &mut impl BufRead) -> Result<Option<String>, Error> {
    let mut line = Vec::new();
    // One byte more than allowed, to tell a line that long from one that is too long.
    let mut limited = reader.take(MAX_HEADER_SIZE as u64 + 1);
    limited.read_until(b'\n', &mut line)?;
    if line.is_empty() {
        return Ok(None);
    }
    if line.pop() != Some(b'\n') {
        return Err(malformed(match line.len() >= MAX_HEADER_SIZE {
            true => "a header line is too long",
            false => "the headers end in the middle",
        }));
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    String::from_utf8(line)
        .map(Some)
        .map_err(|_| malformed("a header is not text"))
}

fn malformed(reason: impl Into<String>) -> Error {
    Error::Malformed(reason.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufReader;

    /// Gives what it has a few bytes at a time, as a pipe may.
    struct Trickle<'a>(&'a [u8]);

    impl Read for Trickle<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let count = self.0.len().min(buffer.len()).min(3);
            buffer[..count].copy_from_slice(&self.0[..count]);
            self.0 = &self.0[count..];
            Ok(count)
        }
    }

    fn reason(wire: &[u8]) -> String {
        match read_frame(&mut &*wire) {
            Err(Error::Malformed(reason)) => reason,
            other => panic!("read {other:?}"),
        }
    }

    #[test]
    fn messages_are_read_back_as_written_in_pieces_or_together() {
        let mut wire = Vec::new();
        write_frame(&mut wire, b"{\"a\":1}").unwrap();
        write_frame(&mut wire, "{\"b\":\"\u{e9}\"}".as_bytes()).unwrap();
        write_frame(&mut wire, b"").unwrap();
        assert!(wire.starts_with(b"Content-Length: 7\r\n\r\n{\"a\":1}Content-Length: 10\r\n"));

        // All at once, and three bytes at a time through a small buffer.
        let mut together = &*wire;
        let mut pieces = BufReader::with_capacity(5, Trickle(&wire));
        for body in ["{\"a\":1}", "{\"b\":\"\u{e9}\"}", ""] {
            assert_eq!(read_frame(&mut together).unwrap().unwrap(), body.as_bytes());
            assert_eq!(read_frame(&mut pieces).unwrap().unwrap(), body.as_bytes());
        }
        // Closed between two messages.
        assert!(read_frame(&mut together).unwrap().is_none());
        assert!(read_frame(&mut pieces).unwrap().is_none());
    }

    #[test]
    fn a_line_is_a_message_and_blank_ones_are_not() {
        let mut wire = Vec::new();
        write_line(&mut wire, b"{\"a\":1}").unwrap();
        wire.extend(b"\n \r\n{\"b\":2}\r\n{\"c\":3}");
        let mut pieces = BufReader::with_capacity(5, Trickle(&wire));
        let mut next = || read_line(&mut pieces).unwrap();
        assert_eq!(next().unwrap(), b"{\"a\":1}");
        // The end of a line of Windows is a space to JSON.
        assert_eq!(next().unwrap(), b"{\"b\":2}\r");
        // Closed before the line ended.
        assert_eq!(next().unwrap(), b"{\"c\":3}");
        assert!(next().is_none());
    }

    #[test]
    fn a_line_that_is_too_long_is_an_error() {
        let read = |wire: &[u8]| read_line_up_to(4, &mut &*wire);
        assert_eq!(read(b"1234\n").unwrap().unwrap(), b"1234");
        assert_eq!(read(b"1234").unwrap().unwrap(), b"1234");
        for long in [&b"12345\n"[..], b"12345", b"123456789"] {
            let Err(Error::Malformed(reason)) = read(long) else {
                panic!("read");
            };
            assert_eq!(reason, "a line of more than 4 bytes");
        }
    }

    #[test]
    fn other_headers_are_ignored_and_names_are_in_any_case() {
        let wire = b"Content-Type: application/vscode-jsonrpc; charset=utf-8\r\n\
                     content-length:2\r\n\r\n{}";
        assert_eq!(read_frame(&mut &wire[..]).unwrap().unwrap(), b"{}");
    }

    #[test]
    fn what_is_not_a_message_is_an_error() {
        assert_eq!(reason(b"\r\n{}"), "no Content-Length header");
        assert_eq!(
            reason(b"Content-Length: two\r\n\r\n{}"),
            "Content-Length is \"two\""
        );
        assert_eq!(
            reason(b"Content-Length: -2\r\n\r\n{}"),
            "Content-Length is \"-2\""
        );
        assert_eq!(
            reason(b"hello\r\n\r\n"),
            "header without a colon: \"hello\""
        );
        assert_eq!(
            reason(b"Content-Length: 2\r\n"),
            "the headers end in the middle"
        );
        assert_eq!(reason(b"Content-Len"), "the headers end in the middle");
        assert_eq!(reason(b"Content-\xff: 2\r\n\r\n"), "a header is not text");
        let long = [b'x'; MAX_HEADER_SIZE + 10];
        assert_eq!(reason(&long), "a header line is too long");
        let huge = format!("Content-Length: {}\r\n\r\n", MAX_BODY_SIZE + 1);
        assert!(reason(huge.as_bytes()).ends_with("is too large"));

        // The body ends before its length.
        let short = read_frame(&mut &b"Content-Length: 5\r\n\r\n{}"[..]);
        assert!(
            matches!(short, Err(Error::Io(error)) if error.kind() == io::ErrorKind::UnexpectedEof)
        );
    }
}
