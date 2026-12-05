//! Case-preserving Unicode title shaping and antialiased system-font rendering.
use std::collections::{HashMap, VecDeque};

use cosmic_text::{
    Align, Attrs, Buffer, Color, Ellipsize, EllipsizeHeightLimit, Family, FontSystem, Metrics,
    Shaping, SwashCache, Wrap, fontdb,
};
use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    utils::Transform,
};

const FONT_SIZE: f32 = 14.0;
const LINE_HEIGHT: f32 = 18.0;
const WIDTH_CACHE_LIMIT: usize = 256;
const GLYPH_CACHE_LIMIT: usize = 4096;
const MAX_TEXTURE_WIDTH: i32 = 4096;
const MAX_TEXTURE_HEIGHT: i32 = 256;

/// One instance belongs to the compositor; font discovery and glyph caches are
/// shared by measuring, rendering, and every tab. The caller caches final GPU
/// buffers until a title, color, or label's dimensions change.
pub(crate) struct TextRenderer {
    fonts: FontSystem,
    glyphs: SwashCache,
    buffer: Buffer,
    widths: HashMap<String, i32>,
    width_order: VecDeque<String>,
}

impl TextRenderer {
    pub(crate) fn new() -> Result<Self, String> {
        Self::with_fonts(FontSystem::new())
    }

    fn with_fonts(mut fonts: FontSystem) -> Result<Self, String> {
        if fonts.db().faces().next().is_none() {
            return Err("No system fonts found; install a sans-serif font such as Noto Sans or DejaVu Sans for tab titles".into());
        }
        // cosmic-text's default generic family is Open Sans. Prefer an installed
        // proportional sans face when that family is unavailable on the host.
        if fonts
            .db()
            .query(&fontdb::Query {
                families: &[Family::SansSerif],
                ..Default::default()
            })
            .is_none()
        {
            for name in ["Noto Sans", "DejaVu Sans", "Liberation Sans", "Arial"] {
                if fonts
                    .db()
                    .query(&fontdb::Query {
                        families: &[Family::Name(name)],
                        ..Default::default()
                    })
                    .is_some()
                {
                    fonts.db_mut().set_sans_serif_family(name);
                    break;
                }
            }
        }
        let buffer = Buffer::new(&mut fonts, Metrics::new(FONT_SIZE, LINE_HEIGHT));
        let mut renderer = Self {
            fonts,
            glyphs: SwashCache::new(),
            buffer,
            widths: HashMap::new(),
            width_order: VecDeque::new(),
        };
        renderer.shape("Ag", None, false);
        if !renderer
            .buffer
            .layout_runs()
            .any(|run| run.glyphs.iter().any(|glyph| glyph.glyph_id != 0))
        {
            return Err(
                "System fonts could not shape tab titles; install a usable sans-serif font".into(),
            );
        }
        Ok(renderer)
    }

    pub(crate) fn measure(&mut self, text: &str) -> i32 {
        if let Some(width) = self.widths.get(text) {
            return *width;
        }
        self.shape(text, None, false);
        let width = self
            .buffer
            .layout_runs()
            .map(|run| run.line_w.ceil() as i32)
            .max()
            .unwrap_or(0);
        if self.widths.len() == WIDTH_CACHE_LIMIT
            && let Some(oldest) = self.width_order.pop_front()
        {
            self.widths.remove(&oldest);
        }
        self.widths.insert(text.to_owned(), width);
        self.width_order.push_back(text.to_owned());
        width
    }

    /// Produce premultiplied RGBA suitable for Smithay. Labels are one line,
    /// vertically centered, and ellipsized at the available width. Dimensions
    /// are clamped to 1..4096 by 1..256 to bound client-driven allocations.
    pub(crate) fn rasterize(
        &mut self,
        text: &str,
        width: i32,
        height: i32,
        color: [f32; 4],
    ) -> MemoryRenderBuffer {
        let width = width.clamp(1, MAX_TEXTURE_WIDTH);
        let height = height.clamp(1, MAX_TEXTURE_HEIGHT);
        let pixels = self.pixels(text, width, height, color);
        MemoryRenderBuffer::from_slice(
            &pixels,
            Fourcc::Abgr8888,
            (width, height),
            1,
            Transform::Normal,
            None,
        )
    }

    fn shape(&mut self, text: &str, width: Option<f32>, ellipsize: bool) {
        self.buffer.set_wrap(Wrap::None);
        self.buffer.set_ellipsize(if ellipsize {
            Ellipsize::End(EllipsizeHeightLimit::Lines(1))
        } else {
            Ellipsize::None
        });
        self.buffer.set_size(width, Some(LINE_HEIGHT));
        // Titles are single-line labels. Preserve case, scripts and Unicode
        // shaping while replacing line controls with spaces.
        let text: String = text
            .chars()
            .map(|character| {
                if character.is_control() || matches!(character, '\u{2028}' | '\u{2029}') {
                    ' '
                } else {
                    character
                }
            })
            .collect();
        self.buffer.set_text(
            &text,
            &Attrs::new().family(Family::SansSerif),
            Shaping::Advanced,
            Some(Align::Left),
        );
        self.buffer.shape_until_scroll(&mut self.fonts, false);
    }

    fn pixels(&mut self, text: &str, width: i32, height: i32, color: [f32; 4]) -> Vec<u8> {
        self.shape(text, Some(width as f32), true);
        if self.glyphs.image_cache.len() > GLYPH_CACHE_LIMIT {
            self.glyphs.image_cache.clear();
        }
        let mut pixels = vec![0; width as usize * height as usize * 4];
        let top = (height - LINE_HEIGHT as i32) / 2;
        let rgba = color.map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8);
        // Swash's pixel callback returns coverage in alpha, independently of
        // the supplied base alpha. Apply configured opacity to every glyph,
        // including colored fallback glyphs, before source-over blending.
        let base = Color::rgb(rgba[0], rgba[1], rgba[2]);
        self.buffer.draw(
            &mut self.fonts,
            &mut self.glyphs,
            base,
            |x, y, w, h, color| {
                let y = y + top;
                for row in y.max(0)..y.saturating_add(h as i32).min(height) {
                    for column in x.max(0)..x.saturating_add(w as i32).min(width) {
                        let offset = (row as usize * width as usize + column as usize) * 4;
                        composite(&mut pixels[offset..offset + 4], color.as_rgba(), rgba[3]);
                    }
                }
            },
        );
        pixels
    }
}

fn composite(destination: &mut [u8], source: [u8; 4], opacity: u8) {
    let alpha = u32::from(source[3]) * u32::from(opacity) / 255;
    let inverse = 255 - alpha;
    for channel in 0..3 {
        destination[channel] =
            ((u32::from(source[channel]) * alpha + u32::from(destination[channel]) * inverse + 127)
                / 255) as u8;
    }
    destination[3] = (alpha + (u32::from(destination[3]) * inverse + 127) / 255) as u8;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fonts_are_an_explicit_initialization_error() {
        let fonts = FontSystem::new_with_locale_and_db("en-US".into(), fontdb::Database::new());
        assert!(TextRenderer::with_fonts(fonts).is_err());
    }

    #[test]
    fn titles_keep_case_proportional_width_and_unicode_shaping() {
        let mut text = TextRenderer::new().expect("tests need a system sans-serif font");
        let lower = text.pixels("Terminal", 200, 24, [1.0; 4]);
        let upper = text.pixels("TERMINAL", 200, 24, [1.0; 4]);
        assert_ne!(lower, upper, "case must survive rasterization");
        assert!(lower.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 0));
        assert!(
            text.measure("WWW") > text.measure("iii"),
            "titles use proportional type"
        );
        text.shape("Café Ελληνικά العربية", None, false);
        let glyphs: Vec<_> = text
            .buffer
            .layout_runs()
            .flat_map(|run| run.glyphs)
            .collect();
        assert!(glyphs.iter().any(|glyph| glyph.glyph_id != 0));
        assert!(text.buffer.lines[0].text().contains("العربية"));
        assert!(
            text.buffer.layout_runs().any(|run| run
                .glyphs
                .windows(2)
                .any(|pair| pair[0].start > pair[1].start)),
            "Arabic shaping preserves RTL visual order"
        );
        let unicode = text.pixels("Café Ελληνικά العربية", 300, 24, [1.0; 4]);
        let replacement = text.pixels("Caf? ???????? ???????", 300, 24, [1.0; 4]);
        assert_ne!(
            unicode, replacement,
            "Unicode titles must not become bitmap '?' glyphs"
        );
    }

    #[test]
    fn measurement_cache_is_bounded_and_rasterization_respects_opacity() {
        let mut text = TextRenderer::new().expect("tests need a system sans-serif font");
        for index in 0..WIDTH_CACHE_LIMIT + 10 {
            text.measure(&format!("Window {index}"));
        }
        assert_eq!(text.widths.len(), WIDTH_CACHE_LIMIT);
        assert_eq!(text.width_order.len(), WIDTH_CACHE_LIMIT);
        assert!(!text.widths.contains_key("Window 0"));
        assert!(
            text.pixels("Title", 40, 1, [1.0, 0.5, 0.25, 0.0])
                .iter()
                .all(|byte| *byte == 0)
        );
        let pixels = text.pixels("Title", 40, 24, [1.0, 0.5, 0.25, 0.5]);
        assert!(pixels.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 0));
        assert!(
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel[0] <= pixel[3]
                    && pixel[1] <= pixel[3]
                    && pixel[2] <= pixel[3]
                    && pixel[3] <= 128)
        );
        let _ = text.rasterize("A long title that needs an ellipsis", 1, 1, [1.0; 4]);
    }
}
