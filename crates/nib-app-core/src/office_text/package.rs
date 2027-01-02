use super::*;
use UnsupportedKind::*;
use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};
use std::collections::HashMap;
use std::io::Read;

struct Entry<'a> {
    name: &'a str,
    method: usize,
    packed: &'a [u8],
    size: usize,
    crc: usize,
}

fn directory<'a>(data: &'a [u8], p: Progress<'_>) -> Option<Vec<Entry<'a>>> {
    let end = (data.len().saturating_sub(65557)..=data.len().checked_sub(22)?)
        .rev()
        .find(|&i| {
            data[i..].starts_with(b"PK\x05\x06") && word(data, i + 20) == Some(data.len() - i - 22)
        })?;
    let count = word(data, end + 10)?;
    let start = dword(data, end + 16)?;
    if dword(data, end + 4)? != 0
        || word(data, end + 8)? != count
        || start.checked_add(dword(data, end + 12)?)? != end
    {
        return None;
    }
    let mut central = data.get(start..end)?;
    let mut entries = Vec::new();
    for _ in 0..count {
        if cancelled(p) || !central.starts_with(b"PK\x01\x02") || word(central, 8)? & 1 != 0 {
            return None;
        }
        let len = word(central, 28)?;
        let name = std::str::from_utf8(central.get(46..46 + len)?).ok()?;
        let method = word(central, 10)?;
        let local = data.get(dword(central, 42)?..start)?;
        if !local.starts_with(b"PK\x03\x04")
            || word(local, 6)? & 1 != 0
            || word(local, 8)? != method
            || word(local, 26)? != len
            || local.get(30..30 + len)? != name.as_bytes()
        {
            return None;
        }
        let packed = local
            .get(30 + len + word(local, 28)?..)?
            .get(..dword(central, 20)?)?;
        entries.push(Entry {
            name,
            method,
            packed,
            size: dword(central, 24)?,
            crc: dword(central, 16)?,
        });
        central = central.get(46 + len + word(central, 30)? + word(central, 32)?..)?;
    }
    central.is_empty().then_some(entries)
}

impl Entry<'_> {
    fn read(&self, budget: &mut usize, p: Progress<'_>) -> Option<Vec<u8>> {
        if self.size > LIMIT || self.packed.len() > INPUT_LIMIT || cancelled(p) {
            return None;
        }
        if self.method == 0 && self.size != self.packed.len() {
            return None;
        }
        *budget = budget.checked_sub(self.size.max(self.packed.len()))?;
        let mut reader: Box<dyn Read + '_> = match self.method {
            0 => Box::new(self.packed),
            8 => Box::new(flate2::read::DeflateDecoder::new(self.packed)),
            _ => return None,
        };
        let initial_cap = if self.method == 0 {
            self.size
        } else {
            self.size.min(self.packed.len().saturating_mul(4).max(4096))
        };
        let mut bytes = Vec::with_capacity(initial_cap);
        let mut crc = flate2::Crc::new();
        let mut chunk = [0u8; 65536];
        while bytes.len() < self.size {
            if cancelled(p) {
                return None;
            }
            let want = (self.size - bytes.len()).min(chunk.len());
            let got = reader.read(&mut chunk[..want]).ok()?;
            if got == 0 {
                return None;
            }
            crc.update(&chunk[..got]);
            bytes.extend_from_slice(&chunk[..got]);
        }
        (reader.read(&mut [0]).ok()? == 0 && crc.sum() as usize == self.crc).then_some(bytes)
    }
}

fn number(name: &str, prefix: &str, suffix: &str) -> Option<u32> {
    name.strip_prefix(prefix)?
        .strip_suffix(suffix)?
        .parse()
        .ok()
}

fn order(name: &str, kind: UnsupportedKind) -> Option<(u32, u32)> {
    match kind {
        OfficeWord | WpsWriter => match name {
            "word/document.xml" => Some((0, 0)),
            _ => number(name, "word/header", ".xml")
                .map(|n| (1, n))
                .or_else(|| number(name, "word/footer", ".xml").map(|n| (2, n))),
        },
        OfficeExcel | WpsSpreadsheet => match name {
            "xl/sharedStrings.xml" => Some((0, 0)),
            "xl/_rels/workbook.xml.rels" => Some((0, 1)),
            "xl/workbook.xml" => Some((1, 0)),
            _ => Some((2, number(name, "xl/worksheets/sheet", ".xml")?)),
        },
        OfficePowerPoint | WpsPresentation => Some((0, number(name, "ppt/slides/slide", ".xml")?)),
        OpenDocument if name == "content.xml" => Some((0, 0)),
        OfdDocument => {
            let (doc, page) = name.split_once("/Pages/")?;
            Some((
                number(doc, "Doc_", "")?,
                number(page, "Page_", "/Content.xml")?,
            ))
        }
        _ => None,
    }
}

pub(super) fn extract(data: &[u8], kind: UnsupportedKind, p: Progress<'_>) -> Option<String> {
    let mut parts: Vec<_> = directory(data, p)?
        .into_iter()
        .filter_map(|entry| Some((order(entry.name, kind)?, entry)))
        .collect();
    parts.sort_by_key(|(key, _)| *key);
    let mut out = String::new();
    let mut book = Book::default();
    let mut budget = INPUT_LIMIT;
    let is_excel = matches!(kind, OfficeExcel | WpsSpreadsheet);
    if is_excel {
        let mut meta_parts = Vec::new();
        let mut sheet_parts = Vec::new();
        for item in parts {
            if item.0.0 < 2 {
                meta_parts.push(item);
            } else {
                sheet_parts.push(item);
            }
        }
        for ((_, _), entry) in meta_parts {
            let bytes = entry.read(&mut budget, p)?;
            if entry.name == "xl/_rels/workbook.xml.rels" {
                parse_workbook_rels(&bytes, &mut book, p)?;
            } else {
                let _ = xml(&bytes, kind, &mut book, p)?;
            }
        }
        if !book.rels.is_empty() && !book.sheet_entries.is_empty() {
            for (idx, (name, rid)) in book.sheet_entries.iter().enumerate() {
                if let Some(target) = book.rels.get(rid) {
                    book.sheet_meta_by_path
                        .entry(target.clone())
                        .or_insert((idx, name.clone()));
                }
            }
            sheet_parts.sort_by_key(|((_, n), entry)| {
                let key = entry.name.to_ascii_lowercase();
                match book.sheet_meta_by_path.get(&key) {
                    Some(&(idx, _)) => (0, idx, *n),
                    None => (1, 0, *n),
                }
            });
        }
        for (sheet, ((_, n), entry)) in sheet_parts.into_iter().enumerate() {
            let bytes = entry.read(&mut budget, p)?;
            let body = xml(&bytes, kind, &mut book, p)?;
            let key = entry.name.to_ascii_lowercase();
            let name = book
                .sheet_meta_by_path
                .get(&key)
                .map(|(_, s)| s.clone())
                .or_else(|| book.names.get(sheet).cloned())
                .unwrap_or_else(|| format!("Sheet{n}"));
            if !body.trim().is_empty() {
                append(&mut out, &format!("=== {name} ===\n"))?;
                append(&mut out, body.trim_end())?;
                append(&mut out, "\n")?;
            }
        }
        return Some(out);
    }
    for ((_, n), entry) in parts {
        let bytes = entry.read(&mut budget, p)?;
        let body = xml(&bytes, kind, &mut book, p)?;
        let title = if matches!(kind, OfficePowerPoint | WpsPresentation) {
            format!("--- Slide {n} ---\n")
        } else {
            String::new()
        };
        if !body.trim().is_empty() {
            append(&mut out, &title)?;
            append(&mut out, body.trim_end())?;
            append(&mut out, "\n")?;
        }
    }
    Some(out)
}

#[derive(Default)]
struct Book {
    names: Vec<String>,
    rels: HashMap<String, String>,
    sheet_entries: Vec<(String, String)>,
    sheet_meta_by_path: HashMap<String, (usize, String)>,
    arena: String,
    string_spans: Vec<(usize, usize)>,
}

fn normalize_rel_target(target: &str) -> Option<String> {
    let clean = target.trim().replace('\\', "/");
    let stripped = clean
        .trim_start_matches('/')
        .strip_prefix("./")
        .unwrap_or_else(|| clean.trim_start_matches('/'));
    if stripped.is_empty() || stripped.split('/').any(|seg| seg == "..") {
        return None;
    }
    let lower = stripped.to_ascii_lowercase();
    if lower.starts_with("xl/") {
        Some(lower)
    } else {
        Some(format!("xl/{lower}"))
    }
}

fn parse_workbook_rels(bytes: &[u8], book: &mut Book, p: Progress<'_>) -> Option<()> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().expand_empty_elements = true;
    loop {
        if cancelled(p) {
            return None;
        }
        match reader.read_event().ok()? {
            Event::Start(tag) if tag.local_name().as_ref() == b"Relationship" => {
                let id = attr(&tag, b"Id")?;
                let target = attr(&tag, b"Target")?;
                if !id.is_empty()
                    && let Some(norm) = normalize_rel_target(&target)
                {
                    if book.rels.len() >= 65536 {
                        return None;
                    }
                    book.rels.insert(id, norm);
                }
            }
            Event::DocType(_) => return None,
            Event::Eof => return Some(()),
            _ => {}
        }
    }
}

impl Book {
    fn push_string(&mut self, s: &str) -> Option<()> {
        if self.string_spans.len() >= 1_000_000 || s.len() > LIMIT.checked_sub(self.arena.len())? {
            return None;
        }
        let start = self.arena.len();
        self.arena.push_str(s);
        self.string_spans.push((start, self.arena.len()));
        Some(())
    }

    fn get_string(&self, idx: usize) -> Option<&str> {
        let &(start, end) = self.string_spans.get(idx)?;
        self.arena.get(start..end)
    }
}

fn attr(tag: &BytesStart<'_>, key: &[u8]) -> Option<String> {
    let Some(value) = tag.try_get_attribute(key).ok()? else {
        return Some(String::new());
    };
    quick_xml::escape::unescape(std::str::from_utf8(&value.value).ok()?)
        .ok()
        .map(|v| v.into_owned())
}

fn xml(bytes: &[u8], kind: UnsupportedKind, book: &mut Book, p: Progress<'_>) -> Option<String> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().expand_empty_elements = true;
    let mut depth = 0usize;
    let mut capture_stack: Vec<usize> = Vec::new();
    let mut rph_depth = 0usize;
    let mut out = String::new();
    let mut value = String::new();
    let mut cell_is_shared = false;
    let mut column = 0usize;
    let excel = matches!(kind, OfficeExcel | WpsSpreadsheet);
    loop {
        if cancelled(p) || depth > 256 || out.len() > LIMIT || value.len() > LIMIT {
            return None;
        }
        let target = if excel { &mut value } else { &mut out };
        match reader.read_event().ok()? {
            Event::Start(tag) => {
                depth += 1;
                if tag.local_name().as_ref() == b"rPh" {
                    rph_depth += 1;
                    continue;
                }
                match (kind, tag.local_name().as_ref()) {
                    (OfficeWord | WpsWriter | OfficePowerPoint | WpsPresentation, b"t")
                    | (OfdDocument, b"TextCode")
                    | (OpenDocument, b"p" | b"h") => {
                        if rph_depth == 0 {
                            capture_stack.push(depth);
                        }
                    }
                    (OfficeWord | WpsWriter | OpenDocument, b"tab") => out.push('\t'),
                    (
                        OfficeWord | WpsWriter | OfficePowerPoint | WpsPresentation,
                        b"br" | b"cr",
                    )
                    | (OpenDocument, b"line-break") => out.push('\n'),
                    (OpenDocument, b"s") if !capture_stack.is_empty() && rph_depth == 0 => {
                        out.push(' ')
                    }
                    (_, b"sheet") if excel => {
                        if book.names.len() >= 65536 {
                            return None;
                        }
                        let name = attr(&tag, b"name")?;
                        let mut rid = String::new();
                        for a in tag.attributes() {
                            let a = a.ok()?;
                            if a.key.as_ref() == b"r:id" || a.key.local_name().as_ref() == b"id" {
                                rid = quick_xml::escape::unescape(
                                    std::str::from_utf8(&a.value).ok()?,
                                )
                                .ok()?
                                .into_owned();
                                break;
                            }
                        }
                        if !rid.is_empty() {
                            book.sheet_entries.push((name.clone(), rid));
                        }
                        book.names.push(name);
                    }
                    (_, b"si") if excel => value.clear(),
                    (_, b"c") if excel => {
                        value.clear();
                        cell_is_shared = false;
                        let mut index = 0usize;
                        let mut seen_t = false;
                        let mut seen_r = false;
                        for a in tag.attributes() {
                            let a = a.ok()?;
                            match a.key.as_ref() {
                                b"t" if !seen_t => {
                                    seen_t = true;
                                    cell_is_shared = a.value.as_ref() == b"s";
                                }
                                b"r" if !seen_r => {
                                    seen_r = true;
                                    index = a
                                        .value
                                        .iter()
                                        .copied()
                                        .take_while(u8::is_ascii_alphabetic)
                                        .try_fold(0usize, |n, b| {
                                            n.checked_mul(26)?.checked_add(
                                                (b.to_ascii_uppercase() - b'A' + 1) as usize,
                                            )
                                        })?;
                                }
                                _ => {}
                            }
                        }
                        let next = index.max(column + 1);
                        if next > 16384 {
                            return None;
                        }
                        let gap = next - column - 1 + usize::from(column != 0);
                        out.extend(std::iter::repeat_n('\t', gap));
                        column = next;
                    }
                    (_, b"t" | b"v") if excel && rph_depth == 0 => {
                        capture_stack.push(depth);
                    }
                    _ => (),
                }
            }
            Event::Text(t) if !capture_stack.is_empty() && rph_depth == 0 => {
                append(target, &t.decode().ok()?)?
            }
            Event::CData(t) if !capture_stack.is_empty() && rph_depth == 0 => {
                append(target, &t.decode().ok()?)?
            }
            Event::GeneralRef(r) if !capture_stack.is_empty() && rph_depth == 0 => {
                let entity = format!("&{};", r.decode().ok()?);
                append(target, &quick_xml::escape::unescape(&entity).ok()?)?;
            }
            Event::End(tag) => {
                if capture_stack.last() == Some(&depth) {
                    capture_stack.pop();
                }
                if tag.local_name().as_ref() == b"rPh" {
                    rph_depth = rph_depth.saturating_sub(1);
                }
                depth = depth.checked_sub(1)?;
                match (kind, tag.local_name().as_ref()) {
                    (OfficeWord | WpsWriter | OfficePowerPoint | WpsPresentation, b"p")
                    | (OpenDocument, b"p" | b"h")
                    | (OfdDocument, b"TextCode") => out.push('\n'),
                    (OfficeWord | WpsWriter, b"tc") | (OpenDocument, b"table-cell") => {
                        if out.ends_with('\n') {
                            out.pop();
                        }
                        out.push('\t');
                    }
                    (OfficeWord | WpsWriter, b"tr") | (OpenDocument, b"table-row") => {
                        if out.ends_with('\t') {
                            out.pop();
                        }
                        out.push('\n');
                    }
                    (_, b"si") if excel => {
                        book.push_string(&value)?;
                        value.clear();
                    }
                    (_, b"c") if excel => {
                        let text = if cell_is_shared && !value.is_empty() {
                            match value.trim().parse::<usize>() {
                                Ok(idx) => book.get_string(idx).unwrap_or(""),
                                Err(_) => "",
                            }
                        } else {
                            &value
                        };
                        append(&mut out, text)?;
                    }
                    (_, b"row") if excel => {
                        out.push('\n');
                        column = 0;
                    }
                    _ => (),
                }
            }
            Event::DocType(_) => return None,
            Event::Eof => return (depth == 0).then_some(out),
            _ => (),
        }
    }
}
