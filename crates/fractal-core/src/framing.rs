use serde::{Deserialize, Serialize};

use super::{Layout, LayoutScene, Node, Rect, union_rects};

/// A spatial camera destination, identified by its windows rather than a tree path.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct FrameTarget<T> {
    pub windows: Vec<T>,
    pub rect: Rect,
}

impl<T> FrameTarget<T> {
    /// Compare size and centre in the coordinate system shared by both rectangles.
    pub fn fit_score(&self, region: Rect) -> f64 {
        if self.rect.width <= 0 || self.rect.height <= 0 || region.width <= 0 || region.height <= 0
        {
            return f64::INFINITY;
        }
        let width = f64::from(region.width);
        let height = f64::from(region.height);
        let size = (f64::from(self.rect.width) / width).ln().abs()
            + (f64::from(self.rect.height) / height).ln().abs();
        let dx = (f64::from(self.rect.x) + f64::from(self.rect.width) / 2.0
            - f64::from(region.x)
            - width / 2.0)
            / width;
        let dy = (f64::from(self.rect.y) + f64::from(self.rect.height) / 2.0
            - f64::from(region.y)
            - height / 2.0)
            / height;
        size + dx.hypot(dy) * 2.5
    }
}

fn window_sets<T: Clone + PartialEq>(node: &Node<T>, sets: &mut Vec<Vec<T>>) {
    let mut windows = Vec::new();
    node.collect_windows(&mut windows);
    if !sets.contains(&windows) {
        sets.push(windows);
    }
    match node {
        Node::Window(_) => {}
        Node::Tabs { children, .. } => {
            for child in children {
                window_sets(child, sets);
            }
        }
        Node::Split { direction, .. } => {
            let children = node.aligned(*direction);
            for start in 0..children.len() {
                for end in start + 2..=children.len() {
                    if start == 0 && end == children.len() {
                        continue;
                    }
                    let mut windows = Vec::new();
                    for (child, _, _) in &children[start..end] {
                        child.collect_windows(&mut windows);
                    }
                    if !sets.contains(&windows) {
                        sets.push(windows);
                    }
                }
            }
            for (child, _, _) in children {
                window_sets(&child, sets);
            }
        }
    }
}

fn same_members<T: PartialEq>(a: &[T], b: &[T]) -> bool {
    a.len() == b.len() && a.iter().all(|window| b.contains(window))
}

impl<T: Clone + PartialEq> Layout<T> {
    /// Activate requested branches while preserving a selected branch already in view.
    pub fn reveal_frame(&mut self, selection: &[T]) {
        fn reveal<T: Clone + PartialEq>(node: &mut Node<T>, selection: &[T]) {
            match node {
                Node::Window(_) => {}
                Node::Split { first, second, .. } => {
                    reveal(first, selection);
                    reveal(second, selection);
                }
                Node::Tabs { children, active } => {
                    if !selection
                        .iter()
                        .any(|window| children[*active].contains(window))
                        && let Some(index) = children
                            .iter()
                            .position(|child| selection.iter().any(|window| child.contains(window)))
                    {
                        *active = index;
                    }
                    reveal(&mut children[*active], selection);
                }
            }
        }
        if !selection.is_empty()
            && let Some(root) = &mut self.root
        {
            reveal(root, selection);
        }
    }

    fn frame_window_sets(&self) -> Vec<Vec<T>> {
        let mut sets = Vec::new();
        if let Some(root) = &self.root {
            window_sets(root, &mut sets);
        }
        sets
    }

    /// Enumerate nodes and contiguous aligned sibling ranges in an arranged scene.
    pub fn frame_targets_from_scene(&self, scene: &LayoutScene<T>) -> Vec<FrameTarget<T>> {
        self.frame_window_sets()
            .into_iter()
            .filter_map(|windows| {
                let mut rects: Vec<_> = scene
                    .windows
                    .iter()
                    .filter(|(window, _)| windows.contains(window))
                    .map(|(_, rect)| *rect)
                    .collect();
                for bar in &scene.tab_bars {
                    let Some((_, path)) = bar.tabs.first().and_then(|tab| tab.path.split_last())
                    else {
                        continue;
                    };
                    let members = self.windows_at(path);
                    if !members.is_empty() && members.iter().all(|window| windows.contains(window))
                    {
                        rects.push(bar.bounds);
                    }
                }
                let rect = union_rects(&rects)?;
                (rect.width > 0 && rect.height > 0).then_some(FrameTarget { windows, rect })
            })
            .collect()
    }

    /// Resolve surviving identities to the smallest enclosing spatial destination.
    pub fn frame_selection(&self, selection: &[T]) -> Option<Vec<T>> {
        if selection.is_empty() {
            return Some(Vec::new());
        }
        let all = self.windows();
        let surviving: Vec<_> = selection
            .iter()
            .filter(|window| all.contains(window))
            .collect();
        if surviving.is_empty() {
            return None;
        }
        let windows = self
            .frame_window_sets()
            .into_iter()
            .filter(|members| surviving.iter().all(|window| members.contains(window)))
            .min_by_key(Vec::len)?;
        Some(if same_members(&windows, &all) {
            Vec::new()
        } else {
            windows
        })
    }

    /// Whether this exact destination still exists after a structural edit.
    pub fn frame_exists(&self, selection: &[T]) -> bool {
        selection.is_empty()
            || self
                .frame_window_sets()
                .iter()
                .any(|members| same_members(members, selection))
    }

    /// Save successive enclosing regions so maximize can restore a surviving level.
    pub fn frame_ancestors(&self, selection: &[T]) -> Vec<Vec<T>> {
        if selection.is_empty() {
            return vec![Vec::new()];
        }
        let Some(root) = &self.root else {
            return vec![Vec::new()];
        };
        let path = root.region_path(selection);
        let mut regions = Vec::new();
        root.regions(&mut Vec::new(), &mut regions);
        regions.retain(|region| path.starts_with(region));
        regions.sort_by_key(|region| std::cmp::Reverse(region.len()));
        let mut ancestors = vec![selection.to_vec()];
        for region in regions {
            if region.is_empty() {
                continue;
            }
            let mut members = Vec::new();
            root.at(&region).unwrap().collect_windows(&mut members);
            if !ancestors
                .iter()
                .any(|existing| same_members(existing, &members))
            {
                ancestors.push(members);
            }
        }
        ancestors.push(Vec::new());
        ancestors
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SplitDirection;

    fn row() -> Layout<u8> {
        let mut layout = Layout::default();
        for id in 1_u8..=4 {
            layout.insert(id, id.checked_sub(1).as_ref(), SplitDirection::Right);
        }
        layout.set_split_weights(&[], &[1.0, 1.0, 1.0, 1.0]);
        layout
    }

    #[test]
    fn spatial_targets_include_contiguous_ranges_and_skip_disjoint_sets() {
        let layout = row();
        let scene = layout.rectangles_with_tabs(1000, 800, 0, 0, 0);
        let targets = layout.frame_targets_from_scene(&scene);
        assert!(targets.iter().any(|target| target.windows == [2, 3]
            && target.rect
                == Rect {
                    x: 250,
                    y: 0,
                    width: 500,
                    height: 800
                }));
        assert!(!targets.iter().any(|target| target.windows == [1, 3]));
        assert_eq!(layout.frame_selection(&[1, 3]), Some(vec![1, 2, 3]));
        assert_eq!(layout.frame_selection(&[1, 4]), Some(vec![]));
    }

    #[test]
    fn best_fit_tolerates_noise_and_does_not_require_contained_centres() {
        let layout = row();
        let targets =
            layout.frame_targets_from_scene(&layout.rectangles_with_tabs(1000, 800, 0, 0, 0));
        let pick = |rect| {
            targets
                .iter()
                .min_by(|a, b| a.fit_score(rect).total_cmp(&b.fit_score(rect)))
                .unwrap()
                .windows
                .clone()
        };
        assert_eq!(
            pick(Rect {
                x: 255,
                y: 5,
                width: 490,
                height: 790
            }),
            [2, 3]
        );
        assert_eq!(
            pick(Rect {
                x: 250,
                y: 0,
                width: 100,
                height: 800
            }),
            [2]
        );
    }

    #[test]
    fn saved_frames_follow_survivors_but_exact_frames_disappear() {
        let mut layout = row();
        assert!(layout.frame_exists(&[2, 3]));
        layout.remove(&3);
        assert!(!layout.frame_exists(&[2, 3]));
        assert_eq!(layout.frame_selection(&[2, 3]), Some(vec![2]));
        layout.remove(&2);
        assert_eq!(layout.frame_selection(&[2, 3]), None);
    }

    #[test]
    fn ranges_include_whole_tab_groups_and_their_headers() {
        let mut layout = row();
        layout.insert_tab(5, Some(&1));
        layout.select_tab(&1);
        let targets =
            layout.frame_targets_from_scene(&layout.rectangles_with_tabs(1000, 800, 0, 0, 28));
        let group = targets
            .iter()
            .find(|target| target.windows == [1, 5])
            .unwrap();
        assert_eq!(
            group.rect,
            Rect {
                x: 0,
                y: 0,
                width: 250,
                height: 800
            }
        );
        let range = targets
            .iter()
            .find(|target| target.windows == [1, 5, 2])
            .unwrap();
        assert_eq!(
            range.rect,
            Rect {
                x: 0,
                y: 0,
                width: 500,
                height: 800
            }
        );
        assert!(!targets.iter().any(|target| target.windows == [5]));
    }

    #[test]
    fn ancestor_snapshots_keep_original_members_when_a_group_disappears() {
        let mut layout = Layout::default();
        layout.insert(1, None, SplitDirection::Right);
        layout.insert(2, Some(&1), SplitDirection::Below);
        layout.insert(3, Some(&2), SplitDirection::Right);
        let ancestors = layout.frame_ancestors(&[2, 3]);
        assert_eq!(ancestors.first().unwrap(), &[2, 3]);
        layout.remove(&3);
        let restored = ancestors
            .into_iter()
            .find(|selection| layout.frame_exists(selection))
            .unwrap();
        assert!(restored.is_empty());
    }

    #[test]
    fn restoring_hidden_frames_activates_only_required_tab_branches() {
        let mut layout = row();
        layout.insert_tab(5, Some(&1));
        layout.select_tab(&1);
        layout.reveal_frame(&[5]);
        assert!(
            layout
                .rectangles_with_tabs(1000, 800, 0, 0, 28)
                .windows
                .iter()
                .any(|(id, _)| *id == 5)
        );
        layout.reveal_frame(&[1, 5]);
        assert!(
            layout
                .rectangles_with_tabs(1000, 800, 0, 0, 28)
                .windows
                .iter()
                .any(|(id, _)| *id == 5)
        );
        layout.reveal_frame(&[2]);
        assert!(
            layout
                .rectangles_with_tabs(1000, 800, 0, 0, 28)
                .windows
                .iter()
                .any(|(id, _)| *id == 5)
        );
    }
}
