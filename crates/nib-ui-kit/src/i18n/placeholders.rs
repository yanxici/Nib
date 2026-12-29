use std::collections::BTreeSet;

pub fn is_valid_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub fn names(template: &str) -> Result<BTreeSet<String>, String> {
    let mut out = BTreeSet::new();
    let bytes = template.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                i += 2;
                continue;
            }
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end] != b'}' {
                end += 1;
            }
            if end >= bytes.len() {
                return Err("unclosed `{` placeholder".into());
            }
            let name = &template[start..end];
            if !is_valid_ident(name) {
                return Err(format!("invalid placeholder name `{name}`"));
            }
            out.insert(name.to_owned());
            i = end + 1;
        } else if bytes[i] == b'}' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'}' {
                i += 2;
                continue;
            }
            return Err("unmatched `}`".into());
        } else {
            i += 1;
        }
    }
    Ok(out)
}
