//! Recursive layout policy, independent of the compositor and Wayland.

/// A rectangle in compositor logical coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// The position of a new window relative to the window being split.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SplitDirection {
    #[default]
    Right,
    Below,
}

/// A direction for spatial focus navigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusDirection {
    Left,
    Right,
    Up,
    Down,
}

impl FocusDirection {
    fn rank(self, from: Rect, to: Rect) -> Option<(bool, i64, i64)> {
        let (start, end, cross_start, cross_end) = match self {
            Self::Left | Self::Right => (
                i64::from(from.x),
                i64::from(from.x) + i64::from(from.width),
                i64::from(from.y),
                i64::from(from.y) + i64::from(from.height),
            ),
            Self::Up | Self::Down => (
                i64::from(from.y),
                i64::from(from.y) + i64::from(from.height),
                i64::from(from.x),
                i64::from(from.x) + i64::from(from.width),
            ),
        };
        let (other_start, other_end, other_cross_start, other_cross_end) = match self {
            Self::Left | Self::Right => (
                i64::from(to.x),
                i64::from(to.x) + i64::from(to.width),
                i64::from(to.y),
                i64::from(to.y) + i64::from(to.height),
            ),
            Self::Up | Self::Down => (
                i64::from(to.y),
                i64::from(to.y) + i64::from(to.height),
                i64::from(to.x),
                i64::from(to.x) + i64::from(to.width),
            ),
        };
        let distance = match self {
            Self::Left | Self::Up if other_end <= start => start - other_end,
            Self::Right | Self::Down if other_start >= end => other_start - end,
            _ => return None,
        };
        let overlaps = cross_start < other_cross_end && other_cross_start < cross_end;
        let cross_distance = (cross_start + cross_end - other_cross_start - other_cross_end).abs();

        Some((!overlaps, distance, cross_distance))
    }
}

#[derive(Clone, Debug)]
enum Node<T> {
    Window(T),
    Split {
        direction: SplitDirection,
        first: Box<Node<T>>,
        second: Box<Node<T>>,
    },
    Tabs {
        children: Vec<Node<T>>,
        active: usize,
    },
}

/// A tree of windows, equal splits, and tab groups with one active child.
#[derive(Clone, Debug)]
pub struct Layout<T> {
    root: Option<Node<T>>,
}

impl<T> Default for Layout<T> {
    fn default() -> Self {
        Self { root: None }
    }
}

impl<T: Clone + PartialEq> Layout<T> {
    /// Split the target window, or the last leaf if the target is absent.
    /// Duplicate windows are ignored. The original window stays first.
    pub fn insert(&mut self, window: T, target: Option<&T>, direction: SplitDirection) {
        let Some(root) = &mut self.root else {
            self.root = Some(Node::Window(window));
            return;
        };

        if root.contains(&window) {
            return;
        }

        let target = target
            .filter(|target| root.contains(target))
            .unwrap_or_else(|| root.last())
            .clone();

        root.insert(window, &target, direction);
    }

    /// Add a new active tab beside the target, or the last visible leaf.
    /// Consecutive tabs join the same group. Duplicate windows are ignored.
    pub fn insert_tab(&mut self, window: T, target: Option<&T>) {
        let Some(root) = &mut self.root else {
            self.root = Some(Node::Window(window));
            return;
        };
        if root.contains(&window) {
            return;
        }
        let target = target
            .filter(|target| root.contains(target))
            .unwrap_or_else(|| root.last())
            .clone();
        root.insert_tab(window, &target);
    }

    /// Cycle the nearest tab group containing the visible target, wrapping at
    /// either end. Return the first visible window in the newly active tab.
    pub fn cycle_tab(&mut self, target: &T, backwards: bool) -> Option<T> {
        let root = self.root.as_mut()?;
        if !root.visible_contains(target) {
            return None;
        }
        root.cycle_tab(target, backwards)
    }

    /// Remove a leaf and collapse splits or tab groups with only one child.
    pub fn remove(&mut self, window: &T) {
        self.root = self.root.take().and_then(|root| root.remove(window));
    }

    pub fn windows(&self) -> Vec<T> {
        let mut windows = Vec::new();

        if let Some(root) = &self.root {
            root.collect_windows(&mut windows);
        }

        windows
    }

    /// Find a visible window in the given direction without changing the layout.
    /// Prefer tiles overlapping the current tile's perpendicular span, then the
    /// nearest edge and center. Equal ranks follow tree order; edges do not wrap.
    /// With no visible target, select the first visible window.
    pub fn neighbor(
        &self,
        target: Option<&T>,
        direction: FocusDirection,
        width: i32,
        height: i32,
        margin: i32,
    ) -> Option<T> {
        self.neighbor_with_gap(target, direction, width, height, margin, margin)
    }

    /// Like [`Self::neighbor`], with independent output margin and tile gap.
    pub fn neighbor_with_gap(
        &self,
        target: Option<&T>,
        direction: FocusDirection,
        width: i32,
        height: i32,
        margin: i32,
        gap: i32,
    ) -> Option<T> {
        let rectangles: Vec<_> = self
            .rectangles_with_gap(width, height, margin, gap)
            .into_iter()
            .filter(|(_, rect)| rect.width > 0 && rect.height > 0)
            .collect();
        let Some((_, from)) = rectangles.iter().find(|(window, _)| Some(window) == target) else {
            return rectangles.first().map(|(window, _)| window.clone());
        };

        rectangles
            .iter()
            .filter(|(window, _)| Some(window) != target)
            .filter_map(|(window, rect)| direction.rank(*from, *rect).map(|rank| (window, rank)))
            .min_by_key(|(_, rank)| *rank)
            .map(|(window, _)| window.clone())
    }

    /// Compute rectangles within the output, shrinking margins and gaps as needed.
    /// If the output cannot fit every leaf, some rectangles have zero area.
    /// Callers should hide those windows until space becomes available.
    pub fn rectangles(&self, width: i32, height: i32, margin: i32) -> Vec<(T, Rect)> {
        self.rectangles_with_gap(width, height, margin, margin)
    }

    /// Arrange active tab contents with independent output margin and tile gap.
    /// Both shrink as needed to keep visible leaves within the output.
    pub fn rectangles_with_gap(
        &self,
        width: i32,
        height: i32,
        margin: i32,
        gap: i32,
    ) -> Vec<(T, Rect)> {
        let mut rectangles = Vec::new();
        let Some(root) = &self.root else {
            return rectangles;
        };

        let width = width.max(0);
        let height = height.max(0);
        let (minimum_width, minimum_height) = root.minimum_size();
        let horizontal_margin = width.saturating_sub(minimum_width).max(0) / 2;
        let vertical_margin = height.saturating_sub(minimum_height).max(0) / 2;
        let margin = margin.max(0).min(horizontal_margin).min(vertical_margin);
        let bounds = Rect {
            x: margin,
            y: margin,
            width: width - 2 * margin,
            height: height - 2 * margin,
        };

        root.arrange(bounds, gap.max(0), &mut rectangles);

        rectangles
    }
}

impl<T: Clone + PartialEq> Node<T> {
    fn contains(&self, target: &T) -> bool {
        match self {
            Self::Window(window) => window == target,
            Self::Tabs { children, .. } => children.iter().any(|child| child.contains(target)),
            Self::Split { first, second, .. } => first.contains(target) || second.contains(target),
        }
    }

    fn visible_contains(&self, target: &T) -> bool {
        match self {
            Self::Window(window) => window == target,
            Self::Split { first, second, .. } => {
                first.visible_contains(target) || second.visible_contains(target)
            }
            Self::Tabs { children, active } => children[*active].visible_contains(target),
        }
    }

    fn last(&self) -> &T {
        match self {
            Self::Window(window) => window,
            Self::Split { second, .. } => second.last(),
            Self::Tabs { children, active } => children[*active].last(),
        }
    }

    fn first_visible(&self) -> &T {
        match self {
            Self::Window(window) => window,
            Self::Split { first, .. } => first.first_visible(),
            Self::Tabs { children, active } => children[*active].first_visible(),
        }
    }

    fn insert_tab(&mut self, window: T, target: &T) {
        match self {
            Self::Window(existing) => {
                *self = Self::Tabs {
                    children: vec![Self::Window(existing.clone()), Self::Window(window)],
                    active: 1,
                };
            }
            Self::Split { first, second, .. } => {
                if first.contains(target) {
                    first.insert_tab(window, target);
                } else {
                    second.insert_tab(window, target);
                }
            }
            Self::Tabs { children, active } => {
                let index = children
                    .iter()
                    .position(|child| child.contains(target))
                    .unwrap();
                if matches!(&children[index], Self::Window(_)) {
                    children.insert(index + 1, Self::Window(window));
                    *active = index + 1;
                } else {
                    *active = index;
                    children[index].insert_tab(window, target);
                }
            }
        }
    }

    fn cycle_tab(&mut self, target: &T, backwards: bool) -> Option<T> {
        match self {
            Self::Window(_) => None,
            Self::Split { first, second, .. } => {
                if first.contains(target) {
                    first.cycle_tab(target, backwards)
                } else {
                    second.cycle_tab(target, backwards)
                }
            }
            Self::Tabs { children, active } => {
                if !children[*active].contains(target) {
                    return None;
                }
                if let Some(window) = children[*active].cycle_tab(target, backwards) {
                    return Some(window);
                }
                *active = if backwards {
                    (*active + children.len() - 1) % children.len()
                } else {
                    (*active + 1) % children.len()
                };
                Some(children[*active].first_visible().clone())
            }
        }
    }

    fn insert(&mut self, window: T, target: &T, direction: SplitDirection) {
        match self {
            Self::Window(existing) => {
                *self = Self::Split {
                    direction,
                    first: Box::new(Self::Window(existing.clone())),
                    second: Box::new(Self::Window(window)),
                };
            }
            Self::Split { first, second, .. } => {
                if first.contains(target) {
                    first.insert(window, target, direction);
                } else {
                    second.insert(window, target, direction);
                }
            }
            Self::Tabs { children, active } => {
                *active = children
                    .iter()
                    .position(|child| child.contains(target))
                    .unwrap();
                children[*active].insert(window, target, direction);
            }
        }
    }

    fn remove(self, target: &T) -> Option<Self> {
        match self {
            Self::Window(window) => (window != *target).then_some(Self::Window(window)),
            Self::Tabs { children, active } => {
                let mut survivors = Vec::with_capacity(children.len());
                let mut next_active = active;
                for (index, child) in children.into_iter().enumerate() {
                    if let Some(child) = child.remove(target) {
                        survivors.push(child);
                    } else if index < active {
                        next_active -= 1;
                    }
                }
                match survivors.len() {
                    0 => None,
                    1 => survivors.pop(),
                    length => Some(Self::Tabs {
                        children: survivors,
                        active: next_active.min(length - 1),
                    }),
                }
            }
            Self::Split {
                direction,
                first,
                second,
            } => match (first.remove(target), second.remove(target)) {
                (Some(first), Some(second)) => Some(Self::Split {
                    direction,
                    first: Box::new(first),
                    second: Box::new(second),
                }),
                (survivor, None) | (None, survivor) => survivor,
            },
        }
    }

    fn collect_windows(&self, windows: &mut Vec<T>) {
        match self {
            Self::Window(window) => windows.push(window.clone()),
            Self::Tabs { children, .. } => {
                for child in children {
                    child.collect_windows(windows);
                }
            }
            Self::Split { first, second, .. } => {
                first.collect_windows(windows);
                second.collect_windows(windows);
            }
        }
    }

    fn minimum_size(&self) -> (i32, i32) {
        match self {
            Self::Window(_) => (1, 1),
            Self::Tabs { children, active } => children[*active].minimum_size(),
            Self::Split {
                direction,
                first,
                second,
            } => {
                let (first_width, first_height) = first.minimum_size();
                let (second_width, second_height) = second.minimum_size();

                match direction {
                    SplitDirection::Right => (
                        first_width.saturating_add(second_width),
                        first_height.max(second_height),
                    ),
                    SplitDirection::Below => (
                        first_width.max(second_width),
                        first_height.saturating_add(second_height),
                    ),
                }
            }
        }
    }

    fn arrange(&self, bounds: Rect, gap: i32, rectangles: &mut Vec<(T, Rect)>) {
        if let Self::Tabs { children, active } = self {
            children[*active].arrange(bounds, gap, rectangles);
            return;
        }
        let Self::Split {
            direction,
            first,
            second,
        } = self
        else {
            if let Self::Window(window) = self {
                rectangles.push((window.clone(), bounds));
            }
            return;
        };

        let (first_width, first_height) = first.minimum_size();
        let (second_width, second_height) = second.minimum_size();
        let (length, first_minimum, second_minimum) = match direction {
            SplitDirection::Right => (bounds.width, first_width, second_width),
            SplitDirection::Below => (bounds.height, first_height, second_height),
        };

        let minimum_length = first_minimum.saturating_add(second_minimum);
        let gap = gap.min(length.saturating_sub(minimum_length).max(0));
        let available = length - gap;
        let first_length = if available >= minimum_length {
            (available / 2).clamp(first_minimum, available - second_minimum)
        } else {
            available / 2
        };
        let second_length = available - first_length;
        let mut first_bounds = bounds;
        let mut second_bounds = bounds;

        match direction {
            SplitDirection::Right => {
                first_bounds.width = first_length;
                second_bounds.x += first_length + gap;
                second_bounds.width = second_length;
            }
            SplitDirection::Below => {
                first_bounds.height = first_length;
                second_bounds.y += first_length + gap;
                second_bounds.height = second_length;
            }
        }

        first.arrange(first_bounds, gap, rectangles);
        second.arrange(second_bounds, gap, rectangles);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nested_layout() -> Layout<u8> {
        let mut layout = Layout::default();
        layout.insert(1, None, SplitDirection::Right);
        layout.insert(2, Some(&1), SplitDirection::Right);
        layout.insert(3, Some(&2), SplitDirection::Below);
        layout
    }

    fn visible(layout: &Layout<u8>) -> Vec<u8> {
        layout
            .rectangles(1280, 800, 16)
            .into_iter()
            .map(|(window, _)| window)
            .collect()
    }

    #[test]
    fn tabs_share_a_region_and_cycle_in_both_directions() {
        let mut layout = nested_layout();
        let original = layout.rectangles(1280, 800, 16);
        layout.insert_tab(4, Some(&2));
        layout.insert_tab(5, Some(&4));
        assert_eq!(layout.windows(), [1, 2, 4, 5, 3]);
        assert_eq!(visible(&layout), [1, 5, 3]);
        assert_eq!(layout.rectangles(1280, 800, 16)[1].1, original[1].1);
        assert_eq!(layout.cycle_tab(&5, false), Some(2));
        assert_eq!(visible(&layout), [1, 2, 3]);
        assert_eq!(layout.cycle_tab(&2, true), Some(5));
        assert_eq!(layout.cycle_tab(&5, true), Some(4));
        assert_eq!(
            layout.neighbor(Some(&1), FocusDirection::Right, 1280, 800, 16),
            Some(4)
        );
        assert_eq!(layout.cycle_tab(&2, false), None);
        assert_eq!(layout.cycle_tab(&99, false), None);
        assert_eq!(layout.cycle_tab(&1, false), None);
    }

    #[test]
    fn tabs_contain_splits_and_cycle_the_nearest_group() {
        let mut layout = Layout::default();
        layout.insert_tab(1, None);
        layout.insert_tab(2, Some(&1));
        layout.insert(3, Some(&2), SplitDirection::Right);
        assert_eq!(visible(&layout), [2, 3]);
        assert_eq!(layout.cycle_tab(&3, false), Some(1));
        assert_eq!(visible(&layout), [1]);
        assert_eq!(layout.cycle_tab(&1, false), Some(2));
        layout.insert_tab(4, Some(&3));
        assert_eq!(visible(&layout), [2, 4]);
        assert_eq!(layout.cycle_tab(&4, false), Some(3));
        assert_eq!(visible(&layout), [2, 3]);
        assert_eq!(layout.cycle_tab(&4, false), None);
        assert_eq!(layout.cycle_tab(&2, false), Some(1));
        assert_eq!(visible(&layout), [1]);
        assert_eq!(layout.windows(), [1, 2, 3, 4]);
    }

    #[test]
    fn removing_tabs_preserves_active_selection_and_collapses_groups() {
        let mut layout = Layout::default();
        layout.insert_tab(1, None);
        layout.insert_tab(2, Some(&1));
        layout.insert_tab(3, Some(&2));
        layout.remove(&1);
        assert_eq!(visible(&layout), [3]);
        layout.insert_tab(4, Some(&3));
        layout.cycle_tab(&4, true);
        layout.remove(&3);
        assert_eq!(visible(&layout), [4]);
        layout.remove(&4);
        assert_eq!(visible(&layout), [2]);
        assert_eq!(layout.cycle_tab(&2, false), None);
        layout.remove(&2);
        assert!(layout.windows().is_empty());
        assert!(visible(&layout).is_empty());
    }

    #[test]
    fn closing_a_split_in_a_tab_preserves_other_tabs() {
        let mut layout = Layout::default();
        layout.insert_tab(1, None);
        layout.insert_tab(2, Some(&1));
        layout.insert(3, Some(&2), SplitDirection::Below);
        layout.remove(&2);
        assert_eq!(visible(&layout), [3]);
        assert_eq!(layout.cycle_tab(&3, false), Some(1));
        layout.remove(&3);
        assert_eq!(visible(&layout), [1]);
        assert_eq!(layout.cycle_tab(&1, false), None);
    }

    #[test]
    fn tab_insertion_ignores_duplicates_and_falls_back_to_visible_leaf() {
        let mut layout = nested_layout();
        layout.insert_tab(4, Some(&3));
        layout.insert_tab(5, Some(&99));
        layout.insert_tab(2, Some(&5));
        assert_eq!(layout.windows(), [1, 2, 3, 4, 5]);
        assert_eq!(visible(&layout), [1, 2, 5]);
        layout.insert(6, None, SplitDirection::Right);
        assert_eq!(visible(&layout), [1, 2, 5, 6]);
        layout.remove(&99);
        assert_eq!(visible(&layout), [1, 2, 5, 6]);
    }

    #[test]
    fn outer_margin_and_inner_gap_are_independent_and_shrink_safely() {
        let layout = nested_layout();
        let rectangles = layout.rectangles_with_gap(1280, 800, 30, 7);
        assert_eq!(rectangles[0].1.x, 30);
        assert_eq!(
            rectangles[1].1.x - rectangles[0].1.x - rectangles[0].1.width,
            7
        );
        assert_eq!(
            rectangles[2].1.y - rectangles[1].1.y - rectangles[1].1.height,
            7
        );
        assert_eq!(rectangles[2].1.y + rectangles[2].1.height, 770);
        for width in 0..8 {
            for height in 0..8 {
                for (_, rect) in layout.rectangles_with_gap(width, height, 100, 1000) {
                    assert!(rect.x >= 0 && rect.y >= 0 && rect.width >= 0 && rect.height >= 0);
                    assert!(rect.x + rect.width <= width && rect.y + rect.height <= height);
                    if width >= 2 && height >= 2 {
                        assert!(rect.width > 0 && rect.height > 0);
                    }
                }
            }
        }
        assert_eq!(
            layout.rectangles_with_gap(100, 100, -1, -1),
            layout.rectangles(100, 100, 0)
        );
    }

    #[test]
    fn directional_focus_follows_nested_geometry_without_wrapping() {
        let layout = nested_layout();
        let neighbor = |target, direction| layout.neighbor(Some(&target), direction, 1280, 800, 16);
        assert_eq!(neighbor(1, FocusDirection::Right), Some(2));
        assert_eq!(neighbor(2, FocusDirection::Down), Some(3));
        assert_eq!(neighbor(3, FocusDirection::Up), Some(2));
        assert_eq!(neighbor(2, FocusDirection::Left), Some(1));
        assert_eq!(neighbor(3, FocusDirection::Left), Some(1));
        assert_eq!(neighbor(1, FocusDirection::Left), None);
        assert_eq!(neighbor(2, FocusDirection::Right), None);
        assert_eq!(neighbor(2, FocusDirection::Up), None);
        assert_eq!(neighbor(3, FocusDirection::Down), None);
        assert_eq!(layout.windows(), [1, 2, 3]);
    }

    #[test]
    fn focus_prefers_aligned_tiles_and_tracks_resizing_and_removal() {
        let mut layout = nested_layout();
        layout.insert(4, Some(&1), SplitDirection::Below);
        for (width, height) in [(1280, 800), (801, 601), (2, 2)] {
            assert_eq!(
                layout.neighbor(Some(&4), FocusDirection::Right, width, height, 16),
                Some(3)
            );
            assert_eq!(
                layout.neighbor(Some(&2), FocusDirection::Left, width, height, 16),
                Some(1)
            );
        }
        layout.remove(&3);
        assert_eq!(
            layout.neighbor(Some(&4), FocusDirection::Right, 1280, 800, 16),
            Some(2)
        );
    }

    #[test]
    fn focus_recovers_from_missing_targets_and_skips_hidden_tiles() {
        let layout = nested_layout();
        assert_eq!(
            layout.neighbor(None, FocusDirection::Left, 1280, 800, 16),
            Some(1)
        );
        assert_eq!(
            layout.neighbor(Some(&99), FocusDirection::Down, 1280, 800, 16),
            Some(1)
        );
        assert_eq!(
            layout.neighbor(Some(&1), FocusDirection::Right, 1, 1, 16),
            Some(3)
        );
        assert_eq!(
            layout.neighbor(Some(&3), FocusDirection::Left, 1, 1, 16),
            None
        );
        assert_eq!(layout.neighbor(None, FocusDirection::Right, 0, 0, 16), None);
        assert_eq!(
            Layout::<u8>::default().neighbor(None, FocusDirection::Right, 100, 100, 16),
            None
        );
        assert_eq!(
            layout.neighbor(Some(&1), FocusDirection::Right, i32::MAX, i32::MAX, 16),
            Some(3)
        );
    }

    #[test]
    fn real_world_nested_layout_and_resize() {
        let layout = nested_layout();

        for (width, height) in [(1280, 800), (801, 601)] {
            let rectangles = layout.rectangles(width, height, 16);
            let (_, left) = rectangles[0];
            let (_, top_right) = rectangles[1];
            let (_, bottom_right) = rectangles[2];

            assert_eq!(left.x, 16);
            assert_eq!(left.y, 16);
            assert_eq!(left.height, height - 32);
            assert_eq!(top_right.x, left.x + left.width + 16);
            assert_eq!(bottom_right.x, top_right.x);
            assert_eq!(bottom_right.y, top_right.y + top_right.height + 16);
            assert_eq!(bottom_right.y + bottom_right.height, height - 16);
            assert_eq!(top_right.x + top_right.width, width - 16);
            assert!((left.width - top_right.width).abs() <= 1);
        }
    }

    #[test]
    fn closing_either_sibling_collapses_its_parent() {
        for removed in [2, 3] {
            let mut layout = nested_layout();
            layout.remove(&removed);
            let rectangles = layout.rectangles(1280, 800, 16);

            assert_eq!(rectangles.len(), 2);
            assert_eq!(rectangles[1].1.y, 16);
            assert_eq!(rectangles[1].1.height, 768);

            layout.remove(&1);
            assert_eq!(
                layout.rectangles(1280, 800, 16)[0].1,
                Rect {
                    x: 16,
                    y: 16,
                    width: 1248,
                    height: 768,
                }
            );

            layout.remove(&rectangles[1].0);
            assert!(layout.rectangles(1280, 800, 16).is_empty());
        }
    }

    #[test]
    fn insertion_targets_focus_and_falls_back_to_last_leaf() {
        let mut layout = nested_layout();
        layout.insert(4, Some(&1), SplitDirection::Below);
        assert_eq!(layout.windows(), [1, 4, 2, 3]);

        layout.insert(5, Some(&99), SplitDirection::Right);
        layout.insert(5, Some(&1), SplitDirection::Right);
        layout.remove(&99);
        assert_eq!(layout.windows(), [1, 4, 2, 3, 5]);
    }

    #[test]
    fn tiny_outputs_have_bounded_non_overlapping_rectangles() {
        let layout = nested_layout();

        for width in 0..50 {
            for height in 0..50 {
                let rectangles = layout.rectangles(width, height, 16);

                for (_, rect) in &rectangles {
                    assert!(rect.x >= 0 && rect.y >= 0);
                    assert!(rect.width >= 0 && rect.height >= 0);
                    assert!(rect.x + rect.width <= width);
                    assert!(rect.y + rect.height <= height);
                    if width >= 2 && height >= 2 {
                        assert!(rect.width >= 1 && rect.height >= 1);
                    }
                }

                for (index, (_, a)) in rectangles.iter().enumerate() {
                    for (_, b) in &rectangles[index + 1..] {
                        assert!(
                            a.x + a.width <= b.x
                                || b.x + b.width <= a.x
                                || a.y + a.height <= b.y
                                || b.y + b.height <= a.y
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn negative_dimensions_and_margins_are_safe() {
        let layout = nested_layout();
        assert_eq!(
            layout.rectangles(1280, 800, -1),
            layout.rectangles(1280, 800, 0)
        );
        assert!(
            layout
                .rectangles(-1, -1, 16)
                .iter()
                .all(|(_, rect)| rect.width == 0 && rect.height == 0)
        );
    }
}
