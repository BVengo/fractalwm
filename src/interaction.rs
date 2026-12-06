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
use std::time::{Duration, Instant};

const TARGET_SETTLE: Duration = Duration::from_millis(150);
const PICKUP_DURATION: Duration = Duration::from_millis(280);

pub(crate) struct PointerDrag {
    source: Window,
    button: u32,
    tab_path: Option<Vec<usize>>,
    origin: Point<f64, Logical>,
    moved: bool,
    cancelled: bool,
    forwarded_press: bool,
    initial_layout: Layout<Window>,
    initial_focus: Option<Window>,
    source_rect: Rect,
    source_tab: Option<Rect>,
    source_bar: Option<Rect>,
    tab_sort: Option<TabSorting>,
    position: Point<f64, Logical>,
    activated_at: Option<Instant>,
    pickup: PickupMotion,
    candidate: Option<(DropAction<Window>, DropPreview)>,
    candidate_since: Instant,
    settled: Option<(DropAction<Window>, DropPreview, Layout<Window>)>,
    collapsed_layout: Option<Layout<Window>>,
}

struct TabSorting {
    items: Vec<(Vec<usize>, i32)>,
    order: Vec<usize>,
    source: usize,
    start: i32,
}

impl TabSorting {
    fn update(&mut self, pointer: f64) {
        let mut edge = self.start;
        let mut index = 0;
        for &item in &self.order {
            let width = self.items[item].1;
            if item != self.source && pointer > f64::from(edge) + f64::from(width) / 2.0 {
                index += 1;
            }
            edge += width;
        }
        self.order.retain(|item| *item != self.source);
        self.order.insert(index, self.source);
    }

    fn action<T>(&self) -> DropAction<T> {
        let Some(index) = self.order.iter().position(|item| *item == self.source) else {
            return DropAction::Keep;
        };
        if let Some(&next) = self.order.get(index + 1) {
            DropAction::Reorder {
                target: self.items[next].0.clone(),
                before: true,
            }
        } else if index > 0 {
            DropAction::Reorder {
                target: self.items[self.order[index - 1]].0.clone(),
                before: false,
            }
        } else {
            DropAction::Keep
        }
    }

    fn slot(&self, bar: Rect) -> Rect {
        let x = self
            .order
            .iter()
            .take_while(|item| **item != self.source)
            .map(|item| self.items[*item].1)
            .sum::<i32>()
            + self.start;
        Rect {
            x,
            width: 4.min(bar.width),
            ..bar
        }
    }
}

struct PickupMotion {
    from: f64,
    target: f64,
    changed_at: Instant,
}

impl PickupMotion {
    fn new() -> Self {
        Self {
            from: 0.0,
            target: 0.0,
            changed_at: Instant::now(),
        }
    }

    fn amount(&self, now: Instant) -> f64 {
        let t = (now.duration_since(self.changed_at).as_secs_f64() / PICKUP_DURATION.as_secs_f64())
            .min(1.0);
        self.from + (self.target - self.from) * (1.0 - (1.0 - t).powi(3))
    }

    fn set_compact(&mut self, compact: bool, now: Instant) {
        let target = f64::from(u8::from(compact));
        if target != self.target {
            self.from = self.amount(now);
            self.target = target;
            self.changed_at = now;
        }
    }
}

pub(crate) struct SeamDrag {
    seam: SplitSeam,
    grab_offset: f64,
    initial_layout: Layout<Window>,
    cancelled: bool,
}

pub(crate) struct KeyboardResize {
    path: Vec<usize>,
    boundary: usize,
    center: f64,
    residual: f64,
}

/// Feedback describes the exact action the release will perform.
#[derive(Clone)]
pub(crate) struct DropPreview {
    pub rect: Rect,
    pub target_rect: Rect,
    pub placement: DropPlacement,
    pub label: &'static str,
    pub tab_bar: bool,
    pub reorder: bool,
}

#[derive(Clone, PartialEq)]
enum DropAction<T> {
    Keep,
    Tile(T, DropPlacement),
    Dock(Vec<T>, DropPlacement),
    Seam { path: Vec<usize>, boundary: usize },
    TabGroup(Vec<usize>, usize),
    Detach(DropPlacement),
    Reorder { target: Vec<usize>, before: bool },
}

impl Compositor {
    /// Reorder the focused region with its weight so keyboard movement preserves
    /// panel sizes. Pointer docking remains an explicit layout/sizing operation.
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
            .filter(|tile| {
                self.space.element_location(&tile.window).is_some()
                    && crate::decorations::intersects(tile.outer, self.output_rect())
            })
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
        let Some(window) = self.focused_window() else {
            return;
        };
        let axis = match direction {
            FocusDirection::Left | FocusDirection::Right => SplitDirection::Right,
            FocusDirection::Up | FocusDirection::Down => SplitDirection::Below,
        };
        let Some(tile) = self
            .base_decoration_scene()
            .windows
            .into_iter()
            .find(|tile| tile.window == window)
        else {
            return;
        };
        let center = match axis {
            SplitDirection::Right => f64::from(tile.outer.x) + f64::from(tile.outer.width) / 2.0,
            SplitDirection::Below => f64::from(tile.outer.y) + f64::from(tile.outer.height) / 2.0,
        };
        let seams: Vec<_> = self
            .visible_seams()
            .into_iter()
            .filter(|seam| {
                seam.direction == axis && self.layout.windows_at(&seam.path).contains(&window)
            })
            .collect();
        let Some(depth) = seams.iter().map(|seam| seam.path.len()).max() else {
            return;
        };
        let seams: Vec<_> = seams
            .into_iter()
            .filter(|seam| seam.path.len() == depth)
            .collect();
        let seam = seams
            .iter()
            .filter(|seam| seam_center(seam) >= center)
            .min_by(|a, b| seam_center(a).total_cmp(&seam_center(b)))
            .or_else(|| {
                seams
                    .iter()
                    .max_by(|a, b| seam_center(a).total_cmp(&seam_center(b)))
            });
        let Some(seam) = seam else {
            return;
        };
        let sign = if matches!(direction, FocusDirection::Left | FocusDirection::Up) {
            -1.0
        } else {
            1.0
        };
        let Some(world) = self
            .world_scene(&self.layout)
            .seams
            .into_iter()
            .find(|world| world.path == seam.path && world.boundary == seam.boundary)
        else {
            return;
        };
        let center = seam_center(&world);
        let residual = self
            .keyboard_resize
            .as_ref()
            .filter(|previous| {
                previous.path == seam.path
                    && previous.boundary == seam.boundary
                    && (previous.center - center).abs() < 0.01
            })
            .map(|previous| previous.residual)
            .unwrap_or(0.0);
        let target = center + f64::from(world.available) * 0.05 * sign + residual;
        let metrics = self.layout_metrics();
        let minimums = self.window_minimums();
        if self.layout.push_seam_to_in_view(
            &seam.path,
            seam.boundary,
            &[],
            target,
            metrics,
            &minimums,
        ) {
            let center = self
                .world_scene(&self.layout)
                .seams
                .into_iter()
                .find(|world| world.path == seam.path && world.boundary == seam.boundary)
                .map(|world| seam_center(&world))
                .unwrap_or(target);
            self.keyboard_resize = Some(KeyboardResize {
                path: seam.path.clone(),
                boundary: seam.boundary,
                center,
                residual: (target - center).clamp(-1.0, 1.0),
            });
            self.arrange();
        }
    }

    fn visible_seams(&self) -> Vec<SplitSeam> {
        self.layout_seams()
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
        let grab_offset = seam_center(&seam) - seam_axis_at(seam.direction, position);
        self.camera.jump(self.camera.current);
        self.camera.wheel_deadline = None;
        self.seam_drag = Some(SeamDrag {
            seam,
            grab_offset,
            initial_layout: self.layout.clone(),
            cancelled: false,
        });
        tracing::debug!("Starting split seam resize");
        true
    }

    pub(crate) fn update_seam_drag(&mut self, position: Point<f64, Logical>) {
        let Some(drag) = self.seam_drag.as_ref().filter(|drag| !drag.cancelled) else {
            return;
        };
        let path = drag.seam.path.clone();
        let boundary = drag.seam.boundary;
        let grab_offset = drag.grab_offset;
        let metrics = self.layout_metrics();
        let minimums = self.window_minimums();
        let mut changed = false;
        // A pushed parent can change the displayed scale beneath a fixed-height header.
        // Resolve against that new geometry before presenting the next frame.
        for _ in 0..8 {
            let Some(seam) = self
                .visible_seams()
                .into_iter()
                .find(|seam| seam.path == path && seam.boundary == boundary)
            else {
                break;
            };
            let point = seam_target_point(&seam, position, grab_offset);
            if (seam_center(&seam) - seam_axis_at(seam.direction, point)).abs() < 0.25 {
                break;
            }
            let target = seam_axis_at(seam.direction, self.screen_to_world_for_seam(point, &seam));
            if !self
                .layout
                .push_seam_to_in_view(&path, boundary, &[], target, metrics, &minimums)
            {
                break;
            }
            changed = true;
        }
        if changed {
            self.arrange();
        }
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
        let modifiers = self.seat.get_keyboard().unwrap().modifier_state();
        let scene = self.base_decoration_scene();
        let tab = (button == 0x110 && unmodified(&modifiers))
            .then(|| {
                scene
                    .tabs
                    .iter()
                    .find(|tab| crate::decorations::contains(tab.rect, position))
            })
            .flatten();
        let bar = (button == 0x110 && unmodified(&modifiers))
            .then(|| {
                scene
                    .groups
                    .iter()
                    .find(|bar| crate::decorations::contains(bar.rect, position))
            })
            .flatten();
        let initial_layout = self.layout.clone();
        let initial_focus = self.focused_window();
        let (source, tab_path, source_rect, source_tab, source_bar) = if let Some(tab) = tab {
            let path = tab.path.clone();
            let parent = path.split_last().map(|(_, parent)| parent);
            let group = scene
                .groups
                .iter()
                .find(|group| Some(group.path.as_slice()) == parent);
            let Some(window) = self.layout.select_tab(&tab.representative) else {
                return false;
            };
            let bounds = group
                .map(|group| group.bounds)
                .or_else(|| {
                    scene
                        .windows
                        .iter()
                        .find(|tile| tile.window == window)
                        .map(|tile| tile.outer)
                })
                .unwrap_or(tab.rect);
            self.arrange();
            self.focus_window(Some(&window), serial);
            (
                window,
                Some(path),
                bounds,
                Some(tab.rect),
                group.map(|group| group.rect),
            )
        } else if let Some(bar) = bar {
            let Some(window) = scene
                .windows
                .iter()
                .find(|tile| self.layout.windows_at(&bar.path).contains(&tile.window))
                .map(|tile| tile.window.clone())
            else {
                return false;
            };
            self.focus_window(Some(&window), serial);
            (window, Some(bar.path.clone()), bar.bounds, None, None)
        } else {
            let Some(tile) = scene
                .windows
                .iter()
                .find(|tile| crate::decorations::contains(tile.outer, position))
            else {
                return false;
            };
            let border = tile.frame_only || !crate::decorations::contains(tile.content, position);
            let content_shortcut =
                !border && button == 0x110 && self.config.input.modifier.matches(&modifiers);
            if !(border && button == 0x110 && unmodified(&modifiers)) && !content_shortcut {
                return false;
            }
            if border {
                tracing::debug!("Starting border layout drag");
            } else {
                tracing::debug!("Starting modified content layout drag");
            }
            self.focus_window(Some(&tile.window), serial);
            (tile.window.clone(), None, tile.outer, None, None)
        };
        let tab_sort = source_tab.and_then(|_| {
            let path = tab_path.as_ref()?;
            let parent = path.split_last()?.1;
            let tabs: Vec<_> = scene
                .tabs
                .iter()
                .filter(|tab| tab.path.split_last().map(|(_, parent)| parent) == Some(parent))
                .collect();
            let source = tabs.iter().position(|tab| tab.path == *path)?;
            Some(TabSorting {
                start: tabs.first()?.rect.x,
                order: (0..tabs.len()).collect(),
                source,
                items: tabs
                    .iter()
                    .map(|tab| (tab.path.clone(), tab.rect.width))
                    .collect(),
            })
        });
        self.pointer_drag = Some(PointerDrag {
            source,
            button,
            tab_path,
            origin: position,
            position,
            moved: false,
            cancelled: false,
            forwarded_press: false,
            initial_layout,
            initial_focus,
            source_rect,
            source_tab,
            source_bar,
            tab_sort,
            activated_at: None,
            pickup: PickupMotion::new(),
            candidate: None,
            candidate_since: Instant::now(),
            settled: None,
            collapsed_layout: None,
        });
        self.camera.wheel_deadline = None;
        self.camera.jump(self.camera.current);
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
                    let mut root = focus.surface.clone();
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
        let source_rect = self
            .base_decoration_scene()
            .windows
            .into_iter()
            .find(|tile| tile.window == window)
            .map(|tile| tile.outer)
            .unwrap_or(Rect {
                x: start.location.x as i32,
                y: start.location.y as i32,
                width: 1,
                height: 1,
            });
        self.pointer_drag = Some(PointerDrag {
            initial_layout: self.layout.clone(),
            initial_focus: self.focused_window(),
            source: window,
            button: 0x110,
            tab_path: None,
            origin: start.location,
            position: start.location,
            moved: false,
            cancelled: false,
            forwarded_press: true,
            source_rect,
            source_tab: None,
            source_bar: None,
            tab_sort: None,
            activated_at: None,
            pickup: PickupMotion::new(),
            candidate: None,
            candidate_since: Instant::now(),
            settled: None,
            collapsed_layout: None,
        });
        self.camera.wheel_deadline = None;
        self.camera.jump(self.camera.current);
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
            if drag.cancelled {
                return;
            }
            let dx = position.x - drag.origin.x;
            let dy = position.y - drag.origin.y;
            drag.moved |= dx * dx + dy * dy >= 36.0;
            drag.position = position;
            if drag
                .source_bar
                .is_some_and(|bar| crate::decorations::contains(bar, position))
                && let Some(sort) = &mut drag.tab_sort
            {
                sort.update(position.x);
            }
            drag.pickup.set_compact(
                !crate::decorations::contains(drag.source_rect, position),
                Instant::now(),
            );
            if drag.moved && drag.activated_at.is_none() {
                drag.activated_at = Some(Instant::now());
            }
        }
        self.advance_layout_drag();
    }

    /// Advance delayed previews even when the pointer is stationary.
    pub(crate) fn advance_layout_drag(&mut self) -> bool {
        let Some(drag) = self
            .pointer_drag
            .as_ref()
            .filter(|drag| drag.moved && !drag.cancelled)
        else {
            return false;
        };
        let next = self.drop_target(drag, drag.position);
        let now = Instant::now();
        let drag = self.pointer_drag.as_mut().unwrap();
        if next.as_ref().map(|(action, _)| action)
            != drag.candidate.as_ref().map(|(action, _)| action)
        {
            drag.candidate = next;
            drag.candidate_since = now;
        }
        let sorting = drag
            .source_bar
            .is_some_and(|bar| crate::decorations::contains(bar, drag.position))
            && drag
                .candidate
                .as_ref()
                .is_some_and(|(_, preview)| preview.reorder);
        if !sorting && now.duration_since(drag.candidate_since) < TARGET_SETTLE {
            return false;
        }
        if drag.candidate.as_ref().map(|(action, _)| action)
            == drag.settled.as_ref().map(|(action, _, _)| action)
        {
            return false;
        }
        drag.settled = drag.candidate.as_ref().and_then(|(action, preview)| {
            let mut layout = self.layout.clone();
            apply_drop(&mut layout, &drag.source, drag.tab_path.as_deref(), action)
                .then(|| (action.clone(), preview.clone(), layout))
        });
        if !sorting && drag.settled.is_some() && drag.collapsed_layout.is_none() {
            let moved = drag
                .tab_path
                .as_deref()
                .map(|path| drag.initial_layout.windows_at(path))
                .unwrap_or_else(|| vec![drag.source.clone()]);
            let mut layout = drag.initial_layout.clone();
            for window in moved {
                layout.remove(&window);
            }
            drag.collapsed_layout = Some(layout);
        }
        true
    }

    pub(crate) fn drag_preview_layout(&self) -> Option<Layout<Window>> {
        let drag = self.pointer_drag.as_ref().filter(|drag| !drag.cancelled)?;
        drag.settled
            .as_ref()
            .map(|(_, _, layout)| layout.clone())
            .or_else(|| drag.collapsed_layout.clone())
    }

    pub(crate) fn dragged_windows(&self) -> Vec<Window> {
        let Some(drag) = self
            .pointer_drag
            .as_ref()
            .filter(|drag| drag.moved && !drag.cancelled)
        else {
            return Vec::new();
        };
        if self.lifted_tab_rect().is_some() {
            return Vec::new();
        }
        drag.tab_path
            .as_deref()
            .map(|path| drag.initial_layout.windows_at(path))
            .unwrap_or_else(|| vec![drag.source.clone()])
    }

    pub(crate) fn drag_source_rect(&self) -> Option<Rect> {
        self.pointer_drag
            .as_ref()
            .filter(|drag| drag.moved && !drag.cancelled)
            .map(|drag| drag.source_rect)
    }

    pub(crate) fn lifted_drag_rect(&self) -> Option<Rect> {
        let drag = self
            .pointer_drag
            .as_ref()
            .filter(|drag| drag.moved && !drag.cancelled)?;
        if self.lifted_tab_rect().is_some() {
            return None;
        }
        Some(lifted_rect(
            drag.source_rect,
            drag.origin,
            drag.position,
            drag.pickup.amount(Instant::now()),
        ))
    }

    pub(crate) fn drag_lifted_tab_identity(&self) -> Option<Vec<Window>> {
        self.lifted_tab_rect()?;
        let drag = self.pointer_drag.as_ref()?;
        Some(drag.initial_layout.windows_at(drag.tab_path.as_deref()?))
    }

    pub(crate) fn lifted_tab_rect(&self) -> Option<(Window, Rect)> {
        let drag = self
            .pointer_drag
            .as_ref()
            .filter(|drag| drag.moved && !drag.cancelled)?;
        let bar = drag.source_bar?;
        if !crate::decorations::contains(bar, drag.position) {
            return None;
        }
        let mut rect = drag.source_tab?;
        rect.x = (f64::from(rect.x) + drag.position.x - drag.origin.x).round() as i32;
        rect.x = rect
            .x
            .clamp(bar.x, (bar.x + bar.width - rect.width).max(bar.x));
        Some((drag.source.clone(), rect))
    }

    pub(crate) fn layout_drag_button(&self) -> Option<u32> {
        self.pointer_drag.as_ref().map(|drag| drag.button)
    }

    pub(crate) fn layout_drag_moved(&self) -> bool {
        self.pointer_drag
            .as_ref()
            .is_some_and(|drag| drag.moved || drag.cancelled)
    }

    pub(crate) fn cancel_layout_drag(&mut self) {
        // Retain the gesture until button release, swallowing the matching release.
        if let Some(drag) = &mut self.pointer_drag {
            if drag.cancelled {
                return;
            }
            drag.cancelled = true;
            drag.settled = None;
            self.layout = drag.initial_layout.clone();
            let focus = drag.initial_focus.clone();
            self.arrange();
            self.focus_window(focus.as_ref(), smithay::utils::SERIAL_COUNTER.next_serial());
        }
    }

    fn drop_target(
        &self,
        drag: &PointerDrag,
        position: Point<f64, Logical>,
    ) -> Option<(DropAction<Window>, DropPreview)> {
        if let (Some(bar), Some(sort)) = (drag.source_bar, drag.tab_sort.as_ref())
            && crate::decorations::contains(bar, position)
        {
            return Some((
                sort.action(),
                DropPreview {
                    rect: sort.slot(bar),
                    target_rect: bar,
                    placement: DropPlacement::Tab,
                    label: "Reorder tab",
                    tab_bar: true,
                    reorder: true,
                },
            ));
        }
        let scene = self.base_decoration_scene();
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
                    if drag.tab_path.as_ref() == Some(&tab.path) {
                        DropAction::Keep
                    } else {
                        DropAction::Reorder {
                            target: tab.path.clone(),
                            before,
                        }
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
                let before = position.x < f64::from(tab.rect.x) + f64::from(tab.rect.width) / 2.0;
                let mut marker = tab.rect;
                marker.width = marker.width.min(4);
                if !before {
                    marker.x += tab.rect.width - marker.width;
                }
                (
                    DropAction::TabGroup(
                        parent.to_vec(),
                        tab.path.last().copied()? + usize::from(!before),
                    ),
                    DropPreview {
                        rect: marker,
                        target_rect: bar.map(|bar| bar.bounds).unwrap_or(tab.rect),
                        placement: DropPlacement::Tab,
                        label: if before {
                            "Insert tab before"
                        } else {
                            "Insert tab after"
                        },
                        tab_bar: true,
                        reorder: true,
                    },
                )
            }
        } else if let Some(bar) = bar {
            // Compact tabs leave usable trailing bar space. It belongs to the
            // exact group represented by this bar, including nested groups.
            (
                DropAction::TabGroup(bar.path.clone(), usize::MAX),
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
            let scene = self.decoration_scene_for_layout(&candidate);
            let panels = scene
                .windows
                .iter()
                .filter(|tile| moved.contains(&tile.window))
                .map(|tile| tile.outer);
            let groups = scene.groups.iter().filter_map(|group| {
                let windows = candidate.windows_at(&group.path);
                (!windows.is_empty() && windows.iter().all(|window| moved.contains(window)))
                    .then_some(group.bounds)
            });
            if let Some(rect) = union_rectangles(panels.chain(groups)) {
                preview.rect = rect;
            }
        }
        Some((action, preview))
    }

    pub(crate) fn drop_preview(&self) -> Option<DropPreview> {
        let drag = self
            .pointer_drag
            .as_ref()
            .filter(|drag| drag.moved && !drag.cancelled)?;
        drag.settled.as_ref().map(|(_, preview, _)| preview.clone())
    }

    pub(crate) fn finish_layout_drag(&mut self, position: Point<f64, Logical>, serial: Serial) {
        let Some(drag) = self.pointer_drag.take() else {
            return;
        };
        tracing::debug!(
            moved = drag.moved,
            cancelled = drag.cancelled,
            "Finishing layout drag"
        );
        let action = if drag.moved && !drag.cancelled {
            self.drop_target(&drag, position).map(|(action, _)| action)
        } else {
            None
        };
        if let Some(action) = action {
            if apply_drop(
                &mut self.layout,
                &drag.source,
                drag.tab_path.as_deref(),
                &action,
            ) {
                self.arrange();
                self.focus_window(Some(&drag.source), serial);
            }
        } else if drag.moved && !drag.cancelled {
            self.layout = drag.initial_layout;
            self.arrange();
            self.focus_window(drag.initial_focus.as_ref(), serial);
        }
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

fn lifted_rect(
    source: Rect,
    origin: Point<f64, Logical>,
    position: Point<f64, Logical>,
    compact: f64,
) -> Rect {
    let fraction = compact.clamp(0.0, 1.0);
    let width =
        f64::from(source.width) + f64::from(source.width.min(380) - source.width) * fraction;
    let height =
        f64::from(source.height) + f64::from(source.height.min(260) - source.height) * fraction;
    let grab_x = (origin.x - f64::from(source.x)) / f64::from(source.width.max(1));
    let grab_y = origin.y - f64::from(source.y);
    let compact_grab_y = grab_y.min(18.0);
    Rect {
        x: (position.x - grab_x * width).round() as i32,
        y: (position.y - grab_y - (compact_grab_y - grab_y) * fraction).round() as i32,
        width: width.round().max(1.0) as i32,
        height: height.round().max(1.0) as i32,
    }
}

#[cfg(test)]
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
    union_rectangles(panels.chain(groups))
}

fn union_rectangles(rectangles: impl Iterator<Item = Rect>) -> Option<Rect> {
    rectangles.reduce(|a, b| {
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

fn seam_center(seam: &SplitSeam) -> f64 {
    match seam.direction {
        SplitDirection::Right => f64::from(seam.rect.x) + f64::from(seam.rect.width) / 2.0,
        SplitDirection::Below => f64::from(seam.rect.y) + f64::from(seam.rect.height) / 2.0,
    }
}

fn seam_axis_at(axis: SplitDirection, point: Point<f64, Logical>) -> f64 {
    match axis {
        SplitDirection::Right => point.x,
        SplitDirection::Below => point.y,
    }
}

fn seam_target_point(
    seam: &SplitSeam,
    position: Point<f64, Logical>,
    grab_offset: f64,
) -> Point<f64, Logical> {
    match seam.direction {
        SplitDirection::Right => (position.x + grab_offset, position.y).into(),
        SplitDirection::Below => (position.x, position.y + grab_offset).into(),
    }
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
    let visible: Vec<_> = rectangles
        .iter()
        .filter(|(_, r)| r.width > 0 && r.height > 0)
        .map(|(window, _)| window.clone())
        .collect();
    layout.reorder_window_in_view(source, direction, &visible)
}

fn apply_drop<T: Clone + PartialEq>(
    layout: &mut Layout<T>,
    source: &T,
    source_path: Option<&[usize]>,
    action: &DropAction<T>,
) -> bool {
    match (source_path, action) {
        (_, DropAction::Keep) => true,
        (Some(path), DropAction::Reorder { target, before }) => {
            layout.reorder_tab_at(path, target, *before)
        }
        (Some(path), DropAction::TabGroup(group, index)) => {
            layout.move_tab_to_tab_group_at(path, group, *index)
        }
        (None, DropAction::TabGroup(group, index)) => {
            layout.move_window_to_tab_group_at(source, group, *index)
        }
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
    fn pickup_motion_reverses_continuously_and_preserves_grab_point() {
        let start = Instant::now();
        let mut pickup = PickupMotion {
            from: 0.0,
            target: 0.0,
            changed_at: start,
        };
        pickup.set_compact(true, start);
        let halfway = start + PICKUP_DURATION / 2;
        let amount = pickup.amount(halfway);
        assert!(amount > 0.0 && amount < 1.0);
        pickup.set_compact(false, halfway);
        assert!((pickup.amount(halfway) - amount).abs() < 1e-12);
        assert_eq!(pickup.amount(halfway + PICKUP_DURATION), 0.0);
        let source = Rect {
            x: 100,
            y: 50,
            width: 800,
            height: 600,
        };
        let origin = (300.0, 60.0).into();
        let position = (900.0, 500.0).into();
        let full = lifted_rect(source, origin, position, 0.0);
        assert_eq!((full.width, full.height), (800, 600));
        assert_eq!((full.x, full.y), (700, 490));
        let compact = lifted_rect(source, origin, position, 1.0);
        assert_eq!((compact.width, compact.height), (380, 260));
        assert_eq!((compact.x, compact.y), (805, 490));
    }

    #[test]
    fn unequal_tabs_reorder_only_after_crossing_neighbours_resting_centres() {
        let mut sort = TabSorting {
            items: vec![(vec![0], 240), (vec![1], 100), (vec![2], 100)],
            order: vec![0, 1, 2],
            source: 0,
            start: 0,
        };
        sort.update(350.0);
        assert_eq!(sort.order, vec![1, 0, 2]);
        sort.update(200.0);
        assert_eq!(sort.order, vec![1, 0, 2]);
        sort.update(40.0);
        assert_eq!(sort.order, vec![0, 1, 2]);
        sort.update(800.0);
        assert_eq!(sort.order, vec![1, 2, 0]);
        assert!(
            matches!(sort.action::<u8>(), DropAction::Reorder { target, before: false } if target == vec![2])
        );
    }

    #[test]
    fn navigation_modifiers_do_not_claim_plain_decoration_drags() {
        use smithay::input::keyboard::ModifiersState;
        let plain = ModifiersState::default();
        assert!(unmodified(&plain));
        for modified in [
            ModifiersState {
                ctrl: true,
                ..plain
            },
            ModifiersState { alt: true, ..plain },
            ModifiersState {
                logo: true,
                ..plain
            },
            ModifiersState {
                shift: true,
                ..plain
            },
        ] {
            assert!(!unmodified(&modified));
        }
    }

    #[test]
    fn incoming_tabs_use_pointer_index_and_whole_group_moves_preserve_contents() {
        let mut layout = Layout::default();
        layout.insert(1, None, SplitDirection::Right);
        layout.insert_tab(2, Some(&1));
        layout.insert(3, Some(&2), SplitDirection::Right);
        layout.insert_tab(4, Some(&3));
        layout.insert(5, Some(&1), SplitDirection::Below);
        layout.select_tab(&3);
        let scene = layout.rectangles_with_tabs(1000, 800, 0, 0, 28);
        let group = scene
            .tab_bars
            .iter()
            .find(|bar| bar.tabs.iter().any(|tab| tab.representative == 3))
            .unwrap();
        let target = group.tabs[0].path[..group.tabs[0].path.len() - 1].to_vec();
        assert!(apply_drop(
            &mut layout,
            &5,
            None,
            &DropAction::TabGroup(target, 0)
        ));
        let scene = layout.rectangles_with_tabs(1000, 800, 0, 0, 28);
        let group = scene
            .tab_bars
            .iter()
            .find(|bar| bar.tabs.iter().any(|tab| tab.representative == 3))
            .unwrap();
        assert_eq!(
            group
                .tabs
                .iter()
                .map(|tab| tab.representative)
                .collect::<Vec<_>>(),
            vec![5, 3, 4]
        );
        let path = group.tabs[0].path[..group.tabs[0].path.len() - 1].to_vec();
        assert!(apply_drop(
            &mut layout,
            &5,
            Some(&path),
            &DropAction::Dock(vec![], DropPlacement::Right)
        ));
        assert_eq!(layout.windows().len(), 5);
        let scene = layout.rectangles_with_tabs(1000, 800, 0, 0, 28);
        assert!(scene.tab_bars.iter().any(|bar| {
            bar.tabs
                .iter()
                .map(|tab| tab.representative)
                .collect::<Vec<_>>()
                == vec![5, 3, 4]
        }));
    }

    #[test]
    fn seam_drag_preserves_the_grab_offset_on_both_axes() {
        let seam = SplitSeam {
            path: vec![],
            boundary: 0,
            available: 800,
            ratio: 5000,
            direction: SplitDirection::Right,
            rect: Rect {
                x: 490,
                y: 20,
                width: 16,
                height: 600,
            },
            bounds: Rect {
                x: 10,
                y: 20,
                width: 816,
                height: 600,
            },
        };
        let origin = (491.0, 100.0).into();
        let offset = seam_center(&seam) - seam_axis_at(seam.direction, origin);
        assert_eq!(
            seam_target_point(&seam, origin, offset),
            (498.0, 100.0).into()
        );
        assert_eq!(
            seam_target_point(&seam, (531.0, 100.0).into(), offset),
            (538.0, 100.0).into()
        );
        let moved = SplitSeam {
            rect: Rect {
                x: 700,
                ..seam.rect
            },
            ..seam.clone()
        };
        assert_eq!(
            seam_target_point(&moved, (531.0, 100.0).into(), offset),
            (538.0, 100.0).into()
        );
        let vertical = SplitSeam {
            direction: SplitDirection::Below,
            ..seam
        };
        assert_eq!(
            seam_target_point(&vertical, (10.0, 120.0).into(), 7.0),
            (10.0, 127.0).into()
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
    fn keyboard_keeps_panel_sizes_while_mouse_docking_redistributes_shares() {
        let mut layout = Layout::default();
        for id in 1..=4 {
            layout.insert(id, Some(&(id - 1)), SplitDirection::Right);
        }
        layout.set_split_weights(&[], &[0.1, 0.2, 0.3, 0.4]);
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
        let keyboard = layout.rectangles(800, 600, 0);
        assert_eq!(
            keyboard
                .iter()
                .map(|(id, r)| (*id, r.width))
                .collect::<Vec<_>>(),
            [(1, 80), (2, 160), (4, 320), (3, 240)]
        );
        let pointer = pointer.rectangles(800, 600, 0);
        assert_eq!(
            pointer.iter().find(|(id, _)| *id == 4).unwrap().1.width,
            200
        );
        assert!(move_toward(
            &mut layout,
            &4,
            FocusDirection::Right,
            &keyboard
        ));
        assert_eq!(layout.rectangles(800, 600, 0), scene.windows);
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
                scene.tab_bars[1].tabs[0].path[..scene.tab_bars[1].tabs[0].path.len() - 1].to_vec(),
                0,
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
