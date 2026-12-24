//! Character decoding and small string helpers.
use objc2_core_foundation::{CFString, CFStringBuiltInEncodings};

fn decode_cf(d: &[u8], enc: u32) -> Option<String> {
    unsafe { CFString::with_bytes(None, d.as_ptr(), d.len() as isize, enc, false) }.map(|s| s.to_string())
}

pub fn cp1252(d: &[u8]) -> String {
    const HI: [u16; 32] = [0x20AC, 0x81, 0x201A, 0x192, 0x201E, 0x2026, 0x2020, 0x2021, 0x2C6, 0x2030, 0x160, 0x2039,
        0x152, 0x8D, 0x17D, 0x8F, 0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x2DC, 0x2122, 0x161,
        0x203A, 0x153, 0x9D, 0x17E, 0x178];
    d.iter().map(|&b| match b {
        0x80..=0x9F => char::from_u32(HI[(b - 0x80) as usize] as u32).unwrap(),
        _ => b as char,
    }).collect()
}

/// Decodes text of unknown encoding: BOM, then a declared charset, then UTF-8, then Windows-1252.
pub fn decode(d: &[u8]) -> String {
    if let Some(r) = d.strip_prefix(b"\xEF\xBB\xBF") { return String::from_utf8_lossy(r).into_owned() }
    let utf16 = |r: &[u8], be: bool| String::from_utf16_lossy(&r.chunks_exact(2)
        .map(|c| if be { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect::<Vec<_>>());
    if let Some(r) = d.strip_prefix(b"\xFF\xFE") { return utf16(r, false) }
    if let Some(r) = d.strip_prefix(b"\xFE\xFF") { return utf16(r, true) }
    if d.len() > 4 && d[0] == b'<' && d[1] == 0 { return utf16(d, false) }
    if d.len() > 4 && d[0] == 0 && d[1] == b'<' { return utf16(d, true) }
    if let Ok(s) = std::str::from_utf8(d) { return s.to_owned() }
    let head = String::from_utf8_lossy(&d[..d.len().min(1024)]).to_ascii_lowercase();
    let name = ["encoding=", "charset="].iter().find_map(|k| {
        let r = head[head.find(k)? + k.len()..].trim_start_matches(['"', '\'', ' ']);
        Some(r.chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect::<String>())
    });
    match name.as_deref() {
        // Declared UTF-8 with stray bad bytes: keep it UTF-8 rather than garbling everything.
        Some("utf-8" | "utf8") => return String::from_utf8_lossy(d).into_owned(),
        Some("windows-1252" | "iso-8859-1" | "") | None => {}
        Some(n) => {
            let enc = CFString::from_str(n).convert_iana_char_set_name_to_encoding();
            if enc != u32::MAX && let Some(s) = decode_cf(d, enc) { return s }
        }
    }
    let bad = String::from_utf8_lossy(d);
    if bad.matches('\u{FFFD}').count() * 500 < d.len() && d.iter().filter(|b| **b >= 0x80).count() > 50 {
        return bad.into_owned();
    }
    if name.is_none() && let Some(s) = decode_cf(d, CFStringBuiltInEncodings::EncodingUTF8.0) { return s }
    cp1252(d)
}

pub fn percent_decode(s: &str) -> String {
    if !s.contains('%') { return s.to_owned() }
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        if b[i] == b'%' && let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
            out.push(v);
            i += 3;
        } else { out.push(b[i]); i += 1 }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Resolves `href` against the directory of `base`, collapsing `.` and `..`.
pub fn join(base: &str, href: &str) -> String {
    let mut parts: Vec<&str> = if href.starts_with('/') { vec![] }
        else { base.rsplit_once('/').map_or(vec![], |(d, _)| d.split('/').collect()) };
    for p in href.split('/') {
        match p { "" | "." => {} ".." => { parts.pop(); } _ => parts.push(p) }
    }
    parts.join("/")
}

pub fn base64(s: &[u8]) -> Vec<u8> {
    let (mut out, mut acc, mut bits) = (Vec::with_capacity(s.len() * 3 / 4), 0u32, 0);
    for &c in s {
        let v = match c {
            b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62, b'/' | b'_' => 63, b'=' => break, _ => continue,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 { bits -= 8; out.push((acc >> bits) as u8) }
    }
    out
}

/// Sort key that orders "page2" before "page10".
pub fn natural_key(s: &str) -> Vec<(u64, String)> {
    let (mut out, mut num, mut word) = (vec![], String::new(), String::new());
    for c in s.to_lowercase().chars() {
        if c.is_ascii_digit() { num.push(c) } else {
            if !num.is_empty() {
                out.push((0, std::mem::take(&mut word)));
                out.push((num.parse().unwrap_or(u64::MAX), String::new()));
                num.clear();
            }
            word.push(c);
        }
    }
    out.push((0, word));
    if !num.is_empty() { out.push((num.parse().unwrap_or(u64::MAX), String::new())) }
    out
}

/// SVG text that can stand on its own.
pub fn svg_source(d: &[u8]) -> String {
    // Inline SVG inherits its namespaces from the page; a standalone one must declare them.
    let mut s = String::from_utf8_lossy(d).into_owned();
    if !s.contains("xmlns=\"http://www.w3.org/2000/svg\"") && !s.contains("xmlns:svg") {
        if let Some(i) = s.find("<svg") { s.insert_str(i + 4, " xmlns=\"http://www.w3.org/2000/svg\"") }
    }
    if s.contains("xlink:") && !s.contains("xmlns:xlink") {
        if let Some(i) = s.find("<svg") { s.insert_str(i + 4, " xmlns:xlink=\"http://www.w3.org/1999/xlink\"") }
    }
    s
}
