//! Client protocol sizing uses reloadable desktop policy.
use crate::policy::behavior::query;
use fractal_core::desktop::{ConfigureSize, LayoutMinimum};
pub(crate) fn layout_minimum(client: (i32, i32), border: i32) -> (i32, i32) {
    query(LayoutMinimum { client, border })
}
pub(crate) fn configure_size(
    requested: (i32, i32),
    minimum: (i32, i32),
    maximum: (i32, i32),
    output: (i32, i32),
) -> (i32, i32) {
    query(ConfigureSize {
        requested,
        minimum,
        maximum,
        output,
    })
}
