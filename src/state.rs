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

use crate::policy::Layout;
use crate::{
    CalloopData,
    config::Config,
    launcher::{LaunchCommand, Launcher},
};
use fractal_core::FocusDirection;
use smithay::input::keyboard::Keycode;

pub struct Compositor {
    pub start_time: std::time::Instant,
    pub socket_name: OsString,
    pub display_handle: DisplayHandle,

    pub space: Space<Window>,
    pub(crate) layout: Layout<Window>,
    pub(crate) fullscreen_window: Option<Window>,
    pub(crate) navigation: crate::navigation::ViewNavigation<Window>,
    pub(crate) camera: crate::camera::Camera,
    pub(crate) scene_motion: crate::motion::SceneMotion,
    pub(crate) last_pointer_click: Option<(std::time::Duration, Window)>,
    pub(crate) double_click_candidate: Option<Window>,
    pub(crate) region_selection: Option<crate::selection::RegionSelection>,
    pub(crate) zoom_scroll: crate::selection::ZoomScroll,
    pub(crate) keybindings_modal: Option<usize>,
    pub(crate) config: Config,
    pub(crate) text: std::cell::RefCell<crate::text::TextRenderer>,
    pub(crate) intercepted_keys: Vec<Keycode>,
    pub(crate) pointer_drag: Option<crate::interaction::PointerDrag>,
    pub(crate) seam_drag: Option<crate::interaction::SeamDrag>,
    pub(crate) keyboard_resize: Option<crate::interaction::KeyboardResize>,
    pub(crate) intercepted_buttons: Vec<u32>,
    pub(crate) held_buttons: Vec<u32>,
    launcher: Launcher,
    pub loop_signal: LoopSignal,
    pub(crate) native_session: bool,
    pub(crate) requested_vt: Option<u8>,
    pub(crate) restart_requested: bool,
    pub(crate) restart_executable: Option<std::path::PathBuf>,
    pub(crate) development: Option<crate::development::Development>,

    // Smithay State
    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub xdg_decoration_state: smithay::wayland::shell::xdg::decoration::XdgDecorationState,
    pub(crate) cursor_image: smithay::input::pointer::CursorImageStatus,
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
        config: Config,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let start_time = std::time::Instant::now();

        let display_handle = display.handle();

        let compositor_state = CompositorState::new::<Self>(&display_handle);
        let xdg_shell_state = XdgShellState::new::<Self>(&display_handle);
        let xdg_decoration_state =
            smithay::wayland::shell::xdg::decoration::XdgDecorationState::new::<Self>(
                &display_handle,
            );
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
            fullscreen_window: None,
            navigation: crate::navigation::ViewNavigation::default(),
            camera: crate::camera::Camera::default(),
            scene_motion: crate::motion::SceneMotion::default(),
            last_pointer_click: None,
            double_click_candidate: None,
            region_selection: None,
            zoom_scroll: crate::selection::ZoomScroll::default(),
            keybindings_modal: None,
            config,
            text: std::cell::RefCell::new(crate::text::TextRenderer::new()?),
            intercepted_keys: Vec::new(),
            pointer_drag: None,
            seam_drag: None,
            keyboard_resize: None,
            intercepted_buttons: Vec::new(),
            held_buttons: Vec::new(),
            launcher: Launcher::new(command),
            loop_signal,
            native_session: false,
            requested_vt: None,
            restart_requested: false,
            restart_executable: None,
            development: None,
            socket_name,

            compositor_state,
            xdg_shell_state,
            xdg_decoration_state,
            cursor_image: smithay::input::pointer::CursorImageStatus::default_named(),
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
        self.navigation.retain(&self.layout.windows());
        self.retarget_camera();
        let rectangles: Vec<_> = self
            .target_decoration_scene()
            .windows
            .into_iter()
            .filter(|tile| crate::decorations::intersects(tile.outer, self.output_rect()))
            .map(|tile| (tile.window, tile.content))
            .collect();
        for window in self.layout.windows() {
            if !rectangles
                .iter()
                .any(|(visible, rect)| *visible == window && rect.width > 0 && rect.height > 0)
            {
                self.space.unmap_elem(&window);
            }
        }

        for (window, rect) in rectangles {
            if rect.width == 0 || rect.height == 0 {
                self.space.unmap_elem(&window);
                continue;
            }

            self.space
                .map_element(window.clone(), (rect.x, rect.y), false);

            let toplevel = window.toplevel().unwrap();
            let output = self.output_rect();
            let client_size =
                smithay::wayland::compositor::with_states(toplevel.wl_surface(), |states| {
                    *states
                        .cached_state
                        .get::<smithay::wayland::shell::xdg::SurfaceCachedState>()
                        .current()
                });
            let size = crate::sizing::configure_size(
                (rect.width, rect.height),
                (
                    client_size.min_size.w.max(80),
                    client_size.min_size.h.max(28),
                ),
                (client_size.max_size.w, client_size.max_size.h),
                (output.width, output.height),
            );
            let freeze = self.pointer_drag.is_some()
                || self.camera.gesture.is_some()
                || self.camera.wheel_deadline.is_some();
            let initial_configure_sent = toplevel.is_initial_configure_sent();
            toplevel.with_pending_state(|state| {
                if !freeze || !initial_configure_sent {
                    state.size = Some(size.into());
                }
                for edge in [
                    ToplevelState::TiledLeft,
                    ToplevelState::TiledRight,
                    ToplevelState::TiledTop,
                    ToplevelState::TiledBottom,
                ] {
                    if self.fullscreen_window.as_ref() == Some(&window) {
                        state.states.unset(edge);
                    } else {
                        state.states.set(edge);
                    }
                }
            });

            // The initial configure is sent after the client's first commit.
            if toplevel.is_initial_configure_sent() {
                toplevel.send_pending_configure();
            }
        }

        // Layout changes can replace the surface beneath a stationary pointer.
        if let Some(pointer) = self.seat.get_pointer() {
            let location = pointer.current_location();
            let under = if self.pointer_drag.is_some()
                || self.region_selection.is_some()
                || self.seam_drag.is_some()
            {
                None
            } else {
                self.surface_under(location)
            };
            pointer.motion(
                self,
                under,
                &smithay::input::pointer::MotionEvent {
                    location,
                    serial: smithay::utils::SERIAL_COUNTER.next_serial(),
                    time: self.start_time.elapsed().as_millis() as u32,
                },
            );
            pointer.frame(self);
        }
    }

    pub(crate) fn launch_window(&mut self) -> std::io::Result<()> {
        self.launcher.launch(&self.socket_name, self.native_session)
    }

    pub(crate) fn reload_config(&mut self, serial: Serial) {
        match self.config.reload() {
            Ok(config) => {
                self.cancel_seam_drag();
                self.cancel_region_selection();
                self.cancel_layout_drag();
                let focused = self.focused_window();
                if self.native_session
                    && config.appearance.color_scheme != self.config.appearance.color_scheme
                {
                    crate::appearance::apply(config.appearance.color_scheme);
                }
                self.config = config;
                self.arrange();
                // Keep keyboard focus on a mapped window after rearranging.
                let focus = focused.and_then(|window| {
                    if self.space.element_location(&window).is_some() {
                        Some(window)
                    } else {
                        self.space.elements().next_back().cloned()
                    }
                });
                self.focus_window(focus.as_ref(), serial);
                tracing::info!("Configuration reloaded");
            }
            Err(error) => {
                tracing::warn!(%error, "Configuration reload rejected; keeping current settings")
            }
        }
    }

    pub(crate) fn focused_window(&self) -> Option<Window> {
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
        if self.fullscreen_window.is_some() {
            self.set_fullscreen(None);
        }
        let rectangles: Vec<_> = self
            .decoration_scene()
            .windows
            .into_iter()
            .filter(|tile| {
                self.space.element_location(&tile.window).is_some()
                    && crate::decorations::intersects(tile.outer, self.output_rect())
            })
            .map(|tile| (tile.window, tile.content))
            .collect();
        if let Some(window) =
            self.layout
                .focus_neighbor(self.focused_window().as_ref(), &rectangles, direction)
        {
            self.focus_window(Some(&window), serial);
        }
    }

    pub(crate) fn add_window(&mut self, surface: ToplevelSurface) {
        self.cancel_layout_drag();
        self.cancel_region_selection();
        self.cancel_seam_drag();
        let focused_window = self.focused_window();
        let window = Window::new_wayland_window(surface);

        self.layout.insert(
            window.clone(),
            focused_window.as_ref(),
            self.config.layout.new_window.direction(),
        );
        self.navigation.include_new_window(window.clone());
        // New windows become visible and focused in the preserved tiled layout.
        if self.fullscreen_window.is_some() {
            self.set_fullscreen(None);
        } else {
            self.arrange();
        }
        let focus = if self.space.element_location(&window).is_some() {
            Some(window)
        } else {
            self.space.elements().next_back().cloned()
        };
        self.focus_window(focus.as_ref(), smithay::utils::SERIAL_COUNTER.next_serial());
    }

    pub(crate) fn cycle_tab(&mut self, backwards: bool, serial: Serial) {
        self.cancel_seam_drag();
        let Some(focused) = self.focused_window() else {
            return;
        };
        if let Some(window) = self.layout.cycle_tab(&focused, backwards) {
            let mut selection = self.navigation.current().to_vec();
            while !selection.is_empty() && !selection.contains(&window) {
                selection = self.layout.zoom_out_windows(&selection).unwrap_or_default();
            }
            self.navigation.reveal(selection);
            if self.fullscreen_window.is_some() {
                self.set_fullscreen(None);
            } else {
                self.arrange();
            }
            let focus = if self.space.element_location(&window).is_some() {
                Some(window)
            } else {
                self.space.elements().next_back().cloned()
            };
            self.focus_window(focus.as_ref(), serial);
        }
    }

    pub(crate) fn remove_window(&mut self, surface: &ToplevelSurface) {
        self.cancel_layout_drag();
        self.cancel_region_selection();
        self.cancel_seam_drag();
        let window = self
            .layout
            .windows()
            .into_iter()
            .find(|window| window.toplevel() == Some(surface));

        if let Some(window) = window {
            if self.fullscreen_window.as_ref() == Some(&window) {
                self.fullscreen_window = None;
            }
            self.layout.remove(&window);
            self.space.unmap_elem(&window);
            self.arrange();
        }
    }

    /// Change only the view; the recursive layout remains intact.
    pub(crate) fn set_fullscreen(&mut self, window: Option<Window>) {
        self.cancel_layout_drag();
        self.cancel_region_selection();
        self.cancel_seam_drag();
        if self.fullscreen_window == window {
            return;
        }
        self.fullscreen_window = window;
        for candidate in self.layout.windows() {
            if let Some(toplevel) = candidate.toplevel() {
                toplevel.with_pending_state(|state| {
                    if self.fullscreen_window.as_ref() == Some(&candidate) {
                        state.states.set(ToplevelState::Fullscreen);
                    } else {
                        state.states.unset(ToplevelState::Fullscreen);
                        state.fullscreen_output = None;
                    }
                });
            }
        }
        // Arrange first so mapped windows receive size and fullscreen state in
        // one configure. Also notify windows hidden by the new fullscreen view.
        self.arrange();
        for candidate in self.layout.windows() {
            if let Some(toplevel) = candidate.toplevel()
                && toplevel.is_initial_configure_sent()
            {
                toplevel.send_pending_configure();
            }
        }
    }

    pub(crate) fn toggle_fullscreen(&mut self, serial: Serial) {
        let Some(window) = self.focused_window() else {
            return;
        };
        if self.fullscreen_window.as_ref() == Some(&window) {
            self.set_fullscreen(None);
        } else {
            self.set_fullscreen(Some(window.clone()));
        }
        self.focus_window(Some(&window), serial);
    }

    /// Focus the given window, or clear keyboard focus when given None.
    pub(crate) fn focus_window(&mut self, window: Option<&Window>, serial: Serial) {
        if self.fullscreen_window.is_some() && self.fullscreen_window.as_ref() != window {
            self.set_fullscreen(None);
        }
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };

        let focused_surface: Option<WlSurface> = window
            .and_then(Window::toplevel)
            .map(|toplevel| toplevel.wl_surface().clone());

        if let Some(window) = window {
            self.space.raise_element(window, false);
        }

        for candidate in self.layout.windows() {
            let activated = window == Some(&candidate);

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
    ) -> Option<(crate::pointer::PointerSurface, Point<f64, Logical>)> {
        if self.keybindings_modal.is_some()
            || self.pointer_drag.is_some()
            || self.region_selection.is_some()
            || self.seam_drag.is_some()
            || self.camera.gesture.is_some()
        {
            return None;
        }
        let scene = self.decoration_scene();
        if scene
            .bars
            .iter()
            .any(|bar| crate::decorations::contains(*bar, position))
        {
            return None;
        }
        for tile in scene.windows.iter().rev() {
            if tile.frame_only {
                continue;
            }
            let window = &tile.window;
            let geometry = window.geometry();
            let scale = (f64::from(tile.content.width) / f64::from(geometry.size.w.max(1)))
                .max(f64::from(tile.content.height) / f64::from(geometry.size.h.max(1)));
            let origin = Point::<f64, Logical>::from((
                (f64::from(tile.content.x) - f64::from(geometry.loc.x) * scale).round(),
                (f64::from(tile.content.y) - f64::from(geometry.loc.y) * scale).round(),
            ));
            let relative = position - origin;
            let local = Point::from((relative.x / scale, relative.y / scale));
            let in_content = crate::decorations::contains(tile.content, position);
            let types = if in_content {
                WindowSurfaceType::ALL
            } else {
                WindowSurfaceType::POPUP | WindowSurfaceType::SUBSURFACE
            };
            if let Some((surface, offset)) = window.surface_under(local, types) {
                let offset = offset.to_f64();
                let origin = origin + Point::from((offset.x * scale, offset.y * scale));
                return Some((
                    crate::pointer::PointerSurface {
                        surface,
                        scale,
                        root: Some(window.clone()),
                        offset,
                        origin,
                    },
                    origin,
                ));
            }
        }
        None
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
