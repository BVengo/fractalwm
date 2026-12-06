use serde::{Deserialize, Serialize};

use super::{Layout, LayoutScene, Node, Rect, SplitDirection, union_rects};

/// Pixel dimensions and spacing used to arrange a layout.
#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
pub struct LayoutMetrics {
    pub width: i32,
    pub height: i32,
    pub margin: i32,
    pub gap: i32,
    pub tab_height: i32,
}

impl<T: Clone + PartialEq> Node<T> {
    pub(super) fn minimum_size_with(
        &self,
        minimums: &[(T, (i32, i32))],
        tab_height: i32,
    ) -> (i32, i32) {
        match self {
            Self::Window(window) => minimums
                .iter()
                .find(|(id, _)| id == window)
                .map(|(_, size)| (size.0.max(1), size.1.max(1)))
                .unwrap_or((80, 28)),
            Self::Tabs { children, active } => {
                let (w, h) = children[*active].minimum_size_with(minimums, tab_height);
                (w, h.saturating_add(tab_height.max(0)))
            }
            Self::Split {
                direction,
                first,
                second,
                ..
            } => {
                let (aw, ah) = first.minimum_size_with(minimums, tab_height);
                let (bw, bh) = second.minimum_size_with(minimums, tab_height);
                match direction {
                    SplitDirection::Right => (aw.saturating_add(bw), ah.max(bh)),
                    SplitDirection::Below => (aw.max(bw), ah.saturating_add(bh)),
                }
            }
        }
    }
}

struct Group<T> {
    members: Vec<T>,
    children: Vec<Vec<T>>,
    ids: Vec<usize>,
    padding: Vec<f64>,
}

struct Constraints<T> {
    positions: Vec<f64>,
    edges: Vec<(usize, usize, f64)>,
    groups: Vec<Group<T>>,
}

impl<T: Clone + PartialEq> Constraints<T> {
    fn position(&mut self, at: f64) -> usize {
        let index = self.positions.len();
        self.positions.push(at);
        index
    }

    fn walk(
        &mut self,
        node: &Node<T>,
        path: &[usize],
        ends: [usize; 2],
        axis: SplitDirection,
        scene: &LayoutScene<T>,
        minimums: &[(T, (i32, i32))],
    ) {
        let [a, b] = ends;
        let Some(bounds) = node_bounds(node, path, scene) else {
            return;
        };
        match node {
            Node::Window(window) => {
                let requested = minimums
                    .iter()
                    .find(|(id, _)| id == window)
                    .map(|(_, size)| {
                        if axis == SplitDirection::Right {
                            size.0
                        } else {
                            size.1
                        }
                    })
                    .unwrap_or(if axis == SplitDirection::Right {
                        80
                    } else {
                        28
                    })
                    .max(1);
                let extent = length(bounds, axis);
                let padding = start(bounds, axis) - self.positions[a] + self.positions[b]
                    - start(bounds, axis)
                    - extent;
                self.edges
                    .push((a, b, f64::from(requested).min(extent) + padding));
            }
            Node::Tabs { children, active } => {
                let mut child_path = path.to_vec();
                child_path.push(*active);
                self.walk(&children[*active], &child_path, ends, axis, scene, minimums);
            }
            Node::Split {
                direction,
                first,
                second,
                ..
            } if *direction != axis => {
                let mut child_path = path.to_vec();
                child_path.push(0);
                self.walk(first, &child_path, ends, axis, scene, minimums);
                *child_path.last_mut().unwrap() = 1;
                self.walk(second, &child_path, ends, axis, scene, minimums);
            }
            Node::Split { .. } => {
                let aligned = node.aligned(axis);
                let children: Vec<_> = aligned
                    .iter()
                    .filter_map(|(child, _, relative)| {
                        let child_path: Vec<_> = path.iter().chain(relative).copied().collect();
                        node_bounds(child, &child_path, scene)
                            .map(|bounds| (child, child_path, bounds))
                    })
                    .collect();
                if children.len() < 2 {
                    return;
                }
                let mut ids = vec![a];
                for pair in children.windows(2) {
                    let at =
                        (start(pair[0].2, axis) + length(pair[0].2, axis) + start(pair[1].2, axis))
                            / 2.0;
                    ids.push(self.position(at));
                }
                ids.push(b);
                let mut members = Vec::new();
                node.collect_windows(&mut members);
                let mut child_members = Vec::new();
                let mut padding = Vec::new();
                for (i, (child, child_path, bounds)) in children.iter().enumerate() {
                    let mut windows = Vec::new();
                    child.collect_windows(&mut windows);
                    child_members.push(windows);
                    padding.push(
                        (self.positions[ids[i + 1]] - self.positions[ids[i]])
                            - length(*bounds, axis),
                    );
                    self.walk(
                        child,
                        child_path,
                        [ids[i], ids[i + 1]],
                        axis,
                        scene,
                        minimums,
                    );
                }
                self.groups.push(Group {
                    members,
                    children: child_members,
                    ids,
                    padding,
                });
            }
        }
    }
}

fn start(rect: Rect, axis: SplitDirection) -> f64 {
    f64::from(if axis == SplitDirection::Right {
        rect.x
    } else {
        rect.y
    })
}
fn length(rect: Rect, axis: SplitDirection) -> f64 {
    f64::from(if axis == SplitDirection::Right {
        rect.width
    } else {
        rect.height
    })
}
fn node_bounds<T: Clone + PartialEq>(
    node: &Node<T>,
    path: &[usize],
    scene: &LayoutScene<T>,
) -> Option<Rect> {
    let mut rects: Vec<_> = scene
        .windows
        .iter()
        .filter(|(id, _)| node.visible_contains(id))
        .map(|(_, r)| *r)
        .collect();
    rects.extend(
        scene
            .tab_bars
            .iter()
            .filter(|bar| {
                bar.tabs.first().is_some_and(|tab| {
                    tab.path
                        .split_last()
                        .is_some_and(|(_, parent)| parent.starts_with(path))
                })
            })
            .map(|bar| bar.bounds),
    );
    union_rects(&rects)
}

impl<T: Clone + PartialEq> Layout<T> {
    /// Move a visible divider, pushing surrounding dividers only when a minimum requires it.
    /// Positions use basis points of the displayed group's panel span.
    #[allow(clippy::too_many_arguments)]
    pub fn push_seam_in_view(
        &mut self,
        path: &[usize],
        boundary: usize,
        selection: &[T],
        position: i32,
        metrics: LayoutMetrics,
        minimums: &[(T, (i32, i32))],
    ) -> bool {
        self.push_seam(
            path,
            boundary,
            selection,
            Some(position),
            None,
            metrics,
            minimums,
        )
    }

    /// Place a divider at an absolute layout coordinate, retaining previous pushes.
    #[allow(clippy::too_many_arguments)]
    pub fn push_seam_to_in_view(
        &mut self,
        path: &[usize],
        boundary: usize,
        selection: &[T],
        position: f64,
        metrics: LayoutMetrics,
        minimums: &[(T, (i32, i32))],
    ) -> bool {
        self.push_seam(
            path,
            boundary,
            selection,
            None,
            Some(position),
            metrics,
            minimums,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn push_seam(
        &mut self,
        path: &[usize],
        boundary: usize,
        selection: &[T],
        fraction: Option<i32>,
        position: Option<f64>,
        metrics: LayoutMetrics,
        minimums: &[(T, (i32, i32))],
    ) -> bool {
        let Some(root) = self.root.as_ref() else {
            return false;
        };
        let source_scene = self.rectangles_with_minimums_in_view(selection, metrics, minimums);
        let Some(seam) = source_scene
            .seams
            .iter()
            .find(|seam| seam.path == path && seam.boundary == boundary)
        else {
            return false;
        };
        let axis = seam.direction;
        let Some(source_group) = root.at(path) else {
            return false;
        };
        let source_children: Vec<_> = source_group
            .aligned(axis)
            .into_iter()
            .filter(|(node, _, _)| {
                selection.is_empty() || selection.iter().any(|id| node.contains(id))
            })
            .collect();
        let Some(left) = source_children.get(boundary).and_then(|(node, _, _)| {
            source_scene
                .windows
                .iter()
                .find(|(id, _)| node.contains(id))
                .map(|(id, _)| id.clone())
        }) else {
            return false;
        };
        let Some(right) = source_children.get(boundary + 1).and_then(|(node, _, _)| {
            source_scene
                .windows
                .iter()
                .find(|(id, _)| node.contains(id))
                .map(|(id, _)| id.clone())
        }) else {
            return false;
        };
        let filtered = if selection.is_empty() {
            root.clone()
        } else {
            let Some((view, _)) = root.filtered_view(selection) else {
                return false;
            };
            view
        };
        let view = Self {
            root: Some(filtered),
        };
        let scene = view.rectangles_with_minimums(metrics, minimums);
        let Some(bounds) = node_bounds(view.root.as_ref().unwrap(), &[], &scene) else {
            return false;
        };
        let mut graph = Constraints {
            positions: Vec::new(),
            edges: Vec::new(),
            groups: Vec::new(),
        };
        let first = graph.position(start(bounds, axis));
        let last = graph.position(start(bounds, axis) + length(bounds, axis));
        graph.walk(
            view.root.as_ref().unwrap(),
            &[],
            [first, last],
            axis,
            &scene,
            minimums,
        );
        let Some((group, index)) = graph.groups.iter().find_map(|group| {
            let index = group
                .children
                .iter()
                .position(|members| members.contains(&left))?;
            group
                .children
                .get(index + 1)
                .is_some_and(|members| members.contains(&right))
                .then_some((group, index))
        }) else {
            return false;
        };
        let handle = group.ids[index + 1];
        let initial = graph.positions[handle];
        let target = position.unwrap_or_else(|| {
            initial
                + (f64::from(fraction.unwrap()) - f64::from(seam.ratio)) * f64::from(seam.available)
                    / 10000.0
        });
        if !target.is_finite() || (target - initial).abs() < 1e-9 {
            return false;
        }
        let count = graph.positions.len();
        let mut incoming = vec![0; count];
        for &(_, b, _) in &graph.edges {
            incoming[b] += 1;
        }
        let mut order: Vec<_> = incoming
            .iter()
            .enumerate()
            .filter_map(|(id, degree)| (*degree == 0).then_some(id))
            .collect();
        let mut cursor = 0;
        while cursor < order.len() {
            let at = order[cursor];
            for &(_, b, _) in graph.edges.iter().filter(|(a, _, _)| *a == at) {
                incoming[b] -= 1;
                if incoming[b] == 0 {
                    order.push(b);
                }
            }
            cursor += 1;
        }
        let mut ahead = vec![f64::NEG_INFINITY; count];
        let mut behind = vec![f64::NEG_INFINITY; count];
        ahead[handle] = 0.0;
        behind[handle] = 0.0;
        for &at in &order {
            for &(_, b, distance) in graph.edges.iter().filter(|(a, _, _)| *a == at) {
                ahead[b] = ahead[b].max(ahead[at] + distance);
            }
        }
        for &at in order.iter().rev() {
            for &(a, _, distance) in graph.edges.iter().filter(|(_, b, _)| *b == at) {
                behind[a] = behind[a].max(behind[at] + distance);
            }
        }
        let low = initial.min(graph.positions[first] + behind[first]);
        let high = initial.max(graph.positions[last] - ahead[last]);
        let target = target.clamp(low, high);
        let mut moved = graph.positions.clone();
        for (id, value) in moved.iter_mut().enumerate() {
            if target > initial && ahead[id].is_finite() {
                *value = value.max(target + ahead[id]);
            } else if target < initial && behind[id].is_finite() {
                *value = value.min(target - behind[id]);
            }
        }
        moved[handle] = target;
        let mut changed = false;
        for group in &graph.groups {
            let weights: Vec<_> = group
                .ids
                .windows(2)
                .zip(&group.padding)
                .map(|(ids, padding)| (moved[ids[1]] - moved[ids[0]] - padding).max(1e-9))
                .collect();
            let before: Vec<_> = group
                .ids
                .windows(2)
                .zip(&group.padding)
                .map(|(ids, padding)| graph.positions[ids[1]] - graph.positions[ids[0]] - padding)
                .collect();
            let total: f64 = weights.iter().sum();
            let was: f64 = before.iter().sum();
            if weights
                .iter()
                .zip(&before)
                .all(|(a, b)| (a / total - b / was).abs() < 1e-10)
            {
                continue;
            }
            let root = self.root.as_ref().unwrap();
            let mut original_path = root.selection_path(&group.members);
            while !original_path.is_empty()
                && matches!(root.at(&original_path[..original_path.len()-1]), Some(Node::Split {direction,..}) if *direction == axis)
            {
                original_path.pop();
            }
            let Some(original) = root.at(&original_path) else {
                continue;
            };
            let children = original.aligned(axis);
            let mut next: Vec<_> = children.iter().map(|(_, weight, _)| *weight).collect();
            let indices: Vec<_> = group
                .children
                .iter()
                .filter_map(|members| {
                    children
                        .iter()
                        .position(|(child, _, _)| members.iter().any(|id| child.contains(id)))
                })
                .collect();
            if indices.len() != weights.len() {
                continue;
            }
            let retained: f64 = indices.iter().map(|&i| next[i]).sum();
            for (&i, weight) in indices.iter().zip(weights) {
                next[i] = retained * weight / total;
            }
            changed |= self.set_split_weights(&original_path, &next);
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const METRICS: LayoutMetrics = LayoutMetrics {
        width: 1000,
        height: 800,
        margin: 0,
        gap: 0,
        tab_height: 28,
    };

    fn row() -> Layout<u8> {
        let mut layout = Layout::default();
        layout.insert(1, None, SplitDirection::Right);
        layout.insert(2, Some(&1), SplitDirection::Right);
        layout.insert(3, Some(&2), SplitDirection::Right);
        layout.set_split_weights(&[], &[1.0, 1.0, 1.0]);
        layout
    }

    fn rect(layout: &Layout<u8>, id: u8) -> Rect {
        layout
            .rectangles_with_minimums(METRICS, &[])
            .windows
            .into_iter()
            .find(|(window, _)| *window == id)
            .unwrap()
            .1
    }

    #[test]
    fn extreme_minimums_keep_nested_cramped_layouts_inside_the_output() {
        let mut layout = row();
        layout.insert_tab(4, Some(&1));
        layout.insert(5, Some(&4), SplitDirection::Below);
        let minimums: Vec<_> = (1..=5).map(|id| (id, (i32::MAX, i32::MAX))).collect();
        for (width, height) in [(1000, 800), (1, 1), (0, 0)] {
            let scene = layout.rectangles_with_minimums(
                LayoutMetrics {
                    width,
                    height,
                    margin: 16,
                    gap: 16,
                    tab_height: 28,
                },
                &minimums,
            );
            assert_eq!(scene.windows.len(), 4);
            for (_, rect) in &scene.windows {
                assert!(rect.x >= 0 && rect.y >= 0 && rect.width >= 0 && rect.height >= 0);
                assert!(i64::from(rect.x) + i64::from(rect.width) <= i64::from(width));
                assert!(i64::from(rect.y) + i64::from(rect.height) <= i64::from(height));
            }
        }
    }

    #[test]
    fn divider_pushes_nearest_neighbors_and_stops_at_global_minimums() {
        let mut layout = row();
        assert!(layout.push_seam_in_view(&[], 0, &[], 9000, METRICS, &[]));
        assert_eq!(rect(&layout, 1).width, 840);
        assert_eq!(rect(&layout, 2).width, 80);
        assert_eq!(rect(&layout, 3).width, 80);
    }

    #[test]
    fn divider_leaves_distant_neighbors_still_until_they_are_needed() {
        let mut layout = row();
        assert!(layout.push_seam_in_view(&[], 0, &[], 5000, METRICS, &[]));
        assert!((rect(&layout, 1).width - 500).abs() <= 1);
        assert_eq!(rect(&layout, 3).x, 666);
        assert_eq!(rect(&layout, 3).width, 334);
    }

    #[test]
    fn inner_divider_pushes_parent_boundary_and_parallel_branch_constraints() {
        let mut layout = Layout::default();
        layout.insert(1, None, SplitDirection::Right);
        layout.insert(2, Some(&1), SplitDirection::Right);
        layout.insert(3, Some(&1), SplitDirection::Below);
        layout.insert(4, Some(&1), SplitDirection::Right);
        let scene = layout.rectangles_with_minimums(METRICS, &[]);
        let seam = scene.seams.iter().find(|seam| seam.path == [0, 0]).unwrap();
        let path = seam.path.clone();
        assert!(layout.push_seam_in_view(&path, 0, &[], 15000, METRICS, &[]));
        assert_eq!(rect(&layout, 1).width, 750);
        assert_eq!(rect(&layout, 4).width, 80);
        assert_eq!(rect(&layout, 2).x, 830);
        assert_eq!(rect(&layout, 3).width, 830);
        assert!(layout.push_seam_in_view(&path, 0, &[], -10000, METRICS, &[]));
        assert_eq!(rect(&layout, 1).width, 80);
        assert_eq!(rect(&layout, 3).width, 830);
    }

    #[test]
    fn framed_resize_preserves_hidden_shares() {
        let mut layout = row();
        let original = layout.split_weights(&[]).unwrap()[2];
        assert!(layout.push_seam_in_view(&[], 0, &[1, 2], 9000, METRICS, &[]));
        assert!((layout.split_weights(&[]).unwrap()[2] - original).abs() < 1e-12);
        let view = layout.rectangles_with_minimums_in_view(&[1, 2], METRICS, &[]);
        assert_eq!(view.windows[0].1.width, 900);
    }

    #[test]
    fn client_minimums_are_respected_and_cramped_layouts_stay_bounded() {
        let mut layout = row();
        layout.set_split_weights(&[], &[98.0, 1.0, 1.0]);
        let minimums = [(2, (200, 100)), (3, (120, 100))];
        let scene = layout.rectangles_with_minimums(METRICS, &minimums);
        assert_eq!(scene.windows[1].1.width, 200);
        assert_eq!(scene.windows[2].1.width, 120);
        let small = layout.rectangles_with_minimums(
            LayoutMetrics {
                width: 100,
                ..METRICS
            },
            &minimums,
        );
        assert_eq!(
            small
                .windows
                .iter()
                .map(|(_, rect)| rect.width)
                .sum::<i32>(),
            100
        );
        assert!(small.windows.iter().all(|(_, rect)| rect.width > 0));
    }

    #[test]
    fn resize_uses_visible_tab_descendants_when_other_tabs_are_filtered_out() {
        let mut layout = row();
        layout.insert_tab(4, Some(&1));
        layout.select_tab(&1);
        assert!(layout.push_seam_in_view(&[], 0, &[4, 2, 3], 5000, METRICS, &[]));
    }
    #[test]
    fn absolute_drag_keeps_pushed_neighbors_when_reversing() {
        let mut layout = row();
        assert!(layout.push_seam_to_in_view(&[], 0, &[], 800.0, METRICS, &[]));
        let third_start = rect(&layout, 3).x;
        assert!(layout.push_seam_to_in_view(&[], 0, &[], 500.0, METRICS, &[]));
        assert_eq!(rect(&layout, 1).width, 500);
        assert_eq!(rect(&layout, 3).x, third_start);
    }

    #[test]
    fn vertical_pushing_accounts_for_tab_headers_and_spacing() {
        let mut layout = Layout::default();
        layout.insert(1, None, SplitDirection::Below);
        layout.insert(2, Some(&1), SplitDirection::Below);
        layout.insert(3, Some(&2), SplitDirection::Below);
        layout.insert_tab(4, Some(&2));
        let metrics = LayoutMetrics {
            gap: 12,
            margin: 16,
            ..METRICS
        };
        let minimums = [(1, (80, 80)), (2, (80, 80)), (3, (80, 80)), (4, (80, 80))];
        assert!(layout.push_seam_to_in_view(&[], 0, &[], 1000.0, metrics, &minimums));
        let scene = layout.rectangles_with_minimums(metrics, &minimums);
        assert!(scene.windows.iter().all(|(_, r)| r.height >= 80));
        let bar = &scene.tab_bars[0];
        let active = scene.windows.iter().find(|(id, _)| *id == 4).unwrap().1;
        assert_eq!(active.y, bar.rect.y + 28);
        assert_eq!(
            scene.windows.iter().map(|(_, r)| r.height).sum::<i32>() + 28 + 24 + 32,
            800
        );
    }
}
