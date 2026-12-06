use fractal_core::Rect;
use smithay::desktop::Window;
use std::time::Duration;

#[derive(Clone, PartialEq)]
pub(crate) enum VisualKey {
    Window(Window),
    Tab(Vec<Window>),
    Bar(Vec<Window>),
    Group(Vec<Window>),
}

struct Motion {
    key: VisualKey,
    from: Rect,
    target: Rect,
    started: Duration,
}

impl Motion {
    fn at(&self, now: Duration) -> Rect {
        let t = (now.saturating_sub(self.started).as_secs_f64() / 0.18).clamp(0.0, 1.0);
        let t = 1.0 - (1.0 - t).powi(3);
        let lerp = |a: i32, b: i32| (f64::from(a) + f64::from(b - a) * t).round() as i32;
        Rect {
            x: lerp(self.from.x, self.target.x),
            y: lerp(self.from.y, self.target.y),
            width: lerp(self.from.width, self.target.width),
            height: lerp(self.from.height, self.target.height),
        }
    }
}

#[derive(Default)]
pub(crate) struct SceneMotion {
    entries: Vec<Motion>,
}

impl SceneMotion {
    pub(crate) fn sync(&mut self, targets: Vec<(VisualKey, Rect)>, now: Duration, animate: bool) {
        self.entries
            .retain(|entry| targets.iter().any(|(key, _)| *key == entry.key));
        for (key, rect) in targets {
            if let Some(entry) = self.entries.iter_mut().find(|entry| entry.key == key) {
                if !animate {
                    entry.from = rect;
                    entry.target = rect;
                    entry.started = now;
                } else if rect != entry.target {
                    entry.from = entry.at(now);
                    entry.target = rect;
                    entry.started = now;
                }
            } else {
                self.entries.push(Motion {
                    key,
                    from: rect,
                    target: rect,
                    started: now,
                });
            }
        }
    }

    pub(crate) fn rect(&self, key: VisualKey, fallback: Rect, now: Duration) -> Rect {
        self.entries
            .iter()
            .find(|entry| entry.key == key)
            .map(|entry| entry.at(now))
            .unwrap_or(fallback)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retargeting_keeps_continuity_and_finishes_at_destination() {
        let key = VisualKey::Bar(Vec::new());
        let start = Rect {
            x: 0,
            y: 0,
            width: 200,
            height: 30,
        };
        let end = Rect { x: 400, ..start };
        let mut scene = SceneMotion::default();
        scene.sync(vec![(key.clone(), start)], Duration::ZERO, true);
        scene.sync(vec![(key.clone(), end)], Duration::ZERO, true);
        let mid = scene.rect(key.clone(), start, Duration::from_millis(90));
        assert!(mid.x > 0 && mid.x < 400);
        scene.sync(vec![(key.clone(), start)], Duration::from_millis(90), true);
        assert_eq!(scene.rect(key.clone(), end, Duration::from_millis(90)), mid);
        assert_eq!(scene.rect(key, end, Duration::from_secs(1)), start);
    }
}
