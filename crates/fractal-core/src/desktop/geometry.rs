use super::Position;
use crate::{DropPlacement, Rect, SplitDirection, SplitSeam};

pub(super) fn lifted_rect(
    source: Rect,
    origin: Position,
    position: Position,
    compact: f64,
) -> Rect {
    let fraction = compact.clamp(0.0, 1.0);
    let width =
        f64::from(source.width) + f64::from(source.width.min(380) - source.width) * fraction;
    let height =
        f64::from(source.height) + f64::from(source.height.min(260) - source.height) * fraction;
    let grab_x = (origin.x - f64::from(source.x)) / f64::from(source.width.max(1));
    let grab_y = origin.y - f64::from(source.y);
    let compact_grab_y = grab_y.min(18.0);
    Rect {
        x: (position.x - grab_x * width).round() as i32,
        y: (position.y - grab_y - (compact_grab_y - grab_y) * fraction).round() as i32,
        width: width.round().max(1.0) as i32,
        height: height.round().max(1.0) as i32,
    }
}

pub(super) fn seam_hit_rect(seam: &SplitSeam) -> Rect {
    let mut rect = seam.rect;
    match seam.direction {
        SplitDirection::Right => {
            let width = rect.width.max(6).min(seam.bounds.width);
            rect.x -= (width - rect.width) / 2;
            rect.width = width;
        }
        SplitDirection::Below => {
            let height = rect.height.max(6).min(seam.bounds.height);
            rect.y -= (height - rect.height) / 2;
            rect.height = height;
        }
    }
    rect
}

pub(super) fn output_edge_at(rect: Rect, point: Position, gap: i32) -> Option<DropPlacement> {
    if !contains(rect, point) {
        return None;
    }
    let distances = [
        (point.x - f64::from(rect.x), DropPlacement::Left),
        (
            f64::from(rect.x + rect.width) - point.x,
            DropPlacement::Right,
        ),
        (point.y - f64::from(rect.y), DropPlacement::Above),
        (
            f64::from(rect.y + rect.height) - point.y,
            DropPlacement::Below,
        ),
    ];
    let band = f64::from(gap.max(8));
    distances
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .filter(|(distance, _)| *distance <= band)
        .map(|(_, placement)| placement)
}

pub(super) fn placement_at(rect: Rect, point: Position) -> DropPlacement {
    let x = (point.x - f64::from(rect.x)) / f64::from(rect.width.max(1));
    let y = (point.y - f64::from(rect.y)) / f64::from(rect.height.max(1));
    let edges = [
        (x, DropPlacement::Left),
        (1.0 - x, DropPlacement::Right),
        (y, DropPlacement::Above),
        (1.0 - y, DropPlacement::Below),
    ];
    let (distance, placement) = edges
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap();
    if distance <= 0.28 {
        placement
    } else {
        DropPlacement::Tab
    }
}

pub(super) fn preview_rect(mut rect: Rect, placement: DropPlacement) -> Rect {
    match placement {
        DropPlacement::Left => rect.width /= 2,
        DropPlacement::Right => {
            let half = rect.width / 2;
            rect.x += half;
            rect.width -= half;
        }
        DropPlacement::Above => rect.height /= 2,
        DropPlacement::Below => {
            let half = rect.height / 2;
            rect.y += half;
            rect.height -= half;
        }
        DropPlacement::Tab => {}
    }
    rect
}

pub(super) fn selection_rect(origin: Position, current: Position) -> Option<Rect> {
    let x = origin.x.min(current.x).floor() as i32;
    let y = origin.y.min(current.y).floor() as i32;
    let right = origin.x.max(current.x).ceil() as i32;
    let bottom = origin.y.max(current.y).ceil() as i32;
    let width = right.saturating_sub(x);
    let height = bottom.saturating_sub(y);
    // A click or line cannot accidentally frame a region.
    (width >= 8 && height >= 8).then_some(Rect {
        x,
        y,
        width,
        height,
    })
}

pub(super) fn compact_tabs(bar: Rect, widths: &[i32]) -> Vec<Rect> {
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

fn contains(rect: Rect, point: Position) -> bool {
    point.x >= f64::from(rect.x)
        && point.y >= f64::from(rect.y)
        && point.x < f64::from(rect.x) + f64::from(rect.width)
        && point.y < f64::from(rect.y) + f64::from(rect.height)
}

pub fn scroll_step(
    mut amount: f64,
    last_time: Option<u32>,
    delta: f64,
    time: u32,
) -> (f64, Option<u32>, i32) {
    if !delta.is_finite() {
        return (0.0, None, 0);
    }
    if last_time.is_some_and(|last| time.wrapping_sub(last) > 300)
        || (delta != 0.0 && amount.signum() != delta.signum())
    {
        amount = 0.0;
    }
    amount = (amount + delta).clamp(-4.0, 4.0);
    let steps = amount.trunc() as i32;
    (amount - f64::from(steps), Some(time), steps)
}

pub fn help_panel(output: Rect) -> Rect {
    let width = (output.width - 32).clamp(1, 1000);
    let height = (output.height - 32).clamp(1, 1160);
    Rect {
        x: output.x + (output.width - width) / 2,
        y: output.y + (output.height - height) / 2,
        width,
        height,
    }
}
fn row_height(binding: &str) -> i32 {
    (binding.split(" / ").count() as i32 * 28 + 12).max(44)
}
pub fn help_rows(panel: Rect, bindings: &[String], offset: usize) -> Vec<(usize, Rect)> {
    let mut y = panel.y + 54;
    let bottom = panel.y + panel.height - 42;
    let mut rows = Vec::new();
    for (index, binding) in bindings.iter().enumerate().skip(offset) {
        let height = row_height(binding);
        if y + height > bottom {
            break;
        }
        rows.push((
            index,
            Rect {
                x: panel.x + 20,
                y,
                width: (panel.width - 40).max(1),
                height,
            },
        ));
        y += height;
    }
    rows
}
pub fn help_offset(panel: Rect, bindings: &[String]) -> usize {
    let mut remaining = (panel.height - 96).max(0);
    for (index, binding) in bindings.iter().enumerate().rev() {
        remaining -= row_height(binding);
        if remaining < 0 {
            return (index + 1).min(bindings.len().saturating_sub(1));
        }
    }
    0
}
