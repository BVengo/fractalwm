use fractal_core::{FocusDirection, Layout, SplitDirection};

fn columns() -> Layout<u8> {
    let mut layout = Layout::default();
    for id in 1..=3 {
        layout.insert(id, Some(&(id - 1)), SplitDirection::Right);
    }
    layout.set_split_weights(&[], &[0.2, 0.5, 0.3]);
    layout
}

#[test]
fn unequal_column_widths_travel_with_panels_and_reverse_exactly() {
    let mut layout = columns();
    let before = layout.rectangles_with_tabs(1000, 800, 0, 0, 0);
    assert!(layout.reorder_window_in_view(&2, FocusDirection::Left, &[]));
    let after = layout.rectangles(1000, 800, 0);
    assert_eq!(
        after
            .iter()
            .map(|(id, r)| (*id, r.width))
            .collect::<Vec<_>>(),
        [(2, 500), (1, 200), (3, 300)]
    );
    assert_eq!(after[2], before.windows[2]);
    assert!(!layout.reorder_window_in_view(&2, FocusDirection::Left, &[]));
    assert!(layout.reorder_window_in_view(&2, FocusDirection::Right, &[]));
    assert_eq!(layout.rectangles(1000, 800, 0), before.windows);
}

#[test]
fn unequal_row_heights_travel_with_panels() {
    let mut layout = Layout::default();
    for id in 1..=3 {
        layout.insert(id, Some(&(id - 1)), SplitDirection::Below);
    }
    layout.set_split_weights(&[], &[0.2, 0.5, 0.3]);
    let before = layout.rectangles(800, 1000, 0);
    assert!(layout.reorder_window_in_view(&2, FocusDirection::Down, &[]));
    assert_eq!(
        layout
            .rectangles(800, 1000, 0)
            .iter()
            .map(|(id, r)| (*id, r.height))
            .collect::<Vec<_>>(),
        [(1, 200), (3, 300), (2, 500)]
    );
    assert!(layout.reorder_window_in_view(&2, FocusDirection::Up, &[]));
    assert_eq!(layout.rectangles(800, 1000, 0), before);
}

#[test]
fn nested_region_moves_as_a_unit_with_its_dimensions_and_active_tabs() {
    let mut layout = columns();
    layout.insert(4, Some(&2), SplitDirection::Below);
    layout.insert_tab(5, Some(&4));
    let before = layout.rectangles_with_tabs(1200, 1000, 0, 0, 24);
    assert!(layout.reorder_window_in_view(&5, FocusDirection::Left, &[]));
    let after = layout.rectangles_with_tabs(1200, 1000, 0, 0, 24);
    for (id, rect) in &before.windows {
        let moved = after
            .windows
            .iter()
            .find(|(other, _)| id == other)
            .unwrap()
            .1;
        assert_eq!((rect.width, rect.height), (moved.width, moved.height));
    }
    assert_eq!(
        after.windows.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        [2, 5, 1, 3]
    );
    assert_eq!(layout.cycle_tab(&5, true), Some(4));
    assert!(layout.reorder_window_in_view(&4, FocusDirection::Right, &[]));
    layout.select_tab(&5);
    assert_eq!(
        layout.rectangles_with_tabs(1200, 1000, 0, 0, 24).windows,
        before.windows
    );
}

#[test]
fn framed_reorder_preserves_visible_sizes_and_hidden_panel_share() {
    let mut layout = columns();
    let before = layout.rectangles_with_tabs_in_view(&[1, 3], 1000, 800, 0, 0, 0);
    assert!(layout.reorder_window_in_view(&3, FocusDirection::Left, &[1, 3]));
    let after = layout.rectangles_with_tabs_in_view(&[1, 3], 1000, 800, 0, 0, 0);
    assert_eq!(
        after
            .windows
            .iter()
            .map(|(id, r)| (*id, r.width))
            .collect::<Vec<_>>(),
        [(3, 600), (1, 400)]
    );
    assert_eq!(
        layout
            .rectangles(1000, 800, 0)
            .iter()
            .find(|(id, _)| *id == 2)
            .unwrap()
            .1
            .width,
        500
    );
    assert!(!layout.reorder_window_in_view(&2, FocusDirection::Left, &[1, 3]));
    assert!(layout.reorder_window_in_view(&3, FocusDirection::Right, &[1, 3]));
    assert_eq!(
        layout
            .rectangles_with_tabs_in_view(&[1, 3], 1000, 800, 0, 0, 0)
            .windows,
        before.windows
    );
}

#[test]
fn single_panel_or_exhausted_inner_row_does_not_move_a_hidden_ancestor() {
    let mut layout = columns();
    layout.insert(4, Some(&2), SplitDirection::Below);
    layout.insert(5, Some(&4), SplitDirection::Right);
    let before = format!("{layout:?}");
    assert!(!layout.reorder_window_in_view(&5, FocusDirection::Right, &[]));
    assert!(!layout.reorder_window_in_view(&5, FocusDirection::Left, &[5]));
    assert!(!layout.reorder_window_in_view(&99, FocusDirection::Left, &[]));
    assert_eq!(format!("{layout:?}"), before);
}
