use super::*;

#[derive(Clone, Copy)]
struct State {
    hidden: bool,
    fallback: usize,
    codec: Option<&'static encoding_rs::Encoding>,
}

fn flush(raw: &mut Vec<u8>, units: &mut Vec<u16>, state: State) -> Option<()> {
    if !raw.is_empty() {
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
        units.extend(text.encode_utf16());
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
    let mut units = Vec::new();
    let mut i = 0;
    while i < data.len() {
        if cancelled(p) || stack.len() > 512 || units.len() + raw.len() > LIMIT {
            return None;
        }
        let byte = data[i];
        i += 1;
        match byte {
            b'{' | b'}' => {
                flush(&mut raw, &mut units, state)?;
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
                flush(&mut raw, &mut units, state)?;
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
                let arg = if i > number {
                    std::str::from_utf8(&data[number..i])
                        .ok()?
                        .parse::<i32>()
                        .ok()?
                } else {
                    0
                };
                if data.get(i) == Some(&b' ') {
                    i += 1;
                }
                match name {
                    b"bin" => {
                        i = i.checked_add(usize::try_from(arg).ok()?)?;
                    }
                    b"fonttbl" | b"colortbl" | b"stylesheet" | b"info" | b"pict" | b"object"
                    | b"fldinst" | b"listtable" | b"listoverridetable" | b"generator" => {
                        state.hidden = true
                    }
                    _ if state.hidden => (),
                    b"ansicpg" => {
                        state.codec = Some(match arg {
                            936 | 54936 => encoding_rs::GB18030,
                            65001 => encoding_rs::UTF_8,
                            n => {
                                encoding_rs::Encoding::for_label(format!("windows-{n}").as_bytes())?
                            }
                        })
                    }
                    b"uc" => state.fallback = usize::try_from(arg).ok()?,
                    b"u" => {
                        units.push(arg as u16);
                        skip = state.fallback;
                    }
                    b"par" | b"line" => units.push(10),
                    b"tab" => units.push(9),
                    _ => (),
                }
            }
            _ if skip > 0 => skip -= 1,
            _ if !state.hidden => raw.push(byte),
            _ => (),
        }
    }
    if !stack.is_empty() {
        return None;
    }
    String::from_utf16(&units).ok()
}
