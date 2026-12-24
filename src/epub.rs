//! EPUB 2 and 3, zipped or as the unpacked folders Apple Books keeps.
use crate::book::{Book, Content, Frag, Source, Toc};
use crate::entities::unescape;
use crate::html::{Token, Tokenizer};
use crate::text::{decode, join, percent_decode};
use crate::zip::Zip;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub enum Store { Zip(Zip), Dir(PathBuf) }

impl Store {
    fn read(&self, n: &str) -> Option<Vec<u8>> {
        match self {
            Store::Zip(z) => z.read(n),
            Store::Dir(d) => {
                // `join` has already removed any `..`, so names cannot escape the folder.
                std::fs::read(d.join(n)).ok()
            }
        }
    }
    fn size(&self, n: &str) -> usize {
        match self { Store::Zip(z) => z.size(n), Store::Dir(d) => d.join(n).metadata().map_or(0, |m| m.len() as usize) }
    }
    fn find_opf(&self) -> Option<String> {
        match self {
            Store::Zip(z) => z.names.iter().find(|n| n.ends_with(".opf")).cloned(),
            Store::Dir(d) => {
                let mut dirs = vec![d.clone()];
                while let Some(p) = dirs.pop() {
                    for e in std::fs::read_dir(p).ok()?.flatten() {
                        let p = e.path();
                        if p.extension().is_some_and(|x| x == "opf") { return Some(p.strip_prefix(d).ok()?.to_string_lossy().into_owned()) }
                        if p.is_dir() { dirs.push(p) }
                    }
                }
                None
            }
        }
    }
}

struct Epub { store: Store, paths: Vec<String>, index: HashMap<String, usize> }

impl Source for Epub {
    fn markup(&self, sec: usize) -> (String, bool) {
        let p = &self.paths[sec];
        if is_image(p) { return (format!("<img src=\"/{}\"/>", p.replace('&', "&amp;")), false) }
        (self.store.read(p).map_or(String::new(), |d| decode(&d)), false)
    }
    fn resource(&self, sec: usize, href: &str) -> Option<Vec<u8>> {
        let h = href.split(['#', '?']).next()?;
        self.store.read(&join(&self.paths[sec], &percent_decode(h))).or_else(|| self.store.read(&join(&self.paths[sec], h)))
    }
    fn key(&self, sec: usize, href: &str) -> String { join(&self.paths[sec], href) }
    fn resolve(&self, sec: usize, href: &str) -> Option<(usize, Frag)> {
        if href.contains("://") || href.starts_with("mailto:") { return None }
        let (p, f) = href.split_once('#').unwrap_or((href, ""));
        let s = if p.is_empty() { sec } else {
            let full = join(&self.paths[sec], &percent_decode(p));
            *self.index.get(&full.to_lowercase())?
        };
        Some((s, if f.is_empty() { Frag::Top } else { Frag::Id(percent_decode(f)) }))
    }
}

fn is_image(p: &str) -> bool {
    let p = p.to_lowercase();
    [".jpg", ".jpeg", ".png", ".gif", ".svg", ".webp"].iter().any(|e| p.ends_with(e))
}

pub fn open_zip(z: Zip) -> Result<Book, String> { open(Store::Zip(z)) }
pub fn open_dir(p: &Path) -> Result<Book, String> { open(Store::Dir(p.to_path_buf())) }

/// Publishers often encrypt only the fonts, which does no harm. An encrypted chapter means DRM.
fn is_drm(s: &Store) -> bool {
    let Some(x) = s.read("META-INF/encryption.xml").map(|d| decode(&d)) else { return false };
    Tokenizer { s: &x, pos: 0 }.any(|t| matches!(t, Token::Tag(t) if t.name.ends_with("cipherreference")
        && t.attr("uri").is_some_and(|u| { let u = u.to_lowercase(); u.ends_with("html") || u.ends_with(".htm") || u.ends_with(".xml") })))
}

struct Item { href: String, media: String, props: String }

fn open(store: Store) -> Result<Book, String> {
    if is_drm(&store) {
        return Err("This book is copy-protected (DRM). It opens only in the app of the store that sold it.".into())
    }
    let opf_path = store.read("META-INF/container.xml").map(|d| decode(&d)).and_then(|x| {
        Tokenizer { s: &x, pos: 0 }.find_map(|t| match t {
            Token::Tag(t) if t.name.ends_with("rootfile") => t.attr("full-path"), _ => None })
    }).map(|p| percent_decode(&p)).filter(|p| store.size(p) > 0).or_else(|| store.find_opf())
        .ok_or("This EPUB is damaged: it has no table of files.")?;
    let opf = decode(&store.read(&opf_path).ok_or("This EPUB is damaged: its index is missing.")?);

    let (mut title, mut author, mut lang) = (String::new(), String::new(), String::new());
    let (mut items, mut spine, mut ncx, mut rtl) = (HashMap::new(), vec![], None, false);
    let (mut text_for, mut cover) = ("", None);
    for tok in (Tokenizer { s: &opf, pos: 0 }) {
        match tok {
            Token::Text(s, _) => {
                let s = unescape(s.trim());
                if s.is_empty() { continue }
                match text_for {
                    "title" if title.is_empty() => title = s.into(),
                    "creator" => { if !author.is_empty() { author.push_str(", ") } author.push_str(&s) }
                    "language" if lang.is_empty() => lang = s.into(),
                    _ => {}
                }
                text_for = "";
            }
            Token::Tag(t) => {
                text_for = "";
                if t.close { continue }
                match t.name.rsplit(':').next().unwrap() {
                    "title" => text_for = "title", "creator" => text_for = "creator", "language" => text_for = "language",
                    "item" => if let (Some(id), Some(h)) = (t.attr("id"), t.attr("href")) {
                        items.insert(id, Item { href: join(&opf_path, &percent_decode(&h)),
                            media: t.attr("media-type").unwrap_or_default(), props: t.attr("properties").unwrap_or_default() });
                    },
                    // EPUB 2 names the cover this way; EPUB 3 marks the item itself.
                    "meta" if t.attr("name").as_deref() == Some("cover") => cover = t.attr("content"),
                    "spine" => { ncx = t.attr("toc"); rtl = t.attr("page-progression-direction").as_deref() == Some("rtl") }
                    "itemref" => spine.extend(t.attr("idref")),
                    _ => {}
                }
            }
        }
    }
    let mut paths: Vec<String> = spine.iter().filter_map(|i| items.get(i)).map(|i| i.href.clone()).collect();
    if paths.is_empty() {
        paths = items.values().filter(|i| i.media.contains("html")).map(|i| i.href.clone()).collect();
        paths.sort_by_key(|p| crate::text::natural_key(p));
    }
    paths.retain(|p| store.size(p) > 0);
    let index = paths.iter().enumerate().rev().map(|(i, p)| (p.to_lowercase(), i)).collect();
    let weights = paths.iter().map(|p| if is_image(p) { 500 } else { store.size(p) }).collect();
    let src = Epub { store, paths, index };

    let cover = items.values().find(|i| i.props.split_whitespace().any(|p| p == "cover-image")).or_else(|| items.get(&cover?))
        .filter(|i| i.media.starts_with("image/")).map(|i| format!("/{}", i.href));
    let nav = items.values().find(|i| i.props.split_whitespace().any(|p| p == "nav")).map(|i| i.href.clone());
    let ncx = ncx.and_then(|i| items.get(&i)).or_else(|| items.values().find(|i| i.media.contains("dtbncx"))).map(|i| i.href.clone());
    let mut toc = ncx.map_or(vec![], |p| read_ncx(&src, &p));
    if toc.is_empty() { toc = nav.map_or(vec![], |p| read_nav(&src, &p)) }
    let mut b = Book::new(Content::Reflow(Box::new(src)), weights);
    (b.title, b.author, b.rtl, b.toc, b.cover) = (title, author, rtl, toc, cover);
    if !lang.is_empty() { b.lang = lang }
    Ok(b)
}

fn entry(src: &Epub, base: &str, href: &str, title: &str, depth: usize) -> Option<Toc> {
    let (p, f) = href.split_once('#').unwrap_or((href, ""));
    let sec = *src.index.get(&join(base, &percent_decode(p)).to_lowercase())?;
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() { return None }
    Some(Toc { title, depth, sec, frag: if f.is_empty() { Frag::Top } else { Frag::Id(percent_decode(f)) } })
}

fn read_ncx(src: &Epub, path: &str) -> Vec<Toc> {
    let x = src.store.read(path).map_or(String::new(), |d| decode(&d));
    let (mut out, mut depth, mut label, mut on) = (vec![], 0usize, String::new(), false);
    for t in (Tokenizer { s: &x, pos: 0 }) {
        match t {
            Token::Text(s, _) => if on { label.push_str(&unescape(s)) },
            Token::Tag(t) => match (t.name.rsplit(':').next().unwrap(), t.close) {
                ("navpoint", false) => { depth += 1; label.clear() }
                ("navpoint", true) => depth = depth.saturating_sub(1),
                ("text", c) => { on = !c && depth > 0; if on { label.clear() } }
                ("content", false) if depth > 0 => out.extend(entry(src, path, &t.attr("src").unwrap_or_default(), &label, depth - 1)),
                ("pagelist", false) => break,
                _ => {}
            },
        }
    }
    out
}

fn read_nav(src: &Epub, path: &str) -> Vec<Toc> {
    let x = src.store.read(path).map_or(String::new(), |d| decode(&d));
    let (mut out, mut depth, mut on, mut a, mut label) = (vec![], 0usize, false, None, String::new());
    for t in (Tokenizer { s: &x, pos: 0 }) {
        match t {
            Token::Text(s, _) => if a.is_some() { label.push_str(&unescape(s)) },
            Token::Tag(t) => match (&t.name[..], t.close) {
                ("nav", false) => on = t.attr("epub:type").is_none_or(|v| v.contains("toc")),
                ("nav", true) => { on = false; if !out.is_empty() { break } }
                ("ol", c) if on => depth = if c { depth.saturating_sub(1) } else { depth + 1 },
                ("a", false) if on => { a = t.attr("href"); label.clear() }
                ("a", true) => if let Some(h) = a.take() { out.extend(entry(src, path, &h, &label, depth.saturating_sub(1))) },
                _ => {}
            },
        }
    }
    out
}
