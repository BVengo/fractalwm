// Session setup follows Smithay 0.7.0 Anvil. See LICENSES/Smithay-MIT.txt.
//! Direct DRM/GBM output and libinput, owned by the stable compositor host.
//! This first native backend drives one connected output on one GPU.
use crate::{CalloopData, decorations::DecorationRenderer};
use smithay::{
    backend::{
        allocator::{
            Fourcc,
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
        },
        drm::{DrmDevice, DrmDeviceFd, DrmEvent, GbmBufferedSurface},
        egl::{EGLContext, EGLDisplay},
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{
            Bind,
            damage::OutputDamageTracker,
            element::{
                Kind,
                memory::MemoryRenderBufferRenderElement,
                render_elements,
                surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
            },
            gles::GlesRenderer,
        },
        session::{Event as SessionEvent, Session, libseat::LibSeatSession},
        udev::{all_gpus, primary_gpu},
    },
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::{
        calloop::{
            EventLoop,
            timer::{TimeoutAction, Timer},
        },
        drm::control::{Device, ModeTypeFlags, connector},
        input::Libinput,
        rustix::fs::OFlags,
    },
    utils::{DeviceFd, Transform},
};
use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

type Surface = GbmBufferedSurface<GbmAllocator<DrmDeviceFd>, ()>;
struct Native {
    device: DrmDevice,
    renderer: GlesRenderer,
    surface: Surface,
    damage: OutputDamageTracker,
    decorations: DecorationRenderer,
    cursors: crate::cursor::Cursors,
    pending: bool,
}
impl Native {
    fn render(&mut self, data: &mut CalloopData) -> Result<(), Box<dyn std::error::Error>> {
        if self.pending || !self.device.is_active() {
            return Ok(());
        }
        data.state.advance_visuals();
        let (mut buffer, age) = self.surface.next_buffer()?;
        let mut elements: Vec<NativeElement> = vec![];
        if let Some(pointer) = data.state.seat.get_pointer() {
            use smithay::input::pointer::{CursorIcon, CursorImageStatus, CursorImageSurfaceData};
            use smithay::reexports::wayland_server::Resource;
            use smithay::wayland::compositor::with_states;
            let position = pointer.current_location();
            // Decorations and compositor grabs own the cursor outside client content.
            let image = if data.state.pointer_drag.is_some() {
                CursorImageStatus::Named(CursorIcon::Grabbing)
            } else if data.state.region_selection.is_some() {
                CursorImageStatus::Named(CursorIcon::Crosshair)
            } else if let Some(direction) = data.state.seam_cursor() {
                CursorImageStatus::Named(match direction {
                    fractal_core::SplitDirection::Right => CursorIcon::EwResize,
                    fractal_core::SplitDirection::Below => CursorIcon::NsResize,
                })
            } else if pointer.current_focus().is_none() || data.state.keybindings_modal.is_some() {
                CursorImageStatus::default_named()
            } else {
                data.state.cursor_image.clone()
            };
            match image {
                CursorImageStatus::Hidden => {}
                CursorImageStatus::Surface(surface) if surface.is_alive() => {
                    let hotspot = with_states(&surface, |states| {
                        states
                            .data_map
                            .get::<CursorImageSurfaceData>()
                            .map(|attributes| attributes.lock().unwrap().hotspot)
                            .unwrap_or_default()
                    });
                    let location = (position - hotspot.to_f64()).to_physical_precise_round(1.0);
                    let surfaces: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                        render_elements_from_surface_tree(
                            &mut self.renderer,
                            &surface,
                            location,
                            1.0,
                            1.0,
                            Kind::Cursor,
                        );
                    elements.extend(surfaces.into_iter().map(NativeElement::CursorSurface));
                    let output = data.state.space.outputs().next().unwrap();
                    smithay::desktop::utils::send_frames_surface_tree(
                        &surface,
                        output,
                        data.state.start_time.elapsed(),
                        Some(Duration::ZERO),
                        |_, _| Some(output.clone()),
                    );
                }
                image => {
                    let icon = match image {
                        CursorImageStatus::Named(icon) => icon,
                        _ => CursorIcon::Default,
                    };
                    let (buffer, hotspot) =
                        self.cursors.image(icon, data.state.start_time.elapsed());
                    elements.push(NativeElement::Cursor(
                        MemoryRenderBufferRenderElement::from_buffer(
                            &mut self.renderer,
                            (position - hotspot.to_f64()).to_physical(1.0),
                            buffer,
                            None,
                            None,
                            None,
                            Kind::Cursor,
                        )?,
                    ));
                }
            }
        }
        elements.extend(
            crate::winit::frame_elements(&data.state, &mut self.renderer, &mut self.decorations)?
                .into_iter()
                .map(NativeElement::Scene),
        );
        let mut target = self.renderer.bind(&mut buffer)?;
        let result = self.damage.render_output(
            &mut self.renderer,
            &mut target,
            age as usize,
            &elements,
            data.state.config.appearance.background,
        )?;
        let damage = result.damage.cloned();
        // Complete GPU writes before KMS scans out the buffer.
        result.sync.wait()?;
        self.surface.queue_buffer(None, damage, ())?;
        self.pending = true;
        for window in data.state.layout.windows() {
            window.send_frame(
                data.state.space.outputs().next().unwrap(),
                data.state.start_time.elapsed(),
                Some(Duration::ZERO),
                |_, _| Some(data.state.space.outputs().next().unwrap().clone()),
            );
        }
        data.state.space.refresh();
        data.state.popups.cleanup();
        data.display_handle.flush_clients()?;
        Ok(())
    }
}

pub(crate) fn init(
    event_loop: &mut EventLoop<CalloopData>,
    data: &mut CalloopData,
) -> Result<(), Box<dyn std::error::Error>> {
    let (mut session, notifier) = LibSeatSession::new()?;
    let path = std::env::var_os("FRACTALWM_DRM_DEVICE")
        .map(PathBuf::from)
        .or(primary_gpu(session.seat())?)
        .or_else(|| all_gpus(session.seat()).ok()?.into_iter().next())
        .ok_or("no DRM GPU found; run --backend native from a local VT or display manager")?;
    let fd = DrmDeviceFd::new(DeviceFd::from(session.open(
        &path,
        OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK,
    )?));
    let (mut device, drm_notifier) = DrmDevice::new(fd.clone(), true)?;
    let resources = device.resource_handles()?;
    let mut selected = None;
    for handle in resources.connectors() {
        let info = device.get_connector(*handle, true)?;
        if info.state() != connector::State::Connected {
            continue;
        }
        let Some(mode) = info
            .modes()
            .iter()
            .find(|mode| mode.mode_type().contains(ModeTypeFlags::PREFERRED))
            .or_else(|| info.modes().first())
            .copied()
        else {
            continue;
        };
        for encoder in info.encoders() {
            let encoder = device.get_encoder(*encoder)?;
            if let Some(crtc) = resources
                .filter_crtcs(encoder.possible_crtcs())
                .first()
                .copied()
            {
                selected = Some((info.clone(), crtc, mode));
                break;
            }
        }
        if selected.is_some() {
            break;
        }
    }
    let (connector, crtc, mode) =
        selected.ok_or("no connected DRM output with a usable mode and CRTC")?;
    let gbm = GbmDevice::new(fd)?;
    // SAFETY: EGL owns a GBM device clone and the DRM device outlives the renderer.
    let display = unsafe { EGLDisplay::new(gbm.clone())? };
    let context = EGLContext::new(&display)?;
    // SAFETY: this context is dedicated to this renderer on the event-loop thread.
    let renderer = unsafe { GlesRenderer::new(context)? };
    let surface = GbmBufferedSurface::new(
        device.create_surface(crtc, mode, &[connector.handle()])?,
        GbmAllocator::new(gbm, GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT),
        &[Fourcc::Argb8888, Fourcc::Abgr8888],
        display.dmabuf_render_formats().iter().copied(),
    )?;
    let output = Output::new(
        format!(
            "{}-{}",
            connector.interface().as_str(),
            connector.interface_id()
        ),
        PhysicalProperties {
            size: connector
                .size()
                .map(|(w, h)| (w as i32, h as i32))
                .unwrap_or((0, 0))
                .into(),
            subpixel: Subpixel::Unknown,
            make: "DRM".into(),
            model: format!("{}", path.display()),
        },
    );
    output.create_global::<crate::Compositor>(&data.display_handle);
    let mode = Mode::from(mode);
    output.change_current_state(
        Some(mode),
        Some(Transform::Normal),
        None,
        Some((0, 0).into()),
    );
    output.set_preferred(mode);
    data.state.space.map_output(&output, (0, 0));
    data.state.arrange();
    let native = Rc::new(RefCell::new(Native {
        device,
        renderer,
        surface,
        damage: OutputDamageTracker::from_output(&output),
        decorations: DecorationRenderer::default(),
        cursors: crate::cursor::Cursors::new(),
        pending: false,
    }));
    let handle = event_loop.handle();
    let frames = native.clone();
    handle.insert_source(drm_notifier, move |event, _, data| {
        if let DrmEvent::VBlank(received) = event {
            if received != crtc {
                return;
            }
            let mut native = frames.borrow_mut();
            if let Err(error) = native.surface.frame_submitted() {
                tracing::warn!(%error,"Failed to complete native frame");
            }
            native.pending = false;
            if let Err(error) = native.render(data) {
                tracing::error!(%error,"Native render failed");
            }
        }
    })?;
    let mut input =
        Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(session.clone().into());
    input
        .udev_assign_seat(&session.seat())
        .map_err(|_| "could not assign libinput seat")?;
    let backend = LibinputInputBackend::new(input.clone());
    let mut vt_session = session.clone();
    handle.insert_source(backend, move |event, _, data| {
        data.state.process_input_event(event);
        if let Some(vt) = data.state.requested_vt.take() {
            data.state.release_host_input();
            if let Err(error) = vt_session.change_vt(i32::from(vt)) {
                tracing::warn!(%error, "VT switch failed");
            }
        }
    })?;
    let sessions = native.clone();
    handle.insert_source(notifier, move |event, _, data| {
        let mut native = sessions.borrow_mut();
        match event {
            SessionEvent::PauseSession => {
                data.state.release_host_input();
                input.suspend();
                native.device.pause();
                // The last page-flip event can be lost while a VT is inactive.
                // Drain its pending buffer so resume can submit a fresh frame.
                let _ = native.surface.frame_submitted();
                native.pending = false;
            }
            SessionEvent::ActivateSession => {
                if let Err(error) = input.resume() {
                    tracing::warn!(?error, "Failed to resume libinput");
                }
                if let Err(error) = native.device.activate(true) {
                    tracing::error!(%error,"Failed to resume DRM");
                    return;
                }
                native.surface.reset_buffers();
                native.pending = false;
                native.damage = OutputDamageTracker::from_output(&output);
            }
        }
    })?;
    // Retry rendering if no flip was queued (startup, VT resume, transient errors).
    handle.insert_source(Timer::immediate(), move |_, _, data| {
        if let Err(error) = native.borrow_mut().render(data) {
            tracing::warn!(%error,"Native frame deferred");
        }
        TimeoutAction::ToDuration(Duration::from_millis(16))
    })?;
    tracing::info!(device=%path.display(),"Native compositor initialized (open shortcut help for configured session controls)");
    Ok(())
}
render_elements! {
    NativeElement<=GlesRenderer>;
    Cursor=MemoryRenderBufferRenderElement<GlesRenderer>,
    CursorSurface=WaylandSurfaceRenderElement<GlesRenderer>,
    Scene=crate::winit::FrameElement,
}
