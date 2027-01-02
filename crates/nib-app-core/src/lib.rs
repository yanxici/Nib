pub mod document;
pub mod editor_text;
pub mod file_tree;
pub mod format;
pub mod fs_ops;
pub mod office_text;
pub mod session;
pub mod settings;
pub mod shell_integration;
pub mod updater;

pub use document::{
    ASYNC_LOAD_THRESHOLD_BYTES, DISABLE_SYNTAX_HIGHLIGHT_BYTES, ENCODING_UNREPRESENTABLE_TAG,
    Encoding, FileStamp, LARGE_FILE_READ_ONLY_BYTES, LARGE_MARKDOWN_SOURCE_BYTES, LargeMmapFile,
    LineEnding, LoadPhase, LoadProgress, LoadedFile, STREAM_CHUNK_BYTES, StreamEvent, decode_bytes,
    decode_bytes_checked, detect_language, file_stamp, is_markdown_path, load_file,
    load_file_with_progress, normalize_crlf_in_place, normalize_stream_chunk, save_file_atomic,
    save_file_atomic_chunks, save_file_atomic_chunks_checked,
    save_file_atomic_chunks_checked_stamp, spawn_file_stream, spawn_file_stream_with_limit,
    text_chunks_are_representable_in, text_is_representable_in,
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
pub use office_text::{ExtractedDocument, extract_office_text, is_extractable_document_kind};
pub use session::{SessionState, record_recent};
pub use settings::{MotionMode, NibSettings, TextRendering, ViewMode};
pub use updater::{
    CURRENT_VERSION, CheckOutcome, PreparedUpdate, REPO_NAME, REPO_OWNER, ReleaseAsset,
    ReleaseInfo, UpdateError, auto_check_disabled_by_env, check_latest_release,
    current_install_dir, download_and_verify, installer_update_args, is_portable_install,
    launch_prepared_update,
};
