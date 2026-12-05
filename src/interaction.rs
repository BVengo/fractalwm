//! Compositor-owned gestures and validated client titlebar move requests.
use fractal_core::{DropPlacement, Rect};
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

    fn drop_target(&self, position: Point<f64, Logical>) -> Option<(Window, DropPlacement, Rect)> {
        if let Some(tab) = self.tab_under(position) {
            return Some((tab.window, DropPlacement::Tab, tab.rect));
        }
        let (window, rect) = self.tile_under(position)?;
        let placement = placement_at(rect, position);
        Some((window, placement, preview_rect(rect, placement)))
    }

    pub(crate) fn drop_preview(&self) -> Option<Rect> {
        let drag = self.pointer_drag.as_ref()?;
        if !drag.moved || drag.cancelled {
            return None;
        }
        let position = self.seat.get_pointer()?.current_location();
        let (target, _, mut preview) = self.drop_target(position)?;
        if let Some(path) = &drag.tab_path
            && let Some(tab) = self.tab_under(position)
            && path.split_last()?.1 == tab.path.split_last()?.1
        {
            let before = position.x < f64::from(tab.rect.x) + f64::from(tab.rect.width) / 2.0;
            preview.width = tab.rect.width.min(4);
            if !before {
                preview.x += tab.rect.width - preview.width;
            }
        }
        (target != drag.source).then_some(preview)
    }

    pub(crate) fn finish_layout_drag(&mut self, position: Point<f64, Logical>, serial: Serial) {
        let Some(drag) = self.pointer_drag.take() else {
            return;
        };
        if drag.moved
            && !drag.cancelled
            && let Some((target, placement, _)) = self.drop_target(position)
        {
            let changed = if let Some(path) = &drag.tab_path {
                if let Some(tab) = self.tab_under(position)
                    && path.split_last().map(|(_, parent)| parent)
                        == tab.path.split_last().map(|(_, parent)| parent)
                {
                    let before =
                        position.x < f64::from(tab.rect.x) + f64::from(tab.rect.width) / 2.0;
                    self.layout.reorder_tab_at(path, &tab.path, before)
                } else {
                    self.layout.move_tab_at(path, &target, placement)
                }
            } else {
                self.layout.move_window(&drag.source, &target, placement)
            };
            if changed {
                self.arrange();
                self.focus_window(Some(&drag.source), serial);
            }
        }
        // Restore pointer focus even after a cancelled gesture.
        self.arrange();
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
