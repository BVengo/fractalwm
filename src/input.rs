// Adapted from Smithay 0.7.0 Smallvil. See LICENSES/Smithay-MIT.txt.
use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, GestureBeginEvent,
        GestureEndEvent, GesturePinchUpdateEvent, GestureSwipeUpdateEvent, InputBackend,
        InputEvent, KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent,
        PointerMotionEvent,
    },
    input::{
        keyboard::{FilterResult, Keysym},
        pointer::{AxisFrame, ButtonEvent, MotionEvent},
    },
    utils::SERIAL_COUNTER,
};

use crate::{camera::CameraGestureKind, config::Action, state::Compositor};
use fractal_core::FocusDirection;
use smithay::backend::input::TouchEvent;

impl Compositor {
    /// The host may take focus while keys/buttons are held, then consume their
    /// releases. Reset the seat so returning cannot leave a modifier or drag stuck.
    pub(crate) fn release_host_input(&mut self) {
        self.cancel_layout_drag();
        self.cancel_region_selection();
        self.cancel_seam_drag();
        let serial = SERIAL_COUNTER.next_serial();
        if self.camera.gesture.is_some() || self.camera.wheel_deadline.is_some() {
            self.finish_camera_gesture(true, serial);
        }
        let time = self.start_time.elapsed().as_millis() as u32;
        if let Some(pointer) = self.seat.get_pointer() {
            for button in self.held_buttons.clone() {
                let event = ButtonEvent {
                    button,
                    state: ButtonState::Released,
                    serial,
                    time,
                };
                if !self.intercepted_buttons.contains(&button) {
                    pointer.button(self, &event);
                } else {
                    self.release_client_drag_button(&event);
                }
            }
            pointer.frame(self);
            self.finish_layout_drag(pointer.current_location(), serial);
        }
        self.finish_seam_drag();
        self.finish_region_selection(serial);
        self.held_buttons.clear();
        self.intercepted_buttons.clear();
        if let Some(keyboard) = self.seat.get_keyboard() {
            for key in keyboard.pressed_keys() {
                let intercepted = self.intercepted_keys.contains(&key);
                keyboard.input(self, key, KeyState::Released, serial, time, |_, _, _| {
                    if intercepted {
                        FilterResult::Intercept(None::<()>)
                    } else {
                        FilterResult::Forward
                    }
                });
            }
        }
        self.intercepted_keys.clear();
        self.zoom_scroll.reset();
        self.camera.touches.clear();
    }

    fn pointer_motion(
        &mut self,
        pos: smithay::utils::Point<f64, smithay::utils::Logical>,
        time: u32,
    ) {
        let serial = SERIAL_COUNTER.next_serial();

        let pointer = self.seat.get_pointer().unwrap();

        self.update_camera_drag(pos);
        self.update_seam_drag(pos);
        self.update_layout_drag(pos);
        self.update_region_selection(pos);
        let under = if self.pointer_drag.is_some()
            || self.region_selection.is_some()
            || self.seam_drag.is_some()
        {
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
                time,
            },
        );
        pointer.frame(self);
    }

    pub fn process_input_event<I: InputBackend>(&mut self, event: InputEvent<I>) {
        if self.keybindings_modal.is_some()
            && !matches!(
                &event,
                InputEvent::Keyboard { .. }
                    | InputEvent::PointerMotionAbsolute { .. }
                    | InputEvent::PointerMotion { .. }
                    | InputEvent::PointerButton { .. }
                    | InputEvent::PointerAxis { .. }
            )
        {
            return;
        }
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

                        if state.keybindings_modal.is_some() {
                            if key_state == KeyState::Pressed {
                                let action = state
                                    .config
                                    .keybindings
                                    .action(modifiers, key.modified_sym());
                                match key.modified_sym() {
                                    _ if action == Some(Action::ShowKeybindings) => {
                                        state.keybindings_modal = None
                                    }
                                    Keysym::Escape => state.keybindings_modal = None,
                                    Keysym::Down | Keysym::Page_Down => state.scroll_keybindings(1),
                                    Keysym::Up | Keysym::Page_Up => state.scroll_keybindings(-1),
                                    Keysym::Home => state.keybindings_modal = Some(0),
                                    _ => {}
                                }
                                state.intercepted_keys.push(keycode);
                            }
                            return if key_state == KeyState::Pressed {
                                FilterResult::Intercept(None)
                            } else {
                                // Keys held before opening still need their client release.
                                FilterResult::Forward
                            };
                        }

                        if key_state != KeyState::Pressed || !shortcuts_allowed {
                            return FilterResult::Forward;
                        }

                        if (state.pointer_drag.is_some()
                            || state.region_selection.is_some()
                            || state.seam_drag.is_some()
                            || state.camera.gesture.is_some()
                            || state.camera.wheel_deadline.is_some())
                            && key.modified_sym() == Keysym::Escape
                        {
                            state.cancel_layout_drag();
                            state.cancel_region_selection();
                            state.cancel_seam_drag();
                            if state.camera.gesture.is_some()
                                || state.camera.wheel_deadline.is_some()
                            {
                                state.finish_camera_gesture(true, serial);
                            }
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

                        if matches!(shortcut, Action::RebuildHost) && state.development.is_none() {
                            return FilterResult::Forward;
                        }
                        if matches!(shortcut, Action::SwitchVt(_)) && !state.native_session {
                            return FilterResult::Forward;
                        }
                        state.cancel_layout_drag();
                        state.cancel_region_selection();
                        state.cancel_seam_drag();
                        if state.camera.gesture.is_some() || state.camera.wheel_deadline.is_some() {
                            state.finish_camera_gesture(true, serial);
                        }
                        state.intercepted_keys.push(keycode);

                        FilterResult::Intercept(Some(shortcut))
                    },
                );

                let actions = shortcut
                    .flatten()
                    .map(|action| {
                        crate::policy::behavior::query(fractal_core::desktop::ActionPlan {
                            action,
                            native: self.native_session,
                            development: self.development.is_some(),
                            focused: self.focused_window().is_some(),
                            overview: self.view_selection().is_empty(),
                        })
                    })
                    .unwrap_or_default();
                for action in actions {
                    match Some(action) {
                        Some(Action::ShowKeybindings) => {
                            self.camera.touches.clear();
                            self.keybindings_modal = Some(0);
                        }
                        Some(Action::Launch) => {
                            if let Err(error) = self.launch_window() {
                                tracing::warn!(%error, "Could not launch application");
                            }
                        }
                        Some(Action::Close) => {
                            if let Some(window) = self.focused_window()
                                && let Some(toplevel) = window.toplevel()
                            {
                                toplevel.send_close();
                            }
                        }
                        Some(Action::FocusLeft) => {
                            self.focus_direction(FocusDirection::Left, serial)
                        }
                        Some(Action::FocusRight) => {
                            self.focus_direction(FocusDirection::Right, serial)
                        }
                        Some(Action::FocusUp) => self.focus_direction(FocusDirection::Up, serial),
                        Some(Action::FocusDown) => {
                            self.focus_direction(FocusDirection::Down, serial)
                        }
                        Some(Action::TabNext) => self.cycle_tab(false, serial),
                        Some(Action::TabPrevious) => self.cycle_tab(true, serial),
                        Some(Action::ReloadConfig) => self.reload_config(serial),
                        Some(Action::RebuildHost) => self.rebuild_host(),
                        Some(Action::ReloadBehavior) => crate::policy::runtime::request_reload(),
                        Some(Action::Restart) => {
                            self.restart_requested = true;
                            self.loop_signal.stop();
                        }
                        Some(Action::Quit) => self.loop_signal.stop(),
                        Some(Action::SwitchVt(vt)) => {
                            if self.native_session {
                                self.requested_vt = Some(vt);
                            }
                        }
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
            }
            InputEvent::PointerMotion { event, .. } => {
                let Some(pointer) = self.seat.get_pointer() else {
                    return;
                };
                let rect = self.output_rect();
                let mut pos = pointer.current_location() + event.delta();
                pos.x = pos
                    .x
                    .clamp(f64::from(rect.x), f64::from(rect.x + rect.width - 1));
                pos.y = pos
                    .y
                    .clamp(f64::from(rect.y), f64::from(rect.y + rect.height - 1));
                self.pointer_motion(pos, event.time_msec());
            }
            InputEvent::PointerMotionAbsolute { event, .. } => {
                let output = self.space.outputs().next().unwrap();

                let output_geo = self.space.output_geometry(output).unwrap();

                let pos = event.position_transformed(output_geo.size) + output_geo.loc.to_f64();

                self.pointer_motion(pos, event.time_msec());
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
                        if self
                            .camera
                            .gesture
                            .as_ref()
                            .is_some_and(|gesture| gesture.kind == CameraGestureKind::Mouse(button))
                        {
                            self.finish_camera_gesture(false, serial);
                        }
                        if button == 0x110 && self.seam_drag.is_some() {
                            self.finish_seam_drag();
                        }
                        if self.layout_drag_button() == Some(button) {
                            self.release_client_drag_button(&ButtonEvent {
                                button,
                                state: button_state,
                                serial,
                                time: event.time_msec(),
                            });
                            let moved = self.layout_drag_moved();
                            self.finish_layout_drag(pointer.current_location(), serial);
                            let double_click = self.double_click_candidate.take();
                            if moved {
                                self.last_pointer_click = None;
                            } else if let Some(window) = double_click {
                                self.focus_window(Some(&window), serial);
                                self.frame_focused(serial);
                            }
                        }
                        if button == 0x111 && self.region_selection.is_some() {
                            self.finish_region_selection(serial);
                        }
                    }
                    return;
                }
                if self.keybindings_modal.is_some() {
                    if button_state == ButtonState::Pressed {
                        self.intercepted_buttons.push(button);
                    } else {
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
                    return;
                }
                if button_state == ButtonState::Pressed
                    && (self.pointer_drag.is_some()
                        || self.region_selection.is_some()
                        || self.seam_drag.is_some()
                        || self.camera.gesture.is_some())
                {
                    self.intercepted_buttons.push(button);
                    return;
                }
                if button_state == ButtonState::Pressed && self.begin_camera_drag(button) {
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
                if button == 0x110 && button_state == ButtonState::Pressed && !pointer.is_grabbed()
                {
                    let pos = pointer.current_location();
                    let scene = self.base_decoration_scene();
                    let candidate = scene
                        .tabs
                        .iter()
                        .find(|tab| crate::decorations::contains(tab.rect, pos))
                        .map(|tab| tab.representative.clone())
                        .or_else(|| {
                            scene
                                .windows
                                .iter()
                                .find(|tile| {
                                    tile.frame_only && crate::decorations::contains(tile.outer, pos)
                                })
                                .map(|tile| tile.window.clone())
                        });
                    if let Some(window) = candidate {
                        let now = self.start_time.elapsed();
                        if self
                            .last_pointer_click
                            .as_ref()
                            .is_some_and(|(last, previous)| {
                                *previous == window && now.saturating_sub(*last).as_millis() <= 300
                            })
                        {
                            self.last_pointer_click = None;
                            self.double_click_candidate = Some(window);
                        } else {
                            self.last_pointer_click = Some((now, window));
                        }
                    } else {
                        self.last_pointer_click = None;
                    }
                }
                if button == 0x110
                    && button_state == ButtonState::Pressed
                    && self.begin_seam_drag(pointer.current_location())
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
                    let pos = pointer.current_location();
                    let window = self
                        .decoration_scene()
                        .windows
                        .into_iter()
                        .rev()
                        .find(|tile| crate::decorations::contains(tile.outer, pos))
                        .map(|tile| tile.window);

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
                if self.keybindings_modal.is_some() {
                    let amount = event
                        .amount_v120(Axis::Vertical)
                        .or_else(|| event.amount(Axis::Vertical))
                        .unwrap_or(0.0);
                    self.scroll_keybindings(if amount > 0.0 {
                        1
                    } else if amount < 0.0 {
                        -1
                    } else {
                        0
                    });
                    return;
                }
                if self.pointer_drag.is_some()
                    || self.region_selection.is_some()
                    || self.seam_drag.is_some()
                    || self
                        .camera
                        .gesture
                        .as_ref()
                        .is_some_and(|gesture| gesture.kind != CameraGestureKind::FocusSwipe)
                {
                    return;
                }
                let modifiers = self.seat.get_keyboard().unwrap().modifier_state();
                let route = crate::policy::behavior::query(fractal_core::desktop::ScrollRoute {
                    finger: event.source() == AxisSource::Finger,
                    modified: self.config.input.modifier.matches(&modifiers),
                });
                // Libinput reports two-finger swipes as finger axis events, rather
                // than GestureSwipe events. Collect them until lift-off or idle.
                if route == fractal_core::desktop::ScrollRouting::Focus {
                    let dx = event.amount(Axis::Horizontal).unwrap_or(0.0);
                    let dy = event.amount(Axis::Vertical).unwrap_or(0.0);
                    if dx == 0.0 && dy == 0.0 {
                        if self
                            .camera
                            .gesture
                            .as_ref()
                            .is_some_and(|gesture| gesture.kind == CameraGestureKind::FocusSwipe)
                        {
                            self.finish_camera_gesture(false, SERIAL_COUNTER.next_serial());
                        }
                        return;
                    }
                    if self.camera.gesture.is_none() {
                        self.begin_touchpad_camera(CameraGestureKind::FocusSwipe);
                    }
                    let bounds = self.layout_bounds();
                    self.camera.update_touchpad(
                        CameraGestureKind::FocusSwipe,
                        (-dx, -dy).into(),
                        1.0,
                        bounds,
                    );
                    if self.camera.gesture.is_some() {
                        self.camera.wheel_deadline = Some(
                            self.start_time.elapsed()
                                + std::time::Duration::from_millis(
                                    crate::policy::behavior::query(
                                        fractal_core::desktop::InteractionSettings {},
                                    )
                                    .idle_ms,
                                ),
                        );
                    }
                    return;
                }
                if route == fractal_core::desktop::ScrollRouting::Camera
                    && self.fullscreen_window.is_none()
                    && !self.seat.get_pointer().unwrap().is_grabbed()
                    && !self.seat.get_keyboard().unwrap().is_grabbed()
                {
                    if matches!(event.source(), AxisSource::Finger | AxisSource::Continuous) {
                        let dx = event.amount(Axis::Horizontal).unwrap_or(0.0);
                        let dy = event.amount(Axis::Vertical).unwrap_or(0.0);
                        if dx == 0.0 && dy == 0.0 {
                            return;
                        }
                        self.zoom_scroll.reset();
                        let bounds = self.layout_bounds();
                        let mut camera = self.camera.current;
                        // Axis deltas describe scrolling, opposite to dragging content.
                        camera.pan(-dx, -dy, bounds);
                        self.camera.jump(camera);
                        self.camera.wheel_deadline = Some(
                            self.start_time.elapsed()
                                + std::time::Duration::from_millis(
                                    crate::policy::behavior::query(
                                        fractal_core::desktop::InteractionSettings {},
                                    )
                                    .idle_ms,
                                ),
                        );
                        return;
                    }
                    let amount = event
                        .amount_v120(Axis::Vertical)
                        .map(|amount| amount / 120.0)
                        .unwrap_or_else(|| event.amount(Axis::Vertical).unwrap_or(0.0) / 60.0);
                    let steps = self.zoom_scroll.step(amount, event.time_msec());
                    let serial = SERIAL_COUNTER.next_serial();
                    for _ in 0..steps.unsigned_abs() {
                        if steps < 0 {
                            self.zoom_in_at_pointer(serial);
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
            InputEvent::TouchDown { event, .. } => {
                let output = self.output_rect();
                let point = event.position_transformed((output.width, output.height).into())
                    + smithay::utils::Point::<f64, smithay::utils::Logical>::from((
                        f64::from(output.x),
                        f64::from(output.y),
                    ));
                self.update_touch_camera(event.slot().into(), point);
            }
            InputEvent::TouchMotion { event, .. } => {
                let output = self.output_rect();
                let point = event.position_transformed((output.width, output.height).into())
                    + smithay::utils::Point::<f64, smithay::utils::Logical>::from((
                        f64::from(output.x),
                        f64::from(output.y),
                    ));
                self.update_touch_camera(event.slot().into(), point);
            }
            InputEvent::TouchUp { event, .. } => {
                let slot: i32 = event.slot().into();
                self.camera.touches.retain(|(id, _)| *id != slot);
                if self.camera.touches.len() < 2
                    && self
                        .camera
                        .gesture
                        .as_ref()
                        .is_some_and(|gesture| gesture.kind == CameraGestureKind::Touch)
                {
                    self.finish_camera_gesture(false, SERIAL_COUNTER.next_serial());
                }
            }
            InputEvent::TouchCancel { .. } => {
                self.camera.touches.clear();
                if self
                    .camera
                    .gesture
                    .as_ref()
                    .is_some_and(|gesture| gesture.kind == CameraGestureKind::Touch)
                {
                    self.finish_camera_gesture(true, SERIAL_COUNTER.next_serial());
                }
            }
            InputEvent::GestureSwipeBegin { event, .. } => {
                match crate::policy::behavior::query(fractal_core::desktop::SwipeBegin {
                    fingers: event.fingers(),
                }) {
                    Some(fractal_core::desktop::SwipeKind::Focus) => {
                        self.begin_touchpad_camera(CameraGestureKind::FocusSwipe)
                    }
                    Some(fractal_core::desktop::SwipeKind::Overview) => {
                        self.begin_touchpad_camera(CameraGestureKind::OverviewSwipe)
                    }
                    None => {}
                }
            }
            InputEvent::GestureSwipeUpdate { event, .. } => {
                let bounds = self.layout_bounds();
                if let Some(kind) = self.camera.gesture.as_ref().map(|gesture| gesture.kind)
                    && matches!(
                        kind,
                        CameraGestureKind::FocusSwipe | CameraGestureKind::OverviewSwipe
                    )
                {
                    self.camera
                        .update_touchpad(kind, event.delta(), 1.0, bounds);
                }
            }
            InputEvent::GestureSwipeEnd { event, .. }
                if self.camera.gesture.as_ref().is_some_and(|gesture| {
                    matches!(
                        gesture.kind,
                        CameraGestureKind::FocusSwipe | CameraGestureKind::OverviewSwipe
                    )
                }) =>
            {
                self.finish_camera_gesture(event.cancelled(), SERIAL_COUNTER.next_serial());
            }
            InputEvent::GesturePinchBegin { .. } => {
                self.begin_touchpad_camera(CameraGestureKind::Pinch);
            }
            InputEvent::GesturePinchUpdate { event, .. } => {
                let bounds = self.layout_bounds();
                self.camera.update_touchpad(
                    CameraGestureKind::Pinch,
                    event.delta(),
                    event.scale(),
                    bounds,
                );
            }
            InputEvent::GesturePinchEnd { event, .. }
                if self
                    .camera
                    .gesture
                    .as_ref()
                    .is_some_and(|gesture| gesture.kind == CameraGestureKind::Pinch) =>
            {
                self.finish_camera_gesture(event.cancelled(), SERIAL_COUNTER.next_serial());
            }
            _ => {}
        }
    }
}
