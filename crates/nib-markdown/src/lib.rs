pub mod blocks;
pub mod format;
pub mod outline;

pub use blocks::{
    BlockKind, MdBlock, apply_task_toggle, block_index_for_offset, replace_block, split_blocks,
    try_replace_block,
};
pub use format::{
    DocStats, compute_stats, export_standalone_html, insert_table_template, toggle_heading_line,
    wrap_inline,
};
pub use outline::{HeadingItem, extract_outline};
