//! Minimal, tolerant ZIP reader over a memory-mapped file.
use memmap2::Mmap;
use std::collections::HashMap;

struct Entry { method: u16, csize: usize, usize_: usize, header: usize }

pub struct Zip { map: Mmap, entries: HashMap<String, Entry>, lower: HashMap<String, String>, pub names: Vec<String> }

pub fn u16le(d: &[u8], o: usize) -> usize { d.get(o..o + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]) as usize) }
pub fn u32le(d: &[u8], o: usize) -> usize {
    d.get(o..o + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
}
fn u64le(d: &[u8], o: usize) -> usize { u32le(d, o) | (u32le(d, o + 4) << 32) }

/// Refuse to inflate a single entry beyond this; guards against zip bombs.
const MAX_ENTRY: usize = 512 << 20;

impl Zip {
    pub fn open(map: Mmap) -> Result<Zip, String> {
        let mut z = Zip { map, entries: HashMap::new(), lower: HashMap::new(), names: vec![] };
        if !z.read_central() || z.entries.is_empty() { z.scan_local() }
        if z.entries.is_empty() { return Err("This file is damaged: it is not a readable archive.".into()) }
        for n in &z.names { z.lower.insert(n.to_lowercase(), n.clone()); }
        Ok(z)
    }

    fn insert(&mut self, name: &[u8], e: Entry) {
        let name = String::from_utf8_lossy(name).replace('\\', "/");
        if name.ends_with('/') { return }
        if self.entries.insert(name.clone(), e).is_none() { self.names.push(name) }
    }

    fn read_central(&mut self) -> bool {
        let d = &self.map[..];
        if d.len() < 22 { return false }
        let from = d.len().saturating_sub(66_000);
        let Some(eo) = (from..=d.len() - 22).rev().find(|&i| d[i..].starts_with(b"PK\x05\x06")) else { return false };
        let (mut count, mut size, mut start) = (u16le(d, eo + 10), u32le(d, eo + 12), u32le(d, eo + 16));
        if start == 0xFFFF_FFFF || count == 0xFFFF {
            if eo < 20 || !d[eo - 20..].starts_with(b"PK\x06\x07") { return false }
            let e64 = u64le(d, eo - 12);
            if !d.get(e64..).is_some_and(|x| x.starts_with(b"PK\x06\x06")) { return false }
            (count, size, start) = (u64le(d, e64 + 32), u64le(d, e64 + 40), u64le(d, e64 + 48));
        }
        // Junk prepended to the archive shifts every offset by the same amount.
        let shift = if d.get(start..).is_some_and(|x| x.starts_with(b"PK\x01\x02")) { 0 }
            else { eo.checked_sub(size + start).unwrap_or(0) };
        let mut p = start + shift;
        let mut found = Vec::new();
        for _ in 0..count {
            if !d.get(p..).is_some_and(|x| x.starts_with(b"PK\x01\x02")) { break }
            let (nl, xl, cl) = (u16le(d, p + 28), u16le(d, p + 30), u16le(d, p + 32));
            let (mut cs, mut us, mut ho) = (u32le(d, p + 20), u32le(d, p + 24), u32le(d, p + 42));
            let Some(name) = d.get(p + 46..p + 46 + nl) else { break };
            let (mut x, xend) = (p + 46 + nl, p + 46 + nl + xl);
            while x + 4 <= xend {
                let len = u16le(d, x + 2);
                if u16le(d, x) == 1 {
                    let mut q = x + 4;
                    for v in [&mut us, &mut cs, &mut ho] { if *v == 0xFFFF_FFFF { *v = u64le(d, q); q += 8 } }
                }
                x += 4 + len;
            }
            found.push((name.to_vec(), Entry { method: u16le(d, p + 10) as u16, csize: cs, usize_: us, header: ho + shift }));
            p += 46 + nl + xl + cl;
        }
        for (n, e) in found { self.insert(&n, e) }
        true
    }

    /// Recovery path for truncated archives: walk the local headers.
    fn scan_local(&mut self) {
        let d = &self.map[..];
        let (mut p, mut found) = (0, Vec::new());
        while let Some(i) = d.get(p..).and_then(|x| x.windows(4).position(|w| w == b"PK\x03\x04")) {
            let h = p + i;
            let (cs, nl, xl) = (u32le(d, h + 18), u16le(d, h + 26), u16le(d, h + 28));
            let streamed = u16le(d, h + 6) & 8 != 0 && cs == 0;
            let Some(name) = d.get(h + 30..h + 30 + nl) else { break };
            let data = h + 30 + nl + xl;
            let cs = if streamed { d.len().saturating_sub(data) } else { cs };
            found.push((name.to_vec(), Entry { method: u16le(d, h + 8) as u16, csize: cs, usize_: u32le(d, h + 22), header: h }));
            p = if streamed { data } else { data + cs };
        }
        for (n, e) in found { self.insert(&n, e) }
    }

    fn find(&self, name: &str) -> Option<&Entry> {
        self.entries.get(name).or_else(|| self.entries.get(self.lower.get(&name.to_lowercase())?))
    }
    pub fn has(&self, name: &str) -> bool { self.find(name).is_some() }
    pub fn size(&self, name: &str) -> usize { self.find(name).map_or(0, |e| e.usize_.max(e.csize)) }

    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        let e = self.find(name)?;
        let d = &self.map[..];
        if !d.get(e.header..)?.starts_with(b"PK\x03\x04") { return None }
        let start = e.header + 30 + u16le(d, e.header + 26) + u16le(d, e.header + 28);
        let raw = d.get(start..(start + e.csize).min(d.len()))?;
        match e.method {
            0 => Some(raw.to_vec()),
            8 => Some(match miniz_oxide::inflate::decompress_to_vec_with_limit(raw, MAX_ENTRY) {
                Ok(v) => v,
                Err(e) => e.output, // keep whatever decoded: a partly damaged chapter beats none
            }),
            _ => None,
        }
    }
}
