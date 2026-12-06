//! Persistent, data-only view history. Snapshots stay in the host between calls.
/// Window identities survive tree normalization and drag-and-drop path changes.
/// An empty selection means the complete layout, including future windows.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct ViewNavigation<T> {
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
    pub fn current(&self) -> &[T] {
        &self.current
    }

    pub fn push(history: &mut Vec<Vec<T>>, selection: Vec<T>) {
        const HISTORY_LIMIT: usize = 64;
        if history.len() == HISTORY_LIMIT {
            history.remove(0);
        }
        history.push(selection);
    }

    pub fn set(&mut self, selection: Vec<T>) -> bool {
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

    pub fn back(&mut self) -> bool {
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

    pub fn forward(&mut self) -> bool {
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

    pub fn toggle_overview(&mut self, resolve: impl FnOnce(&[T]) -> Option<Vec<T>>) -> bool {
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

    pub fn set_overview(
        &mut self,
        overview: bool,
        resolve: impl FnOnce(&[T]) -> Option<Vec<T>>,
    ) -> bool {
        overview != self.current.is_empty() && self.toggle_overview(resolve)
    }

    pub fn toggle_frame(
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

    pub fn retain(&mut self, windows: &[T]) {
        self.current.retain(|window| windows.contains(window));
        for selection in self.back.iter_mut().chain(&mut self.forward) {
            selection.retain(|window| windows.contains(window));
        }
    }

    pub fn include_new_window(&mut self, window: T) {
        if !self.current.is_empty() && !self.current.contains(&window) {
            self.current.push(window);
        }
    }

    /// Follow tab changes without adding a camera-history entry.
    pub fn reveal(&mut self, selection: Vec<T>) {
        self.overview_return = None;
        self.maximize = None;
        self.current = selection;
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub enum Command {
    Set(Vec<u64>),
    Back,
    Forward,
    Overview {
        enabled: Option<bool>,
        resolved: Option<Vec<u64>>,
    },
    Frame {
        target: u64,
        return_path: Vec<Vec<u64>>,
        valid_frames: Vec<Vec<u64>>,
        fallback: Vec<u64>,
    },
    Retain(Vec<u64>),
    Include(u64),
    Reveal(Vec<u64>),
    Restore(Vec<u64>),
}

impl<T: Clone + PartialEq> ViewNavigation<T> {
    pub fn map<U>(&self, mut map: impl FnMut(&T) -> U) -> ViewNavigation<U> {
        let current = self.current.iter().map(&mut map).collect();
        let back = self
            .back
            .iter()
            .map(|s| s.iter().map(&mut map).collect())
            .collect();
        let forward = self
            .forward
            .iter()
            .map(|s| s.iter().map(&mut map).collect())
            .collect();
        let overview_return = self
            .overview_return
            .as_ref()
            .map(|s| s.iter().map(&mut map).collect());
        let maximize = self.maximize.as_ref().map(|(target, path)| {
            (
                map(target),
                path.iter()
                    .map(|s| s.iter().map(&mut map).collect())
                    .collect(),
            )
        });
        ViewNavigation {
            current,
            back,
            forward,
            overview_return,
            maximize,
        }
    }
    pub fn overview_return(&self) -> Option<&[T]> {
        self.overview_return.as_deref()
    }
    pub fn maximize_ancestors(&self) -> &[Vec<T>] {
        self.maximize
            .as_ref()
            .map(|(_, path)| path.as_slice())
            .unwrap_or_default()
    }
    pub fn restore(&mut self, selection: Vec<T>) {
        self.current = selection;
    }
}
impl ViewNavigation<u64> {
    pub fn apply(&mut self, command: Command) -> bool {
        match command {
            Command::Set(selection) => self.set(selection),
            Command::Back => self.back(),
            Command::Forward => self.forward(),
            Command::Overview { enabled, resolved } => match enabled {
                Some(overview) => self.set_overview(overview, |_| resolved),
                None => self.toggle_overview(|_| resolved),
            },
            Command::Frame {
                target,
                return_path,
                valid_frames,
                fallback,
            } => self.toggle_frame(
                target,
                return_path,
                |s| valid_frames.iter().any(|valid| valid == s),
                fallback,
            ),
            Command::Retain(windows) => {
                self.retain(&windows);
                false
            }
            Command::Include(window) => {
                self.include_new_window(window);
                false
            }
            Command::Reveal(selection) => {
                self.reveal(selection);
                false
            }
            Command::Restore(selection) => {
                self.restore(selection);
                false
            }
        }
    }
    pub fn valid(&self, identities: usize) -> bool {
        let selection_valid = |selection: &[u64]| {
            selection.len() <= identities
                && selection
                    .iter()
                    .enumerate()
                    .all(|(index, id)| *id < identities as u64 && !selection[..index].contains(id))
        };
        self.back.len() <= 64
            && self.forward.len() <= 64
            && selection_valid(&self.current)
            && self
                .back
                .iter()
                .chain(&self.forward)
                .all(|selection| selection_valid(selection))
            && self
                .overview_return
                .as_ref()
                .is_none_or(|selection| selection_valid(selection))
            && self.maximize.as_ref().is_none_or(|(target, ancestors)| {
                *target < identities as u64
                    && ancestors.len() <= 128
                    && ancestors.iter().all(|selection| selection_valid(selection))
            })
    }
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
}
