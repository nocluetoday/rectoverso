//! A format-independent book: an ordered list of sections, each parsed only when needed.
use crate::css::Sheet;
use crate::html::{self, Doc};
use crate::{epub, mobi, other, text};
use memmap2::Mmap;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq)]
pub enum Frag { Top, Id(String), Byte(usize), /// Position in the parsed section
    Off(u32) }

#[derive(Clone, Debug)]
pub struct Toc { pub title: String, pub depth: usize, pub sec: usize, pub frag: Frag }

/// What a reflowable format must provide.
pub trait Source: Send + Sync {
    /// Markup for one section, and whether it is FictionBook rather than HTML.
    fn markup(&self, sec: usize) -> (String, bool);
    fn resource(&self, sec: usize, href: &str) -> Option<Vec<u8>>;
    fn resolve(&self, sec: usize, href: &str) -> Option<(usize, Frag)>;
    /// Identifies a stylesheet for caching.
    fn key(&self, _sec: usize, href: &str) -> String { href.to_string() }
}

pub enum Content {
    Reflow(Box<dyn Source>),
    Images(Box<dyn Fn(usize) -> Option<Vec<u8>> + Send + Sync>),
    Pdf(Mutex<crate::pdf::Pdf>),
}

pub struct Book {
    pub title: String, pub author: String, pub lang: String, pub rtl: bool,
    /// Relative length of each section, for whole-book progress.
    pub weights: Vec<usize>,
    /// The picture the book names as its cover, as `resource` takes it.
    pub cover: Option<String>,
    pub toc: Vec<Toc>, pub content: Content, sheets: Mutex<HashMap<String, Arc<Sheet>>>,
}

impl Book {
    pub fn new(content: Content, weights: Vec<usize>) -> Book {
        Book { title: String::new(), author: String::new(), lang: "en".into(), rtl: false, cover: None, weights, toc: vec![], content, sheets: Default::default() }
    }
    pub fn fixed(&self) -> bool { !matches!(self.content, Content::Reflow(_)) }

    pub fn doc(&self, sec: usize) -> Doc {
        let Content::Reflow(src) = &self.content else { return Doc::default() };
        let (s, fb2) = src.markup(sec);
        html::parse(&s, fb2, vec![], &|h| self.sheet(&**src, sec, h, 0))
    }

    /// For books that ship without a contents list: headings, or lines that look like chapter titles.
    pub fn guess_toc(&self) -> Vec<Toc> {
        let mut out = vec![];
        for sec in 0..self.weights.len() {
            self.doc(sec).each_text(&mut |b| {
                let t = b.text.replace(['\n', '\u{FFFC}'], " ");
                let t = t.trim();
                if b.len < 120 && !t.is_empty() && out.len() < 2000 && (b.keep_next || other::is_chapter(t)) {
                    out.push(Toc { title: t.to_string(), depth: 0, sec, frag: Frag::Off(b.off) })
                }
            });
        }
        out
    }

    fn sheet(&self, src: &dyn Source, sec: usize, href: &str, depth: u8) -> Vec<Arc<Sheet>> {
        let key = src.key(sec, href);
        let hit = self.sheets.lock().unwrap().get(&key).cloned();
        let sh = match hit { Some(s) => s, None => {
            let css = src.resource(sec, href).map_or(String::new(), |d| text::decode(&d));
            let s = Arc::new(Sheet::parse(&css));
            self.sheets.lock().unwrap().insert(key, s.clone());
            s
        } };
        let mut out = vec![];
        if depth < 3 { for i in &sh.imports { out.extend(self.sheet(src, sec, i, depth + 1)) } }
        out.push(sh);
        out
    }

    pub fn resource(&self, sec: usize, href: &str) -> Option<Vec<u8>> {
        if let Some(s) = href.strip_prefix("svg-data:") { return Some(s.as_bytes().to_vec()) }
        if let Some(d) = href.strip_prefix("data:") {
            let (h, b) = d.split_once(',')?;
            return Some(if h.ends_with("base64") { text::base64(b.as_bytes()) } else { text::percent_decode(b).into_bytes() });
        }
        match &self.content { Content::Reflow(s) => s.resource(sec, href), _ => None }
    }

    pub fn open(path: &Path) -> Result<Book, String> {
        let mut b = std::panic::catch_unwind(|| open_inner(path))
            .unwrap_or_else(|_| Err("This book is damaged and could not be opened.".into()))?;
        if b.weights.is_empty() { return Err("This book has no readable content.".into()) }
        if b.title.trim().is_empty() {
            b.title = path.file_stem().map_or("Untitled".into(), |s| s.to_string_lossy().into_owned());
        }
        Ok(b)
    }
}

fn open_inner(path: &Path) -> Result<Book, String> {
    let ext = path.extension().map_or(String::new(), |e| e.to_string_lossy().to_lowercase());
    if path.is_dir() { return if ext == "rtfd" { other::rich_text(path) } else { epub::open_dir(path) } }
    let file = std::fs::File::open(path).map_err(|e| format!("The file could not be opened ({e})."))?;
    // Safety: the map is read-only. Another process truncating the book mid-read is the accepted mmap risk.
    let map = unsafe { Mmap::map(&file) }.map_err(|e| format!("The file could not be read ({e})."))?;
    let d = &map[..];
    let starts = |m: &[u8]| d.starts_with(m);

    // Trust the bytes over the extension; renamed files are common.
    if d.get(60..68).is_some_and(|t| t == b"BOOKMOBI" || t == b"TEXtREAd") { return mobi::open(map) }
    if d[..d.len().min(1024)].windows(5).any(|w| w == b"%PDF-") { return crate::pdf::open(path) }
    if starts(b"PK\x03\x04") {
        if matches!(&ext[..], "docx" | "odt") { return other::rich_text(path) }
        let z = crate::zip::Zip::open(map)?;
        if z.has("META-INF/container.xml") || z.names.iter().any(|n| n.ends_with(".opf")) { return epub::open_zip(z) }
        if z.has("word/document.xml") || z.has("content.xml") { return other::rich_text(path) }
        if let Some(n) = z.names.iter().find(|n| n.ends_with(".fb2")) {
            return other::fb2(z.read(n).ok_or("This archive is damaged.")?);
        }
        return other::comic_zip(z);
    }
    if starts(b"Rar!") || starts(b"7z\xBC\xAF") || matches!(&ext[..], "cbr" | "cb7" | "cbt") { return other::comic_archive(path) }
    if starts(b"{\\rtf") || starts(b"\xD0\xCF\x11\xE0") { return other::rich_text(path) }
    if starts(b"\xEADRMION\xEE") || starts(b"TPZ") {
        return Err("This Kindle format (KFX or Topaz) is encrypted by Amazon and cannot be opened by other readers.".into())
    }
    if starts(b"AT&TFORM") { return Err("DjVu files are not supported.".into()) }
    let head = String::from_utf8_lossy(&d[..d.len().min(4096)]).to_lowercase();
    if head.contains("<fictionbook") { return other::fb2(d.to_vec()) }
    if matches!(&ext[..], "html" | "htm" | "xhtml") || head.contains("<html") || head.contains("<!doctype html") {
        return Ok(other::html(path, text::decode(d)));
    }
    if d[..d.len().min(4096)].contains(&0) && !starts(b"\xFF\xFE") && !starts(b"\xFE\xFF") {
        return Err("This file is not a book format that Bookstacker understands.".into())
    }
    Ok(other::plain(text::decode(d), matches!(&ext[..], "md" | "markdown")))
}
