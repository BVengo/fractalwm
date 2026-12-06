//! Compositor-owned rectangle framing and accumulated pointer zoom gestures.
use fractal_core::Rect;
use smithay::utils::{Logical, Point, SERIAL_COUNTER, Serial};

use crate::Compositor;

pub(crate) struct RegionSelection {
    origin: Point<f64, Logical>,
    current: Point<f64, Logical>,
    cancelled: bool,
}

/// Wheel notches and touchpad deltas share a threshold. Idle/reversed gestures
/// discard leftovers, so a fresh gesture never starts with a stale partial step.
#[derive(Default)]
pub(crate) struct ZoomScroll {
    amount: f64,
    last_time: Option<u32>,
}

impl ZoomScroll {
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn step(&mut self, amount: f64, time: u32) -> i32 {
        if !amount.is_finite() {
            self.reset();
            return 0;
        }
        if self
            .last_time
            .is_some_and(|last| time.wrapping_sub(last) > 300)
            || (amount != 0.0 && self.amount.signum() != amount.signum())
        {
            self.amount = 0.0;
        }
        self.last_time = Some(time);
        self.amount = (self.amount + amount).clamp(-4.0, 4.0);
        let steps = self.amount.trunc() as i32;
        self.amount -= f64::from(steps);
        steps
    }
}

impl Compositor {
    pub(crate) fn begin_region_selection(&mut self, position: Point<f64, Logical>) -> bool {
        let keyboard = self.seat.get_keyboard().unwrap();
        let modifiers = keyboard.modifier_state();
        if !self.config.input.modifier.matches(&modifiers)
            || keyboard.is_grabbed()
            || self.seat.get_pointer().unwrap().is_grabbed()
            || self.held_buttons.as_slice() != [0x111]
            || self.fullscreen_window.is_some()
            || self.decoration_scene().windows.is_empty()
        {
            return false;
        }
        self.camera.jump(self.camera.current);
        self.camera.wheel_deadline = None;
        self.region_selection = Some(RegionSelection {
            origin: position,
            current: position,
            cancelled: false,
        });
        true
    }

    pub(crate) fn update_region_selection(&mut self, position: Point<f64, Logical>) {
        if let Some(selection) = &mut self.region_selection {
            selection.current = position;
        }
    }

    pub(crate) fn cancel_region_selection(&mut self) {
        // Keep ownership until physical release, including its matching button.
        if let Some(selection) = &mut self.region_selection {
            selection.cancelled = true;
        }
    }

    pub(crate) fn selection_preview(&self) -> Option<Rect> {
        let selection = self.region_selection.as_ref()?;
        if selection.cancelled {
            return None;
        }
        selection_rect(selection.origin, selection.current)
    }

    pub(crate) fn selection_target_preview(&self) -> Option<Rect> {
        self.frame_region_target(self.selection_preview()?)
            .map(|target| target.rect)
    }

    pub(crate) fn finish_region_selection(&mut self, serial: Serial) {
        let rect = self.selection_preview();
        self.region_selection = None;
        if let Some(rect) = rect {
            self.frame_region(rect, serial);
        }
        self.arrange();
        // Restore pointer focus even after an empty or cancelled gesture.
        if let Some(pointer) = self.seat.get_pointer() {
            let location = pointer.current_location();
            let under = self.surface_under(location);
            pointer.motion(
                self,
                under,
                &smithay::input::pointer::MotionEvent {
                    location,
                    serial: SERIAL_COUNTER.next_serial(),
                    time: self.start_time.elapsed().as_millis() as u32,
                },
            );
            pointer.frame(self);
        }
    }
}

fn selection_rect(origin: Point<f64, Logical>, current: Point<f64, Logical>) -> Option<Rect> {
    let x = origin.x.min(current.x).floor() as i32;
    let y = origin.y.min(current.y).floor() as i32;
    let right = origin.x.max(current.x).ceil() as i32;
    let bottom = origin.y.max(current.y).ceil() as i32;
    let width = right.saturating_sub(x);
    let height = bottom.saturating_sub(y);
    // A click or line cannot accidentally frame a region.
    (width >= 8 && height >= 8).then_some(Rect {
        x,
        y,
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangle_works_in_every_direction_and_ignores_clicks() {
        let expected = Rect {
            x: 10,
            y: 20,
            width: 90,
            height: 180,
        };
        for (from, to) in [
            ((10.0, 20.0), (100.0, 200.0)),
            ((100.0, 200.0), (10.0, 20.0)),
            ((10.0, 200.0), (100.0, 20.0)),
            ((100.0, 20.0), (10.0, 200.0)),
        ] {
            assert_eq!(selection_rect(from.into(), to.into()), Some(expected));
        }
        assert!(selection_rect((10.0, 10.0).into(), (10.0, 100.0).into()).is_none());
        assert!(selection_rect((10.0, 10.0).into(), (14.0, 14.0).into()).is_none());
    }

    #[test]
    fn zoom_scroll_accumulates_and_resets_after_idle_or_reversal() {
        let mut scroll = ZoomScroll::default();
        assert_eq!(scroll.step(0.6, 100), 0);
        assert_eq!(scroll.step(0.6, 110), 1);
        assert_eq!(scroll.step(-0.6, 120), 0);
        assert_eq!(scroll.step(-0.6, 130), -1);
        assert_eq!(scroll.step(-0.9, 500), 0);
        assert_eq!(scroll.step(-0.2, 510), -1);
        assert_eq!(scroll.step(f64::INFINITY, 520), 0);
        assert_eq!(scroll.step(100.0, 530), 4);
    }
}
