//! Compositor decorations share geometry with layout, pointer hit testing and rendering.
use crate::Compositor;
use fractal_core::{DropPlacement, Rect};
use smithay::{
    backend::renderer::{
        element::{
            Kind,
            memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
            render_elements,
            solid::{SolidColorBuffer, SolidColorRenderElement},
        },
        gles::{GlesError, GlesRenderer},
    },
    desktop::Window,
    utils::{Logical, Point},
    wayland::{compositor::with_states, shell::xdg::XdgToplevelSurfaceData},
};

#[derive(Clone)]
pub(crate) struct WindowDecoration {
    pub window: Window,
    pub outer: Rect,
    pub content: Rect,
    pub frame_only: bool,
}

#[derive(Clone)]
pub(crate) struct TabDecoration {
    pub representative: Window,
    pub active: bool,
    pub rect: Rect,
    pub path: Vec<usize>,
    pub title: String,
    pub members: Vec<Window>,
}

#[derive(Clone)]
pub(crate) struct TabGroupDecoration {
    pub members: Vec<Window>,
    pub rect: Rect,
    pub bounds: Rect,
    pub path: Vec<usize>,
}

#[derive(Clone, Default)]
pub(crate) struct DecorationScene {
    pub windows: Vec<WindowDecoration>,
    pub tabs: Vec<TabDecoration>,
    pub bars: Vec<Rect>,
    pub groups: Vec<TabGroupDecoration>,
    pub seams: Vec<fractal_core::SplitSeam>,
}

impl DecorationScene {
    pub(crate) fn motion_targets(&self) -> Vec<(crate::motion::VisualKey, Rect)> {
        use crate::motion::VisualKey;
        self.windows
            .iter()
            .map(|w| (VisualKey::Window(w.window.clone()), w.outer))
            .chain(
                self.tabs
                    .iter()
                    .map(|t| (VisualKey::Tab(t.members.clone()), t.rect)),
            )
            .chain(self.groups.iter().flat_map(|g| {
                [
                    (VisualKey::Bar(g.members.clone()), g.rect),
                    (VisualKey::Group(g.members.clone()), g.bounds),
                ]
            }))
            .collect()
    }
}

impl Compositor {
    pub(crate) fn base_decoration_scene(&self) -> DecorationScene {
        self.decoration_scene_for_layout(&self.layout)
    }

    pub(crate) fn decoration_scene_for_layout(
        &self,
        layout: &crate::policy::Layout<Window>,
    ) -> DecorationScene {
        self.scene_for_camera(layout, self.camera.current)
    }

    pub(crate) fn target_decoration_scene(&self) -> DecorationScene {
        self.scene_for_camera(&self.layout, self.camera.target)
    }

    fn scene_for_camera(
        &self,
        layout: &crate::policy::Layout<Window>,
        camera: crate::camera::CameraRect,
    ) -> DecorationScene {
        let output = self.output_rect();
        if let Some(window) = &self.fullscreen_window {
            return DecorationScene {
                windows: vec![WindowDecoration {
                    window: window.clone(),
                    outer: output,
                    content: output,
                    frame_only: false,
                }],
                ..Default::default()
            };
        }
        let appearance = &self.config.appearance;
        let scene = self.world_scene(layout);
        let bounds = self.layout_bounds();
        let project = |rect| camera.project(rect, bounds);
        let mut tabs = Vec::new();
        let mut bars = Vec::new();
        let mut groups = Vec::new();
        let mut adjustments: Vec<(Vec<Window>, Rect, Rect)> = Vec::new();
        let adjusted =
            |mut rect: Rect, members: &[Window], adjustments: &[(Vec<Window>, Rect, Rect)]| {
                for (ancestor, from, to) in adjustments {
                    if !members.is_empty() && members.iter().all(|id| ancestor.contains(id)) {
                        rect = crate::camera::remap(rect, *from, *to);
                    }
                }
                rect
            };
        for bar in scene.tab_bars {
            let path = bar
                .tabs
                .first()
                .and_then(|tab| tab.path.split_last())
                .map(|(_, path)| path.to_vec())
                .unwrap_or_default();
            let members = layout.windows_at(&path);
            let group_bounds = adjusted(project(bar.bounds), &members, &adjustments);
            let mut rect = adjusted(project(bar.rect), &members, &adjustments);
            let child_world = Rect {
                y: bar.rect.y + bar.rect.height,
                height: (bar.bounds.height - bar.rect.height).max(1),
                ..bar.bounds
            };
            let child = adjusted(project(child_world), &members, &adjustments);
            if rect.y >= bounds.y - 1 {
                rect.height = appearance
                    .tab_height
                    .min(group_bounds.height.saturating_sub(1))
                    .max(0);
                let fixed = Rect {
                    y: rect.y + rect.height,
                    height: (group_bounds.height - rect.height).max(1),
                    ..group_bounds
                };
                adjustments.push((members.clone(), child, fixed));
            }
            groups.push(TabGroupDecoration {
                members,
                rect,
                bounds: group_bounds,
                path,
            });
            let titles: Vec<_> = bar
                .tabs
                .iter()
                .map(|tab| window_title(&tab.representative))
                .collect();
            let widths: Vec<_> = titles
                .iter()
                .map(|title| {
                    self.text
                        .borrow_mut()
                        .measure(title)
                        .saturating_add(appearance.tab_padding.saturating_mul(2))
                        .saturating_add(1)
                        .clamp(100, 240)
                })
                .collect();
            let rectangles = compact_tabs(rect, &widths);
            bars.push(rect);
            tabs.extend(bar.tabs.into_iter().zip(titles).zip(rectangles).map(
                |((tab, title), rect)| TabDecoration {
                    members: layout.windows_at(&tab.path),
                    representative: tab.representative,
                    active: tab.active,
                    rect,
                    path: tab.path,
                    title,
                },
            ));
        }
        let windows = scene
            .windows
            .into_iter()
            .map(|(window, world_outer)| {
                let outer = adjusted(
                    project(world_outer),
                    std::slice::from_ref(&window),
                    &adjustments,
                );
                let frame_only = outer.width < 80 || outer.height < 52;
                WindowDecoration {
                    window,
                    outer,
                    content: inset(outer, appearance.border_width),
                    frame_only,
                }
            })
            .collect();
        let seams = scene
            .seams
            .into_iter()
            .map(|mut seam| {
                let members = layout.windows_at(&seam.path);
                seam.rect = adjusted(project(seam.rect), &members, &adjustments);
                seam.bounds = adjusted(project(seam.bounds), &members, &adjustments);
                seam
            })
            .collect();
        DecorationScene {
            windows,
            tabs,
            bars,
            groups,
            seams,
        }
    }

    pub(crate) fn desired_decoration_scene(&self) -> DecorationScene {
        let preview = self.drag_preview_layout();
        let preview_layout = preview.as_ref().unwrap_or(&self.layout);
        let mut scene = self.decoration_scene_for_layout(preview_layout);
        let moved = self.dragged_windows();
        if let (Some(source), Some(lifted)) = (self.drag_source_rect(), self.lifted_drag_rect()) {
            let original = self.base_decoration_scene();
            scene.windows.retain(|tile| !moved.contains(&tile.window));
            scene
                .tabs
                .retain(|tab| !moved.contains(&tab.representative));
            scene.groups.retain(|group| {
                group.members.is_empty() || !group.members.iter().all(|w| moved.contains(w))
            });
            for mut tile in original
                .windows
                .into_iter()
                .filter(|tile| moved.contains(&tile.window))
            {
                tile.outer = crate::camera::remap(tile.outer, source, lifted);
                tile.content = inset(tile.outer, self.config.appearance.border_width);
                tile.frame_only = false;
                scene.windows.push(tile);
            }
            for mut tab in original
                .tabs
                .into_iter()
                .filter(|tab| moved.contains(&tab.representative))
            {
                tab.rect = crate::camera::remap(tab.rect, source, lifted);
                scene.tabs.push(tab);
            }
            for mut group in original.groups.into_iter().filter(|group| {
                !group.members.is_empty() && group.members.iter().all(|w| moved.contains(w))
            }) {
                group.rect = crate::camera::remap(group.rect, source, lifted);
                group.bounds = crate::camera::remap(group.bounds, source, lifted);
                scene.groups.push(group);
            }
        }
        scene.bars = scene.groups.iter().map(|g| g.rect).collect();
        scene
    }

    pub(crate) fn decoration_scene(&self) -> DecorationScene {
        use crate::motion::VisualKey;
        let mut scene = self.desired_decoration_scene();
        let now = self.start_time.elapsed();
        let moved = self.dragged_windows();
        if !self.camera.moving() && self.seam_drag.is_none() {
            for tile in &mut scene.windows {
                if !moved.contains(&tile.window) {
                    tile.outer = self.scene_motion.rect(
                        VisualKey::Window(tile.window.clone()),
                        tile.outer,
                        now,
                    );
                    tile.content = inset(tile.outer, self.config.appearance.border_width);
                }
            }
            for tab in &mut scene.tabs {
                if !moved.contains(&tab.representative) {
                    tab.rect =
                        self.scene_motion
                            .rect(VisualKey::Tab(tab.members.clone()), tab.rect, now);
                }
            }
            for group in &mut scene.groups {
                group.rect =
                    self.scene_motion
                        .rect(VisualKey::Bar(group.members.clone()), group.rect, now);
                group.bounds = self.scene_motion.rect(
                    VisualKey::Group(group.members.clone()),
                    group.bounds,
                    now,
                );
            }
        }
        if let Some((_, rect)) = self.lifted_tab_rect()
            && let Some(members) = self.drag_lifted_tab_identity()
            && let Some(tab) = scene.tabs.iter_mut().find(|tab| tab.members == members)
        {
            tab.rect = rect;
        }
        scene.bars = scene.groups.iter().map(|g| g.rect).collect();
        scene
    }
}

pub(crate) fn contains(rect: Rect, point: Point<f64, Logical>) -> bool {
    point.x >= f64::from(rect.x)
        && point.y >= f64::from(rect.y)
        && point.x < f64::from(rect.x) + f64::from(rect.width)
        && point.y < f64::from(rect.y) + f64::from(rect.height)
}

pub(crate) fn intersects(a: Rect, b: Rect) -> bool {
    a.width > 0
        && a.height > 0
        && b.width > 0
        && b.height > 0
        && i64::from(a.x) < i64::from(b.x) + i64::from(b.width)
        && i64::from(b.x) < i64::from(a.x) + i64::from(a.width)
        && i64::from(a.y) < i64::from(b.y) + i64::from(b.height)
        && i64::from(b.y) < i64::from(a.y) + i64::from(a.height)
}

fn inset(rect: Rect, width: i32) -> Rect {
    let x = width.max(0).min(rect.width.saturating_sub(1).max(0) / 2);
    let y = width.max(0).min(rect.height.saturating_sub(1).max(0) / 2);
    Rect {
        x: rect.x + x,
        y: rect.y + y,
        width: rect.width - 2 * x,
        height: rect.height - 2 * y,
    }
}

render_elements! {
    pub(crate) DecorationElement<=GlesRenderer>;
    Solid=SolidColorRenderElement,
    Text=MemoryRenderBufferRenderElement<GlesRenderer>,
}

#[derive(Default)]
pub(crate) struct DecorationRenderer {
    solids: Vec<SolidColorBuffer>,
    labels: Vec<CachedLabel>,
}

struct CachedLabel {
    text: String,
    width: i32,
    height: i32,
    color: [f32; 4],
    buffer: MemoryRenderBuffer,
}

impl DecorationRenderer {
    pub(crate) fn elements(
        &mut self,
        state: &Compositor,
        renderer: &mut GlesRenderer,
    ) -> Result<Vec<DecorationElement>, GlesError> {
        let mut scene = state.decoration_scene();
        let moved = state.dragged_windows();
        scene
            .windows
            .sort_by_key(|tile| !moved.contains(&tile.window));
        scene
            .tabs
            .sort_by_key(|tab| !tab.members.iter().all(|id| moved.contains(id)));
        let appearance = &state.config.appearance;
        let pointer = state
            .seat
            .get_pointer()
            .map(|pointer| pointer.current_location());
        let focused = state.focused_window();
        let mut solids = Vec::new();
        let mut labels = Vec::new();
        for tile in scene.windows {
            if tile.frame_only {
                let shape = crate::policy::behavior::query(fractal_core::desktop::RoundedRegion {
                    rect: tile.outer,
                    radius: appearance.corner_radius,
                    border: None,
                });
                solids.extend(
                    shape
                        .into_iter()
                        .map(|rect| (rect, appearance.tab_background)),
                );
                let title = window_title(&tile.window);
                let icon = title.chars().next().unwrap_or('•').to_string();
                labels.push((icon, tile.content, appearance.tab_active_text));
            }
            if state.fullscreen_window.is_some() {
                continue;
            }
            let color = if focused.as_ref() == Some(&tile.window) {
                appearance.border_active
            } else if pointer.is_some_and(|point| contains(tile.outer, point)) {
                appearance.border_selected
            } else {
                appearance.border_passive
            };
            let border = crate::policy::behavior::query(fractal_core::desktop::RoundedRegion {
                rect: tile.outer,
                radius: appearance.corner_radius,
                border: Some(appearance.border_width),
            });
            solids.extend(border.into_iter().map(|rect| (rect, color)));
        }
        // Reserve the full bar while keeping its tabs compact at the left edge.
        let bars = scene.bars;
        for tab in scene.tabs {
            let hovered = pointer.is_some_and(|point| contains(tab.rect, point));
            let background = if hovered {
                appearance.tab_selected
            } else if tab.active {
                appearance.tab_active
            } else {
                appearance.tab_background
            };
            let text_color = if tab.active {
                appearance.tab_active_text
            } else {
                appearance.tab_text
            };
            // Elements stack front to back, so the separator precedes the fill.
            // A small separator keeps adjacent tabs visible even with identical colors.
            solids.push((
                Rect {
                    x: tab.rect.x,
                    y: tab.rect.y,
                    width: tab.rect.width.min(1),
                    height: tab.rect.height,
                },
                appearance.border_passive,
            ));
            solids.push((tab.rect, background));
            let label = label_rect(tab.rect, appearance.tab_padding);
            if label.width > 0 && label.height > 0 {
                labels.push((tab.title, label, text_color));
            }
        }
        // Behind the individual tabs, paint unused bar space with the desktop color.
        solids.extend(bars.into_iter().map(|bar| (bar, appearance.background)));
        let mut elements = Vec::new();
        // Custom elements render from front to back, ahead of application surfaces.
        if let Some(target) = state.selection_target_preview() {
            let mut color = appearance.border_active;
            color[3] = 0.12;
            solids.push((target, color));
            solids.extend(
                outline(target, 2)
                    .into_iter()
                    .map(|rect| (rect, appearance.border_active)),
            );
        }
        if let Some(source) = state.drag_source_rect() {
            solids.extend(
                outline(source, 1)
                    .into_iter()
                    .map(|rect| (rect, appearance.border_passive)),
            );
        }
        if let Some(preview) = state.drop_preview() {
            let mut overlay = Vec::new();
            let mut color = appearance.border_active;
            color[3] = if preview.placement == DropPlacement::Tab {
                0.18
            } else {
                0.3
            };
            if preview.reorder {
                overlay.push((preview.rect, appearance.border_active));
            } else {
                // A tab drop keeps the whole region and adds a tab strip. A
                // tiling drop highlights exactly the future half of the region.
                if preview.placement == DropPlacement::Tab {
                    let strip_height = appearance.tab_height.max(20).min(preview.rect.height);
                    let tab_width = (preview.rect.width / 2).min(120);
                    overlay.push((
                        Rect {
                            width: tab_width,
                            height: strip_height,
                            ..preview.rect
                        },
                        appearance.tab_active,
                    ));
                    overlay.push((
                        Rect {
                            x: preview.rect.x + tab_width,
                            width: tab_width,
                            height: strip_height,
                            ..preview.rect
                        },
                        appearance.tab_selected,
                    ));
                }
                overlay.extend(
                    outline(preview.rect, 2)
                        .into_iter()
                        .map(|rect| (rect, appearance.border_active)),
                );
                overlay.push((preview.rect, color));
            }
            let base_count = overlay.len();
            let choices: Vec<_> = if preview.tab_bar || preview.reorder {
                vec![(preview.placement, preview.label, preview.target_rect)]
            } else {
                docking_choices(preview.target_rect)
                    .into_iter()
                    .map(|(placement, rect)| (placement, drop_label(placement), rect))
                    .collect()
            };
            for (placement, label, zone) in choices {
                let width = state
                    .text
                    .borrow_mut()
                    .measure(label)
                    .saturating_add(18)
                    .min(zone.width);
                let height = 26.min(zone.height);
                if width < 20 || height < 18 {
                    continue;
                }
                let chip = Rect {
                    x: zone.x + (zone.width - width) / 2,
                    y: zone.y + (zone.height - height) / 2,
                    width,
                    height,
                };
                let active = placement == preview.placement;
                overlay.extend(outline(chip, 1).into_iter().map(|rect| {
                    (
                        rect,
                        if active {
                            appearance.border_active
                        } else {
                            appearance.border_passive
                        },
                    )
                }));
                overlay.push((
                    chip,
                    if active {
                        appearance.tab_active
                    } else {
                        appearance.tab_background
                    },
                ));
                labels.push((
                    label.to_owned(),
                    label_rect(chip, 6),
                    if active {
                        appearance.tab_active_text
                    } else {
                        appearance.tab_text
                    },
                ));
            }
            // Docking targets sit ahead of the drop fill and normal chrome.
            let mut choices = overlay.split_off(base_count);
            choices.append(&mut overlay);
            choices.append(&mut solids);
            solids = choices;
        }
        if let Some(rect) = state.seam_preview() {
            let mut color = appearance.border_active;
            color[3] = if state.seam_drag.is_some() {
                0.65
            } else {
                0.35
            };
            solids.insert(0, (rect, color));
        }
        if let Some(rect) = state.selection_preview() {
            let mut color = appearance.border_active;
            color[3] = 0.2;
            let mut overlay: Vec<_> = outline(rect, 2)
                .into_iter()
                .map(|edge| (edge, appearance.border_active))
                .collect();
            overlay.push((rect, color));
            overlay.append(&mut solids);
            solids = overlay;
        }
        if let Some(offset) = state.keybindings_modal {
            let help = crate::keybindings::HelpLayout::new(state.output_rect());
            let entries = state.help_entries();
            let offset = offset.min(help.maximum_offset(&entries));
            let rows = help.visible_rows(&entries, offset);
            // All labels precede solids in the render list. Hide underlying labels
            // so they cannot bleed through the modal's opaque panel and dimmer.
            labels.clear();
            solids.clear();

            labels.push((
                "Keyboard shortcuts".into(),
                Rect {
                    x: help.panel.x + 20,
                    y: help.panel.y + 16,
                    width: (help.panel.width - 40).max(1),
                    height: 24,
                },
                appearance.tab_active_text,
            ));
            for &(index, rect) in &rows {
                let (binding, description) = &entries[index];
                let mut text = state.text.borrow_mut();
                let key_width = binding
                    .split(" / ")
                    .map(|shortcut| {
                        shortcut
                            .split('+')
                            .map(|key| text.measure(key) + 16)
                            .sum::<i32>()
                            + (shortcut.split('+').count() as i32 - 1) * 16
                    })
                    .max()
                    .unwrap_or(0)
                    .min(rect.width * 3 / 5);
                let key_left = rect.x + rect.width - key_width;
                labels.push((
                    description.to_string(),
                    Rect {
                        width: (key_left - rect.x - 20).max(1),
                        height: 26,
                        ..rect
                    },
                    appearance.tab_active_text,
                ));
                for (line, shortcut) in binding.split(" / ").enumerate() {
                    let keys: Vec<_> = shortcut.split('+').collect();
                    let natural_width = keys.iter().map(|key| text.measure(key) + 16).sum::<i32>()
                        + (keys.len() as i32 - 1) * 16;
                    let available = (key_width - (keys.len() as i32 - 1) * 16).max(0);
                    let natural_pills = (natural_width - (keys.len() as i32 - 1) * 16).max(1);
                    let widths: Vec<_> = keys
                        .iter()
                        .map(|key| {
                            ((text.measure(key) + 16) * available / natural_pills)
                                .min(text.measure(key) + 16)
                        })
                        .collect();
                    let mut x = rect.x + rect.width
                        - widths.iter().sum::<i32>()
                        - (keys.len() as i32 - 1) * 16;
                    for (part, (key, &width)) in keys.iter().zip(&widths).enumerate() {
                        let chip = Rect {
                            x,
                            y: rect.y + line as i32 * crate::keybindings::KEY_SPACING,
                            width,
                            height: crate::keybindings::KEY_HEIGHT,
                        };
                        if width > 0 {
                            solids.extend(
                                rounded_pill(chip)
                                    .into_iter()
                                    .map(|rect| (rect, appearance.tab_selected)),
                            );
                            if width > 8 {
                                let measured = text.measure(key).min(width - 8);
                                labels.push((
                                    key.to_string(),
                                    Rect {
                                        x: x + (width - measured) / 2,
                                        width: measured.max(1),
                                        ..chip
                                    },
                                    appearance.border_active,
                                ));
                            }
                        }
                        x += width;
                        if part + 1 < keys.len() {
                            labels.push((
                                "+".into(),
                                Rect {
                                    x: x + 3,
                                    width: 10,
                                    ..chip
                                },
                                appearance.tab_text,
                            ));
                            x += 16;
                        }
                    }
                }
            }
            solids.push((help.panel, appearance.tab_background));
            solids.push((state.output_rect(), [0.0, 0.0, 0.0, 0.72]));
            let end = rows.last().map_or(offset, |(index, _)| index + 1);
            labels.push((
                format!(
                    "{}–{} of {} · ↑/↓ or scroll · Esc to close",
                    if end == 0 { 0 } else { offset + 1 },
                    end,
                    entries.len()
                ),
                Rect {
                    x: help.panel.x + 20,
                    y: help.panel.y + help.panel.height - 32,
                    width: (help.panel.width - 40).max(1),
                    height: 20,
                },
                appearance.tab_text,
            ));
        }
        if let Some((stage, elapsed_ms)) = crate::policy::runtime::feedback()
            && let Some(notice) =
                crate::policy::behavior::query(fractal_core::desktop::ReloadFeedback {
                    output: state.output_rect(),
                    stage,
                    elapsed_ms,
                })
        {
            // All text precedes solid elements; hide covered labels so the
            // notification's opaque background also occludes their text.
            labels.retain(|(_, rect, _)| !intersects(*rect, notice.rect));
            labels.push((notice.title, notice.title_rect, appearance.tab_active_text));
            labels.push((notice.detail, notice.detail_rect, appearance.tab_text));
            solids.insert(0, (notice.rect, appearance.tab_background));
            solids.insert(0, (notice.accent_rect, notice.accent));
        }
        for (index, (text, rect, color)) in labels.iter().enumerate() {
            let needs_update = self.labels.get(index).is_none_or(|label| {
                label.text != *text
                    || label.width != rect.width
                    || label.height != rect.height
                    || label.color != *color
            });
            if needs_update {
                let buffer =
                    state
                        .text
                        .borrow_mut()
                        .rasterize(text, rect.width, rect.height, *color);
                let label = CachedLabel {
                    text: text.clone(),
                    width: rect.width,
                    height: rect.height,
                    color: *color,
                    buffer,
                };
                if index < self.labels.len() {
                    self.labels[index] = label;
                } else {
                    self.labels.push(label);
                }
            }
            elements.push(DecorationElement::Text(
                MemoryRenderBufferRenderElement::from_buffer(
                    renderer,
                    (f64::from(rect.x), f64::from(rect.y)),
                    &self.labels[index].buffer,
                    None,
                    None,
                    None,
                    Kind::Unspecified,
                )?,
            ));
        }
        self.labels.truncate(labels.len());
        for (index, (rect, color)) in solids
            .iter()
            .filter(|(rect, _)| rect.width > 0 && rect.height > 0)
            .enumerate()
        {
            let color = premultiply(*color);
            if index == self.solids.len() {
                self.solids
                    .push(SolidColorBuffer::new((rect.width, rect.height), color));
            } else {
                self.solids[index].update((rect.width, rect.height), color);
            }
            elements.push(DecorationElement::Solid(
                SolidColorRenderElement::from_buffer(
                    &self.solids[index],
                    (rect.x, rect.y),
                    1.0,
                    1.0,
                    Kind::Unspecified,
                ),
            ));
        }
        self.solids.truncate(
            solids
                .iter()
                .filter(|(rect, _)| rect.width > 0 && rect.height > 0)
                .count(),
        );
        Ok(elements)
    }
}

fn drop_label(placement: DropPlacement) -> &'static str {
    match placement {
        DropPlacement::Tab => "Combine as tabs",
        DropPlacement::Left => "Tile left",
        DropPlacement::Right => "Tile right",
        DropPlacement::Above => "Tile above",
        DropPlacement::Below => "Tile below",
    }
}

fn docking_choices(rect: Rect) -> [(DropPlacement, Rect); 5] {
    let quarter_width = rect.width / 4;
    let quarter_height = rect.height / 4;
    let center_width = rect.width - 2 * quarter_width;
    let center_height = rect.height - 2 * quarter_height;
    [
        (
            DropPlacement::Left,
            Rect {
                width: quarter_width,
                y: rect.y + quarter_height,
                height: center_height,
                ..rect
            },
        ),
        (
            DropPlacement::Right,
            Rect {
                x: rect.x + rect.width - quarter_width,
                width: quarter_width,
                y: rect.y + quarter_height,
                height: center_height,
            },
        ),
        (
            DropPlacement::Above,
            Rect {
                x: rect.x + quarter_width,
                width: center_width,
                height: quarter_height,
                ..rect
            },
        ),
        (
            DropPlacement::Below,
            Rect {
                x: rect.x + quarter_width,
                width: center_width,
                y: rect.y + rect.height - quarter_height,
                height: quarter_height,
            },
        ),
        (
            DropPlacement::Tab,
            Rect {
                x: rect.x + quarter_width,
                width: center_width,
                y: rect.y + quarter_height,
                height: center_height,
            },
        ),
    ]
}

fn outline(rect: Rect, width: i32) -> [Rect; 4] {
    let width = width.min(rect.width / 2).min(rect.height / 2).max(0);
    [
        Rect {
            height: width,
            ..rect
        },
        Rect {
            y: rect.y + rect.height - width,
            height: width,
            ..rect
        },
        Rect {
            y: rect.y + width,
            width,
            height: rect.height - 2 * width,
            ..rect
        },
        Rect {
            x: rect.x + rect.width - width,
            y: rect.y + width,
            width,
            height: rect.height - 2 * width,
        },
    ]
}

fn window_title(window: &Window) -> String {
    window
        .toplevel()
        .and_then(|toplevel| {
            with_states(toplevel.wl_surface(), |states| {
                let attributes = states
                    .data_map
                    .get::<XdgToplevelSurfaceData>()?
                    .lock()
                    .ok()?;
                attributes
                    .title
                    .clone()
                    .filter(|title| !title.is_empty())
                    .or_else(|| attributes.app_id.clone())
            })
        })
        .unwrap_or_else(|| "Window".into())
}

fn premultiply([r, g, b, a]: [f32; 4]) -> [f32; 4] {
    [r * a, g * a, b * a, a]
}

fn label_rect(tab: Rect, padding: i32) -> Rect {
    let padding = padding.max(0).min(tab.width.max(0) / 2);
    let height = tab.height.min(18);
    Rect {
        x: tab.x + padding,
        y: tab.y + (tab.height - height) / 2,
        width: (tab.width - 2 * padding).min(4096),
        height,
    }
}

/// Use title widths until a bar overflows, then shrink proportionally. Never stretch.
fn compact_tabs(bar: Rect, widths: &[i32]) -> Vec<Rect> {
    crate::policy::behavior::query(fractal_core::desktop::CompactTabs {
        bar,
        widths: widths.to_vec(),
    })
}

/// Horizontal strips approximate a small rounded corner with the solid renderer.
fn rounded_pill(rect: Rect) -> Vec<Rect> {
    let radius = 5.min(rect.width / 2).min(rect.height / 2);
    let mut strips = Vec::new();
    for y in 0..radius {
        let dy = (radius - y) as f64 - 0.5;
        let inset = (radius as f64 - ((radius * radius) as f64 - dy * dy).sqrt()).ceil() as i32;
        for top in [rect.y + y, rect.y + rect.height - y - 1] {
            strips.push(Rect {
                x: rect.x + inset,
                y: top,
                width: rect.width - inset * 2,
                height: 1,
            });
        }
    }
    strips.push(Rect {
        y: rect.y + radius,
        height: rect.height - 2 * radius,
        ..rect
    });
    strips
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_tabs_keep_titles_at_the_left_and_shrink_only_for_overflow() {
        let bar = Rect {
            x: 10,
            y: 5,
            width: 800,
            height: 28,
        };
        let tabs = compact_tabs(bar, &[100, 180, 120]);
        assert_eq!(
            tabs.iter()
                .map(|tab| (tab.x, tab.width))
                .collect::<Vec<_>>(),
            [(10, 100), (110, 180), (290, 120)]
        );
        for width in 0..400 {
            let tabs = compact_tabs(Rect { width, ..bar }, &[100, 180, 120]);
            assert_eq!(
                tabs.last().unwrap().x + tabs.last().unwrap().width,
                bar.x + width
            );
            for tab in tabs {
                assert!(tab.width >= 0 && tab.x >= bar.x && tab.x + tab.width <= bar.x + width);
            }
        }
    }

    #[test]
    fn tab_labels_center_and_clip_within_available_space() {
        for width in 0..100 {
            for height in 0..100 {
                let tab = Rect {
                    x: 3,
                    y: 5,
                    width,
                    height,
                };
                let label = label_rect(tab, 8);
                assert!(label.x >= tab.x && label.y >= tab.y);
                assert!(label.x + label.width <= tab.x + tab.width);
                assert!(label.y + label.height <= tab.y + tab.height);
                assert!((2 * label.y + label.height - 2 * tab.y - tab.height).abs() <= 1);
            }
        }
    }

    #[test]
    fn insets_leave_content_within_tiny_tiles() {
        for width in 0..20 {
            for height in 0..20 {
                let outer = Rect {
                    x: 3,
                    y: 5,
                    width,
                    height,
                };
                let content = inset(outer, i32::MAX);
                assert!(content.x >= outer.x && content.y >= outer.y);
                assert!(content.x + content.width <= outer.x + outer.width);
                assert!(content.y + content.height <= outer.y + outer.height);
                assert_eq!(content.width > 0, width > 0);
                assert_eq!(content.height > 0, height > 0);
            }
        }
    }
}
