use std::time::Duration;

use fractal_core::Rect;
use smithay::utils::{Logical, Point};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CameraRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Default for CameraRect {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        }
    }
}

impl CameraRect {
    pub(crate) fn from_rect(rect: Rect, bounds: Rect) -> Self {
        crate::policy::behavior::query(fractal_core::desktop::CameraFrame { rect, bounds }).into()
    }
    pub(crate) fn project(self, rect: Rect, bounds: Rect) -> Rect {
        crate::policy::behavior::query(fractal_core::desktop::CameraProject {
            camera: self.into(),
            rect,
            bounds,
        })
    }

    pub(crate) fn pan(&mut self, dx: f64, dy: f64, bounds: Rect) {
        *self = crate::policy::behavior::query(fractal_core::desktop::CameraPan {
            camera: (*self).into(),
            delta: (dx, dy).into(),
            bounds,
        })
        .into();
    }
    pub(crate) fn scale_at(&mut self, factor: f64, point: Point<f64, Logical>, bounds: Rect) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        *self = crate::policy::behavior::query(fractal_core::desktop::CameraScale {
            camera: (*self).into(),
            factor,
            point: (point.x, point.y).into(),
            bounds,
        })
        .into();
    }
}

impl From<CameraRect> for fractal_core::desktop::CameraRect {
    fn from(c: CameraRect) -> Self {
        Self {
            x: c.x,
            y: c.y,
            width: c.width,
            height: c.height,
        }
    }
}
impl From<fractal_core::desktop::CameraRect> for CameraRect {
    fn from(c: fractal_core::desktop::CameraRect) -> Self {
        Self {
            x: c.x,
            y: c.y,
            width: c.width,
            height: c.height,
        }
    }
}

#[derive(Default)]
pub(crate) struct Camera {
    pub current: CameraRect,
    pub target: CameraRect,
    from: CameraRect,
    started: Option<Duration>,
    pub gesture: Option<CameraGesture>,
    pub wheel_deadline: Option<Duration>,
    pub touches: Vec<(i32, Point<f64, Logical>)>,
}

pub(crate) struct CameraGesture {
    pub origin: Point<f64, Logical>,
    pub last: Point<f64, Logical>,
    pub scale: bool,
    pub initial: CameraRect,
    pub kind: CameraGestureKind,
    pub pinch_scale: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CameraGestureKind {
    Mouse(u32),
    Touch,
    Pinch,
    FocusSwipe,
    OverviewSwipe,
}

impl Camera {
    /// Touchpad deltas belong to their gesture, never to pointer motion.
    pub(crate) fn update_touchpad(
        &mut self,
        kind: CameraGestureKind,
        delta: Point<f64, Logical>,
        scale: f64,
        bounds: Rect,
    ) {
        let Some(gesture) = &mut self.gesture else {
            return;
        };
        if gesture.kind != kind {
            return;
        }
        if matches!(
            kind,
            CameraGestureKind::FocusSwipe | CameraGestureKind::OverviewSwipe
        ) {
            gesture.last += delta;
            return;
        }
        let (camera, last, pinch_scale) =
            crate::policy::behavior::query(fractal_core::desktop::GestureMotion {
                camera: self.current.into(),
                pinch: kind == CameraGestureKind::Pinch,
                delta: (delta.x, delta.y).into(),
                scale,
                last: (gesture.last.x, gesture.last.y).into(),
                pinch_scale: gesture.pinch_scale,
                bounds,
            });
        self.current = camera.into();
        gesture.last = (last.x, last.y).into();
        gesture.pinch_scale = pinch_scale;
        self.target = self.current;
    }
}

impl Camera {
    pub(crate) fn retarget(&mut self, target: CameraRect, now: Duration) {
        if self.target == target {
            return;
        }
        self.from = self.current;
        self.target = target;
        self.started = Some(now);
    }

    pub(crate) fn moving(&self) -> bool {
        self.started.is_some() || self.gesture.is_some() || self.wheel_deadline.is_some()
    }

    pub(crate) fn advance(&mut self, now: Duration) -> bool {
        let Some(start) = self.started else {
            return false;
        };
        let (current, finished) =
            crate::policy::behavior::query(fractal_core::desktop::CameraAnimation {
                from: self.from.into(),
                target: self.target.into(),
                elapsed: now.saturating_sub(start).as_secs_f64(),
            });
        self.current = current.into();
        if finished {
            self.started = None;
        }
        true
    }

    pub(crate) fn jump(&mut self, rect: CameraRect) {
        self.current = rect;
        self.target = rect;
        self.started = None;
    }
}

pub(crate) fn remap(rect: Rect, from: Rect, to: Rect) -> Rect {
    let x = f64::from(to.x)
        + f64::from(rect.x - from.x) / f64::from(from.width.max(1)) * f64::from(to.width);
    let y = f64::from(to.y)
        + f64::from(rect.y - from.y) / f64::from(from.height.max(1)) * f64::from(to.height);
    Rect {
        x: x.round() as i32,
        y: y.round() as i32,
        width: (f64::from(rect.width) / f64::from(from.width.max(1)) * f64::from(to.width))
            .round()
            .max(1.0) as i32,
        height: (f64::from(rect.height) / f64::from(from.height.max(1)) * f64::from(to.height))
            .round()
            .max(1.0) as i32,
    }
}

impl crate::Compositor {
    pub(crate) fn output_rect(&self) -> Rect {
        self.space
            .outputs()
            .next()
            .and_then(|output| self.space.output_geometry(output))
            .map(|r| Rect {
                x: r.loc.x,
                y: r.loc.y,
                width: r.size.w,
                height: r.size.h,
            })
            .unwrap_or(Rect {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            })
    }

    pub(crate) fn layout_bounds(&self) -> Rect {
        let output = self.output_rect();
        let margin = self
            .config
            .appearance
            .margin
            .max(0)
            .min((output.width.min(output.height) - 1).max(0) / 2);
        Rect {
            x: output.x + margin,
            y: output.y + margin,
            width: (output.width - margin * 2).max(1),
            height: (output.height - margin * 2).max(1),
        }
    }

    pub(crate) fn layout_metrics(&self) -> fractal_core::LayoutMetrics {
        let output = self.output_rect();
        let a = &self.config.appearance;
        fractal_core::LayoutMetrics {
            width: output.width,
            height: output.height,
            margin: a.margin,
            gap: a.gap,
            tab_height: a.tab_height,
        }
    }

    pub(crate) fn window_minimums(&self) -> Vec<(smithay::desktop::Window, (i32, i32))> {
        use smithay::wayland::{compositor::with_states, shell::xdg::SurfaceCachedState};
        self.layout
            .windows()
            .into_iter()
            .map(|window| {
                let min = window
                    .toplevel()
                    .map(|toplevel| {
                        with_states(toplevel.wl_surface(), |states| {
                            states
                                .cached_state
                                .get::<SurfaceCachedState>()
                                .current()
                                .min_size
                        })
                    })
                    .unwrap_or_default();
                (
                    window,
                    crate::sizing::layout_minimum(
                        (min.w, min.h),
                        self.config.appearance.border_width,
                    ),
                )
            })
            .collect()
    }

    pub(crate) fn world_scene(
        &self,
        layout: &crate::policy::Layout<smithay::desktop::Window>,
    ) -> fractal_core::LayoutScene<smithay::desktop::Window> {
        layout.rectangles_with_minimums(self.layout_metrics(), &self.window_minimums())
    }

    fn desired_camera(&self) -> CameraRect {
        if self.navigation.current().is_empty() || self.fullscreen_window.is_some() {
            return CameraRect::default();
        }
        let scene = self.world_scene(&self.layout);
        let target = self
            .layout
            .frame_targets_from_scene(&scene)
            .into_iter()
            .filter(|target| {
                self.navigation
                    .current()
                    .iter()
                    .all(|id| target.windows.contains(id))
            })
            .min_by_key(|target| target.windows.len());
        target
            .map(|t| CameraRect::from_rect(t.rect, self.layout_bounds()))
            .unwrap_or_default()
    }

    pub(crate) fn retarget_camera(&mut self) {
        if self.camera.gesture.is_none()
            && self.camera.wheel_deadline.is_none()
            && self.seam_drag.is_none()
            && self.region_selection.is_none()
            && self.pointer_drag.is_none()
        {
            let target = self.desired_camera();
            self.camera.retarget(target, self.start_time.elapsed());
        }
    }

    pub(crate) fn frame_targets_on_screen(
        &self,
    ) -> Vec<fractal_core::FrameTarget<smithay::desktop::Window>> {
        let scene = self.world_scene(&self.layout);
        let bounds = self.layout_bounds();
        self.layout
            .frame_targets_from_scene(&scene)
            .into_iter()
            .map(|mut target| {
                target.rect = self.camera.current.project(target.rect, bounds);
                target
            })
            .collect()
    }

    pub(crate) fn screen_to_world(&self, position: Point<f64, Logical>) -> Point<f64, Logical> {
        let point = crate::policy::behavior::query(fractal_core::desktop::ScreenToWorld {
            camera: self.camera.current.into(),
            point: (position.x, position.y).into(),
            bounds: self.layout_bounds(),
        });
        (point.x, point.y).into()
    }

    pub(crate) fn layout_seams(&self) -> Vec<fractal_core::SplitSeam> {
        let mut seams = self.base_decoration_scene().seams;
        seams.retain(|seam| crate::decorations::intersects(seam.rect, self.output_rect()));
        seams
    }

    pub(crate) fn screen_to_world_for_seam(
        &self,
        position: Point<f64, Logical>,
        seam: &fractal_core::SplitSeam,
    ) -> Point<f64, Logical> {
        self.world_scene(&self.layout)
            .seams
            .into_iter()
            .find(|world| world.path == seam.path && world.boundary == seam.boundary)
            .map(|world| {
                (
                    f64::from(world.bounds.x)
                        + (position.x - f64::from(seam.bounds.x)) * f64::from(world.bounds.width)
                            / f64::from(seam.bounds.width.max(1)),
                    f64::from(world.bounds.y)
                        + (position.y - f64::from(seam.bounds.y)) * f64::from(world.bounds.height)
                            / f64::from(seam.bounds.height.max(1)),
                )
                    .into()
            })
            .unwrap_or_else(|| self.screen_to_world(position))
    }

    pub(crate) fn finish_camera_gesture(&mut self, cancel: bool, serial: smithay::utils::Serial) {
        let gesture = self.camera.gesture.take();
        self.camera.wheel_deadline = None;
        if let Some(gesture) = &gesture {
            if cancel {
                self.camera.jump(gesture.initial);
            } else if matches!(
                gesture.kind,
                CameraGestureKind::FocusSwipe | CameraGestureKind::OverviewSwipe
            ) {
                let delta = gesture.last - gesture.origin;
                let kind = if gesture.kind == CameraGestureKind::FocusSwipe {
                    fractal_core::desktop::SwipeKind::Focus
                } else {
                    fractal_core::desktop::SwipeKind::Overview
                };
                match crate::policy::behavior::query(fractal_core::desktop::SwipeEffect {
                    kind,
                    delta: (delta.x, delta.y).into(),
                }) {
                    Some(fractal_core::desktop::GestureEffect::Focus(direction)) => {
                        self.swipe_focus(direction, serial)
                    }
                    Some(fractal_core::desktop::GestureEffect::Overview(enabled)) => {
                        self.set_overview(enabled, serial)
                    }
                    None => {}
                }
                self.retarget_camera();
                self.arrange();
                return;
            }
        }
        let bounds = self.layout_bounds();
        let current = self.camera.current;
        let rect = Rect {
            x: bounds.x + (current.x * f64::from(bounds.width)).round() as i32,
            y: bounds.y + (current.y * f64::from(bounds.height)).round() as i32,
            width: (current.width * f64::from(bounds.width)).round().max(1.0) as i32,
            height: (current.height * f64::from(bounds.height)).round().max(1.0) as i32,
        };
        if !cancel
            && let Some(target) = self
                .layout
                .frame_targets_from_scene(&self.world_scene(&self.layout))
                .into_iter()
                .min_by(|a, b| a.fit_score(rect).total_cmp(&b.fit_score(rect)))
        {
            self.frame_region(self.camera.current.project(target.rect, bounds), serial);
        }
        self.retarget_camera();
        self.arrange();
    }

    pub(crate) fn advance_visuals(&mut self) {
        crate::policy::behavior::begin_frame();
        self.poll_host_build();
        if let Ok(appearance) = self.config.live_appearance()
            && appearance != self.config.appearance
        {
            let scheme_changed = appearance.color_scheme != self.config.appearance.color_scheme;
            self.config.appearance = appearance;
            tracing::debug!("Appearance updated from live behavior");
            if self.native_session && scheme_changed {
                crate::appearance::apply(self.config.appearance.color_scheme);
            }
            self.arrange();
        }
        let now = self.start_time.elapsed();
        if self
            .camera
            .wheel_deadline
            .is_some_and(|deadline| now >= deadline)
        {
            self.finish_camera_gesture(false, smithay::utils::SERIAL_COUNTER.next_serial());
        }
        self.camera.advance(now);
        if self.advance_layout_drag() {
            self.arrange();
        }
        let scene = self.desired_decoration_scene();
        self.scene_motion.sync(
            scene.motion_targets(),
            now,
            !self.camera.moving() && self.seam_drag.is_none(),
        );
    }

    pub(crate) fn begin_camera_drag(&mut self, button: u32) -> bool {
        let keyboard = self.seat.get_keyboard().unwrap();
        let mut modifiers = keyboard.modifier_state();
        let scale = modifiers.shift;
        modifiers.shift = false;
        if button != 0x112
            || !self.config.input.modifier.matches(&modifiers)
            || keyboard.is_grabbed()
            || self.seat.get_pointer().unwrap().is_grabbed()
            || self.pointer_drag.is_some()
            || self.seam_drag.is_some()
            || self.region_selection.is_some()
            || self.fullscreen_window.is_some()
            || self.camera.gesture.is_some()
        {
            return false;
        }
        let point = self.seat.get_pointer().unwrap().current_location();
        let initial = self.camera.current;
        self.camera.jump(initial);
        self.camera.wheel_deadline = None;
        self.camera.gesture = Some(CameraGesture {
            origin: point,
            last: point,
            scale,
            initial,
            kind: CameraGestureKind::Mouse(button),
            pinch_scale: 1.0,
        });
        true
    }

    pub(crate) fn update_camera_drag(&mut self, point: Point<f64, Logical>) {
        let bounds = self.layout_bounds();
        if let Some(gesture) = &mut self.camera.gesture
            && matches!(gesture.kind, CameraGestureKind::Mouse(_))
        {
            let dx = point.x - gesture.last.x;
            let dy = point.y - gesture.last.y;
            if gesture.scale {
                self.camera
                    .current
                    .scale_at((-dy / 240.0).exp(), gesture.origin, bounds);
            } else {
                self.camera.current.pan(dx, dy, bounds);
            }
            gesture.last = point;
            self.camera.target = self.camera.current;
        }
    }

    pub(crate) fn update_touch_camera(&mut self, slot: i32, point: Point<f64, Logical>) {
        if let Some((_, position)) = self.camera.touches.iter_mut().find(|(id, _)| *id == slot) {
            *position = point;
        } else {
            self.camera.touches.push((slot, point));
        }
        if self.camera.touches.len() != 2
            || self.pointer_drag.is_some()
            || self.seam_drag.is_some()
            || self.region_selection.is_some()
            || self.fullscreen_window.is_some()
            || self.seat.get_pointer().unwrap().is_grabbed()
            || self.seat.get_keyboard().unwrap().is_grabbed()
        {
            return;
        }
        let (center, distance) = touch_geometry(self.camera.touches[0].1, self.camera.touches[1].1);
        let bounds = self.layout_bounds();
        if let Some(gesture) = &mut self.camera.gesture
            && gesture.kind == CameraGestureKind::Touch
        {
            self.camera
                .current
                .scale_at(distance / gesture.pinch_scale, gesture.last, bounds);
            self.camera
                .current
                .pan(center.x - gesture.last.x, center.y - gesture.last.y, bounds);
            self.camera.target = self.camera.current;
            gesture.last = center;
            gesture.pinch_scale = distance;
        } else if self.camera.gesture.is_none() {
            let initial = self.camera.current;
            self.camera.jump(initial);
            self.camera.wheel_deadline = None;
            self.camera.gesture = Some(CameraGesture {
                origin: center,
                last: center,
                scale: true,
                initial,
                kind: CameraGestureKind::Touch,
                pinch_scale: distance,
            });
        }
    }

    pub(crate) fn begin_touchpad_camera(&mut self, kind: CameraGestureKind) {
        // A native gesture can be recognized after initial two-finger axis
        // motion. Discard that tentative swipe without changing focus.
        if self
            .camera
            .gesture
            .as_ref()
            .is_some_and(|gesture| gesture.kind == CameraGestureKind::FocusSwipe)
        {
            self.finish_camera_gesture(true, smithay::utils::SERIAL_COUNTER.next_serial());
        }
        let pointer = self.seat.get_pointer().unwrap();
        if pointer.is_grabbed()
            || self.seat.get_keyboard().unwrap().is_grabbed()
            || self.pointer_drag.is_some()
            || self.region_selection.is_some()
            || self.seam_drag.is_some()
            || self.fullscreen_window.is_some()
            || self.camera.gesture.is_some()
            || !self.camera.touches.is_empty()
        {
            return;
        }
        let point = pointer.current_location();
        let initial = self.camera.current;
        self.camera.jump(initial);
        self.camera.wheel_deadline = None;
        self.camera.gesture = Some(CameraGesture {
            origin: point,
            last: point,
            scale: kind == CameraGestureKind::Pinch,
            initial,
            kind,
            pinch_scale: 1.0,
        });
    }
}

/// Small movements are jitter; a completed swipe chooses its dominant axis.
#[cfg(test)]
fn swipe_direction(delta: Point<f64, Logical>) -> Option<fractal_core::FocusDirection> {
    crate::policy::behavior::query(fractal_core::desktop::SwipeDirection {
        delta: (delta.x, delta.y).into(),
    })
}

fn touch_geometry(a: Point<f64, Logical>, b: Point<f64, Logical>) -> (Point<f64, Logical>, f64) {
    (
        ((a.x + b.x) / 2.0, (a.y + b.y) / 2.0).into(),
        (a.x - b.x).hypot(a.y - b.y).max(1.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touchpad_camera(kind: CameraGestureKind) -> Camera {
        Camera {
            gesture: Some(CameraGesture {
                origin: (200.0, 100.0).into(),
                last: (200.0, 100.0).into(),
                scale: kind == CameraGestureKind::Pinch,
                initial: CameraRect::default(),
                kind,
                pinch_scale: 1.0,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn navigation_swipes_accumulate_without_panning_or_scaling() {
        for kind in [
            CameraGestureKind::FocusSwipe,
            CameraGestureKind::OverviewSwipe,
        ] {
            let mut camera = touchpad_camera(kind);
            let bounds = Rect {
                x: 0,
                y: 0,
                width: 1000,
                height: 800,
            };
            camera.update_touchpad(CameraGestureKind::Pinch, (100.0, 80.0).into(), 2.0, bounds);
            assert_eq!(camera.gesture.as_ref().unwrap().last, (200.0, 100.0).into());
            camera.update_touchpad(kind, (20.0, -15.0).into(), 1.0, bounds);
            let gesture = camera.gesture.as_ref().unwrap();
            assert_eq!(swipe_direction(gesture.last - gesture.origin), None);
            camera.update_touchpad(kind, (30.0, -15.0).into(), 1.0, bounds);
            let gesture = camera.gesture.as_ref().unwrap();
            assert_eq!(
                swipe_direction(gesture.last - gesture.origin),
                Some(fractal_core::FocusDirection::Right)
            );
            assert_eq!(camera.current, CameraRect::default());
            assert_eq!(camera.target, camera.current);
        }
    }

    #[test]
    fn swipe_directions_ignore_jitter_and_choose_the_dominant_axis() {
        use fractal_core::FocusDirection::*;
        for (delta, expected) in [
            ((-39.0, 39.0), None),
            ((-80.0, 20.0), Some(Left)),
            ((80.0, -20.0), Some(Right)),
            ((20.0, -80.0), Some(Up)),
            ((-20.0, 80.0), Some(Down)),
        ] {
            assert_eq!(swipe_direction(delta.into()), expected);
        }
    }

    #[test]
    fn moving_pinch_scales_around_its_updated_center_using_cumulative_scale() {
        let mut camera = touchpad_camera(CameraGestureKind::Pinch);
        let bounds = Rect {
            x: 0,
            y: 0,
            width: 1000,
            height: 800,
        };
        camera.update_touchpad(CameraGestureKind::Pinch, (50.0, 50.0).into(), 2.0, bounds);
        camera.update_touchpad(CameraGestureKind::Pinch, (50.0, 50.0).into(), 4.0, bounds);
        assert_eq!(camera.current.width, 0.25);
        assert_eq!(camera.current.height, 0.25);
        let anchor = Rect {
            x: 200,
            y: 100,
            width: 1,
            height: 1,
        };
        let projected = camera.current.project(anchor, bounds);
        assert_eq!((projected.x, projected.y), (300, 200));
        assert_eq!(camera.target, camera.current);
    }

    #[test]
    fn projection_frames_region_without_changing_world_geometry() {
        let bounds = Rect {
            x: 10,
            y: 10,
            width: 1000,
            height: 800,
        };
        let tile = Rect {
            x: 510,
            y: 10,
            width: 500,
            height: 400,
        };
        let camera = CameraRect::from_rect(tile, bounds);
        assert_eq!(camera.project(tile, bounds), bounds);
        assert_eq!(
            camera
                .project(
                    Rect {
                        x: 10,
                        y: 10,
                        width: 500,
                        height: 400
                    },
                    bounds
                )
                .x,
            -990
        );
    }
    #[test]
    fn interrupted_animation_starts_at_current_position_and_settles_exactly() {
        let mut camera = Camera::default();
        let target = CameraRect {
            x: 0.5,
            width: 0.5,
            ..Default::default()
        };
        camera.retarget(target, Duration::ZERO);
        camera.advance(Duration::from_millis(120));
        let halfway = camera.current;
        assert!(halfway.x > 0.0 && halfway.x < 0.5);
        camera.retarget(CameraRect::default(), Duration::from_millis(120));
        camera.advance(Duration::from_millis(120));
        assert_eq!(camera.current, halfway);
        camera.advance(Duration::from_secs(1));
        assert_eq!(camera.current, CameraRect::default());
        assert!(!camera.moving());
    }
    #[test]
    fn pinch_keeps_anchor_and_bounds_overshoot() {
        let mut camera = CameraRect::default();
        let bounds = Rect {
            x: 0,
            y: 0,
            width: 1000,
            height: 800,
        };
        camera.scale_at(2.0, (250.0, 200.0).into(), bounds);
        assert_eq!(camera.x, 0.125);
        assert_eq!(camera.y, 0.125);
        camera.pan(1e6, -1e6, bounds);
        assert_eq!(camera.x, -0.15);
        assert_eq!(camera.y, 0.65);
    }

    #[test]
    fn two_finger_motion_separates_translation_from_scaling() {
        let (center, distance) = touch_geometry((100.0, 100.0).into(), (300.0, 100.0).into());
        let (next_center, next_distance) =
            touch_geometry((50.0, 150.0).into(), (450.0, 150.0).into());
        let mut camera = CameraRect::default();
        let bounds = Rect {
            x: 0,
            y: 0,
            width: 1000,
            height: 800,
        };
        camera.scale_at(next_distance / distance, center, bounds);
        camera.pan(next_center.x - center.x, next_center.y - center.y, bounds);
        assert!((camera.width - 0.5).abs() < 1e-12);
        let world = Rect {
            x: 200,
            y: 100,
            width: 1,
            height: 1,
        };
        let screen = camera.project(world, bounds);
        assert_eq!((screen.x, screen.y), (250, 150));
    }
}
