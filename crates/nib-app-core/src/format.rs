use std::fs::File;
use std::io::Read;
use std::path::Path;

use anyhow::{Context, Result};

/// Maximum prefix bytes read during fast O(1) format / binary sniffing.
pub const SNIFF_BYTES_LEN: usize = 8192;
pub(crate) const OLE2: &[u8] = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnsupportedKind {
    WpsWriter,
    WpsSpreadsheet,
    WpsPresentation,
    OfdDocument,
    OfficeWord,
    OfficeExcel,
    OfficePowerPoint,
    OpenDocument,
    RtfDocument,
    Pdf,
    Ebook,
    Image,
    Media,
    Archive,
    Executable,
    Database,
    Font,
    Binary,
}

impl UnsupportedKind {
    pub fn badge(self) -> &'static str {
        match self {
            Self::WpsWriter => "WPS",
            Self::WpsSpreadsheet => "ET",
            Self::WpsPresentation => "DPS",
            Self::OfdDocument => "OFD",
            Self::OfficeWord => "DOC",
            Self::OfficeExcel => "XLS",
            Self::OfficePowerPoint => "PPT",
            Self::OpenDocument => "ODF",
            Self::RtfDocument => "RTF",
            Self::Pdf => "PDF",
            Self::Ebook => "BOOK",
            Self::Image => "IMG",
            Self::Media => "MEDIA",
            Self::Archive => "ZIP",
            Self::Executable => "BIN",
            Self::Database => "DB",
            Self::Font => "FONT",
            Self::Binary => "BIN",
        }
    }

    pub fn format_label_zh(self) -> &'static str {
        match self {
            Self::WpsWriter => "WPS 文字文档",
            Self::WpsSpreadsheet => "WPS 表格文档",
            Self::WpsPresentation => "WPS 演示文稿",
            Self::OfdDocument => "OFD 版式文档",
            Self::OfficeWord => "Word 文档",
            Self::OfficeExcel => "Excel 表格",
            Self::OfficePowerPoint => "PowerPoint 演示文稿",
            Self::OpenDocument => "OpenDocument 文档",
            Self::RtfDocument => "RTF 富文本文档",
            Self::Pdf => "PDF 文档",
            Self::Ebook => "电子书文件",
            Self::Image => "图像文件",
            Self::Media => "音视频媒体文件",
            Self::Archive => "压缩归档文件",
            Self::Executable => "可执行程序 / 二进制库",
            Self::Database => "数据库文件",
            Self::Font => "字体文件",
            Self::Binary => "二进制文件",
        }
    }

    pub fn format_label_en(self) -> &'static str {
        match self {
            Self::WpsWriter => "WPS Writer Document",
            Self::WpsSpreadsheet => "WPS Spreadsheet",
            Self::WpsPresentation => "WPS Presentation",
            Self::OfdDocument => "OFD Document",
            Self::OfficeWord => "Word Document",
            Self::OfficeExcel => "Excel Spreadsheet",
            Self::OfficePowerPoint => "PowerPoint Presentation",
            Self::OpenDocument => "OpenDocument File",
            Self::RtfDocument => "Rich Text Document",
            Self::Pdf => "PDF Document",
            Self::Ebook => "E-Book File",
            Self::Image => "Image File",
            Self::Media => "Audio / Video File",
            Self::Archive => "Archive Package",
            Self::Executable => "Executable / Binary Library",
            Self::Database => "Database File",
            Self::Font => "Font File",
            Self::Binary => "Binary File",
        }
    }

    pub fn is_wps(self) -> bool {
        matches!(
            self,
            Self::WpsWriter | Self::WpsSpreadsheet | Self::WpsPresentation | Self::OfdDocument
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContainerHint {
    None,
    Ole2Compound,
    ZipArchive,
    PdfHeader,
    ImageHeader,
    PeExecutable,
    ElfBinary,
    SqliteDatabase,
    BinaryBytes,
}

impl ContainerHint {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::None => "专用二进制格式",
            Self::Ole2Compound => "OLE2 复合文档容器",
            Self::ZipArchive => "ZIP / OOXML 压缩容器",
            Self::PdfHeader => "PDF 二进制文档流",
            Self::ImageHeader => "位图 / 压缩图像数据",
            Self::PeExecutable => "Windows PE 可执行二进制",
            Self::ElfBinary => "ELF 二进制映像",
            Self::SqliteDatabase => "SQLite 数据库格式",
            Self::BinaryBytes => "检测到 NUL 或高频非文本控制字节",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            Self::None => "Proprietary binary format",
            Self::Ole2Compound => "OLE2 Compound Document",
            Self::ZipArchive => "ZIP / OOXML Archive Container",
            Self::PdfHeader => "PDF Binary Stream",
            Self::ImageHeader => "Encoded Image Data",
            Self::PeExecutable => "Windows PE Executable",
            Self::ElfBinary => "ELF Binary Image",
            Self::SqliteDatabase => "SQLite Database",
            Self::BinaryBytes => "Detected NUL or non-text control bytes",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsupportedFileInfo {
    pub kind: UnsupportedKind,
    pub container: ContainerHint,
    pub extension: String,
    pub byte_len: u64,
    pub header_hex: String,
}

fn ext_in(ext: &str, candidates: &[&str]) -> bool {
    candidates.iter().any(|c| ext.eq_ignore_ascii_case(c))
}

/// Fast extension-only classification used by file tree badges and pre-checks.
pub fn classify_extension(path: &Path) -> Option<UnsupportedKind> {
    let ext = path.extension().and_then(|e| e.to_str())?;
    if ext_in(ext, &["wps", "wpt"]) {
        Some(UnsupportedKind::WpsWriter)
    } else if ext_in(ext, &["et", "ett"]) {
        Some(UnsupportedKind::WpsSpreadsheet)
    } else if ext_in(ext, &["dps", "dpt"]) {
        Some(UnsupportedKind::WpsPresentation)
    } else if ext.eq_ignore_ascii_case("ofd") {
        Some(UnsupportedKind::OfdDocument)
    } else if ext_in(ext, &["doc", "docx", "dot", "dotx", "docm", "dotm"]) {
        Some(UnsupportedKind::OfficeWord)
    } else if ext_in(
        ext,
        &[
            "xls", "xlsx", "xlsm", "xlsb", "xlt", "xltx", "xltm", "xla", "xlam",
        ],
    ) {
        Some(UnsupportedKind::OfficeExcel)
    } else if ext_in(
        ext,
        &[
            "ppt", "pptx", "pptm", "pps", "ppsx", "ppsm", "pot", "potx", "potm",
        ],
    ) {
        Some(UnsupportedKind::OfficePowerPoint)
    } else if ext_in(
        ext,
        &[
            "odt", "ods", "odp", "odg", "odb", "odf", "odm", "ott", "ots", "otp", "otg",
        ],
    ) {
        Some(UnsupportedKind::OpenDocument)
    } else if ext.eq_ignore_ascii_case("rtf") {
        Some(UnsupportedKind::RtfDocument)
    } else if ext.eq_ignore_ascii_case("pdf") {
        Some(UnsupportedKind::Pdf)
    } else if ext_in(ext, &["epub", "mobi", "azw", "azw3", "kfx", "djvu"]) {
        Some(UnsupportedKind::Ebook)
    } else if ext_in(
        ext,
        &[
            "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "tif", "tiff", "psd", "heic",
            "heif", "avif",
        ],
    ) {
        Some(UnsupportedKind::Image)
    } else if ext_in(
        ext,
        &[
            "mp3", "wav", "flac", "ogg", "m4a", "aac", "wma", "mp4", "mkv", "avi", "mov", "webm",
            "wmv", "flv", "opus", "mpeg", "mpg", "m4v",
        ],
    ) {
        Some(UnsupportedKind::Media)
    } else if ext_in(
        ext,
        &[
            "zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "zst", "iso", "dmg", "msi", "cab",
            "jar", "apk",
        ],
    ) {
        Some(UnsupportedKind::Archive)
    } else if ext_in(
        ext,
        &[
            "exe", "dll", "so", "dylib", "sys", "pdb", "obj", "lib", "o", "a", "wasm", "class",
            "pyc", "pyo",
        ],
    ) {
        Some(UnsupportedKind::Executable)
    } else if ext_in(ext, &["sqlite", "sqlite3", "db", "mdb", "accdb"]) {
        Some(UnsupportedKind::Database)
    } else if ext_in(ext, &["ttf", "otf", "woff", "woff2", "ttc"]) {
        Some(UnsupportedKind::Font)
    } else {
        None
    }
}

pub fn is_likely_unsupported_path(path: &Path) -> bool {
    classify_extension(path).is_some()
}

pub fn format_header_hex(sample: &[u8]) -> String {
    sample
        .iter()
        .take(16)
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// If `bytes[idx..]` starts a valid ANSI CSI escape sequence (`ESC [` params intermediate final),
/// returns the index immediately after the sequence so control-byte sniffers ignore terminal styling.
pub(crate) fn skip_ansi_escape(bytes: &[u8], idx: usize) -> Option<usize> {
    if bytes.get(idx) != Some(&0x1B) || bytes.get(idx + 1) != Some(&b'[') {
        return None;
    }
    let mut i = idx + 2;
    while i < bytes.len() && (0x30..=0x3F).contains(&bytes[i]) {
        i += 1;
    }
    while i < bytes.len() && (0x20..=0x2F).contains(&bytes[i]) {
        i += 1;
    }
    if i < bytes.len() && (0x40..=0x7E).contains(&bytes[i]) {
        Some(i + 1)
    } else if i == bytes.len() && i - idx <= 64 {
        Some(i)
    } else {
        None
    }
}

/// Inspects a sample byte prefix and extension to decide whether the file is unsupported/binary.
pub fn sniff_bytes(path: &Path, sample: &[u8], byte_len: u64) -> Option<UnsupportedFileInfo> {
    use UnsupportedKind as Kind;
    let sample = &sample[..sample.len().min(SNIFF_BYTES_LEN)];
    let mut container = detect_container_hint(sample);
    let kind = if let Some(kind) = classify_extension(path) {
        kind
    } else {
        match container {
            ContainerHint::Ole2Compound => Kind::Binary,
            ContainerHint::ZipArchive => Kind::Archive,
            ContainerHint::PdfHeader => Kind::Pdf,
            ContainerHint::ImageHeader => Kind::Image,
            ContainerHint::PeExecutable | ContainerHint::ElfBinary => Kind::Executable,
            ContainerHint::SqliteDatabase => Kind::Database,
            ContainerHint::BinaryBytes => Kind::Binary,
            ContainerHint::None
                if sample.starts_with(b"Rar!\x1a\x07")
                    || sample.starts_with(b"7z\xbc\xaf\x27\x1c")
                    || sample.starts_with(b"\x1f\x8b") =>
            {
                Kind::Archive
            }
            ContainerHint::None => {
                if sample.starts_with(b"\xff\xfe")
                    || sample.starts_with(b"\xfe\xff")
                    || sample.starts_with(b"\xef\xbb\xbf")
                    || (byte_len.is_multiple_of(2)
                        && crate::document::detect_bomless_utf16(
                            sample,
                            byte_len > sample.len() as u64,
                        )
                        .is_some())
                {
                    return None;
                }
                let mut controls = 0usize;
                let mut has_nul = false;
                let mut i = 0usize;
                while i < sample.len() {
                    if let Some(next) = skip_ansi_escape(sample, i) {
                        i = next;
                        continue;
                    }
                    let b = sample[i];
                    if b == 0 {
                        has_nul = true;
                        break;
                    }
                    if matches!(b, 1..=8 | 14..=31 | 127) {
                        controls += 1;
                    }
                    i += 1;
                }
                if !has_nul && (sample.len() < 32 || controls * 100 <= sample.len() * 8) {
                    return None;
                }
                container = ContainerHint::BinaryBytes;
                Kind::Binary
            }
        }
    };
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    Some(UnsupportedFileInfo {
        kind,
        container,
        extension,
        byte_len,
        header_hex: format_header_hex(sample),
    })
}

fn is_bmp_header(sample: &[u8]) -> bool {
    if !sample.starts_with(b"BM") || sample.len() < 18 {
        return false;
    }
    // Reserved bytes 6..10 must be zero and DIB header size at 14..18 must be standard.
    if sample[6..10] != [0, 0, 0, 0] {
        return false;
    }
    let dib_size = u32::from_le_bytes([sample[14], sample[15], sample[16], sample[17]]);
    matches!(dib_size, 12 | 40 | 52 | 56 | 64 | 108 | 124)
}

fn is_pe_header(sample: &[u8]) -> bool {
    if !sample.starts_with(b"MZ") || sample.len() < 64 {
        return false;
    }
    let pe_offset = u32::from_le_bytes([sample[60], sample[61], sample[62], sample[63]]) as usize;
    if pe_offset >= 64
        && pe_offset
            .checked_add(4)
            .is_some_and(|end| sample.get(pe_offset..end) == Some(b"PE\0\0"))
    {
        return true;
    }
    sample[..64].contains(&0)
}

fn detect_container_hint(sample: &[u8]) -> ContainerHint {
    if sample.starts_with(OLE2) {
        ContainerHint::Ole2Compound
    } else if sample.starts_with(&[0x50, 0x4B, 0x03, 0x04])
        || sample.starts_with(&[0x50, 0x4B, 0x05, 0x06])
    {
        ContainerHint::ZipArchive
    } else if sample.starts_with(b"%PDF-") {
        ContainerHint::PdfHeader
    } else if sample.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) {
        ContainerHint::BinaryBytes
    } else if sample.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
        || sample.starts_with(&[0xFF, 0xD8, 0xFF])
        || sample.starts_with(b"GIF87a")
        || sample.starts_with(b"GIF89a")
        || is_bmp_header(sample)
        || (sample.starts_with(b"RIFF") && sample.get(8..12) == Some(b"WEBP"))
    {
        ContainerHint::ImageHeader
    } else if is_pe_header(sample) {
        ContainerHint::PeExecutable
    } else if sample.starts_with(&[0x7F, b'E', b'L', b'F']) {
        ContainerHint::ElfBinary
    } else if sample.starts_with(b"SQLite format 3\0") {
        ContainerHint::SqliteDatabase
    } else {
        ContainerHint::None
    }
}

/// Fast O(1) file inspection reading at most `SNIFF_BYTES_LEN` bytes.
pub fn inspect_file(path: &Path) -> Result<Option<UnsupportedFileInfo>> {
    let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let byte_len = file.metadata()?.len();
    let mut buf = Vec::with_capacity(byte_len.min(SNIFF_BYTES_LEN as u64) as usize);
    file.take(SNIFF_BYTES_LEN as u64).read_to_end(&mut buf)?;
    Ok(sniff_bytes(path, &buf, byte_len))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HexRow {
    pub offset: String,
    pub hex: String,
    pub ascii: String,
}

/// Zero-hang read-only virtualized Hex + ASCII inspector for unsupported/binary files.
pub struct HexInspector {
    backing: crate::document::FileBacking,
}

impl HexInspector {
    pub fn open(path: &Path) -> Result<Self> {
        let backing = crate::document::FileBacking::open(path)?;
        Ok(Self { backing })
    }

    pub fn byte_len(&self) -> usize {
        self.backing.len()
    }

    pub fn row_count(&self) -> usize {
        self.byte_len().div_ceil(16)
    }

    pub fn format_row(&self, row: usize) -> HexRow {
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        let start = row.saturating_mul(16);
        let mut buf = [0u8; 16];
        let slice = self.backing.read_into(start, &mut buf);
        let offset = format!("{start:08X}");
        let mut hex = String::with_capacity(49);
        let mut ascii = String::with_capacity(16);
        for i in 0..16 {
            if i == 8 {
                hex.push(' ');
            }
            if i > 0 {
                hex.push(' ');
            }
            if let Some(&b) = slice.get(i) {
                hex.push(HEX[(b >> 4) as usize] as char);
                hex.push(HEX[(b & 0x0F) as usize] as char);
                ascii.push(if (0x20..=0x7E).contains(&b) {
                    b as char
                } else {
                    '.'
                });
            } else {
                hex.push_str("  ");
            }
        }
        HexRow { offset, hex, ascii }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures_identify_extensionless_files() {
        use UnsupportedKind::*;
        let mut bmp = [0u8; 26];
        bmp[0..2].copy_from_slice(b"BM");
        bmp[14..18].copy_from_slice(&40u32.to_le_bytes());

        let mut pe = [0u8; 68];
        pe[0..2].copy_from_slice(b"MZ");
        pe[60..64].copy_from_slice(&64u32.to_le_bytes());
        pe[64..68].copy_from_slice(b"PE\0\0");

        for (bytes, expected) in [
            (b"PK\x03\x04".as_slice(), Archive),
            (b"Rar!\x1a\x07\x00", Archive),
            (b"7z\xbc\xaf\x27\x1c", Archive),
            (b"\x1f\x8b\x08", Archive),
            (b"%PDF-1.7", Pdf),
            (b"GIF89a", Image),
            (b"\xff\xd8\xff", Image),
            (bmp.as_slice(), Image),
            (pe.as_slice(), Executable),
            (b"\x7fELF", Executable),
            (b"SQLite format 3\0", Database),
        ] {
            let info = sniff_bytes(Path::new("file"), bytes, bytes.len() as u64).unwrap();
            assert_eq!(info.kind, expected);
        }

        // Plain extensionless text starting with "BM" or "MZ" must NOT be misclassified.
        for text in [
            b"BM25 ranking algorithm notes\nline two\n".as_slice(),
            b"MZ personal journal entry without extension\n",
            b"GIF8 notes about vintage graphics formats\n",
        ] {
            assert!(
                sniff_bytes(Path::new("NOTES"), text, text.len() as u64).is_none(),
                "plain text should not be flagged as binary"
            );
        }

        // UTF-32 LE BOM must be rejected as binary before UTF-16 LE BOM matching.
        let utf32_le = b"\xff\xfe\x00\x00A\x00\x00\x00";
        let info = sniff_bytes(Path::new("u32.txt"), utf32_le, utf32_le.len() as u64).unwrap();
        assert_eq!(info.kind, Binary);
        assert_eq!(info.container, ContainerHint::BinaryBytes);

        // PE header offset near usize::MAX must not overflow.
        let mut bad_pe = [b'x'; 64];
        bad_pe[0..2].copy_from_slice(b"MZ");
        bad_pe[60..64].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(sniff_bytes(Path::new("notes.txt"), &bad_pe, bad_pe.len() as u64).is_none());

        // ANSI-colored logs must not be flagged as binary.
        let ansi_log = b"\x1b[1;31mERROR\x1b[0m\n".repeat(16);
        assert!(sniff_bytes(Path::new("app.log"), &ansi_log, ansi_log.len() as u64).is_none());
    }
}
