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

pub(crate) struct WindowDecoration {
    pub window: Window,
    pub outer: Rect,
    pub content: Rect,
}

#[derive(Clone)]
pub(crate) struct TabDecoration {
    pub representative: Window,
    pub active: bool,
    pub rect: Rect,
    pub path: Vec<usize>,
    pub title: String,
}

pub(crate) struct TabGroupDecoration {
    pub rect: Rect,
    pub bounds: Rect,
    pub path: Vec<usize>,
}

#[derive(Default)]
pub(crate) struct DecorationScene {
    pub windows: Vec<WindowDecoration>,
    pub tabs: Vec<TabDecoration>,
    pub bars: Vec<Rect>,
    pub groups: Vec<TabGroupDecoration>,
}

impl Compositor {
    pub(crate) fn decoration_scene(&self) -> DecorationScene {
        let Some(geometry) = self
            .space
            .outputs()
            .next()
            .and_then(|output| self.space.output_geometry(output))
        else {
            return DecorationScene::default();
        };
        if let Some(window) = &self.fullscreen_window {
            let rect = Rect {
                x: geometry.loc.x,
                y: geometry.loc.y,
                width: geometry.size.w,
                height: geometry.size.h,
            };
            return DecorationScene {
                windows: vec![WindowDecoration {
                    window: window.clone(),
                    outer: rect,
                    content: rect,
                }],
                tabs: vec![],
                bars: vec![],
                groups: vec![],
            };
        }
        let appearance = &self.config.appearance;
        let scene = self.layout.rectangles_with_tabs_in_view(
            self.navigation.current(),
            geometry.size.w,
            geometry.size.h,
            appearance.margin,
            appearance.gap,
            appearance.tab_height,
        );
        let translate = |mut rect: Rect| {
            rect.x += geometry.loc.x;
            rect.y += geometry.loc.y;
            rect
        };
        let mut tabs = Vec::new();
        let mut bars = Vec::new();
        let mut groups = Vec::new();
        for bar in scene.tab_bars {
            let rect = translate(bar.rect);
            if let Some(tab) = bar.tabs.first()
                && let Some((_, path)) = tab.path.split_last()
            {
                groups.push(TabGroupDecoration {
                    rect,
                    bounds: translate(bar.bounds),
                    path: path.to_vec(),
                });
            }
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
                    representative: tab.representative,
                    active: tab.active,
                    rect,
                    path: tab.path,
                    title,
                },
            ));
        }
        DecorationScene {
            windows: scene
                .windows
                .into_iter()
                .map(|(window, outer)| {
                    let outer = translate(outer);
                    WindowDecoration {
                        window,
                        outer,
                        content: inset(outer, appearance.border_width),
                    }
                })
                .collect(),
            tabs,
            bars,
            groups,
        }
    }

    pub(crate) fn tab_under(&self, point: Point<f64, Logical>) -> Option<TabDecoration> {
        self.decoration_scene()
            .tabs
            .into_iter()
            .find(|tab| contains(tab.rect, point))
    }
}

pub(crate) fn contains(rect: Rect, point: Point<f64, Logical>) -> bool {
    point.x >= f64::from(rect.x)
        && point.y >= f64::from(rect.y)
        && point.x < f64::from(rect.x) + f64::from(rect.width)
        && point.y < f64::from(rect.y) + f64::from(rect.height)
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
        let scene = state.decoration_scene();
        let appearance = &state.config.appearance;
        let pointer = state
            .seat
            .get_pointer()
            .map(|pointer| pointer.current_location());
        let focused = state.focused_window();
        let mut solids = Vec::new();
        let mut labels = Vec::new();
        for tile in scene.windows {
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
            let outer = tile.outer;
            let content = tile.content;
            solids.extend([
                (
                    Rect {
                        x: outer.x,
                        y: outer.y,
                        width: outer.width,
                        height: content.y - outer.y,
                    },
                    color,
                ),
                (
                    Rect {
                        x: outer.x,
                        y: content.y + content.height,
                        width: outer.width,
                        height: outer.y + outer.height - content.y - content.height,
                    },
                    color,
                ),
                (
                    Rect {
                        x: outer.x,
                        y: content.y,
                        width: content.x - outer.x,
                        height: content.height,
                    },
                    color,
                ),
                (
                    Rect {
                        x: content.x + content.width,
                        y: content.y,
                        width: outer.x + outer.width - content.x - content.width,
                        height: content.height,
                    },
                    color,
                ),
            ]);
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
    let total: i64 = widths.iter().map(|width| i64::from((*width).max(0))).sum();
    let available = i64::from(bar.width.max(0));
    let mut used = 0i64;
    let mut previous = 0i64;
    widths
        .iter()
        .map(|width| {
            used += i64::from((*width).max(0));
            let end = if total > available {
                used * available / total
            } else {
                used
            };
            let rect = Rect {
                x: bar.x + previous as i32,
                width: (end - previous) as i32,
                ..bar
            };
            previous = end;
            rect
        })
        .collect()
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
