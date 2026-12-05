//! Behavioral expectations independently derived from DanFessler/trellis
//! 55bb3f2b0c81b61d8d902c6d0deb3c50402b14de:
//! model/tree.ts, model/spatial.ts and test/requirements/layout.test.ts.
//! The Wayland compositor may close its final application, unlike the
//! reference's permanent desktop stage, so that stage-specific rule is omitted.

use fractal_core::{DropPlacement, Layout, Rect, SplitDirection};

const WIDTH: i32 = 1_600;
const HEIGHT: i32 = 1_200;

fn columns(count: u8) -> Layout<u8> {
    let mut layout = Layout::default();
    for window in 1..=count {
        layout.insert(
            window,
            window.checked_sub(1).as_ref(),
            SplitDirection::Right,
        );
    }
    layout
}

fn rect(layout: &Layout<u8>, window: u8) -> Rect {
    layout
        .rectangles_with_tabs(WIDTH, HEIGHT, 0, 0, 0)
        .windows
        .into_iter()
        .find(|(id, _)| *id == window)
        .unwrap_or_else(|| panic!("window {window} is not visible"))
        .1
}

fn close(actual: i32, expected: i32) {
    assert!(
        (actual - expected).abs() <= 1,
        "{actual} differs from {expected}"
    );
}

fn expect_rect(layout: &Layout<u8>, window: u8, expected: Rect) {
    let actual = rect(layout, window);
    close(actual.x, expected.x);
    close(actual.y, expected.y);
    close(actual.width, expected.width);
    close(actual.height, expected.height);
}

fn expect_columns(layout: &Layout<u8>, columns: &[(u8, i32)]) {
    let mut x = 0;
    for &(window, width) in columns {
        expect_rect(
            layout,
            window,
            Rect {
                x,
                y: 0,
                width,
                height: HEIGHT,
            },
        );
        x += width;
    }
    assert_eq!(x, WIDTH);
    assert_eq!(layout.windows().len(), columns.len());
}

#[test]
fn explicit_split_halves_only_the_target_even_on_an_aligned_axis() {
    // LAYOUT-01: explicit split is different from re-docking at an aligned seam.
    // 1/2,1/2 -> split panel2 -> 1/2,1/4,1/4.
    let layout = columns(3);
    expect_columns(&layout, &[(1, 800), (2, 400), (3, 400)]);
}

#[test]
fn removing_a_column_gives_its_share_to_the_next_neighbor_or_previous_at_end() {
    // tree.removeNode directly assigns a removed child's weight to its neighbor;
    // unrelated columns must retain both their positions and widths.
    let original = columns(4);
    expect_columns(&original, &[(1, 800), (2, 400), (3, 200), (4, 200)]);
    let mut middle = original.clone();
    middle.remove(&2);
    expect_columns(&middle, &[(1, 800), (3, 600), (4, 200)]);
    let mut last = original.clone();
    last.remove(&4);
    expect_columns(&last, &[(1, 800), (2, 400), (3, 400)]);
    let mut first = original;
    first.remove(&1);
    expect_columns(&first, &[(2, 1_200), (3, 200), (4, 200)]);
}

#[test]
fn moving_to_an_aligned_edge_uses_equal_incoming_share_and_relative_existing_shares() {
    // Remove panel4: its 1/8 goes to panel3 -> [1/2,1/4,1/4].
    // insertAtSeam gives incoming4 1/4, retaining existing relative weights:
    // order [1,4,2,3], weights [3/8,1/4,3/16,3/16].
    let mut layout = columns(4);
    assert!(layout.move_window(&4, &1, DropPlacement::Right));
    expect_columns(&layout, &[(1, 600), (4, 400), (2, 300), (3, 300)]);
}

#[test]
fn both_sides_of_an_aligned_shared_edge_resolve_to_the_same_seam() {
    // DOCK-03, using an existing incoming panel so source removal is covered too.
    let mut after_left = columns(4);
    let mut before_right = after_left.clone();
    assert!(after_left.move_window(&4, &1, DropPlacement::Right));
    assert!(before_right.move_window(&4, &2, DropPlacement::Left));
    for window in 1..=4 {
        assert_eq!(rect(&after_left, window), rect(&before_right, window));
    }
    expect_columns(&after_left, &[(1, 600), (4, 400), (2, 300), (3, 300)]);
}

#[test]
fn cross_axis_drop_halves_the_destination_and_preserves_other_columns() {
    // Source3 disappears from the row and gives panel2 its share. Dropping below
    // panel1 wraps just panel1 in a vertical 50/50 split.
    let mut layout = columns(3);
    assert!(layout.move_window(&3, &1, DropPlacement::Below));
    expect_rect(
        &layout,
        1,
        Rect {
            x: 0,
            y: 0,
            width: 800,
            height: 600,
        },
    );
    expect_rect(
        &layout,
        3,
        Rect {
            x: 0,
            y: 600,
            width: 800,
            height: 600,
        },
    );
    expect_rect(
        &layout,
        2,
        Rect {
            x: 800,
            y: 0,
            width: 800,
            height: HEIGHT,
        },
    );
}

#[test]
fn moving_a_tab_carries_its_complete_nested_split() {
    let mut layout = columns(2);
    layout.insert_tab(3, Some(&2));
    layout.insert(4, Some(&3), SplitDirection::Below);
    let scene = layout.rectangles_with_tabs(WIDTH, HEIGHT, 0, 0, 20);
    let moved = scene
        .tab_bars
        .iter()
        .flat_map(|bar| &bar.tabs)
        .find(|tab| tab.representative == 3)
        .unwrap()
        .path
        .clone();
    assert!(layout.move_tab_at(&moved, &1, DropPlacement::Below));
    expect_rect(
        &layout,
        1,
        Rect {
            x: 0,
            y: 0,
            width: 800,
            height: 600,
        },
    );
    expect_rect(
        &layout,
        3,
        Rect {
            x: 0,
            y: 600,
            width: 800,
            height: 300,
        },
    );
    expect_rect(
        &layout,
        4,
        Rect {
            x: 0,
            y: 900,
            width: 800,
            height: 300,
        },
    );
    expect_rect(
        &layout,
        2,
        Rect {
            x: 800,
            y: 0,
            width: 800,
            height: HEIGHT,
        },
    );
    let mut windows = layout.windows();
    windows.sort();
    assert_eq!(windows, [1, 2, 3, 4]);
}

#[test]
fn self_drop_preserves_every_panel_rectangle() {
    let mut layout = columns(4);
    let original: Vec<_> = (1..=4).map(|window| rect(&layout, window)).collect();
    for placement in [
        DropPlacement::Left,
        DropPlacement::Right,
        DropPlacement::Above,
        DropPlacement::Below,
        DropPlacement::Tab,
    ] {
        assert!(!layout.move_window(&2, &2, placement));
        for window in 1..=4 {
            assert_eq!(rect(&layout, window), original[usize::from(window - 1)]);
        }
    }
}

#[test]
fn explicit_split_preserves_unequal_siblings_and_original_total_share() {
    let mut layout = columns(4);
    assert!(layout.set_split_weights(&[], &[0.2, 0.3, 0.1, 0.4]));
    layout.insert(5, Some(&2), SplitDirection::Right);
    expect_columns(&layout, &[(1, 320), (2, 240), (5, 240), (3, 160), (4, 640)]);
}

#[test]
fn resize_boundary_changes_only_the_adjacent_pair_and_clamps_at_reference_minimums() {
    // LAYOUT-02, including reference resizeBoundary's default 4% minimum.
    let mut layout = columns(4);
    layout.set_split_weights(&[], &[0.2, 0.3, 0.1, 0.4]);
    assert!(layout.set_seam_position(&[], 1, 4000));
    expect_columns(&layout, &[(1, 320), (2, 320), (3, 320), (4, 640)]);
    assert!(layout.set_seam_position(&[], 1, -100_000));
    expect_columns(&layout, &[(1, 320), (2, 64), (3, 576), (4, 640)]);
    assert!(layout.set_seam_position(&[], 1, 100_000));
    expect_columns(&layout, &[(1, 320), (2, 576), (3, 64), (4, 640)]);
}

#[test]
fn explicit_seam_and_both_tile_edges_share_one_docking_operation() {
    let mut seam = columns(4);
    let mut edge = seam.clone();
    assert!(seam.move_window_to_seam(&4, &[], 1));
    assert!(edge.move_window(&4, &2, DropPlacement::Left));
    assert_eq!(
        seam.rectangles(WIDTH, HEIGHT, 0),
        edge.rectangles(WIDTH, HEIGHT, 0)
    );
    expect_columns(&seam, &[(1, 600), (4, 400), (2, 300), (3, 300)]);
}

#[test]
fn framing_aligned_columns_preserves_relative_weights_and_skips_storage_levels() {
    let layout = columns(4);
    let scene = layout.rectangles_with_tabs_in_view(&[1, 3, 4], 1200, 900, 0, 0, 0);
    let widths: Vec<_> = scene.windows.iter().map(|(id, r)| (*id, r.width)).collect();
    assert_eq!(widths, [(1, 800), (3, 200), (4, 200)]);
    assert_eq!(layout.zoom_in_windows(&[], &4), Some(vec![4]));
    assert_eq!(layout.zoom_out_windows(&[4]), Some(vec![]));
    assert_eq!(layout.zoom_out_windows(&[3, 4]), Some(vec![]));
}

#[test]
fn collapsed_cross_axis_frames_keep_exact_original_resize_boundaries() {
    let mut layout = columns(2);
    layout.insert(3, Some(&2), SplitDirection::Below);
    layout.insert(4, Some(&3), SplitDirection::Right);
    let before = rect(&layout, 2);
    let scene = layout.rectangles_with_tabs_in_view(&[1, 3, 4], 1600, 1200, 0, 0, 0);
    assert_eq!(
        scene
            .windows
            .iter()
            .map(|(id, r)| (*id, r.width))
            .collect::<Vec<_>>(),
        [(1, 800), (3, 400), (4, 400)]
    );
    let inner = scene
        .seams
        .iter()
        .find(|seam| !seam.path.is_empty())
        .unwrap();
    assert!(layout.set_seam_position_in_view(&inner.path, inner.boundary, &[1, 3, 4], 6000));
    assert_eq!(rect(&layout, 2), before);
    let after = layout.rectangles_with_tabs_in_view(&[1, 3, 4], 1600, 1200, 0, 0, 0);
    assert_eq!(
        after
            .windows
            .iter()
            .map(|(id, r)| (*id, r.width))
            .collect::<Vec<_>>(),
        [(1, 800), (3, 480), (4, 320)]
    );
}

#[test]
fn vertical_removal_and_re_docking_follow_the_same_weight_rules_as_columns() {
    let mut layout = Layout::default();
    for id in 1..=4 {
        layout.insert(id, Some(&(id - 1)), SplitDirection::Below);
    }
    layout.remove(&2);
    let scene = layout.rectangles_with_tabs(1200, 1600, 0, 0, 0);
    assert_eq!(
        scene
            .windows
            .iter()
            .map(|(id, r)| (*id, r.height))
            .collect::<Vec<_>>(),
        [(1, 800), (3, 600), (4, 200)]
    );
    assert!(layout.move_window(&4, &1, DropPlacement::Above));
    let scene = layout.rectangles_with_tabs(1200, 1600, 0, 0, 0);
    let heights: Vec<_> = scene
        .windows
        .iter()
        .map(|(id, r)| (*id, r.height))
        .collect();
    assert_eq!(
        heights.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        [4, 1, 3]
    );
    for (_, h) in heights {
        close(h, 1600 / 3);
    }
}
