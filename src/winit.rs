// Adapted from Smithay 0.7.0 Smallvil. See LICENSES/Smithay-MIT.txt.
use std::time::Duration;

use smithay::{
    backend::{
        renderer::{damage::OutputDamageTracker, gles::GlesRenderer},
        winit::{self, WinitEvent, WinitGraphicsBackend},
    },
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::{calloop::EventLoop, winit::window::CursorIcon},
    utils::Transform,
};

use crate::{
    CalloopData, Compositor,
    decorations::{DecorationElement, DecorationRenderer},
};

pub fn init_winit(
    event_loop: &mut EventLoop<CalloopData>,
    data: &mut CalloopData,
) -> Result<(), Box<dyn std::error::Error>> {
    let display_handle = &mut data.display_handle;
    let state = &mut data.state;

    let (mut backend, winit) = winit::init()?;

    backend.window().set_title("FractalWM");

    let mode = Mode {
        size: backend.window_size(),
        refresh: 60_000,
    };

    let output = Output::new(
        "winit".to_string(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: "Smithay".into(),
            model: "Winit".into(),
        },
    );
    let _global = output.create_global::<Compositor>(display_handle);
    output.change_current_state(
        Some(mode),
        Some(Transform::Flipped180),
        None,
        Some((0, 0).into()),
    );
    output.set_preferred(mode);

    state.space.map_output(&output, (0, 0));

    let mut damage_tracker = OutputDamageTracker::from_output(&output);
    let mut decorations = DecorationRenderer::default();

    event_loop
        .handle()
        .insert_source(winit, move |event, _, data| {
            let display = &mut data.display_handle;
            let state = &mut data.state;

            match event {
                WinitEvent::Resized { size, .. } => {
                    state.cancel_seam_drag();
                    state.cancel_layout_drag();
                    state.cancel_region_selection();
                    output.change_current_state(
                        Some(Mode {
                            size,
                            refresh: 60_000,
                        }),
                        None,
                        None,
                        None,
                    );
                    state.arrange();
                }
                WinitEvent::Focus(false) => {
                    state.release_host_input();
                    backend.window().set_cursor(CursorIcon::Default);
                }
                WinitEvent::Input(event) => {
                    state.process_input_event(event);

                    backend
                        .window()
                        .set_cursor(if state.pointer_drag.is_some() {
                            CursorIcon::Grabbing
                        } else if state.region_selection.is_some() {
                            CursorIcon::Crosshair
                        } else if let Some(direction) = state.seam_cursor() {
                            match direction {
                                fractal_core::SplitDirection::Right => CursorIcon::EwResize,
                                fractal_core::SplitDirection::Below => CursorIcon::NsResize,
                            }
                        } else {
                            CursorIcon::Default
                        });
                }
                WinitEvent::Redraw => {
                    if let Err(error) = render_frame(
                        &mut backend,
                        &output,
                        state,
                        &mut damage_tracker,
                        &mut decorations,
                    ) {
                        tracing::error!(%error, "Failed to render frame");

                        state.loop_signal.stop();
                        return;
                    }

                    for window in state.space.elements() {
                        window.send_frame(
                            &output,
                            state.start_time.elapsed(),
                            Some(Duration::ZERO),
                            |_, _| Some(output.clone()),
                        )
                    }

                    state.space.refresh();
                    state.popups.cleanup();
                    let _ = display.flush_clients();

                    // Ask for redraw to schedule new frame.
                    backend.window().request_redraw();
                }
                WinitEvent::CloseRequested => {
                    state.loop_signal.stop();
                }
                _ => (),
            };
        })?;

    Ok(())
}

fn render_frame(
    backend: &mut WinitGraphicsBackend<GlesRenderer>,
    output: &Output,
    state: &Compositor,
    damage_tracker: &mut OutputDamageTracker,
    decorations: &mut DecorationRenderer,
) -> Result<(), Box<dyn std::error::Error>> {
    let damage = {
        let (renderer, mut framebuffer) = backend.bind()?;

        let elements = decorations.elements(state, renderer)?;
        let result = smithay::desktop::space::render_output::<_, DecorationElement, _, _>(
            output,
            renderer,
            &mut framebuffer,
            1.0,
            // GlesRenderer makes the EGL surface current during rendering, so
            // querying buffer age before this call can fail with EGL_BAD_SURFACE.
            // Use age zero to repaint the full output whenever the scene changes.
            0,
            [&state.space],
            &elements,
            damage_tracker,
            state.config.appearance.background,
        )?;

        result.damage.cloned()
    };

    if let Some(damage) = damage {
        backend.submit(Some(&damage))?;
    }

    Ok(())
}
