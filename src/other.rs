//! FictionBook, HTML, plain text, Markdown, word-processor files and comics.
use crate::book::{Book, Content, Frag, Source, Toc};
use crate::entities::unescape;
use crate::html::{Token, Tokenizer};
use crate::text::{base64, decode, join, natural_key, percent_decode};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Sections held in memory, with links resolved by element id.
struct Mem { secs: Vec<String>, fb2: bool, ids: HashMap<String, usize>, bins: HashMap<String, (usize, usize)>, src: String, dir: Option<PathBuf> }

impl Source for Mem {
    fn markup(&self, sec: usize) -> (String, bool) { (self.secs[sec].clone(), self.fb2) }
    fn resource(&self, _: usize, href: &str) -> Option<Vec<u8>> {
        if let Some(id) = href.strip_prefix('#') { let &(a, b) = self.bins.get(id)?; return Some(base64(&self.src.as_bytes()[a..b])) }
        if href.contains("://") { return None }
        // `join` strips "..", keeping lookups inside the document's own folder.
        std::fs::read(self.dir.as_ref()?.join(join("", &percent_decode(href)))).ok()
    }
    fn resolve(&self, sec: usize, href: &str) -> Option<(usize, Frag)> {
        let id = href.strip_prefix('#')?;
        Some((self.ids.get(id).copied().unwrap_or(sec), Frag::Id(id.into())))
    }
}

fn mem(secs: Vec<String>) -> Mem { Mem { secs, fb2: false, ids: HashMap::new(), bins: HashMap::new(), src: String::new(), dir: None } }

fn finish(m: Mem, toc: Vec<Toc>) -> Book {
    let weights = m.secs.iter().map(String::len).collect();
    let mut b = Book::new(Content::Reflow(Box::new(m)), weights);
    b.toc = toc;
    b
}

pub fn fb2(d: Vec<u8>) -> Result<Book, String> {
    let src = decode(&d);
    let mut m = mem(vec![]);
    m.fb2 = true;
    let mut toc: Vec<Toc> = vec![];
    let (mut title, mut author, mut lang, mut cover) = (String::new(), String::new(), String::new(), None);
    let (mut stack, mut body, mut depth, mut start): (Vec<String>, bool, usize, usize) = (vec![], false, 0, 0);
    let (mut head, mut in_title) = (String::new(), None);
    let mut bin: Option<(String, usize)> = None;
    for t in (Tokenizer { s: &src, pos: 0 }) {
        match t {
            Token::Text(s, _) => {
                if in_title.is_some() { head.push(' '); head.push_str(&unescape(s)) }
                else if !body && stack.iter().any(|t| t == "title-info") {
                    let s = unescape(s.trim());
                    match stack.last().map_or("", |s| s) {
                        "book-title" => title.push_str(&s),
                        "first-name" | "last-name" if stack.iter().any(|t| t == "author") && !s.is_empty() => {
                            if !author.is_empty() { author.push(' ') }
                            author.push_str(&s)
                        }
                        "lang" => lang = s.into(),
                        _ => {}
                    }
                }
            }
            Token::Tag(t) => {
                let n = &t.name[..];
                if body && !t.close && let Some(id) = t.attr("id") { m.ids.insert(id, m.secs.len()); }
                match (n, t.close) {
                    ("body", false) => { body = true; start = t.end; depth = 0 }
                    ("body", true) => { if src[start..t.start].contains('<') { m.secs.push(src[start..t.start].into()) } body = false }
                    ("section", false) if body => {
                        // Every top-level section starts a new page run; anything before it (epigraphs) stands alone.
                        if depth == 0 { if src[start..t.start].contains('<') { m.secs.push(src[start..t.start].into()) } start = t.start }
                        depth += 1;
                    }
                    ("section", true) if body => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 { m.secs.push(src[start..t.end].into()); start = t.end }
                    }
                    ("title", false) if body => { in_title = Some((m.secs.len(), t.start - start)); head.clear() }
                    ("title", true) => if let Some((sec, at)) = in_title.take() {
                        let title = head.split_whitespace().collect::<Vec<_>>().join(" ");
                        if !title.is_empty() { toc.push(Toc { title, depth: depth.saturating_sub(1), sec, frag: Frag::Byte(at) }) }
                    },
                    ("image", false) if !body && cover.is_none() => cover = t.attr_local("href"),
                    ("binary", false) => bin = t.attr("id").map(|i| (i, t.end)),
                    ("binary", true) => if let Some((i, s)) = bin.take() { m.bins.insert(i, (s, t.start)); },
                    _ => {}
                }
                if t.close { if let Some(i) = stack.iter().rposition(|x| x == n) { stack.truncate(i) } }
                else if !t.empty { stack.push(t.name) }
            }
        }
    }
    if body { m.secs.push(src[start..].into()) } // truncated file
    if m.secs.is_empty() { return Err("This FictionBook file is damaged.".into()) }
    if let Some(c) = cover {
        m.secs.insert(0, format!("<image href=\"{c}\"/>"));
        for t in &mut toc { t.sec += 1 }
        for s in m.ids.values_mut() { *s += 1 }
    }
    m.src = src;
    let mut b = finish(m, toc);
    (b.title, b.author) = (title, author);
    if !lang.is_empty() { b.lang = lang }
    Ok(b)
}

pub fn html(path: &Path, src: String) -> Book {
    let mut toc = vec![];
    let (mut on, mut label) = (None, String::new());
    let mut title = String::new();
    let mut in_title = false;
    for t in (Tokenizer { s: &src, pos: 0 }) {
        match t {
            Token::Text(s, _) => { if in_title { title.push_str(&unescape(s)) } if on.is_some() { label.push_str(&unescape(s)) } }
            Token::Tag(t) => match &t.name[..] {
                "title" => in_title = !t.close,
                "h1" | "h2" | "h3" if !t.close => { on = Some(t.start); label.clear() }
                h @ ("h1" | "h2" | "h3") => if let Some(at) = on.take() {
                    let title = label.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !title.is_empty() { toc.push(Toc { title, depth: h.as_bytes()[1] as usize - 49, sec: 0, frag: Frag::Byte(at) }) }
                },
                _ => {}
            },
        }
    }
    let mut m = mem(vec![src]);
    m.dir = path.parent().map(Path::to_path_buf);
    let mut b = finish(m, toc);
    b.title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    b
}

fn esc(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;") }

pub fn is_chapter(l: &str) -> bool {
    let l = l.trim();
    let first = l.split(|c: char| !c.is_alphanumeric()).next().unwrap_or("").to_lowercase();
    l.len() < 80 && !l.ends_with([',', ';']) && match &first[..] {
        "chapter" | "part" | "book" => l.split_whitespace().nth(1).is_some_and(|w| {
            let w = w.trim_end_matches(['.', ':', '-', '\u{2014}']);
            w.chars().all(|c| c.is_ascii_digit()) || w.chars().all(|c| "IVXLC".contains(c))
                || ["one","two","three","four","five","six","seven","eight","nine","ten","eleven","twelve","the"].contains(&&w.to_lowercase()[..])
        }),
        "prologue" | "epilogue" | "introduction" | "preface" | "foreword" | "appendix" | "afterword" => l.split_whitespace().count() <= 6,
        _ => false,
    }
}

/// Plain text: rejoin hard-wrapped lines, guess chapters, keep verse.
pub fn plain(t: String, markdown: bool) -> Book {
    let t = t.replace("\r\n", "\n").replace('\r', "\n");
    if markdown { return html(Path::new(""), md(&t)) }
    let lines: Vec<&str> = t.lines().collect();
    let filled = lines.iter().filter(|l| !l.trim().is_empty()).count().max(1);
    let blank = lines.len() - lines.iter().filter(|l| !l.trim().is_empty()).count();
    let longest = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
    // Lines that never exceed a terminal's width, separated by blank lines, are hard-wrapped.
    let wrapped = longest < 100 && blank * 40 > filled;
    let paras: Vec<String> = if wrapped {
        t.split("\n\n").map(|p| p.trim_matches('\n')).filter(|p| !p.trim().is_empty()).map(|p| {
            let ls: Vec<&str> = p.lines().collect();
            let avg = ls.iter().map(|l| l.chars().count()).sum::<usize>() / ls.len();
            let verse = ls.len() > 1 && avg < 45;
            ls.iter().map(|l| esc(l.trim())).collect::<Vec<_>>().join(if verse { "<br/>" } else { " " })
        }).collect()
    } else { lines.iter().filter(|l| !l.trim().is_empty()).map(|l| esc(l.trim())).collect() };
    let css = if wrapped { "" } else { "<style>p{margin:0;text-indent:1.4em}</style>" };
    let (mut secs, mut toc, mut cur) = (vec![], vec![], String::from(css));
    let mut fresh = true;
    for p in paras {
        let head = is_chapter(p.split("<br/>").next().unwrap_or(""));
        if (head || cur.len() > 200_000) && !fresh { secs.push(std::mem::replace(&mut cur, css.into())) }
        if head {
            toc.push(Toc { title: p.replace("<br/>", " "), depth: 0, sec: secs.len(), frag: Frag::Top });
            cur.push_str(&format!("<h2>{p}</h2>"));
        } else { cur.push_str(&format!("<p>{p}</p>")) }
        fresh = false;
    }
    if !fresh { secs.push(cur) }
    finish(mem(secs), toc)
}

fn md_inline(s: &str) -> String {
    let mut s = esc(s);
    for (mark, tag) in [("**", "b"), ("__", "b"), ("*", "i"), ("`", "code")] {
        let mut out = String::new();
        let mut rest = &s[..];
        while let Some(a) = rest.find(mark) {
            let body = &rest[a + mark.len()..];
            match body.find(mark) {
                Some(e) if e > 0 && !body.starts_with(' ') => {
                    out.push_str(&format!("{}<{tag}>{}</{tag}>", &rest[..a], &body[..e]));
                    rest = &body[e + mark.len()..];
                }
                _ => { out.push_str(&rest[..a + mark.len()]); rest = body }
            }
        }
        out.push_str(rest);
        s = out;
    }
    s
}

fn md(t: &str) -> String {
    let (mut out, mut para, mut list, mut code) = (String::new(), String::new(), "", false);
    fn end(out: &mut String, para: &mut String) { if !para.is_empty() { out.push_str(&format!("<p>{}</p>", md_inline(para))); para.clear() } }
    for l in t.lines() {
        if l.trim_start().starts_with("```") { end(&mut out, &mut para); code = !code; out.push_str(if code { "<pre>" } else { "</pre>" }); continue }
        if code { out.push_str(&esc(l)); out.push('\n'); continue }
        let s = l.trim();
        let hashes = s.bytes().take_while(|b| *b == b'#').count();
        let num = s.split_once(". ").filter(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).map(|x| x.1);
        let bullet = s.strip_prefix("- ").or(s.strip_prefix("* ")).or(s.strip_prefix("+ "));
        let kind = if bullet.is_some() { "ul" } else if num.is_some() { "ol" } else { "" };
        if kind != list && (!s.is_empty() || kind != "") {
            end(&mut out, &mut para);
            if !list.is_empty() { out.push_str(&format!("</{list}>")) }
            if !kind.is_empty() { out.push_str(&format!("<{kind}>")) }
            list = kind;
        }
        if s.is_empty() { end(&mut out, &mut para) }
        else if (1..=6).contains(&hashes) && s[hashes..].starts_with(' ') { end(&mut out, &mut para); out.push_str(&format!("<h{hashes}>{}</h{hashes}>", md_inline(s[hashes..].trim()))) }
        else if matches!(s, "---" | "***" | "___") { end(&mut out, &mut para); out.push_str("<hr/>") }
        else if let Some(i) = bullet.or(num) { out.push_str(&format!("<li>{}</li>", md_inline(i))) }
        else if let Some(q) = s.strip_prefix('>') { end(&mut out, &mut para); out.push_str(&format!("<blockquote>{}</blockquote>", md_inline(q.trim()))) }
        else { if !para.is_empty() { para.push(' ') } para.push_str(s) }
    }
    end(&mut out, &mut para);
    out
}

#[cfg(target_os = "macos")]
/// A private folder, deleted with its contents when the book closes.
struct Temp(PathBuf);
#[cfg(target_os = "macos")]
impl Temp {
    fn new() -> Result<Temp, String> {
        let dir = std::env::temp_dir().join(format!("bookstacker-{}-{:x}", std::process::id(), std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos())));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        Ok(Temp(dir))
    }
    fn files(&self) -> Vec<PathBuf> {
        let (mut files, mut dirs) = (vec![], vec![self.0.clone()]);
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                // file_type() does not follow symlinks, so an archive cannot point outside the folder.
                let Ok(t) = e.file_type() else { continue };
                if t.is_dir() { dirs.push(e.path()) } else if t.is_file() { files.push(e.path()) }
            }
        }
        files
    }
}
#[cfg(target_os = "macos")]
impl Drop for Temp { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

/// Damaged files can send system converters into endless loops, and hostile archives can fill the disk.
/// So they run in their own process, which is stopped at a time or size limit.
#[cfg(target_os = "macos")]
fn helper(cmd: &mut std::process::Command, tmp: &Temp, secs: u64) -> Result<(), String> {
    use std::process::Stdio;
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    let start = std::time::Instant::now();
    let mut turn = 0u32;
    while child.try_wait().map_err(|e| e.to_string())?.is_none() {
        std::thread::sleep(std::time::Duration::from_millis(if turn < 100 { 2 } else { 50 }));
        turn += 1;
        let full = || tmp.files().iter().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum::<u64>() > 4 << 30;
        if start.elapsed().as_secs() >= secs || (turn % 10 == 0 && full()) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("This file is damaged or too large to open.".into());
        }
    }
    Ok(())
}

/// iOS apps cannot start other programs, and it has no reader for most of these.
#[cfg(target_os = "ios")]
fn mac_only<T>() -> Result<T, String> { Err("Bookstacker on iPhone and iPad cannot open this kind of file. The Mac version can.".into()) }
#[cfg(target_os = "ios")]
pub fn rich_text(_: &Path) -> Result<Book, String> { mac_only() }
#[cfg(target_os = "ios")]
pub fn comic_archive(_: &Path) -> Result<Book, String> { mac_only() }

/// RTF, DOC, DOCX and ODT: macOS already reads these, so ask it for HTML.
#[cfg(target_os = "macos")]
pub fn rich_text(path: &Path) -> Result<Book, String> {
    let tmp = Temp::new()?;
    let out = tmp.0.join("out.html");
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    helper(std::process::Command::new(me).arg("--convert").arg(path).arg(&out), &tmp, 20)?;
    let d = std::fs::read(&out).map_err(|_| "This document could not be read.")?;
    let mut b = html(Path::new(""), crate::text::decode(&d));
    b.title.clear();
    Ok(b)
}

fn is_page(n: &str) -> bool {
    let l = n.to_lowercase();
    let file = l.rsplit('/').next().unwrap_or("");
    !file.starts_with('.') && !l.contains("__macosx")
        && [".jpg", ".jpeg", ".png", ".gif", ".webp", ".avif", ".bmp", ".tif", ".tiff", ".jxl", ".heic", ".jp2"].iter().any(|e| l.ends_with(e))
}

pub fn comic_zip(z: crate::zip::Zip) -> Result<Book, String> {
    let mut names: Vec<String> = z.names.iter().filter(|n| is_page(n)).cloned().collect();
    if names.is_empty() { return Err("This archive holds no pages.".into()) }
    names.sort_by_cached_key(|n| natural_key(n));
    let n = names.len();
    Ok(Book::new(Content::Images(Box::new(move |i| z.read(names.get(i)?))), vec![1; n]))
}

/// CBR, CB7 and CBT: unpack with the bsdtar that ships with macOS.
#[cfg(target_os = "macos")]
pub fn comic_archive(path: &Path) -> Result<Book, String> {
    let tmp = Temp::new()?;
    helper(std::process::Command::new("/usr/bin/bsdtar").arg("-xf").arg(path).arg("-C").arg(&tmp.0), &tmp, 120)?;
    let mut files = tmp.files();
    files.retain(|f| is_page(&f.to_string_lossy()));
    if files.is_empty() { return Err("This archive holds no readable pages.".into()) }
    files.sort_by_cached_key(|f| natural_key(&f.to_string_lossy()));
    let n = files.len();
    Ok(Book::new(Content::Images(Box::new(move |i| { let _keep = &tmp; std::fs::read(files.get(i)?).ok() })), vec![1; n]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn fb2_sections_titles_and_images() {
        let b = fb2(br##"<?xml version="1.0"?><FictionBook><description><title-info><book-title>T</book-title><author><first-name>A</first-name><last-name>B</last-name></author><coverpage><image l:href="#c"/></coverpage></title-info></description><body><section><title><p>One</p></title><p>x <a l:href="#n1">1</a></p></section><section><title><p>Two</p></title><p>y</p></section></body><body name="notes"><section id="n1"><p>note</p></section></body><binary id="c">aGk=</binary></FictionBook>"##.to_vec()).unwrap();
        assert_eq!((&b.title[..], &b.author[..], b.weights.len()), ("T", "A B", 4));
        assert_eq!(b.toc.iter().map(|t| (&t.title[..], t.sec)).collect::<Vec<_>>(), [("One", 1), ("Two", 2)]);
        assert_eq!(b.resource(0, "#c").unwrap(), b"hi");
        let Content::Reflow(s) = &b.content else { panic!() };
        assert_eq!(s.resolve(1, "#n1").unwrap().0, 3);
    }
    #[test] fn wrapped_text_is_rejoined_into_chapters() {
        let line = "This line is wrapped at a typical width of about seventy characters\n";
        let b = plain(format!("CHAPTER I\n\n{0}{0}\n\nChapter 2. Next\n\n{0}{0}\n", line), false);
        assert_eq!(b.toc.len(), 2);
        assert_eq!(b.doc(0).blocks.len(), 2);
    }
    #[test] fn pages_sort_naturally() {
        let mut v = ["p10.jpg", "p2.jpg", "p1.jpg"];
        v.sort_by_cached_key(|n| natural_key(n));
        assert_eq!(v, ["p1.jpg", "p2.jpg", "p10.jpg"]);
    }
}
