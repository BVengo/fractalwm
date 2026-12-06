use crate::Rect;
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Position {
    pub x: f64,
    pub y: f64,
}
impl From<(f64, f64)> for Position {
    fn from((x, y): (f64, f64)) -> Self {
        Self { x, y }
    }
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct CameraRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Default for CameraRect {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        }
    }
}

impl CameraRect {
    pub fn from_rect(rect: Rect, bounds: Rect) -> Self {
        Self {
            x: f64::from(rect.x - bounds.x) / f64::from(bounds.width.max(1)),
            y: f64::from(rect.y - bounds.y) / f64::from(bounds.height.max(1)),
            width: f64::from(rect.width.max(1)) / f64::from(bounds.width.max(1)),
            height: f64::from(rect.height.max(1)) / f64::from(bounds.height.max(1)),
        }
    }

    pub fn project(self, rect: Rect, bounds: Rect) -> Rect {
        let r = Self::from_rect(rect, bounds);
        let x = f64::from(bounds.x) + (r.x - self.x) / self.width * f64::from(bounds.width);
        let y = f64::from(bounds.y) + (r.y - self.y) / self.height * f64::from(bounds.height);
        let right = x + r.width / self.width * f64::from(bounds.width);
        let bottom = y + r.height / self.height * f64::from(bounds.height);
        Rect {
            x: x.round() as i32,
            y: y.round() as i32,
            width: (right.round() - x.round()).max(1.0) as i32,
            height: (bottom.round() - y.round()).max(1.0) as i32,
        }
    }

    pub fn pan(&mut self, dx: f64, dy: f64, bounds: Rect) {
        self.x -= dx / f64::from(bounds.width.max(1)) * self.width;
        self.y -= dy / f64::from(bounds.height.max(1)) * self.height;
        self.constrain();
    }

    pub fn scale_at(&mut self, factor: f64, point: Position, bounds: Rect) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let px = ((point.x - f64::from(bounds.x)) / f64::from(bounds.width.max(1))).clamp(0.0, 1.0);
        let py =
            ((point.y - f64::from(bounds.y)) / f64::from(bounds.height.max(1))).clamp(0.0, 1.0);
        let width = (self.width / factor).clamp(0.01, 1.35);
        let height = (self.height / factor).clamp(0.01, 1.35);
        self.x += (self.width - width) * px;
        self.y += (self.height - height) * py;
        self.width = width;
        self.height = height;
        self.constrain();
    }

    fn constrain(&mut self) {
        self.x = self
            .x
            .clamp(-self.width * 0.3, (1.0 - self.width * 0.7).max(0.0));
        self.y = self
            .y
            .clamp(-self.height * 0.3, (1.0 - self.height * 0.7).max(0.0));
    }
}

pub(super) fn swipe_direction(delta: Position) -> Option<crate::FocusDirection> {
    use crate::FocusDirection;
    if delta.x.abs().max(delta.y.abs()) < 40.0 {
        return None;
    }
    Some(if delta.x.abs() > delta.y.abs() {
        if delta.x < 0.0 {
            FocusDirection::Left
        } else {
            FocusDirection::Right
        }
    } else if delta.y < 0.0 {
        FocusDirection::Up
    } else {
        FocusDirection::Down
    })
}

impl CameraRect {
    pub fn valid(&self) -> bool {
        [self.x, self.y, self.width, self.height]
            .iter()
            .all(|n| n.is_finite())
            && self.width > 0.0
            && self.height > 0.0
            && self.width <= 2.0
            && self.height <= 2.0
            && self.x.abs() <= 10.0
            && self.y.abs() <= 10.0
    }
}
pub fn animate(from: CameraRect, target: CameraRect, elapsed: f64) -> (CameraRect, bool) {
    let t = (elapsed / 0.24).clamp(0.0, 1.0);
    if t >= 1.0 {
        return (target, true);
    }
    let eased = 1.0 - (1.0 - t).powi(3);
    let lerp = |a, b| a + (b - a) * eased;
    (
        CameraRect {
            x: lerp(from.x, target.x),
            y: lerp(from.y, target.y),
            width: lerp(from.width, target.width),
            height: lerp(from.height, target.height),
        },
        false,
    )
}
pub fn motion_rect(from: Rect, target: Rect, elapsed: f64) -> Rect {
    let t = (elapsed / 0.18).clamp(0.0, 1.0);
    let t = 1.0 - (1.0 - t).powi(3);
    let lerp = |a: i32, b: i32| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as i32;
    Rect {
        x: lerp(from.x, target.x),
        y: lerp(from.y, target.y),
        width: lerp(from.width, target.width),
        height: lerp(from.height, target.height),
    }
}
