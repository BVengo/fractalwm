// Adapted from Smithay 0.7.0 Smallvil. See LICENSES/Smithay-MIT.txt.
use std::{ffi::OsString, sync::Arc};

use smithay::{
    desktop::{PopupManager, Space, Window, WindowSurfaceType},
    input::{Seat, SeatState},
    reexports::{
        calloop::{EventLoop, Interest, LoopSignal, Mode, PostAction, generic::Generic},
        wayland_protocols::xdg::shell::server::xdg_toplevel::State as ToplevelState,
        wayland_server::{
            Display, DisplayHandle,
            backend::{ClientData, ClientId, DisconnectReason},
            protocol::wl_surface::WlSurface,
        },
    },
    utils::{Logical, Point, Serial},
    wayland::{
        compositor::{CompositorClientState, CompositorState},
        output::OutputManagerState,
        selection::data_device::DataDeviceState,
        shell::xdg::{ToplevelSurface, XdgShellState},
        shm::ShmState,
        socket::ListeningSocketSource,
    },
};

use crate::{
    CalloopData,
    launcher::{LaunchCommand, Launcher},
};
use fractal_core::{FocusDirection, Layout, SplitDirection};
use smithay::input::keyboard::Keycode;

pub struct Compositor {
    pub start_time: std::time::Instant,
    pub socket_name: OsString,
    pub display_handle: DisplayHandle,

    pub space: Space<Window>,
    pub(crate) layout: Layout<Window>,
    pub(crate) split_direction: SplitDirection,
    pub(crate) intercepted_keys: Vec<Keycode>,
    launcher: Launcher,
    pub loop_signal: LoopSignal,

    // Smithay State
    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub shm_state: ShmState,
    pub output_manager_state: OutputManagerState,
    pub seat_state: SeatState<Compositor>,
    pub data_device_state: DataDeviceState,
    pub popups: PopupManager,

    pub seat: Seat<Self>,
}

impl Compositor {
    pub(crate) fn new(
        event_loop: &mut EventLoop<CalloopData>,
        display: Display<Self>,
        command: LaunchCommand,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let start_time = std::time::Instant::now();

        let display_handle = display.handle();

        let compositor_state = CompositorState::new::<Self>(&display_handle);
        let xdg_shell_state = XdgShellState::new::<Self>(&display_handle);
        let shm_state = ShmState::new::<Self>(&display_handle, vec![]);
        let output_manager_state = OutputManagerState::new_with_xdg_output::<Self>(&display_handle);
        let mut seat_state = SeatState::new();
        let data_device_state = DataDeviceState::new::<Self>(&display_handle);
        let popups = PopupManager::default();
        let layout = Layout::default();

        // A seat is a group of keyboards, pointer and touch devices.
        // A seat typically has a pointer and maintains a keyboard focus and a pointer focus.
        let mut seat: Seat<Self> = seat_state.new_wl_seat(&display_handle, "winit");

        // Notify clients that we have a keyboard, for the sake of the example we assume that keyboard is always present.
        // You may want to track keyboard hot-plug in real compositor.
        seat.add_keyboard(Default::default(), 200, 25)?;

        // Notify clients that we have a pointer (mouse)
        // Here we assume that there is always pointer plugged in
        seat.add_pointer();

        // A space represents a two-dimensional plane. Windows and Outputs can be mapped onto it.
        //
        // Windows get a position and stacking order through mapping.
        // Outputs become views of a part of the Space and can be rendered via Space::render_output.
        let space = Space::default();
        let socket_name = Self::init_wayland_listener(display, event_loop)?;
        let loop_signal = event_loop.get_signal();

        Ok(Self {
            start_time,
            display_handle,

            space,
            layout,
            split_direction: SplitDirection::Right,
            intercepted_keys: Vec::new(),
            launcher: Launcher::new(command),
            loop_signal,
            socket_name,

            compositor_state,
            xdg_shell_state,
            shm_state,
            output_manager_state,
            seat_state,
            data_device_state,
            popups,
            seat,
        })
    }

    fn init_wayland_listener(
        display: Display<Compositor>,
        event_loop: &mut EventLoop<CalloopData>,
    ) -> Result<OsString, Box<dyn std::error::Error>> {
        // Creates a new listening socket, automatically choosing the next
        // available `wayland` socket name.
        let listening_socket = ListeningSocketSource::new_auto()?;
        let socket_name = listening_socket.socket_name().to_os_string();
        let loop_handle = event_loop.handle();

        // Add the listening socket to the event loop, so that new clients can be accepted.
        loop_handle.insert_source(listening_socket, move |client_stream, _, data| {
            let result = data
                .display_handle
                .insert_client(client_stream, Arc::new(ClientState::default()));
            if let Err(err) = result {
                tracing::warn!(%err, "Could not register Wayland client");
            }
        })?;

        // You also need to add the display itself to the event loop, so that
        // client events will be processed by wayland-server.
        loop_handle.insert_source(
            Generic::new(display, Interest::READ, Mode::Level),
            |_, display, data| {
                // SAFETY: dispatch_clients does not replace or drop the
                // registered Display or change its underlying file descriptor.
                unsafe {
                    display.get_mut().dispatch_clients(&mut data.state)?;
                }

                Ok(PostAction::Continue)
            },
        )?;

        Ok(socket_name)
    }

    /// Apply the recursive layout without depending on Space's stacking order.
    pub fn arrange(&mut self) {
        let Some(output) = self.space.outputs().next() else {
            return;
        };

        let Some(geometry) = self.space.output_geometry(output) else {
            return;
        };

        let rectangles = self.layout.rectangles(geometry.size.w, geometry.size.h, 16);

        for (window, rect) in rectangles {
            if rect.width == 0 || rect.height == 0 {
                self.space.unmap_elem(&window);
                continue;
            }

            self.space.map_element(
                window.clone(),
                (geometry.loc.x + rect.x, geometry.loc.y + rect.y),
                false,
            );

            let toplevel = window.toplevel().unwrap();
            toplevel.with_pending_state(|state| {
                state.size = Some((rect.width, rect.height).into());
                for edge in [
                    ToplevelState::TiledLeft,
                    ToplevelState::TiledRight,
                    ToplevelState::TiledTop,
                    ToplevelState::TiledBottom,
                ] {
                    state.states.set(edge);
                }
            });

            // The initial configure is sent after the client's first commit.
            if toplevel.is_initial_configure_sent() {
                toplevel.send_pending_configure();
            }
        }
    }

    pub(crate) fn launch_window(&mut self) -> std::io::Result<()> {
        self.launcher.launch(&self.socket_name)
    }

    fn focused_window(&self) -> Option<Window> {
        let focused_surface = self
            .seat
            .get_keyboard()
            .and_then(|keyboard| keyboard.current_focus());
        self.layout.windows().into_iter().find(|window| {
            window
                .toplevel()
                .is_some_and(|toplevel| Some(toplevel.wl_surface()) == focused_surface.as_ref())
        })
    }

    pub(crate) fn focus_direction(&mut self, direction: FocusDirection, serial: Serial) {
        let Some(geometry) = self
            .space
            .outputs()
            .next()
            .and_then(|output| self.space.output_geometry(output))
        else {
            return;
        };
        let focused_window = self.focused_window();
        if let Some(window) = self.layout.neighbor(
            focused_window.as_ref(),
            direction,
            geometry.size.w,
            geometry.size.h,
            16,
        ) {
            self.focus_window(Some(&window), serial);
        }
    }

    pub(crate) fn add_window(&mut self, surface: ToplevelSurface) {
        let focused_window = self.focused_window();
        let window = Window::new_wayland_window(surface);

        self.layout.insert(
            window.clone(),
            focused_window.as_ref(),
            self.split_direction,
        );
        self.arrange();
        self.focus_window(Some(&window), smithay::utils::SERIAL_COUNTER.next_serial());
    }

    pub(crate) fn remove_window(&mut self, surface: &ToplevelSurface) {
        let window = self
            .layout
            .windows()
            .into_iter()
            .find(|window| window.toplevel() == Some(surface));

        if let Some(window) = window {
            self.layout.remove(&window);
            self.space.unmap_elem(&window);
            self.arrange();
        }
    }

    /// Focus the given window, or clear keyboard focus when given None.
    pub(crate) fn focus_window(&mut self, window: Option<&Window>, serial: Serial) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };

        let focused_surface: Option<WlSurface> = window
            .and_then(Window::toplevel)
            .map(|toplevel| toplevel.wl_surface().clone());

        if let Some(window) = window {
            self.space.raise_element(window, false);
        }

        for candidate in self.space.elements() {
            let activated = window == Some(candidate);

            candidate.set_activated(activated);

            if let Some(toplevel) = candidate.toplevel()
                && toplevel.is_initial_configure_sent()
            {
                toplevel.send_pending_configure();
            }
        }

        keyboard.set_focus(self, focused_surface, serial);
    }

    pub fn surface_under(
        &self,
        position: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        self.space
            .element_under(position)
            .and_then(|(window, location)| {
                window
                    .surface_under(position - location.to_f64(), WindowSurfaceType::ALL)
                    .map(|(s, p)| (s, (p + location).to_f64()))
            })
    }
}

#[derive(Default)]
pub struct ClientState {
    pub compositor_state: CompositorClientState,
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _client_id: ClientId, _reason: DisconnectReason) {}
}
