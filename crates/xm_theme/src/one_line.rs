//! A text on one line, which ends in an ellipsis if it does not fit.
//!
//! That of GPUI 0.2 (`truncate`, `text_ellipsis`) is not to be used. It cuts the styles of the
//! text with the text, and has those of the cut one when it is measured again: a text that
//! gets more room the second time loses a part, and if it has a letter of more than one byte
//! where the styles end now, the application ends. Here nothing is kept: the text is cut when
//! its place is known, once.

use gpui::{
    App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, ParentElement, Pixels, ShapedLine, SharedString, Style, Styled,
    TextAlign, Window, point, px, size,
};

const ELLIPSIS: &str = "…";

/// Puts a text on one line in an element.
pub trait OneLine: Styled + ParentElement + Sized {
    /// Has `text` on one line, cut with an ellipsis where the element ends.
    #[must_use]
    fn one_line(self, text: impl Into<SharedString>) -> Self {
        self.overflow_hidden()
            .child(LineOfText(on_one_line(text.into())))
    }
}

impl<E: Styled + ParentElement> OneLine for E {}

/// What is said on several lines goes on: a line that is shaped may have no line break.
fn on_one_line(text: SharedString) -> SharedString {
    match text.contains(['\n', '\r']) {
        true => text.replace("\r\n", " ").replace(['\n', '\r'], " ").into(),
        false => text,
    }
}

struct LineOfText(SharedString);

/// `text` in the style of what it is in.
fn shape(text: SharedString, window: &Window) -> ShapedLine {
    let style = window.text_style();
    let size = style.font_size.to_pixels(window.rem_size());
    let run = style.to_run(text.len());
    window.text_system().shape_line(text, size, &[run], None)
}

/// As texts that may wrap have it: not made a whole number.
fn line_height(window: &Window) -> Pixels {
    let style = window.text_style();
    style
        .line_height
        .to_pixels(style.font_size, window.rem_size())
}

/// As much of `whole` as there is room for, with the ellipsis.
fn cut(whole: ShapedLine, room: Pixels, window: &Window, cx: &App) -> ShapedLine {
    // Its place may be a part of a pixel narrower than it was measured, to begin at a whole
    // one.
    if whole.width <= room + px(0.5) {
        return whole;
    }
    let style = window.text_style();
    let size = style.font_size.to_pixels(window.rem_size());
    // The styles are changed with the text, and are not used again.
    let mut runs = vec![style.to_run(whole.text.len())];
    let mut wrapper = cx.text_system().line_wrapper(style.font(), size);
    let text = wrapper.truncate_line(whole.text.clone(), room, ELLIPSIS, &mut runs);
    shape(text, window)
}

impl IntoElement for LineOfText {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for LineOfText {
    type RequestLayoutState = ShapedLine;
    type PrepaintState = ShapedLine;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, ShapedLine) {
        let line = shape(self.0.clone(), window);
        let (width, height) = (line.width.ceil(), line_height(window));
        let measure =
            move |known: gpui::Size<Option<Pixels>>, room: gpui::Size<_>, _: &mut _, _: &mut _| {
                let fits = match room.width {
                    AvailableSpace::Definite(room) => width.min(room),
                    _ => width,
                };
                size(known.width.unwrap_or(fits), height)
            };
        let layout = window.request_measured_layout(Style::default(), measure);
        (layout, line)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        line: &mut ShapedLine,
        window: &mut Window,
        cx: &mut App,
    ) -> ShapedLine {
        cut(std::mem::take(line), bounds.size.width, window, cx)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut ShapedLine,
        line: &mut ShapedLine,
        window: &mut Window,
        cx: &mut App,
    ) {
        let left = bounds.size.width - line.width;
        let left = match window.text_style().text_align {
            TextAlign::Left => px(0.0),
            TextAlign::Center => left / 2.0,
            TextAlign::Right => left,
        };
        let origin = bounds.origin + point(left.max(px(0.0)), px(0.0));
        let height = line_height(window);
        // One that cannot be drawn is not: the rest of the window is.
        let _ = line.paint_background(origin, height, window, cx);
        let _ = line.paint(origin, height, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;

    #[gpui::test]
    fn a_text_is_cut_where_a_letter_starts_and_is_whole_again(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        cx.update(|window, cx| {
            for text in [
                "canción más larga.rs",
                "src/old → src/new",
                "日本語のファイル名",
                "plain",
            ] {
                let whole = shape(text.into(), window);
                let mut last = 0;
                for room in 0..=f32::from(whole.width.ceil()) as usize {
                    let shown = cut(whole.clone(), px(room as f32), window, cx);
                    let is_whole = shown.text == whole.text;
                    let start = shown.text.trim_end_matches(ELLIPSIS);
                    assert!(is_whole || text.starts_with(start), "{}", shown.text);
                    assert!(is_whole || shown.text.ends_with(ELLIPSIS));
                    assert!(start.len() >= last, "{}", shown.text);
                    last = start.len();
                }
                assert_eq!(last, text.len());
            }
        });
        assert_eq!(on_one_line("a\r\nb\nc".into()), "a b c");
    }
}
