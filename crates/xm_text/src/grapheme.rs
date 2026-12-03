//! Grapheme clusters: what a reader takes for one character.
//!
//! One character on screen can be several Unicode code points: a letter and a combining
//! accent (`e` + `◌́`), a flag (two regional indicators), an emoji with a skin tone, a family
//! joined with zero-width joiners, a `\r\n` line ending. Unicode calls such a group an
//! *extended grapheme cluster*, and a cursor must never be inside one.
//!
//! The rules are those of Unicode (UAX #29), implemented by the `unicode-segmentation`
//! crate. This module only feeds it the text of a rope piece by piece, so finding a boundary
//! reads the few characters around the position, not the whole text.

use ropey::Rope;
use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete};

/// Which way to look for a boundary.
#[derive(Clone, Copy)]
enum Step {
    Back,
    Forward,
}

/// Whether a cursor can be at `offset`: it is not inside a cluster. `offset` must be where
/// a code point starts, and not past the end.
pub(crate) fn is_boundary(rope: &Rope, offset: usize) -> bool {
    if offset == 0 || offset == rope.len_bytes() {
        return true;
    }
    // Between two ASCII characters there is always a boundary, except inside `\r\n`. This
    // is nearly every position of nearly every source file, and needs no table.
    let (before, after) = (rope.byte(offset - 1), rope.byte(offset));
    if before.is_ascii() && after.is_ascii() {
        return !(before == b'\r' && after == b'\n');
    }
    let (chunk, chunk_start, _, _) = rope.chunk_at_byte(offset);
    let mut cursor = GraphemeCursor::new(offset, rope.len_bytes(), true);
    loop {
        match cursor.is_boundary(chunk, chunk_start) {
            Ok(is_boundary) => return is_boundary,
            Err(GraphemeIncomplete::PreContext(end)) => provide_context(&mut cursor, rope, end),
            // Nothing else is asked of someone who gave the chunk containing the offset.
            Err(_) => return true,
        }
    }
}

/// The boundary before `offset`, which stays at the start of the text.
pub(crate) fn prev_boundary(rope: &Rope, offset: usize) -> usize {
    boundary(rope, offset, Step::Back)
}

/// The boundary after `offset`, which stays at the end of the text.
pub(crate) fn next_boundary(rope: &Rope, offset: usize) -> usize {
    boundary(rope, offset, Step::Forward)
}

fn boundary(rope: &Rope, offset: usize, step: Step) -> usize {
    let len = rope.len_bytes();
    let (mut chunk, mut chunk_start, _, _) = rope.chunk_at_byte(offset);
    let mut cursor = GraphemeCursor::new(offset, len, true);
    loop {
        let found = match step {
            Step::Back => cursor.prev_boundary(chunk, chunk_start),
            Step::Forward => cursor.next_boundary(chunk, chunk_start),
        };
        match found {
            Ok(Some(boundary)) => return boundary,
            // There is none that way: `offset` is at that end of the text.
            Ok(None) => return offset,
            // The cluster goes on in the piece of the rope before this one, or after it.
            Err(GraphemeIncomplete::PrevChunk) => {
                (chunk, chunk_start, _, _) = rope.chunk_at_byte(chunk_start - 1);
            }
            Err(GraphemeIncomplete::NextChunk) => {
                (chunk, chunk_start, _, _) = rope.chunk_at_byte(chunk_start + chunk.len());
            }
            Err(GraphemeIncomplete::PreContext(end)) => provide_context(&mut cursor, rope, end),
            Err(GraphemeIncomplete::InvalidOffset) => return offset,
        }
    }
}

/// Some rules look further back than the cluster itself (how many flags came before this
/// one?). The cursor asks for the text ending at `end`; it is given the piece that has it.
fn provide_context(cursor: &mut GraphemeCursor, rope: &Rope, end: usize) {
    let (chunk, chunk_start, _, _) = rope.chunk_at_byte(end - 1);
    cursor.provide_context(chunk, chunk_start);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every boundary of `text`, found three ways that must agree.
    fn boundaries(text: &str) -> Vec<usize> {
        let rope = Rope::from_str(text);
        let asked: Vec<usize> = (0..=text.len())
            .filter(|offset| text.is_char_boundary(*offset) && is_boundary(&rope, *offset))
            .collect();
        let mut forward = vec![0];
        while *forward.last().unwrap() < text.len() {
            forward.push(next_boundary(&rope, *forward.last().unwrap()));
        }
        let mut backward = vec![text.len()];
        while *backward.last().unwrap() > 0 {
            backward.push(prev_boundary(&rope, *backward.last().unwrap()));
        }
        backward.reverse();
        assert_eq!(asked, forward, "{text:?}");
        assert_eq!(asked, backward, "{text:?}");
        asked
    }

    #[test]
    fn a_cluster_is_one_step() {
        assert_eq!(boundaries(""), [0]);
        assert_eq!(boundaries("ab"), [0, 1, 2]);
        // e + combining acute accent (2 bytes).
        assert_eq!(boundaries("e\u{301}x"), [0, 3, 4]);
        // Two flags: four regional indicators of 4 bytes, paired from the start.
        assert_eq!(boundaries("🇪🇸🇫🇷"), [0, 8, 16]);
        // Waving hand + skin tone.
        assert_eq!(boundaries("a👋🏽b"), [0, 1, 9, 10]);
        // A family: three emoji joined by two zero-width joiners (3 bytes each).
        assert_eq!(boundaries("👨\u{200d}👩\u{200d}👧!"), [0, 18, 19]);
        // Line endings: \r\n is one, a lone \r or \n too.
        assert_eq!(boundaries("a\r\n\n\rb"), [0, 1, 3, 4, 5, 6]);
    }

    #[test]
    fn clusters_are_found_across_the_pieces_of_a_large_rope() {
        // Long enough for the rope to be in many pieces, with clusters wherever they are cut.
        let text = "e\u{301}🇪🇸👨\u{200d}👩\u{200d}👧".repeat(2000);
        let rope = Rope::from_str(&text);
        assert!(rope.chunks().count() > 4);
        let mut offset = 0;
        let mut steps = 0;
        while offset < text.len() {
            let next = next_boundary(&rope, offset);
            assert_eq!(prev_boundary(&rope, next), offset);
            assert!(is_boundary(&rope, next));
            offset = next;
            steps += 1;
        }
        assert_eq!(steps, 3 * 2000);
    }
}
