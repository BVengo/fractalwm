use crate::Rect;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReloadStage {
    Queued,
    Building,
    Validating,
    Applied,
    Failed,
    Rejected,
    RolledBack,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReloadNotice {
    pub rect: Rect,
    pub title_rect: Rect,
    pub detail_rect: Rect,
    pub accent_rect: Rect,
    pub title: String,
    pub detail: String,
    pub accent: [f32; 4],
}

pub(super) fn notice(output: Rect, stage: ReloadStage, elapsed_ms: u64) -> Option<ReloadNotice> {
    use ReloadStage::*;
    let progress = matches!(stage, Queued | Building | Validating);
    let lifetime = if stage == Applied { 4500 } else { 12000 };
    if (!progress && elapsed_ms >= lifetime) || output.width < 40 || output.height < 40 {
        return None;
    }
    let (title, detail) = match stage {
        Queued => ("Behavior rebuild queued", "Applications stay open."),
        Building => (
            "Rebuilding behavior",
            "Running tests and compiling. Applications stay open.",
        ),
        Validating => (
            "Checking new behavior",
            "Build passed. Validating before applying.",
        ),
        Applied => (
            "Behavior updated",
            "Reload complete. Applications kept open.",
        ),
        Failed => (
            "Behavior rebuild failed",
            "Current behavior kept. See target/fractalwm-dev/build.log.",
        ),
        Rejected => (
            "Behavior update rejected",
            "Validation failed. Current behavior kept.",
        ),
        RolledBack => (
            "Behavior rolled back",
            "Worker failed. Applications kept open.",
        ),
        Unavailable => (
            "Live rebuild is unavailable",
            "Start FractalWM with --dev /path/to/checkout.",
        ),
    };
    let width = 560.min(output.width - 24);
    let height = 76.min(output.height - 24);
    let rect = Rect {
        x: output.x + output.width - width - 12,
        y: output.y + output.height - height - 12,
        width,
        height,
    };
    let padding = 14.min(width / 4);
    let title_height = 22.min(height / 2);
    let title_y = (height / 6).min(12);
    let detail_y = title_y + title_height;
    Some(ReloadNotice {
        rect,
        title_rect: Rect {
            x: rect.x + padding,
            y: rect.y + title_y,
            width: width - 2 * padding,
            height: title_height,
        },
        detail_rect: Rect {
            x: rect.x + padding,
            y: rect.y + detail_y,
            width: width - 2 * padding,
            height: 22.min(height - detail_y),
        },
        accent_rect: Rect {
            width: 4.min(width),
            ..rect
        },
        title: if progress {
            format!("{title}{}", ".".repeat((elapsed_ms / 450 % 3 + 1) as usize))
        } else {
            title.into()
        },
        detail: detail.into(),
        accent: match stage {
            Applied => [0.35, 0.85, 0.55, 1.0],
            Failed | Rejected | RolledBack | Unavailable => [0.95, 0.40, 0.35, 1.0],
            _ => [0.36, 0.69, 0.95, 1.0],
        },
    })
}

pub(super) fn valid(output: Rect, notice: &Option<ReloadNotice>) -> bool {
    notice.as_ref().is_none_or(|n| {
        n.rect.width > 0
            && n.rect.height > 0
            && n.rect.width <= 600
            && n.rect.height <= 96
            && n.rect.x >= output.x
            && n.rect.y >= output.y
            && i64::from(n.rect.x) + i64::from(n.rect.width)
                <= i64::from(output.x) + i64::from(output.width)
            && i64::from(n.rect.y) + i64::from(n.rect.height)
                <= i64::from(output.y) + i64::from(output.height)
            && [n.title_rect, n.detail_rect, n.accent_rect]
                .iter()
                .all(|r| {
                    r.width > 0
                        && r.height > 0
                        && r.x >= n.rect.x
                        && r.y >= n.rect.y
                        && i64::from(r.x) + i64::from(r.width)
                            <= i64::from(n.rect.x) + i64::from(n.rect.width)
                        && i64::from(r.y) + i64::from(r.height)
                            <= i64::from(n.rect.y) + i64::from(n.rect.height)
                })
            && n.title.len() <= 160
            && n.detail.len() <= 240
            && n.accent
                .iter()
                .all(|v| v.is_finite() && (0.0..=1.0).contains(v))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{Query, ReloadFeedback};

    #[test]
    fn progress_remains_visible_and_results_expire() {
        let output = Rect {
            x: 0,
            y: 0,
            width: 900,
            height: 700,
        };
        for stage in [
            ReloadStage::Queued,
            ReloadStage::Building,
            ReloadStage::Validating,
        ] {
            let query = ReloadFeedback {
                output,
                stage,
                elapsed_ms: 120000,
            };
            let n = query.run();
            assert!(n.is_some() && query.accepts(&n));
            assert_ne!(notice(output, stage, 0), notice(output, stage, 450));
        }
        for stage in [
            ReloadStage::Applied,
            ReloadStage::Failed,
            ReloadStage::Rejected,
            ReloadStage::RolledBack,
            ReloadStage::Unavailable,
        ] {
            assert!(notice(output, stage, 0).is_some());
            assert!(notice(output, stage, 12000).is_none());
        }
        assert!(notice(output, ReloadStage::Applied, 4500).is_none());
    }

    #[test]
    fn geometry_and_worker_results_are_bounded() {
        for width in [0, 20, 40, 100, 900] {
            for height in [0, 20, 40, 100, 700] {
                let output = Rect {
                    x: 3,
                    y: 7,
                    width,
                    height,
                };
                let query = ReloadFeedback {
                    output,
                    stage: ReloadStage::Failed,
                    elapsed_ms: 0,
                };
                assert!(query.accepts(&query.run()));
            }
        }
        let output = Rect {
            x: 0,
            y: 0,
            width: 900,
            height: 700,
        };
        let query = ReloadFeedback {
            output,
            stage: ReloadStage::Failed,
            elapsed_ms: 0,
        };
        let mut n = query.run().unwrap();
        n.rect.x = -1;
        assert!(!query.accepts(&Some(n)));
        let mut n = query.run().unwrap();
        n.title = "x".repeat(161);
        assert!(!query.accepts(&Some(n)));
        let mut n = query.run().unwrap();
        n.accent[0] = f32::NAN;
        assert!(!query.accepts(&Some(n)));
    }
}
