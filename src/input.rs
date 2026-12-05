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

use crate::{config::Action, state::Compositor};
use fractal_core::FocusDirection;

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

                        if key_state != KeyState::Pressed || !shortcuts_allowed {
                            return FilterResult::Forward;
                        }

                        if (state.pointer_drag.is_some() || state.region_selection.is_some())
                            && key.modified_sym() == Keysym::Escape
                        {
                            state.cancel_layout_drag();
                            state.cancel_region_selection();
                            state.intercepted_keys.push(keycode);
                            return FilterResult::Intercept(None);
                        }

                        let Some(shortcut) = state
                            .config
                            .keybindings
                            .action(modifiers, key.modified_sym())
                        else {
                            return FilterResult::Forward;
                        };

                        state.cancel_layout_drag();
                        state.cancel_region_selection();
                        state.intercepted_keys.push(keycode);

                        FilterResult::Intercept(Some(shortcut))
                    },
                );

                match shortcut.flatten() {
                    Some(Action::Launch) => {
                        if let Err(error) = self.launch_window() {
                            tracing::warn!(%error, "Could not launch application");
                        }
                    }
                    Some(Action::FocusLeft) => self.focus_direction(FocusDirection::Left, serial),
                    Some(Action::FocusRight) => self.focus_direction(FocusDirection::Right, serial),
                    Some(Action::FocusUp) => self.focus_direction(FocusDirection::Up, serial),
                    Some(Action::FocusDown) => self.focus_direction(FocusDirection::Down, serial),
                    Some(Action::TabNext) => self.cycle_tab(false, serial),
                    Some(Action::TabPrevious) => self.cycle_tab(true, serial),
                    Some(Action::ReloadConfig) => self.reload_config(serial),
                    Some(Action::ResizeLeft) => self.resize_focused(FocusDirection::Left),
                    Some(Action::ResizeRight) => self.resize_focused(FocusDirection::Right),
                    Some(Action::ResizeUp) => self.resize_focused(FocusDirection::Up),
                    Some(Action::ResizeDown) => self.resize_focused(FocusDirection::Down),
                    Some(Action::Fullscreen) => self.toggle_fullscreen(serial),
                    Some(Action::ZoomIn) => self.zoom_in(serial),
                    Some(Action::ZoomOut) => self.zoom_out(serial),
                    Some(Action::ZoomReset) => self.zoom_reset(serial),
                    Some(Action::FrameFocused) => self.frame_focused(serial),
                    Some(Action::ViewBack) => self.view_back(serial),
                    Some(Action::ViewForward) => self.view_forward(serial),
                    Some(Action::MoveLeft) => self.move_focused(FocusDirection::Left, serial),
                    Some(Action::MoveRight) => self.move_focused(FocusDirection::Right, serial),
                    Some(Action::MoveUp) => self.move_focused(FocusDirection::Up, serial),
                    Some(Action::MoveDown) => self.move_focused(FocusDirection::Down, serial),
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

                self.update_layout_drag(pos);
                self.update_region_selection(pos);
                let under = if self.pointer_drag.is_some() || self.region_selection.is_some() {
                    None
                } else {
                    self.surface_under(pos)
                };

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
                if button_state == ButtonState::Pressed {
                    if !self.held_buttons.contains(&button) {
                        self.held_buttons.push(button);
                    }
                } else {
                    self.held_buttons.retain(|held| *held != button);
                }

                // A client titlebar request starts asynchronously after the
                // press was forwarded, so register its held release here too.
                if button == 0x110
                    && self.pointer_drag.is_some()
                    && !self.intercepted_buttons.contains(&button)
                {
                    self.intercepted_buttons.push(button);
                }
                if let Some(index) = self
                    .intercepted_buttons
                    .iter()
                    .position(|candidate| *candidate == button)
                {
                    if button_state == ButtonState::Released {
                        self.intercepted_buttons.remove(index);
                        if self.layout_drag_button() == Some(button) {
                            self.release_client_drag_button(&ButtonEvent {
                                button,
                                state: button_state,
                                serial,
                                time: event.time_msec(),
                            });
                            self.finish_layout_drag(pointer.current_location(), serial);
                        }
                        if button == 0x111 && self.region_selection.is_some() {
                            self.finish_region_selection(serial);
                        }
                    }
                    return;
                }
                if button_state == ButtonState::Pressed
                    && (self.pointer_drag.is_some() || self.region_selection.is_some())
                {
                    self.intercepted_buttons.push(button);
                    return;
                }
                if button == 0x111
                    && button_state == ButtonState::Pressed
                    && self.begin_region_selection(pointer.current_location())
                {
                    self.intercepted_buttons.push(button);
                    pointer.motion(
                        self,
                        None,
                        &MotionEvent {
                            location: pointer.current_location(),
                            serial,
                            time: event.time_msec(),
                        },
                    );
                    pointer.frame(self);
                    return;
                }
                if button == 0x110
                    && button_state == ButtonState::Pressed
                    && self.begin_layout_drag(pointer.current_location(), serial, button)
                {
                    self.intercepted_buttons.push(button);
                    pointer.motion(
                        self,
                        None,
                        &MotionEvent {
                            location: pointer.current_location(),
                            serial,
                            time: event.time_msec(),
                        },
                    );
                    pointer.frame(self);
                    return;
                }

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
                if self.pointer_drag.is_some() || self.region_selection.is_some() {
                    return;
                }
                let modifiers = self.seat.get_keyboard().unwrap().modifier_state();
                if self.config.input.modifier.matches(&modifiers)
                    && !self.seat.get_pointer().unwrap().is_grabbed()
                    && !self.seat.get_keyboard().unwrap().is_grabbed()
                {
                    let amount = event
                        .amount_v120(Axis::Vertical)
                        .map(|amount| amount / 120.0)
                        .unwrap_or_else(|| event.amount(Axis::Vertical).unwrap_or(0.0) / 60.0);
                    let steps = self.zoom_scroll.step(amount, event.time_msec());
                    let serial = SERIAL_COUNTER.next_serial();
                    for _ in 0..steps.unsigned_abs() {
                        if steps < 0 {
                            self.zoom_in(serial);
                        } else {
                            self.zoom_out(serial);
                        }
                    }
                    return;
                }
                self.zoom_scroll.reset();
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
