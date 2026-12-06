//! Hierarchical views change the camera's scope without editing the layout tree.
use crate::Compositor;
use fractal_core::{FrameTarget, Rect};
use smithay::{desktop::Window, utils::Serial};

/// Window handles stay here; the worker receives a per-call identity table.
pub(crate) struct ViewNavigation<T>(fractal_core::desktop::navigation::ViewNavigation<T>);

impl<T> Default for ViewNavigation<T> {
    fn default() -> Self {
        Self(Default::default())
    }
}

impl<T: Clone + PartialEq> ViewNavigation<T> {
    fn run(
        &mut self,
        build: impl FnOnce(&mut dyn FnMut(&T) -> u64) -> fractal_core::desktop::navigation::Command,
    ) -> bool {
        let mut values = Vec::<T>::new();
        let mut identify = |value: &T| {
            if let Some(index) = values.iter().position(|existing| existing == value) {
                return index as u64;
            }
            values.push(value.clone());
            (values.len() - 1) as u64
        };
        let state = self.0.map(&mut identify);
        let command = build(&mut identify);
        let (state, changed) = crate::policy::behavior::query(fractal_core::desktop::Navigation {
            state,
            command,
            identities: values.len(),
        });
        self.0 = state.map(|id| values[*id as usize].clone());
        changed
    }
    pub(crate) fn current(&self) -> &[T] {
        self.0.current()
    }
    fn set(&mut self, selection: Vec<T>) -> bool {
        self.run(|id| {
            fractal_core::desktop::navigation::Command::Set(selection.iter().map(id).collect())
        })
    }
    fn back(&mut self) -> bool {
        self.run(|_| fractal_core::desktop::navigation::Command::Back)
    }
    fn forward(&mut self) -> bool {
        self.run(|_| fractal_core::desktop::navigation::Command::Forward)
    }
    fn overview(
        &mut self,
        enabled: Option<bool>,
        resolve: impl FnOnce(&[T]) -> Option<Vec<T>>,
    ) -> bool {
        let resolved = if self.current().is_empty() && enabled != Some(true) {
            self.0.overview_return().and_then(resolve)
        } else {
            None
        };
        self.run(|id| fractal_core::desktop::navigation::Command::Overview {
            enabled,
            resolved: resolved.map(|s| s.iter().map(id).collect()),
        })
    }
    fn toggle_overview(&mut self, resolve: impl FnOnce(&[T]) -> Option<Vec<T>>) -> bool {
        self.overview(None, resolve)
    }
    fn set_overview(
        &mut self,
        enabled: bool,
        resolve: impl FnOnce(&[T]) -> Option<Vec<T>>,
    ) -> bool {
        self.overview(Some(enabled), resolve)
    }
    fn toggle_frame(
        &mut self,
        target: T,
        return_path: Vec<Vec<T>>,
        exists: impl Fn(&[T]) -> bool,
        fallback: Vec<T>,
    ) -> bool {
        let valid_frames: Vec<_> = self
            .0
            .maximize_ancestors()
            .iter()
            .filter(|selection| exists(selection))
            .cloned()
            .collect();
        self.run(|id| fractal_core::desktop::navigation::Command::Frame {
            target: id(&target),
            return_path: return_path
                .iter()
                .map(|s| s.iter().map(&mut *id).collect())
                .collect(),
            valid_frames: valid_frames
                .iter()
                .map(|s| s.iter().map(&mut *id).collect())
                .collect(),
            fallback: fallback.iter().map(id).collect(),
        })
    }
    pub(crate) fn retain(&mut self, windows: &[T]) {
        self.run(|id| {
            fractal_core::desktop::navigation::Command::Retain(windows.iter().map(id).collect())
        });
    }
    pub(crate) fn include_new_window(&mut self, window: T) {
        self.run(|id| fractal_core::desktop::navigation::Command::Include(id(&window)));
    }
    pub(crate) fn reveal(&mut self, selection: Vec<T>) {
        self.run(|id| {
            fractal_core::desktop::navigation::Command::Reveal(selection.iter().map(id).collect())
        });
    }
    fn restore(&mut self, selection: Vec<T>) {
        self.run(|id| {
            fractal_core::desktop::navigation::Command::Restore(selection.iter().map(id).collect())
        });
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

    /// Directional overview gestures are idempotent, unlike the keyboard toggle.
    pub(crate) fn set_overview(&mut self, overview: bool, serial: Serial) {
        let layout = &self.layout;
        if self
            .navigation
            .set_overview(overview, |selection| layout.frame_selection(selection))
        {
            self.refresh_view(serial);
        }
    }

    /// Search the world geometry so a zoomed view can reach off-screen neighbors.
    pub(crate) fn swipe_focus(&mut self, direction: fractal_core::FocusDirection, serial: Serial) {
        let windows = self.layout.windows();
        let id = |window: &Window| {
            windows
                .iter()
                .position(|candidate| candidate == window)
                .map(|index| index as u64)
        };
        let rectangles = self
            .world_scene(&self.layout)
            .windows
            .into_iter()
            .filter_map(|(window, rect)| Some((id(&window)?, rect)))
            .collect();
        let (target, selection) =
            crate::policy::behavior::query(fractal_core::desktop::FocusNavigation {
                target: self.focused_window().as_ref().and_then(id),
                selection: self.navigation.current().iter().filter_map(id).collect(),
                rectangles,
                direction,
            });
        if let Some(selection) = selection {
            self.apply_view(
                selection
                    .into_iter()
                    .map(|id| windows[id as usize].clone())
                    .collect(),
                serial,
            );
        }
        if let Some(target) = target {
            self.focus_window(Some(&windows[target as usize]), serial);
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
            let selection = self
                .layout
                .frame_selection(self.navigation.current())
                .unwrap_or_default();
            self.navigation.restore(selection);
            self.refresh_view(serial);
        }
    }

    pub(crate) fn view_forward(&mut self, serial: Serial) {
        if self.navigation.forward() {
            let selection = self
                .layout
                .frame_selection(self.navigation.current())
                .unwrap_or_default();
            self.navigation.restore(selection);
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
        assert!(navigation.current().is_empty());
    }

    #[test]
    fn closing_panels_prunes_history_and_empty_view_returns_to_root() {
        let mut navigation = ViewNavigation::default();
        navigation.set(vec![1, 2]);
        navigation.set(vec![2]);
        navigation.retain(&[1, 3]);
        assert!(navigation.current().is_empty());
        assert!(navigation.back());
        assert_eq!(navigation.current(), [1]);
        assert!(navigation.forward());
        assert!(navigation.current().is_empty());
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
    fn directional_overview_repeats_preserve_the_return_view() {
        let mut navigation = ViewNavigation::default();
        navigation.set(vec![1, 2]);
        assert!(!navigation.set_overview(false, |_| unreachable!()));
        assert!(navigation.set_overview(true, |_| unreachable!()));
        assert!(!navigation.set_overview(true, |_| unreachable!()));
        assert!(navigation.current().is_empty());
        assert!(navigation.set_overview(false, |previous| Some(previous.to_vec())));
        assert_eq!(navigation.current(), [1, 2]);
        assert!(!navigation.set_overview(false, |_| unreachable!()));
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
