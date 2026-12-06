use fractal_core::{DropPlacement, Layout, SplitDirection};

fn tabs(layout: &Layout<u8>) -> Vec<u8> {
    layout.rectangles_with_tabs(1000, 800, 0, 0, 28).tab_bars[0]
        .tabs
        .iter()
        .map(|tab| tab.representative)
        .collect()
}

#[test]
fn incoming_tabs_insert_before_the_hovered_boundary() {
    let mut layout = Layout::default();
    layout.insert(1, None, SplitDirection::Right);
    layout.insert_tab(2, Some(&1));
    layout.insert(3, Some(&2), SplitDirection::Right);
    assert!(layout.move_window_to_tab_group_at(&3, &[], 1));
    assert_eq!(tabs(&layout), [1, 3, 2]);
    assert!(layout.move_tab_to_tab_group_at(&[2], &[], 0));
    assert_eq!(tabs(&layout), [2, 1, 3]);
    assert!(layout.move_tab_to_tab_group_at(&[0], &[], 3));
    assert_eq!(tabs(&layout), [1, 3, 2]);
    assert!(!layout.move_tab_to_tab_group_at(&[2], &[], 3));
}

#[test]
fn whole_group_paths_move_without_losing_inactive_tabs() {
    let mut layout = Layout::default();
    layout.insert(1, None, SplitDirection::Right);
    layout.insert(2, Some(&1), SplitDirection::Right);
    layout.insert_tab(3, Some(&1));
    assert!(layout.move_tab_at(&[0], &2, DropPlacement::Below));
    assert_eq!(layout.windows_at(&[1]), [1, 3]);
    assert_eq!(layout.windows().len(), 3);
    assert!(layout.dock_tab_at(&[1], &[], DropPlacement::Left));
    assert_eq!(layout.windows_at(&[0]), [1, 3]);
}
