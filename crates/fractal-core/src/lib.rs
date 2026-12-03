//! The prototype's entire layout policy: two fixed slots, left and right.

/// A rectangle in compositor logical coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Split the available width equally, with an outer margin and central gap.
///
/// The right slot receives any leftover pixel. Margins shrink for tiny outputs
/// so both slots retain at least one pixel. Outputs smaller than two pixels
/// wide or one pixel high have no usable layout.
pub fn two_columns(width: i32, height: i32, margin: i32) -> Option<[Rect; 2]> {
    if width < 2 || height < 1 {
        return None;
    }

    // Reserve at least one pixel for each column.
    let maximum_horizontal_gap = (width - 2) / 3;

    // Reserve at least one pixel of height.
    let maximum_vertical_gap = (height - 1) / 2;

    let gap = margin
        .max(0)
        .min(maximum_horizontal_gap)
        .min(maximum_vertical_gap);

    let available_width = width - 3 * gap;
    let content_height = height - 2 * gap;

    let left_width = available_width / 2;
    let right_width = available_width - left_width;

    Some([
        Rect {
            x: gap,
            y: gap,
            width: left_width,
            height: content_height,
        },
        Rect {
            x: gap + left_width + gap,
            y: gap,
            width: right_width,
            height: content_height,
        },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_fill_output_with_equal_margins_and_no_overlap() {
        for width in [2, 3, 47, 48, 49, 1280, 1281] {
            for height in [1, 2, 32, 800] {
                let [left, right] = two_columns(width, height, 16).unwrap();
                assert!(left.width > 0 && right.width > 0 && left.height > 0);
                assert!((left.width - right.width).abs() <= 1);
                assert_eq!(left.y, right.y);
                assert_eq!(left.height, right.height);
                assert_eq!(right.x - (left.x + left.width), left.x);
                assert_eq!(right.x + right.width + left.x, width);
                assert_eq!(left.y + left.height + left.y, height);
            }
        }
    }

    #[test]
    fn rejects_unusable_outputs_and_treats_negative_margin_as_zero() {
        assert_eq!(two_columns(1, 800, 16), None);
        assert_eq!(two_columns(1280, 0, 16), None);
        assert_eq!(two_columns(1280, 800, -1), two_columns(1280, 800, 0));
    }
}
