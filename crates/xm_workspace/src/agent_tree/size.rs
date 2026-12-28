//! How large the cards of the tree are drawn, and what they say in each size.
//!
//! No text is smaller than in the panel: a smaller card says less, and the rest beside the pointer.

/// What a card says beside its name, how it goes and how many are under it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Says {
    Nothing,
    /// Whose subagent it is, or how far its plan is. While they are folded, how those go that are
    /// under it.
    Whose,
    /// Both, and what it was given to do.
    Given,
}

/// All in points.
pub(super) struct Size {
    pub says: Says,
    /// How many times as large as in the panel the texts are.
    pub by: f32,
    /// How wide a column is, with what is before its cards. Narrower only if one has no room.
    pub width: [f32; 2],
    pub height: f32,
    /// What is over each card for the lines.
    pub gap: f32,
    /// How far in the cards of a column are, and each level more.
    pub step: f32,
    /// What a card has over and under its texts.
    pub padding: f32,
}

const fn small(says: Says, width: [f32; 2], height: f32, padding: f32) -> Size {
    Size {
        says,
        by: 1.0,
        width,
        height,
        gap: 12.0,
        step: 8.0,
        padding,
    }
}

const fn whole(by: f32) -> Size {
    Size {
        says: Says::Given,
        by,
        width: [236.0 * by, 320.0 * by],
        height: 96.0 * by,
        gap: 20.0 * by,
        step: 16.0 * by,
        padding: 7.0 * by,
    }
}

/// From the smallest.
pub(super) const SIZES: [Size; 5] = [
    small(Says::Nothing, [164.0, 220.0], 46.0, 3.0),
    small(Says::Whose, [196.0, 270.0], 54.0, 7.0),
    whole(1.0),
    whole(1.25),
    whole(1.5),
];
/// The one that they have at first.
pub(super) const NORMAL: usize = 2;

impl Size {
    /// How high a row is.
    pub fn row(&self) -> f32 {
        self.gap + self.height
    }

    /// Where the line comes to a card, from its top: at its name.
    pub fn name_at(&self) -> f32 {
        self.padding + 11.0 * self.by
    }
}
