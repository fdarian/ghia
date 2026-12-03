//! DOM/CSS layout rules that sit between the retained tree and GPUI's
//! element builders. `renderer.rs` only calls into these.

pub(crate) mod anchor_size;
pub mod aspect_ratio;
pub(crate) mod box_generation;
pub(crate) mod box_root;
pub(crate) mod container;
pub(crate) mod collapse;
pub(crate) mod collapsed_build;
pub(crate) mod containing_block;
pub(crate) mod content_visibility;
pub(crate) mod contents;
pub(crate) mod cull;
pub(crate) mod display;
pub(crate) mod generated;
pub mod grid;
pub mod grid_values;
pub(crate) mod list_marker;
pub(crate) mod list_marker_paint;
pub(crate) mod order;
#[cfg(test)]
mod row_root_tests;
pub(crate) mod stacking;
pub(crate) mod style;
pub(crate) mod table;
pub(crate) mod table_grid;
