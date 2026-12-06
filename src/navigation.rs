//! Hierarchical views change the camera's scope without editing the layout tree.
use crate::Compositor;
use fractal_core::{FrameTarget, Rect};
use smithay::{desktop::Window, utils::Serial};

/// Window identities survive tree normalization and drag-and-drop path changes.
/// An empty selection means the complete layout, including future windows.
pub(crate) struct ViewNavigation<T> {
    current: Vec<T>,
    back: Vec<Vec<T>>,
    forward: Vec<Vec<T>>,
    overview_return: Option<Vec<T>>,
    maximize: Option<(T, Vec<Vec<T>>)>,
}

impl<T> Default for ViewNavigation<T> {
    fn default() -> Self {
        Self {
            current: Vec::new(),
            back: Vec::new(),
            forward: Vec::new(),
            overview_return: None,
            maximize: None,
        }
    }
}

impl<T: Clone + PartialEq> ViewNavigation<T> {
    pub(crate) fn current(&self) -> &[T] {
        &self.current
    }

    fn push(history: &mut Vec<Vec<T>>, selection: Vec<T>) {
        const HISTORY_LIMIT: usize = 64;
        if history.len() == HISTORY_LIMIT {
            history.remove(0);
        }
        history.push(selection);
    }

    fn set(&mut self, selection: Vec<T>) -> bool {
        if self.current == selection {
            return false;
        }
        self.overview_return = None;
        self.maximize = None;
        Self::push(
            &mut self.back,
            std::mem::replace(&mut self.current, selection),
        );
        self.forward.clear();
        true
    }

    fn back(&mut self) -> bool {
        self.overview_return = None;
        self.maximize = None;
        while let Some(selection) = self.back.pop() {
            if selection != self.current {
                Self::push(
                    &mut self.forward,
                    std::mem::replace(&mut self.current, selection),
                );
                return true;
            }
        }
        false
    }

    fn forward(&mut self) -> bool {
        self.overview_return = None;
        self.maximize = None;
        while let Some(selection) = self.forward.pop() {
            if selection != self.current {
                Self::push(
                    &mut self.back,
                    std::mem::replace(&mut self.current, selection),
                );
                return true;
            }
        }
        false
    }

    fn toggle_overview(&mut self, resolve: impl FnOnce(&[T]) -> Option<Vec<T>>) -> bool {
        if self.current.is_empty() {
            let Some(previous) = self.overview_return.take() else {
                return false;
            };
            return resolve(&previous).is_some_and(|selection| self.set(selection));
        }
        let previous = self.current.clone();
        let changed = self.set(Vec::new());
        self.overview_return = Some(previous);
        changed
    }

    fn toggle_frame(
        &mut self,
        target: T,
        return_path: Vec<Vec<T>>,
        exists: impl Fn(&[T]) -> bool,
        fallback: Vec<T>,
    ) -> bool {
        if self.current.as_slice() == std::slice::from_ref(&target) {
            let destination = self
                .maximize
                .take()
                .filter(|(window, _)| window == &target)
                .and_then(|(_, ancestors)| {
                    ancestors.into_iter().find(|selection| {
                        selection.as_slice() != std::slice::from_ref(&target) && exists(selection)
                    })
                })
                .unwrap_or(fallback);
            return self.set(destination);
        }
        let changed = self.set(vec![target.clone()]);
        self.maximize = Some((target, return_path));
        changed
    }

    pub(crate) fn retain(&mut self, windows: &[T]) {
        self.current.retain(|window| windows.contains(window));
        for selection in self.back.iter_mut().chain(&mut self.forward) {
            selection.retain(|window| windows.contains(window));
        }
    }

    pub(crate) fn include_new_window(&mut self, window: T) {
        if !self.current.is_empty() && !self.current.contains(&window) {
            self.current.push(window);
        }
    }

    /// Follow tab changes without adding a camera-history entry.
    pub(crate) fn reveal(&mut self, selection: Vec<T>) {
        self.overview_return = None;
        self.maximize = None;
        self.current = selection;
    }
}

impl Compositor {
    pub(crate) fn view_selection(&self) -> &[Window] {
        self.navigation.current()
    }

    fn apply_view(&mut self, selection: Vec<Window>, serial: Serial) {
        if self.navigation.set(selection) || self.fullscreen_window.is_some() {
            self.refresh_view(serial);
        }
    }

    fn refresh_view(&mut self, serial: Serial) {
        self.cancel_layout_drag();
        self.cancel_region_selection();
        self.cancel_seam_drag();
        if self.fullscreen_window.is_some() {
            self.set_fullscreen(None);
        }
        self.layout.reveal_frame(self.navigation.current());
        self.arrange();
        let focused = self
            .focused_window()
            .filter(|window| self.space.element_location(window).is_some())
            .or_else(|| {
                self.target_decoration_scene()
                    .windows
                    .into_iter()
                    .find(|tile| self.space.element_location(&tile.window).is_some())
                    .map(|tile| tile.window)
            });
        self.focus_window(focused.as_ref(), serial);
        tracing::debug!(panels = self.navigation.current().len(), "View changed");
    }

    /// Keyboard navigation always follows keyboard focus, even with a stationary
    /// pointer over a different panel. Pointer gestures have their own target.
    pub(crate) fn zoom_in(&mut self, serial: Serial) {
        if let Some(target) = self.focused_window() {
            self.zoom_in_toward(&target, serial);
        }
    }

    pub(crate) fn zoom_in_at_pointer(&mut self, serial: Serial) {
        let pointer_target = self.seat.get_pointer().and_then(|pointer| {
            let position = pointer.current_location();
            self.decoration_scene()
                .windows
                .into_iter()
                .find(|tile| crate::decorations::contains(tile.outer, position))
                .map(|tile| tile.window)
        });
        if let Some(target) = pointer_target {
            self.zoom_in_toward(&target, serial);
        }
    }

    fn zoom_in_toward(&mut self, target: &Window, serial: Serial) {
        if let Some(selection) = self
            .layout
            .zoom_in_windows(self.navigation.current(), target)
        {
            self.apply_view(selection, serial);
        }
    }

    pub(crate) fn zoom_out(&mut self, serial: Serial) {
        if let Some(selection) = self.layout.zoom_out_windows(self.navigation.current()) {
            self.apply_view(selection, serial);
        } else if self.fullscreen_window.is_some() {
            self.refresh_view(serial);
        }
    }

    pub(crate) fn zoom_reset(&mut self, serial: Serial) {
        let layout = &self.layout;
        if self
            .navigation
            .toggle_overview(|selection| layout.frame_selection(selection))
            || self.fullscreen_window.is_some()
        {
            self.refresh_view(serial);
        }
    }

    pub(crate) fn frame_focused(&mut self, serial: Serial) {
        if let Some(window) = self.focused_window() {
            let return_path = self.layout.frame_ancestors(self.navigation.current());
            let fallback = self
                .layout
                .zoom_out_windows(std::slice::from_ref(&window))
                .unwrap_or_default();
            let layout = &self.layout;
            if self.navigation.toggle_frame(
                window,
                return_path,
                |selection| layout.frame_exists(selection),
                fallback,
            ) || self.fullscreen_window.is_some()
            {
                self.refresh_view(serial);
            }
        }
    }

    pub(crate) fn view_back(&mut self, serial: Serial) {
        if self.navigation.back() {
            self.navigation.current = self
                .layout
                .frame_selection(self.navigation.current())
                .unwrap_or_default();
            self.refresh_view(serial);
        }
    }

    pub(crate) fn view_forward(&mut self, serial: Serial) {
        if self.navigation.forward() {
            self.navigation.current = self
                .layout
                .frame_selection(self.navigation.current())
                .unwrap_or_default();
            self.refresh_view(serial);
        }
    }

    pub(crate) fn frame_region_target(&self, region: Rect) -> Option<FrameTarget<Window>> {
        let bounds = self
            .space
            .outputs()
            .next()
            .and_then(|output| self.space.output_geometry(output))?;
        let region = clip_region(
            region,
            Rect {
                x: bounds.loc.x,
                y: bounds.loc.y,
                width: bounds.size.w,
                height: bounds.size.h,
            },
        )?;
        self.frame_targets_on_screen()
            .into_iter()
            .min_by(|a, b| a.fit_score(region).total_cmp(&b.fit_score(region)))
    }

    pub(crate) fn frame_region(&mut self, region: Rect, serial: Serial) {
        if let Some(target) = self.frame_region_target(region)
            && let Some(selection) = self.layout.frame_selection(&target.windows)
        {
            self.apply_view(selection, serial);
        }
    }
}

fn clip_region(region: Rect, bounds: Rect) -> Option<Rect> {
    let x = i64::from(region.x).max(i64::from(bounds.x));
    let y = i64::from(region.y).max(i64::from(bounds.y));
    let right = (i64::from(region.x) + i64::from(region.width))
        .min(i64::from(bounds.x) + i64::from(bounds.width));
    let bottom = (i64::from(region.y) + i64::from(region.height))
        .min(i64::from(bounds.y) + i64::from(bounds.height));
    (right > x && bottom > y).then_some(Rect {
        x: x as i32,
        y: y as i32,
        width: (right - x) as i32,
        height: (bottom - y) as i32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_branches_and_ignores_duplicate_views() {
        let mut navigation = ViewNavigation::default();
        assert!(navigation.set(vec![1, 2]));
        assert!(!navigation.set(vec![1, 2]));
        assert!(navigation.set(vec![2]));
        assert!(navigation.back());
        assert_eq!(navigation.current(), [1, 2]);
        assert!(navigation.forward());
        assert_eq!(navigation.current(), [2]);
        assert!(navigation.back());
        assert!(navigation.set(vec![1]));
        assert!(!navigation.forward());
        assert!(navigation.back());
        assert!(navigation.back());
        assert_eq!(navigation.current(), []);
    }

    #[test]
    fn closing_panels_prunes_history_and_empty_view_returns_to_root() {
        let mut navigation = ViewNavigation::default();
        navigation.set(vec![1, 2]);
        navigation.set(vec![2]);
        navigation.retain(&[1, 3]);
        assert_eq!(navigation.current(), []);
        assert!(navigation.back());
        assert_eq!(navigation.current(), [1]);
        assert!(navigation.forward());
        assert_eq!(navigation.current(), []);
    }

    #[test]
    fn new_windows_and_tab_changes_preserve_navigation_history() {
        let mut navigation = ViewNavigation::default();
        navigation.include_new_window(1);
        assert!(navigation.current().is_empty());
        navigation.set(vec![1]);
        navigation.include_new_window(2);
        navigation.reveal(vec![1, 2, 3]);
        assert_eq!(navigation.current(), [1, 2, 3]);
        assert!(navigation.back());
        assert!(navigation.current().is_empty());
    }

    #[test]
    fn overview_restores_previous_framing_and_follows_survivors() {
        let mut navigation = ViewNavigation::default();
        navigation.set(vec![1, 2]);
        assert!(navigation.toggle_overview(|_| unreachable!()));
        assert!(navigation.current().is_empty());
        assert!(navigation.toggle_overview(|selection| {
            assert_eq!(selection, [1, 2]);
            Some(vec![1])
        }));
        assert_eq!(navigation.current(), [1]);
        assert!(navigation.toggle_overview(|_| unreachable!()));
        assert!(!navigation.toggle_overview(|_| None));
        assert!(navigation.current().is_empty());
    }

    #[test]
    fn maximize_restores_exact_origin_or_nearest_surviving_ancestor() {
        let mut navigation = ViewNavigation::default();
        navigation.set(vec![1, 2]);
        assert!(navigation.toggle_frame(1, vec![vec![1, 2], vec![]], |_| true, vec![]));
        assert_eq!(navigation.current(), [1]);
        assert!(navigation.toggle_frame(1, vec![], |_| true, vec![]));
        assert_eq!(navigation.current(), [1, 2]);
        assert!(navigation.toggle_frame(1, vec![vec![1, 2], vec![]], |_| true, vec![]));
        assert!(navigation.toggle_frame(1, vec![], |selection| selection.is_empty(), vec![9]));
        assert!(navigation.current().is_empty());
    }

    #[test]
    fn region_clips_to_output_without_overflow() {
        assert_eq!(
            clip_region(
                Rect {
                    x: -100,
                    y: 0,
                    width: 600,
                    height: 300
                },
                Rect {
                    x: 0,
                    y: 0,
                    width: 1000,
                    height: 500
                }
            ),
            Some(Rect {
                x: 0,
                y: 0,
                width: 500,
                height: 300
            })
        );
        assert!(
            clip_region(
                Rect {
                    x: -100,
                    y: 0,
                    width: 50,
                    height: 50
                },
                Rect {
                    x: 0,
                    y: 0,
                    width: 1000,
                    height: 500
                }
            )
            .is_none()
        );
        assert_eq!(
            clip_region(
                Rect {
                    x: i32::MAX - 10,
                    y: 0,
                    width: 10,
                    height: 10
                },
                Rect {
                    x: i32::MAX - 10,
                    y: 0,
                    width: 10,
                    height: 10
                }
            ),
            Some(Rect {
                x: i32::MAX - 10,
                y: 0,
                width: 10,
                height: 10
            })
        );
    }
}
