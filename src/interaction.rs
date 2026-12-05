//! Compositor-owned pointer gestures. Client clicks never start a layout move.
use fractal_core::{DropPlacement, Rect};
use smithay::{
    desktop::Window,
    utils::{Logical, Point, Serial},
};

use crate::Compositor;

pub(crate) struct PointerDrag {
    source: Window,
    tab_path: Option<Vec<usize>>,
    origin: Point<f64, Logical>,
    moved: bool,
    cancelled: bool,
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
        } else if modifiers.ctrl && modifiers.alt && !modifiers.logo && !modifiers.shift {
            let Some((window, _)) = self.tile_under(position) else {
                return false;
            };
            self.focus_window(Some(&window), serial);
            (window, None)
        } else {
            return false;
        };
        self.pointer_drag = Some(PointerDrag {
            source,
            tab_path,
            origin: position,
            moved: false,
            cancelled: false,
        });
        true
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
