use crate::Rect;

/// Nonoverlapping horizontal bands, shared by client clipping and frame painting.
fn fill(rect: Rect, radius: i32) -> Vec<Rect> {
    if rect.width <= 0 || rect.height <= 0 {
        return Vec::new();
    }
    let radius = radius
        .clamp(0, 256)
        .min(rect.width / 2)
        .min(rect.height / 2);
    let mut strips = Vec::new();
    for y in 0..radius {
        let dy = f64::from(radius - y) - 0.5;
        let inset =
            (f64::from(radius) - (f64::from(radius * radius) - dy * dy).sqrt()).round() as i32;
        for y in [rect.y + y, rect.y + rect.height - y - 1] {
            strips.push(Rect {
                x: rect.x + inset,
                y,
                width: rect.width - 2 * inset,
                height: 1,
            });
        }
    }
    if rect.height > 2 * radius {
        strips.push(Rect {
            y: rect.y + radius,
            height: rect.height - 2 * radius,
            ..rect
        });
    }
    strips.sort_by_key(|r| r.y);
    strips
}

pub(super) fn region(rect: Rect, radius: i32, border: Option<i32>) -> Vec<Rect> {
    let outer = fill(rect, radius);
    let Some(border) = border else {
        return outer;
    };
    let x = border.max(0).min(rect.width.saturating_sub(1).max(0) / 2);
    let y = border.max(0).min(rect.height.saturating_sub(1).max(0) / 2);
    let inner = fill(
        Rect {
            x: rect.x + x,
            y: rect.y + y,
            width: rect.width - 2 * x,
            height: rect.height - 2 * y,
        },
        radius.saturating_sub(x.min(y)),
    );
    let mut result = Vec::new();
    let mut edges: Vec<_> = outer
        .iter()
        .chain(&inner)
        .flat_map(|r| [r.y, r.y + r.height])
        .collect();
    edges.sort_unstable();
    edges.dedup();
    for pair in edges.windows(2) {
        let (top, bottom) = (pair[0], pair[1]);
        let Some(out) = outer
            .iter()
            .find(|r| r.y <= top && r.y + r.height >= bottom)
        else {
            continue;
        };
        let band = Rect {
            y: top,
            height: bottom - top,
            ..*out
        };
        if let Some(inside) = inner
            .iter()
            .find(|r| r.y <= top && r.y + r.height >= bottom)
        {
            for (left, right) in [
                (out.x, inside.x),
                (inside.x + inside.width, out.x + out.width),
            ] {
                if right > left {
                    result.push(Rect {
                        x: left,
                        width: right - left,
                        ..band
                    });
                }
            }
        } else {
            result.push(band);
        }
    }
    result
}

pub(super) fn valid(rect: Rect, strips: &[Rect]) -> bool {
    strips.len() <= 2052
        && strips.iter().all(|r| {
            r.width > 0
                && r.height > 0
                && r.x >= rect.x
                && r.y >= rect.y
                && i64::from(r.x) + i64::from(r.width) <= i64::from(rect.x) + i64::from(rect.width)
                && i64::from(r.y) + i64::from(r.height)
                    <= i64::from(rect.y) + i64::from(rect.height)
        })
        && strips.iter().enumerate().all(|(i, a)| {
            strips[i + 1..].iter().all(|b| {
                i64::from(a.x) + i64::from(a.width) <= i64::from(b.x)
                    || i64::from(b.x) + i64::from(b.width) <= i64::from(a.x)
                    || i64::from(a.y) + i64::from(a.height) <= i64::from(b.y)
                    || i64::from(b.y) + i64::from(b.height) <= i64::from(a.y)
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{Query, RoundedRegion};

    fn covers(regions: &[Rect], x: i32, y: i32) -> usize {
        regions
            .iter()
            .filter(|r| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height)
            .count()
    }

    #[test]
    fn clipping_and_frame_partition_the_rounded_window() {
        for (width, height) in [(1, 1), (8, 5), (30, 24), (80, 60)] {
            let rect = Rect {
                x: 3,
                y: 5,
                width,
                height,
            };
            for radius in [0, 1, 12, 256] {
                for border in [0, 2, 100] {
                    let x = border.min((width - 1) / 2);
                    let y = border.min((height - 1) / 2);
                    let inner = Rect {
                        x: rect.x + x,
                        y: rect.y + y,
                        width: width - 2 * x,
                        height: height - 2 * y,
                    };
                    let fill = region(rect, radius, None);
                    let content = region(inner, radius - x.min(y), None);
                    let frame = region(rect, radius, Some(border));
                    assert!(valid(rect, &fill) && valid(rect, &frame));
                    for py in rect.y..rect.y + height {
                        for px in rect.x..rect.x + width {
                            assert_eq!(
                                covers(&fill, px, py),
                                covers(&content, px, py) + covers(&frame, px, py),
                                "{rect:?} radius={radius} border={border}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn square_and_round_shapes_and_result_contract() {
        let rect = Rect {
            x: 10,
            y: 20,
            width: 100,
            height: 80,
        };
        assert_eq!(region(rect, 0, None), vec![rect]);
        let query = RoundedRegion {
            rect,
            radius: 12,
            border: None,
        };
        let rounded = query.run();
        assert!(query.accepts(&rounded));
        assert_eq!(covers(&rounded, 10, 20), 0);
        assert_eq!(covers(&rounded, 60, 20), 1);
        assert!(!query.accepts(&vec![rect; 2053]));
        assert!(!query.accepts(&vec![rect, rect]));
        assert!(!query.accepts(&vec![Rect { x: 9, ..rect }]));
        assert!(!query.accepts(&vec![Rect { width: -1, ..rect }]));
    }
}
