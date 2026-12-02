use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::document::{DocumentBackupSnapshot, Encoding, FileStamp, LineEnding};

const BACKUP_RETENTION_DAYS: u64 = 7;
const BACKUP_PER_PATH: usize = 1;
static BACKUP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BackupManifest {
    pub id: String,
    pub original_path: Option<PathBuf>,
    pub encoding: Encoding,
    pub line_ending: LineEnding,
    pub modified_at: u64,
    pub revision: u64,
    pub original_stamp: Option<FileStamp>,
    pub content_file: String,
}

pub struct RecoveredBackup {
    pub id: String,
    pub text: String,
    pub original_path: Option<PathBuf>,
    pub encoding: Encoding,
    pub line_ending: LineEnding,
    pub conflict: bool,
}

enum BackupRequest {
    Write {
        key: String,
        snapshot: DocumentBackupSnapshot,
    },
    Scan,
    DeleteId(String),
    DeleteKey(String),
}

pub enum BackupEvent {
    Recovered(Vec<RecoveredBackup>),
    Error(String),
}

pub struct BackupService {
    requests: Option<Sender<BackupRequest>>,
    events: Receiver<BackupEvent>,
    worker: Option<JoinHandle<()>>,
}

impl BackupService {
    pub fn new() -> Self {
        let directory = backup_dir();
        let (request_tx, request_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let worker = directory.and_then(|directory| {
            thread::Builder::new()
                .name("nib-backup".to_string())
                .spawn(move || worker_loop(directory, request_rx, event_tx))
                .ok()
        });
        Self {
            requests: Some(request_tx),
            events: event_rx,
            worker,
        }
    }

    pub fn request_write(&self, key: String, snapshot: DocumentBackupSnapshot) -> bool {
        self.send(BackupRequest::Write { key, snapshot })
    }

    pub fn request_scan(&self) -> bool {
        self.send(BackupRequest::Scan)
    }

    pub fn delete_id(&self, id: &str) -> bool {
        self.send(BackupRequest::DeleteId(id.to_string()))
    }

    pub fn delete_key(&self, key: &str) -> bool {
        self.send(BackupRequest::DeleteKey(key.to_string()))
    }

    pub fn try_recv(&self) -> Option<BackupEvent> {
        self.events.try_recv().ok()
    }

    fn send(&self, request: BackupRequest) -> bool {
        self.requests
            .as_ref()
            .is_some_and(|requests| requests.send(request).is_ok())
    }
}

impl Drop for BackupService {
    fn drop(&mut self) {
        self.requests.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn worker_loop(directory: PathBuf, requests: Receiver<BackupRequest>, events: Sender<BackupEvent>) {
    let mut written = std::collections::HashMap::<String, u64>::new();
    let mut written_ids = std::collections::HashMap::<String, String>::new();
    while let Ok(request) = requests.recv() {
        match request {
            BackupRequest::Write { key, snapshot } => {
                if written.get(&key) == Some(&snapshot.revision) {
                    continue;
                }
                match write_backup(&directory, &snapshot) {
                    Ok(manifest) => {
                        if let Some(previous) = written_ids.insert(key.clone(), manifest.id.clone())
                        {
                            if previous != manifest.id {
                                let _ = delete_id(&directory, &previous);
                            }
                        }
                        written.insert(key, snapshot.revision);
                    }
                    Err(error) => {
                        let _ = events.send(BackupEvent::Error(error));
                    }
                }
            }
            BackupRequest::Scan => match scan_and_cleanup(&directory) {
                Ok(recovered) => {
                    let _ = events.send(BackupEvent::Recovered(recovered));
                }
                Err(error) => {
                    let _ = events.send(BackupEvent::Error(error));
                }
            },
            BackupRequest::DeleteId(id) => {
                if let Err(error) = delete_id(&directory, &id) {
                    let _ = events.send(BackupEvent::Error(error));
                }
            }
            BackupRequest::DeleteKey(key) => {
                if let Some(id) = written_ids.remove(&key) {
                    if let Err(error) = delete_id(&directory, &id) {
                        let _ = events.send(BackupEvent::Error(error));
                    }
                }
                written.remove(&key);
            }
        }
    }
}

fn write_backup(
    directory: &Path,
    snapshot: &DocumentBackupSnapshot,
) -> Result<BackupManifest, String> {
    fs::create_dir_all(directory).map_err(|error| format!("创建备份目录失败: {error}"))?;
    let id = next_id();
    let content_file = format!("{id}.txt");
    let content_path = directory.join(&content_file);
    let text = snapshot.buffer.text();
    crate::atomic::write_atomic(&content_path, text.as_bytes())?;
    let manifest = BackupManifest {
        id: id.clone(),
        original_path: snapshot.path.clone(),
        encoding: snapshot.encoding,
        line_ending: snapshot.line_ending,
        modified_at: unix_ms(SystemTime::now()),
        revision: snapshot.revision,
        original_stamp: snapshot.stamp,
        content_file,
    };
    crate::atomic::write_atomic(
        &directory.join(format!("{id}.toml")),
        manifest.to_toml().as_bytes(),
    )?;
    Ok(manifest)
}

fn scan_and_cleanup(directory: &Path) -> Result<Vec<RecoveredBackup>, String> {
    if !directory.exists() {
        return Ok(Vec::new());
    }
    let now = unix_ms(SystemTime::now());
    let cutoff = now.saturating_sub(BACKUP_RETENTION_DAYS * 24 * 60 * 60 * 1000);
    let mut manifests = Vec::new();
    for entry in fs::read_dir(directory).map_err(|error| format!("读取备份目录失败: {error}"))?
    {
        let entry = entry.map_err(|error| format!("读取备份项失败: {error}"))?;
        let path = entry.path();
        if path.extension().and_then(|value| value.to_str()) != Some("toml") {
            continue;
        }
        if let Some(manifest) = fs::read_to_string(&path)
            .ok()
            .and_then(|text| BackupManifest::from_toml(&text))
        {
            if manifest.modified_at < cutoff {
                let _ = delete_manifest(directory, &manifest);
            } else {
                manifests.push(manifest);
            }
        }
    }
    manifests.sort_by_key(|manifest| std::cmp::Reverse(manifest.modified_at));
    let mut per_path = std::collections::HashMap::<String, usize>::new();
    let mut recovered = Vec::new();
    for manifest in manifests {
        let key = manifest
            .original_path
            .as_ref()
            .map(|path| path.to_string_lossy().to_lowercase())
            .unwrap_or_else(|| manifest.id.clone());
        let count = per_path.entry(key).or_default();
        *count += 1;
        if *count > BACKUP_PER_PATH {
            let _ = delete_manifest(directory, &manifest);
            continue;
        }
        let content_name = Path::new(&manifest.content_file)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if content_name != manifest.content_file {
            continue;
        }
        let Some(text) = fs::read_to_string(directory.join(content_name)).ok() else {
            continue;
        };
        let actual_stamp = manifest.original_path.as_deref().and_then(file_stamp);
        let conflict = manifest.original_path.is_some()
            && actual_stamp.is_some()
            && !stamps_match(actual_stamp, manifest.original_stamp);
        recovered.push(RecoveredBackup {
            id: manifest.id,
            text,
            original_path: manifest.original_path.filter(|path| path.exists()),
            encoding: manifest.encoding,
            line_ending: manifest.line_ending,
            conflict,
        });
    }
    Ok(recovered)
}

fn delete_id(directory: &Path, id: &str) -> Result<(), String> {
    let manifest_path = directory.join(format!("{id}.toml"));
    let manifest = fs::read_to_string(&manifest_path)
        .ok()
        .and_then(|text| BackupManifest::from_toml(&text));
    match manifest {
        Some(manifest) => delete_manifest(directory, &manifest),
        None => {
            let _ = fs::remove_file(manifest_path);
            let _ = fs::remove_file(directory.join(format!("{id}.txt")));
            Ok(())
        }
    }
}

fn delete_manifest(directory: &Path, manifest: &BackupManifest) -> Result<(), String> {
    let _ = fs::remove_file(directory.join(format!("{}.toml", manifest.id)));
    let _ = fs::remove_file(directory.join(&manifest.content_file));
    Ok(())
}

impl BackupManifest {
    fn to_toml(&self) -> String {
        let original_path = self
            .original_path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (stamp_modified, stamp_len) = self
            .original_stamp
            .map(|stamp| {
                (
                    stamp
                        .modified
                        .map(unix_ms)
                        .map(|value| value.to_string())
                        .unwrap_or_default(),
                    stamp.len,
                )
            })
            .unwrap_or_default();
        format!(
            "id = \"{}\"\noriginal_path = \"{}\"\nencoding = \"{}\"\nline_ending = \"{}\"\nmodified_at = {}\nrevision = {}\nstamp_modified_ms = {}\nstamp_len = {}\ncontent_file = \"{}\"\n",
            escape(&self.id),
            escape(&original_path),
            self.encoding.label(),
            self.line_ending.label(),
            self.modified_at,
            self.revision,
            stamp_modified,
            stamp_len,
            escape(&self.content_file),
        )
    }

    fn from_toml(text: &str) -> Option<Self> {
        let mut id = None;
        let mut original_path = None;
        let mut encoding = None;
        let mut line_ending = None;
        let mut modified_at = None;
        let mut revision = None;
        let mut stamp_modified = None;
        let mut stamp_len = None;
        let mut content_file = None;
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "id" => id = unquote(value),
                "original_path" => original_path = unquote(value).filter(|value| !value.is_empty()),
                "encoding" => encoding = parse_encoding(&unquote(value)?),
                "line_ending" => line_ending = parse_line_ending(&unquote(value)?),
                "modified_at" => modified_at = value.parse().ok(),
                "revision" => revision = value.parse().ok(),
                "stamp_modified_ms" => {
                    stamp_modified = value
                        .parse::<u64>()
                        .ok()
                        .map(|milliseconds| UNIX_EPOCH + Duration::from_millis(milliseconds))
                }
                "stamp_len" => stamp_len = value.parse::<u64>().ok(),
                "content_file" => content_file = unquote(value),
                _ => {}
            }
        }
        Some(Self {
            id: id?,
            original_path: original_path.map(PathBuf::from),
            encoding: encoding?,
            line_ending: line_ending?,
            modified_at: modified_at?,
            revision: revision?,
            original_stamp: Some(FileStamp {
                modified: stamp_modified,
                len: stamp_len?,
            }),
            content_file: content_file?,
        })
    }
}

fn parse_encoding(value: &str) -> Option<Encoding> {
    [
        Encoding::Utf8,
        Encoding::Utf8Bom,
        Encoding::Utf16Le,
        Encoding::Utf16Be,
        Encoding::WindowsAnsi,
        Encoding::Gb18030,
    ]
    .into_iter()
    .find(|encoding| encoding.label() == value)
}

fn parse_line_ending(value: &str) -> Option<LineEnding> {
    [LineEnding::Lf, LineEnding::CrLf, LineEnding::Cr]
        .into_iter()
        .find(|line_ending| line_ending.label() == value)
}

fn unquote(value: &str) -> Option<String> {
    let quoted = value.strip_prefix('"')?.strip_suffix('"')?;
    let mut output = String::with_capacity(quoted.len());
    let mut chars = quoted.chars();
    while let Some(character) = chars.next() {
        if character != '\\' {
            output.push(character);
            continue;
        }
        match chars.next()? {
            '\\' => output.push('\\'),
            '"' => output.push('"'),
            'n' => output.push('\n'),
            'r' => output.push('\r'),
            't' => output.push('\t'),
            other => output.push(other),
        }
    }
    Some(output)
}

fn escape(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => output.push_str("\\\\"),
            '"' => output.push_str("\\\""),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            _ => output.push(character),
        }
    }
    output
}

fn next_id() -> String {
    let counter = BACKUP_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!(
        "{}-{}-{counter}",
        unix_ms(SystemTime::now()),
        std::process::id()
    )
}

fn unix_ms(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let metadata = fs::metadata(path).ok()?;
    Some(FileStamp {
        modified: metadata.modified().ok(),
        len: metadata.len(),
    })
}

fn stamps_match(left: Option<FileStamp>, right: Option<FileStamp>) -> bool {
    let (Some(left), Some(right)) = (left, right) else {
        return left.is_none() && right.is_none();
    };
    if left.len != right.len {
        return false;
    }
    match (left.modified, right.modified) {
        (Some(left), Some(right)) => left
            .duration_since(right)
            .or_else(|_| right.duration_since(left))
            .is_ok_and(|delta| delta <= Duration::from_secs(1)),
        (None, None) => true,
        _ => false,
    }
}

fn backup_dir() -> Option<PathBuf> {
    if let Some(base) = portable_base() {
        return Some(base.join("backup"));
    }
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))?;
    Some(base.join("Nib").join("backup"))
}

pub fn write_replace_backup(source: &Path, bytes: &[u8]) -> Result<PathBuf, String> {
    let Some(directory) = backup_dir() else {
        return Err("没有可用的备份目录".to_string());
    };
    let directory = directory.join("replacements");
    fs::create_dir_all(&directory).map_err(|error| format!("创建替换备份目录失败: {error}"))?;
    let name = source
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let path = directory.join(format!("{name}.{}.bak", next_id()));
    crate::atomic::write_atomic(&path, bytes)?;
    Ok(path)
}

fn portable_base() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let directory = exe.parent()?;
    directory
        .join("portable.ini")
        .is_file()
        .then(|| directory.join("NibData"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;

    fn test_dir(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "nib-backup-{name}-{}-{}",
            std::process::id(),
            BACKUP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn manifest_round_trip_preserves_metadata() {
        let manifest = BackupManifest {
            id: "1-2-3".to_string(),
            original_path: Some(PathBuf::from(r"D:\work\quote\a.txt")),
            encoding: Encoding::Gb18030,
            line_ending: LineEnding::Cr,
            modified_at: 42,
            revision: 9,
            original_stamp: Some(FileStamp {
                modified: Some(UNIX_EPOCH + Duration::from_millis(7)),
                len: 11,
            }),
            content_file: "1-2-3.txt".to_string(),
        };
        assert_eq!(
            BackupManifest::from_toml(&manifest.to_toml()),
            Some(manifest)
        );
    }

    #[test]
    fn writes_scans_and_deletes_a_backup() {
        let directory = test_dir("roundtrip");
        let mut document = Document::from_text("未保存的恢复内容");
        document.move_document_end(false);
        document.insert("!");
        let snapshot = document.backup_snapshot().unwrap();
        let manifest = write_backup(&directory, &snapshot).unwrap();
        let recovered = scan_and_cleanup(&directory).unwrap();
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].text, "未保存的恢复内容!");
        delete_id(&directory, &manifest.id).unwrap();
        assert!(scan_and_cleanup(&directory).unwrap().is_empty());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn keeps_newest_backup_per_path_and_reports_conflicts() {
        let directory = test_dir("retention");
        let target = directory.join("target.txt");
        fs::write(&target, "disk").unwrap();
        let stamp = file_stamp(&target);
        let base = unix_ms(SystemTime::now()).saturating_sub(100);
        let mut ids = Vec::new();
        for index in 0..5 {
            let manifest = BackupManifest {
                id: format!("17000000000{index}-1-{index}"),
                original_path: Some(target.clone()),
                encoding: Encoding::Utf8,
                line_ending: LineEnding::Lf,
                modified_at: base + index,
                revision: index,
                original_stamp: stamp,
                content_file: format!("17000000000{index}-1-{index}.txt"),
            };
            fs::write(
                directory.join(&manifest.content_file),
                format!("revision {index}"),
            )
            .unwrap();
            fs::write(
                directory.join(format!("{}.toml", manifest.id)),
                manifest.to_toml(),
            )
            .unwrap();
            ids.push(manifest.id);
        }
        let recovered = scan_and_cleanup(&directory).unwrap();
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].text, "revision 4");
        assert!(recovered.iter().all(|backup| !backup.conflict));
        assert!(!directory.join(format!("{}.toml", ids[0])).exists());
        assert!(!directory.join(format!("{}.toml", ids[3])).exists());
        fs::write(&target, "changed externally").unwrap();
        let recovered = scan_and_cleanup(&directory).unwrap();
        assert!(recovered.iter().all(|backup| backup.conflict));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn worker_replaces_previous_backup_for_the_same_key() {
        let directory = test_dir("worker-replace");
        let mut document = Document::from_text("");
        document.insert("first");
        let first = document.backup_snapshot().unwrap();
        document.move_document_end(false);
        let _ = document.insert(" second");
        let second = document.backup_snapshot().unwrap();

        let (request_tx, request_rx) = mpsc::channel();
        let (event_tx, _event_rx) = mpsc::channel();
        request_tx
            .send(BackupRequest::Write {
                key: "untitled:1".to_string(),
                snapshot: first,
            })
            .unwrap();
        request_tx
            .send(BackupRequest::Write {
                key: "untitled:1".to_string(),
                snapshot: second,
            })
            .unwrap();
        drop(request_tx);
        worker_loop(directory.clone(), request_rx, event_tx);

        let recovered = scan_and_cleanup(&directory).unwrap();
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].text, "first second");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn recovery_conflict_blocks_original_save_but_allows_save_as() {
        let directory = test_dir("conflict-save");
        let original = directory.join("original.txt");
        let alternate = directory.join("alternate.txt");
        fs::write(&original, "external").unwrap();
        let mut document = Document::from_recovered(
            "recovered",
            Some(original.clone()),
            Encoding::Utf8,
            LineEnding::Lf,
            None,
            true,
        );
        assert!(document.save().is_err());
        assert_eq!(fs::read_to_string(&original).unwrap(), "external");
        document
            .save_as_with(&alternate, Encoding::Utf8, LineEnding::Lf, false)
            .unwrap();
        assert_eq!(fs::read_to_string(&alternate).unwrap(), "recovered");
        assert!(!document.has_recovery_conflict());
        fs::remove_dir_all(directory).unwrap();
    }
}
