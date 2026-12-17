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

/// Writes `body` as one message. Does not flush.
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
