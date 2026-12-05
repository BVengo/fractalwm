// Adapted from Smithay 0.7.0 Smallvil. See LICENSES/Smithay-MIT.txt.
use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputBackend, InputEvent,
        KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent,
    },
    input::{
        keyboard::{FilterResult, Keysym},
        pointer::{AxisFrame, ButtonEvent, MotionEvent},
    },
    utils::SERIAL_COUNTER,
};

use crate::state::Compositor;
use fractal_core::{FocusDirection, SplitDirection};

enum Shortcut {
    Split(SplitDirection),
    Launch,
    Focus(FocusDirection),
}

impl Compositor {
    pub fn process_input_event<I: InputBackend>(&mut self, event: InputEvent<I>) {
        match event {
            InputEvent::Keyboard { event, .. } => {
                let serial = SERIAL_COUNTER.next_serial();
                let time = Event::time_msec(&event);
                let keycode = event.key_code();
                let key_state = event.state();
                let keyboard = self.seat.get_keyboard().unwrap();
                let shortcuts_allowed = !keyboard.is_grabbed();

                let shortcut = keyboard.input(
                    self,
                    keycode,
                    key_state,
                    serial,
                    time,
                    |state, modifiers, key| {
                        // Match releases by keycode even if modifiers changed or focus moved.
                        if let Some(index) = state
                            .intercepted_keys
                            .iter()
                            .position(|key| *key == keycode)
                        {
                            if key_state == KeyState::Released {
                                state.intercepted_keys.remove(index);
                            }
                            return FilterResult::Intercept(None);
                        }

                        if key_state != KeyState::Pressed
                            || !shortcuts_allowed
                            || !modifiers.ctrl
                            || !modifiers.alt
                            || modifiers.shift
                            || modifiers.logo
                        {
                            return FilterResult::Forward;
                        }

                        let shortcut = match key.modified_sym() {
                            Keysym::h | Keysym::H => Shortcut::Split(SplitDirection::Right),
                            Keysym::v | Keysym::V => Shortcut::Split(SplitDirection::Below),
                            Keysym::Return => Shortcut::Launch,
                            Keysym::Left => Shortcut::Focus(FocusDirection::Left),
                            Keysym::Right => Shortcut::Focus(FocusDirection::Right),
                            Keysym::Up => Shortcut::Focus(FocusDirection::Up),
                            Keysym::Down => Shortcut::Focus(FocusDirection::Down),
                            _ => return FilterResult::Forward,
                        };

                        state.intercepted_keys.push(keycode);

                        FilterResult::Intercept(Some(shortcut))
                    },
                );

                match shortcut.flatten() {
                    Some(Shortcut::Split(direction)) => {
                        self.split_direction = direction;
                        tracing::info!(?direction, "Next window split direction selected");
                    }
                    Some(Shortcut::Launch) => {
                        if let Err(error) = self.launch_window() {
                            tracing::warn!(%error, "Could not launch application");
                        }
                    }
                    Some(Shortcut::Focus(direction)) => self.focus_direction(direction, serial),
                    None => {}
                }
            }
            InputEvent::PointerMotion { .. } => {}
            InputEvent::PointerMotionAbsolute { event, .. } => {
                let output = self.space.outputs().next().unwrap();

                let output_geo = self.space.output_geometry(output).unwrap();

                let pos = event.position_transformed(output_geo.size) + output_geo.loc.to_f64();

                let serial = SERIAL_COUNTER.next_serial();

                let pointer = self.seat.get_pointer().unwrap();

                let under = self.surface_under(pos);

                pointer.motion(
                    self,
                    under,
                    &MotionEvent {
                        location: pos,
                        serial,
                        time: event.time_msec(),
                    },
                );
                pointer.frame(self);
            }
            InputEvent::PointerButton { event, .. } => {
                let pointer = self.seat.get_pointer().unwrap();
                let serial = SERIAL_COUNTER.next_serial();
                let button = event.button_code();
                let button_state = event.state();

                if ButtonState::Pressed == button_state && !pointer.is_grabbed() {
                    let window = self
                        .space
                        .element_under(pointer.current_location())
                        .map(|(window, _)| window.clone());

                    self.focus_window(window.as_ref(), serial);
                };

                pointer.button(
                    self,
                    &ButtonEvent {
                        button,
                        state: button_state,
                        serial,
                        time: event.time_msec(),
                    },
                );
                pointer.frame(self);
            }
            InputEvent::PointerAxis { event, .. } => {
                const PIXELS_PER_SCROLL_STEP: f64 = 15.0;
                const V120_UNITS_PER_STEP: f64 = 120.0;

                let source = event.source();
                let mut frame = AxisFrame::new(event.time_msec()).source(source);

                for axis in [Axis::Horizontal, Axis::Vertical] {
                    let continuous_amount = event.amount(axis);
                    let v120_amount = event.amount_v120(axis);

                    let amount = continuous_amount.unwrap_or_else(|| {
                        v120_amount.unwrap_or(0.0) * PIXELS_PER_SCROLL_STEP / V120_UNITS_PER_STEP
                    });

                    if amount != 0.0 {
                        frame = frame.value(axis, amount);

                        if let Some(discrete_amount) = v120_amount {
                            frame = frame.v120(axis, discrete_amount as i32);
                        }
                    }

                    if source == AxisSource::Finger && continuous_amount == Some(0.0) {
                        frame = frame.stop(axis);
                    }
                }

                let pointer = self.seat.get_pointer().unwrap();
                pointer.axis(self, frame);
                pointer.frame(self);
            }
            _ => {}
        }
    }
}
