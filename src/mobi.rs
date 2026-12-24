//! Kindle and Mobipocket: MOBI 6, KF8 (AZW3), combined files, and plain PalmDOC.
use crate::book::{Book, Content, Frag, Source, Toc};
use crate::entities::unescape;
use crate::html::{Token, Tokenizer};
use crate::text::cp1252;
use memmap2::Mmap;
use std::collections::HashMap;

fn u16b(d: &[u8], o: usize) -> usize { d.get(o..o + 2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]) as usize) }
fn u32b(d: &[u8], o: usize) -> usize { d.get(o..o + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize) }
const NONE: usize = 0xFFFF_FFFF;

struct Pdb { map: Mmap, offs: Vec<usize> }
impl Pdb {
    fn new(map: Mmap) -> Pdb {
        let n = u16b(&map, 76);
        let mut offs: Vec<usize> = (0..n).map(|i| u32b(&map, 78 + i * 8).min(map.len())).collect();
        offs.push(map.len());
        Pdb { map, offs }
    }
    fn len(&self) -> usize { self.offs.len() - 1 }
    fn rec(&self, i: usize) -> &[u8] {
        if i >= self.len() { return &[] }
        self.map.get(self.offs[i]..self.offs[i + 1]).unwrap_or(&[])
    }
}

fn palmdoc(src: &[u8], out: &mut Vec<u8>) {
    let base = out.len();
    let mut i = 0;
    while i < src.len() {
        let c = src[i] as usize;
        i += 1;
        match c {
            1..=8 => { let e = (i + c).min(src.len()); out.extend_from_slice(&src[i..e]); i = e }
            0..=0x7F => out.push(c as u8),
            0xC0.. => { out.push(b' '); out.push((c ^ 0x80) as u8) }
            _ => {
                let Some(&n) = src.get(i) else { return };
                i += 1;
                let m = (c << 8) | n as usize;
                let (dist, len) = ((m >> 3) & 0x7FF, (m & 7) + 3);
                if dist == 0 || dist > out.len() - base { continue }
                for _ in 0..len { out.push(out[out.len() - dist]) }
            }
        }
    }
}

struct Huff { dict1: Vec<(u32, bool, u32)>, min: [u32; 33], max: [u32; 33], dict: Vec<(Vec<u8>, bool)> }
impl Huff {
    fn new(p: &Pdb, start: usize, count: usize) -> Option<Huff> {
        let h = p.rec(start);
        if !h.starts_with(b"HUFF") { return None }
        let (o1, o2) = (u32b(h, 8), u32b(h, 12));
        let dict1 = (0..256).map(|i| {
            let v = u32b(h, o1 + i * 4) as u32;
            let len = v & 0x1F;
            (len, v & 0x80 != 0, if len == 0 { 0 } else { ((((v >> 8) as u64 + 1) << (32 - len)) - 1) as u32 })
        }).collect();
        let (mut min, mut max) = ([0; 33], [0; 33]);
        for i in 1..=32usize {
            min[i] = ((u32b(h, o2 + (i - 1) * 8) as u64) << (32 - i)) as u32;
            max[i] = (((u32b(h, o2 + (i - 1) * 8 + 4) as u64 + 1) << (32 - i)).wrapping_sub(1)) as u32;
        }
        let mut dict = vec![];
        for r in start + 1..start + count {
            let c = p.rec(r);
            if !c.starts_with(b"CDIC") { return None }
            let (total, bits) = (u32b(c, 8), u32b(c, 12));
            for i in 0..(1usize << bits.min(20)).min(total.saturating_sub(dict.len())) {
                let o = 16 + u16b(c, 16 + i * 2);
                let l = u16b(c, o);
                dict.push((c.get(o + 2..o + 2 + (l & 0x7FFF))?.to_vec(), l & 0x8000 != 0));
            }
        }
        Some(Huff { dict1, min, max, dict })
    }

    fn unpack(&mut self, src: &[u8], out: &mut Vec<u8>, depth: u8) {
        if depth > 32 { return }
        let mut left = src.len() as i64 * 8;
        let word = |p: usize| (0..8).fold(0u64, |a, k| (a << 8) | src.get(p + k).copied().unwrap_or(0) as u64);
        let (mut pos, mut n) = (0, 32i64);
        let mut x = word(0);
        loop {
            if n <= 0 { pos += 4; x = word(pos); n += 32 }
            let code = (x >> n) as u32;
            let (mut len, term, mut max) = self.dict1[(code >> 24) as usize];
            if len == 0 { return }
            if !term {
                while len < 32 && code < self.min[len as usize] { len += 1 }
                max = self.max[len as usize];
            }
            n -= len as i64;
            left -= len as i64;
            if left < 0 { return }
            let r = (max.wrapping_sub(code) >> (32 - len)) as usize;
            let Some((s, done)) = self.dict.get(r) else { return };
            if *done { out.extend_from_slice(s); continue }
            let s = s.clone();
            let mut sub = vec![];
            self.unpack(&s, &mut sub, depth + 1);
            out.extend_from_slice(&sub);
            self.dict[r] = (sub, true);
        }
    }
}

fn trailing(d: &[u8], flags: usize) -> usize {
    let mut n = 0;
    let mut f = flags >> 1;
    while f != 0 {
        if f & 1 != 0 {
            let end = d.len().saturating_sub(n);
            let v = d[end.saturating_sub(4)..end].iter().fold(0usize, |a, &b| ((if b & 0x80 != 0 { 0 } else { a }) << 7) | (b & 0x7F) as usize);
            n += v;
        }
        f >>= 1;
    }
    if flags & 1 != 0 && n < d.len() { n += (d[d.len() - n - 1] & 3) as usize + 1 }
    n.min(d.len())
}

fn varint(d: &[u8], p: &mut usize) -> usize {
    let mut v = 0usize;
    for _ in 0..5 {
        let Some(&b) = d.get(*p) else { break };
        *p += 1;
        v = (v << 7) | (b & 0x7F) as usize;
        if b & 0x80 != 0 { break }
    }
    v
}

type Tags = HashMap<u8, Vec<usize>>;

/// Decodes an INDX table into (name, tags) rows plus its string pool.
fn index(p: &Pdb, start: usize) -> (Vec<(Vec<u8>, Tags)>, HashMap<usize, Vec<u8>>) {
    let h = p.rec(start);
    let mut pool = HashMap::new();
    if !h.starts_with(b"INDX") { return (vec![], pool) }
    let (count, ncx, tagx) = (u32b(h, 24), u32b(h, 52), u32b(h, 4));
    let Some(tx) = h.get(tagx..).filter(|t| t.starts_with(b"TAGX")) else { return (vec![], pool) };
    let ctrl = u32b(tx, 8);
    let table: Vec<&[u8]> = tx.get(12..u32b(tx, 4)).unwrap_or(&[]).chunks_exact(4).collect();
    for i in 0..ncx {
        let r = p.rec(start + count + 1 + i);
        let mut q = 0;
        while q < r.len() {
            let at = q;
            let l = varint(r, &mut q);
            if l == 0 { break }
            pool.insert(i * 0x10000 + at, r.get(q..q + l).unwrap_or(&[]).to_vec());
            q += l;
        }
    }
    let mut rows = vec![];
    for i in 1..=count {
        let r = p.rec(start + i);
        if !r.starts_with(b"INDX") { continue }
        let (idxt, n) = (u32b(r, 20), u32b(r, 24));
        for j in 0..n {
            let s = u16b(r, idxt + 4 + j * 2);
            let e = if j + 1 < n { u16b(r, idxt + 6 + j * 2) } else { idxt };
            let Some(d) = r.get(s..e).filter(|d| !d.is_empty()) else { continue };
            let nl = d[0] as usize;
            let Some(name) = d.get(1..1 + nl) else { continue };
            rows.push((name.to_vec(), row_tags(&d[1 + nl..], ctrl, &table)));
        }
    }
    (rows, pool)
}

fn row_tags(d: &[u8], ctrl: usize, table: &[&[u8]]) -> Tags {
    let (mut c, mut p, mut plan, mut out) = (0, ctrl, vec![], Tags::new());
    for t in table {
        let (tag, per, mask, end) = (t[0], t[1] as usize, t[2], t[3]);
        if end == 1 { c += 1; continue }
        let v = d.get(c).copied().unwrap_or(0) & mask;
        if v == 0 { continue }
        if v == mask && mask.count_ones() > 1 { let b = varint(d, &mut p); plan.push((tag, per, None, b)) }
        else { plan.push((tag, per, Some((v >> mask.trailing_zeros()) as usize), 0)) }
    }
    for (tag, per, n, bytes) in plan {
        let mut v = vec![];
        match n {
            Some(n) => for _ in 0..n * per { v.push(varint(d, &mut p)) },
            None => { let end = (p + bytes).min(d.len()); while p < end { v.push(varint(d, &mut p)) } }
        }
        out.insert(tag, v);
    }
    out
}

fn base32(s: &str) -> usize {
    s.chars().fold(0, |a, c| a.wrapping_mul(32) + c.to_digit(32).unwrap_or(0) as usize)
}

/// Decompresses the text records described by the header at record `base`.
fn text(p: &Pdb, base: usize) -> Result<Vec<u8>, String> {
    let h = p.rec(base);
    let (comp, n) = (u16b(h, 0), u16b(h, 8));
    if u16b(h, 12) != 0 {
        return Err("This Kindle book is copy-protected (DRM). It opens only in Kindle apps.".into())
    }
    let mobi = h.get(16..20) == Some(b"MOBI");
    let flags = if mobi && u32b(h, 20) >= 0xE4 { u16b(h, 0xF2) } else { 0 };
    let mut huff = if comp == 17480 {
        Some(Huff::new(p, base + u32b(h, 0x70), u32b(h, 0x74)).ok_or("This Kindle book is damaged.")?)
    } else { None };
    let mut out = Vec::with_capacity(u32b(h, 4).min(64 << 20));
    for i in 1..=n {
        let r = p.rec(base + i);
        let r = &r[..r.len() - trailing(r, flags)];
        match (comp, &mut huff) {
            (17480, Some(h)) => h.unpack(r, &mut out, 0),
            (2, _) => palmdoc(r, &mut out),
            _ => out.extend_from_slice(r),
        }
    }
    Ok(out)
}

struct Mobi {
    pdb: Pdb, utf8: bool, first_img: usize, text: Vec<u8>,
    /// Byte range of each section within `text`.
    secs: Vec<(usize, usize)>,
    kf8: Option<Kf8>,
}
struct Kf8 { files: Vec<Vec<u8>>, flows: Vec<Vec<u8>>, /// (section, byte offset inside it) per fragment
    frags: Vec<(usize, usize)> }

impl Mobi {
    fn dec(&self, d: &[u8]) -> String { if self.utf8 { String::from_utf8_lossy(d).into_owned() } else { cp1252(d) } }
    fn raw(&self, sec: usize) -> &[u8] {
        match &self.kf8 { Some(k) => &k.files[sec], None => { let (a, b) = self.secs[sec]; &self.text[a..b] } }
    }
    /// Converts an offset in the raw bytes to one in the decoded string.
    fn byte(&self, sec: usize, n: usize) -> Frag { let r = self.raw(sec); Frag::Byte(self.dec(&r[..n.min(r.len())]).len()) }
    fn filepos(&self, n: usize) -> Option<(usize, Frag)> {
        let s = self.secs.partition_point(|r| r.0 <= n).checked_sub(1)?;
        Some((s, self.byte(s, n - self.secs[s].0)))
    }
    fn pos_fid(&self, fid: usize, off: usize) -> Option<(usize, Frag)> {
        let &(sec, at) = self.kf8.as_ref()?.frags.get(fid)?;
        Some((sec, self.byte(sec, at + off)))
    }
}

impl Source for Mobi {
    fn markup(&self, sec: usize) -> (String, bool) { (self.dec(self.raw(sec)), false) }
    fn resource(&self, _: usize, href: &str) -> Option<Vec<u8>> {
        let img = |n: usize| {
            let r = self.pdb.rec(self.first_img + n.checked_sub(1)?);
            (!r.is_empty()).then(|| r.to_vec())
        };
        if let Some(n) = href.strip_prefix("recindex:") { return img(n.trim().parse().ok()?) }
        let clean = href.split('?').next()?;
        if let Some(n) = clean.strip_prefix("kindle:embed:") { return img(base32(n)) }
        if let Some(n) = clean.strip_prefix("kindle:flow:") { return self.kf8.as_ref()?.flows.get(base32(n)).cloned() }
        None
    }
    fn resolve(&self, sec: usize, href: &str) -> Option<(usize, Frag)> {
        if let Some(p) = href.strip_prefix("filepos:") { return self.filepos(p.trim().parse().ok()?) }
        if let Some(p) = href.strip_prefix("kindle:pos:fid:") {
            let (f, o) = p.split_once(":off:")?;
            return self.pos_fid(base32(f), base32(o));
        }
        href.strip_prefix('#').map(|f| (sec, Frag::Id(f.into())))
    }
}

/// Mobipocket 6 is one long HTML stream; page breaks make natural sections.
fn split_pages(t: &[u8]) -> Vec<(usize, usize)> {
    let mut cuts = vec![0];
    for (i, w) in t.windows(14).enumerate() {
        if w[0] == b'<' && w.eq_ignore_ascii_case(b"<mbp:pagebreak") { cuts.push(i) }
    }
    cuts.push(t.len());
    cuts.windows(2).map(|w| (w[0], w[1])).filter(|r| r.0 < r.1).collect()
}

fn build_kf8(p: &Pdb, base: usize, mut raw: Vec<u8>) -> Option<Kf8> {
    let h = p.rec(base);
    let at = |o: usize| { let v = u32b(h, o); if v == NONE { None } else { Some(base + v) } };
    let mut flows = vec![];
    if let Some(f) = at(0xC0).map(|i| p.rec(i)).filter(|f| f.starts_with(b"FDST")) {
        let n = u32b(f, 8);
        let r: Vec<_> = (0..n).map(|i| (u32b(f, 12 + i * 8), u32b(f, 16 + i * 8))).collect();
        flows = r.iter().map(|&(a, b)| raw.get(a..b.min(raw.len())).unwrap_or(&[]).to_vec()).collect();
        if let Some(&(_, e)) = r.first() { raw.truncate(e) }
    }
    let (skels, _) = index(p, at(0xFC)?);
    let (rows, _) = at(0xF8).map(|i| index(p, i)).unwrap_or_default();
    let (mut files, mut frags, mut row) = (vec![], vec![], 0);
    for (_, t) in &skels {
        let count = *t.get(&1)?.first()?;
        let (start, len) = (*t.get(&6)?.first()?, *t.get(&6)?.get(1)?);
        let mut pos = start + len;
        let mut file = raw.get(start..pos.min(raw.len()))?.to_vec();
        for (name, ft) in rows.iter().skip(row).take(count) {
            let ins: usize = std::str::from_utf8(name).ok()?.trim_start_matches('0').parse().unwrap_or(0);
            let flen = *ft.get(&6)?.get(1)?;
            let slice = raw.get(pos..(pos + flen).min(raw.len()))?;
            let at = ins.saturating_sub(start).min(file.len());
            file.splice(at..at, slice.iter().copied());
            frags.push((files.len(), at));
            pos += flen;
        }
        row += count;
        files.push(file);
    }
    (!files.is_empty()).then_some(Kf8 { files, flows, frags })
}

pub fn open(map: Mmap) -> Result<Book, String> {
    let palm_name = cp1252(&map[..32]).trim_matches('\0').replace('_', " ");
    let pdb = Pdb::new(map);
    let h0 = pdb.rec(0);
    let is_mobi = h0.get(16..20) == Some(b"MOBI");
    let (mut title, mut author, mut boundary, mut cover) = (String::new(), String::new(), None, None);
    let utf8 = u32b(h0, 28) == 65001;
    let dec = |d: &[u8]| if utf8 { String::from_utf8_lossy(d).into_owned() } else { cp1252(d) };
    if is_mobi {
        title = h0.get(u32b(h0, 84)..u32b(h0, 84) + u32b(h0, 88)).map_or(String::new(), dec);
        let x = 16 + u32b(h0, 20);
        if u32b(h0, 128) & 0x40 != 0 && h0.get(x..x + 4) == Some(b"EXTH") {
            let mut q = x + 12;
            for _ in 0..u32b(h0, x + 8) {
                let (ty, len) = (u32b(h0, q), u32b(h0, q + 4));
                let Some(v) = h0.get(q + 8..q + len.max(8)) else { break };
                match ty {
                    100 => { if !author.is_empty() { author.push_str(", ") } author.push_str(&dec(v)) }
                    503 => title = dec(v),
                    201 => cover = Some(u32b(v, 0)).filter(|c| *c != NONE).map(|c| format!("recindex:{}", c + 1)),
                    121 => boundary = Some(u32b(v, 0)).filter(|b| *b != NONE && *b != 0),
                    _ => {}
                }
                q += len.max(8);
            }
        }
    }
    let first_img = u32b(h0, 0x6C);
    let version = u32b(h0, 36);
    // Prefer the richer KF8 half of a combined file.
    let base = boundary.filter(|&b| pdb.rec(b).get(16..20) == Some(b"MOBI")).or((is_mobi && version == 8).then_some(0));
    let mut m = Mobi { utf8, first_img, text: vec![], secs: vec![], kf8: None, pdb };
    if let Some(b) = base {
        let raw = text(&m.pdb, b)?;
        m.kf8 = build_kf8(&m.pdb, b, raw);
        if m.kf8.is_some() { m.utf8 = u32b(m.pdb.rec(b), 28) == 65001 }
    }
    let used = if m.kf8.is_some() { base.unwrap() } else {
        m.text = text(&m.pdb, 0)?;
        m.secs = split_pages(&m.text);
        0
    };
    if !is_mobi { // Bare PalmDOC holds plain text.
        let mut b = crate::other::plain(crate::text::decode(&m.text), false);
        b.title = palm_name;
        return Ok(b);
    }
    let weights: Vec<usize> = match &m.kf8 { Some(k) => k.files.iter().map(Vec::len).collect(), None => m.secs.iter().map(|s| s.1 - s.0).collect() };
    let mut toc = read_ncx(&m, used);
    if toc.is_empty() && m.kf8.is_none() { toc = guide_toc(&m) }
    let mut b = Book::new(Content::Reflow(Box::new(m)), weights);
    (b.title, b.author, b.toc, b.cover) = (unescape(&title).into_owned(), author, toc, cover);
    Ok(b)
}

fn read_ncx(m: &Mobi, base: usize) -> Vec<Toc> {
    let h = m.pdb.rec(base);
    let i = u32b(h, 0xF4);
    if i == NONE || u32b(h, 20) < 0xE4 { return vec![] }
    let (rows, pool) = index(&m.pdb, base + i);
    let mut v: Vec<(usize, Toc)> = rows.iter().filter_map(|(_, t)| {
        let get = |k: u8| t.get(&k).and_then(|v| v.first().copied());
        let title = m.dec(pool.get(&get(3)?)?);
        let (sec, frag) = match t.get(&6) { Some(f) if m.kf8.is_some() => m.pos_fid(*f.first()?, *f.get(1)?)?, _ => m.filepos(get(1)?)? };
        Some((get(1).unwrap_or(0), Toc { title: unescape(title.trim()).into_owned(), depth: get(4).unwrap_or(0), sec, frag }))
    }).collect();
    // Rows are stored level by level; reading order is by position, parents first.
    v.sort_by_key(|e| (e.0, e.1.depth));
    v.into_iter().map(|e| e.1).collect()
}

/// Older files have only an in-book contents page, named by the guide.
fn guide_toc(m: &Mobi) -> Vec<Toc> {
    let head = m.dec(&m.text[..m.text.len().min(20_000)]);
    let Some(p) = Tokenizer { s: &head, pos: 0 }.find_map(|t| match t {
        Token::Tag(t) if t.name == "reference" && t.attr("type").is_some_and(|x| x.eq_ignore_ascii_case("toc")) => t.attr("filepos"),
        _ => None }).and_then(|p| p.trim().parse::<usize>().ok()) else { return vec![] };
    let Some((sec, _)) = m.filepos(p) else { return vec![] };
    let page = m.dec(m.raw(sec));
    let (mut out, mut link, mut label) = (vec![], None, String::new());
    for t in (Tokenizer { s: &page, pos: 0 }) {
        match t {
            Token::Text(s, _) => if link.is_some() { label.push_str(&unescape(s)) },
            Token::Tag(t) if t.name == "a" => if t.close {
                if let Some((sec, frag)) = link.take() && !label.trim().is_empty() {
                    out.push(Toc { title: label.trim().to_string(), depth: 0, sec, frag });
                }
            } else { label.clear(); link = t.attr("filepos").and_then(|p| m.filepos(p.trim().parse().ok()?)) },
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn palmdoc_literals_spaces_and_backrefs() {
        let mut o = vec![];
        // "abc", back-reference (distance 3, length 3), space+'d', then a 2-byte literal run
        palmdoc(&[b'a', b'b', b'c', 0x80, 0x18, 0xE4, 2, 0xC3, 0xA9], &mut o);
        assert_eq!(o, b"abcabc d\xC3\xA9");
    }
    #[test] fn trailing_entries() {
        assert_eq!(trailing(b"text\x01\x02\x83", 0b10), 3);
        assert_eq!(trailing(b"text\x00", 1), 1);
    }
    #[test] fn varints_and_base32() {
        let mut p = 0;
        assert_eq!(varint(&[0x04, 0x22, 0x91], &mut p), 0x11111);
        assert_eq!(base32("0010"), 32);
        assert_eq!(base32("00A"), 10);
    }
    #[test] fn pagebreak_split_covers_all_bytes() {
        assert_eq!(split_pages(b"aa<mbp:pagebreak/>bb"), [(0, 2), (2, 20)]);
    }
}
