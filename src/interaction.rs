//! Compositor-owned gestures and validated client titlebar move requests.
use fractal_core::{DropPlacement, Layout, Rect};
use smithay::{
    backend::input::ButtonState,
    desktop::Window,
    input::pointer::{ButtonEvent, ClickGrab, MotionEvent},
    reexports::wayland_server::protocol::wl_seat::WlSeat,
    utils::{Logical, Point, Serial},
    wayland::shell::xdg::ToplevelSurface,
};

use crate::Compositor;

pub(crate) struct PointerDrag {
    source: Window,
    tab_path: Option<Vec<usize>>,
    origin: Point<f64, Logical>,
    moved: bool,
    cancelled: bool,
    forwarded_press: bool,
}

/// Feedback describes the exact action the release will perform.
pub(crate) struct DropPreview {
    pub rect: Rect,
    pub target_rect: Rect,
    pub placement: DropPlacement,
    pub label: &'static str,
    pub tab_bar: bool,
    pub reorder: bool,
}

enum DropAction<T> {
    Tile(T, DropPlacement),
    TabGroup(Vec<usize>),
    Detach(DropPlacement),
    Reorder { target: Vec<usize>, before: bool },
}

impl Compositor {
    pub(crate) fn resize_focused(&mut self, direction: fractal_core::FocusDirection) {
        if self.fullscreen_window.is_some() {
            self.set_fullscreen(None);
        }
        if let Some(window) = self.focused_window()
            && self.layout.resize(&window, direction, 5)
        {
            self.arrange();
        }
    }

    pub(crate) fn begin_layout_drag(
        &mut self,
        position: Point<f64, Logical>,
        serial: Serial,
    ) -> bool {
        let pointer = self.seat.get_pointer().unwrap();
        if pointer.is_grabbed() {
            return false;
        }
        let tab = self.tab_under(position);
        let modifiers = self.seat.get_keyboard().unwrap().modifier_state();
        let (source, tab_path) = if let Some(tab) = tab {
            let path = tab.path;
            let Some(window) = self.layout.select_tab_at(&path) else {
                return false;
            };
            self.arrange();
            self.focus_window(Some(&window), serial);
            (window, Some(path))
        } else {
            let Some(tile) = self
                .decoration_scene()
                .windows
                .into_iter()
                .find(|tile| crate::decorations::contains(tile.outer, position))
            else {
                return false;
            };
            let border = !crate::decorations::contains(tile.content, position);
            let content_shortcut =
                modifiers.ctrl && modifiers.alt && !modifiers.logo && !modifiers.shift;
            if !border && !content_shortcut {
                return false;
            }
            if border {
                tracing::debug!("Starting border layout drag");
            } else {
                tracing::debug!("Starting modified content layout drag");
            }
            self.focus_window(Some(&tile.window), serial);
            (tile.window, None)
        };
        self.pointer_drag = Some(PointerDrag {
            source,
            tab_path,
            origin: position,
            moved: false,
            cancelled: false,
            forwarded_press: false,
        });
        true
    }

    /// Transfer an application's implicit click grab to a layout drag. A move
    /// request is valid only while its initiating left press is still held and
    /// belongs to this toplevel. Popup and data-device grabs cannot be replaced.
    pub(crate) fn begin_client_layout_drag(
        &mut self,
        surface: &ToplevelSurface,
        seat: &WlSeat,
        serial: Serial,
    ) {
        if !self.seat.owns(seat)
            || self.pointer_drag.is_some()
            || self.held_buttons.as_slice() != [0x110]
        {
            tracing::debug!(
                "Titlebar layout drag rejected: seat or held button mismatch, or drag active"
            );
            return;
        }
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let start = pointer
            .with_grab(|grab_serial, grab| {
                (grab_serial == serial && grab.is::<ClickGrab<Self>>())
                    .then(|| grab.start_data().clone())
            })
            .flatten();
        let Some(start) = start.filter(|start| {
            start.button == 0x110
                && start.focus.as_ref().is_some_and(|(focus, _)| {
                    let mut root = focus.clone();
                    while let Some(parent) = smithay::wayland::compositor::get_parent(&root) {
                        root = parent;
                    }
                    root == *surface.wl_surface()
                })
        }) else {
            tracing::debug!("Titlebar layout drag rejected: invalid click grab serial or surface");
            return;
        };
        let Some(window) = self.layout.windows().into_iter().find(|window| {
            window.toplevel() == Some(surface) && self.space.element_location(window).is_some()
        }) else {
            return;
        };
        self.pointer_drag = Some(PointerDrag {
            source: window,
            tab_path: None,
            origin: start.location,
            moved: false,
            cancelled: false,
            forwarded_press: true,
        });
        let location = pointer.current_location();
        self.update_layout_drag(location);
        let time = self.start_time.elapsed().as_millis() as u32;
        // The original press has reached the client. Clearing pointer focus is
        // the shell move handoff; keep its pressed-button bookkeeping until the
        // real release, which is recorded before pointer focus is restored.
        pointer.unset_grab(self, serial, time);
        pointer.motion(
            self,
            None,
            &MotionEvent {
                location,
                serial,
                time,
            },
        );
        pointer.frame(self);
        tracing::debug!("Starting titlebar layout drag");
    }

    pub(crate) fn release_client_drag_button(&mut self, event: &ButtonEvent) {
        if event.button == 0x110
            && event.state == ButtonState::Released
            && self
                .pointer_drag
                .as_ref()
                .is_some_and(|drag| drag.forwarded_press)
            && let Some(pointer) = self.seat.get_pointer()
        {
            // Pointer focus is still cleared, so this updates physical button
            // state without delivering an orphan release to the drop target.
            pointer.button(self, event);
            pointer.frame(self);
        }
    }

    pub(crate) fn update_layout_drag(&mut self, position: Point<f64, Logical>) {
        if let Some(drag) = &mut self.pointer_drag {
            let dx = position.x - drag.origin.x;
            let dy = position.y - drag.origin.y;
            drag.moved |= dx * dx + dy * dy >= 36.0;
        }
    }

    pub(crate) fn cancel_layout_drag(&mut self) {
        // Retain the gesture until button release, swallowing the matching release.
        if let Some(drag) = &mut self.pointer_drag {
            drag.cancelled = true;
        }
    }

    fn drop_target(
        &self,
        drag: &PointerDrag,
        position: Point<f64, Logical>,
    ) -> Option<(DropAction<Window>, DropPreview)> {
        let scene = self.decoration_scene();
        let tab = scene
            .tabs
            .iter()
            .find(|tab| crate::decorations::contains(tab.rect, position));
        let bar = scene
            .groups
            .iter()
            .find(|bar| crate::decorations::contains(bar.rect, position));
        let (action, preview) = if let Some(tab) = tab {
            let parent = tab.path.split_last()?.1;
            if drag
                .tab_path
                .as_ref()
                .is_some_and(|path| path.split_last().map(|(_, parent)| parent) == Some(parent))
            {
                let before = position.x < f64::from(tab.rect.x) + f64::from(tab.rect.width) / 2.0;
                let mut rect = tab.rect;
                rect.width = rect.width.min(4);
                if !before {
                    rect.x += tab.rect.width - rect.width;
                }
                (
                    DropAction::Reorder {
                        target: tab.path.clone(),
                        before,
                    },
                    DropPreview {
                        rect,
                        target_rect: bar.map(|bar| bar.rect).unwrap_or(tab.rect),
                        placement: DropPlacement::Tab,
                        label: if before {
                            "Place tab before"
                        } else {
                            "Place tab after"
                        },
                        tab_bar: true,
                        reorder: true,
                    },
                )
            } else {
                let rect = bar.map(|bar| bar.bounds).unwrap_or(tab.rect);
                (
                    DropAction::TabGroup(parent.to_vec()),
                    DropPreview {
                        rect,
                        target_rect: rect,
                        placement: DropPlacement::Tab,
                        label: "Combine as tabs",
                        tab_bar: true,
                        reorder: false,
                    },
                )
            }
        } else if let Some(bar) = bar {
            // Compact tabs leave usable trailing bar space. It belongs to the
            // exact group represented by this bar, including nested groups.
            (
                DropAction::TabGroup(bar.path.clone()),
                DropPreview {
                    rect: bar.bounds,
                    target_rect: bar.bounds,
                    placement: DropPlacement::Tab,
                    label: "Combine as tabs",
                    tab_bar: true,
                    reorder: false,
                },
            )
        } else {
            let tile = scene
                .windows
                .into_iter()
                .find(|tile| crate::decorations::contains(tile.outer, position))?;
            let placement = placement_at(tile.outer, position);
            let action = DropAction::Tile(tile.window, placement);
            let mut candidate = self.layout.clone();
            let (action, bounds, placement) = if placement != DropPlacement::Tab
                && !apply_drop(
                    &mut candidate,
                    &drag.source,
                    drag.tab_path.as_deref(),
                    &action,
                ) {
                let path = if let Some(path) = &drag.tab_path {
                    path.split_last()?.1.to_vec()
                } else {
                    self.layout.tab_group_path(&drag.source)?
                };
                let group = scene.groups.iter().find(|group| group.path == path)?;
                let placement = placement_at(group.bounds, position);
                if placement == DropPlacement::Tab {
                    return None;
                }
                (DropAction::Detach(placement), group.bounds, placement)
            } else {
                (action, tile.outer, placement)
            };
            (
                action,
                DropPreview {
                    rect: preview_rect(bounds, placement),
                    target_rect: bounds,
                    placement,
                    label: placement_label(placement),
                    tab_bar: false,
                    reorder: false,
                },
            )
        };
        // Preview and release share the same candidate operation. A subtree
        // cannot advertise a drop into itself or another rejected destination.
        let mut candidate = self.layout.clone();
        apply_drop(
            &mut candidate,
            &drag.source,
            drag.tab_path.as_deref(),
            &action,
        )
        .then_some((action, preview))
    }

    pub(crate) fn drop_preview(&self) -> Option<DropPreview> {
        let drag = self.pointer_drag.as_ref()?;
        if !drag.moved || drag.cancelled {
            return None;
        }
        let position = self.seat.get_pointer()?.current_location();
        self.drop_target(drag, position).map(|(_, preview)| preview)
    }

    pub(crate) fn finish_layout_drag(&mut self, position: Point<f64, Logical>, serial: Serial) {
        let Some(drag) = self.pointer_drag.take() else {
            return;
        };
        if drag.moved
            && !drag.cancelled
            && let Some((action, _)) = self.drop_target(&drag, position)
            && apply_drop(
                &mut self.layout,
                &drag.source,
                drag.tab_path.as_deref(),
                &action,
            )
        {
            self.arrange();
            self.focus_window(Some(&drag.source), serial);
        }
        // Restore pointer focus even after a cancelled gesture.
        self.arrange();
    }
}

fn apply_drop<T: Clone + PartialEq>(
    layout: &mut Layout<T>,
    source: &T,
    source_path: Option<&[usize]>,
    action: &DropAction<T>,
) -> bool {
    match (source_path, action) {
        (Some(path), DropAction::Reorder { target, before }) => {
            layout.reorder_tab_at(path, target, *before)
        }
        (Some(path), DropAction::TabGroup(group)) => layout.move_tab_to_tab_group(path, group),
        (None, DropAction::TabGroup(group)) => layout.move_window_to_tab_group(source, group),
        (Some(path), DropAction::Tile(target, placement)) => {
            layout.move_tab_at(path, target, *placement)
        }
        (None, DropAction::Tile(target, placement)) => {
            layout.move_window(source, target, *placement)
        }
        (Some(path), DropAction::Detach(placement)) => layout.detach_tab_at(path, *placement),
        (None, DropAction::Detach(placement)) => layout.detach_window(source, *placement),
        (None, DropAction::Reorder { .. }) => false,
    }
}

fn placement_label(placement: DropPlacement) -> &'static str {
    match placement {
        DropPlacement::Left => "Tile left",
        DropPlacement::Right => "Tile right",
        DropPlacement::Above => "Tile above",
        DropPlacement::Below => "Tile below",
        DropPlacement::Tab => "Combine as tabs",
    }
}

fn placement_at(rect: Rect, point: Point<f64, Logical>) -> DropPlacement {
    let x = (point.x - f64::from(rect.x)) / f64::from(rect.width.max(1));
    let y = (point.y - f64::from(rect.y)) / f64::from(rect.height.max(1));
    let edges = [
        (x, DropPlacement::Left),
        (1.0 - x, DropPlacement::Right),
        (y, DropPlacement::Above),
        (1.0 - y, DropPlacement::Below),
    ];
    let (distance, placement) = edges
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap();
    if distance < 0.25 {
        placement
    } else {
        DropPlacement::Tab
    }
}

fn preview_rect(mut rect: Rect, placement: DropPlacement) -> Rect {
    match placement {
        DropPlacement::Left => rect.width /= 2,
        DropPlacement::Right => {
            let half = rect.width / 2;
            rect.x += half;
            rect.width -= half;
        }
        DropPlacement::Above => rect.height /= 2,
        DropPlacement::Below => {
            let half = rect.height / 2;
            rect.y += half;
            rect.height -= half;
        }
        DropPlacement::Tab => {}
    }
    rect
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_quarter_boundaries_choose_tabs_and_corners_choose_nearest_edge() {
        let rect = Rect {
            x: 100,
            y: 50,
            width: 400,
            height: 400,
        };
        for (point, placement) in [
            ((200.0, 250.0), DropPlacement::Tab),
            ((400.0, 250.0), DropPlacement::Tab),
            ((300.0, 150.0), DropPlacement::Tab),
            ((300.0, 350.0), DropPlacement::Tab),
            ((199.99, 250.0), DropPlacement::Left),
            ((400.01, 250.0), DropPlacement::Right),
            ((100.0, 50.0), DropPlacement::Left),
            ((499.0, 449.0), DropPlacement::Right),
            ((110.0, 51.0), DropPlacement::Above),
            ((101.0, 60.0), DropPlacement::Left),
        ] {
            assert_eq!(placement_at(rect, point.into()), placement);
        }
        assert!(!crate::decorations::contains(rect, (500.0, 250.0).into()));
        assert!(!crate::decorations::contains(rect, (300.0, 450.0).into()));
    }

    #[test]
    fn candidate_actions_reject_own_nested_content_and_allow_tearing_out_a_tab() {
        use fractal_core::SplitDirection;
        let mut layout = Layout::default();
        layout.insert_tab(1, None);
        layout.insert_tab(2, Some(&1));
        layout.insert(3, Some(&2), SplitDirection::Right);
        layout.insert_tab(4, Some(&3));
        let scene = layout.rectangles_with_tabs(800, 600, 16, 16, 28);
        let source = scene.tab_bars[0].tabs[1].path.clone();
        let before = layout.rectangles_with_tabs(800, 600, 16, 16, 28).windows;
        let mut candidate = layout.clone();
        assert!(!apply_drop(
            &mut candidate,
            &2,
            Some(&source),
            &DropAction::Tile(3, DropPlacement::Tab)
        ));
        assert!(!apply_drop(
            &mut candidate,
            &2,
            Some(&source),
            &DropAction::TabGroup(
                scene.tab_bars[1].tabs[0].path[..scene.tab_bars[1].tabs[0].path.len() - 1].to_vec()
            )
        ));
        assert_eq!(
            candidate.rectangles_with_tabs(800, 600, 16, 16, 28).windows,
            before
        );
        assert!(apply_drop(
            &mut candidate,
            &2,
            Some(&source),
            &DropAction::Detach(DropPlacement::Right)
        ));
        assert_eq!(candidate.windows().len(), 4);
        assert_eq!(
            candidate
                .rectangles_with_tabs(800, 600, 16, 16, 28)
                .windows
                .len(),
            3
        );
    }

    #[test]
    fn drop_edges_and_center_match_preview() {
        let rect = Rect {
            x: 100,
            y: 50,
            width: 400,
            height: 200,
        };
        for (point, placement) in [
            ((105.0, 150.0), DropPlacement::Left),
            ((495.0, 150.0), DropPlacement::Right),
            ((300.0, 55.0), DropPlacement::Above),
            ((300.0, 245.0), DropPlacement::Below),
            ((300.0, 150.0), DropPlacement::Tab),
        ] {
            assert_eq!(placement_at(rect, point.into()), placement);
            let preview = preview_rect(rect, placement);
            assert!(preview.x >= rect.x && preview.y >= rect.y);
            assert!(preview.x + preview.width <= rect.x + rect.width);
            assert!(preview.y + preview.height <= rect.y + rect.height);
        }
    }
}
