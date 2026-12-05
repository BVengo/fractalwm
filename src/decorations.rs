//! Compositor decorations share geometry with layout, pointer hit testing and rendering.
use crate::Compositor;
use fractal_core::Rect;
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                Kind,
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                render_elements,
                solid::{SolidColorBuffer, SolidColorRenderElement},
            },
            gles::{GlesError, GlesRenderer},
        },
    },
    desktop::Window,
    utils::{Logical, Point, Transform},
    wayland::{compositor::with_states, shell::xdg::XdgToplevelSurfaceData},
};

pub(crate) struct WindowDecoration {
    pub window: Window,
    pub outer: Rect,
    pub content: Rect,
}

#[derive(Clone)]
pub(crate) struct TabDecoration {
    pub window: Window,
    pub active: bool,
    pub rect: Rect,
    pub path: Vec<usize>,
}

#[derive(Default)]
pub(crate) struct DecorationScene {
    pub windows: Vec<WindowDecoration>,
    pub tabs: Vec<TabDecoration>,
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
            };
        }
        let appearance = &self.config.appearance;
        let scene = self.layout.rectangles_with_tabs(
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
            tabs: scene
                .tab_bars
                .into_iter()
                .flat_map(|bar| bar.tabs)
                .map(|tab| TabDecoration {
                    window: tab.representative,
                    active: tab.active,
                    rect: translate(tab.rect),
                    path: tab.path,
                })
                .collect(),
        }
    }

    pub(crate) fn tab_under(&self, point: Point<f64, Logical>) -> Option<TabDecoration> {
        self.decoration_scene()
            .tabs
            .into_iter()
            .find(|tab| contains(tab.rect, point))
    }

    pub(crate) fn tile_under(&self, point: Point<f64, Logical>) -> Option<(Window, Rect)> {
        self.decoration_scene()
            .windows
            .into_iter()
            .find(|tile| contains(tile.outer, point))
            .map(|tile| (tile.window, tile.outer))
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
                labels.push((window_title(&tab.window), label, text_color));
            }
        }
        let mut elements = Vec::new();
        // Custom elements render from front to back, ahead of application surfaces.
        if let Some(rect) = state.drop_preview() {
            let mut color = appearance.border_active;
            color[3] = 0.35;
            solids.insert(0, (rect, color));
        }
        for (index, (text, rect, color)) in labels.iter().enumerate() {
            let needs_update = self.labels.get(index).is_none_or(|label| {
                label.text != *text
                    || label.width != rect.width
                    || label.height != rect.height
                    || label.color != *color
            });
            if needs_update {
                let buffer = label_buffer(text, rect.width, rect.height, *color);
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

fn label_buffer(text: &str, width: i32, height: i32, color: [f32; 4]) -> MemoryRenderBuffer {
    // Limit text textures to the visible, bounded label area. 5x7 bitmap glyphs
    // avoid depending on a host font installation inside the nested compositor.
    let width = width.min(4096);
    let height = height.min(64);
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    let scale = if height >= 18 { 2 } else { 1 };
    let top = (height - 7 * scale).max(0) / 2;
    let color = premultiply(color).map(|component| (component * 255.0).round() as u8);
    let capacity = width / (6 * scale);
    let mut characters: Vec<_> = text.chars().take(capacity as usize + 1).collect();
    if characters.len() > capacity as usize {
        characters.truncate(capacity as usize);
        if let Some(last) = characters.last_mut() {
            *last = '>';
        }
    }
    for (index, character) in characters.into_iter().enumerate() {
        for (row, bits) in glyph(character).into_iter().enumerate() {
            for column in 0..5 {
                if bits & (1 << (4 - column)) == 0 {
                    continue;
                }
                for dy in 0..scale {
                    for dx in 0..scale {
                        let x = index as i32 * 6 * scale + column * scale + dx;
                        let y = top + row as i32 * scale + dy;
                        if x < width && y < height {
                            let offset = (y as usize * width as usize + x as usize) * 4;
                            pixels[offset..offset + 4].copy_from_slice(&color);
                        }
                    }
                }
            }
        }
    }
    MemoryRenderBuffer::from_slice(
        &pixels,
        Fourcc::Abgr8888,
        (width, height),
        1,
        Transform::Normal,
        None,
    )
}

fn glyph(character: char) -> [u8; 7] {
    match character.to_ascii_uppercase() {
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'B' => [30, 17, 17, 30, 17, 17, 30],
        'C' => [14, 17, 16, 16, 16, 17, 14],
        'D' => [30, 17, 17, 17, 17, 17, 30],
        'E' => [31, 16, 16, 30, 16, 16, 31],
        'F' => [31, 16, 16, 30, 16, 16, 16],
        'G' => [14, 17, 16, 23, 17, 17, 15],
        'H' => [17, 17, 17, 31, 17, 17, 17],
        'I' => [14, 4, 4, 4, 4, 4, 14],
        'J' => [7, 2, 2, 2, 18, 18, 12],
        'K' => [17, 18, 20, 24, 20, 18, 17],
        'L' => [16, 16, 16, 16, 16, 16, 31],
        'M' => [17, 27, 21, 21, 17, 17, 17],
        'N' => [17, 25, 21, 19, 17, 17, 17],
        'O' => [14, 17, 17, 17, 17, 17, 14],
        'P' => [30, 17, 17, 30, 16, 16, 16],
        'Q' => [14, 17, 17, 17, 21, 18, 13],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'U' => [17, 17, 17, 17, 17, 17, 14],
        'V' => [17, 17, 17, 17, 17, 10, 4],
        'W' => [17, 17, 17, 21, 21, 21, 10],
        'X' => [17, 17, 10, 4, 10, 17, 17],
        'Y' => [17, 17, 10, 4, 4, 4, 4],
        'Z' => [31, 1, 2, 4, 8, 16, 31],
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [30, 1, 1, 14, 1, 1, 30],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 16, 30, 1, 1, 30],
        '6' => [14, 16, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 1, 14],
        ' ' => [0; 7],
        '-' => [0, 0, 0, 31, 0, 0, 0],
        '_' => [0, 0, 0, 0, 0, 0, 31],
        '.' => [0, 0, 0, 0, 0, 12, 12],
        ':' => [0, 12, 12, 0, 12, 12, 0],
        '/' => [1, 2, 2, 4, 8, 8, 16],
        '\\' => [16, 8, 8, 4, 2, 2, 1],
        '(' => [2, 4, 8, 8, 8, 4, 2],
        ')' => [8, 4, 2, 2, 2, 4, 8],
        '[' => [14, 8, 8, 8, 8, 8, 14],
        ']' => [14, 2, 2, 2, 2, 2, 14],
        '<' => [1, 2, 4, 8, 4, 2, 1],
        '>' => [16, 8, 4, 2, 4, 8, 16],
        '=' => [0, 0, 31, 0, 31, 0, 0],
        '+' => [0, 4, 4, 31, 4, 4, 0],
        '|' => [4; 7],
        '!' => [4, 4, 4, 4, 4, 0, 4],
        _ => [14, 17, 1, 2, 4, 0, 4],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
