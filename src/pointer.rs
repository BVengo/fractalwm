use crate::Compositor;
use smithay::{
    desktop::Window,
    input::{Seat, pointer::*},
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::{IsAlive, Logical, Point, Serial},
    wayland::seat::WaylandFocus,
};
use std::borrow::Cow;

#[derive(Clone, Debug)]
pub struct PointerSurface {
    pub surface: WlSurface,
    pub scale: f64,
    pub root: Option<Window>,
    pub offset: Point<f64, Logical>,
    pub origin: Point<f64, Logical>,
}

impl PartialEq for PointerSurface {
    fn eq(&self, other: &Self) -> bool {
        self.surface == other.surface
    }
}
impl IsAlive for PointerSurface {
    fn alive(&self) -> bool {
        self.surface.is_alive()
    }
}
impl WaylandFocus for PointerSurface {
    fn wl_surface(&self) -> Option<Cow<'_, WlSurface>> {
        Some(Cow::Borrowed(&self.surface))
    }
}
impl From<WlSurface> for PointerSurface {
    fn from(surface: WlSurface) -> Self {
        Self {
            surface,
            scale: 1.0,
            root: None,
            offset: (0.0, 0.0).into(),
            origin: (0.0, 0.0).into(),
        }
    }
}
#[derive(Clone, Copy)]
struct SurfaceTransform {
    origin: Point<f64, Logical>,
    scale: f64,
}

impl SurfaceTransform {
    fn for_content(
        content: fractal_core::Rect,
        geometry: fractal_core::Rect,
        offset: Point<f64, Logical>,
    ) -> Self {
        let scale = (f64::from(content.width.max(1)) / f64::from(geometry.width.max(1)))
            .max(f64::from(content.height.max(1)) / f64::from(geometry.height.max(1)));
        Self {
            origin: (
                (f64::from(content.x) - f64::from(geometry.x) * scale).round() + offset.x * scale,
                (f64::from(content.y) - f64::from(geometry.y) * scale).round() + offset.y * scale,
            )
                .into(),
            scale,
        }
    }

    fn event_location(
        self,
        local: Point<f64, Logical>,
        focus_origin: Point<f64, Logical>,
    ) -> Point<f64, Logical> {
        let global = local + focus_origin;
        (
            (global.x - self.origin.x) / self.scale,
            (global.y - self.origin.y) / self.scale,
        )
            .into()
    }

    fn vector(self, delta: Point<f64, Logical>) -> Point<f64, Logical> {
        (delta.x / self.scale, delta.y / self.scale).into()
    }
}

impl PointerSurface {
    fn transform(&self, data: &Compositor) -> SurfaceTransform {
        if let Some(root) = &self.root
            && let Some(tile) = data
                .decoration_scene()
                .windows
                .into_iter()
                .find(|tile| tile.window == *root)
        {
            let geometry = root.geometry();
            return SurfaceTransform::for_content(
                tile.content,
                fractal_core::Rect {
                    x: geometry.loc.x,
                    y: geometry.loc.y,
                    width: geometry.size.w,
                    height: geometry.size.h,
                },
                self.offset,
            );
        }
        SurfaceTransform {
            origin: self.origin,
            scale: if self.scale.is_finite() && self.scale > 0.0 {
                self.scale
            } else {
                1.0
            },
        }
    }
}

impl PointerTarget<Compositor> for PointerSurface {
    fn enter(&self, seat: &Seat<Compositor>, data: &mut Compositor, event: &MotionEvent) {
        let event = MotionEvent {
            location: self
                .transform(data)
                .event_location(event.location, self.origin),
            ..*event
        };
        PointerTarget::enter(&self.surface, seat, data, &event);
    }
    fn motion(&self, seat: &Seat<Compositor>, data: &mut Compositor, event: &MotionEvent) {
        let event = MotionEvent {
            location: self
                .transform(data)
                .event_location(event.location, self.origin),
            ..*event
        };
        PointerTarget::motion(&self.surface, seat, data, &event);
    }
    fn relative_motion(
        &self,
        seat: &Seat<Compositor>,
        data: &mut Compositor,
        event: &RelativeMotionEvent,
    ) {
        let transform = self.transform(data);
        let event = RelativeMotionEvent {
            delta: transform.vector(event.delta),
            delta_unaccel: transform.vector(event.delta_unaccel),
            ..*event
        };
        PointerTarget::relative_motion(&self.surface, seat, data, &event);
    }
    fn button(&self, seat: &Seat<Compositor>, data: &mut Compositor, event: &ButtonEvent) {
        PointerTarget::button(&self.surface, seat, data, event);
    }
    fn gesture_swipe_begin(
        &self,
        seat: &Seat<Compositor>,
        data: &mut Compositor,
        event: &GestureSwipeBeginEvent,
    ) {
        PointerTarget::gesture_swipe_begin(&self.surface, seat, data, event);
    }
    fn gesture_swipe_update(
        &self,
        seat: &Seat<Compositor>,
        data: &mut Compositor,
        event: &GestureSwipeUpdateEvent,
    ) {
        let mut event = event.clone();
        event.delta = self.transform(data).vector(event.delta);
        PointerTarget::gesture_swipe_update(&self.surface, seat, data, &event);
    }
    fn gesture_swipe_end(
        &self,
        seat: &Seat<Compositor>,
        data: &mut Compositor,
        event: &GestureSwipeEndEvent,
    ) {
        PointerTarget::gesture_swipe_end(&self.surface, seat, data, event);
    }
    fn gesture_pinch_begin(
        &self,
        seat: &Seat<Compositor>,
        data: &mut Compositor,
        event: &GesturePinchBeginEvent,
    ) {
        PointerTarget::gesture_pinch_begin(&self.surface, seat, data, event);
    }
    fn gesture_pinch_update(
        &self,
        seat: &Seat<Compositor>,
        data: &mut Compositor,
        event: &GesturePinchUpdateEvent,
    ) {
        let mut event = event.clone();
        event.delta = self.transform(data).vector(event.delta);
        PointerTarget::gesture_pinch_update(&self.surface, seat, data, &event);
    }
    fn gesture_pinch_end(
        &self,
        seat: &Seat<Compositor>,
        data: &mut Compositor,
        event: &GesturePinchEndEvent,
    ) {
        PointerTarget::gesture_pinch_end(&self.surface, seat, data, event);
    }
    fn gesture_hold_begin(
        &self,
        seat: &Seat<Compositor>,
        data: &mut Compositor,
        event: &GestureHoldBeginEvent,
    ) {
        PointerTarget::gesture_hold_begin(&self.surface, seat, data, event);
    }
    fn gesture_hold_end(
        &self,
        seat: &Seat<Compositor>,
        data: &mut Compositor,
        event: &GestureHoldEndEvent,
    ) {
        PointerTarget::gesture_hold_end(&self.surface, seat, data, event);
    }
    fn axis(&self, seat: &Seat<Compositor>, data: &mut Compositor, frame: AxisFrame) {
        PointerTarget::axis(&self.surface, seat, data, frame);
    }
    fn frame(&self, seat: &Seat<Compositor>, data: &mut Compositor) {
        PointerTarget::frame(&self.surface, seat, data);
    }
    fn leave(&self, seat: &Seat<Compositor>, data: &mut Compositor, serial: Serial, time: u32) {
        PointerTarget::leave(&self.surface, seat, data, serial, time);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fractal_core::Rect;

    #[test]
    fn held_grab_uses_the_current_view_transform() {
        let geometry = Rect {
            x: 0,
            y: 0,
            width: 400,
            height: 300,
        };
        let initial = SurfaceTransform::for_content(
            Rect {
                x: 100,
                y: 50,
                width: 400,
                height: 300,
            },
            geometry,
            (0.0, 0.0).into(),
        );
        let current = SurfaceTransform::for_content(
            Rect {
                x: 250,
                y: 120,
                width: 800,
                height: 600,
            },
            geometry,
            (0.0, 0.0).into(),
        );
        // The implicit grab still supplies coordinates relative to its original focus origin.
        let event = (450.0, 270.0).into();
        assert_eq!(
            current.event_location(event, initial.origin),
            (150.0, 100.0).into()
        );
        assert_eq!(initial.event_location(event, initial.origin), event);
    }

    #[test]
    fn client_resize_updates_coordinates_and_vectors_during_a_grab() {
        let content = Rect {
            x: 20,
            y: 30,
            width: 600,
            height: 400,
        };
        let initial = SurfaceTransform::for_content(
            content,
            Rect {
                x: 0,
                y: 0,
                width: 300,
                height: 200,
            },
            (0.0, 0.0).into(),
        );
        let resized = SurfaceTransform::for_content(
            content,
            Rect {
                x: 0,
                y: 0,
                width: 600,
                height: 400,
            },
            (0.0, 0.0).into(),
        );
        let event = (200.0, 100.0).into();
        assert_eq!(
            initial.event_location(event, initial.origin),
            (100.0, 50.0).into()
        );
        assert_eq!(resized.event_location(event, initial.origin), event);
        assert_eq!(initial.vector((20.0, -10.0).into()), (10.0, -5.0).into());
        assert_eq!(resized.vector((20.0, -10.0).into()), (20.0, -10.0).into());
    }

    #[test]
    fn popup_offsets_follow_the_scaled_root_geometry() {
        let geometry = Rect {
            x: 10,
            y: 20,
            width: 200,
            height: 100,
        };
        let offset = (30.0, 40.0).into();
        let initial = SurfaceTransform::for_content(
            Rect {
                x: 100,
                y: 50,
                width: 200,
                height: 100,
            },
            geometry,
            offset,
        );
        let zoomed = SurfaceTransform::for_content(
            Rect {
                x: 250,
                y: 120,
                width: 400,
                height: 200,
            },
            geometry,
            offset,
        );
        assert_eq!(initial.origin, (120.0, 70.0).into());
        assert_eq!(zoomed.origin, (290.0, 160.0).into());
        assert_eq!(
            zoomed.event_location((190.0, 110.0).into(), initial.origin),
            (10.0, 10.0).into()
        );
    }

    #[test]
    fn fractional_placement_uses_the_same_rounding_as_rendering() {
        let transform = SurfaceTransform::for_content(
            Rect {
                x: 11,
                y: 17,
                width: 150,
                height: 150,
            },
            Rect {
                x: 1,
                y: 3,
                width: 100,
                height: 100,
            },
            (0.0, 0.0).into(),
        );
        assert_eq!(transform.origin, (10.0, 13.0).into());
        assert_eq!(
            transform.event_location((15.0, 30.0).into(), transform.origin),
            (10.0, 20.0).into()
        );
    }
}
