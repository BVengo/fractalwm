// Adapted from Smithay 0.7.0 Smallvil. See LICENSES/Smithay-MIT.txt.
use crate::Compositor;
use smithay::{
    delegate_xdg_shell,
    desktop::{
        PopupKeyboardGrab, PopupKind, PopupManager, PopupPointerGrab, PopupUngrabStrategy, Window,
        find_popup_root_surface, get_popup_toplevel_coords,
    },
    input::pointer::Focus,
    reexports::wayland_server::protocol::{wl_output, wl_seat, wl_surface::WlSurface},
    utils::Serial,
    wayland::shell::xdg::{
        PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
    },
};

impl XdgShellHandler for Compositor {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        self.add_window(surface);
    }

    fn move_request(&mut self, surface: ToplevelSurface, seat: wl_seat::WlSeat, serial: Serial) {
        self.begin_client_layout_drag(&surface, &seat, serial);
    }

    fn fullscreen_request(
        &mut self,
        surface: ToplevelSurface,
        output: Option<wl_output::WlOutput>,
    ) {
        let window = self.layout.windows().into_iter().find(|window| {
            window.toplevel() == Some(&surface) && self.space.element_location(window).is_some()
        });
        // Hidden tabs cannot take over the current view. There is only one
        // nested output; requests naming an unknown output are declined.
        let output_supported = output
            .as_ref()
            .is_none_or(|requested| self.space.outputs().any(|output| output.owns(requested)));
        if let Some(window) = window.filter(|_| output_supported) {
            surface.with_pending_state(|state| state.fullscreen_output = output);
            self.set_fullscreen(Some(window.clone()));
            self.focus_window(Some(&window), smithay::utils::SERIAL_COUNTER.next_serial());
        } else if surface.is_initial_configure_sent() {
            surface.send_configure();
        }
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        if self.fullscreen_window.as_ref().and_then(Window::toplevel) == Some(&surface) {
            self.set_fullscreen(None);
        } else if surface.is_initial_configure_sent() {
            surface.send_configure();
        }
    }

    fn new_popup(&mut self, surface: PopupSurface, _positioner: PositionerState) {
        self.unconstrain_popup(&surface);
        let _ = self.popups.track_popup(PopupKind::Xdg(surface));
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        surface.with_pending_state(|state| {
            let geometry = positioner.get_geometry();
            state.geometry = geometry;
            state.positioner = positioner;
        });
        self.unconstrain_popup(&surface);
        surface.send_repositioned(token);
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        let was_focused = self
            .seat
            .get_keyboard()
            .and_then(|keyboard| keyboard.current_focus())
            .is_some_and(|focused| focused == *surface.wl_surface());

        self.remove_window(&surface);

        if was_focused {
            let replacement = self.space.elements().next_back().cloned();

            self.focus_window(
                replacement.as_ref(),
                smithay::utils::SERIAL_COUNTER.next_serial(),
            );
        }
    }

    fn grab(&mut self, surface: PopupSurface, seat: wl_seat::WlSeat, serial: Serial) {
        if !self.seat.owns(&seat) {
            // The seat does not own the grab, so we ignore it.
            return;
        }

        let seat = self.seat.clone();

        let Some(keyboard) = seat.get_keyboard() else {
            return;
        };

        let Some(pointer) = seat.get_pointer() else {
            return;
        };

        let popup = PopupKind::Xdg(surface);

        let Ok(root) = find_popup_root_surface(&popup) else {
            return;
        };

        let mut grab = match self.popups.grab_popup(root, popup, &seat, serial) {
            Ok(grab) => grab,
            Err(error) => {
                tracing::debug!(?error, "Popup grab rejected");
                return;
            }
        };

        let previous_serial = grab.previous_serial().unwrap_or(serial);

        // Check if the keyboard or pointer is is already grabbed by another
        // client and if the serials match.
        let keyboard_conflict = keyboard.is_grabbed()
            && !keyboard.has_grab(serial)
            && !keyboard.has_grab(previous_serial);

        let pointer_conflict =
            pointer.is_grabbed() && !pointer.has_grab(serial) && !pointer.has_grab(previous_serial);

        if keyboard_conflict || pointer_conflict {
            tracing::warn!(
                "Failed to grab popup: keyboard or pointer already grabbed by another client"
            );
            grab.ungrab(PopupUngrabStrategy::All);
            return;
        }

        keyboard.set_focus(self, grab.current_grab(), serial);
        keyboard.set_grab(self, PopupKeyboardGrab::new(&grab), serial);
        pointer.set_grab(self, PopupPointerGrab::new(&grab), serial, Focus::Keep);
    }
}

// Xdg Shell
delegate_xdg_shell!(Compositor);

/// Should be called on `WlSurface::commit`
pub fn handle_commit(popups: &mut PopupManager, windows: &[Window], surface: &WlSurface) {
    // Handle toplevel commits.
    if let Some(toplevel) = windows
        .iter()
        .filter_map(Window::toplevel)
        .find(|toplevel| toplevel.wl_surface() == surface)
        && !toplevel.is_initial_configure_sent()
    {
        toplevel.send_configure();
    }

    // Handle popup commits.
    popups.commit(surface);
    if let Some(PopupKind::Xdg(popup)) = popups.find_popup(surface)
        && !popup.is_initial_configure_sent()
    {
        popup
            .send_configure()
            .expect("initial popup configure must be allowed");
    }
}

impl Compositor {
    fn unconstrain_popup(&self, popup: &PopupSurface) {
        let Ok(root) = find_popup_root_surface(&PopupKind::Xdg(popup.clone())) else {
            return;
        };
        let Some(window) = self
            .space
            .elements()
            .find(|w| w.toplevel().unwrap().wl_surface() == &root)
        else {
            return;
        };

        let output = self.space.outputs().next().unwrap();
        let output_geo = self.space.output_geometry(output).unwrap();
        let window_geo = self.space.element_geometry(window).unwrap();

        // The target geometry for the positioner should be relative to its parent's geometry, so
        // we will compute that here.
        let mut target = output_geo;
        target.loc -= get_popup_toplevel_coords(&PopupKind::Xdg(popup.clone()));
        target.loc -= window_geo.loc;

        popup.with_pending_state(|state| {
            state.geometry = state.positioner.get_unconstrained_geometry(target);
        });
    }
}

// FractalWM already draws title/tab bars, so negotiate a single compositor-owned
// frame rather than leaving clients to add a second, independently themed bar.
impl smithay::wayland::shell::xdg::decoration::XdgDecorationHandler for Compositor {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        configure_decoration(&toplevel);
    }

    fn request_mode(
        &mut self,
        toplevel: ToplevelSurface,
        _mode: smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode,
    ) {
        configure_decoration(&toplevel);
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        configure_decoration(&toplevel);
    }
}

fn configure_decoration(toplevel: &ToplevelSurface) {
    use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode;
    toplevel.with_pending_state(|state| state.decoration_mode = Some(Mode::ServerSide));
    if toplevel.is_initial_configure_sent() {
        toplevel.send_configure();
    }
}

smithay::delegate_xdg_decoration!(Compositor);
