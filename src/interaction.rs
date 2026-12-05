//! Compositor-owned gestures and validated client titlebar move requests.
use fractal_core::{DropPlacement, FocusDirection, Layout, Rect, SplitDirection, SplitSeam};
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
    button: u32,
    tab_path: Option<Vec<usize>>,
    origin: Point<f64, Logical>,
    moved: bool,
    cancelled: bool,
    forwarded_press: bool,
}

pub(crate) struct SeamDrag {
    seam: SplitSeam,
    origin: Point<f64, Logical>,
    initial_layout: Layout<Window>,
    last_ratio: i32,
    cancelled: bool,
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
    Dock(Vec<T>, DropPlacement),
    Seam { path: Vec<usize>, boundary: usize },
    TabGroup(Vec<usize>),
    Detach(DropPlacement),
    Reorder { target: Vec<usize>, before: bool },
}

impl Compositor {
    /// Re-dock beside the visible directional neighbor using the same placement
    /// policy as pointer drops. The edge of the view stops movement.
    pub(crate) fn move_focused(&mut self, direction: FocusDirection, serial: Serial) {
        self.cancel_layout_drag();
        if self.fullscreen_window.is_some() {
            self.set_fullscreen(None);
        }
        let Some(source) = self.focused_window() else {
            return;
        };
        let rectangles: Vec<_> = self
            .decoration_scene()
            .windows
            .into_iter()
            .map(|tile| (tile.window, tile.outer))
            .collect();
        if move_toward(&mut self.layout, &source, direction, &rectangles) {
            self.arrange();
            self.focus_window(Some(&source), serial);
        }
    }

    pub(crate) fn resize_focused(&mut self, direction: fractal_core::FocusDirection) {
        if self.fullscreen_window.is_some() {
            self.set_fullscreen(None);
        }
        if let Some(window) = self.focused_window()
            && self
                .layout
                .resize_in_view(&window, self.navigation.current(), direction, 5)
        {
            self.arrange();
        }
    }

    fn visible_seams(&self) -> Vec<SplitSeam> {
        let Some(geometry) = self
            .space
            .outputs()
            .next()
            .and_then(|output| self.space.output_geometry(output))
        else {
            return Vec::new();
        };
        let appearance = &self.config.appearance;
        let mut seams = self
            .layout
            .rectangles_with_tabs_in_view(
                self.navigation.current(),
                geometry.size.w,
                geometry.size.h,
                appearance.margin,
                appearance.gap,
                appearance.tab_height,
            )
            .seams;
        for seam in &mut seams {
            seam.rect.x += geometry.loc.x;
            seam.rect.y += geometry.loc.y;
            seam.bounds.x += geometry.loc.x;
            seam.bounds.y += geometry.loc.y;
        }
        seams
    }

    fn seam_under(&self, position: Point<f64, Logical>) -> Option<SplitSeam> {
        self.visible_seams()
            .into_iter()
            .filter(|seam| crate::decorations::contains(seam_hit_rect(seam), position))
            .min_by(|a, b| seam_distance(a, position).total_cmp(&seam_distance(b, position)))
    }

    pub(crate) fn begin_seam_drag(&mut self, position: Point<f64, Logical>) -> bool {
        let keyboard = self.seat.get_keyboard().unwrap();
        let modifiers = keyboard.modifier_state();
        if !unmodified(&modifiers)
            || keyboard.is_grabbed()
            || self.seat.get_pointer().unwrap().is_grabbed()
            || self.held_buttons.as_slice() != [0x110]
            || self.fullscreen_window.is_some()
            || self.pointer_drag.is_some()
            || self.region_selection.is_some()
            || self.seam_drag.is_some()
        {
            return false;
        }
        let Some(seam) = self.seam_under(position) else {
            return false;
        };
        self.seam_drag = Some(SeamDrag {
            last_ratio: seam.ratio,
            seam,
            origin: position,
            initial_layout: self.layout.clone(),
            cancelled: false,
        });
        tracing::debug!("Starting split seam resize");
        true
    }

    pub(crate) fn update_seam_drag(&mut self, position: Point<f64, Logical>) {
        let Some(drag) = self.seam_drag.as_mut().filter(|drag| !drag.cancelled) else {
            return;
        };
        let ratio = seam_ratio_at(&drag.seam, drag.origin, position);
        if ratio == drag.last_ratio {
            return;
        }
        drag.last_ratio = ratio;
        let mut candidate = drag.initial_layout.clone();
        candidate.set_seam_position_in_view(
            &drag.seam.path,
            drag.seam.boundary,
            self.navigation.current(),
            ratio,
        );
        self.layout = candidate;
        self.arrange();
    }

    pub(crate) fn finish_seam_drag(&mut self) {
        if self.seam_drag.take().is_some() {
            self.arrange();
        }
    }

    pub(crate) fn cancel_seam_drag(&mut self) {
        let Some(drag) = &mut self.seam_drag else {
            return;
        };
        if drag.cancelled {
            return;
        }
        drag.cancelled = true;
        self.layout = drag.initial_layout.clone();
        self.arrange();
    }

    pub(crate) fn seam_preview(&self) -> Option<Rect> {
        if let Some(drag) = &self.seam_drag {
            return (!drag.cancelled)
                .then(|| {
                    self.visible_seams()
                        .into_iter()
                        .find(|seam| {
                            seam.path == drag.seam.path && seam.boundary == drag.seam.boundary
                        })
                        .map(|seam| seam_hit_rect(&seam))
                })
                .flatten();
        }
        if self.fullscreen_window.is_some()
            || self.pointer_drag.is_some()
            || self.region_selection.is_some()
            || self.seat.get_pointer()?.is_grabbed()
            || self.seat.get_keyboard()?.is_grabbed()
            || !unmodified(&self.seat.get_keyboard()?.modifier_state())
        {
            return None;
        }
        self.seam_under(self.seat.get_pointer()?.current_location())
            .map(|seam| seam_hit_rect(&seam))
    }

    pub(crate) fn seam_cursor(&self) -> Option<SplitDirection> {
        if let Some(drag) = &self.seam_drag {
            return (!drag.cancelled).then_some(drag.seam.direction);
        }
        self.seam_preview()?;
        self.seam_under(self.seat.get_pointer()?.current_location())
            .map(|seam| seam.direction)
    }

    pub(crate) fn begin_layout_drag(
        &mut self,
        position: Point<f64, Logical>,
        serial: Serial,
        button: u32,
    ) -> bool {
        let pointer = self.seat.get_pointer().unwrap();
        if pointer.is_grabbed() {
            return false;
        }
        let tab = (button == 0x110)
            .then(|| self.tab_under(position))
            .flatten();
        let modifiers = self.seat.get_keyboard().unwrap().modifier_state();
        let (source, tab_path) = if let Some(tab) = tab {
            let path = tab.path;
            // A framed view may omit the original subtree's first leaf. Use
            // the representative actually rendered on this tab to keep focus
            // on a mapped client, retaining its path for whole-subtree moves.
            let Some(window) = self.layout.select_tab(&tab.representative) else {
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
                button == 0x110 && self.config.input.modifier.matches(&modifiers);
            if !(border && button == 0x110) && !content_shortcut {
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
            button,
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
            || self.seam_drag.is_some()
            || self.region_selection.is_some()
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
            button: 0x110,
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

    pub(crate) fn layout_drag_button(&self) -> Option<u32> {
        self.pointer_drag.as_ref().map(|drag| drag.button)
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
        let edge = self
            .space
            .outputs()
            .next()
            .and_then(|output| self.space.output_geometry(output))
            .map(|geometry| Rect {
                x: geometry.loc.x,
                y: geometry.loc.y,
                width: geometry.size.w,
                height: geometry.size.h,
            })
            .and_then(|bounds| {
                output_edge_at(bounds, position, self.config.appearance.gap)
                    .map(|side| (bounds, side))
            });
        let (action, mut preview) = if let Some((bounds, placement)) = edge {
            (
                DropAction::Dock(self.view_selection().to_vec(), placement),
                DropPreview {
                    rect: preview_rect(bounds, placement),
                    target_rect: bounds,
                    placement,
                    label: match placement {
                        DropPlacement::Left => "Dock at view left",
                        DropPlacement::Right => "Dock at view right",
                        DropPlacement::Above => "Dock at view top",
                        DropPlacement::Below => "Dock at view bottom",
                        DropPlacement::Tab => unreachable!(),
                    },
                    tab_bar: false,
                    reorder: false,
                },
            )
        } else if let Some(tab) = tab {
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
        } else if let Some(seam) = self.seam_under(position) {
            let placement = match seam.direction {
                SplitDirection::Right => DropPlacement::Left,
                SplitDirection::Below => DropPlacement::Above,
            };
            (
                DropAction::Seam {
                    path: seam.path,
                    boundary: seam.boundary,
                },
                DropPreview {
                    rect: seam.rect,
                    target_rect: seam.bounds,
                    placement,
                    label: "Dock at split seam",
                    tab_bar: false,
                    reorder: false,
                },
            )
        } else {
            let tile = scene
                .windows
                .into_iter()
                .find(|tile| crate::decorations::contains(tile.outer, position))?;
            let placement = placement_at(tile.outer, position);
            let into_source = drop_into_source(
                &self.layout,
                &drag.source,
                drag.tab_path.as_deref(),
                &tile.window,
            );
            let action = DropAction::Tile(tile.window, placement);
            let mut candidate = self.layout.clone();
            let (action, bounds, placement) = if placement != DropPlacement::Tab
                && into_source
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
        if !apply_drop(
            &mut candidate,
            &drag.source,
            drag.tab_path.as_deref(),
            &action,
        ) {
            return None;
        }
        // Detaching the source can collapse an ancestor and enlarge the target.
        // Show the actual resulting source footprint, including gaps and tab
        // strips, instead of a guessed half of the old destination rectangle.
        if preview.placement != DropPlacement::Tab {
            let moved = drag
                .tab_path
                .as_deref()
                .map(|path| self.layout.windows_at(path))
                .unwrap_or_else(|| vec![drag.source.clone()]);
            if let Some(geometry) = self
                .space
                .outputs()
                .next()
                .and_then(|output| self.space.output_geometry(output))
            {
                let appearance = &self.config.appearance;
                let scene = candidate.rectangles_with_tabs_in_view(
                    self.navigation.current(),
                    geometry.size.w,
                    geometry.size.h,
                    appearance.margin,
                    appearance.gap,
                    appearance.tab_height,
                );
                if let Some(mut rect) = moved_footprint(&candidate, &scene, &moved) {
                    rect.x += geometry.loc.x;
                    rect.y += geometry.loc.y;
                    preview.rect = rect;
                }
            }
        }
        Some((action, preview))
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

/// Tearing out is an explicit self-drop gesture. A rejected operation onto
/// another panel (including an unchanged sibling placement) must stay a no-op.
fn drop_into_source<T: Clone + PartialEq>(
    layout: &Layout<T>,
    source: &T,
    source_path: Option<&[usize]>,
    target: &T,
) -> bool {
    source_path
        .map(|path| layout.windows_at(path).contains(target))
        .unwrap_or_else(|| source == target)
}

fn moved_footprint<T: Clone + PartialEq>(
    layout: &Layout<T>,
    scene: &fractal_core::LayoutScene<T>,
    moved: &[T],
) -> Option<Rect> {
    let panels = scene
        .windows
        .iter()
        .filter(|(window, _)| moved.contains(window))
        .map(|(_, rect)| *rect);
    let groups = scene.tab_bars.iter().filter_map(|bar| {
        let (_, parent) = bar.tabs.first()?.path.split_last()?;
        let windows = layout.windows_at(parent);
        (!windows.is_empty() && windows.iter().all(|window| moved.contains(window)))
            .then_some(bar.bounds)
    });
    panels.chain(groups).reduce(|a, b| {
        let x = a.x.min(b.x);
        let y = a.y.min(b.y);
        Rect {
            x,
            y,
            width: (a.x + a.width).max(b.x + b.width) - x,
            height: (a.y + a.height).max(b.y + b.height) - y,
        }
    })
}

fn unmodified(modifiers: &smithay::input::keyboard::ModifiersState) -> bool {
    !modifiers.ctrl
        && !modifiers.alt
        && !modifiers.shift
        && !modifiers.logo
        && !modifiers.iso_level3_shift
        && !modifiers.iso_level5_shift
}

fn seam_hit_rect(seam: &SplitSeam) -> Rect {
    let mut rect = seam.rect;
    match seam.direction {
        SplitDirection::Right => {
            let width = rect.width.max(6).min(seam.bounds.width);
            rect.x -= (width - rect.width) / 2;
            rect.width = width;
        }
        SplitDirection::Below => {
            let height = rect.height.max(6).min(seam.bounds.height);
            rect.y -= (height - rect.height) / 2;
            rect.height = height;
        }
    }
    rect
}

fn seam_distance(seam: &SplitSeam, position: Point<f64, Logical>) -> f64 {
    match seam.direction {
        SplitDirection::Right => {
            (position.x - f64::from(seam.rect.x) - f64::from(seam.rect.width) / 2.0).abs()
        }
        SplitDirection::Below => {
            (position.y - f64::from(seam.rect.y) - f64::from(seam.rect.height) / 2.0).abs()
        }
    }
}

fn seam_ratio_at(
    seam: &SplitSeam,
    origin: Point<f64, Logical>,
    position: Point<f64, Logical>,
) -> i32 {
    let distance = match seam.direction {
        SplitDirection::Right => position.x - origin.x,
        SplitDirection::Below => position.y - origin.y,
    };
    let available = seam.available;

    (f64::from(seam.ratio) + distance * 10000.0 / f64::from(available.max(1)))
        .round()
        .clamp(0.0, 10000.0) as i32
}

fn move_toward<T: Clone + PartialEq>(
    layout: &mut Layout<T>,
    source: &T,
    direction: FocusDirection,
    rectangles: &[(T, Rect)],
) -> bool {
    if !rectangles
        .iter()
        .any(|(window, rect)| window == source && rect.width > 0 && rect.height > 0)
    {
        return false;
    }
    let Some(target) = direction.neighbor(Some(source), rectangles) else {
        return false;
    };
    let placement = match direction {
        FocusDirection::Left => DropPlacement::Left,
        FocusDirection::Right => DropPlacement::Right,
        FocusDirection::Up => DropPlacement::Above,
        FocusDirection::Down => DropPlacement::Below,
    };
    layout.move_window(source, &target, placement)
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
        (
            Some(path),
            DropAction::Seam {
                path: group,
                boundary,
            },
        ) => layout.move_tab_to_seam(path, group, *boundary),
        (
            None,
            DropAction::Seam {
                path: group,
                boundary,
            },
        ) => layout.move_window_to_seam(source, group, *boundary),
        (Some(path), DropAction::Dock(selection, placement)) => {
            layout.dock_tab_at(path, selection, *placement)
        }
        (None, DropAction::Dock(selection, placement)) => {
            layout.dock_window(source, selection, *placement)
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

/// Reserve a small band at the output edge for docking beside the whole view.
/// Outside releases still cancel, and tiny outputs keep a usable central zone.
fn output_edge_at(rect: Rect, point: Point<f64, Logical>, gap: i32) -> Option<DropPlacement> {
    if !crate::decorations::contains(rect, point) {
        return None;
    }
    let distances = [
        (point.x - f64::from(rect.x), DropPlacement::Left),
        (
            f64::from(rect.x + rect.width) - point.x,
            DropPlacement::Right,
        ),
        (point.y - f64::from(rect.y), DropPlacement::Above),
        (
            f64::from(rect.y + rect.height) - point.y,
            DropPlacement::Below,
        ),
    ];
    let band = f64::from(gap.max(8));
    distances
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .filter(|(distance, _)| *distance <= band)
        .map(|(_, placement)| placement)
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
    if distance <= 0.28 {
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
    fn seam_drag_preserves_grab_offset_and_reverses_without_jumps() {
        let seam = SplitSeam {
            boundary: 0,
            available: 800,
            path: vec![],
            ratio: 6000,
            direction: SplitDirection::Right,
            bounds: Rect {
                x: 10,
                y: 20,
                width: 816,
                height: 600,
            },
            rect: Rect {
                x: 490,
                y: 20,
                width: 16,
                height: 600,
            },
        };
        let start = (491.0, 100.0).into();
        assert_eq!(seam_ratio_at(&seam, start, start), 6000);
        assert_eq!(seam_ratio_at(&seam, start, (492.0, 100.0).into()), 6013);
        assert_eq!(seam_ratio_at(&seam, start, (531.0, 100.0).into()), 6500);
        assert_eq!(seam_ratio_at(&seam, start, (451.0, 100.0).into()), 5500);
        assert_eq!(seam_ratio_at(&seam, start, (10000.0, 100.0).into()), 10000);
        assert_eq!(seam_ratio_at(&seam, start, (-10000.0, 100.0).into()), 0);
        let horizontal = SplitSeam {
            boundary: 0,
            direction: SplitDirection::Below,
            bounds: Rect {
                width: 600,
                height: 816,
                ..seam.bounds
            },
            rect: Rect {
                x: 10,
                y: 500,
                width: 600,
                height: 16,
            },
            ..seam
        };
        assert_eq!(
            seam_ratio_at(&horizontal, start, (491.0, 140.0).into()),
            6500
        );
    }

    #[test]
    fn seam_hit_bands_are_usable_when_gaps_are_hidden() {
        let seam = SplitSeam {
            boundary: 0,
            available: 800,
            path: vec![],
            ratio: 5000,
            direction: SplitDirection::Right,
            bounds: Rect {
                x: 0,
                y: 0,
                width: 100,
                height: 100,
            },
            rect: Rect {
                x: 50,
                y: 0,
                width: 0,
                height: 100,
            },
        };
        assert_eq!(
            seam_hit_rect(&seam),
            Rect {
                x: 47,
                y: 0,
                width: 6,
                height: 100
            }
        );
        let small = SplitSeam {
            bounds: Rect {
                width: 2,
                ..seam.bounds
            },
            rect: Rect { x: 1, ..seam.rect },
            ..seam
        };
        assert_eq!(seam_hit_rect(&small).width, 2);
    }

    #[test]
    fn drop_footprint_uses_post_detach_geometry_and_includes_moved_tab_headers() {
        let mut layout = Layout::default();
        layout.insert(1, None, SplitDirection::Right);
        layout.insert(2, Some(&1), SplitDirection::Right);
        assert!(apply_drop(
            &mut layout,
            &1,
            None,
            &DropAction::Tile(2, DropPlacement::Above)
        ));
        let scene = layout.rectangles_with_tabs(800, 600, 16, 16, 28);
        let footprint = moved_footprint(&layout, &scene, &[1]).unwrap();
        assert_eq!(footprint.width, 768);
        assert_eq!(
            footprint,
            scene.windows.iter().find(|(id, _)| *id == 1).unwrap().1
        );
        layout.insert_tab(3, Some(&1));
        let scene = layout.rectangles_with_tabs(800, 600, 16, 16, 28);
        let footprint = moved_footprint(&layout, &scene, &[1, 3]).unwrap();
        assert_eq!(footprint, scene.tab_bars[0].bounds);
    }

    #[test]
    fn keyboard_and_pointer_moves_apply_the_same_reference_docking_policy() {
        let mut layout = Layout::default();
        layout.insert(1, None, SplitDirection::Right);
        layout.insert(2, Some(&1), SplitDirection::Right);
        layout.insert(3, Some(&2), SplitDirection::Right);
        layout.insert(4, Some(&3), SplitDirection::Right);
        let scene = layout.rectangles_with_tabs(800, 600, 0, 0, 0);
        let mut pointer = layout.clone();
        assert!(apply_drop(
            &mut pointer,
            &4,
            None,
            &DropAction::Tile(3, DropPlacement::Left)
        ));
        assert!(move_toward(
            &mut layout,
            &4,
            FocusDirection::Left,
            &scene.windows
        ));
        assert_eq!(
            layout.rectangles(800, 600, 0),
            pointer.rectangles(800, 600, 0)
        );
        assert_eq!(layout.windows(), [1, 2, 4, 3]);
        let after = layout.rectangles(800, 600, 0);
        assert_eq!(after.iter().find(|(id, _)| *id == 4).unwrap().1.width, 200);
        // The incoming share is 1/4; other shares remain proportional, rather
        // than exchanging panel IDs between the original 100px slots.
        assert_eq!(after[0].1.width, 300);
        assert_eq!(after[1].1.width, 150);
    }

    #[test]
    fn keyboard_moves_follow_visible_geometry_and_stop_at_edges() {
        use fractal_core::SplitDirection;
        let mut layout = Layout::default();
        layout.insert(1, None, SplitDirection::Right);
        layout.insert(2, Some(&1), SplitDirection::Right);
        layout.insert(3, Some(&2), SplitDirection::Below);
        layout.insert_tab(4, Some(&3));
        let scene = layout.rectangles_with_tabs(800, 600, 16, 16, 28);
        assert!(!move_toward(
            &mut layout,
            &1,
            FocusDirection::Left,
            &scene.windows
        ));
        assert!(!move_toward(
            &mut layout,
            &3,
            FocusDirection::Left,
            &scene.windows
        ));
        assert!(move_toward(
            &mut layout,
            &1,
            FocusDirection::Right,
            &scene.windows
        ));
        let moved = layout.rectangles_with_tabs(800, 600, 16, 16, 28);
        let panel = |id| {
            moved
                .windows
                .iter()
                .find(|(window, _)| *window == id)
                .unwrap()
                .1
        };
        assert!(panel(1).x > panel(2).x);
        assert_eq!(layout.windows().len(), 4);
        assert!(moved.windows.iter().all(|(window, _)| *window != 3));
    }

    #[test]
    fn keyboard_moves_in_a_frame_preserve_excluded_panels() {
        use fractal_core::SplitDirection;
        let mut layout = Layout::default();
        layout.insert(1, None, SplitDirection::Right);
        layout.insert(2, Some(&1), SplitDirection::Right);
        layout.insert(3, Some(&2), SplitDirection::Below);
        let selection = [1, 3];
        let scene = layout.rectangles_with_tabs_in_view(&selection, 800, 600, 16, 16, 28);
        assert!(move_toward(
            &mut layout,
            &3,
            FocusDirection::Left,
            &scene.windows,
        ));
        let moved = layout.rectangles_with_tabs_in_view(&selection, 800, 600, 16, 16, 28);
        let panel = |id| {
            moved
                .windows
                .iter()
                .find(|(window, _)| *window == id)
                .unwrap()
                .1
        };
        assert!(panel(3).x < panel(1).x);
        assert_eq!(moved.windows.len(), 2);
        assert_eq!(layout.windows().len(), 3);
        assert!(layout.windows().contains(&2));
    }

    #[test]
    fn view_docking_band_handles_corners_margins_and_outside_cancellation() {
        let rect = Rect {
            x: 100,
            y: 50,
            width: 800,
            height: 600,
        };
        for (point, expected) in [
            ((100.0, 350.0), Some(DropPlacement::Left)),
            ((899.0, 350.0), Some(DropPlacement::Right)),
            ((500.0, 50.0), Some(DropPlacement::Above)),
            ((500.0, 649.0), Some(DropPlacement::Below)),
            ((101.0, 50.1), Some(DropPlacement::Above)),
            ((124.0, 350.0), None),
            ((500.0, 350.0), None),
            ((99.0, 350.0), None),
            ((900.0, 350.0), None),
        ] {
            assert_eq!(output_edge_at(rect, point.into(), 16), expected);
        }
        let tiny = Rect {
            x: 0,
            y: 0,
            width: 8,
            height: 8,
        };
        assert_eq!(
            output_edge_at(tiny, (4.0, 4.0).into(), 0),
            Some(DropPlacement::Left)
        );
        assert_eq!(
            output_edge_at(tiny, (0.0, 4.0).into(), 0),
            Some(DropPlacement::Left)
        );
    }

    #[test]
    fn view_edge_drops_move_whole_tabs_and_preserve_every_window() {
        use fractal_core::SplitDirection;
        let mut layout = Layout::default();
        layout.insert_tab(1, None);
        layout.insert_tab(2, Some(&1));
        layout.insert(3, Some(&2), SplitDirection::Below);
        layout.insert(4, Some(&3), SplitDirection::Right);
        let scene = layout.rectangles_with_tabs(800, 600, 16, 16, 28);
        let source = scene.tab_bars[0].tabs[1].path.clone();
        assert!(apply_drop(
            &mut layout,
            &2,
            Some(&source),
            &DropAction::Dock(vec![], DropPlacement::Right)
        ));
        let result = layout.rectangles_with_tabs(800, 600, 16, 16, 28);
        assert_eq!(layout.windows().len(), 4);
        assert_eq!(result.windows.len(), 4);
        let panel = |id| {
            result
                .windows
                .iter()
                .find(|(window, _)| *window == id)
                .unwrap()
                .1
        };
        assert!(panel(2).x > panel(1).x);
        assert!(panel(3).x > panel(1).x);
        assert!(panel(4).x > panel(1).x);
    }

    #[test]
    fn reference_twenty_eight_percent_edges_and_nearest_corners() {
        let rect = Rect {
            x: 100,
            y: 50,
            width: 400,
            height: 400,
        };
        for (point, placement) in [
            ((212.01, 250.0), DropPlacement::Tab),
            ((387.99, 250.0), DropPlacement::Tab),
            ((300.0, 162.01), DropPlacement::Tab),
            ((300.0, 337.99), DropPlacement::Tab),
            ((212.0, 250.0), DropPlacement::Left),
            ((388.0, 250.0), DropPlacement::Right),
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
    fn sibling_re_dock_is_a_real_placement_and_never_an_implicit_tear_out() {
        let mut layout = Layout::default();
        layout.insert_tab(0, None);
        layout.insert_tab(1, Some(&0));
        layout.insert(2, Some(&1), SplitDirection::Right);
        layout.resize(&1, FocusDirection::Right, 20);
        assert!(apply_drop(
            &mut layout,
            &1,
            None,
            &DropAction::Tile(2, DropPlacement::Left)
        ));
        assert!(!drop_into_source(&layout, &1, None, &2));
        let scene = layout.rectangles_with_tabs(800, 600, 0, 0, 28);
        assert_eq!(scene.tab_bars.len(), 1);
        assert_eq!(scene.windows[0].1.width, 400);
        assert!(drop_into_source(&layout, &1, None, &1));
        let path = &scene.tab_bars[0].tabs[1].path;
        assert!(drop_into_source(&layout, &1, Some(path), &2));
        assert!(!drop_into_source(&layout, &1, Some(path), &0));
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
