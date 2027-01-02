use super::*;

#[derive(Clone, Copy)]
struct State {
    hidden: bool,
    fallback: usize,
    codec: Option<&'static encoding_rs::Encoding>,
}

fn push_utf16_unit(out: &mut String, pending_high: &mut Option<u16>, unit: u16) -> Option<()> {
    if let Some(high) = pending_high.take() {
        if (0xDC00..=0xDFFF).contains(&unit) {
            let ch = char::decode_utf16([high, unit]).next()?.ok()?;
            return append(out, ch.encode_utf8(&mut [0; 4]));
        }
        return None;
    }
    if (0xD800..=0xDBFF).contains(&unit) {
        *pending_high = Some(unit);
        return Some(());
    }
    let ch = char::from_u32(unit as u32)?;
    append(out, ch.encode_utf8(&mut [0; 4]))
}

fn flush(
    raw: &mut Vec<u8>,
    out: &mut String,
    pending_high: &mut Option<u16>,
    state: State,
) -> Option<()> {
    if !raw.is_empty() {
        if pending_high.is_some() {
            return None;
        }
        let text = if let Some(codec) = state.codec {
            legacy(raw, codec)?
        } else if let Some(text) = legacy(raw, encoding_rs::UTF_8) {
            text
        } else if let Some(text) = legacy(raw, encoding_rs::GB18030)
            && text.chars().any(|c| matches!(c, '\u{4e00}'..='\u{9fff}'))
        {
            text
        } else {
            legacy(raw, encoding_rs::WINDOWS_1252)?
        };
        append(out, &text)?;
        raw.clear();
    }
    Some(())
}

pub(super) fn extract(data: &[u8], p: Progress<'_>) -> Option<String> {
    let mut state = State {
        hidden: false,
        fallback: 1,
        codec: None,
    };
    let mut stack = Vec::new();
    let mut skip = 0;
    let mut raw = Vec::new();
    let mut out = String::new();
    let mut pending_high: Option<u16> = None;
    let mut i = 0;
    while i < data.len() {
        if cancelled(p) || stack.len() > 512 || out.len() + raw.len() > LIMIT {
            return None;
        }
        let byte = data[i];
        i += 1;
        match byte {
            b'{' | b'}' => {
                flush(&mut raw, &mut out, &mut pending_high, state)?;
                skip = 0;
                if byte == b'{' {
                    stack.push(state)
                } else {
                    state = stack.pop()?;
                    if stack.is_empty() {
                        break;
                    }
                }
            }
            b'\r' | b'\n' => (),
            b'\\' => {
                let symbol = *data.get(i)?;
                i += 1;
                if !symbol.is_ascii_alphabetic() {
                    if matches!(symbol, b'\r' | b'\n') {
                        if skip > 0 {
                            skip -= 1;
                        } else if !state.hidden {
                            flush(&mut raw, &mut out, &mut pending_high, state)?;
                            if pending_high.is_some() {
                                return None;
                            }
                            append(&mut out, "\n")?;
                        }
                        continue;
                    }
                    let literal = match symbol {
                        b'\'' => {
                            let pair = std::str::from_utf8(data.get(i..i + 2)?).ok()?;
                            i += 2;
                            Some(u8::from_str_radix(pair, 16).ok()?)
                        }
                        b'\\' | b'{' | b'}' => Some(symbol),
                        b'~' => Some(b' '),
                        b'*' => {
                            state.hidden = true;
                            None
                        }
                        _ => None,
                    };
                    if skip > 0 {
                        skip -= 1
                    } else if let Some(b) = literal
                        && !state.hidden
                    {
                        raw.push(b)
                    }
                    continue;
                }
                flush(&mut raw, &mut out, &mut pending_high, state)?;
                let start = i - 1;
                while data.get(i).is_some_and(u8::is_ascii_alphabetic) {
                    i += 1;
                }
                let name = &data[start..i];
                let number = i;
                if data.get(i) == Some(&b'-') {
                    i += 1;
                }
                while data.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
                let has_arg = i > number;
                let arg: Option<i32> = if has_arg {
                    std::str::from_utf8(&data[number..i])
                        .ok()?
                        .parse::<i32>()
                        .ok()
                } else {
                    Some(0)
                };
                if data.get(i) == Some(&b' ') {
                    i += 1;
                }
                match name {
                    b"bin" => {
                        let count = usize::try_from(arg?).ok()?;
                        let next_i = i.checked_add(count)?;
                        if next_i > data.len() {
                            return None;
                        }
                        i = next_i;
                    }
                    b"fonttbl" | b"colortbl" | b"stylesheet" | b"info" | b"pict" | b"object"
                    | b"fldinst" | b"listtable" | b"listoverridetable" | b"generator" => {
                        state.hidden = true
                    }
                    _ if state.hidden => (),
                    b"ansicpg" => match arg? {
                        0 => (),
                        932 => state.codec = Some(encoding_rs::SHIFT_JIS),
                        936 | 54936 => state.codec = Some(encoding_rs::GB18030),
                        949 => state.codec = Some(encoding_rs::EUC_KR),
                        950 => state.codec = Some(encoding_rs::BIG5),
                        65001 => state.codec = Some(encoding_rs::UTF_8),
                        n if n > 0 => {
                            if let Some(enc) =
                                encoding_rs::Encoding::for_label(format!("windows-{n}").as_bytes())
                            {
                                state.codec = Some(enc);
                            }
                        }
                        _ => (),
                    },
                    b"uc" => state.fallback = usize::try_from(arg?).ok()?,
                    b"u" => {
                        if !has_arg {
                            return None;
                        }
                        let code = arg?;
                        if !(-32768..=65535).contains(&code) {
                            return None;
                        }
                        push_utf16_unit(&mut out, &mut pending_high, code as u16)?;
                        skip = state.fallback;
                    }
                    b"par" | b"line" => {
                        if pending_high.is_some() {
                            return None;
                        }
                        append(&mut out, "\n")?;
                    }
                    b"tab" => {
                        if pending_high.is_some() {
                            return None;
                        }
                        append(&mut out, "\t")?;
                    }
                    _ => (),
                }
            }
            _ if skip > 0 => skip -= 1,
            _ if !state.hidden => raw.push(byte),
            _ => (),
        }
    }
    if !stack.is_empty() || pending_high.is_some() {
        return None;
    }
    Some(out)
}
