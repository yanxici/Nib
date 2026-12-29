pub mod document;
pub mod file_tree;
pub mod format;
pub mod fs_ops;
pub mod session;
pub mod settings;

pub use document::{
    ASYNC_LOAD_THRESHOLD_BYTES, DISABLE_SYNTAX_HIGHLIGHT_BYTES, Encoding,
    LARGE_FILE_READ_ONLY_BYTES, LARGE_MARKDOWN_SOURCE_BYTES, LargeMmapFile, LineEnding, LoadPhase,
    LoadProgress, LoadedFile, decode_bytes, decode_bytes_checked, detect_language,
    is_markdown_path, load_file, load_file_with_progress, save_file_atomic,
};
pub use file_tree::{FileEntry, SearchHit, list_directory, search_folder};
pub use format::{
    ContainerHint, HexInspector, HexRow, SNIFF_BYTES_LEN, UnsupportedFileInfo, UnsupportedKind,
    classify_extension, inspect_file, is_likely_unsupported_path, sniff_bytes,
};
pub use fs_ops::{
    NameError, create_dir_in, create_file_in, delete_entry_to_trash, open_with_default_app,
    rename_entry, reveal_in_explorer, validate_entry_name,
};
pub use session::{SessionState, record_recent};
pub use settings::{MotionMode, NibSettings, TextRendering, ViewMode};
