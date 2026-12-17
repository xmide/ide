//! State of a dock: a resizable, hideable region on an edge of the window.
//!
//! This is only the model (numbers and a flag); drawing and mouse handling live in
//! [`crate::Workspace`]. "Size" is the dimension the user can drag: width for the side dock,
//! height for the bottom dock.

use gpui::Pixels;

/// The smallest and largest size a dock may be dragged to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DockLimits {
    pub min: Pixels,
    pub max: Pixels,
}

/// A dock dragged to less than this share of its minimum size is hidden. Between that and
/// the minimum it stays at its minimum, so there is some way to go before it disappears.
const COLLAPSE_SHARE: f32 = 0.5;

#[derive(Clone, Debug, PartialEq)]
pub struct Dock {
    size: Pixels,
    visible: bool,
    limits: DockLimits,
    /// The size when the drag going on started: what the dock gets back if that drag
    /// hides it. See [`Self::drag_to`].
    size_before_drag: Pixels,
}

impl Dock {
    /// Creates a visible dock. `size` is brought within `limits`.
    pub fn new(size: Pixels, limits: DockLimits) -> Self {
        let size = clamp(size, limits.min, limits.max);
        Self {
            size,
            visible: true,
            limits,
            size_before_drag: size,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Shows a hidden dock or hides a visible one. The size is kept, so a dock comes back
    /// exactly as it was.
    pub fn toggle(&mut self) {
        self.visible = !self.visible;
    }

    /// Makes the dock visible, at the size it last had.
    pub fn show(&mut self) {
        self.visible = true;
    }

    /// Hides the dock. The size is kept, as in [`Self::toggle`].
    pub fn hide(&mut self) {
        self.visible = false;
    }

    /// Sets the size the user asked for, kept within the dock's limits.
    pub fn resize(&mut self, requested: Pixels) {
        self.size = clamp(requested, self.limits.min, self.limits.max);
    }

    /// The user took hold of the dock's edge. Call it before the [`Self::drag_to`]s of that
    /// drag.
    pub fn start_drag(&mut self) {
        self.size_before_drag = self.size;
    }

    /// The user dragged the dock's edge to where the dock would be `requested` in size.
    ///
    /// Within the limits that is a resize. Dragged well below the minimum the dock is
    /// hidden, exactly as [`Self::toggle`] would hide it, and with the size it had when the
    /// drag started: shrinking it on the way to hiding it is not what is remembered.
    /// Dragged back out, in the same drag or in one that starts on the hidden dock's edge,
    /// it shows again and follows the pointer.
    pub fn drag_to(&mut self, requested: Pixels) {
        if requested < self.limits.min * COLLAPSE_SHARE {
            self.visible = false;
            self.size = self.size_before_drag;
        } else {
            self.visible = true;
            self.resize(requested);
        }
    }

    /// The size to draw the dock at when only `available` space can be given to it.
    ///
    /// The stored size is not changed, so a dock squeezed by a small window grows back when
    /// the window does. The minimum wins over `available`: a dock is never drawn smaller than
    /// its minimum.
    pub fn size_within(&self, available: Pixels) -> Pixels {
        clamp(self.size, self.limits.min, available)
    }
}

/// `value` limited to `min..=max`; `min` wins if the range is empty.
fn clamp(value: Pixels, min: Pixels, max: Pixels) -> Pixels {
    value.min(max).max(min)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    const LIMITS: DockLimits = DockLimits {
        min: px(100.0),
        max: px(500.0),
    };

    #[test]
    fn resize_stays_within_limits() {
        let mut dock = Dock::new(px(200.0), LIMITS);

        dock.resize(px(300.0));
        assert_eq!(dock.size_within(px(1000.0)), px(300.0));

        dock.resize(px(10.0));
        assert_eq!(dock.size_within(px(1000.0)), px(100.0));

        dock.resize(px(9000.0));
        assert_eq!(dock.size_within(px(1000.0)), px(500.0));
    }

    #[test]
    fn initial_size_is_brought_within_limits() {
        let dock = Dock::new(px(5.0), LIMITS);
        assert_eq!(dock.size_within(px(1000.0)), px(100.0));
    }

    #[test]
    fn toggle_keeps_the_size() {
        let mut dock = Dock::new(px(320.0), LIMITS);
        assert!(dock.is_visible());

        dock.toggle();
        assert!(!dock.is_visible());

        dock.toggle();
        assert!(dock.is_visible());
        assert_eq!(dock.size_within(px(1000.0)), px(320.0));
    }

    #[test]
    fn dragging_well_below_the_minimum_hides_the_dock_at_the_size_it_had() {
        let mut dock = Dock::new(px(320.0), LIMITS);
        dock.start_drag();
        dock.drag_to(px(250.0));
        assert_eq!(dock.size_within(px(1000.0)), px(250.0));
        // Below the minimum, but not by enough: it stays at its minimum.
        dock.drag_to(px(60.0));
        assert!(dock.is_visible());
        assert_eq!(dock.size_within(px(1000.0)), px(100.0));
        // Past half the minimum, and past the edge of the window.
        dock.drag_to(px(49.0));
        assert!(!dock.is_visible());
        dock.drag_to(px(-30.0));
        assert!(!dock.is_visible());

        // Shown again by its toggle, it is as wide as before the drag.
        dock.toggle();
        assert!(dock.is_visible());
        assert_eq!(dock.size_within(px(1000.0)), px(320.0));
    }

    #[test]
    fn dragging_a_hidden_dock_out_shows_it_under_the_pointer() {
        let mut dock = Dock::new(px(320.0), LIMITS);
        dock.toggle();
        dock.start_drag();
        dock.drag_to(px(20.0));
        assert!(!dock.is_visible());
        // Far enough to be a dock: it appears at its minimum, then follows.
        dock.drag_to(px(50.0));
        assert!(dock.is_visible());
        assert_eq!(dock.size_within(px(1000.0)), px(100.0));
        dock.drag_to(px(180.0));
        assert_eq!(dock.size_within(px(1000.0)), px(180.0));
        // Back in, without letting go: hidden again, at the size it had before.
        dock.drag_to(px(10.0));
        assert!(!dock.is_visible());
        dock.show();
        assert_eq!(dock.size_within(px(1000.0)), px(320.0));
    }

    #[test]
    fn small_window_squeezes_without_forgetting_the_size() {
        let dock = Dock::new(px(400.0), LIMITS);

        assert_eq!(dock.size_within(px(250.0)), px(250.0));
        // Never below the minimum, even if there is less room than that.
        assert_eq!(dock.size_within(px(50.0)), px(100.0));
        // Room is back: so is the size.
        assert_eq!(dock.size_within(px(1000.0)), px(400.0));
    }
}
