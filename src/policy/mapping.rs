use fractal_core::{FrameTarget, LayoutScene, Rect, Tab, TabBar};

pub(super) fn map_scene<A, B>(
    scene: &LayoutScene<A>,
    map: &mut impl FnMut(&A) -> B,
) -> LayoutScene<B> {
    LayoutScene {
        windows: scene
            .windows
            .iter()
            .map(|(id, rect)| (map(id), *rect))
            .collect(),
        tab_bars: scene
            .tab_bars
            .iter()
            .map(|bar| TabBar {
                bounds: bar.bounds,
                rect: bar.rect,
                tabs: bar
                    .tabs
                    .iter()
                    .map(|tab| Tab {
                        representative: map(&tab.representative),
                        active: tab.active,
                        rect: tab.rect,
                        path: tab.path.clone(),
                    })
                    .collect(),
            })
            .collect(),
        seams: scene.seams.clone(),
    }
}

pub(super) trait WindowResult<T> {
    type Output;
    fn translate(self, values: &[Option<T>]) -> Result<Self::Output, ()>;
}
impl<T: Clone> WindowResult<T> for u64 {
    type Output = T;
    fn translate(self, values: &[Option<T>]) -> Result<T, ()> {
        values
            .get(self as usize)
            .and_then(Option::as_ref)
            .cloned()
            .ok_or(())
    }
}
macro_rules! identity { ($($ty:ty),*) => { $(impl<T> WindowResult<T> for $ty { type Output = Self; fn translate(self, _: &[Option<T>]) -> Result<Self, ()> { Ok(self) } })* }; }
identity!((), bool, usize, f64);

fn valid_rect(rect: Rect) -> bool {
    // Bound policy geometry before host code performs arithmetic or allocates textures.
    const LIMIT: i32 = 65_536;
    rect.width >= 0
        && rect.height >= 0
        && rect.x >= 0
        && rect.y >= 0
        && rect
            .x
            .checked_add(rect.width)
            .is_some_and(|edge| edge <= LIMIT)
        && rect
            .y
            .checked_add(rect.height)
            .is_some_and(|edge| edge <= LIMIT)
}

impl<T> WindowResult<T> for Rect {
    type Output = Self;
    fn translate(self, _: &[Option<T>]) -> Result<Self, ()> {
        valid_rect(self).then_some(self).ok_or(())
    }
}
impl<T, R: WindowResult<T>> WindowResult<T> for Vec<R> {
    type Output = Vec<R::Output>;
    fn translate(self, values: &[Option<T>]) -> Result<Self::Output, ()> {
        self.into_iter().map(|r| r.translate(values)).collect()
    }
}
impl<T, R: WindowResult<T>> WindowResult<T> for Option<R> {
    type Output = Option<R::Output>;
    fn translate(self, values: &[Option<T>]) -> Result<Self::Output, ()> {
        self.map(|r| r.translate(values)).transpose()
    }
}
impl<T, A: WindowResult<T>, B: WindowResult<T>> WindowResult<T> for (A, B) {
    type Output = (A::Output, B::Output);
    fn translate(self, values: &[Option<T>]) -> Result<Self::Output, ()> {
        Ok((self.0.translate(values)?, self.1.translate(values)?))
    }
}
impl<T: Clone> WindowResult<T> for LayoutScene<u64> {
    type Output = LayoutScene<T>;
    fn translate(self, values: &[Option<T>]) -> Result<Self::Output, ()> {
        if self.windows.iter().any(|(_, rect)| !valid_rect(*rect))
            || self.tab_bars.iter().any(|bar| {
                !valid_rect(bar.rect)
                    || !valid_rect(bar.bounds)
                    || bar
                        .tabs
                        .iter()
                        .any(|tab| !valid_rect(tab.rect) || tab.path.len() > 128)
            })
            || self.seams.iter().any(|seam| {
                !valid_rect(seam.rect)
                    || !valid_rect(seam.bounds)
                    || seam.path.len() > 128
                    || seam.boundary > 4096
                    || !(0..=10_000).contains(&seam.ratio)
            })
        {
            return Err(());
        }
        let mut valid = true;
        let scene = map_scene(&self, &mut |id| {
            let value = values.get(*id as usize).and_then(Option::as_ref).cloned();
            if value.is_none() {
                valid = false;
            }
            value
        });
        if !valid {
            return Err(());
        }
        Ok(map_scene(&scene, &mut |value| {
            value.as_ref().unwrap().clone()
        }))
    }
}
impl<T: Clone> WindowResult<T> for FrameTarget<u64> {
    type Output = FrameTarget<T>;
    fn translate(self, values: &[Option<T>]) -> Result<Self::Output, ()> {
        if !valid_rect(self.rect) {
            return Err(());
        }
        Ok(FrameTarget {
            windows: self.windows.translate(values)?,
            rect: self.rect,
        })
    }
}
