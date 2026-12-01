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

#[derive(Clone, Debug, PartialEq)]
pub struct Dock {
    size: Pixels,
    visible: bool,
    limits: DockLimits,
}

impl Dock {
    /// Creates a visible dock. `size` is brought within `limits`.
    pub fn new(size: Pixels, limits: DockLimits) -> Self {
        Self {
            size: clamp(size, limits.min, limits.max),
            visible: true,
            limits,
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

    /// Sets the size the user asked for, kept within the dock's limits.
    pub fn resize(&mut self, requested: Pixels) {
        self.size = clamp(requested, self.limits.min, self.limits.max);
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
    fn small_window_squeezes_without_forgetting_the_size() {
        let dock = Dock::new(px(400.0), LIMITS);

        assert_eq!(dock.size_within(px(250.0)), px(250.0));
        // Never below the minimum, even if there is less room than that.
        assert_eq!(dock.size_within(px(50.0)), px(100.0));
        // Room is back: so is the size.
        assert_eq!(dock.size_within(px(1000.0)), px(400.0));
    }
}
