use gpui::Hsla;
use xm_text::SyntaxKind;

use crate::{SemanticKind, ThemeColors};

/// A colour to draw something with later: one the theme has, by its role, or a fixed one.
/// What keeps this, and [resolves](Color::resolve) it each time it is drawn, follows the
/// theme when it changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    Text,
    Muted,
    Accent,
    Info,
    Warning,
    Error,
    Border,
    /// Behind something that stands out from what is around it.
    Surface,
    Breakpoint,
    BreakpointDisabled,
    DebugStoppedLine,
    DebugChosenFrameLine,
    DebugStoppedLineBackground,
    DebugChosenFrameLineBackground,
    TestPassed,
    TestFailed,
    Syntax(SyntaxKind),
    /// As the theme colours what only a language server tells apart; where it gives no
    /// such colour, as what that is for the syntax.
    Semantic(SemanticKind),
    /// As `0xRRGGBBAA`.
    Rgba(u32),
}

impl Color {
    #[must_use]
    pub fn resolve(self, colors: &ThemeColors) -> Hsla {
        match self {
            Self::Text => colors.text,
            Self::Muted => colors.text_muted,
            Self::Accent => colors.accent,
            Self::Info => colors.notification_info,
            Self::Warning => colors.notification_warning,
            Self::Error => colors.notification_error,
            Self::Border => colors.border,
            Self::Surface => colors.elevated_background,
            Self::Breakpoint => colors.breakpoint,
            Self::BreakpointDisabled => colors.breakpoint_disabled,
            Self::DebugStoppedLine => colors.debug_stopped_line,
            Self::DebugChosenFrameLine => colors.debug_chosen_frame_line,
            Self::DebugStoppedLineBackground => colors.debug_stopped_line_background,
            Self::DebugChosenFrameLineBackground => colors.debug_chosen_frame_line_background,
            Self::TestPassed => colors.test_passed,
            Self::TestFailed => colors.test_failed,
            Self::Syntax(kind) => colors.syntax.color(kind),
            Self::Semantic(kind) => colors.semantic_color(kind),
            Self::Rgba(rgba) => gpui::rgba(rgba).into(),
        }
    }
}
