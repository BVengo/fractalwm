//! Hierarchical views change the camera's scope without editing the layout tree.
use crate::Compositor;
use fractal_core::Rect;
use smithay::{desktop::Window, utils::Serial};

/// Window identities survive tree normalization and drag-and-drop path changes.
/// An empty selection means the complete layout, including future windows.
pub(crate) struct ViewNavigation<T> {
    current: Vec<T>,
    back: Vec<Vec<T>>,
    forward: Vec<Vec<T>>,
}

impl<T> Default for ViewNavigation<T> {
    fn default() -> Self {
        Self {
            current: Vec::new(),
            back: Vec::new(),
            forward: Vec::new(),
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
        Self::push(
            &mut self.back,
            std::mem::replace(&mut self.current, selection),
        );
        self.forward.clear();
        true
    }

    fn back(&mut self) -> bool {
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
        // A restored view may refer to a previously inactive tab. Match the
        // source tree's active branches to the panels this view will display so
        // resize and move operations see the same visibility as the renderer.
        for tile in self.decoration_scene().windows {
            self.layout.select_tab(&tile.window);
        }
        self.arrange();
        let focused = self
            .focused_window()
            .filter(|window| self.space.element_location(window).is_some())
            .or_else(|| {
                self.decoration_scene()
                    .windows
                    .into_iter()
                    .next()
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
        self.apply_view(Vec::new(), serial);
    }

    pub(crate) fn frame_focused(&mut self, serial: Serial) {
        if let Some(window) = self.focused_window() {
            self.apply_view(vec![window], serial);
        }
    }

    pub(crate) fn view_back(&mut self, serial: Serial) {
        if self.navigation.back() {
            self.refresh_view(serial);
        }
    }

    pub(crate) fn view_forward(&mut self, serial: Serial) {
        if self.navigation.forward() {
            self.refresh_view(serial);
        }
    }

    /// Select panels by their centers so a tiny overlap cannot capture a neighbour.
    pub(crate) fn frame_region(&mut self, region: Rect, serial: Serial) {
        let selection: Vec<_> = self
            .decoration_scene()
            .windows
            .into_iter()
            .filter(|tile| center_in_region(tile.outer, region))
            .map(|tile| tile.window)
            .collect();
        if !selection.is_empty() {
            self.apply_view(selection, serial);
        }
    }
}

fn center_in_region(tile: Rect, region: Rect) -> bool {
    let cx = i64::from(tile.x) * 2 + i64::from(tile.width);
    let cy = i64::from(tile.y) * 2 + i64::from(tile.height);
    region.width > 0
        && region.height > 0
        && cx >= i64::from(region.x) * 2
        && cy >= i64::from(region.y) * 2
        && cx <= (i64::from(region.x) + i64::from(region.width)) * 2
        && cy <= (i64::from(region.y) + i64::from(region.height)) * 2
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
    fn selection_captures_centers_without_overflow() {
        let tile = Rect {
            x: 100,
            y: 100,
            width: 100,
            height: 100,
        };
        assert!(!center_in_region(
            tile,
            Rect {
                x: 0,
                y: 0,
                width: 110,
                height: 110
            }
        ));
        assert!(center_in_region(
            tile,
            Rect {
                x: 140,
                y: 140,
                width: 20,
                height: 20
            }
        ));
        assert!(center_in_region(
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
        ));
    }
}
