//! Keyboard help reads the live dispatch table each frame, including reloads.
use crate::Compositor;
use fractal_core::Rect;

pub(crate) const KEY_HEIGHT: i32 = 26;
pub(crate) const KEY_SPACING: i32 = 28;
pub(crate) struct HelpLayout {
    pub panel: Rect,
}
impl HelpLayout {
    pub fn new(output: Rect) -> Self {
        Self {
            panel: crate::policy::behavior::query(fractal_core::desktop::HelpPanel { output }),
        }
    }
    pub fn visible_rows(&self, entries: &[(String, &str)], offset: usize) -> Vec<(usize, Rect)> {
        crate::policy::behavior::query(fractal_core::desktop::HelpRows {
            panel: self.panel,
            bindings: entries.iter().map(|(binding, _)| binding.clone()).collect(),
            offset,
        })
    }
    pub fn maximum_offset(&self, entries: &[(String, &str)]) -> usize {
        crate::policy::behavior::query(fractal_core::desktop::HelpOffset {
            panel: self.panel,
            bindings: entries.iter().map(|(binding, _)| binding.clone()).collect(),
        })
    }
}

impl Compositor {
    pub(crate) fn help_entries(&self) -> Vec<(String, &'static str)> {
        let mut entries = self.config.keybindings.entries();
        if self.development.is_none() {
            entries.retain(|(_, description)| {
                *description != crate::config::Action::RebuildHost.description()
                    && *description != crate::config::Action::ReloadBehavior.description()
            });
        }
        if !self.native_session {
            entries.retain(|(_, description)| {
                *description != crate::config::Action::SwitchVt(1).description()
            });
        }
        entries
    }

    pub(crate) fn scroll_keybindings(&mut self, delta: i32) {
        let layout = HelpLayout::new(self.output_rect());
        let entries = self.help_entries();
        if let Some(offset) = &mut self.keybindings_modal {
            let maximum = layout.maximum_offset(&entries);
            *offset = (*offset)
                .min(maximum)
                .saturating_add_signed(delta as isize)
                .min(maximum);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_rows_fit_and_scrolling_reaches_last_binding() {
        let entries = crate::config::Config::default().keybindings.entries();
        for (width, height) in [(801, 601), (1920, 1080), (400, 300)] {
            let output = Rect {
                x: 10,
                y: 20,
                width,
                height,
            };
            let layout = HelpLayout::new(output);
            assert!(layout.panel.x >= output.x && layout.panel.y >= output.y);
            let rows = layout.visible_rows(&entries, 0);
            assert!(!rows.is_empty());
            for (_, rect) in rows {
                assert!(rect.y + rect.height <= layout.panel.y + layout.panel.height - 42);
            }
            let rows = layout.visible_rows(&entries, layout.maximum_offset(&entries));
            assert_eq!(rows.last().unwrap().0, entries.len() - 1);
        }
    }
}
