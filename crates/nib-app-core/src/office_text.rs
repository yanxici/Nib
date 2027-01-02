use std::path::Path;

use anyhow::Result;

use crate::document::LoadProgress;
use crate::format::{ContainerHint, UnsupportedKind};

/// Plain-text projection extracted from a WPS / Office / OpenDocument / RTF document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtractedDocument {
    pub text: String,
    pub source_kind: UnsupportedKind,
    pub container: ContainerHint,
    pub extension: String,
    pub byte_len: u64,
}

/// Returns true for rich document formats that Nib converts to readable plain text
/// (all WPS, Microsoft Office, OpenDocument, OFD, and RTF formats — excluding PDF & media/binaries).
pub fn is_extractable_document_kind(kind: UnsupportedKind) -> bool {
    matches!(
        kind,
        UnsupportedKind::WpsWriter
            | UnsupportedKind::WpsSpreadsheet
            | UnsupportedKind::WpsPresentation
            | UnsupportedKind::OfdDocument
            | UnsupportedKind::OfficeWord
            | UnsupportedKind::OfficeExcel
            | UnsupportedKind::OfficePowerPoint
            | UnsupportedKind::OpenDocument
            | UnsupportedKind::RtfDocument
    )
}

/// Extracts readable plain text from a WPS / Office / ODF / OFD / RTF file.
/// Returns `Ok(None)` when the document is encrypted or contains no extractable text
/// so callers can gracefully fall back to the unsupported-format card.
pub fn extract_office_text(
    path: &Path,
    kind: UnsupportedKind,
    progress: Option<&LoadProgress>,
) -> Result<Option<ExtractedDocument>> {
    let file = std::fs::File::open(path)?;
    let byte_len = file.metadata()?.len();
    extract_office_text_from_file(file, byte_len, &[], path, kind, progress)
}

pub(crate) fn extract_office_text_from_file(
    mut file: std::fs::File,
    byte_len: u64,
    prefix: &[u8],
    path: &Path,
    kind: UnsupportedKind,
    progress: Option<&LoadProgress>,
) -> Result<Option<ExtractedDocument>> {
    use std::io::Read;
    if !is_extractable_document_kind(kind) || byte_len > INPUT_LIMIT as u64 {
        return Ok(None);
    }
    let total = byte_len as usize;
    let pre_len = prefix.len().min(total);
    let mut header = [0u8; 8];
    let mut header_len = pre_len.min(header.len());
    header[..header_len].copy_from_slice(&prefix[..header_len]);
    let want_header = total.min(header.len());
    if header_len < want_header {
        file.read_exact(&mut header[header_len..want_header])?;
        header_len = want_header;
    }
    let container = if header[..header_len].starts_with(b"PK\x03\x04") {
        ContainerHint::ZipArchive
    } else if header[..header_len].starts_with(crate::format::OLE2) {
        ContainerHint::Ole2Compound
    } else if header[..header_len].starts_with(br"{\rtf") {
        ContainerHint::None
    } else {
        return Ok(None);
    };
    let mut data = vec![0; total];
    let already = if pre_len >= header_len {
        data[..pre_len].copy_from_slice(&prefix[..pre_len]);
        pre_len
    } else {
        data[..header_len].copy_from_slice(&header[..header_len]);
        header_len
    };
    for block in data[already..].chunks_mut(crate::document::STREAM_CHUNK_BYTES) {
        if cancelled(progress) {
            return Ok(None);
        }
        file.read_exact(block)?;
    }
    let text = match container {
        ContainerHint::ZipArchive => package::extract(&data, kind, progress),
        ContainerHint::Ole2Compound => compound::extract(&data, kind, progress),
        ContainerHint::None => rtf::extract(&data, progress),
        _ => return Ok(None),
    };
    let Some(mut text) = text else {
        return Ok(None);
    };
    if text.contains('\x0c') {
        text = text.replace('\x0c', "\n");
    }
    text.truncate(text.trim_end().len());
    if cancelled(progress) || text.len() > LIMIT || !meaningful(&text) {
        return Ok(None);
    }
    Ok(Some(ExtractedDocument {
        text,
        source_kind: kind,
        container,
        byte_len,
        extension: path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase(),
    }))
}

mod compound;
mod package;
mod rtf;

const LIMIT: usize = 32 * 1024 * 1024;
const INPUT_LIMIT: usize = 4 * LIMIT;
type Progress<'a> = Option<&'a LoadProgress>;

fn cancelled(progress: Progress<'_>) -> bool {
    progress.is_some_and(LoadProgress::is_cancelled)
}

fn meaningful(text: &str) -> bool {
    let mut has_content = false;
    for c in text.chars() {
        if c == '\u{fffd}' || (c.is_control() && !matches!(c, '\t' | '\n' | '\r' | '\x0c')) {
            return false;
        }
        if !c.is_whitespace() {
            has_content = true;
        }
    }
    has_content
}

fn word(data: &[u8], pos: usize) -> Option<usize> {
    Some(u16::from_le_bytes(data.get(pos..)?.first_chunk::<2>().copied()?) as usize)
}

fn dword(data: &[u8], pos: usize) -> Option<usize> {
    Some(u32::from_le_bytes(data.get(pos..)?.first_chunk::<4>().copied()?) as usize)
}

fn wide(data: &[u8]) -> Option<String> {
    let (pairs, rest) = data.as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    char::decode_utf16(pairs.iter().copied().map(u16::from_le_bytes))
        .collect::<Result<_, _>>()
        .ok()
}

fn legacy(data: &[u8], codec: &'static encoding_rs::Encoding) -> Option<String> {
    codec
        .decode_without_bom_handling_and_without_replacement(data)
        .map(|s| s.into_owned())
}

fn append(out: &mut String, text: &str) -> Option<()> {
    if text.len() > LIMIT.checked_sub(out.len())? {
        return None;
    }
    out.push_str(text);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{LoadedFile, StreamEvent, load_file, spawn_file_stream};
    use std::io::Write;

    fn check(ext: &str, data: &[u8], expected: Option<&str>) {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("nib-office-{}-{id}.{ext}", std::process::id()));
        std::fs::write(&path, data).unwrap();
        let result = load_file(&path).unwrap();
        let rx = spawn_file_stream(path.clone(), LoadProgress::new(0));
        let event = rx.recv().unwrap();
        assert!(rx.recv().is_err());
        std::fs::remove_file(path).unwrap();
        match (result, event, expected) {
            (LoadedFile::ExtractedText(doc), StreamEvent::ExtractedText(stream), Some(text)) => {
                assert_eq!(doc, stream);
                assert_eq!(doc.text, text, "{ext}");
                assert_eq!(doc.extension, ext);
                assert_eq!(doc.byte_len, data.len() as u64);
            }
            (LoadedFile::Unsupported(info), StreamEvent::Unsupported(stream), None) => {
                assert_eq!(info, stream)
            }
            _ => panic!("unexpected result for {ext}, expected {expected:?}"),
        }
    }

    fn put16(bytes: &mut [u8], offset: usize, value: usize) {
        bytes[offset..offset + 2].copy_from_slice(&(value as u16).to_le_bytes());
    }
    fn put32(bytes: &mut [u8], offset: usize, value: usize) {
        bytes[offset..offset + 4].copy_from_slice(&(value as u32).to_le_bytes());
    }
    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    fn zip(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut data = Vec::new();
        let mut central = Vec::new();
        for (i, &(name, xml)) in parts.iter().enumerate() {
            let mut header = vec![0; 30];
            header[..4].copy_from_slice(b"PK\x03\x04");
            put16(&mut header, 4, 20);
            let packed = if i % 2 == 0 {
                put16(&mut header, 6, 8);
                put16(&mut header, 8, 8);
                let mut deflater =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
                deflater.write_all(xml.as_bytes()).unwrap();
                deflater.finish().unwrap()
            } else {
                xml.as_bytes().to_vec()
            };
            let mut crc = flate2::Crc::new();
            crc.update(xml.as_bytes());
            put32(&mut header, 14, crc.sum() as usize);
            put32(&mut header, 18, packed.len());
            put32(&mut header, 22, xml.len());
            put16(&mut header, 26, name.len());
            let mut entry = vec![0; 46];
            entry[..4].copy_from_slice(b"PK\x01\x02");
            put16(&mut entry, 4, 20);
            entry[6..32].copy_from_slice(&header[4..]);
            put32(&mut entry, 42, data.len());
            central.extend(entry);
            central.extend(name.as_bytes());
            if i % 2 == 0 {
                header[14..26].fill(0)
            }
            data.extend(header);
            data.extend(name.as_bytes());
            data.extend(packed);
            if i % 2 == 0 {
                data.extend(b"PK\x07\x08");
                data.extend(crc.sum().to_le_bytes());
                let end = central.len() - name.len() - 46;
                data.extend(&central[end + 20..end + 28]);
            }
        }
        let mut end = vec![0; 22];
        end[..4].copy_from_slice(b"PK\x05\x06");
        put16(&mut end, 8, parts.len());
        put16(&mut end, 10, parts.len());
        put32(&mut end, 12, central.len());
        put32(&mut end, 16, data.len());
        data.extend(central);
        data.extend(end);
        data
    }

    #[test]
    fn zip_documents() {
        let doc = zip(&[(
            "word/document.xml",
            r#"<w:document xmlns:w="urn:word"><w:p><w:t>中文 &amp; Word</w:t><w:tab/><w:t>A</w:t><w:br/><w:t>B</w:t><w:cr/><w:t>C</w:t></w:p><w:tr><w:tc><w:p><w:t>一</w:t></w:p></w:tc><w:tc><w:p><w:t>二</w:t></w:p></w:tc></w:tr></w:document>"#,
        )]);
        for ext in ["wps", "docx"] {
            check(ext, &doc, Some("中文 & Word\tA\nB\nC\n一\t二"));
        }
        let book = zip(&[
            (
                "xl/worksheets/sheet10.xml",
                r#"<worksheet><row><c t="str"><v>End</v></c></row></worksheet>"#,
            ),
            (
                "xl/worksheets/sheet2.xml",
                r#"<worksheet><row><c t="s"><v>0</v></c><c t="inlineStr"><is><t>测试</t></is></c><c r="D1"><v>42</v></c></row></worksheet>"#,
            ),
            (
                "xl/workbook.xml",
                r#"<workbook><sheets><sheet name="数据"/><sheet name="End &amp; More"/></sheets></workbook>"#,
            ),
            (
                "xl/sharedStrings.xml",
                "<sst><si><r><t>中</t></r><r><t>文</t></r></si></sst>",
            ),
        ]);
        for ext in ["et", "xlsx"] {
            check(
                ext,
                &book,
                Some("=== 数据 ===\n中文\t测试\t\t42\n=== End & More ===\nEnd"),
            );
        }
        let slides = zip(&[
            (
                "ppt/slides/slide10.xml",
                r#"<a:p xmlns:a="urn:a"><a:t>Last</a:t></a:p>"#,
            ),
            (
                "ppt/slides/slide2.xml",
                r#"<a:p xmlns:a="urn:a"><a:t>中文</a:t></a:p>"#,
            ),
        ]);
        for ext in ["dps", "pptx"] {
            check(
                ext,
                &slides,
                Some("--- Slide 2 ---\n中文\n--- Slide 10 ---\nLast"),
            );
        }
        let odt = zip(&[(
            "content.xml",
            r#"<doc xmlns:text="urn:t"><text:h>标题</text:h><text:p>A<text:tab/>B<text:line-break/>中文</text:p></doc>"#,
        )]);
        check("odt", &odt, Some("标题\nA\tB\n中文"));
        let ofd = zip(&[
            (
                "Doc_0/Pages/Page_12/Content.xml",
                r#"<ofd:TextCode xmlns:ofd="urn:o">Page</ofd:TextCode>"#,
            ),
            (
                "Doc_0/Pages/Page_3/Content.xml",
                r#"<ofd:TextCode xmlns:ofd="urn:o">首页</ofd:TextCode>"#,
            ),
        ]);
        check("ofd", &ofd, Some("首页\nPage"));
    }

    #[test]
    fn rejects_empty_encrypted_and_damaged_packages() {
        check("pdf", b"%PDF-1.7\nHello", None);
        check("wps", b"", None);
        check("rtf", br"{\rtf1{\fonttbl Hidden}\par}", None);
        check("pptx", &zip(&[("ppt/slides/slide1.xml", "<p/>")]), None);
        check(
            "xlsx",
            &zip(&[("xl/worksheets/sheet1.xml", "<row/>")]),
            None,
        );
        let mut data = zip(&[("word/document.xml", "<p><t>secret</t></p>")]);
        let offset = dword(&data, data.len() - 6).unwrap();
        data[offset + 8] |= 1;
        check("docx", &data, None);
        data[offset + 8] &= !1;
        put32(&mut data, offset + 24, LIMIT + 1);
        check("docx", &data, None);
        put32(&mut data, offset + 24, 1);
        check("docx", &data, None);
        check("docx", &data[..offset], None);
    }

    #[test]
    fn rtf_destinations_and_multibyte() {
        check("rtf", br"{\rtf1\ansi \'d6\'d0\'ce\'c4}", Some("中文"));
        check("rtf",br"{\rtf1\ansi\ansicpg936{\fonttbl Hidden}{\colortbl Meta}{\stylesheet Gone}{\*\foo Skip}Hello\tab \'d6\'d0\'ce\'c4\par\u20320?\u22909?\line\u-10179?\u-8704?}",Some("Hello\t中文\n你好\n😀"));
    }

    // FAT sector 0, directory 1, MiniFAT 2, root mini stream 3 onwards.
    fn cfb(size: usize, streams: &[(&str, &[u8])]) -> Vec<u8> {
        let end = 0xffff_fffe;
        let mut data = vec![0; size * 4];
        data[..8].copy_from_slice(crate::format::OLE2);
        put16(&mut data, 24, 0x3e);
        put16(&mut data, 26, if size == 512 { 3 } else { 4 });
        put16(&mut data, 28, 0xfffe);
        put16(&mut data, 30, size.trailing_zeros() as usize);
        put16(&mut data, 32, 6);
        put32(&mut data, 40, usize::from(size == 4096));
        put32(&mut data, 44, 1);
        put32(&mut data, 48, 1);
        put32(&mut data, 56, 4096);
        put32(&mut data, 60, 2);
        put32(&mut data, 64, 1);
        put32(&mut data, 68, end);
        data[80..512].fill(255);
        data[size..2 * size].fill(255);
        put32(&mut data, size, 0xffff_fffd);
        put32(&mut data, size + 4, end);
        put32(&mut data, size + 8, end);
        data[3 * size..].fill(255);
        let mut mini = Vec::new();
        let mut entries = streams.to_vec();
        entries.sort_by_key(|(name, _)| name.len());
        for (i, (name, bytes)) in entries.iter().enumerate() {
            let first = mini.len() / 64;
            mini.extend_from_slice(bytes);
            mini.resize(mini.len().next_multiple_of(64), 0);
            for j in first..mini.len() / 64 {
                put32(
                    &mut data,
                    3 * size + 4 * j,
                    if j + 1 == mini.len() / 64 { end } else { j + 1 },
                );
            }
            let offset = size * 2 + (i + 1) * 128;
            put32(&mut data, offset + 116, first);
            put32(&mut data, offset + 120, bytes.len());
            if i == 0 && entries.len() == 2 {
                put32(&mut data, offset + 72, 2);
            }
            assert!(!name.is_empty());
        }
        let root = size * 2;
        put32(&mut data, root + 76, 1);
        put32(&mut data, root + 116, 3);
        put32(&mut data, root + 120, mini.len());
        entries.insert(0, ("Root Entry", &[]));
        for (i, (name, _)) in entries.iter().enumerate() {
            let offset = root + i * 128;
            let name = utf16(name);
            data[offset..offset + name.len()].copy_from_slice(&name);
            put16(&mut data, offset + 64, name.len() + 2);
            data[offset + 66] = if i == 0 { 5 } else { 2 };
            data[offset + 67] = u8::from(i < 2);
            put32(&mut data, offset + 68, 0xffff_ffff);
            if i != 1 || entries.len() < 3 {
                put32(&mut data, offset + 72, 0xffff_ffff);
            }
            if i != 0 {
                put32(&mut data, offset + 76, 0xffff_ffff);
            }
        }
        mini.resize(mini.len().next_multiple_of(size), 0);
        for j in 0..mini.len() / size {
            put32(
                &mut data,
                size + 12 + j * 4,
                if j + 1 == mini.len() / size {
                    end
                } else {
                    j + 4
                },
            );
        }
        data.extend(mini);
        data
    }

    #[test]
    fn fib_pieces_fields_encryption_and_cycles() {
        let mut doc = vec![0; 512];
        put16(&mut doc, 0, 0xa5ec);
        put16(&mut doc, 2, 0xc1);
        put16(&mut doc, 10, 0x204);
        put16(&mut doc, 32, 14);
        put16(&mut doc, 62, 22);
        put16(&mut doc, 152, 93);
        put32(&mut doc, 0x1a6, 33);
        doc.extend(b"Caf\xe9");
        doc.extend(utf16("\r中文\x07\x13code\x14结果\x15"));
        let count = 4 + (doc.len() - 516) / 2;
        put32(&mut doc, 76, count);
        let mut clx = vec![0; 33];
        clx[0] = 2;
        put32(&mut clx, 1, 28);
        put32(&mut clx, 9, 4);
        put32(&mut clx, 13, count);
        put32(&mut clx, 19, 0x4000_0400);
        put32(&mut clx, 27, 516);
        let mut file = cfb(512, &[("WordDocument", &doc), ("1Table", &clx)]);
        check("doc", &file, Some("Café\n中文\t结果"));
        put32(&mut file, 512 + 4, 1);
        check("doc", &file, None);
        put16(&mut doc, 10, 0x304);
        check(
            "doc",
            &cfb(512, &[("WordDocument", &doc), ("1Table", &clx)]),
            None,
        );
        check(
            "wps",
            &cfb(512, &[("WpsDocument", &utf16("中文 WPS 正文"))]),
            Some("中文 WPS 正文"),
        );
        check(
            "wps",
            &cfb(
                512,
                &[
                    ("EncryptedPackage", b"ciphertext"),
                    ("WpsDocument", &utf16("中文 WPS 正文")),
                ],
            ),
            None,
        );
        check("wps", &cfb(512, &[("WpsDocument", &[0xff; 128])]), None);
        for bytes in [
            "金山中文 WPS".as_bytes(),
            &encoding_rs::GB18030.encode("金山中文 WPS").0,
        ] {
            check(
                "wps",
                &cfb(512, &[("WpsDocument", bytes)]),
                Some("金山中文 WPS"),
            );
        }
    }

    #[test]
    fn regular_fat_compressed_word_and_mini_loop() {
        let mut doc = vec![0; 4096];
        put16(&mut doc, 0, 0xa5ec);
        put16(&mut doc, 6, 0x804);
        put32(&mut doc, 76, 4);
        put32(&mut doc, 0x1a6, 21);
        doc[512..516].copy_from_slice(b"\xd6\xd0\xce\xc4");
        let mut table = vec![0; 21];
        table[0] = 2;
        put32(&mut table, 1, 16);
        put32(&mut table, 9, 4);
        put32(&mut table, 15, 0x4000_0400);
        let mut file = cfb(512, &[("0Table", &table), ("WordDocument", b"dummy")]);
        // Replace the dummy stream with eight ordinary FAT sectors.
        put32(&mut file, 1024 + 256 + 116, 4);
        put32(&mut file, 1024 + 256 + 120, 4096);
        for id in 4..12 {
            put32(
                &mut file,
                512 + id * 4,
                if id == 11 { 0xffff_fffe } else { id + 1 },
            );
        }
        file.extend(doc);
        check("doc", &file, Some("中文"));
        put32(&mut file, 1536, 0);
        check("doc", &file, None);
    }

    fn record(id: usize, body: &[u8]) -> Vec<u8> {
        let mut result = vec![0; 4];
        put16(&mut result, 0, id);
        put16(&mut result, 2, body.len());
        result.extend(body);
        result
    }

    #[test]
    fn biff_and_slide_records() {
        let mut book = record(0x85, b"\0\0\0\0\0\0\x04\0List");
        book.extend(record(0xfc, b"\x02\0\0\0\x02\0\0\0\x03\0\0A"));
        let mut continuation = vec![1];
        continuation.extend(utf16("中文"));
        continuation.extend(b"\x03\0\0End");
        book.extend(record(0x3c, &continuation));
        for i in 0..2 {
            let mut cell = vec![0; 10];
            put32(&mut cell, 6, i);
            book.extend(record(0xfd, &cell));
        }
        book.extend(record(0x204, b"\0\0\0\0\0\0\x03\0\0XYZ"));
        check(
            "xls",
            &cfb(4096, &[("Workbook", &book)]),
            Some("=== List ===\nA中文\nEnd\nXYZ"),
        );
        book.extend(record(0x2f, b""));
        check("et", &cfb(512, &[("Book", &book)]), None);
        let mut ppt = Vec::new();
        for (id, bytes) in [(0xfa0, utf16("演示")), (0xfa8, b"Slide".to_vec())] {
            let mut header = vec![0; 8];
            put16(&mut header, 2, id);
            put32(&mut header, 4, bytes.len());
            ppt.extend(header);
            ppt.extend(bytes);
        }
        check(
            "ppt",
            &cfb(512, &[("PowerPoint Document", &ppt)]),
            Some("演示\nSlide"),
        );
    }

    #[test]
    fn form_feed_ppt_cp1252_and_rtf_fixes() {
        assert!(meaningful("page1\x0cpage2"));
        assert!(meaningful("ok\x0c"));
        assert!(!meaningful("bad\x01ok"));

        let mut ppt = Vec::new();
        let bytes = b"\x80\x93hi\x94".to_vec();
        let mut header = vec![0; 8];
        put16(&mut header, 2, 0xfa8);
        put32(&mut header, 4, bytes.len());
        ppt.extend(header);
        ppt.extend(bytes);
        check(
            "ppt",
            &cfb(512, &[("PowerPoint Document", &ppt)]),
            Some("€\u{201c}hi\u{201d}"),
        );

        // Shift-JIS \ansicpg932, ignored \ansicpg0, \<LF>, and huge unused control-word arg.
        check(
            "rtf",
            b"{\\rtf1\\ansi\\ansicpg932\\ansicpg0\\fs99999999999 \\'82\\'a0\\\nOK}",
            Some("あ\nOK"),
        );
        // EUC-KR \ansicpg949 and Big5 \ansicpg950
        check("rtf", b"{\\rtf1\\ansi\\ansicpg949 \\'c7\\'d1}", Some("한"));
        check("rtf", b"{\\rtf1\\ansi\\ansicpg950 \\'a4\\'a4}", Some("中"));
        // Reject out-of-range \u and \bin past EOF.
        check("rtf", br"{\rtf1 \u99999?}", None);
        check("rtf", br"{\rtf1 \bin9999 abc}", None);
    }

    #[test]
    fn ole2_rejects_oversized_name_and_ignores_nested_storage_collision() {
        let mut file = cfb(512, &[("WpsDocument", &utf16("Root WPS Text"))]);
        // Add an unlinked directory entry (not in Root Entry's RB-tree) with colliding name.
        let root_dir_off = 512 * 2;
        let rogue_off = root_dir_off + 2 * 128;
        let name = utf16("WpsDocument");
        file[rogue_off..rogue_off + name.len()].copy_from_slice(&name);
        put16(&mut file, rogue_off + 64, name.len() + 2);
        file[rogue_off + 66] = 2;
        put32(&mut file, rogue_off + 68, 0xffff_ffff);
        put32(&mut file, rogue_off + 72, 0xffff_ffff);
        put32(&mut file, rogue_off + 76, 0xffff_ffff);
        check("wps", &file, Some("Root WPS Text"));

        // Corrupt entry name length (> 64 bytes) must be rejected.
        put16(&mut file, root_dir_off + 128 + 64, 66);
        check("wps", &file, None);
    }

    #[test]
    fn package_nested_odt_rph_rels_missing_sst_and_lowercase_cols() {
        let odt = zip(&[(
            "content.xml",
            r#"<doc xmlns:text="urn:t"><text:p>Before<text:p>Inner</text:p>After</text:p></doc>"#,
        )]);
        check("odt", &odt, Some("BeforeInner\nAfter"));

        let book = zip(&[
            (
                "xl/sharedStrings.xml",
                "<sst><si><t>漢字</t><rPh><t>かんじ</t></rPh></si></sst>",
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet2.xml"/><Relationship Id="rId2" Target="/xl/worksheets/sheet1.xml"/></Relationships>"#,
            ),
            (
                "xl/workbook.xml",
                r#"<workbook xmlns:r="urn:r"><sheets><sheet name="First" r:id="rId1"/><sheet name="Second" r:id="rId2"/></sheets></workbook>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                r#"<worksheet><row><c t="s"><v>99</v></c><c r="c1"><v>7</v></c></row></worksheet>"#,
            ),
            (
                "xl/worksheets/sheet2.xml",
                r#"<worksheet><row><c t="s"><v>0</v></c></row></worksheet>"#,
            ),
        ]);
        check(
            "xlsx",
            &book,
            Some("=== First ===\n漢字\n=== Second ===\n\t\t7"),
        );
    }
}
