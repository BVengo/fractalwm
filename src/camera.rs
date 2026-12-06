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
        Self {
            x: f64::from(rect.x - bounds.x) / f64::from(bounds.width.max(1)),
            y: f64::from(rect.y - bounds.y) / f64::from(bounds.height.max(1)),
            width: f64::from(rect.width.max(1)) / f64::from(bounds.width.max(1)),
            height: f64::from(rect.height.max(1)) / f64::from(bounds.height.max(1)),
        }
    }

    pub(crate) fn project(self, rect: Rect, bounds: Rect) -> Rect {
        let r = Self::from_rect(rect, bounds);
        let x = f64::from(bounds.x) + (r.x - self.x) / self.width * f64::from(bounds.width);
        let y = f64::from(bounds.y) + (r.y - self.y) / self.height * f64::from(bounds.height);
        let right = x + r.width / self.width * f64::from(bounds.width);
        let bottom = y + r.height / self.height * f64::from(bounds.height);
        Rect {
            x: x.round() as i32,
            y: y.round() as i32,
            width: (right.round() - x.round()).max(1.0) as i32,
            height: (bottom.round() - y.round()).max(1.0) as i32,
        }
    }

    pub(crate) fn pan(&mut self, dx: f64, dy: f64, bounds: Rect) {
        self.x -= dx / f64::from(bounds.width.max(1)) * self.width;
        self.y -= dy / f64::from(bounds.height.max(1)) * self.height;
        self.constrain();
    }

    pub(crate) fn scale_at(&mut self, factor: f64, point: Point<f64, Logical>, bounds: Rect) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let px = ((point.x - f64::from(bounds.x)) / f64::from(bounds.width.max(1))).clamp(0.0, 1.0);
        let py =
            ((point.y - f64::from(bounds.y)) / f64::from(bounds.height.max(1))).clamp(0.0, 1.0);
        let width = (self.width / factor).clamp(0.01, 1.35);
        let height = (self.height / factor).clamp(0.01, 1.35);
        self.x += (self.width - width) * px;
        self.y += (self.height - height) * py;
        self.width = width;
        self.height = height;
        self.constrain();
    }

    fn constrain(&mut self) {
        self.x = self
            .x
            .clamp(-self.width * 0.3, (1.0 - self.width * 0.7).max(0.0));
        self.y = self
            .y
            .clamp(-self.height * 0.3, (1.0 - self.height * 0.7).max(0.0));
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
    pub button: u32,
    pub pinch_scale: f64,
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
        let t = (now.saturating_sub(start).as_secs_f64() / 0.24).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - t).powi(3);
        let lerp = |a, b| a + (b - a) * eased;
        self.current = CameraRect {
            x: lerp(self.from.x, self.target.x),
            y: lerp(self.from.y, self.target.y),
            width: lerp(self.from.width, self.target.width),
            height: lerp(self.from.height, self.target.height),
        };
        if t >= 1.0 {
            self.current = self.target;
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
        layout: &fractal_core::Layout<smithay::desktop::Window>,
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
        let bounds = self.layout_bounds();
        let c = self.camera.current;
        (
            f64::from(bounds.x)
                + c.x * f64::from(bounds.width)
                + (position.x - f64::from(bounds.x)) * c.width,
            f64::from(bounds.y)
                + c.y * f64::from(bounds.height)
                + (position.y - f64::from(bounds.y)) * c.height,
        )
            .into()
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
        if let Some(gesture) = self.camera.gesture.take()
            && cancel
        {
            self.camera.jump(gesture.initial);
        }
        self.camera.wheel_deadline = None;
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
            button,
            pinch_scale: 1.0,
        });
        true
    }

    pub(crate) fn update_camera_drag(&mut self, point: Point<f64, Logical>) {
        let bounds = self.layout_bounds();
        if let Some(gesture) = &mut self.camera.gesture {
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
            && gesture.button == 0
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
                button: 0,
                pinch_scale: distance,
            });
        }
    }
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
