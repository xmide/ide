//! Where a popup about a place of the text goes: beside its line, never over it.

use std::ops::Range;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Position, Style, Window, point, px,
};

use crate::editor::Editor;

/// What is left free between a popup and the edges of the window.
const MARGIN: Pixels = px(4.0);

/// The side of its line a popup goes to if there is room.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Side {
    Above,
    /// Below, if a popup this tall has the room. One that changes its size gives the
    /// largest, not to jump from one side to the other.
    Below(Pixels),
}

/// The line a popup is about and the room around it, in the window.
#[derive(Clone, Debug)]
pub(crate) struct LinePlace {
    /// Where the popup starts, unless it would go past the right edge of the window.
    pub(crate) x: Pixels,
    /// The top and the bottom of the line.
    pub(crate) line: Range<Pixels>,
    /// The top of the editor: over it is what is not the editor's.
    pub(crate) editor_top: Pixels,
    pub(crate) side: Side,
}

impl LinePlace {
    /// The tallest a popup can be in a window `height` tall and still not cover the line.
    pub(crate) fn max_height(&self, height: Pixels) -> Pixels {
        let (above, below) = (self.line.start, height - self.line.end);
        (above.max(below) - MARGIN).max(px(0.0))
    }

    /// The top of a popup `popup` tall in a window `height` tall: on the side it prefers,
    /// if there is room, or else on the other. Over what is above the editor only if it
    /// does not fit below.
    fn top(&self, popup: Pixels, height: Pixels) -> Pixels {
        let above = self.line.start - popup;
        let fits_below = |popup| self.line.end + popup <= height - MARGIN;
        let prefers_below = match self.side {
            Side::Above => false,
            Side::Below(tallest) => fits_below(popup.max(tallest)),
        };
        if prefers_below || (above < self.editor_top && fits_below(popup)) {
            return self.line.end;
        }
        above
    }
}

impl Editor {
    /// The place of a popup about what is `x` across the row `row` of the text, which is
    /// the line of that number while lines are not wrapped. See [`Editor::row_place`].
    pub(crate) fn line_place(&self, row: usize, x: Pixels, side: Side) -> LinePlace {
        let top = self.text_origin.y + self.options.line_height * row as f32 - px(self.scroll.y);
        LinePlace {
            x: self.text_origin.x + x - px(self.scroll.x),
            line: top..top + self.options.line_height,
            editor_top: self.text_origin.y,
            side,
        }
    }
}

/// `popup`, drawn at `place`. No taller than [`LinePlace::max_height`], or it goes past the
/// top of the window.
pub(crate) fn beside_line(place: LinePlace, popup: AnyElement) -> BesideLine {
    BesideLine { place, popup }
}

pub(crate) struct BesideLine {
    place: LinePlace,
    popup: AnyElement,
}

impl IntoElement for BesideLine {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for BesideLine {
    /// The layout of the popup, to know its size once it is laid out.
    type RequestLayoutState = LayoutId;
    type PrepaintState = ();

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
        cx: &mut App,
    ) -> (LayoutId, LayoutId) {
        let popup = self.popup.request_layout(window, cx);
        // It takes no room from what is around it.
        let style = Style {
            position: Position::Absolute,
            ..Style::default()
        };
        (window.request_layout(style, [popup], cx), popup)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        popup: &mut LayoutId,
        window: &mut Window,
        cx: &mut App,
    ) {
        let popup = window.layout_bounds(*popup);
        let view = window.viewport_size();
        let last = view.width - MARGIN - popup.size.width;
        let x = self.place.x.min(last).max(MARGIN);
        let y = self.place.top(popup.size.height, view.height);
        let offset = point(x, y) - popup.origin;
        let offset = point(offset.x.round(), offset.y.round());
        window.with_element_offset(offset, |window| self.popup.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut LayoutId,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.popup.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_popup_goes_to_the_side_of_the_line_with_room() {
        // An editor that starts at 60, in a window 600 tall.
        let height = px(600.0);
        let place = |line: f32| LinePlace {
            x: px(0.0),
            line: px(line)..px(line + 20.0),
            editor_top: px(60.0),
            side: Side::Above,
        };
        let top = |line: f32, popup: f32| f32::from(place(line).top(px(popup), height));
        assert_eq!(top(300.0, 100.0), 200.0);
        // Exactly the room there is in the editor, and more.
        assert_eq!(top(160.0, 100.0), 60.0);
        assert_eq!(top(159.0, 100.0), 179.0);
        assert_eq!(top(60.0, 40.0), 80.0);
        // In neither: over what is above the editor, not over the line.
        assert_eq!(top(350.0, 300.0), 50.0);
        // The tallest fits on one side of any line.
        for line in [60.0, 200.0, 290.0, 400.0, 580.0] {
            let tallest = f32::from(place(line).max_height(height));
            let top = top(line, tallest);
            let beside = top + tallest <= line || top >= line + 20.0;
            assert!(
                beside && top >= 4.0 && top + tallest <= 596.0,
                "{line}: {top}"
            );
        }

        // One that prefers to be below, and can be 100 tall.
        let top = |line: f32, popup: f32| {
            let side = Side::Below(px(100.0));
            let place = LinePlace {
                side,
                ..place(line)
            };
            f32::from(place.top(px(popup), height))
        };
        assert_eq!(top(300.0, 100.0), 320.0);
        assert_eq!(top(476.0, 100.0), 496.0);
        assert_eq!(top(477.0, 100.0), 377.0);
        // It stays on that side of the line, and by it, when it is shorter.
        assert_eq!(top(476.0, 30.0), 496.0);
        assert_eq!(top(477.0, 30.0), 447.0);
    }
}
