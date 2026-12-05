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
    /// Find the nearest visible neighbor using the scene's actual tile geometry.
    /// Zero-area rectangles are ignored, edges do not wrap, and an absent target
    /// selects the first visible window.
    pub fn neighbor<T: Clone + PartialEq>(
        self,
        target: Option<&T>,
        rectangles: &[(T, Rect)],
    ) -> Option<T> {
        let visible = || {
            rectangles
                .iter()
                .filter(|(_, rect)| rect.width > 0 && rect.height > 0)
        };
        let Some((_, from)) = visible().find(|(window, _)| Some(window) == target) else {
            return visible().next().map(|(window, _)| window.clone());
        };
        visible()
            .filter(|(window, _)| Some(window) != target)
            .filter_map(|(window, rect)| self.rank(*from, *rect).map(|rank| (window, rank)))
            .min_by_key(|(_, rank)| *rank)
            .map(|(window, _)| window.clone())
    }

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
        ratio: i32,
        first: Box<Node<T>>,
        second: Box<Node<T>>,
    },
    Tabs {
        children: Vec<Node<T>>,
        active: usize,
    },
}

/// Placement of a moved window or tab relative to its destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropPlacement {
    Left,
    Right,
    Above,
    Below,
    Tab,
}

/// One tab cell. Paths identify a tab child in this scene and must be refreshed
/// after changing the layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab<T> {
    pub representative: T,
    pub active: bool,
    pub rect: Rect,
    pub path: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabBar<T> {
    /// Entire tab-group region, including its visible content.
    pub bounds: Rect,
    pub rect: Rect,
    pub tabs: Vec<Tab<T>>,
}

/// A visible boundary between two split children, in layout coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitSeam {
    /// Path into the original tree, even when a framed view collapses ancestors.
    pub path: Vec<usize>,
    pub rect: Rect,
    pub bounds: Rect,
    pub direction: SplitDirection,
    /// First child share in basis points: 5000 is 50%, with limits 500–9500.
    pub ratio: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutScene<T> {
    pub windows: Vec<(T, Rect)>,
    pub tab_bars: Vec<TabBar<T>>,
    pub seams: Vec<SplitSeam>,
}

/// A tree of windows, proportional splits, and tab groups with one active child.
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

    /// Reveal a window through all enclosing tab groups.
    pub fn select_tab(&mut self, target: &T) -> Option<T> {
        let root = self.root.as_mut()?;
        if !root.contains(target) {
            return None;
        }
        root.select(target);
        Some(target.clone())
    }

    /// Select exactly the tab child represented by a scene path.
    pub fn select_tab_at(&mut self, path: &[usize]) -> Option<T> {
        let target = self.root.as_ref()?.at(path)?.first_visible().clone();
        self.select_tab(&target)
    }

    /// Move a leaf without duplicating it. Invalid and self destinations do nothing.
    pub fn move_window(&mut self, source: &T, target: &T, placement: DropPlacement) -> bool {
        let Some(path) = self.root.as_ref().and_then(|root| root.window_path(source)) else {
            return false;
        };
        self.move_path(&path, target, placement)
    }

    /// Move the nearest enclosing tab child as a complete subtree, or a leaf
    /// when the source is outside a tab group.
    pub fn move_tab(&mut self, source: &T, target: &T, placement: DropPlacement) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        let Some(mut path) = root.window_path(source) else {
            return false;
        };
        for length in (0..path.len()).rev() {
            if matches!(root.at(&path[..length]), Some(Node::Tabs { .. })) {
                path.truncate(length + 1);
                return self.move_tab_at(&path, target, placement);
            }
        }
        self.move_path(&path, target, placement)
    }

    /// Reorder two children of the same tab bar, placing the source before or
    /// after the destination. Paths must come from the current layout scene.
    /// Invalid paths and drops onto the source leave the layout unchanged.
    pub fn reorder_tab_at(
        &mut self,
        source_path: &[usize],
        target_path: &[usize],
        before: bool,
    ) -> bool {
        let Some((&source_index, source_parent)) = source_path.split_last() else {
            return false;
        };
        let Some((&target_index, target_parent)) = target_path.split_last() else {
            return false;
        };
        if source_parent != target_parent || source_index == target_index {
            return false;
        }
        let Some(Node::Tabs { children, active }) = self
            .root
            .as_mut()
            .and_then(|root| root.at_mut(source_parent))
        else {
            return false;
        };
        if source_index >= children.len() || target_index >= children.len() {
            return false;
        }
        let moved = children.remove(source_index);
        let target_index = target_index - usize::from(source_index < target_index);
        let insert_index = target_index + usize::from(!before);
        children.insert(insert_index, moved);
        *active = insert_index;
        true
    }

    /// Move exactly the tab child represented by a current scene path.
    pub fn move_tab_at(&mut self, path: &[usize], target: &T, placement: DropPlacement) -> bool {
        let Some((&source_index, parent_path)) = path.split_last() else {
            return false;
        };
        let Some(Node::Tabs { children, .. }) =
            self.root.as_mut().and_then(|root| root.at_mut(parent_path))
        else {
            return false;
        };
        let Some(source) = children.get(source_index) else {
            return false;
        };
        if source.contains(target) {
            return false;
        }
        self.move_path(path, target, placement)
    }

    /// Append a window as a tab in exactly the group addressed by a current
    /// scene path. A bar's group path is any of its tab paths without its last index.
    pub fn move_window_to_tab_group(&mut self, source: &T, group_path: &[usize]) -> bool {
        let Some(source_path) = self.root.as_ref().and_then(|root| root.window_path(source)) else {
            return false;
        };
        self.move_path_to_tab_group(&source_path, group_path)
    }

    /// Append a complete tab subtree to exactly the addressed tab group.
    /// Moving a group into itself or one of its descendants is rejected.
    pub fn move_tab_to_tab_group(&mut self, source_path: &[usize], group_path: &[usize]) -> bool {
        let Some((_, source_parent)) = source_path.split_last() else {
            return false;
        };
        if !matches!(
            self.root.as_ref().and_then(|root| root.at(source_parent)),
            Some(Node::Tabs { .. })
        ) {
            return false;
        }
        self.move_path_to_tab_group(source_path, group_path)
    }

    fn move_path_to_tab_group(&mut self, source_path: &[usize], group_path: &[usize]) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        if root.at(source_path).is_none()
            || !matches!(root.at(group_path), Some(Node::Tabs { .. }))
            || group_path.starts_with(source_path)
        {
            return false;
        }
        if let Some((&index, parent)) = source_path.split_last()
            && parent == group_path
        {
            let Node::Tabs { children, active } =
                self.root.as_mut().unwrap().at_mut(group_path).unwrap()
            else {
                unreachable!()
            };
            let moved = children.remove(index);
            let selected = moved.first_visible().clone();
            children.push(moved);
            *active = children.len() - 1;
            self.root.as_mut().unwrap().select(&selected);
            return true;
        }
        let destination = root.path_after_detach(source_path, group_path);
        let (remaining, moved) = self.root.take().unwrap().detach(source_path);
        let mut root = remaining.expect("destination group survives");
        let selected = moved.first_visible().clone();
        let Node::Tabs { children, active } =
            root.at_mut(&destination).expect("relocated destination")
        else {
            unreachable!("destination remains a group")
        };
        children.push(moved);
        *active = children.len() - 1;
        root.select(&selected);
        self.root = Some(root);
        true
    }

    /// Find the nearest enclosing tab group, including groups around hidden
    /// windows. Returns a current tree path suitable for exact bar operations.
    pub fn tab_group_path(&self, source: &T) -> Option<Vec<usize>> {
        let root = self.root.as_ref()?;
        let path = root.window_path(source)?;
        (0..path.len())
            .rev()
            .find(|&length| matches!(root.at(&path[..length]), Some(Node::Tabs { .. })))
            .map(|length| path[..length].to_vec())
    }

    /// Tear a window out of its nearest enclosing tab region, splitting that
    /// entire region at the requested side. Other windows keep their hierarchy.
    pub fn detach_window(&mut self, source: &T, placement: DropPlacement) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        let Some(path) = root.window_path(source) else {
            return false;
        };
        let Some(group_length) = (0..path.len())
            .rev()
            .find(|&length| matches!(root.at(&path[..length]), Some(Node::Tabs { .. })))
        else {
            return false;
        };
        self.detach_path(&path, &path[..group_length], placement)
    }

    /// Tear a complete tab child out to an edge of its enclosing group region.
    pub fn detach_tab_at(&mut self, path: &[usize], placement: DropPlacement) -> bool {
        let Some((_, parent)) = path.split_last() else {
            return false;
        };
        if !matches!(
            self.root.as_ref().and_then(|root| root.at(parent)),
            Some(Node::Tabs { .. })
        ) {
            return false;
        }
        self.detach_path(path, parent, placement)
    }

    fn detach_path(
        &mut self,
        source_path: &[usize],
        group_path: &[usize],
        placement: DropPlacement,
    ) -> bool {
        if placement == DropPlacement::Tab {
            return false;
        }
        let Some(root) = self.root.as_mut() else {
            return false;
        };
        if root.at(source_path).is_none() {
            return false;
        }
        let group = root.at_mut(group_path).unwrap();
        let (remaining, moved) = group.clone().detach(&source_path[group_path.len()..]);
        let selected = moved.first_visible().clone();
        *group = Node::split_around(
            remaining.expect("other tab children survive"),
            moved,
            placement,
        );
        root.select(&selected);
        true
    }

    fn move_path(&mut self, path: &[usize], target: &T, placement: DropPlacement) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        let Some(source) = root.at(path) else {
            return false;
        };
        if !root.contains(target) || source.contains(target) {
            return false;
        }
        if root.already_placed(path, &root.window_path(target).unwrap(), placement) {
            return false;
        }
        let (remaining, moved) = self.root.take().unwrap().detach(path);
        let mut root = remaining.expect("destination survives detaching source");
        root.insert_node(moved, target, placement);
        self.root = Some(root);
        true
    }

    /// Move the nearest split boundary on the direction's axis. Left/up reduce
    /// its first child's proportion; right/down increase it. Opposite directions
    /// always address the same boundary, including when it reaches a limit.
    /// `delta` uses percentage points; internal precision is one basis point.
    pub fn resize(&mut self, target: &T, direction: FocusDirection, delta: i32) -> bool {
        self.resize_in_view(target, &[], direction, delta)
    }

    /// Resize only boundaries visible in the selected frame. A split collapsed
    /// by framing cannot consume a resize or change a hidden panel's proportions.
    pub fn resize_in_view(
        &mut self,
        target: &T,
        selection: &[T],
        direction: FocusDirection,
        delta: i32,
    ) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        let path = if let Some((view, paths)) = (!selection.is_empty())
            .then(|| root.filtered_view(selection))
            .flatten()
        {
            let Some(path) = view.resize_boundary_path(target, direction) else {
                return false;
            };
            let Some((_, original)) = paths.iter().rev().find(|(view, _)| *view == path) else {
                return false;
            };
            original.clone()
        } else {
            let Some(path) = root.resize_boundary_path(target, direction) else {
                return false;
            };
            path
        };
        let Some(Node::Split { ratio, .. }) =
            self.root.as_mut().and_then(|root| root.at_mut(&path))
        else {
            return false;
        };
        let delta = delta.saturating_mul(100);
        let next = match direction {
            FocusDirection::Left | FocusDirection::Up => ratio.saturating_sub(delta),
            FocusDirection::Right | FocusDirection::Down => ratio.saturating_add(delta),
        }
        .clamp(500, 9500);
        let changed = next != *ratio;
        *ratio = next;
        changed
    }

    /// Swap visible leaf contents without changing split proportions, nesting,
    /// or tab selections. Keyboard moves can therefore be reversed exactly.
    pub fn swap_windows(&mut self, source: &T, target: &T) -> bool {
        let Some(root) = &mut self.root else {
            return false;
        };
        if source == target || !root.visible_contains(source) || !root.visible_contains(target) {
            return false;
        }
        let source_path = root.window_path(source).unwrap();
        let target_path = root.window_path(target).unwrap();
        *root.at_mut(&source_path).unwrap() = Node::Window(target.clone());
        *root.at_mut(&target_path).unwrap() = Node::Window(source.clone());
        true
    }

    /// Set an exact split in basis points (5000 = 50%), clamped to 500–9500.
    /// Invalid paths and unchanged values are harmless. Paths refer to the
    /// source tree rather than a pruned view; precision supports smooth dragging.
    pub fn set_split_ratio(&mut self, path: &[usize], value: i32) -> bool {
        let Some(Node::Split { ratio, .. }) = self.root.as_mut().and_then(|root| root.at_mut(path))
        else {
            return false;
        };
        let next = value.clamp(500, 9500);
        let changed = *ratio != next;
        *ratio = next;
        changed
    }

    /// All leaves in an exact subtree, including inactive tabs.
    pub fn windows_at(&self, path: &[usize]) -> Vec<T> {
        let mut windows = Vec::new();
        if let Some(node) = self.root.as_ref().and_then(|root| root.at(path)) {
            node.collect_windows(&mut windows);
        }
        windows
    }

    /// Arrange visible windows and graphical tab bars. A tab bar gives up height
    /// on tiny outputs to keep its content usable. Negative dimensions are zero.
    pub fn rectangles_with_tabs(
        &self,
        width: i32,
        height: i32,
        margin: i32,
        gap: i32,
        tab_height: i32,
    ) -> LayoutScene<T> {
        let mut scene = LayoutScene {
            windows: Vec::new(),
            tab_bars: Vec::new(),
            seams: Vec::new(),
        };
        let Some(root) = &self.root else {
            return scene;
        };
        let width = width.max(0);
        let height = height.max(0);
        let (min_width, min_height) = root.minimum_size();
        let margin = margin
            .max(0)
            .min(width.saturating_sub(min_width).max(0) / 2)
            .min(height.saturating_sub(min_height).max(0) / 2);
        root.arrange(
            Rect {
                x: margin,
                y: margin,
                width: width - 2 * margin,
                height: height - 2 * margin,
            },
            gap.max(0),
            tab_height.max(0),
            &mut scene,
            &mut Vec::new(),
        );
        scene
    }

    /// Reflow a view without changing its source tree. An empty or entirely
    /// stale selection shows the root. Excluded branches collapse visually;
    /// retained splits keep their proportions and tabs keep full-tree paths.
    pub fn rectangles_with_tabs_in_view(
        &self,
        selection: &[T],
        width: i32,
        height: i32,
        margin: i32,
        gap: i32,
        tab_height: i32,
    ) -> LayoutScene<T> {
        let Some(root) = &self.root else {
            return self.rectangles_with_tabs(width, height, margin, gap, tab_height);
        };
        if selection.is_empty() {
            return self.rectangles_with_tabs(width, height, margin, gap, tab_height);
        }
        let Some((root, paths)) = root.filtered_view(selection) else {
            return self.rectangles_with_tabs(width, height, margin, gap, tab_height);
        };
        let view = Self { root: Some(root) };
        let mut scene = view.rectangles_with_tabs(width, height, margin, gap, tab_height);
        for seam in &mut scene.seams {
            if let Some((_, original)) = paths.iter().rev().find(|(path, _)| *path == seam.path) {
                seam.path.clone_from(original);
            }
        }
        for bar in &mut scene.tab_bars {
            for tab in &mut bar.tabs {
                if let Some((_, original)) = paths.iter().find(|(path, _)| *path == tab.path) {
                    tab.path.clone_from(original);
                }
            }
        }
        scene
    }

    /// Step toward a target through the current view's immediate child region.
    /// Window identities keep views stable when siblings move or close.
    pub fn zoom_in_windows(&self, selection: &[T], target: &T) -> Option<Vec<T>> {
        let root = self.root.as_ref()?;
        let target_path = root.window_path(target)?;
        let view_path = root.selection_path(selection);
        if !selection.is_empty() && !selection.contains(target) {
            return None;
        }
        let child_path = target_path.get(..view_path.len() + 1)?;
        if !child_path.starts_with(&view_path) {
            return None;
        }
        let mut windows = Vec::new();
        root.at(child_path)?.collect_windows(&mut windows);
        if !selection.is_empty() {
            windows.retain(|window| selection.contains(window));
            let current = self.windows_in_selection(selection);
            if windows.len() == current.len() {
                return None;
            }
        }
        (!windows.is_empty()).then_some(windows)
    }

    /// Reveal the enclosing region. Arbitrary selections first reveal their
    /// smallest common region; exact regions step to their parent. Root is [].
    pub fn zoom_out_windows(&self, selection: &[T]) -> Option<Vec<T>> {
        let root = self.root.as_ref()?;
        if selection.is_empty() {
            return None;
        }
        let mut path = root.selection_path(selection);
        let mut windows = Vec::new();
        root.at(&path)?.collect_windows(&mut windows);
        let current = self.windows_in_selection(selection);
        if windows.len() == current.len() {
            path.pop()?;
            windows.clear();
            root.at(&path)?.collect_windows(&mut windows);
        }
        Some(if path.is_empty() { Vec::new() } else { windows })
    }

    fn windows_in_selection(&self, selection: &[T]) -> Vec<T> {
        self.windows()
            .into_iter()
            .filter(|window| selection.contains(window))
            .collect()
    }

    /// Dock a window beside the smallest tree region enclosing the view.
    /// Empty selection means the whole layout; tab placement is rejected.
    pub fn dock_window(&mut self, source: &T, selection: &[T], placement: DropPlacement) -> bool {
        let Some(path) = self.root.as_ref().and_then(|root| root.window_path(source)) else {
            return false;
        };
        self.dock_path(&path, selection, placement)
    }

    /// Dock an entire tab child beside the enclosing view region.
    pub fn dock_tab_at(
        &mut self,
        path: &[usize],
        selection: &[T],
        placement: DropPlacement,
    ) -> bool {
        let Some((_, parent)) = path.split_last() else {
            return false;
        };
        if !matches!(
            self.root.as_ref().and_then(|root| root.at(parent)),
            Some(Node::Tabs { .. })
        ) {
            return false;
        }
        self.dock_path(path, selection, placement)
    }

    fn dock_path(&mut self, path: &[usize], selection: &[T], placement: DropPlacement) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        if path.is_empty() || root.at(path).is_none() || placement == DropPlacement::Tab {
            return false;
        }
        let source = root.at(path).unwrap();
        let remaining_selection: Vec<_> = selection
            .iter()
            .filter(|window| root.contains(window) && !source.contains(window))
            .cloned()
            .collect();
        if !selection.is_empty() && remaining_selection.is_empty() {
            return false;
        }
        let destination_before_detach =
            if selection.is_empty() && path.len() == 1 && matches!(root, Node::Split { .. }) {
                vec![1 - path[0]]
            } else {
                root.selection_path(&remaining_selection)
            };
        if root.already_placed(path, &destination_before_detach, placement) {
            return false;
        }
        let (remaining, moved) = self.root.take().unwrap().detach(path);
        let mut root = remaining.expect("non-root detach leaves a sibling");
        let destination = root.selection_path(&remaining_selection);
        let selected = moved.first_visible().clone();
        let target = root.at_mut(&destination).unwrap();
        *target = Node::split_around(target.clone(), moved, placement);
        root.select(&selected);
        self.root = Some(root);
        true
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
        direction.neighbor(
            target,
            &self.rectangles_with_gap(width, height, margin, gap),
        )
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
        self.rectangles_with_tabs(width, height, margin, gap, 0)
            .windows
    }
}

type ViewPaths = Vec<(Vec<usize>, Vec<usize>)>;

impl<T: Clone + PartialEq> Node<T> {
    // Return the common ancestor of surviving selected leaves, or root for a
    // root/stale view. No stored path can become stale after structural edits.
    fn selection_path(&self, selection: &[T]) -> Vec<usize> {
        let mut paths = selection
            .iter()
            .filter_map(|window| self.window_path(window));
        let Some(mut common) = paths.next() else {
            return Vec::new();
        };
        for path in paths {
            let length = common
                .iter()
                .zip(path.iter())
                .take_while(|(a, b)| a == b)
                .count();
            common.truncate(length);
        }
        common
    }

    // Each pair maps a node path in the pruned view to its source-tree path.
    fn filtered_view(&self, selection: &[T]) -> Option<(Self, ViewPaths)> {
        fn extend(paths: &mut ViewPaths, child: ViewPaths, view: Option<usize>, original: usize) {
            paths.extend(child.into_iter().map(|(mut a, mut b)| {
                if let Some(index) = view {
                    a.insert(0, index);
                }
                b.insert(0, original);
                (a, b)
            }));
        }
        match self {
            Self::Window(window) => selection
                .contains(window)
                .then(|| (self.clone(), vec![(Vec::new(), Vec::new())])),
            Self::Split {
                direction,
                ratio,
                first,
                second,
            } => {
                match (
                    first.filtered_view(selection),
                    second.filtered_view(selection),
                ) {
                    (Some((first, first_paths)), Some((second, second_paths))) => {
                        let mut paths = vec![(Vec::new(), Vec::new())];
                        extend(&mut paths, first_paths, Some(0), 0);
                        extend(&mut paths, second_paths, Some(1), 1);
                        Some((
                            Self::Split {
                                direction: *direction,
                                ratio: *ratio,
                                first: Box::new(first),
                                second: Box::new(second),
                            },
                            paths,
                        ))
                    }
                    (Some((node, child_paths)), None) => {
                        let mut paths = Vec::new();
                        extend(&mut paths, child_paths, None, 0);
                        Some((node, paths))
                    }
                    (None, Some((node, child_paths))) => {
                        let mut paths = Vec::new();
                        extend(&mut paths, child_paths, None, 1);
                        Some((node, paths))
                    }
                    (None, None) => None,
                }
            }
            Self::Tabs { children, active } => {
                let mut retained: Vec<_> = children
                    .iter()
                    .enumerate()
                    .filter_map(|(index, child)| {
                        child.filtered_view(selection).map(|view| (index, view))
                    })
                    .collect();
                if retained.len() == 1 {
                    let (original, (node, child_paths)) = retained.pop().unwrap();
                    let mut paths = Vec::new();
                    extend(&mut paths, child_paths, None, original);
                    return Some((node, paths));
                }
                if retained.is_empty() {
                    return None;
                }
                let active = retained
                    .iter()
                    .position(|(index, _)| index == active)
                    .unwrap_or(0);
                let mut paths = vec![(Vec::new(), Vec::new())];
                let children = retained
                    .into_iter()
                    .enumerate()
                    .map(|(index, (original, (node, child_paths)))| {
                        // A displayed tab identifies its original complete child,
                        // even if pruning collapses splits inside that child.
                        // Keep this entry before the child's descendant mapping.
                        paths.push((vec![index], vec![original]));
                        extend(&mut paths, child_paths, Some(index), original);
                        node
                    })
                    .collect();
                Some((Self::Tabs { children, active }, paths))
            }
        }
    }

    fn at(&self, path: &[usize]) -> Option<&Self> {
        let Some((&index, rest)) = path.split_first() else {
            return Some(self);
        };
        match self {
            Self::Window(_) => None,
            Self::Tabs { children, .. } => children.get(index)?.at(rest),
            Self::Split { first, second, .. } => match index {
                0 => first.at(rest),
                1 => second.at(rest),
                _ => None,
            },
        }
    }

    fn at_mut(&mut self, path: &[usize]) -> Option<&mut Self> {
        let Some((&index, rest)) = path.split_first() else {
            return Some(self);
        };
        match self {
            Self::Window(_) => None,
            Self::Tabs { children, .. } => children.get_mut(index)?.at_mut(rest),
            Self::Split { first, second, .. } => match index {
                0 => first.at_mut(rest),
                1 => second.at_mut(rest),
                _ => None,
            },
        }
    }

    fn window_path(&self, target: &T) -> Option<Vec<usize>> {
        match self {
            Self::Window(window) => (window == target).then(Vec::new),
            Self::Split { first, second, .. } => [first.as_ref(), second.as_ref()]
                .into_iter()
                .enumerate()
                .find_map(|(index, child)| {
                    child.window_path(target).map(|mut path| {
                        path.insert(0, index);
                        path
                    })
                }),
            Self::Tabs { children, .. } => {
                children.iter().enumerate().find_map(|(index, child)| {
                    child.window_path(target).map(|mut path| {
                        path.insert(0, index);
                        path
                    })
                })
            }
        }
    }

    fn select(&mut self, target: &T) {
        match self {
            Self::Window(_) => {}
            Self::Split { first, second, .. } => {
                if first.contains(target) {
                    first.select(target);
                } else {
                    second.select(target);
                }
            }
            Self::Tabs { children, active } => {
                *active = children
                    .iter()
                    .position(|child| child.contains(target))
                    .unwrap();
                children[*active].select(target);
            }
        }
    }

    // Follow an unaffected destination through container collapse and sibling
    // index shifts caused by removing another subtree.
    fn path_after_detach(&self, source: &[usize], destination: &[usize]) -> Vec<usize> {
        let Some((&destination_index, destination_rest)) = destination.split_first() else {
            return Vec::new();
        };
        let (&source_index, source_rest) =
            source.split_first().expect("destination is outside source");
        if source_index == destination_index {
            let mut path = self
                .at(&[source_index])
                .unwrap()
                .path_after_detach(source_rest, destination_rest);
            path.insert(0, source_index);
            return path;
        }
        let whole_child = source_rest.is_empty();
        let child_count = match self {
            Self::Split { .. } => 2,
            Self::Tabs { children, .. } => children.len(),
            Self::Window(_) => unreachable!(),
        };
        if whole_child && child_count == 2 {
            return destination_rest.to_vec();
        }
        let mut path = destination_rest.to_vec();
        let index = destination_index
            - usize::from(
                whole_child
                    && matches!(self, Self::Tabs { .. })
                    && source_index < destination_index,
            );
        path.insert(0, index);
        path
    }

    fn split_around(existing: Self, moved: Self, placement: DropPlacement) -> Self {
        let direction = if matches!(placement, DropPlacement::Left | DropPlacement::Right) {
            SplitDirection::Right
        } else {
            SplitDirection::Below
        };
        let (first, second) = if matches!(placement, DropPlacement::Left | DropPlacement::Above) {
            (moved, existing)
        } else {
            (existing, moved)
        };
        Self::Split {
            direction,
            ratio: 5000,
            first: Box::new(first),
            second: Box::new(second),
        }
    }

    // A validated path is detached in one traversal; single-child containers collapse.
    fn detach(self, path: &[usize]) -> (Option<Self>, Self) {
        let Some((&index, rest)) = path.split_first() else {
            return (None, self);
        };
        match self {
            Self::Split {
                direction,
                ratio,
                first,
                second,
            } => {
                let (remaining, moved, sibling) = if index == 0 {
                    let (remaining, moved) = first.detach(rest);
                    (remaining, moved, second)
                } else {
                    let (remaining, moved) = second.detach(rest);
                    (remaining, moved, first)
                };
                let remaining = Some(match remaining {
                    Some(child) => {
                        let (first, second) = if index == 0 {
                            (Box::new(child), sibling)
                        } else {
                            (sibling, Box::new(child))
                        };
                        Self::Split {
                            direction,
                            ratio,
                            first,
                            second,
                        }
                    }
                    None => *sibling,
                });
                (remaining, moved)
            }
            Self::Tabs {
                mut children,
                active,
            } => {
                let child = children.remove(index);
                let (remaining, moved) = child.detach(rest);
                let next_active = if let Some(child) = remaining {
                    children.insert(index, child);
                    active
                } else if index < active {
                    active - 1
                } else {
                    active
                };
                let remaining = match children.len() {
                    0 => None,
                    1 => children.pop(),
                    length => Some(Self::Tabs {
                        children,
                        active: next_active.min(length - 1),
                    }),
                };
                (remaining, moved)
            }
            Self::Window(_) => unreachable!("validated path"),
        }
    }

    fn insert_node(&mut self, node: Self, target: &T, placement: DropPlacement) {
        if let Self::Tabs { children, active } = self {
            let index = children
                .iter()
                .position(|child| child.contains(target))
                .unwrap();
            // A content drop joins only the tab group directly around the tile.
            // An outer tab containing a split must keep its other tiles visible.
            if placement == DropPlacement::Tab && matches!(children[index], Self::Window(_)) {
                children.insert(index + 1, node);
                *active = index + 1;
                return;
            }
            *active = index;
            children[index].insert_node(node, target, placement);
            return;
        }
        if let Self::Split { first, second, .. } = self {
            if first.contains(target) {
                first.insert_node(node, target, placement);
            } else {
                second.insert_node(node, target, placement);
            }
            return;
        }
        let existing = self.clone();
        *self = match placement {
            DropPlacement::Tab => Self::Tabs {
                children: vec![existing, node],
                active: 1,
            },
            _ => Self::split_around(existing, node, placement),
        };
    }

    fn already_placed(
        &self,
        source: &[usize],
        destination: &[usize],
        placement: DropPlacement,
    ) -> bool {
        let Some((&index, parent_path)) = source.split_last() else {
            return false;
        };
        let Some(Self::Split { direction, .. }) = self.at(parent_path) else {
            return false;
        };
        let same_side = matches!(
            (direction, index, placement),
            (SplitDirection::Right, 0, DropPlacement::Left)
                | (SplitDirection::Right, 1, DropPlacement::Right)
                | (SplitDirection::Below, 0, DropPlacement::Above)
                | (SplitDirection::Below, 1, DropPlacement::Below)
        );
        same_side
            && destination.len() == source.len()
            && destination[..parent_path.len()] == *parent_path
            && destination[parent_path.len()] == 1 - index
    }

    fn resize_boundary_path(&self, target: &T, direction: FocusDirection) -> Option<Vec<usize>> {
        if !self.visible_contains(target) {
            return None;
        }
        match self {
            Self::Window(_) => None,
            Self::Tabs { children, active } => children[*active]
                .resize_boundary_path(target, direction)
                .map(|mut path| {
                    path.insert(0, *active);
                    path
                }),
            Self::Split {
                direction: split,
                first,
                second,
                ..
            } => {
                let index = usize::from(!first.visible_contains(target));
                let child = if index == 0 { first } else { second };
                if let Some(mut path) = child.resize_boundary_path(target, direction) {
                    path.insert(0, index);
                    return Some(path);
                }
                let same_axis = matches!(
                    (split, direction),
                    (
                        SplitDirection::Right,
                        FocusDirection::Left | FocusDirection::Right
                    ) | (
                        SplitDirection::Below,
                        FocusDirection::Up | FocusDirection::Down
                    )
                );
                same_axis.then(Vec::new)
            }
        }
    }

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
                    ratio: 5000,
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
                ratio,
                first,
                second,
            } => match (first.remove(target), second.remove(target)) {
                (Some(first), Some(second)) => Some(Self::Split {
                    direction,
                    ratio,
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
                ..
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

    fn arrange(
        &self,
        bounds: Rect,
        gap: i32,
        tab_height: i32,
        scene: &mut LayoutScene<T>,
        path: &mut Vec<usize>,
    ) {
        if let Self::Tabs { children, active } = self {
            let height = tab_height.min(
                bounds
                    .height
                    .saturating_sub(children[*active].minimum_size().1)
                    .max(0),
            );
            {
                // Keep group metadata when styling hides the header or a tiny
                // output leaves it no area; drag tear-out still needs bounds.
                let rect = Rect { height, ..bounds };
                let tabs = children
                    .iter()
                    .enumerate()
                    .map(|(index, child)| {
                        let x =
                            (i64::from(bounds.width) * index as i64 / children.len() as i64) as i32;
                        let end = (i64::from(bounds.width) * (index + 1) as i64
                            / children.len() as i64) as i32;
                        let mut child_path = path.clone();
                        child_path.push(index);
                        Tab {
                            representative: child.first_visible().clone(),
                            active: index == *active,
                            rect: Rect {
                                x: bounds.x + x,
                                width: end - x,
                                ..rect
                            },
                            path: child_path,
                        }
                    })
                    .collect();
                scene.tab_bars.push(TabBar { bounds, rect, tabs });
            }
            path.push(*active);
            children[*active].arrange(
                Rect {
                    y: bounds.y + height,
                    height: bounds.height - height,
                    ..bounds
                },
                gap,
                tab_height,
                scene,
                path,
            );
            path.pop();
            return;
        }
        let Self::Split {
            direction,
            ratio,
            first,
            second,
        } = self
        else {
            if let Self::Window(window) = self {
                scene.windows.push((window.clone(), bounds));
            }
            return;
        };
        let (first_bounds, second_bounds) =
            self.split_bounds(bounds, gap, *direction, *ratio, first, second);
        let rect = match direction {
            SplitDirection::Right => Rect {
                x: first_bounds.x + first_bounds.width,
                width: second_bounds.x - first_bounds.x - first_bounds.width,
                ..bounds
            },
            SplitDirection::Below => Rect {
                y: first_bounds.y + first_bounds.height,
                height: second_bounds.y - first_bounds.y - first_bounds.height,
                ..bounds
            },
        };
        scene.seams.push(SplitSeam {
            path: path.clone(),
            rect,
            bounds,
            direction: *direction,
            ratio: *ratio,
        });
        path.push(0);
        first.arrange(first_bounds, gap, tab_height, scene, path);
        path.pop();
        path.push(1);
        second.arrange(second_bounds, gap, tab_height, scene, path);
        path.pop();
    }

    fn split_bounds(
        &self,
        bounds: Rect,
        gap: i32,
        direction: SplitDirection,
        ratio: i32,
        first: &Self,
        second: &Self,
    ) -> (Rect, Rect) {
        let (first_width, first_height) = first.minimum_size();
        let (second_width, second_height) = second.minimum_size();
        let (length, first_minimum, second_minimum) = match direction {
            SplitDirection::Right => (bounds.width, first_width, second_width),
            SplitDirection::Below => (bounds.height, first_height, second_height),
        };
        let minimum_length = first_minimum.saturating_add(second_minimum);
        let gap = gap.min(length.saturating_sub(minimum_length).max(0));
        let available = length - gap;
        let desired = (i64::from(available) * i64::from(ratio) / 10_000) as i32;
        let first_length = if available >= minimum_length {
            desired.clamp(first_minimum, available - second_minimum)
        } else {
            desired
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
        (first_bounds, second_bounds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_panels_reflow_without_mutating_layout_or_split_ratios() {
        let mut layout = Layout::default();
        layout.insert(1, None, SplitDirection::Right);
        layout.insert(2, Some(&1), SplitDirection::Right);
        layout.insert(3, Some(&2), SplitDirection::Below);
        layout.insert(4, Some(&3), SplitDirection::Right);
        layout.resize(&2, FocusDirection::Down, 15);
        let before = layout.rectangles_with_tabs(1000, 800, 10, 12, 24);
        let view = layout.rectangles_with_tabs_in_view(&[2, 3], 1000, 800, 10, 12, 24);
        assert_eq!(
            view.windows.iter().map(|(w, _)| *w).collect::<Vec<_>>(),
            vec![2, 3]
        );
        assert_eq!(view.windows[0].1.width, 980);
        assert_eq!(view.windows[1].1.width, 980);
        assert!(view.windows[0].1.height > view.windows[1].1.height);
        assert_eq!(layout.rectangles_with_tabs(1000, 800, 10, 12, 24), before);
        assert_eq!(layout.windows(), vec![1, 2, 3, 4]);
        let stale = layout.rectangles_with_tabs_in_view(&[99], 1000, 800, 10, 12, 24);
        assert_eq!(stale, before);
        let tiny = layout.rectangles_with_tabs_in_view(&[2, 3], 1, 1, 10, 12, 24);
        for (_, rect) in tiny.windows {
            assert!(rect.x >= 0 && rect.y >= 0 && rect.width >= 0 && rect.height >= 0);
            assert!(rect.x + rect.width <= 1 && rect.y + rect.height <= 1);
        }
    }

    #[test]
    fn zoom_steps_follow_regions_and_survive_tree_edits() {
        let mut layout = Layout::default();
        layout.insert(1, None, SplitDirection::Right);
        layout.insert(2, Some(&1), SplitDirection::Right);
        layout.insert(3, Some(&2), SplitDirection::Below);
        let group = layout.zoom_in_windows(&[], &3).unwrap();
        assert_eq!(group, vec![2, 3]);
        assert_eq!(layout.zoom_in_windows(&group, &3), Some(vec![3]));
        assert_eq!(layout.zoom_out_windows(&[3]), Some(group.clone()));
        assert_eq!(layout.zoom_out_windows(&group), Some(vec![]));
        assert_eq!(layout.zoom_out_windows(&[]), None);
        assert_eq!(layout.zoom_in_windows(&[3], &3), None);
        assert_eq!(layout.zoom_in_windows(&group, &1), None);
        assert_eq!(layout.zoom_out_windows(&[1, 3]), Some(vec![]));
        layout.remove(&1);
        assert_eq!(layout.zoom_in_windows(&group, &3), Some(vec![3]));
        let scene = layout.rectangles_with_tabs_in_view(&group, 100, 100, 0, 0, 0);
        assert_eq!(scene.windows.len(), 2);
        layout.remove(&2);
        assert_eq!(
            layout
                .rectangles_with_tabs_in_view(&group, 100, 100, 0, 0, 0)
                .windows,
            vec![(
                3,
                Rect {
                    x: 0,
                    y: 0,
                    width: 100,
                    height: 100
                }
            )]
        );
    }

    #[test]
    fn pruned_views_preserve_exact_nested_tab_paths() {
        let mut layout = Layout::default();
        layout.insert(1, None, SplitDirection::Right);
        layout.insert(2, Some(&1), SplitDirection::Right);
        layout.insert_tab(3, Some(&2));
        layout.insert(4, Some(&3), SplitDirection::Below);
        layout.insert_tab(5, Some(&4));
        let full = layout.rectangles_with_tabs(600, 400, 0, 8, 24);
        let expected: Vec<_> = full
            .tab_bars
            .iter()
            .flat_map(|bar| &bar.tabs)
            .map(|tab| tab.path.clone())
            .collect();
        let scene = layout.rectangles_with_tabs_in_view(&[2, 3, 4, 5], 600, 400, 0, 8, 24);
        let actual: Vec<_> = scene
            .tab_bars
            .iter()
            .flat_map(|bar| &bar.tabs)
            .map(|tab| tab.path.clone())
            .collect();
        assert_eq!(actual, expected);
        assert!(scene.windows.iter().all(|(_, rect)| rect.width == 600));
        for tab in scene.tab_bars.into_iter().flat_map(|bar| bar.tabs) {
            assert_eq!(
                layout.clone().select_tab_at(&tab.path),
                Some(tab.representative)
            );
        }
        // Removing one tab from a view changes its displayed child index, but
        // clicking it must still select its original full-tree child.
        layout.insert_tab(6, Some(&2));
        let scene = layout.rectangles_with_tabs_in_view(&[3, 4, 5, 6], 600, 400, 0, 8, 24);
        for tab in scene.tab_bars.into_iter().flat_map(|bar| bar.tabs) {
            assert_eq!(
                layout.clone().select_tab_at(&tab.path),
                Some(tab.representative)
            );
        }
    }

    #[test]
    fn pruned_tab_represents_selected_descendant_but_drags_complete_child() {
        let mut layout = Layout::default();
        layout.insert(1, None, SplitDirection::Right);
        layout.insert_tab(2, Some(&1));
        layout.insert(3, Some(&2), SplitDirection::Right);
        let scene = layout.rectangles_with_tabs_in_view(&[1, 3], 600, 400, 0, 8, 24);
        let tab = &scene.tab_bars[0].tabs[1];
        assert_eq!(tab.representative, 3);
        assert_eq!(tab.path, vec![1]);
        assert_eq!(layout.select_tab(&tab.representative), Some(3));
        assert!(layout.root.as_ref().unwrap().visible_contains(&3));
        let refreshed = layout.rectangles_with_tabs_in_view(&[1, 3], 600, 400, 0, 8, 24);
        assert_eq!(refreshed.windows[0].0, 3);
        assert!(layout.dock_tab_at(&tab.path, &[], DropPlacement::Below));
        let rects = layout.rectangles(600, 400, 0);
        let rect = |id| rects.iter().find(|(window, _)| *window == id).unwrap().1;
        assert_eq!(rect(2).y, rect(3).y);
        assert!(rect(2).y >= rect(1).y + rect(1).height);
    }

    #[test]
    fn docking_to_view_edges_preserves_neighbors_and_nested_tab_contents() {
        let mut layout = Layout::default();
        layout.insert(1, None, SplitDirection::Right);
        layout.insert(2, Some(&1), SplitDirection::Right);
        layout.insert(3, Some(&2), SplitDirection::Below);
        layout.insert(4, Some(&1), SplitDirection::Below);
        assert!(layout.dock_window(&4, &[2, 3], DropPlacement::Left));
        let rects = layout.rectangles(800, 600, 0);
        let rect = |id| rects.iter().find(|(window, _)| *window == id).unwrap().1;
        assert_eq!(rect(1).height, 600);
        assert_eq!(rect(4).height, 600);
        assert!(rect(4).x >= rect(1).x + rect(1).width);
        assert!(rect(2).x >= rect(4).x + rect(4).width);
        assert_eq!(rect(2).x, rect(3).x);
        let before = layout.rectangles(800, 600, 0);
        assert!(!layout.dock_window(&4, &[4], DropPlacement::Right));
        assert!(!layout.dock_window(&4, &[], DropPlacement::Tab));
        assert!(!layout.dock_tab_at(&[99], &[], DropPlacement::Right));
        assert_eq!(layout.rectangles(800, 600, 0), before);

        layout.insert_tab(5, Some(&2));
        layout.insert(6, Some(&5), SplitDirection::Below);
        let path = layout
            .rectangles_with_tabs(800, 600, 0, 0, 20)
            .tab_bars
            .into_iter()
            .flat_map(|bar| bar.tabs)
            .find(|tab| tab.representative == 5)
            .unwrap()
            .path;
        assert!(layout.dock_tab_at(&path, &[], DropPlacement::Below));
        let mut windows = layout.windows();
        windows.sort_unstable();
        assert_eq!(windows, vec![1, 2, 3, 4, 5, 6]);
        assert_tree_invariants(layout.root.as_ref().unwrap());
        let rects = layout.rectangles(800, 600, 0);
        let moved: Vec<_> = rects
            .iter()
            .filter(|(id, _)| *id == 5 || *id == 6)
            .collect();
        assert_eq!(moved.len(), 2);
        assert!(
            moved
                .iter()
                .all(|(_, rect)| rect.y >= 300 && rect.width == 800)
        );
    }

    #[test]
    fn hidden_tab_headers_keep_group_bounds_and_exact_paths() {
        let mut layout = Layout::default();
        layout.insert_tab(1, None);
        layout.insert_tab(2, Some(&1));
        layout.insert(3, Some(&2), SplitDirection::Right);
        layout.insert_tab(4, Some(&3));
        let scene = layout.rectangles_with_tabs(1000, 800, 0, 0, 0);
        assert_eq!(
            scene
                .windows
                .iter()
                .map(|(window, _)| *window)
                .collect::<Vec<_>>(),
            [2, 4]
        );
        assert_eq!(scene.tab_bars.len(), 2);
        assert_eq!(
            scene.tab_bars[0].bounds,
            Rect {
                x: 0,
                y: 0,
                width: 1000,
                height: 800
            }
        );
        assert_eq!(
            scene.tab_bars[1].bounds,
            Rect {
                x: 500,
                y: 0,
                width: 500,
                height: 800
            }
        );
        for bar in &scene.tab_bars {
            assert_eq!(bar.rect.height, 0);
            assert_eq!(bar.tabs.len(), 2);
            for tab in &bar.tabs {
                assert_eq!(tab.rect.height, 0);
                assert_eq!(
                    layout
                        .root
                        .as_ref()
                        .unwrap()
                        .at(&tab.path)
                        .unwrap()
                        .first_visible(),
                    &tab.representative
                );
            }
        }
        assert!(layout.detach_tab_at(&scene.tab_bars[0].tabs[1].path, DropPlacement::Right));
        assert_eq!(visible(&layout), [1, 2, 4]);
        let tiny = layout.rectangles_with_tabs(0, 0, 0, 0, 20);
        assert_eq!(tiny.tab_bars.len(), 1);
        assert_eq!(
            tiny.tab_bars[0].bounds,
            Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 0
            }
        );
        assert!(
            tiny.tab_bars[0]
                .tabs
                .iter()
                .all(|tab| tab.rect.width == 0 && tab.rect.height == 0)
        );
    }

    #[test]
    fn tile_center_drops_localize_tabs_inside_an_outer_tabbed_split() {
        let mut layout = Layout::default();
        layout.insert_tab(1, None);
        layout.insert_tab(2, Some(&1));
        layout.insert(3, Some(&2), SplitDirection::Right);
        layout.insert(4, Some(&3), SplitDirection::Below);
        // Moving the hidden outer tab into tile 3 must keep tile 2 and 4 visible.
        assert!(layout.move_window(&1, &3, DropPlacement::Tab));
        assert_eq!(visible(&layout), [2, 1, 4]);
        assert_eq!(layout.tab_group_path(&1), Some(vec![1, 0]));
        assert_eq!(layout.cycle_tab(&1, false), Some(3));
        assert_eq!(visible(&layout), [2, 3, 4]);
        layout.insert_tab(5, Some(&2));
        layout.insert(6, Some(&5), SplitDirection::Below);
        assert!(layout.move_tab_at(&[0, 1], &3, DropPlacement::Tab));
        assert_eq!(visible(&layout), [2, 5, 6, 4]);
        assert_eq!(layout.cycle_tab(&5, false), Some(1));
        assert_eq!(visible(&layout), [2, 1, 4]);
    }

    #[test]
    fn exact_bar_merges_survive_ancestor_collapse_and_reject_cycles() {
        let mut layout = Layout::default();
        layout.insert(1, None, SplitDirection::Right);
        layout.insert(2, Some(&1), SplitDirection::Right);
        layout.insert_tab(3, Some(&2));
        layout.insert(4, Some(&3), SplitDirection::Below);
        layout.insert_tab(5, Some(&4));
        assert!(layout.move_window_to_tab_group(&1, &[1]));
        // The root split collapsed, but the destination remains the outer group.
        assert_eq!(layout.windows(), [2, 3, 4, 5, 1]);
        assert_eq!(visible(&layout), [1]);
        let before = layout.rectangles_with_tabs(1000, 1000, 0, 0, 20);
        assert!(!layout.move_tab_to_tab_group(&[1], &[1, 1]));
        assert!(!layout.move_window_to_tab_group(&99, &[]));
        assert!(!layout.move_window_to_tab_group(&2, &[99]));
        assert!(!layout.move_tab_to_tab_group(&[99], &[]));
        assert_eq!(layout.rectangles_with_tabs(1000, 1000, 0, 0, 20), before);
        assert!(layout.move_window_to_tab_group(&3, &[]));
        assert_eq!(visible(&layout), [3]);
        assert_eq!(layout.windows(), [2, 4, 5, 1, 3]);
        // Move a whole tabbed split into a different exact bar.
        layout.select_tab(&4);
        layout.insert(6, Some(&4), SplitDirection::Right);
        layout.insert_tab(7, Some(&6));
        layout.insert(8, Some(&3), SplitDirection::Right);
        layout.insert_tab(9, Some(&8));
        assert!(layout.move_tab_to_tab_group(&[1], &[3, 1]));
        let mut windows = layout.windows();
        windows.sort_unstable();
        assert_eq!(windows, [1, 2, 3, 4, 5, 6, 7, 8, 9]);
    }

    #[test]
    fn tab_tear_out_splits_the_group_region_and_preserves_nested_content() {
        let mut layout = Layout::default();
        layout.insert_tab(1, None);
        layout.insert_tab(2, Some(&1));
        assert!(layout.detach_tab_at(&[1], DropPlacement::Right));
        assert_eq!(visible(&layout), [1, 2]);
        assert_eq!(layout.rectangles(1000, 800, 0)[0].1.width, 500);
        assert_eq!(layout.tab_group_path(&1), None);
        assert!(!layout.detach_window(&1, DropPlacement::Left));
        assert!(!layout.detach_tab_at(&[0], DropPlacement::Below));
        layout.insert_tab(3, Some(&2));
        layout.insert(4, Some(&3), SplitDirection::Below);
        layout.insert_tab(5, Some(&4));
        let scene = layout.rectangles_with_tabs(1000, 800, 0, 0, 24);
        assert_eq!(
            scene.tab_bars[0].bounds,
            Rect {
                x: 500,
                y: 0,
                width: 500,
                height: 800
            }
        );
        assert!(layout.detach_tab_at(&[1, 1], DropPlacement::Above));
        assert_eq!(visible(&layout), [1, 3, 5, 2]);
        assert_eq!(layout.cycle_tab(&5, false), Some(4));
        assert_eq!(visible(&layout), [1, 3, 4, 2]);
        assert!(!layout.detach_tab_at(&[1, 0], DropPlacement::Tab));
        assert!(!layout.detach_tab_at(&[99], DropPlacement::Left));
        assert!(!layout.detach_window(&99, DropPlacement::Left));
    }

    #[test]
    fn tearing_out_a_leaf_keeps_its_split_siblings_in_the_old_tab() {
        let mut layout = Layout::default();
        layout.insert_tab(1, None);
        layout.insert_tab(2, Some(&1));
        layout.insert(3, Some(&2), SplitDirection::Below);
        assert_eq!(layout.tab_group_path(&3), Some(vec![]));
        assert!(layout.detach_window(&3, DropPlacement::Right));
        assert_eq!(layout.windows(), [1, 2, 3]);
        assert_eq!(visible(&layout), [2, 3]);
        assert_eq!(layout.cycle_tab(&2, false), Some(1));
        assert_eq!(visible(&layout), [1, 3]);
        let rectangles = layout.rectangles(1000, 800, 0);
        assert_eq!(rectangles[0].1.width, 500);
        assert_eq!(rectangles[1].1.x, 500);
    }

    #[test]
    fn focus_uses_rendered_rectangles_and_skips_invisible_content() {
        let rectangles = [
            (
                1,
                Rect {
                    x: 0,
                    y: 0,
                    width: 100,
                    height: 100,
                },
            ),
            // A large tab bar can push this tile below the focused one.
            (
                2,
                Rect {
                    x: 120,
                    y: 130,
                    width: 100,
                    height: 100,
                },
            ),
            (
                3,
                Rect {
                    x: 240,
                    y: 0,
                    width: 100,
                    height: 100,
                },
            ),
            (
                4,
                Rect {
                    x: 105,
                    y: 0,
                    width: 0,
                    height: 100,
                },
            ),
        ];
        assert_eq!(
            FocusDirection::Right.neighbor(Some(&1), &rectangles),
            Some(3)
        );
        assert_eq!(FocusDirection::Right.neighbor(Some(&3), &rectangles), None);
        assert_eq!(
            FocusDirection::Down.neighbor(Some(&1), &rectangles),
            Some(2)
        );
        assert_eq!(
            FocusDirection::Left.neighbor(Some(&4), &rectangles),
            Some(1)
        );
        assert_eq!(FocusDirection::Up.neighbor(None, &rectangles), Some(1));
        assert_eq!(FocusDirection::Up.neighbor(Some(&99), &rectangles), Some(1));
        assert_eq!(FocusDirection::Up.neighbor::<u8>(None, &[]), None);
    }

    // Enumerate every ordered four-leaf binary tree, using horizontal splits,
    // vertical splits, and tab groups with either selected child at every node.
    // This covers hidden targets, nested groups, collapsing ancestors, and tabs
    // whose first visible representative belongs to a deeper group.
    fn small_trees(start: u8, length: u8) -> Vec<Node<u8>> {
        if length == 1 {
            return vec![Node::Window(start)];
        }
        let mut trees = Vec::new();
        for first_length in 1..length {
            for first in small_trees(start, first_length) {
                for second in small_trees(start + first_length, length - first_length) {
                    for direction in [SplitDirection::Right, SplitDirection::Below] {
                        trees.push(Node::Split {
                            direction,
                            ratio: 5000,
                            first: Box::new(first.clone()),
                            second: Box::new(second.clone()),
                        });
                    }
                    for active in 0..2 {
                        trees.push(Node::Tabs {
                            children: vec![first.clone(), second.clone()],
                            active,
                        });
                    }
                }
            }
        }
        trees
    }

    fn assert_tree_invariants(node: &Node<u8>) {
        match node {
            Node::Window(_) => {}
            Node::Split {
                ratio,
                first,
                second,
                ..
            } => {
                assert!((500..=9500).contains(ratio));
                assert_tree_invariants(first);
                assert_tree_invariants(second);
            }
            Node::Tabs { children, active } => {
                assert!(children.len() >= 2);
                assert!(*active < children.len());
                for child in children {
                    assert_tree_invariants(child);
                }
            }
        }
    }

    fn assert_layout_invariants(layout: &Layout<u8>) {
        let mut windows = layout.windows();
        windows.sort_unstable();
        assert_eq!(windows, [1, 2, 3, 4]);
        let root = layout.root.as_ref().unwrap();
        assert_tree_invariants(root);
        for (width, height) in [
            (0, 0),
            (1, 3),
            (3, 1),
            (3, 3),
            (101, 79),
            (i32::MAX, i32::MAX),
        ] {
            let scene = layout.rectangles_with_tabs(width, height, 17, 23, 31);
            let rectangles: Vec<_> = scene
                .windows
                .iter()
                .map(|(_, rect)| rect)
                .chain(scene.tab_bars.iter().map(|bar| &bar.rect))
                .collect();
            for rect in &rectangles {
                assert!(rect.x >= 0 && rect.y >= 0 && rect.width >= 0 && rect.height >= 0);
                assert!(rect.x + rect.width <= width && rect.y + rect.height <= height);
            }
            for (index, a) in rectangles.iter().enumerate() {
                for b in &rectangles[index + 1..] {
                    assert!(
                        a.width == 0
                            || a.height == 0
                            || b.width == 0
                            || b.height == 0
                            || a.x + a.width <= b.x
                            || b.x + b.width <= a.x
                            || a.y + a.height <= b.y
                            || b.y + b.height <= a.y
                    );
                }
            }
            for bar in &scene.tab_bars {
                assert_eq!(
                    bar.tabs.iter().map(|tab| tab.rect.width).sum::<i32>(),
                    bar.rect.width
                );
                assert_eq!(bar.tabs.iter().filter(|tab| tab.active).count(), 1);
                for tab in &bar.tabs {
                    assert_eq!(
                        root.at(&tab.path).unwrap().first_visible(),
                        &tab.representative
                    );
                }
            }
            for (window, _) in scene.windows {
                assert!(root.visible_contains(&window));
            }
        }
    }

    #[test]
    fn exhaustive_views_preserve_paths_bounds_and_original_tree() {
        for root in small_trees(1, 4) {
            let layout = Layout { root: Some(root) };
            let before = layout.rectangles_with_tabs(101, 79, 3, 7, 11);
            for mask in 0_u8..16 {
                let selection: Vec<_> = (1..=4).filter(|id| mask & (1 << (id - 1)) != 0).collect();
                for (width, height) in [(0, 0), (1, 3), (101, 79)] {
                    let scene =
                        layout.rectangles_with_tabs_in_view(&selection, width, height, 3, 7, 11);
                    let mut visible = Vec::new();
                    for (window, _) in &scene.windows {
                        assert!(selection.is_empty() || selection.contains(window));
                        assert!(!visible.contains(window));
                        visible.push(*window);
                    }
                    assert!(!visible.is_empty());
                    let rects: Vec<_> = scene
                        .windows
                        .iter()
                        .map(|(_, rect)| rect)
                        .chain(scene.tab_bars.iter().map(|bar| &bar.rect))
                        .collect();
                    for (index, a) in rects.iter().enumerate() {
                        assert!(a.x >= 0 && a.y >= 0 && a.width >= 0 && a.height >= 0);
                        assert!(a.x + a.width <= width && a.y + a.height <= height);
                        for b in &rects[index + 1..] {
                            assert!(
                                a.width == 0
                                    || a.height == 0
                                    || b.width == 0
                                    || b.height == 0
                                    || a.x + a.width <= b.x
                                    || b.x + b.width <= a.x
                                    || a.y + a.height <= b.y
                                    || b.y + b.height <= a.y
                            );
                        }
                    }
                    for bar in scene.tab_bars {
                        assert_eq!(bar.tabs.iter().filter(|tab| tab.active).count(), 1);
                        for tab in bar.tabs {
                            let root = layout.root.as_ref().unwrap();
                            assert!(root.at(&tab.path).unwrap().contains(&tab.representative));
                            let (_, parent) = tab.path.split_last().unwrap();
                            assert!(matches!(root.at(parent), Some(Node::Tabs { .. })));
                            assert!(layout.clone().select_tab_at(&tab.path).is_some());
                        }
                    }
                }
                let current: Vec<_> = if selection.is_empty() {
                    layout.windows()
                } else {
                    selection.clone()
                };
                for target in &current {
                    if let Some(next) = layout.zoom_in_windows(&selection, target) {
                        assert!(next.contains(target));
                        assert!(next.len() < current.len());
                        assert!(next.iter().all(|window| current.contains(window)));
                    }
                }
                if let Some(parent) = layout.zoom_out_windows(&selection) {
                    let parent = if parent.is_empty() {
                        layout.windows()
                    } else {
                        parent
                    };
                    assert!(parent.len() > current.len());
                    assert!(current.iter().all(|window| parent.contains(window)));
                }
                assert_eq!(layout.rectangles_with_tabs(101, 79, 3, 7, 11), before);
            }
        }
    }

    #[test]
    fn exhaustive_edge_docking_preserves_leaves_and_valid_tab_paths() {
        for root in small_trees(1, 4) {
            let layout = Layout { root: Some(root) };
            let paths: Vec<_> = layout
                .rectangles_with_tabs(101, 79, 3, 7, 11)
                .tab_bars
                .into_iter()
                .flat_map(|bar| bar.tabs)
                .map(|tab| tab.path)
                .collect();
            for placement in [
                DropPlacement::Left,
                DropPlacement::Right,
                DropPlacement::Above,
                DropPlacement::Below,
            ] {
                for source in 1..=4 {
                    let mut moved = layout.clone();
                    let before = format!("{:?}", moved.root);
                    if !moved.dock_window(&source, &[], placement) {
                        assert_eq!(format!("{:?}", moved.root), before);
                    }
                    assert_layout_invariants(&moved);
                    let mut moved = layout.clone();
                    if moved.dock_window(&source, &[1, 3], placement) {
                        assert_layout_invariants(&moved);
                    }
                }
                for path in &paths {
                    let mut moved = layout.clone();
                    assert!(moved.dock_tab_at(path, &[], placement));
                    assert_layout_invariants(&moved);
                }
            }
        }
    }

    #[test]
    fn exhaustive_four_leaf_moves_selection_and_resize_preserve_invariants() {
        for root in small_trees(1, 4) {
            let layout = Layout { root: Some(root) };
            assert_layout_invariants(&layout);
            for source in 1..=4 {
                let mut selected = layout.clone();
                assert_eq!(selected.select_tab(&source), Some(source));
                assert!(selected.root.as_ref().unwrap().visible_contains(&source));
                for direction in [
                    FocusDirection::Left,
                    FocusDirection::Right,
                    FocusDirection::Up,
                    FocusDirection::Down,
                ] {
                    for delta in [i32::MIN, -5, 0, 5, i32::MAX] {
                        let mut resized = selected.clone();
                        resized.resize(&source, direction, delta);
                        assert_layout_invariants(&resized);
                    }
                }
                for target in 1..=4 {
                    for placement in [
                        DropPlacement::Left,
                        DropPlacement::Right,
                        DropPlacement::Above,
                        DropPlacement::Below,
                        DropPlacement::Tab,
                    ] {
                        let mut moved = layout.clone();
                        moved.move_window(&source, &target, placement);
                        assert_layout_invariants(&moved);
                        let mut moved = layout.clone();
                        moved.move_tab(&source, &target, placement);
                        assert_layout_invariants(&moved);
                    }
                }
            }
            for bar in layout.rectangles_with_tabs(1000, 1000, 0, 0, 20).tab_bars {
                let group_path = bar.tabs[0].path[..bar.tabs[0].path.len() - 1].to_vec();
                for source in 1..=4 {
                    let mut moved = layout.clone();
                    moved.move_window_to_tab_group(&source, &group_path);
                    assert_layout_invariants(&moved);
                    for direction in [
                        DropPlacement::Left,
                        DropPlacement::Right,
                        DropPlacement::Above,
                        DropPlacement::Below,
                    ] {
                        let mut detached = layout.clone();
                        detached.detach_window(&source, direction);
                        assert_layout_invariants(&detached);
                    }
                }
                for tab in bar.tabs {
                    for destination_bar in
                        layout.rectangles_with_tabs(1000, 1000, 0, 0, 20).tab_bars
                    {
                        let group = &destination_bar.tabs[0].path;
                        let mut moved = layout.clone();
                        moved.move_tab_to_tab_group(&tab.path, &group[..group.len() - 1]);
                        assert_layout_invariants(&moved);
                    }
                    for direction in [
                        DropPlacement::Left,
                        DropPlacement::Right,
                        DropPlacement::Above,
                        DropPlacement::Below,
                    ] {
                        let mut detached = layout.clone();
                        detached.detach_tab_at(&tab.path, direction);
                        assert_layout_invariants(&detached);
                    }
                    let mut selected = layout.clone();
                    assert_eq!(selected.select_tab_at(&tab.path), Some(tab.representative));
                    assert!(
                        selected
                            .root
                            .as_ref()
                            .unwrap()
                            .visible_contains(&tab.representative)
                    );
                    for target in 1..=4 {
                        for placement in [
                            DropPlacement::Left,
                            DropPlacement::Right,
                            DropPlacement::Above,
                            DropPlacement::Below,
                            DropPlacement::Tab,
                        ] {
                            let mut moved = layout.clone();
                            moved.move_tab_at(&tab.path, &target, placement);
                            assert_layout_invariants(&moved);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn moving_leaves_creates_splits_and_tabs_without_losing_windows() {
        let mut layout = nested_layout();
        assert!(layout.move_window(&1, &3, DropPlacement::Above));
        assert_eq!(visible(&layout), [2, 1, 3]);
        let rectangles = layout.rectangles(1000, 1000, 0);
        assert_eq!(rectangles[1].1.y, 500);
        assert_eq!(rectangles[2].1.y, 750);
        assert!(layout.move_window(&3, &1, DropPlacement::Tab));
        assert_eq!(visible(&layout), [2, 3]);
        assert_eq!(layout.cycle_tab(&3, false), Some(1));
        assert!(layout.move_window(&3, &2, DropPlacement::Left));
        assert_eq!(visible(&layout), [3, 2, 1]);
        let before = layout.rectangles(1000, 1000, 0);
        assert!(!layout.move_window(&1, &1, DropPlacement::Right));
        assert!(!layout.move_window(&99, &1, DropPlacement::Right));
        assert!(!layout.move_window(&1, &99, DropPlacement::Right));
        assert_eq!(layout.rectangles(1000, 1000, 0), before);
    }

    #[test]
    fn tabs_reorder_and_nested_tab_children_move_as_complete_subtrees() {
        let mut layout = Layout::default();
        layout.insert_tab(1, None);
        layout.insert_tab(2, Some(&1));
        layout.insert_tab(3, Some(&2));
        assert!(layout.move_tab(&1, &2, DropPlacement::Tab));
        assert_eq!(layout.windows(), [2, 1, 3]);
        assert_eq!(visible(&layout), [1]);
        layout.insert(4, Some(&1), SplitDirection::Right);
        layout.insert_tab(5, Some(&4));
        let scene = layout.rectangles_with_tabs(1000, 1000, 0, 0, 24);
        assert_eq!(scene.tab_bars.len(), 2);
        let outer = scene.tab_bars[0].tabs[1].clone();
        assert_eq!(outer.representative, 1);
        // Dropping inside the source subtree is rejected atomically.
        assert!(!layout.move_tab_at(&outer.path, &5, DropPlacement::Below));
        assert_eq!(layout.windows(), [2, 1, 4, 5, 3]);
        // The whole split (including its nested tabs) moves into tab 3's area.
        assert!(layout.move_tab_at(&outer.path, &3, DropPlacement::Below));
        assert_eq!(layout.windows(), [2, 3, 1, 4, 5]);
        assert_eq!(visible(&layout), [3, 1, 5]);
        assert_eq!(layout.cycle_tab(&5, false), Some(4));
        assert_eq!(visible(&layout), [3, 1, 4]);
        assert_eq!(layout.cycle_tab(&3, false), Some(2));
        assert_eq!(visible(&layout), [2]);
        assert_eq!(layout.select_tab(&5), Some(5));
        assert_eq!(visible(&layout), [3, 1, 5]);
    }

    #[test]
    fn scene_paths_select_hidden_subtrees_and_reorder_exact_outer_tabs() {
        let mut layout = Layout::default();
        layout.insert_tab(1, None);
        layout.insert_tab(2, Some(&1));
        layout.insert(3, Some(&2), SplitDirection::Below);
        layout.insert_tab(4, Some(&2));
        let scene = layout.rectangles_with_tabs(100, 100, 0, 0, 20);
        let source = scene.tab_bars[0].tabs[1].path.clone();
        assert_eq!(
            layout.select_tab_at(&scene.tab_bars[0].tabs[0].path),
            Some(1)
        );
        assert_eq!(visible(&layout), [1]);
        assert_eq!(layout.select_tab_at(&source), Some(4));
        assert_eq!(visible(&layout), [4, 3]);
        assert!(layout.move_tab_at(&source, &1, DropPlacement::Tab));
        assert_eq!(layout.windows(), [1, 2, 4, 3]);
        assert_eq!(visible(&layout), [4, 3]);
        assert!(!layout.move_tab_at(&[99], &1, DropPlacement::Tab));
        assert!(!layout.move_tab_at(&[], &1, DropPlacement::Tab));
        assert_eq!(layout.select_tab(&99), None);
        assert_eq!(layout.select_tab_at(&[99]), None);
    }

    #[test]
    fn exact_tab_paths_reorder_before_and_after_in_both_directions() {
        let mut layout = Layout::default();
        layout.insert_tab(1, None);
        layout.insert_tab(2, Some(&1));
        assert!(layout.reorder_tab_at(&[1], &[0], true));
        assert_eq!(layout.windows(), [2, 1]);
        assert_eq!(visible(&layout), [2]);
        assert!(layout.reorder_tab_at(&[0], &[1], false));
        assert_eq!(layout.windows(), [1, 2]);
        assert_eq!(visible(&layout), [2]);
        layout.insert_tab(3, Some(&2));
        assert!(layout.reorder_tab_at(&[0], &[2], true));
        assert_eq!(layout.windows(), [2, 1, 3]);
        assert_eq!(visible(&layout), [1]);
        assert!(layout.reorder_tab_at(&[2], &[0], false));
        assert_eq!(layout.windows(), [2, 3, 1]);
        assert_eq!(visible(&layout), [3]);
        layout.insert(4, Some(&3), SplitDirection::Below);
        layout.insert_tab(5, Some(&4));
        let scene = layout.rectangles_with_tabs(1000, 1000, 0, 0, 24);
        let outer = &scene.tab_bars[0].tabs;
        assert!(layout.reorder_tab_at(&outer[1].path, &outer[0].path, true));
        assert_eq!(layout.windows(), [3, 4, 5, 2, 1]);
        assert_eq!(visible(&layout), [3, 5]);
        let before = layout.rectangles_with_tabs(1000, 1000, 0, 0, 24);
        for (source, target) in [
            (&[][..], &[0][..]),
            (&[0][..], &[0][..]),
            (&[99][..], &[0][..]),
            (&[0][..], &[99][..]),
            (&[0][..], &[0, 1, 0][..]),
            (&[0, 0][..], &[0, 1][..]),
        ] {
            assert!(!layout.reorder_tab_at(source, target, true));
            assert!(!layout.reorder_tab_at(source, target, false));
            assert_eq!(layout.rectangles_with_tabs(1000, 1000, 0, 0, 24), before);
        }
    }

    #[test]
    fn reordering_an_outer_bar_does_not_join_a_nested_destination_bar() {
        let mut layout = Layout::default();
        layout.insert_tab(1, None);
        layout.insert_tab(2, Some(&1));
        layout.insert(3, Some(&2), SplitDirection::Right);
        layout.insert_tab(4, Some(&2));
        let scene = layout.rectangles_with_tabs(100, 100, 0, 0, 20);
        assert!(layout.reorder_tab_at(
            &scene.tab_bars[0].tabs[0].path,
            &scene.tab_bars[0].tabs[1].path,
            false
        ));
        assert_eq!(layout.windows(), [2, 4, 3, 1]);
        assert_eq!(visible(&layout), [1]);
        assert_eq!(layout.cycle_tab(&1, false), Some(4));
        assert_eq!(visible(&layout), [4, 3]);
        assert_eq!(layout.cycle_tab(&4, false), Some(2));
        assert_eq!(visible(&layout), [2, 3]);
    }

    #[test]
    fn opposite_resize_directions_reverse_the_same_seam_and_limits_do_not_jump() {
        let mut layout = Layout::default();
        layout.insert(1, None, SplitDirection::Right);
        layout.insert(2, Some(&1), SplitDirection::Right);
        layout.insert(3, Some(&2), SplitDirection::Right);
        let before = layout.rectangles_with_tabs(1000, 800, 8, 16, 24);
        assert!(layout.resize(&3, FocusDirection::Right, 45));
        assert!(!layout.resize(&3, FocusDirection::Right, 5));
        assert!(!layout.resize(&3, FocusDirection::Right, 0));
        let seams = layout.rectangles_with_tabs(1000, 800, 8, 16, 24).seams;
        assert_eq!(
            seams.iter().map(|seam| seam.ratio).collect::<Vec<_>>(),
            [5000, 9500]
        );
        assert!(layout.resize(&3, FocusDirection::Left, 45));
        assert_eq!(layout.rectangles_with_tabs(1000, 800, 8, 16, 24), before);
        assert!(!layout.resize(&3, FocusDirection::Up, 5));
        assert!(!layout.resize(&99, FocusDirection::Left, 5));
        // The other child addresses the identical seam, not a different facing ancestor.
        assert!(layout.resize(&2, FocusDirection::Left, 5));
        assert!(layout.resize(&3, FocusDirection::Right, 5));
        assert_eq!(layout.rectangles_with_tabs(1000, 800, 8, 16, 24), before);
    }

    #[test]
    fn framed_resize_ignores_collapsed_splits_and_single_panels() {
        let mut layout = Layout::default();
        layout.insert(1, None, SplitDirection::Right);
        layout.insert(2, Some(&1), SplitDirection::Right);
        layout.insert(3, Some(&2), SplitDirection::Right);
        assert!(layout.resize_in_view(&3, &[1, 3], FocusDirection::Left, 5));
        let seams = layout.rectangles_with_tabs(1000, 800, 0, 16, 24).seams;
        assert_eq!(
            seams.iter().map(|seam| seam.ratio).collect::<Vec<_>>(),
            [4500, 5000]
        );
        let before = layout.rectangles_with_tabs(1000, 800, 0, 16, 24);
        assert!(!layout.resize_in_view(&3, &[3], FocusDirection::Left, 5));
        assert!(!layout.resize_in_view(&2, &[1, 3], FocusDirection::Left, 5));
        assert_eq!(layout.rectangles_with_tabs(1000, 800, 0, 16, 24), before);
        assert!(layout.resize_in_view(&3, &[1, 3], FocusDirection::Right, 5));
        assert_eq!(
            layout.rectangles_with_tabs(1000, 800, 0, 16, 24).seams[0].ratio,
            5000
        );
    }

    #[test]
    fn keyboard_swaps_keep_slot_sizes_and_reverse_exactly() {
        let mut layout = nested_layout();
        layout.set_split_ratio(&[], 3500);
        layout.set_split_ratio(&[1], 7000);
        let before = layout.rectangles_with_tabs(1000, 800, 8, 16, 24);
        assert!(layout.swap_windows(&1, &2));
        let after = layout.rectangles_with_tabs(1000, 800, 8, 16, 24);
        assert_eq!(after.seams, before.seams);
        assert_eq!(
            after
                .windows
                .iter()
                .find(|(window, _)| *window == 2)
                .unwrap()
                .1,
            before.windows[0].1
        );
        assert_eq!(
            after
                .windows
                .iter()
                .find(|(window, _)| *window == 1)
                .unwrap()
                .1,
            before.windows[1].1
        );
        assert!(layout.swap_windows(&1, &2));
        assert_eq!(layout.rectangles_with_tabs(1000, 800, 8, 16, 24), before);
        layout.insert_tab(4, Some(&2));
        let before = format!("{:?}", layout.root);
        assert!(!layout.swap_windows(&1, &2));
        assert!(!layout.swap_windows(&1, &99));
        assert!(!layout.swap_windows(&1, &1));
        assert_eq!(format!("{:?}", layout.root), before);
    }

    #[test]
    fn exhaustive_view_seams_map_to_real_splits_and_resize_reversibly() {
        for root in small_trees(1, 4) {
            let layout = Layout { root: Some(root) };
            for mask in 0u8..16 {
                let selection: Vec<_> = (1..=4)
                    .filter(|window| mask & (1 << (window - 1)) != 0)
                    .collect();
                let scene = layout.rectangles_with_tabs_in_view(&selection, 101, 79, 3, 7, 11);
                for seam in &scene.seams {
                    assert!(matches!(layout.root.as_ref().unwrap().at(&seam.path),
                        Some(Node::Split { ratio, direction, .. }) if *ratio == seam.ratio && *direction == seam.direction));
                    assert!(seam.rect.x >= seam.bounds.x && seam.rect.y >= seam.bounds.y);
                    assert!(seam.rect.x + seam.rect.width <= seam.bounds.x + seam.bounds.width);
                    assert!(seam.rect.y + seam.rect.height <= seam.bounds.y + seam.bounds.height);
                    let mut changed = layout.clone();
                    assert!(changed.set_split_ratio(&seam.path, 5500));
                    let updated =
                        changed.rectangles_with_tabs_in_view(&selection, 101, 79, 3, 7, 11);
                    assert_eq!(
                        updated
                            .seams
                            .iter()
                            .filter(|entry| entry.path == seam.path)
                            .map(|entry| entry.ratio)
                            .collect::<Vec<_>>(),
                        [5500]
                    );
                    assert!(changed.set_split_ratio(&seam.path, 5000));
                    assert_eq!(
                        changed.rectangles_with_tabs_in_view(&selection, 101, 79, 3, 7, 11),
                        scene
                    );
                }
                for (target, _) in &scene.windows {
                    for (minus, plus) in [
                        (FocusDirection::Left, FocusDirection::Right),
                        (FocusDirection::Up, FocusDirection::Down),
                    ] {
                        let mut changed = layout.clone();
                        let resized = changed.resize_in_view(target, &selection, minus, 5);
                        assert_eq!(changed.resize_in_view(target, &selection, plus, 5), resized);
                        assert_eq!(
                            changed.rectangles_with_tabs_in_view(&selection, 101, 79, 3, 7, 11),
                            scene
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn dropping_a_panel_back_into_its_existing_side_preserves_its_size() {
        let mut layout = Layout::default();
        layout.insert(1, None, SplitDirection::Right);
        layout.insert(2, Some(&1), SplitDirection::Right);
        assert!(layout.set_split_ratio(&[], 7300));
        let before = layout.rectangles_with_tabs(1000, 800, 8, 16, 24);
        assert!(!layout.move_window(&1, &2, DropPlacement::Left));
        assert!(!layout.move_window(&2, &1, DropPlacement::Right));
        assert!(!layout.dock_window(&1, &[], DropPlacement::Left));
        assert!(!layout.dock_window(&2, &[], DropPlacement::Right));
        assert_eq!(layout.rectangles_with_tabs(1000, 800, 8, 16, 24), before);
        layout.insert(3, Some(&2), SplitDirection::Right);
        assert!(layout.set_split_ratio(&[1], 3700));
        let before = layout.rectangles_with_tabs(1000, 800, 8, 16, 24);
        assert!(!layout.move_window(&2, &3, DropPlacement::Left));
        assert!(!layout.dock_window(&2, &[2, 3], DropPlacement::Left));
        assert_eq!(layout.rectangles_with_tabs(1000, 800, 8, 16, 24), before);
        // A target inside a larger sibling group is a genuine reparent, not a no-op.
        assert!(layout.move_window(&1, &2, DropPlacement::Left));
        assert_ne!(layout.rectangles_with_tabs(1000, 800, 8, 16, 24), before);
        let mut tabs = Layout::default();
        tabs.insert_tab(1, None);
        tabs.insert_tab(2, Some(&1));
        tabs.insert_tab(3, Some(&1));
        assert!(tabs.dock_tab_at(&[2], &[], DropPlacement::Left));
        assert_eq!(tabs.windows().len(), 3);
    }

    #[test]
    fn pointer_resize_precision_is_finer_than_whole_percent_steps() {
        let mut layout = Layout::default();
        layout.insert(1, None, SplitDirection::Right);
        layout.insert(2, Some(&1), SplitDirection::Right);
        let mut previous = layout.rectangles(1920, 1080, 0)[0].1.width;
        for ratio in (5010..=5100).step_by(10) {
            assert!(layout.set_split_ratio(&[], ratio));
            let width = layout.rectangles(1920, 1080, 0)[0].1.width;
            assert!((1..=2).contains(&(width - previous)));
            previous = width;
        }
        assert!(!layout.set_split_ratio(&[99], 6000));
        assert!(!layout.set_split_ratio(&[0], 6000));
        assert!(layout.set_split_ratio(&[], i32::MAX));
        assert_eq!(
            layout.rectangles_with_tabs(1920, 1080, 0, 0, 24).seams[0].ratio,
            9500
        );
        assert!(!layout.set_split_ratio(&[], 10_000));
    }

    #[test]
    fn proportions_resize_nearest_axis_boundary_and_survive_removal() {
        let mut layout = nested_layout();
        assert!(layout.resize(&2, FocusDirection::Down, 10));
        let rectangles = layout.rectangles(1000, 1000, 0);
        assert_eq!(rectangles[1].1.height, 600);
        assert!(layout.resize(&2, FocusDirection::Left, 15));
        let rectangles = layout.rectangles(1000, 1000, 0);
        assert_eq!(rectangles[0].1.width, 350);
        assert_eq!(rectangles[1].1.width, 650);
        assert!(layout.resize(&2, FocusDirection::Up, 5));
        assert_eq!(layout.rectangles(1000, 1000, 0)[1].1.height, 550);
        assert!(layout.resize(&2, FocusDirection::Down, 5));
        assert!(!layout.resize(&99, FocusDirection::Down, 5));
        layout.remove(&3);
        let rectangles = layout.rectangles(2000, 1000, 0);
        assert_eq!(rectangles[0].1.width, 700);
        assert!(layout.resize(&2, FocusDirection::Left, i32::MAX));
        assert_eq!(layout.rectangles(1000, 1000, 0)[0].1.width, 50);
        assert!(layout.resize(&2, FocusDirection::Left, i32::MIN));
        assert_eq!(layout.rectangles(1000, 1000, 0)[0].1.width, 950);
        layout.insert_tab(4, Some(&2));
        assert!(!layout.resize(&2, FocusDirection::Left, 5));
    }

    #[test]
    fn graphical_tabs_are_bounded_and_do_not_overlap_content_on_tiny_outputs() {
        let mut layout = nested_layout();
        layout.insert_tab(4, Some(&2));
        layout.insert(5, Some(&4), SplitDirection::Right);
        layout.insert_tab(6, Some(&5));
        layout.resize(&1, FocusDirection::Right, 45);
        for width in 0..40 {
            for height in 0..40 {
                let scene = layout.rectangles_with_tabs(width, height, 1000, 1000, 1000);
                let all: Vec<_> = scene
                    .windows
                    .iter()
                    .map(|(_, rect)| rect)
                    .chain(scene.tab_bars.iter().map(|bar| &bar.rect))
                    .collect();
                for rect in &all {
                    assert!(rect.x >= 0 && rect.y >= 0 && rect.width >= 0 && rect.height >= 0);
                    assert!(rect.x + rect.width <= width && rect.y + rect.height <= height);
                }
                for (index, a) in all.iter().enumerate() {
                    for b in &all[index + 1..] {
                        assert!(
                            a.width == 0
                                || a.height == 0
                                || b.width == 0
                                || b.height == 0
                                || a.x + a.width <= b.x
                                || b.x + b.width <= a.x
                                || a.y + a.height <= b.y
                                || b.y + b.height <= a.y
                        );
                    }
                }
                for bar in scene.tab_bars {
                    assert_eq!(
                        bar.tabs.iter().map(|tab| tab.rect.width).sum::<i32>(),
                        bar.rect.width
                    );
                    assert_eq!(bar.tabs.iter().filter(|tab| tab.active).count(), 1);
                    for tab in bar.tabs {
                        assert_eq!(
                            layout
                                .root
                                .as_ref()
                                .unwrap()
                                .at(&tab.path)
                                .unwrap()
                                .first_visible(),
                            &tab.representative
                        );
                    }
                }
            }
        }
        assert!(
            layout
                .rectangles_with_tabs(-1, -1, -1, -1, -1)
                .tab_bars
                .iter()
                .all(|bar| bar.rect.width == 0 && bar.rect.height == 0)
        );
    }

    #[test]
    fn repeated_moves_preserve_every_leaf_once() {
        let mut layout = nested_layout();
        layout.insert_tab(4, Some(&2));
        layout.insert(5, Some(&4), SplitDirection::Below);
        for placement in [
            DropPlacement::Tab,
            DropPlacement::Left,
            DropPlacement::Right,
            DropPlacement::Above,
            DropPlacement::Below,
        ] {
            for source in 1..=5 {
                for target in 1..=5 {
                    layout.move_window(&source, &target, placement);
                    let mut windows = layout.windows();
                    windows.sort_unstable();
                    assert_eq!(windows, [1, 2, 3, 4, 5]);
                    layout.move_tab(&source, &target, placement);
                    let mut windows = layout.windows();
                    windows.sort_unstable();
                    assert_eq!(windows, [1, 2, 3, 4, 5]);
                }
            }
        }
    }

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
