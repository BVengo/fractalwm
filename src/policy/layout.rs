//! Compositor-side layout facade. Window handles never cross the process boundary.
use super::mapping::{WindowResult, map_scene};
use fractal_core::{
    DropPlacement, FocusDirection, FrameTarget, LayoutMetrics, LayoutScene, Rect, SplitDirection,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::cell::RefCell;

#[derive(Clone, Debug)]
pub struct Layout<T> {
    inner: fractal_core::Layout<u64>,
    values: RefCell<Vec<Option<T>>>,
}
impl<T> Default for Layout<T> {
    fn default() -> Self {
        Self {
            inner: Default::default(),
            values: Default::default(),
        }
    }
}
// Mirror the core API so compositor interactions and their tests use the same facade.
#[allow(dead_code)]
impl<T: Clone + PartialEq> Layout<T> {
    fn id(&self, value: &T) -> u64 {
        let mut values = self.values.borrow_mut();
        if let Some(i) = values.iter().position(|v| v.as_ref() == Some(value)) {
            return i as u64;
        }
        if let Some(i) = values.iter().position(Option::is_none) {
            values[i] = Some(value.clone());
            return i as u64;
        }
        values.push(Some(value.clone()));
        (values.len() - 1) as u64
    }
    fn tidy(&self) {
        let ids = self.inner.windows();
        for (id, value) in self.values.borrow_mut().iter_mut().enumerate() {
            if !ids.contains(&(id as u64)) {
                *value = None;
            }
        }
    }
    fn run<R: DeserializeOwned + WindowResult<T>>(
        &self,
        method: &str,
        arguments: Vec<Value>,
        builtin: impl FnOnce(&mut fractal_core::Layout<u64>) -> R,
    ) -> (fractal_core::Layout<u64>, R::Output) {
        let mut fallback = self.inner.clone();
        let result = builtin(&mut fallback);
        if let Some(response) =
            super::runtime::evaluate(&self.inner, method, arguments, &fallback, |result| {
                serde_json::from_value::<R>(result.clone())
                    .ok()?
                    .translate(&self.values.borrow())
                    .ok()
            })
        {
            response
        } else {
            let result = result
                .translate(&self.values.borrow())
                .expect("built-in policy returned valid window identities");
            (fallback, result)
        }
    }
    pub fn focus_neighbor(
        &self,
        target: Option<&T>,
        rectangles: &[(T, Rect)],
        direction: FocusDirection,
    ) -> Option<T> {
        let target = target.map(|value| self.id(value));
        let rectangles: Vec<_> = rectangles
            .iter()
            .map(|(window, rect)| (self.id(window), *rect))
            .collect();
        let (_, result) = self.run::<Option<u64>>(
            "focus_neighbor",
            vec![json!(target), json!(rectangles), json!(direction)],
            |_| direction.neighbor(target.as_ref(), &rectangles),
        );
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn insert(&mut self, window: T, target: Option<&T>, direction: SplitDirection) {
        let window = self.id(&window);
        let target = target.map(|value| self.id(value));
        let (layout, result) = self.run::<()>(
            "insert",
            vec![json!(window), json!(target), json!(direction)],
            |layout| layout.insert(window, target.as_ref(), direction),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn insert_tab(&mut self, window: T, target: Option<&T>) {
        let window = self.id(&window);
        let target = target.map(|value| self.id(value));
        let (layout, result) =
            self.run::<()>("insert_tab", vec![json!(window), json!(target)], |layout| {
                layout.insert_tab(window, target.as_ref())
            });
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn cycle_tab(&mut self, target: &T, backwards: bool) -> Option<T> {
        let target = self.id(target);
        let (layout, result) = self.run::<Option<u64>>(
            "cycle_tab",
            vec![json!(target), json!(backwards)],
            |layout| layout.cycle_tab(&target, backwards),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn select_tab(&mut self, target: &T) -> Option<T> {
        let target = self.id(target);
        let (layout, result) =
            self.run::<Option<u64>>("select_tab", vec![json!(target)], |layout| {
                layout.select_tab(&target)
            });
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn select_tab_at(&mut self, path: &[usize]) -> Option<T> {
        let (layout, result) =
            self.run::<Option<u64>>("select_tab_at", vec![json!(path)], |layout| {
                layout.select_tab_at(path)
            });
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn move_window(&mut self, source: &T, target: &T, placement: DropPlacement) -> bool {
        let source = self.id(source);
        let target = self.id(target);
        let (layout, result) = self.run::<bool>(
            "move_window",
            vec![json!(source), json!(target), json!(placement)],
            |layout| layout.move_window(&source, &target, placement),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn move_tab(&mut self, source: &T, target: &T, placement: DropPlacement) -> bool {
        let source = self.id(source);
        let target = self.id(target);
        let (layout, result) = self.run::<bool>(
            "move_tab",
            vec![json!(source), json!(target), json!(placement)],
            |layout| layout.move_tab(&source, &target, placement),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn reorder_tab_at(
        &mut self,
        source_path: &[usize],
        target_path: &[usize],
        before: bool,
    ) -> bool {
        let (layout, result) = self.run::<bool>(
            "reorder_tab_at",
            vec![json!(source_path), json!(target_path), json!(before)],
            |layout| layout.reorder_tab_at(source_path, target_path, before),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn move_tab_at(&mut self, path: &[usize], target: &T, placement: DropPlacement) -> bool {
        let target = self.id(target);
        let (layout, result) = self.run::<bool>(
            "move_tab_at",
            vec![json!(path), json!(target), json!(placement)],
            |layout| layout.move_tab_at(path, &target, placement),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn move_window_to_tab_group(&mut self, source: &T, group_path: &[usize]) -> bool {
        let source = self.id(source);
        let (layout, result) = self.run::<bool>(
            "move_window_to_tab_group",
            vec![json!(source), json!(group_path)],
            |layout| layout.move_window_to_tab_group(&source, group_path),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn move_tab_to_tab_group(&mut self, source_path: &[usize], group_path: &[usize]) -> bool {
        let (layout, result) = self.run::<bool>(
            "move_tab_to_tab_group",
            vec![json!(source_path), json!(group_path)],
            |layout| layout.move_tab_to_tab_group(source_path, group_path),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn move_window_to_tab_group_at(
        &mut self,
        source: &T,
        group: &[usize],
        index: usize,
    ) -> bool {
        let source = self.id(source);
        let (layout, result) = self.run::<bool>(
            "move_window_to_tab_group_at",
            vec![json!(source), json!(group), json!(index)],
            |layout| layout.move_window_to_tab_group_at(&source, group, index),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn move_tab_to_tab_group_at(
        &mut self,
        source: &[usize],
        group: &[usize],
        index: usize,
    ) -> bool {
        let (layout, result) = self.run::<bool>(
            "move_tab_to_tab_group_at",
            vec![json!(source), json!(group), json!(index)],
            |layout| layout.move_tab_to_tab_group_at(source, group, index),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn tab_group_path(&self, source: &T) -> Option<Vec<usize>> {
        let source = self.id(source);
        let (layout, result) =
            self.run::<Option<Vec<usize>>>("tab_group_path", vec![json!(source)], |layout| {
                layout.tab_group_path(&source)
            });
        let _ = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn detach_window(&mut self, source: &T, placement: DropPlacement) -> bool {
        let source = self.id(source);
        let (layout, result) = self.run::<bool>(
            "detach_window",
            vec![json!(source), json!(placement)],
            |layout| layout.detach_window(&source, placement),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn detach_tab_at(&mut self, path: &[usize], placement: DropPlacement) -> bool {
        let (layout, result) = self.run::<bool>(
            "detach_tab_at",
            vec![json!(path), json!(placement)],
            |layout| layout.detach_tab_at(path, placement),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn resize(&mut self, target: &T, direction: FocusDirection, delta: i32) -> bool {
        let target = self.id(target);
        let (layout, result) = self.run::<bool>(
            "resize",
            vec![json!(target), json!(direction), json!(delta)],
            |layout| layout.resize(&target, direction, delta),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn resize_in_view(
        &mut self,
        target: &T,
        selection: &[T],
        direction: FocusDirection,
        delta: i32,
    ) -> bool {
        let target = self.id(target);
        let selection = selection
            .iter()
            .map(|value| self.id(value))
            .collect::<Vec<_>>();
        let (layout, result) = self.run::<bool>(
            "resize_in_view",
            vec![
                json!(target),
                json!(selection),
                json!(direction),
                json!(delta),
            ],
            |layout| layout.resize_in_view(&target, &selection, direction, delta),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn reorder_window_in_view(
        &mut self,
        source: &T,
        direction: FocusDirection,
        selection: &[T],
    ) -> bool {
        let source = self.id(source);
        let selection = selection
            .iter()
            .map(|value| self.id(value))
            .collect::<Vec<_>>();
        let (layout, result) = self.run::<bool>(
            "reorder_window_in_view",
            vec![json!(source), json!(direction), json!(selection)],
            |layout| layout.reorder_window_in_view(&source, direction, &selection),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn set_split_ratio(&mut self, path: &[usize], value: i32) -> bool {
        let (layout, result) = self.run::<bool>(
            "set_split_ratio",
            vec![json!(path), json!(value)],
            |layout| layout.set_split_ratio(path, value),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn split_weights(&self, path: &[usize]) -> Option<Vec<f64>> {
        let (layout, result) =
            self.run::<Option<Vec<f64>>>("split_weights", vec![json!(path)], |layout| {
                layout.split_weights(path)
            });
        let _ = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn set_split_weights(&mut self, path: &[usize], weights: &[f64]) -> bool {
        let (layout, result) = self.run::<bool>(
            "set_split_weights",
            vec![json!(path), json!(weights)],
            |layout| layout.set_split_weights(path, weights),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn set_seam_position(&mut self, path: &[usize], boundary: usize, position: i32) -> bool {
        let (layout, result) = self.run::<bool>(
            "set_seam_position",
            vec![json!(path), json!(boundary), json!(position)],
            |layout| layout.set_seam_position(path, boundary, position),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn set_seam_position_in_view(
        &mut self,
        path: &[usize],
        boundary: usize,
        selection: &[T],
        position: i32,
    ) -> bool {
        let selection = selection
            .iter()
            .map(|value| self.id(value))
            .collect::<Vec<_>>();
        let (layout, result) = self.run::<bool>(
            "set_seam_position_in_view",
            vec![
                json!(path),
                json!(boundary),
                json!(selection),
                json!(position),
            ],
            |layout| layout.set_seam_position_in_view(path, boundary, &selection, position),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn move_window_to_seam(&mut self, source: &T, group: &[usize], boundary: usize) -> bool {
        let source = self.id(source);
        let (layout, result) = self.run::<bool>(
            "move_window_to_seam",
            vec![json!(source), json!(group), json!(boundary)],
            |layout| layout.move_window_to_seam(&source, group, boundary),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn move_tab_to_seam(&mut self, source: &[usize], group: &[usize], boundary: usize) -> bool {
        let (layout, result) = self.run::<bool>(
            "move_tab_to_seam",
            vec![json!(source), json!(group), json!(boundary)],
            |layout| layout.move_tab_to_seam(source, group, boundary),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn windows_at(&self, path: &[usize]) -> Vec<T> {
        let (layout, result) = self.run::<Vec<u64>>("windows_at", vec![json!(path)], |layout| {
            layout.windows_at(path)
        });
        let _ = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn rectangles_with_tabs(
        &self,
        width: i32,
        height: i32,
        margin: i32,
        gap: i32,
        tab_height: i32,
    ) -> LayoutScene<T> {
        let (layout, result) = self.run::<LayoutScene<u64>>(
            "rectangles_with_tabs",
            vec![
                json!(width),
                json!(height),
                json!(margin),
                json!(gap),
                json!(tab_height),
            ],
            |layout| layout.rectangles_with_tabs(width, height, margin, gap, tab_height),
        );
        let _ = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn rectangles_with_minimums(
        &self,
        metrics: LayoutMetrics,
        minimums: &[(T, (i32, i32))],
    ) -> LayoutScene<T> {
        let minimums = minimums
            .iter()
            .map(|(w, size)| (self.id(w), *size))
            .collect::<Vec<_>>();
        let (layout, result) = self.run::<LayoutScene<u64>>(
            "rectangles_with_minimums",
            vec![json!(metrics), json!(minimums)],
            |layout| layout.rectangles_with_minimums(metrics, &minimums),
        );
        let _ = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn rectangles_with_tabs_in_view(
        &self,
        selection: &[T],
        width: i32,
        height: i32,
        margin: i32,
        gap: i32,
        tab_height: i32,
    ) -> LayoutScene<T> {
        let selection = selection
            .iter()
            .map(|value| self.id(value))
            .collect::<Vec<_>>();
        let (layout, result) = self.run::<LayoutScene<u64>>(
            "rectangles_with_tabs_in_view",
            vec![
                json!(selection),
                json!(width),
                json!(height),
                json!(margin),
                json!(gap),
                json!(tab_height),
            ],
            |layout| {
                layout.rectangles_with_tabs_in_view(
                    &selection, width, height, margin, gap, tab_height,
                )
            },
        );
        let _ = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn rectangles_with_minimums_in_view(
        &self,
        selection: &[T],
        metrics: LayoutMetrics,
        minimums: &[(T, (i32, i32))],
    ) -> LayoutScene<T> {
        let selection = selection
            .iter()
            .map(|value| self.id(value))
            .collect::<Vec<_>>();
        let minimums = minimums
            .iter()
            .map(|(w, size)| (self.id(w), *size))
            .collect::<Vec<_>>();
        let (layout, result) = self.run::<LayoutScene<u64>>(
            "rectangles_with_minimums_in_view",
            vec![json!(selection), json!(metrics), json!(minimums)],
            |layout| layout.rectangles_with_minimums_in_view(&selection, metrics, &minimums),
        );
        let _ = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn zoom_in_windows(&self, selection: &[T], target: &T) -> Option<Vec<T>> {
        let selection = selection
            .iter()
            .map(|value| self.id(value))
            .collect::<Vec<_>>();
        let target = self.id(target);
        let (layout, result) = self.run::<Option<Vec<u64>>>(
            "zoom_in_windows",
            vec![json!(selection), json!(target)],
            |layout| layout.zoom_in_windows(&selection, &target),
        );
        let _ = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn zoom_out_windows(&self, selection: &[T]) -> Option<Vec<T>> {
        let selection = selection
            .iter()
            .map(|value| self.id(value))
            .collect::<Vec<_>>();
        let (layout, result) =
            self.run::<Option<Vec<u64>>>("zoom_out_windows", vec![json!(selection)], |layout| {
                layout.zoom_out_windows(&selection)
            });
        let _ = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn dock_window(&mut self, source: &T, selection: &[T], placement: DropPlacement) -> bool {
        let source = self.id(source);
        let selection = selection
            .iter()
            .map(|value| self.id(value))
            .collect::<Vec<_>>();
        let (layout, result) = self.run::<bool>(
            "dock_window",
            vec![json!(source), json!(selection), json!(placement)],
            |layout| layout.dock_window(&source, &selection, placement),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn dock_tab_at(
        &mut self,
        path: &[usize],
        selection: &[T],
        placement: DropPlacement,
    ) -> bool {
        let selection = selection
            .iter()
            .map(|value| self.id(value))
            .collect::<Vec<_>>();
        let (layout, result) = self.run::<bool>(
            "dock_tab_at",
            vec![json!(path), json!(selection), json!(placement)],
            |layout| layout.dock_tab_at(path, &selection, placement),
        );
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn remove(&mut self, window: &T) {
        let window = self.id(window);
        let (layout, result) = self.run::<()>("remove", vec![json!(window)], |layout| {
            layout.remove(&window)
        });
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn windows(&self) -> Vec<T> {
        let (layout, result) = self.run::<Vec<u64>>("windows", vec![], |layout| layout.windows());
        let _ = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn neighbor(
        &self,
        target: Option<&T>,
        direction: FocusDirection,
        width: i32,
        height: i32,
        margin: i32,
    ) -> Option<T> {
        let target = target.map(|value| self.id(value));
        let (layout, result) = self.run::<Option<u64>>(
            "neighbor",
            vec![
                json!(target),
                json!(direction),
                json!(width),
                json!(height),
                json!(margin),
            ],
            |layout| layout.neighbor(target.as_ref(), direction, width, height, margin),
        );
        let _ = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn neighbor_with_gap(
        &self,
        target: Option<&T>,
        direction: FocusDirection,
        width: i32,
        height: i32,
        margin: i32,
        gap: i32,
    ) -> Option<T> {
        let target = target.map(|value| self.id(value));
        let (layout, result) = self.run::<Option<u64>>(
            "neighbor_with_gap",
            vec![
                json!(target),
                json!(direction),
                json!(width),
                json!(height),
                json!(margin),
                json!(gap),
            ],
            |layout| {
                layout.neighbor_with_gap(target.as_ref(), direction, width, height, margin, gap)
            },
        );
        let _ = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn rectangles(&self, width: i32, height: i32, margin: i32) -> Vec<(T, Rect)> {
        let (layout, result) = self.run::<Vec<(u64, Rect)>>(
            "rectangles",
            vec![json!(width), json!(height), json!(margin)],
            |layout| layout.rectangles(width, height, margin),
        );
        let _ = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn rectangles_with_gap(
        &self,
        width: i32,
        height: i32,
        margin: i32,
        gap: i32,
    ) -> Vec<(T, Rect)> {
        let (layout, result) = self.run::<Vec<(u64, Rect)>>(
            "rectangles_with_gap",
            vec![json!(width), json!(height), json!(margin), json!(gap)],
            |layout| layout.rectangles_with_gap(width, height, margin, gap),
        );
        let _ = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn reveal_frame(&mut self, selection: &[T]) {
        let selection = selection
            .iter()
            .map(|value| self.id(value))
            .collect::<Vec<_>>();
        let (layout, result) = self.run::<()>("reveal_frame", vec![json!(selection)], |layout| {
            layout.reveal_frame(&selection)
        });
        self.inner = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn frame_targets_from_scene(&self, scene: &LayoutScene<T>) -> Vec<FrameTarget<T>> {
        let scene = map_scene(scene, &mut |value| self.id(value));
        let (layout, result) = self.run::<Vec<FrameTarget<u64>>>(
            "frame_targets_from_scene",
            vec![json!(scene)],
            |layout| layout.frame_targets_from_scene(&scene),
        );
        let _ = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn frame_selection(&self, selection: &[T]) -> Option<Vec<T>> {
        let selection = selection
            .iter()
            .map(|value| self.id(value))
            .collect::<Vec<_>>();
        let (layout, result) =
            self.run::<Option<Vec<u64>>>("frame_selection", vec![json!(selection)], |layout| {
                layout.frame_selection(&selection)
            });
        let _ = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn frame_exists(&self, selection: &[T]) -> bool {
        let selection = selection
            .iter()
            .map(|value| self.id(value))
            .collect::<Vec<_>>();
        let (layout, result) = self.run::<bool>("frame_exists", vec![json!(selection)], |layout| {
            layout.frame_exists(&selection)
        });
        let _ = layout;
        self.tidy();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn frame_ancestors(&self, selection: &[T]) -> Vec<Vec<T>> {
        let selection = selection
            .iter()
            .map(|value| self.id(value))
            .collect::<Vec<_>>();
        let (layout, result) =
            self.run::<Vec<Vec<u64>>>("frame_ancestors", vec![json!(selection)], |layout| {
                layout.frame_ancestors(&selection)
            });
        let _ = layout;
        self.tidy();
        result
    }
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
        let selection = selection
            .iter()
            .map(|value| self.id(value))
            .collect::<Vec<_>>();
        let minimums = minimums
            .iter()
            .map(|(w, size)| (self.id(w), *size))
            .collect::<Vec<_>>();
        let (layout, result) = self.run::<bool>(
            "push_seam_in_view",
            vec![
                json!(path),
                json!(boundary),
                json!(selection),
                json!(position),
                json!(metrics),
                json!(minimums),
            ],
            |layout| {
                layout.push_seam_in_view(path, boundary, &selection, position, metrics, &minimums)
            },
        );
        self.inner = layout;
        self.tidy();
        result
    }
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
        let selection = selection
            .iter()
            .map(|value| self.id(value))
            .collect::<Vec<_>>();
        let minimums = minimums
            .iter()
            .map(|(w, size)| (self.id(w), *size))
            .collect::<Vec<_>>();
        let (layout, result) = self.run::<bool>(
            "push_seam_to_in_view",
            vec![
                json!(path),
                json!(boundary),
                json!(selection),
                json!(position),
                json!(metrics),
                json!(minimums),
            ],
            |layout| {
                layout
                    .push_seam_to_in_view(path, boundary, &selection, position, metrics, &minimums)
            },
        );
        self.inner = layout;
        self.tidy();
        result
    }
}
