//! What a piece of code is, for colouring it.

use std::ops::Range;

/// The kinds of code a theme gives a colour to. Whatever understands a language (a parser)
/// says which kind each piece of text is; the theme says which colour each kind has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SyntaxKind {
    Comment,
    Keyword,
    String,
    Number,
    /// A named value that does not change: `true`, `None`, `MAX_SIZE`.
    Constant,
    Type,
    Function,
    Variable,
    /// A field of a structure or a key of a map.
    Property,
    Operator,
    Punctuation,
    /// An annotation on code: `#[derive(..)]`, `@Override`.
    Attribute,
}

impl SyntaxKind {
    pub const ALL: [SyntaxKind; 12] = [
        Self::Comment,
        Self::Keyword,
        Self::String,
        Self::Number,
        Self::Constant,
        Self::Type,
        Self::Function,
        Self::Variable,
        Self::Property,
        Self::Operator,
        Self::Punctuation,
        Self::Attribute,
    ];
}

/// A stretch of a buffer and what it is. `range` is in buffer offsets (bytes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HighlightSpan {
    pub range: Range<usize>,
    pub kind: SyntaxKind,
}

impl HighlightSpan {
    pub fn new(range: Range<usize>, kind: SyntaxKind) -> Self {
        Self { range, kind }
    }
}
