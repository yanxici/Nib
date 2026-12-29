use super::*;
use UnsupportedKind::*;
use std::collections::{HashMap, HashSet};

const END: usize = 0xffff_fffe;

// CONTINUE starts with an encoding flag only when it interrupts character data.
struct Strings<'a> {
    block: &'a [u8],
    rest: &'a [u8],
}

impl Strings<'_> {
    fn byte(&mut self) -> Option<u8> {
        if self.block.is_empty() {
            if word(self.rest, 0)? != 0x3c {
                return None;
            }
            let size = word(self.rest, 2)?;
            self.block = self.rest.get(4..4 + size)?;
            self.rest = &self.rest[4 + size..];
        }
        let (&b, tail) = self.block.split_first()?;
        self.block = tail;
        Some(b)
    }

    fn integer(&mut self, n: usize) -> Option<usize> {
        let mut value = 0;
        for shift in 0..n {
            value |= (self.byte()? as usize) << (8 * shift);
        }
        Some(value)
    }

    fn string(&mut self, length_bytes: usize) -> Option<String> {
        let count = self.integer(length_bytes)?;
        let flags = self.byte()?;
        let mut width = 1 + (flags & 1) as usize;
        let runs = if flags & 8 != 0 { self.integer(2)? } else { 0 };
        let ext = if flags & 4 != 0 { self.integer(4)? } else { 0 };
        let mut units = Vec::new();
        for _ in 0..count {
            if self.block.is_empty() {
                width = 1 + (self.byte()? & 1) as usize;
            }
            units.push(self.integer(width)? as u16);
        }
        for _ in 0..ext.checked_add(runs * 4)? {
            self.byte()?;
        }
        String::from_utf16(&units).ok()
    }
}

fn biff(mut data: &[u8], p: Progress<'_>) -> Option<String> {
    let mut names = String::new();
    let mut cells = String::new();
    let mut strings = Vec::new();
    let mut has_references = false;
    while data.len() >= 4 {
        if cancelled(p) {
            return None;
        }
        let id = word(data, 0)?;
        let size = word(data, 2)?;
        let body = data.get(4..4 + size)?;
        data = &data[4 + size..];
        match id {
            0x2f => return None, // FILEPASS
            0x85 => {
                let name = Strings {
                    block: body.get(6..)?,
                    rest: data,
                }
                .string(1)?;
                append(&mut names, &format!("=== {name} ===\n"))?;
            }
            0xfc => {
                let count = dword(body, 4)?;
                if count > 1_000_000 || !strings.is_empty() {
                    return None;
                }
                let mut cursor = Strings {
                    block: body.get(8..)?,
                    rest: data,
                };
                for _ in 0..count {
                    if cancelled(p) {
                        return None;
                    }
                    strings.push(cursor.string(2)?);
                }
            }
            0x204 => {
                let label = Strings {
                    block: body.get(6..)?,
                    rest: data,
                }
                .string(2)?;
                append(&mut cells, &label)?;
                append(&mut cells, "\n")?;
            }
            0xfd => {
                has_references = true;
                append(&mut cells, strings.get(dword(body, 6)?)?)?;
                append(&mut cells, "\n")?;
            }
            _ => (),
        }
    }
    if !has_references {
        for s in strings {
            append(&mut cells, &s)?;
            append(&mut cells, "\n")?;
        }
    }
    if !meaningful(&cells) {
        return None;
    }
    append(&mut names, &cells)?;
    Some(names)
}

struct Sectors<'a> {
    bytes: &'a [u8],
    size: usize,
    fat: &'a [u8],
    progress: Progress<'a>,
}

impl Sectors<'_> {
    fn sector(&self, id: usize) -> Option<&[u8]> {
        self.bytes
            .get(id.checked_mul(self.size)?..)?
            .get(..self.size)
    }

    fn chain(&self, mut id: usize, len: Option<usize>) -> Option<Vec<u8>> {
        if len.is_some_and(|n| n > LIMIT) {
            return None;
        }
        if len == Some(0) {
            return Some(Vec::new());
        }
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        while id != END {
            if cancelled(self.progress) || out.len() >= len.unwrap_or(LIMIT) || !seen.insert(id) {
                return None;
            }
            out.extend_from_slice(self.sector(id)?);
            id = dword(self.fat, id.checked_mul(4)?)?;
        }
        if let Some(n) = len {
            if n > out.len() {
                return None;
            }
            out.truncate(n);
        }
        Some(out)
    }
}

pub(super) fn extract(data: &[u8], kind: UnsupportedKind, p: Progress<'_>) -> Option<String> {
    let size = match word(data, 30)? {
        9 => 512,
        12 => 4096,
        _ => return None,
    };
    let mut disk = Sectors {
        bytes: data.get(size..)?,
        size,
        fat: &[],
        progress: p,
    };
    let count = dword(data, 44)?;
    if count > disk.bytes.len() / size {
        return None;
    }
    let mut fat = Vec::new();
    let mut difat = data.get(76..512)?;
    let mut next = dword(data, 68)?;
    let mut used = HashSet::new();
    for i in 0..count {
        if cancelled(p) {
            return None;
        }
        if difat.is_empty() {
            if !used.insert(next) {
                return None;
            }
            let sector = disk.sector(next)?;
            next = dword(sector, size - 4)?;
            difat = &sector[..size - 4];
        }
        let id = dword(difat, 0)?;
        if !used.insert(id) || i >= LIMIT / size {
            return None;
        }
        fat.extend_from_slice(disk.sector(id)?);
        difat = &difat[4..];
    }
    disk.fat = &fat;
    let directory = disk.chain(dword(data, 48)?, None)?;
    let mut streams = HashMap::new();
    let mut root = None;
    for entry in directory.as_chunks::<128>().0 {
        if cancelled(p) {
            return None;
        }
        if !matches!(entry[66], 2 | 5) {
            continue;
        }
        let name = wide(entry.get(..word(entry, 64)?.checked_sub(2)?)?)?.to_ascii_lowercase();
        if name == "encryptedpackage" || name == "encryptioninfo" {
            return None;
        }
        let location = (dword(entry, 116)?, dword(entry, 120)?);
        if entry[66] == 5 {
            root = Some(location)
        } else if streams.insert(name, location).is_some() {
            return None;
        }
    }
    let mini_count = dword(data, 64)?;
    let mini_fat = disk.chain(dword(data, 60)?, Some(mini_count.checked_mul(size)?))?;
    let (start, len) = root?;
    let mini_bytes = disk.chain(start, Some(len))?;
    let mini = Sectors {
        bytes: &mini_bytes,
        size: 64,
        fat: &mini_fat,
        progress: p,
    };
    let cutoff = dword(data, 56)?;
    let read = |name: &str| {
        let &(start, len) = streams.get(name)?;
        let source = if len < cutoff && !mini_fat.is_empty() {
            &mini
        } else {
            &disk
        };
        source.chain(start, Some(len))
    };
    match kind {
        OfficeWord | WpsWriter => {
            let doc = read("worddocument")
                .or_else(|| read("wpsdocument"))
                .or_else(|| read("wps"))
                .or_else(|| read("contents"))?;
            if word(&doc, 0)? == 0xa5ec {
                let flags = word(&doc, 10)?;
                if flags & 0x8100 != 0 {
                    return None;
                }
                let table = read(if flags & 0x200 != 0 {
                    "1table"
                } else {
                    "0table"
                })?;
                word_text(&doc, &table, p)
            } else if kind == WpsWriter {
                wps(&doc, p)
            } else {
                None
            }
        }
        OfficeExcel | WpsSpreadsheet => biff(&read("workbook").or_else(|| read("book"))?, p),
        OfficePowerPoint | WpsPresentation => {
            let mut out = String::new();
            slides(&read("powerpoint document")?, 0, &mut out, p)?;
            Some(out)
        }
        _ => None,
    }
}

fn word_text(doc: &[u8], table: &[u8], p: Progress<'_>) -> Option<String> {
    // FibRgFcLcb97 entry 33, after the two variable-length FIB arrays.
    let long = 34 + word(doc, 32)? * 2;
    let base = long + 4 + word(doc, long)? * 4;
    let index = if word(doc, 32)? == 0 && word(doc, long)? == 0 {
        0x1a2
    } else {
        base + 33 * 8
    };
    let mut clx = table
        .get(dword(doc, index)?..)?
        .get(..dword(doc, index + 4)?)?;
    while clx.first() == Some(&1) {
        if cancelled(p) {
            return None;
        }
        clx = clx.get(3 + word(clx, 1)?..)?;
    }
    if clx.first() != Some(&2) {
        return None;
    }
    let plc = clx.get(5..)?.get(..dword(clx, 1)?)?;
    let bytes = plc.len().checked_sub(4)?;
    if !bytes.is_multiple_of(12) {
        return None;
    }
    let count = bytes / 12;
    let mut text = String::new();
    let mut budget = LIMIT;
    let main = dword(doc, 76)?;
    let chinese = matches!(word(doc, 6)?, 0x0804 | 0x1004);
    for i in 0..count {
        if cancelled(p) {
            return None;
        }
        let first = dword(plc, i * 4)?;
        if main != 0 && first >= main {
            break;
        }
        let last = dword(plc, i * 4 + 4)?;
        let len = if main == 0 { last } else { last.min(main) }.checked_sub(first)?;
        let fc = dword(plc, (count + 1) * 4 + i * 8 + 2)?;
        let offset = fc & 0x3fff_ffff;
        budget = budget.checked_sub(len)?;
        if fc & 0x4000_0000 != 0 {
            let raw = doc.get(offset / 2..)?.get(..len)?;
            let decoded = if chinese {
                legacy(raw, encoding_rs::GB18030)?
            } else if word(doc, 6)? == 0
                && let Some(gb) = legacy(raw, encoding_rs::GB18030)
                && gb
                    .chars()
                    .filter(|c| matches!(c, '\u{4e00}'..='\u{9fff}'))
                    .count()
                    >= 2
            {
                gb
            } else {
                legacy(raw, encoding_rs::WINDOWS_1252)?
            };
            append(&mut text, &decoded)?;
        } else {
            append(
                &mut text,
                &wide(doc.get(offset..)?.get(..len.checked_mul(2)?)?)?,
            )?;
        }
    }
    let mut fields = Vec::new();
    let mut hidden = 0;
    let mut out = String::new();
    for c in text.chars() {
        if cancelled(p) {
            return None;
        }
        match c {
            '\x13' => {
                fields.push(true);
                hidden += 1;
            }
            '\x14' => {
                if let Some(flag) = fields.last_mut() {
                    hidden -= usize::from(std::mem::take(flag));
                }
            }
            '\x15' => hidden -= usize::from(fields.pop().unwrap_or(false)),
            _ if hidden > 0 => (),
            '\r' | '\n' | '\x0b' => out.push('\n'),
            '\x07' | '\t' => out.push('\t'),
            _ if !c.is_control() => out.push(c),
            _ => (),
        }
    }
    Some(out)
}

fn wps(data: &[u8], p: Progress<'_>) -> Option<String> {
    let mut best = String::new();
    let mut best_score = 0;
    for shift in 0..=2 {
        let mut out = String::new();
        let mut run = String::new();
        let mut score = 0;
        let mut record = |c: char| -> Option<()> {
            if c.is_ascii_graphic()
                || matches!(
                    c,
                    ' ' | '\t' | '\u{4e00}'..='\u{9fff}' | '，' | '。' | '！' | '？' | '、'
                )
            {
                append(&mut run, c.encode_utf8(&mut [0; 4]))?;
            } else {
                let letters = run.chars().filter(|c| c.is_alphanumeric()).count();
                let count = run.chars().count();
                let distinct = run.chars().any(|v| !run.starts_with(v));
                // Isolated short runs in random binary data are weak evidence.
                if letters >= 4
                    && letters * 2 >= count
                    && distinct
                    && (matches!(c, '\0' | '\n' | '\r') || letters >= 12)
                {
                    append(&mut out, run.trim())?;
                    append(&mut out, "\n")?;
                    score += letters * if shift < 2 { 2 } else { 1 };
                }
                run.clear();
            }
            Some(())
        };
        if shift < 2 {
            for pair in data[shift..].as_chunks::<2>().0 {
                if cancelled(p) {
                    return None;
                }
                record(char::from_u32(word(pair, 0)? as u32).unwrap_or_default())?;
            }
        } else {
            for part in data.split(|b| *b < 32 && *b != 9) {
                if cancelled(p) {
                    return None;
                }
                if let Some(s) =
                    legacy(part, encoding_rs::UTF_8).or_else(|| legacy(part, encoding_rs::GB18030))
                {
                    for c in s.chars() {
                        record(c)?;
                    }
                    record('\n')?;
                }
            }
        }
        record('\n')?;
        if score > best_score {
            best = out;
            best_score = score;
        }
    }
    Some(best)
}

fn slides(mut data: &[u8], depth: usize, out: &mut String, p: Progress<'_>) -> Option<()> {
    if depth > 64 {
        return None;
    }
    while data.len() >= 8 {
        if data[..8] == [0; 8] {
            break;
        }
        if cancelled(p) {
            return None;
        }
        let size = dword(data, 4)?;
        let body = data.get(8..)?.get(..size)?;
        let text = match word(data, 2)? {
            0xfa0 => wide(body)?,
            0xfa8 => body.iter().map(|&b| char::from(b)).collect(),
            _ => {
                if data[0] & 15 == 15 {
                    slides(body, depth + 1, out, p)?;
                }
                data = &data[8 + size..];
                continue;
            }
        };
        append(out, &text.replace(['\r', '\x0b'], "\n"))?;
        append(out, "\n")?;
        data = &data[8 + size..];
    }
    Some(())
}
