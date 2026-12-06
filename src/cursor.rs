//! System Xcursor themes for native output, cached with hotspots and animation.
use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    input::pointer::CursorIcon,
    utils::{Logical, Point, Transform},
};
use std::{collections::HashMap, time::Duration};
use xcursor::{CursorTheme, parser::Image};

struct Frame {
    buffer: MemoryRenderBuffer,
    hotspot: Point<i32, Logical>,
    delay: u32,
}

pub(crate) struct Cursors {
    themes: Vec<CursorTheme>,
    size: u32,
    icons: HashMap<CursorIcon, Vec<Frame>>,
}

impl Cursors {
    pub fn new() -> Self {
        let theme = std::env::var("XCURSOR_THEME").unwrap_or_else(|_| "default".into());
        let size = std::env::var("XCURSOR_SIZE")
            .ok()
            .and_then(|value| value.parse().ok())
            .filter(|size| (1..=256).contains(size))
            .unwrap_or(24);
        Self {
            themes: [theme.as_str(), "Adwaita"]
                .into_iter()
                .map(CursorTheme::load)
                .collect(),
            size,
            icons: HashMap::new(),
        }
    }

    pub fn image(
        &mut self,
        icon: CursorIcon,
        elapsed: Duration,
    ) -> (&MemoryRenderBuffer, Point<i32, Logical>) {
        if !self.icons.contains_key(&icon) {
            let images = self.themes.iter().find_map(|theme| {
                std::iter::once(icon.name()).chain(icon.alt_names().iter().copied())
                    .chain(["default", "left_ptr"]).find_map(|name| {
                        let path = theme.load_icon(name)?;
                        xcursor::parser::parse_xcursor(&std::fs::read(path).ok()?)
                    })
            }).unwrap_or_else(|| {
                tracing::warn!("No Xcursor theme found; using built-in arrow (install a cursor theme such as Adwaita)");
                vec![fallback_arrow()]
            });
            let frames = select_size(images, self.size)
                .into_iter()
                .map(|image| Frame {
                    // Xcursor stores little-endian ARGB words (BGRA bytes).
                    buffer: MemoryRenderBuffer::from_slice(
                        &image.pixels_rgba,
                        Fourcc::Argb8888,
                        (image.width as i32, image.height as i32),
                        1,
                        Transform::Normal,
                        None,
                    ),
                    hotspot: (image.xhot as i32, image.yhot as i32).into(),
                    delay: image.delay.max(1),
                })
                .collect();
            self.icons.insert(icon, frames);
        }
        let frames = &self.icons[&icon];
        let total: u64 = frames.iter().map(|frame| u64::from(frame.delay)).sum();
        let mut time = (elapsed.as_millis() % u128::from(total)) as u64;
        let frame = frames
            .iter()
            .find(|frame| {
                if time < u64::from(frame.delay) {
                    true
                } else {
                    time -= u64::from(frame.delay);
                    false
                }
            })
            .unwrap_or(&frames[0]);
        (&frame.buffer, frame.hotspot)
    }
}

fn select_size(images: Vec<Image>, requested: u32) -> Vec<Image> {
    let Some(size) = images
        .iter()
        .min_by_key(|image| image.size.abs_diff(requested))
        .map(|image| image.size)
    else {
        return vec![fallback_arrow()];
    };
    images
        .into_iter()
        .filter(|image| image.size == size)
        .collect()
}

fn fallback_arrow() -> Image {
    let mut pixels = vec![0; 16 * 24 * 4];
    // A white arrow with a black outline, usable even on systems without icons.
    for y in 0..20usize {
        for x in 0..14usize {
            let triangle = y < 15 && x <= y * 2 / 3;
            let stem = (11..20).contains(&y) && (5..8).contains(&x);
            if triangle || stem {
                let white = (y < 14 && x > 0 && x < y * 2 / 3) || ((12..19).contains(&y) && x == 6);
                let value = if white { 255 } else { 0 };
                pixels[(y * 16 + x) * 4..(y * 16 + x) * 4 + 4]
                    .copy_from_slice(&[value, value, value, 255]);
            }
        }
    }
    Image {
        size: 24,
        width: 16,
        height: 24,
        xhot: 0,
        yhot: 0,
        delay: 1,
        pixels_rgba: pixels,
        pixels_argb: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closest_nominal_size_keeps_animation_and_hotspots() {
        let mut small = fallback_arrow();
        small.size = 16;
        let mut first = fallback_arrow();
        first.xhot = 2;
        first.delay = 40;
        let mut second = first.clone();
        second.yhot = 3;
        second.delay = 60;
        let selected = select_size(vec![small, first.clone(), second.clone()], 25);
        assert_eq!(selected, vec![first, second]);
        assert!(!select_size(vec![], 24).is_empty());
    }

    #[test]
    fn fallback_has_transparency_outline_and_fill() {
        let image = fallback_arrow();
        assert_eq!(
            image.pixels_rgba.len(),
            (image.width * image.height * 4) as usize
        );
        for pixel in [[0, 0, 0, 0], [0, 0, 0, 255], [255, 255, 255, 255]] {
            assert!(image.pixels_rgba.as_chunks::<4>().0.contains(&pixel));
        }
    }
}
