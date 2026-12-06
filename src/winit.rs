// Adapted from Smithay 0.7.0 Smallvil. See LICENSES/Smithay-MIT.txt.
use std::time::Duration;

use smithay::{
    backend::{
        renderer::{
            damage::OutputDamageTracker,
            element::{
                Kind, render_elements,
                surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
                utils::{CropRenderElement, Relocate, RelocateRenderElement, RescaleRenderElement},
            },
            gles::GlesRenderer,
        },
        winit::{self, WinitEvent, WinitGraphicsBackend},
    },
    desktop::PopupManager,
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::{calloop::EventLoop, winit::window::CursorIcon},
    utils::{Rectangle, Transform},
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
                    state.advance_visuals();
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

                    for window in state.layout.windows() {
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
    _output: &Output,
    state: &Compositor,
    damage_tracker: &mut OutputDamageTracker,
    decorations: &mut DecorationRenderer,
) -> Result<(), Box<dyn std::error::Error>> {
    let damage = {
        let (renderer, mut framebuffer) = backend.bind()?;

        let elements = frame_elements(state, renderer, decorations)?;
        let result = damage_tracker.render_output(
            renderer,
            &mut framebuffer,
            0,
            &elements,
            state.config.appearance.background,
        )?;

        result.damage.cloned()
    };

    if let Some(damage) = damage {
        backend.submit(Some(&damage))?;
    }

    Ok(())
}

pub(crate) fn frame_elements(
    state: &Compositor,
    renderer: &mut GlesRenderer,
    decorations: &mut DecorationRenderer,
) -> Result<Vec<FrameElement>, Box<dyn std::error::Error>> {
    Ok({
        let mut elements: Vec<FrameElement> = decorations
            .elements(state, renderer)?
            .into_iter()
            .map(FrameElement::Decoration)
            .collect();
        let scene = state.decoration_scene();
        let output_rect = state.output_rect();
        let output_crop = Rectangle::new(
            (output_rect.x, output_rect.y).into(),
            (output_rect.width, output_rect.height).into(),
        );
        let moved = state.dragged_windows();
        let mut lifted_elements = Vec::new();
        for tile in scene.windows.iter().rev().filter(|tile| !tile.frame_only) {
            let mut window_elements = Vec::new();
            let geometry = tile.window.geometry();
            let scale = (f64::from(tile.content.width) / f64::from(geometry.size.w.max(1)))
                .max(f64::from(tile.content.height) / f64::from(geometry.size.h.max(1)));
            let origin = (
                (f64::from(tile.content.x) - f64::from(geometry.loc.x) * scale).round() as i32,
                (f64::from(tile.content.y) - f64::from(geometry.loc.y) * scale).round() as i32,
            );
            let Some(toplevel) = tile.window.toplevel() else {
                continue;
            };
            let transform = |element| {
                RelocateRenderElement::from_element(
                    RescaleRenderElement::from_element(element, (0, 0).into(), scale),
                    origin,
                    Relocate::Relative,
                )
            };
            for (popup, offset) in PopupManager::popups_for_surface(toplevel.wl_surface()) {
                let location = geometry.loc + offset - popup.geometry().loc;
                let surfaces: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                    render_elements_from_surface_tree(
                        renderer,
                        popup.wl_surface(),
                        location.to_physical_precise_round(1.0),
                        1.0,
                        1.0,
                        Kind::Unspecified,
                    );
                window_elements.extend(surfaces.into_iter().filter_map(|element| {
                    CropRenderElement::from_element(transform(element), 1.0, output_crop)
                        .map(FrameElement::Surface)
                }));
            }
            let radius = if state.fullscreen_window.is_some() {
                0
            } else {
                state
                    .config
                    .appearance
                    .corner_radius
                    .saturating_sub(state.config.appearance.border_width)
            };
            let clips = crate::policy::behavior::query(fractal_core::desktop::RoundedRegion {
                rect: tile.content,
                radius,
                border: None,
            });
            for clip in clips {
                let content_crop =
                    Rectangle::new((clip.x, clip.y).into(), (clip.width, clip.height).into());
                let Some(crop) = output_crop.intersection(content_crop) else {
                    continue;
                };
                let surfaces: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                    render_elements_from_surface_tree(
                        renderer,
                        toplevel.wl_surface(),
                        (0, 0),
                        1.0,
                        1.0,
                        Kind::Unspecified,
                    );
                window_elements.extend(surfaces.into_iter().filter_map(|element| {
                    CropRenderElement::from_element(transform(element), 1.0, crop)
                        .map(FrameElement::Surface)
                }));
            }
            if moved.contains(&tile.window) {
                lifted_elements.extend(window_elements);
            } else {
                elements.extend(window_elements);
            }
        }
        lifted_elements.extend(elements);
        lifted_elements
    })
}

render_elements! {
    pub(crate) FrameElement<=GlesRenderer>;
    Decoration=DecorationElement,
    Surface=CropRenderElement<RelocateRenderElement<RescaleRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>>>,
}
