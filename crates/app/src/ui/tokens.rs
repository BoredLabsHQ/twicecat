//! Design tokens: every screen takes its sizes from here.

/// Spacing inside a tight group.
pub const XS: f32 = 4.0;
/// Spacing between related controls.
pub const S: f32 = 8.0;
/// The default padding.
pub const M: f32 = 12.0;
/// Spacing between the sections of a card.
pub const L: f32 = 16.0;
/// Spacing around a page or a dialog.
pub const XL: f32 = 24.0;

/// Corner radius of tags and small fields.
pub const SMALL: f32 = 4.0;
/// Corner radius of buttons and banners.
pub const MEDIUM: f32 = 8.0;
/// Corner radius of cards and dialogs.
pub const LARGE: f32 = 12.0;
/// Rounds a box into a pill or a circle, whatever its size.
pub const ROUND: f32 = 999.0;

/// Captions, timestamps and hints.
pub const CAPTION: f32 = 13.0;
/// Running text.
pub const BODY: f32 = 14.0;
/// Emphasised running text.
pub const BODY_LARGE: f32 = 16.0;
/// Section titles.
pub const TITLE: f32 = 18.0;
/// Page headings.
pub const HEADLINE: f32 = 24.0;
pub const DISPLAY: f32 = 32.0;

/// The widest the timeline's rows grow; the composer still spans the pane.
pub const TIMELINE_MAX_WIDTH: f32 = 880.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Density {
    #[default]
    Comfortable,
    Compact,
}

impl From<twicecat_core::api::DensityChoice> for Density {
    fn from(choice: twicecat_core::api::DensityChoice) -> Self {
        match choice {
            twicecat_core::api::DensityChoice::Comfortable => Self::Comfortable,
            twicecat_core::api::DensityChoice::Compact => Self::Compact,
        }
    }
}

impl Density {
    /// Of panels and bars.
    pub const fn pad(self) -> f32 {
        match self {
            Self::Comfortable => M,
            Self::Compact => S,
        }
    }

    /// Between the items of a list or a column.
    pub const fn gap(self) -> f32 {
        match self {
            Self::Comfortable => S,
            Self::Compact => XS,
        }
    }

    pub const fn room_row_height(self) -> f32 {
        match self {
            Self::Comfortable => 64.0,
            Self::Compact => 44.0,
        }
    }

    /// Of a timeline row, vertically. Compact trims this only; the row's
    /// structure does not change.
    pub const fn timeline_row_pad(self) -> f32 {
        match self {
            Self::Comfortable => 4.0,
            Self::Compact => 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scales_are_the_documented_ones() {
        assert_eq!([XS, S, M, L, XL], [4.0, 8.0, 12.0, 16.0, 24.0]);
        assert_eq!([SMALL, MEDIUM, LARGE], [4.0, 8.0, 12.0]);
        assert_eq!(
            [CAPTION, BODY, BODY_LARGE, TITLE, HEADLINE, DISPLAY],
            [13.0, 14.0, 16.0, 18.0, 24.0, 32.0]
        );
        const { assert!(ROUND > LARGE * 10.0) };
    }

    #[test]
    fn density_sets_the_row_heights_and_trims_only_the_vertical_padding() {
        assert_eq!(Density::Comfortable.room_row_height(), 64.0);
        assert_eq!(Density::Compact.room_row_height(), 44.0);
        assert_eq!(
            Density::from(twicecat_core::api::DensityChoice::Compact),
            Density::Compact
        );
        assert_eq!(
            Density::from(twicecat_core::api::DensityChoice::Comfortable),
            Density::Comfortable
        );
        assert!(Density::Compact.pad() < Density::Comfortable.pad());
        assert!(Density::Compact.gap() < Density::Comfortable.gap());
        assert!(Density::Compact.timeline_row_pad() < Density::Comfortable.timeline_row_pad());
        assert_eq!(Density::default(), Density::Comfortable);
    }
}
