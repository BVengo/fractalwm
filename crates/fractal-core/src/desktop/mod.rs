//! Reloadable desktop behavior. Only serializable values cross this boundary.
//! Keep resource ownership and protocol side effects in the host; add new decisions here.
pub mod appearance;
mod camera;
mod corners;
pub mod feedback;
mod geometry;
pub mod navigation;
pub mod shortcuts;
pub mod sizing;

use crate::{FocusDirection, Rect};
pub use camera::{CameraRect, Position};
pub use geometry::*;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
pub use shortcuts::{Action, KeyChord};

/// A typed query with a host-side result contract. A worker cannot change this
/// contract until the host is upgraded, so validation survives bad live edits.
pub trait Query: Serialize + DeserializeOwned {
    type Output: Serialize + DeserializeOwned;
    const METHOD: &'static str;
    fn run(&self) -> Self::Output;
    fn accepts(&self, output: &Self::Output) -> bool;
}

macro_rules! queries {
    ($( $name:ident { $( $field:ident : $ty:ty ),* $(,)? } -> $out:ty,
        |$input:ident| $body:expr, |$request:ident, $result:ident| $valid:expr; )*) => {
        $(
            #[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
            pub struct $name { $(pub $field: $ty),* }
            impl Query for $name {
                type Output = $out;
                const METHOD: &'static str = stringify!($name);
                fn run(&self) -> Self::Output { let $input = self; $body }
                fn accepts(&self, output: &Self::Output) -> bool {
                    let $request = self; let $result = output; $valid
                }
            }
        )*
        pub fn execute(method: &str, input: Value) -> Result<Value, String> {
            match method {
                $(stringify!($name) => {
                    let query: $name = serde_json::from_value(input).map_err(|e| e.to_string())?;
                    let result = query.run();
                    if !query.accepts(&result) { return Err("invalid desktop result".into()); }
                    serde_json::to_value(result).map_err(|e| e.to_string())
                })*
                _ => Err(format!("unknown desktop query {method}")),
            }
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwipeKind {
    Focus,
    Overview,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq)]
pub enum GestureEffect {
    Focus(FocusDirection),
    Overview(bool),
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq)]
pub enum ScrollRouting {
    Focus,
    Camera,
    Application,
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug)]
pub struct InteractionTiming {
    pub settle_ms: u64,
    pub pickup_seconds: f64,
    pub idle_ms: u64,
    pub drag_distance_squared: f64,
}

// Desktop geometry may be outside the output during camera motion, but must
// leave headroom for the host's subsequent integer arithmetic.
fn valid_rect(rect: &Rect) -> bool {
    const LIMIT: u32 = 1 << 26;
    rect.width >= 0
        && rect.height >= 0
        && rect.x.unsigned_abs() <= LIMIT
        && rect.y.unsigned_abs() <= LIMIT
        && rect.width as u32 <= LIMIT
        && rect.height as u32 <= LIMIT
        && rect
            .x
            .checked_add(rect.width)
            .is_some_and(|edge| edge.unsigned_abs() <= LIMIT)
        && rect
            .y
            .checked_add(rect.height)
            .is_some_and(|edge| edge.unsigned_abs() <= LIMIT)
}

queries! {
    SwipeBegin { fingers: u32 } -> Option<SwipeKind>,
        |q| match q.fingers { 2 | 3 => Some(SwipeKind::Focus), 4 => Some(SwipeKind::Overview), _ => None },
        |_q, _r| true;
    SwipeDirection { delta: Position } -> Option<FocusDirection>,
        |q| camera::swipe_direction(q.delta), |_q, _r| true;
    CameraPan { camera: CameraRect, delta: Position, bounds: Rect } -> CameraRect,
        |q| { let mut camera = q.camera; camera.pan(q.delta.x, q.delta.y, q.bounds); camera },
        |_q, r| r.valid();
    CameraScale { camera: CameraRect, factor: f64, point: Position, bounds: Rect } -> CameraRect,
        |q| { let mut camera = q.camera; camera.scale_at(q.factor, q.point, q.bounds); camera },
        |_q, r| r.valid();
    CameraAnimation { from: CameraRect, target: CameraRect, elapsed: f64 } -> (CameraRect, bool),
        |q| camera::animate(q.from, q.target, q.elapsed), |_q, r| r.0.valid();
    MotionRect { from: Rect, target: Rect, elapsed: f64 } -> Rect,
        |q| camera::motion_rect(q.from, q.target, q.elapsed), |_q, r| valid_rect(r);
    DefaultBindings {} -> Vec<(String, Action, String)>,
        |_q| shortcuts::DEFAULT_BINDINGS.iter().map(|(name, action, key)| ((*name).into(), *action, (*key).into())).collect(),
        |_q, r| r.len() <= 256;
    Shortcut { bindings: Vec<(Action, KeyChord)>, key: KeyChord } -> Option<Action>,
        |q| shortcuts::action(&q.bindings, q.key), |q, r| r.is_none_or(|action| q.bindings.iter().any(|(candidate, _)| *candidate == action));
    Navigation { state: navigation::ViewNavigation<u64>, command: navigation::Command, identities: usize } -> (navigation::ViewNavigation<u64>, bool),
        |q| { let mut state = q.state.clone(); let changed = state.apply(q.command.clone()); (state, changed) },
        |q, r| r.0.valid(q.identities);
    LayoutMinimum { client: (i32, i32), border: i32 } -> (i32, i32),
        |q| sizing::layout_minimum(q.client, q.border), |_q, r| r.0 > 0 && r.1 > 0;
    ConfigureSize { requested: (i32, i32), minimum: (i32, i32), maximum: (i32, i32), output: (i32, i32) } -> (i32, i32),
        |q| sizing::configure_size(q.requested, q.minimum, q.maximum, q.output),
        |q, r| r.0 >= q.minimum.0.max(1) && r.1 >= q.minimum.1.max(1);
    SelectionRect { origin: Position, current: Position } -> Option<Rect>,
        |q| geometry::selection_rect(q.origin, q.current), |_q, r| r.is_none_or(|r| valid_rect(&r) && r.width > 0 && r.height > 0);
    ScrollStep { amount: f64, last_time: Option<u32>, delta: f64, time: u32 } -> (f64, Option<u32>, i32),
        |q| geometry::scroll_step(q.amount, q.last_time, q.delta, q.time),
        |_q, r| r.0.is_finite() && r.0.abs() < 1.0 && r.2.unsigned_abs() <= 4;
    PlacementAt { rect: Rect, point: Position } -> crate::DropPlacement,
        |q| geometry::placement_at(q.rect, q.point), |_q, _r| true;
    OutputEdge { rect: Rect, point: Position, gap: i32 } -> Option<crate::DropPlacement>,
        |q| geometry::output_edge_at(q.rect, q.point, q.gap), |_q, _r| true;
    PreviewRect { rect: Rect, placement: crate::DropPlacement } -> Rect,
        |q| geometry::preview_rect(q.rect, q.placement), |_q, r| valid_rect(r);
    LiftedRect { source: Rect, origin: Position, position: Position, compact: f64 } -> Rect,
        |q| geometry::lifted_rect(q.source, q.origin, q.position, q.compact), |_q, r| valid_rect(r) && r.width > 0 && r.height > 0;
    SeamHit { seam: crate::SplitSeam } -> Rect,
        |q| geometry::seam_hit_rect(&q.seam), |_q, r| valid_rect(r);
    ReloadFeedback { output: Rect, stage: feedback::ReloadStage, elapsed_ms: u64 } -> Option<feedback::ReloadNotice>,
        |q| feedback::notice(q.output, q.stage, q.elapsed_ms),
        |q, r| feedback::valid(q.output, r);
    RoundedRegion { rect: Rect, radius: i32, border: Option<i32> } -> Vec<Rect>,
        |q| corners::region(q.rect, q.radius, q.border),
        |q, r| corners::valid(q.rect, r);
    CompactTabs { bar: Rect, widths: Vec<i32> } -> Vec<Rect>,
        |q| geometry::compact_tabs(q.bar, &q.widths), |q, r| r.len() == q.widths.len() && r.iter().all(valid_rect);
    HelpPanel { output: Rect } -> Rect,
        |q| geometry::help_panel(q.output), |_q, r| valid_rect(r) && r.width > 0 && r.height > 0;
    HelpRows { panel: Rect, bindings: Vec<String>, offset: usize } -> Vec<(usize, Rect)>,
        |q| geometry::help_rows(q.panel, &q.bindings, q.offset),
        |q, r| r.len() <= q.bindings.len() && r.iter().all(|(i, r)| *i < q.bindings.len() && valid_rect(r) && r.width > 0 && r.height > 0);
    HelpOffset { panel: Rect, bindings: Vec<String> } -> usize,
        |q| geometry::help_offset(q.panel, &q.bindings), |q, r| *r < q.bindings.len().max(1);
    SwipeEffect { kind: SwipeKind, delta: Position } -> Option<GestureEffect>,
        |q| camera::swipe_direction(q.delta).and_then(|direction| match q.kind {
            SwipeKind::Focus => Some(GestureEffect::Focus(direction)),
            SwipeKind::Overview => match direction { FocusDirection::Up => Some(GestureEffect::Overview(true)), FocusDirection::Down => Some(GestureEffect::Overview(false)), _ => None },
        }), |_q, _r| true;
    ScrollRoute { finger: bool, modified: bool } -> ScrollRouting,
        |q| if q.modified { ScrollRouting::Camera } else if q.finger { ScrollRouting::Focus } else { ScrollRouting::Application }, |_q, _r| true;
    GestureMotion { camera: CameraRect, pinch: bool, delta: Position, scale: f64, last: Position, pinch_scale: f64, bounds: Rect } -> (CameraRect, Position, f64),
        |q| {
            let mut camera = q.camera;
            let pinch_scale = if q.pinch {
                camera.scale_at(q.scale / q.pinch_scale, q.last, q.bounds);
                q.scale
            } else { q.pinch_scale };
            camera.pan(q.delta.x, q.delta.y, q.bounds);
            (camera, Position { x: q.last.x + q.delta.x, y: q.last.y + q.delta.y }, pinch_scale)
        }, |_q, r| r.0.valid() && r.1.x.is_finite() && r.1.y.is_finite() && r.2.is_finite() && r.2 > 0.0;
    InteractionSettings {} -> InteractionTiming,
        |_q| InteractionTiming { settle_ms: 150, pickup_seconds: 0.28, idle_ms: 180, drag_distance_squared: 36.0 },
        |_q, r| r.settle_ms <= 10000 && r.idle_ms > 0 && r.idle_ms <= 10000 && r.pickup_seconds.is_finite() && r.pickup_seconds > 0.0 && r.pickup_seconds <= 10.0 && r.drag_distance_squared.is_finite() && r.drag_distance_squared >= 0.0;
    PickupAmount { from: f64, target: f64, elapsed: f64 } -> f64,
        |q| { let t = (q.elapsed / InteractionSettings {}.run().pickup_seconds).clamp(0.0, 1.0); q.from + (q.target - q.from) * (1.0 - (1.0 - t).powi(3)) },
        |_q, r| r.is_finite() && (0.0..=1.0).contains(r);
    AppearancePolicy { overrides: Value } -> Result<appearance::Appearance, String>,
        |q| appearance::resolve(&q.overrides), |_q, r| r.as_ref().is_ok_and(|appearance| appearance.valid()) || r.is_err();
    ActionPlan { action: Action, native: bool, development: bool, focused: bool, overview: bool } -> Vec<Action>,
        |q| vec![q.action], |q, r| r.len() <= 16 && r.iter().all(|action| match action {
            Action::RebuildHost => q.development,
            Action::SwitchVt(vt) => q.native && (1..=12).contains(vt),
            _ => true,
        });
    FocusNavigation { target: Option<u64>, selection: Vec<u64>, rectangles: Vec<(u64, Rect)>, direction: FocusDirection } -> (Option<u64>, Option<Vec<u64>>),
        |q| {
            let target = q.direction.neighbor(q.target.as_ref(), &q.rectangles);
            let selection = target.filter(|target| !q.selection.is_empty() && !q.selection.contains(target)).map(|target| vec![target]);
            (target, selection)
        }, |q, r| r.0.is_none_or(|id| q.rectangles.iter().any(|(window, _)| *window == id)) && r.1.as_ref().is_none_or(|selection| selection.iter().all(|id| q.rectangles.iter().any(|(window, _)| window == id)));
    CameraFrame { rect: Rect, bounds: Rect } -> CameraRect,
        |q| CameraRect::from_rect(q.rect, q.bounds), |_q, r| r.valid();
    CameraProject { camera: CameraRect, rect: Rect, bounds: Rect } -> Rect,
        |q| q.camera.project(q.rect, q.bounds), |_q, r| valid_rect(r) && r.width > 0 && r.height > 0;
    ScreenToWorld { camera: CameraRect, point: Position, bounds: Rect } -> Position,
        |q| Position { x: f64::from(q.bounds.x) + q.camera.x * f64::from(q.bounds.width) + (q.point.x - f64::from(q.bounds.x)) * q.camera.width,
                      y: f64::from(q.bounds.y) + q.camera.y * f64::from(q.bounds.height) + (q.point.y - f64::from(q.bounds.y)) * q.camera.height },
        |_q, r| r.x.is_finite() && r.y.is_finite();

}

#[cfg(test)]
mod tests;
