//! Versioned, data-only boundary between the compositor and its replaceable policy process.
use crate::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const VERSION: u32 = 2;
pub const MAX_MESSAGE: usize = 8 * 1024 * 1024;
#[derive(Serialize, Deserialize)]
pub struct Request {
    pub version: u32,
    pub layout: Layout<u64>,
    pub method: String,
    pub arguments: Vec<Value>,
}
#[derive(Serialize, Deserialize)]
pub struct Response {
    pub version: u32,
    pub layout: Layout<u64>,
    pub result: Value,
}

pub fn execute(mut request: Request) -> Result<Response, String> {
    if request.version != VERSION {
        return Err("incompatible policy protocol".into());
    }
    request.layout.validate()?;
    let args = &request.arguments;
    let result = match request.method.as_str() {
        "probe" => serde_json::json!(VERSION),
        "desktop" => {
            let method = args
                .first()
                .and_then(Value::as_str)
                .ok_or("missing desktop method")?;
            crate::desktop::execute(method, args.get(1).ok_or("missing desktop input")?.clone())?
        }
        "focus_neighbor" => {
            let target: Option<u64> =
                serde_json::from_value(args.first().ok_or("missing target")?.clone())
                    .map_err(|e| e.to_string())?;
            let rectangles: Vec<(u64, Rect)> =
                serde_json::from_value(args.get(1).ok_or("missing rectangles")?.clone())
                    .map_err(|e| e.to_string())?;
            let direction: FocusDirection =
                serde_json::from_value(args.get(2).ok_or("missing direction")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(direction.neighbor(target.as_ref(), &rectangles))
                .map_err(|e| e.to_string())?
        }
        "insert" => {
            let window: u64 =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let target: Option<u64> =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let direction: SplitDirection =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            {
                request.layout.insert(window, target.as_ref(), direction);
                Value::Null
            }
        }
        "insert_tab" => {
            let window: u64 =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let target: Option<u64> =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            {
                request.layout.insert_tab(window, target.as_ref());
                Value::Null
            }
        }
        "cycle_tab" => {
            let target: u64 =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let backwards: bool =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.cycle_tab(&target, backwards))
                .map_err(|e| e.to_string())?
        }
        "select_tab" => {
            let target: u64 =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.select_tab(&target)).map_err(|e| e.to_string())?
        }
        "select_tab_at" => {
            let path: Vec<usize> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.select_tab_at(&path)).map_err(|e| e.to_string())?
        }
        "move_window" => {
            let source: u64 =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let target: u64 =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let placement: DropPlacement =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.move_window(&source, &target, placement))
                .map_err(|e| e.to_string())?
        }
        "move_tab" => {
            let source: u64 =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let target: u64 =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let placement: DropPlacement =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.move_tab(&source, &target, placement))
                .map_err(|e| e.to_string())?
        }
        "reorder_tab_at" => {
            let source_path: Vec<usize> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let target_path: Vec<usize> =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let before: bool =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(
                request
                    .layout
                    .reorder_tab_at(&source_path, &target_path, before),
            )
            .map_err(|e| e.to_string())?
        }
        "move_tab_at" => {
            let path: Vec<usize> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let target: u64 =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let placement: DropPlacement =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.move_tab_at(&path, &target, placement))
                .map_err(|e| e.to_string())?
        }
        "move_window_to_tab_group" => {
            let source: u64 =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let group_path: Vec<usize> =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(
                request
                    .layout
                    .move_window_to_tab_group(&source, &group_path),
            )
            .map_err(|e| e.to_string())?
        }
        "move_tab_to_tab_group" => {
            let source_path: Vec<usize> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let group_path: Vec<usize> =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(
                request
                    .layout
                    .move_tab_to_tab_group(&source_path, &group_path),
            )
            .map_err(|e| e.to_string())?
        }
        "move_window_to_tab_group_at" => {
            let source: u64 =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let group: Vec<usize> =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let index: usize =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(
                request
                    .layout
                    .move_window_to_tab_group_at(&source, &group, index),
            )
            .map_err(|e| e.to_string())?
        }
        "move_tab_to_tab_group_at" => {
            let source: Vec<usize> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let group: Vec<usize> =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let index: usize =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(
                request
                    .layout
                    .move_tab_to_tab_group_at(&source, &group, index),
            )
            .map_err(|e| e.to_string())?
        }
        "tab_group_path" => {
            let source: u64 =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.tab_group_path(&source))
                .map_err(|e| e.to_string())?
        }
        "detach_window" => {
            let source: u64 =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let placement: DropPlacement =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.detach_window(&source, placement))
                .map_err(|e| e.to_string())?
        }
        "detach_tab_at" => {
            let path: Vec<usize> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let placement: DropPlacement =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.detach_tab_at(&path, placement))
                .map_err(|e| e.to_string())?
        }
        "resize" => {
            let target: u64 =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let direction: FocusDirection =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let delta: i32 = serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.resize(&target, direction, delta))
                .map_err(|e| e.to_string())?
        }
        "resize_in_view" => {
            let target: u64 =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let selection: Vec<u64> =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let direction: FocusDirection =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let delta: i32 = serde_json::from_value(args.get(3).ok_or("missing argument")?.clone())
                .map_err(|e| e.to_string())?;
            serde_json::to_value(
                request
                    .layout
                    .resize_in_view(&target, &selection, direction, delta),
            )
            .map_err(|e| e.to_string())?
        }
        "reorder_window_in_view" => {
            let source: u64 =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let direction: FocusDirection =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let selection: Vec<u64> =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(
                request
                    .layout
                    .reorder_window_in_view(&source, direction, &selection),
            )
            .map_err(|e| e.to_string())?
        }
        "set_split_ratio" => {
            let path: Vec<usize> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let value: i32 = serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.set_split_ratio(&path, value))
                .map_err(|e| e.to_string())?
        }
        "split_weights" => {
            let path: Vec<usize> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.split_weights(&path)).map_err(|e| e.to_string())?
        }
        "set_split_weights" => {
            let path: Vec<usize> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let weights: Vec<f64> =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.set_split_weights(&path, &weights))
                .map_err(|e| e.to_string())?
        }
        "set_seam_position" => {
            let path: Vec<usize> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let boundary: usize =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let position: i32 =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.set_seam_position(&path, boundary, position))
                .map_err(|e| e.to_string())?
        }
        "set_seam_position_in_view" => {
            let path: Vec<usize> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let boundary: usize =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let selection: Vec<u64> =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let position: i32 =
                serde_json::from_value(args.get(3).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(
                request
                    .layout
                    .set_seam_position_in_view(&path, boundary, &selection, position),
            )
            .map_err(|e| e.to_string())?
        }
        "move_window_to_seam" => {
            let source: u64 =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let group: Vec<usize> =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let boundary: usize =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(
                request
                    .layout
                    .move_window_to_seam(&source, &group, boundary),
            )
            .map_err(|e| e.to_string())?
        }
        "move_tab_to_seam" => {
            let source: Vec<usize> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let group: Vec<usize> =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let boundary: usize =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.move_tab_to_seam(&source, &group, boundary))
                .map_err(|e| e.to_string())?
        }
        "windows_at" => {
            let path: Vec<usize> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.windows_at(&path)).map_err(|e| e.to_string())?
        }
        "rectangles_with_tabs" => {
            let width: i32 =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let height: i32 =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let margin: i32 =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let gap: i32 = serde_json::from_value(args.get(3).ok_or("missing argument")?.clone())
                .map_err(|e| e.to_string())?;
            let tab_height: i32 =
                serde_json::from_value(args.get(4).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(
                request
                    .layout
                    .rectangles_with_tabs(width, height, margin, gap, tab_height),
            )
            .map_err(|e| e.to_string())?
        }
        "rectangles_with_minimums" => {
            let metrics: LayoutMetrics =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let minimums: Vec<(u64, (i32, i32))> =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.rectangles_with_minimums(metrics, &minimums))
                .map_err(|e| e.to_string())?
        }
        "rectangles_with_tabs_in_view" => {
            let selection: Vec<u64> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let width: i32 = serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                .map_err(|e| e.to_string())?;
            let height: i32 =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let margin: i32 =
                serde_json::from_value(args.get(3).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let gap: i32 = serde_json::from_value(args.get(4).ok_or("missing argument")?.clone())
                .map_err(|e| e.to_string())?;
            let tab_height: i32 =
                serde_json::from_value(args.get(5).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(
                request.layout.rectangles_with_tabs_in_view(
                    &selection, width, height, margin, gap, tab_height,
                ),
            )
            .map_err(|e| e.to_string())?
        }
        "rectangles_with_minimums_in_view" => {
            let selection: Vec<u64> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let metrics: LayoutMetrics =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let minimums: Vec<(u64, (i32, i32))> =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(
                request
                    .layout
                    .rectangles_with_minimums_in_view(&selection, metrics, &minimums),
            )
            .map_err(|e| e.to_string())?
        }
        "zoom_in_windows" => {
            let selection: Vec<u64> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let target: u64 =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.zoom_in_windows(&selection, &target))
                .map_err(|e| e.to_string())?
        }
        "zoom_out_windows" => {
            let selection: Vec<u64> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.zoom_out_windows(&selection))
                .map_err(|e| e.to_string())?
        }
        "dock_window" => {
            let source: u64 =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let selection: Vec<u64> =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let placement: DropPlacement =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.dock_window(&source, &selection, placement))
                .map_err(|e| e.to_string())?
        }
        "dock_tab_at" => {
            let path: Vec<usize> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let selection: Vec<u64> =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let placement: DropPlacement =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.dock_tab_at(&path, &selection, placement))
                .map_err(|e| e.to_string())?
        }
        "remove" => {
            let window: u64 =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            {
                request.layout.remove(&window);
                Value::Null
            }
        }
        "windows" => serde_json::to_value(request.layout.windows()).map_err(|e| e.to_string())?,
        "neighbor" => {
            let target: Option<u64> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let direction: FocusDirection =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let width: i32 = serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                .map_err(|e| e.to_string())?;
            let height: i32 =
                serde_json::from_value(args.get(3).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let margin: i32 =
                serde_json::from_value(args.get(4).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.neighbor(
                target.as_ref(),
                direction,
                width,
                height,
                margin,
            ))
            .map_err(|e| e.to_string())?
        }
        "neighbor_with_gap" => {
            let target: Option<u64> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let direction: FocusDirection =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let width: i32 = serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                .map_err(|e| e.to_string())?;
            let height: i32 =
                serde_json::from_value(args.get(3).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let margin: i32 =
                serde_json::from_value(args.get(4).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let gap: i32 = serde_json::from_value(args.get(5).ok_or("missing argument")?.clone())
                .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.neighbor_with_gap(
                target.as_ref(),
                direction,
                width,
                height,
                margin,
                gap,
            ))
            .map_err(|e| e.to_string())?
        }
        "rectangles" => {
            let width: i32 =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let height: i32 =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let margin: i32 =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.rectangles(width, height, margin))
                .map_err(|e| e.to_string())?
        }
        "rectangles_with_gap" => {
            let width: i32 =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let height: i32 =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let margin: i32 =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let gap: i32 = serde_json::from_value(args.get(3).ok_or("missing argument")?.clone())
                .map_err(|e| e.to_string())?;
            serde_json::to_value(
                request
                    .layout
                    .rectangles_with_gap(width, height, margin, gap),
            )
            .map_err(|e| e.to_string())?
        }
        "reveal_frame" => {
            let selection: Vec<u64> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            {
                request.layout.reveal_frame(&selection);
                Value::Null
            }
        }
        "frame_targets_from_scene" => {
            let scene: LayoutScene<u64> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.frame_targets_from_scene(&scene))
                .map_err(|e| e.to_string())?
        }
        "frame_selection" => {
            let selection: Vec<u64> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.frame_selection(&selection))
                .map_err(|e| e.to_string())?
        }
        "frame_exists" => {
            let selection: Vec<u64> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.frame_exists(&selection))
                .map_err(|e| e.to_string())?
        }
        "frame_ancestors" => {
            let selection: Vec<u64> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(request.layout.frame_ancestors(&selection))
                .map_err(|e| e.to_string())?
        }
        "push_seam_in_view" => {
            let path: Vec<usize> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let boundary: usize =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let selection: Vec<u64> =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let position: i32 =
                serde_json::from_value(args.get(3).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let metrics: LayoutMetrics =
                serde_json::from_value(args.get(4).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let minimums: Vec<(u64, (i32, i32))> =
                serde_json::from_value(args.get(5).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(
                request
                    .layout
                    .push_seam_in_view(&path, boundary, &selection, position, metrics, &minimums),
            )
            .map_err(|e| e.to_string())?
        }
        "push_seam_to_in_view" => {
            let path: Vec<usize> =
                serde_json::from_value(args.first().ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let boundary: usize =
                serde_json::from_value(args.get(1).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let selection: Vec<u64> =
                serde_json::from_value(args.get(2).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let position: f64 =
                serde_json::from_value(args.get(3).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let metrics: LayoutMetrics =
                serde_json::from_value(args.get(4).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            let minimums: Vec<(u64, (i32, i32))> =
                serde_json::from_value(args.get(5).ok_or("missing argument")?.clone())
                    .map_err(|e| e.to_string())?;
            serde_json::to_value(
                request.layout.push_seam_to_in_view(
                    &path, boundary, &selection, position, metrics, &minimums,
                ),
            )
            .map_err(|e| e.to_string())?
        }
        _ => return Err("unknown policy operation".into()),
    };
    request.layout.validate()?;
    Ok(Response {
        version: VERSION,
        layout: request.layout,
        result,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshot_round_trip_retains_nested_tabs_and_splits() {
        let mut layout = Layout::default();
        layout.insert(7, None, SplitDirection::Right);
        layout.insert_tab(19, Some(&7));
        layout.insert(23, Some(&19), SplitDirection::Below);
        let scene = layout.rectangles_with_tabs(800, 600, 12, 8, 28);
        let request = Request {
            version: VERSION,
            layout,
            method: "rectangles_with_tabs".into(),
            arguments: vec![800.into(), 600.into(), 12.into(), 8.into(), 28.into()],
        };
        let encoded = serde_json::to_vec(&request).unwrap();
        let response = execute(serde_json::from_slice(&encoded).unwrap()).unwrap();
        assert_eq!(
            serde_json::from_value::<LayoutScene<u64>>(response.result).unwrap(),
            scene
        );
        assert_eq!(response.layout.windows(), [7, 19, 23]);
    }
    #[test]
    fn rejects_incompatible_protocol_and_invalid_snapshot() {
        let request = Request {
            version: VERSION + 1,
            layout: Layout::default(),
            method: "probe".into(),
            arguments: vec![],
        };
        assert!(execute(request).is_err());
        for value in [
            serde_json::json!({"root":{"Tabs":{"children":[],"active":0}}}),
            serde_json::json!({"root":{"Tabs":{"children":[{"Window":1}],"active":4}}}),
            serde_json::json!({"root":{"Split":{"direction":"Right","ratio":0.0,"first":{"Window":1},"second":{"Window":2}}}}),
            serde_json::json!({"root":{"Split":{"direction":"Right","ratio":0.5,"first":{"Window":1},"second":{"Window":1}}}}),
        ] {
            let layout: Layout<u64> = serde_json::from_value(value).unwrap();
            assert!(layout.validate().is_err());
        }
    }
}
