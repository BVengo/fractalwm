use smithay::{desktop::Window, wayland::shell::xdg::ToplevelSurface};

#[derive(Default)]
pub(crate) struct WindowSlots {
    windows: [Option<Window>; 2],
}

impl WindowSlots {
    pub(crate) fn insert(&mut self, window: Window) -> Result<(), Window> {
        let Some(slot) = self.windows.iter_mut().find(|slot| slot.is_none()) else {
            return Err(window);
        };

        *slot = Some(window);

        Ok(())
    }

    pub(crate) fn remove(&mut self, surface: &ToplevelSurface) -> Option<Window> {
        let slot = self.windows.iter_mut().find(|slot| {
            slot.as_ref()
                .is_some_and(|window| window.toplevel() == Some(surface))
        })?;

        slot.take()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &Option<Window>> {
        self.windows.iter()
    }
}
