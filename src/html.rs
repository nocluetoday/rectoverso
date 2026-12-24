//! One-pass, forgiving HTML/XHTML/FB2 parser producing a flat list of styled blocks.
use crate::css::{self, Align, Decl, Display, Elem, Len, Sheet};
use crate::entities::unescape;
use std::collections::HashMap;
use std::sync::Arc;

/// A tag as seen by the tokenizer. Attribute values are raw (still escaped).
pub struct Tag<'a> { pub name: String, pub attrs: &'a str, pub close: bool, pub empty: bool, pub start: usize, pub end: usize }

impl<'a> Tag<'a> {
    pub fn attr(&self, name: &str) -> Option<String> {
        attrs(self.attrs).find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| unescape(v).into_owned())
    }
    /// Matches an attribute whatever its namespace prefix (`xlink:href`, `l:href`, `href`).
    pub fn attr_local(&self, name: &str) -> Option<String> {
        attrs(self.attrs).find(|(k, _)| k.rsplit(':').next().unwrap().eq_ignore_ascii_case(name))
            .map(|(_, v)| unescape(v).into_owned())
    }
}

fn attrs(s: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut rest = s;
    std::iter::from_fn(move || {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/' || c == '=');
        if rest.is_empty() { return None }
        let e = rest.find(|c: char| c.is_whitespace() || c == '=' || c == '/').unwrap_or(rest.len());
        let k = &rest[..e];
        let after = rest[e..].trim_start();
        let Some(v) = after.strip_prefix('=') else { rest = &rest[e..]; return Some((k, "")) };
        let v = v.trim_start();
        let (val, r) = match v.chars().next() {
            Some(q @ ('"' | '\'')) => {
                let e = v[1..].find(q).map_or(v.len(), |i| i + 1);
                (&v[1..e], v.get(e + 1..).unwrap_or(""))
            }
            _ => { let e = v.find(char::is_whitespace).unwrap_or(v.len()); (&v[..e], &v[e..]) }
        };
        rest = r;
        Some((k, val))
    })
}

pub enum Token<'a> { Text(&'a str, bool), Tag(Tag<'a>) }

pub struct Tokenizer<'a> { pub s: &'a str, pub pos: usize }

impl<'a> Iterator for Tokenizer<'a> {
    type Item = Token<'a>;
    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            let s = &self.s[self.pos..];
            if s.is_empty() { return None }
            if !s.starts_with('<') {
                let e = s.find('<').unwrap_or(s.len());
                self.pos += e;
                return Some(Token::Text(&s[..e], false));
            }
            let skip = |end: &str| s.find(end).map_or(s.len(), |i| i + end.len());
            if s.starts_with("<!--") { self.pos += skip("-->"); continue }
            if let Some(b) = s.strip_prefix("<![CDATA[") {
                let e = b.find("]]>").unwrap_or(b.len());
                self.pos += 9 + e + if e < b.len() { 3 } else { 0 };
                return Some(Token::Text(&b[..e], true));
            }
            if s.starts_with("<?") { self.pos += skip(">"); continue }
            if s.starts_with("<!") {
                // A DOCTYPE may carry an internal subset containing '>'.
                let gt = skip(">");
                self.pos += match s[..gt].find('[') { Some(_) => skip("]").max(gt), None => gt };
                if s[..gt].contains('[') { let r = &self.s[self.pos..]; self.pos += r.find('>').map_or(0, |i| i + 1) }
                continue;
            }
            let close = s[1..].starts_with('/');
            let ns = if close { 2 } else { 1 };
            if !s[ns..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
                self.pos += 1;
                return Some(Token::Text("<", true));
            }
            // Find the closing '>' while honouring quotes.
            let (mut quote, mut end) = (0u8, s.len());
            for (i, b) in s.bytes().enumerate().skip(ns) {
                match b {
                    b'"' | b'\'' if quote == 0 && s.as_bytes()[..i].iter().rev().find(|c| !c.is_ascii_whitespace()) == Some(&b'=') => quote = b,
                    b if quote != 0 && b == quote => quote = 0,
                    b'>' if quote == 0 => { end = i; break }
                    _ => {}
                }
            }
            if end == s.len() && quote != 0 { end = s.find('>').unwrap_or(s.len()) }
            let inner = &s[ns..end];
            let ne = inner.find(|c: char| c.is_whitespace() || c == '/').unwrap_or(inner.len());
            let (start, stop) = (self.pos, (self.pos + end + 1).min(self.s.len()));
            self.pos = stop;
            return Some(Token::Tag(Tag {
                name: inner[..ne].to_ascii_lowercase(), attrs: &inner[ne..], close,
                empty: inner.ends_with('/'), start, end: stop,
            }));
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SpanStyle {
    pub bold: bool, pub italic: bool, pub mono: bool, pub underline: bool, pub strike: bool,
    pub size: f32, pub baseline: f32, pub link: Option<u32>, pub image: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct Span { pub start: u32, pub end: u32, pub st: SpanStyle }

#[derive(Clone, Debug)]
pub struct Image { pub src: String, pub width: Option<Len>, pub height: Option<Len> }

#[derive(Debug)]
pub enum Kind { Text, Rule, Table(Vec<Vec<Vec<Block>>>) }

/// A paragraph-level unit. Offsets inside `spans` count UTF-16 units; `off` is the block's position in the section.
#[derive(Debug)]
pub struct Block {
    pub kind: Kind, pub text: String, pub len: u32, pub spans: Vec<Span>, pub off: u32,
    pub align: Option<Align>, pub indent: f32, pub left: f32, pub right: f32, pub before: f32,
    pub break_before: bool, pub keep_next: bool, pub pre: bool, pub rtl: bool, pub marker: Option<String>,
}

#[derive(Default, Debug)]
pub struct Doc {
    pub blocks: Vec<Block>, pub links: Vec<String>, pub images: Vec<Image>,
    pub anchors: HashMap<String, u32>, pub bytes: Vec<(u32, u32)>, pub title: String, pub heading: String, pub len: u32,
}

impl Doc {
    /// Visits every text block, descending into tables, in reading order.
    pub fn each_text<'a>(&'a self, f: &mut dyn FnMut(&'a Block)) {
        fn go<'a>(b: &'a [Block], f: &mut dyn FnMut(&'a Block)) {
            for b in b { match &b.kind { Kind::Table(rows) => rows.iter().flatten().for_each(|c| go(c, f)), _ => f(b) } }
        }
        go(&self.blocks, f)
    }
    pub fn offset_of_byte(&self, n: usize) -> u32 {
        let i = self.bytes.partition_point(|b| b.0 as usize <= n);
        if i == 0 { 0 } else { self.bytes[i - 1].1 }
    }
}

#[derive(Clone)]
struct St {
    span: SpanStyle, caps: bool, upper: bool, align: Option<Align>, indent: f32, left: f32, right: f32,
    pre: bool, hidden: bool, rtl: bool, no_marker: bool,
}

struct Frame {
    el: Elem, st: St, block: bool, mb: f32, break_after: bool, prev: Option<Elem>, kids: u32,
    count: i32, ordered: bool, heading: bool,
}

struct TableCtx { rows: Vec<Vec<Vec<Block>>>, depth: usize }

const VOID: &[&str] = &["br", "hr", "img", "meta", "link", "input", "col", "area", "base", "wbr", "source", "param", "embed", "image", "mbp:pagebreak"];
const BLOCKS: &[&str] = &["address", "article", "aside", "blockquote", "body", "center", "dd", "details", "div", "dl", "dt",
    "fieldset", "figcaption", "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "html", "li", "main",
    "nav", "ol", "p", "pre", "section", "summary", "table", "tbody", "td", "tfoot", "th", "thead", "tr", "ul", "caption",
    // FictionBook
    "title", "subtitle", "epigraph", "cite-block", "poem", "stanza", "v", "text-author", "annotation", "date-block"];

pub type SheetLoader<'a> = dyn Fn(&str) -> Vec<Arc<Sheet>> + 'a;

struct Parser<'a> {
    doc: Doc, stack: Vec<Frame>, sheets: Vec<Arc<Sheet>>, load: &'a SheetLoader<'a>, fb2: bool,
    sinks: Vec<Vec<Block>>, tables: Vec<TableCtx>, cur: Option<Block>,
    pend: f32, pend_break: bool, marker: Option<String>, space: bool, src_pos: usize, block_src: usize,
}

const MAX_GAP: f32 = 6.0;
/// Percent margins need a column width; assume a typical measure.
const MEASURE: f32 = 32.0;

fn resolve(l: Len, em: f32) -> f32 { match l { Len::Em(n) => n * em, Len::Rem(n) => n, Len::Pct(p) => p * MEASURE } }

impl<'a> Parser<'a> {
    fn st(&self) -> &St { &self.stack.last().unwrap().st }

    fn flush(&mut self) {
        let Some(mut b) = self.cur.take() else { return };
        self.space = false;
        if !b.pre { while b.text.ends_with(' ') { b.text.pop(); b.len -= 1 } }
        if b.text.ends_with('\n') { b.text.pop(); b.len -= 1 }
        let len = b.len;
        b.spans.retain_mut(|s| { s.end = s.end.min(len); s.start < s.end });
        if b.text.is_empty() && b.marker.is_none() { return }
        if b.keep_next && self.doc.heading.is_empty() {
            self.doc.heading = b.text.replace(['\n', '\u{FFFC}'], " ").trim().to_string();
        }
        self.doc.len += 1;
        let sink = self.sinks.last_mut().unwrap();
        // Some conversions put a whole chapter in one paragraph of <br>s. Lines laid out separately are far faster.
        if b.len > 3000 && b.text.contains('\n') { split_lines(b, sink) } else { sink.push(b) }
    }

    fn block(&mut self) -> &mut Block {
        if self.cur.is_none() {
            let st = self.st();
            let keep = self.stack.iter().any(|f| f.heading);
            let (align, indent, left, right, pre, rtl) =
                (st.align, st.indent, st.left.clamp(0.0, 10.0), st.right.clamp(0.0, 8.0), st.pre, st.rtl);
            self.doc.bytes.push((self.block_src as u32, self.doc.len));
            let marker = self.marker.take();
            self.cur = Some(Block {
                kind: Kind::Text, text: String::new(), len: 0, spans: vec![], off: self.doc.len, align,
                indent: if marker.is_some() { 0.0 } else { indent.clamp(-left, 8.0) }, left, right,
                before: std::mem::take(&mut self.pend).min(MAX_GAP),
                break_before: std::mem::take(&mut self.pend_break), keep_next: keep, pre, rtl, marker,
            });
        }
        self.cur.as_mut().unwrap()
    }

    fn push_styled(&mut self, s: &str, st: SpanStyle) {
        if s.is_empty() { return }
        let n = s.encode_utf16().count() as u32;
        let b = self.block();
        let start = b.len;
        b.text.push_str(s);
        b.len += n;
        match b.spans.last_mut() {
            Some(l) if l.st == st && l.end == start && st.image.is_none() => l.end = b.len,
            _ => b.spans.push(Span { start, end: b.len, st }),
        }
        self.doc.len += n;
    }

    fn push(&mut self, s: &str) {
        let (st, caps, upper) = { let t = self.st(); (t.span.clone(), t.caps, t.upper) };
        if upper { return self.push_styled(&s.to_uppercase(), st) }
        if !caps { return self.push_styled(s, st) }
        // Synthesize small capitals so they work in every font.
        let mut rest = s;
        while let Some(c) = rest.chars().next() {
            let low = c.is_lowercase();
            let e = rest.find(|c: char| c.is_lowercase() != low).unwrap_or(rest.len());
            if low {
                self.push_styled(&rest[..e].to_uppercase(), SpanStyle { size: st.size * 0.8, ..st.clone() });
            } else { self.push_styled(&rest[..e], st.clone()) }
            rest = &rest[e..];
        }
    }

    fn text(&mut self, raw: &str, literal: bool) {
        if self.st().hidden { return }
        let s = if literal { raw.into() } else { unescape(raw) };
        if self.st().pre {
            let t = s.replace("\r\n", "\n").replace('\t', "    ");
            let t = if self.cur.is_none() { t.strip_prefix('\n').unwrap_or(&t) } else { &t };
            return self.push(t);
        }
        let ws = |c: char| matches!(c, ' ' | '\n' | '\t' | '\r' | '\x0C');
        let mut out = String::with_capacity(s.len());
        for (i, w) in s.split(ws).enumerate() {
            if i > 0 { self.space = true }
            if w.is_empty() { continue }
            if self.space {
                let fresh = out.is_empty() && self.cur.as_ref().is_none_or(|b| b.text.is_empty() || b.text.ends_with(['\n', ' ']));
                if !fresh { out.push(' ') }
                self.space = false;
            }
            out.extend(w.chars().filter(|c| !matches!(c, '\u{0}'..='\u{8}' | '\u{200B}' | '\u{FEFF}')));
        }
        self.push(&out);
    }

    fn image(&mut self, src: String, t: Option<&Tag>, decls: &[Decl]) {
        if self.st().hidden || src.is_empty() { return }
        let mut img = Image { src, width: None, height: None };
        if let Some(t) = t {
            img.width = t.attr("width").and_then(|v| css::attr_len(&v));
            img.height = t.attr("height").and_then(|v| css::attr_len(&v));
        }
        for d in decls { match d { Decl::Width(l) => img.width = Some(*l), Decl::Height(l) => img.height = Some(*l), _ => {} } }
        self.doc.images.push(img);
        let mut st = self.st().span.clone();
        st.image = Some(self.doc.images.len() as u32 - 1);
        if std::mem::take(&mut self.space) && self.cur.as_ref().is_some_and(|b| !b.text.is_empty()) { self.push(" ") }
        self.push_styled("\u{FFFC}", st);
    }

    fn rule(&mut self) {
        self.flush();
        if self.st().hidden { return }
        self.pend = self.pend.max(0.8);
        let b = self.block();
        b.kind = Kind::Rule;
        let b = self.cur.take().unwrap();
        self.doc.len += 1;
        self.sinks.last_mut().unwrap().push(b);
        self.pend = 0.8;
    }

    fn pop(&mut self) {
        if self.stack.len() <= 1 { return }
        let block = self.stack.last().unwrap().block;
        if block { self.flush() }
        let f = self.stack.pop().unwrap();
        if block { self.pend = self.pend.max(f.mb); self.pend_break |= f.break_after; self.marker = None }
        match &f.el.tag[..] {
            "td" | "th" if self.tables.last().is_some_and(|t| t.depth < self.sinks.len()) => {
                let cell = self.sinks.pop().unwrap();
                self.pend = 0.0;
                let t = self.tables.last_mut().unwrap();
                if t.rows.is_empty() { t.rows.push(vec![]) }
                t.rows.last_mut().unwrap().push(cell);
            }
            "table" => if let Some(t) = self.tables.pop() { self.end_table(t) },
            "q" => self.push("\u{201D}"),
            _ => {}
        }
        if let Some(p) = self.stack.last_mut() { p.prev = Some(f.el) }
    }

    fn end_table(&mut self, t: TableCtx) {
        let mut rows = t.rows;
        rows.retain(|r| r.iter().any(|c| !c.is_empty()));
        if rows.is_empty() { return }
        let chars = |c: &Vec<Block>| c.iter().map(|b| b.len).sum::<u32>();
        // Layout tables and nested tables read better as plain paragraphs.
        let flat = !self.tables.is_empty() || rows.iter().map(Vec::len).max() == Some(1)
            || rows.iter().flatten().any(|c| chars(c) > 1200 || c.iter().any(|b| matches!(b.kind, Kind::Table(_))));
        let sink = self.sinks.last_mut().unwrap();
        if flat { sink.extend(rows.into_iter().flatten().flatten()); self.pend = self.pend.max(0.5); return }
        let off = rows.iter().flatten().flatten().map(|b| b.off).min().unwrap_or(0);
        sink.push(Block { kind: Kind::Table(rows), text: String::new(), len: 0, spans: vec![], off, align: None, indent: 0.0,
            left: 0.0, right: 0.0, before: 0.8, break_before: false, keep_next: false, pre: false, rtl: false, marker: None });
        self.pend = 0.8;
    }

    /// Closes the nearest open `names` element unless a `barrier` element is in the way.
    fn close_implied(&mut self, names: &[&str], barrier: &[&str]) {
        for i in (1..self.stack.len()).rev() {
            let t = &self.stack[i].el.tag[..];
            if names.contains(&t) { while self.stack.len() > i { self.pop() } return }
            if barrier.contains(&t) { return }
        }
    }

    fn open(&mut self, t: &Tag, name: &str) {
        let id = t.attr("id").or_else(|| t.attr("name").filter(|_| name == "a"));
        let el = Elem {
            tag: name.to_string(), id: id.clone().unwrap_or_default(),
            classes: t.attr("class").map_or(vec![], |c| c.split_whitespace().map(String::from).collect()),
            first: self.stack.last().unwrap().kids == 0,
        };
        self.stack.last_mut().unwrap().kids += 1;
        let parent = self.st().clone();
        let mut st = parent.clone();
        let em = parent.span.size;
        let mut block = BLOCKS.contains(&name) && (self.fb2 || name != "title") || (self.fb2 && name == "cite");
        let (mut mt, mut mb, mut bb, mut ba, mut heading) = (0.0f32, 0.0f32, false, false, false);
        let mut ml = 0.0f32;
        let mut mr = 0.0f32;
        match name {
            "b" | "strong" | "th" | "dt" => st.span.bold = true,
            "i" | "em" | "cite" | "dfn" | "var" | "address" | "emphasis" | "epigraph" | "text-author" => st.span.italic = true,
            "u" | "ins" => st.span.underline = true,
            "s" | "del" | "strike" | "strikethrough" => st.span.strike = true,
            "code" | "tt" | "kbd" | "samp" | "pre" => { st.span.mono = true; st.span.size = em * 0.88 }
            "small" => st.span.size = em * 0.85,
            "big" => st.span.size = em * 1.2,
            "sup" => { st.span.size = em * 0.7; st.span.baseline += em * 0.35 }
            "sub" => { st.span.size = em * 0.7; st.span.baseline -= em * 0.15 }
            "rt" => { st.span.size = em * 0.55; st.span.baseline += em * 0.4 }
            "center" => st.align = Some(Align::Center),
            "font" => if let Some(s) = t.attr("size") {
                let n: f32 = s.trim_start_matches('+').parse().unwrap_or(3.0);
                let n = if s.starts_with(['+', '-']) { 3.0 + n } else { n };
                st.span.size = [0.65, 0.65, 0.82, 1.0, 1.15, 1.5, 1.9, 2.4][n.clamp(0.0, 7.0) as usize];
            },
            _ => {}
        }
        let mut hsize = |n: f32| { st.span.size = n; st.span.bold = true; heading = true; mt = 0.9 * n; mb = 0.6 * n; st.indent = 0.0; st.align = Some(Align::Left) };
        match name {
            "h1" => hsize(1.6), "h2" => hsize(1.4), "h3" => hsize(1.2), "h4" | "h5" | "h6" => hsize(1.0),
            "title" if self.fb2 => {
                let depth = self.stack.iter().filter(|f| f.el.tag == "section").count();
                hsize([1.7, 1.5, 1.3, 1.1][depth.min(3)]);
                st.align = Some(Align::Center);
            }
            "subtitle" => { hsize(1.05); st.align = Some(Align::Center) }
            "p" => { let gap = if self.fb2 { 0.0 } else { 0.8 * em }; mt = gap; mb = gap; if self.fb2 && !self.stack.iter().any(|f| matches!(&f.el.tag[..], "title" | "epigraph")) { st.indent = 1.4 } }
            "blockquote" | "figure" | "cite" if block => { ml = 1.6; mr = 1.6; mt = 0.8; mb = 0.8 }
            "epigraph" => { ml = 5.0; mb = 1.0 }
            "poem" | "stanza" => { ml = 1.0; mt = 0.6; mb = 0.6 }
            "text-author" => { st.align = Some(Align::Right); mb = 0.4 }
            "ul" | "ol" => { ml = 1.7; if !self.stack.iter().any(|f| f.el.tag == "li") { mt = 0.6; mb = 0.6 } st.indent = 0.0 }
            "dd" => ml = 1.7,
            "pre" => { st.pre = true; mt = 0.8; mb = 0.8; st.align = Some(Align::Left) }
            "td" | "th" => { st.left = 0.0; st.right = 0.0; st.indent = 0.0; if name == "th" { st.align = Some(Align::Center) } else { st.align = Some(Align::Left) } }
            _ => {}
        }
        // Presentational attributes, including the Mobipocket 'height'/'width' paragraph hacks.
        match t.attr("align").as_deref().map(str::to_ascii_lowercase).as_deref() {
            Some("center") => st.align = Some(Align::Center), Some("right") => st.align = Some(Align::Right),
            Some("justify") => st.align = Some(Align::Justify), Some("left") => st.align = Some(Align::Left), _ => {}
        }
        if matches!(name, "p" | "div" | "blockquote") {
            if let Some(h) = t.attr("height").and_then(|v| css::attr_len(&v)) { mt = resolve(h, em); mb = 0.0 }
            if let Some(w) = t.attr("width").and_then(|v| css::attr_len(&v)) && name != "div" { st.indent = resolve(w, em) }
        }
        if t.attr("dir").is_some_and(|d| d.eq_ignore_ascii_case("rtl")) { st.rtl = true }

        // The cascade.
        let mut hits = Vec::new();
        {
            let anc: Vec<&Elem> = self.stack[1..].iter().map(|f| &f.el).collect();
            let prev = self.stack.last().unwrap().prev.as_ref();
            for (i, s) in self.sheets.iter().enumerate() { s.matching(&el, &anc, prev, i as u32, &mut hits) }
        }
        hits.sort_by_key(|h| (h.0, h.1));
        let inline = t.attr("style").map(|s| css::parse_decls(&s)).unwrap_or_default();
        let decls: Vec<Decl> = hits.iter().flat_map(|h| h.2.iter().copied()).chain(inline).collect();
        // Font size first: every other em length depends on it.
        let mut size = None;
        let mut float = false;
        let mut hidden = false;
        for d in &decls { match d {
            Decl::Size(l) => size = Some(match l { Len::Em(n) | Len::Pct(n) => n * em, Len::Rem(n) => *n }),
            Decl::SizeStep(n) => size = Some(n * em),
            Decl::Float(f) => float = *f,
            _ => {}
        } }
        if let Some(s) = size { st.span.size = s.clamp(0.5, 3.0) }
        let sz = st.span.size;
        for d in &decls { match *d {
            Decl::Bold(b) => st.span.bold = b,
            Decl::Italic(b) => st.span.italic = b,
            Decl::Mono(b) => st.span.mono = b,
            Decl::Underline(b) => st.span.underline = b,
            Decl::Strike(b) => st.span.strike = b,
            Decl::Align(a) => st.align = Some(a),
            Decl::Indent(l) => st.indent = resolve(l, sz),
            Decl::MarginTop(l) => mt = resolve(l, sz),
            Decl::MarginBottom(l) => mb = resolve(l, sz),
            Decl::MarginLeft(l) => ml = resolve(l, sz),
            Decl::MarginRight(l) => mr = resolve(l, sz),
            Decl::SmallCaps(b) => st.caps = b,
            Decl::Upper(b) => st.upper = b,
            Decl::Display(Display::None) => hidden = true,
            Decl::Display(Display::Block) => { block = true; hidden = false }
            Decl::Display(Display::Inline) => { if !matches!(name, "body" | "html" | "td" | "th" | "tr" | "table") { block = false } hidden = false }
            Decl::BreakBefore(b) => bb = b,
            Decl::BreakAfter(b) => ba = b,
            Decl::Super if !block && st.span.baseline == 0.0 => st.span.baseline = em * 0.35,
            Decl::Sub if !block && st.span.baseline == 0.0 => st.span.baseline = -em * 0.15,
            Decl::Baseline if !block => st.span.baseline = parent.span.baseline,
            Decl::Pre(b) => st.pre = b,
            Decl::NoMarker(b) => st.no_marker = b,
            Decl::Rtl(b) => st.rtl = b,
            Decl::Hidden => hidden = true,
            _ => {}
        } }
        // Floated drop caps would wreck the first line's height; run them in at a modest size.
        if float && !block && sz > 1.4 { st.span.size = em * 1.4; st.span.baseline = 0.0 }
        if !block && sz > 2.2 * em { st.span.size = em * 2.2 }
        // epub:switch offers alternatives: show the first case we can draw, or else the default.
        if name.ends_with(":case") || name.ends_with(":default") {
            let sw = self.stack.last_mut().unwrap();
            if sw.el.tag.ends_with(":switch") {
                let can = name.ends_with(":default") || t.attr("required-namespace").is_some_and(|n| n.ends_with("/svg") || n.ends_with("/xhtml"));
                // A switch has no list items, so its item count is free to record the choice.
                if sw.count > 0 || !can { hidden = true } else { sw.count = 1 }
            }
        }
        st.hidden |= hidden;
        if matches!(name, "html" | "body") { ml = 0.0; mr = 0.0; mt = 0.0; mb = 0.0 }

        if name == "a" && let Some(h) = t.attr_local("href").or_else(|| t.attr("filepos").map(|p| format!("filepos:{p}"))) {
            self.doc.links.push(h);
            st.span.link = Some(self.doc.links.len() as u32 - 1);
        }
        if VOID.contains(&name) {
            if let Some(i) = id { self.doc.anchors.entry(i).or_insert(self.doc.len); }
            match name {
                "br" if !st.hidden => {
                    self.space = false;
                    if self.cur.is_some() { self.push("\n") } else { self.pend = (self.pend + 1.0).min(MAX_GAP) }
                }
                "hr" => { if bb || ba { self.pend_break = true } self.rule() }
                "mbp:pagebreak" => { self.flush(); self.pend_break = true }
                "img" | "image" => {
                    let src = t.attr("recindex").map(|r| format!("recindex:{r}"))
                        .or_else(|| t.attr_local("src")).or_else(|| t.attr_local("href")).unwrap_or_default();
                    if block { self.flush() }
                    if !hidden { self.image(src, Some(t), &decls) }
                    if block { self.flush() }
                }
                _ => {}
            }
            self.stack.last_mut().unwrap().prev = Some(el);
            return;
        }
        if block {
            self.flush();
            self.block_src = t.start;
            st.left = st.left + ml;
            st.right = st.right + mr;
            self.pend = self.pend.max(mt).min(MAX_GAP);
            self.pend_break |= bb;
        }
        if let Some(i) = id { self.doc.anchors.entry(i).or_insert(self.doc.len); }
        match name {
            "table" => { self.tables.push(TableCtx { rows: vec![], depth: self.sinks.len() }); }
            "tr" => if let Some(t) = self.tables.last_mut() { t.rows.push(vec![]) },
            "td" | "th" => if self.tables.last().is_some_and(|t| t.depth == self.sinks.len()) { self.sinks.push(vec![]); self.pend = 0.0 },
            "li" => {
                let no = st.no_marker;
                let p = self.stack.last_mut().unwrap();
                p.count = t.attr("value").and_then(|v| v.parse().ok()).unwrap_or(p.count + 1);
                self.marker = (!no).then(|| if p.ordered { format!("{}.", p.count) } else { "•".into() });
            }
            _ => {}
        }
        let count = t.attr("start").and_then(|s| s.parse::<i32>().ok()).unwrap_or(1) - 1;
        self.stack.push(Frame { ordered: name == "ol", el, st, block, mb, break_after: ba, prev: None, kids: 0, count, heading });
        if name == "q" { self.push("\u{201C}") }
        if t.empty { self.pop() }
    }

    fn close(&mut self, name: &str) {
        let cell = matches!(name, "td" | "th" | "tr" | "table" | "tbody" | "body" | "html");
        for i in (1..self.stack.len()).rev() {
            let t = &self.stack[i].el.tag;
            if t == name { while self.stack.len() > i { self.pop() } return }
            if !cell && matches!(&t[..], "td" | "th" | "table") { return }
        }
    }

    fn run(&mut self, src: &str) {
        let mut tk = Tokenizer { s: src, pos: 0 };
        while let Some(tok) = tk.next() {
            let t = match tok { Token::Text(s, lit) => { self.text(s, lit); continue } Token::Tag(t) => t };
            self.src_pos = t.start;
            let name = match t.name.strip_prefix("svg:").or(t.name.strip_prefix("html:")).or(t.name.strip_prefix("xhtml:")) {
                Some(n) => n.to_string(), None => t.name.clone() };
            let name = match &name[..] { "empty-line" => "br", "opf:image" => "image", n => n };
            if t.close {
                if name == "p" && !self.stack.iter().any(|f| f.el.tag == "p") { continue }
                self.close(name);
                continue;
            }
            // Elements whose contents are not markup to lay out.
            if matches!(name, "script" | "style" | "svg" | "head" | "binary" | "description") || (name == "title" && !self.fb2) {
                if name == "head" { continue }
                if t.empty { continue }
                let rest = &src[t.end..];
                let close = format!("</{}", t.name);
                let e = rest.find(&close).or_else(|| rest.find(&close.to_ascii_uppercase())).unwrap_or(rest.len());
                let body = &rest[..e];
                tk.pos = t.end + e;
                match name {
                    "style" => self.sheets.push(Arc::new(Sheet::parse(body))),
                    "title" => self.doc.title = unescape(body.trim()).into_owned(),
                    "svg" => {
                        let inner = Tokenizer { s: body, pos: 0 }.find_map(|k| match k {
                            Token::Tag(g) if g.name.ends_with("image") => g.attr_local("href"), _ => None });
                        let vector = src.get(t.start..t.end + e).map(|s| format!("svg-data:{s}</{}>", t.name));
                        if let Some(s) = inner.or(vector) { self.image(s, None, &[]) }
                    }
                    _ => {}
                }
                continue;
            }
            match name {
                "link" => if t.attr("rel").is_none_or(|r| r.to_ascii_lowercase().contains("stylesheet") && !r.contains("alternate"))
                    && let Some(h) = t.attr("href") { let s = (self.load)(&h); self.sheets.extend(s) },
                "li" => self.close_implied(&["li"], &["ul", "ol", "td"]),
                "dt" | "dd" => self.close_implied(&["dt", "dd"], &["dl", "td"]),
                "tr" => self.close_implied(&["tr"], &["table"]),
                "td" | "th" => self.close_implied(&["td", "th"], &["table", "tr"]),
                _ => {}
            }
            if !self.fb2 && BLOCKS.contains(&name) && self.stack.iter().any(|f| f.el.tag == "p") {
                self.close_implied(&["p"], &["td", "th", "li", "blockquote", "div", "body"]);
            }
            if self.stack.len() > 250 { continue } // pathological nesting
            if name == "rp" { let e = src[t.end..].find("</rp").unwrap_or(0); tk.pos = t.end + e; continue }
            self.open(&t, name);
        }
        while self.stack.len() > 1 { self.pop() }
        self.flush();
        while self.sinks.len() > 1 { let s = self.sinks.pop().unwrap(); self.sinks.last_mut().unwrap().extend(s) }
    }
}

fn split_lines(b: Block, out: &mut Vec<Block>) {
    let (mut at, mut gap, mut si) = (0u32, b.before, 0);
    for line in b.text.split('\n') {
        let n = line.encode_utf16().count() as u32;
        let (s, e) = (at, at + n);
        at = e + 1;
        if line.trim_matches([' ', '\u{A0}']).is_empty() { gap = (gap + 0.8).min(MAX_GAP); continue }
        while si < b.spans.len() && b.spans[si].end <= s { si += 1 }
        let spans = b.spans[si..].iter().take_while(|x| x.start < e)
            .map(|x| Span { start: x.start.max(s) - s, end: x.end.min(e) - s, st: x.st.clone() }).collect();
        let first = s == 0;
        out.push(Block {
            kind: Kind::Text, text: line.to_string(), len: n, spans, off: b.off + s, align: b.align,
            indent: if first { b.indent } else { 0.0 }, left: b.left, right: b.right, before: std::mem::take(&mut gap),
            break_before: first && b.break_before, keep_next: b.keep_next, pre: b.pre, rtl: b.rtl,
            marker: if first { b.marker.clone() } else { None },
        });
    }
}

pub fn parse(src: &str, fb2: bool, sheets: Vec<Arc<Sheet>>, load: &SheetLoader) -> Doc {
    let st = St {
        span: SpanStyle { size: 1.0, ..Default::default() }, caps: false, upper: false, align: None, indent: 0.0, left: 0.0,
        right: 0.0, pre: false, hidden: false, rtl: false, no_marker: false,
    };
    let root = Frame { el: Elem::default(), st, block: true, mb: 0.0, break_after: false, prev: None, kids: 0, count: 0, ordered: false, heading: false };
    let mut p = Parser {
        doc: Doc::default(), stack: vec![root], sheets, load, fb2, sinks: vec![vec![]], tables: vec![], cur: None,
        pend: 0.0, pend_break: false, marker: None, space: false, src_pos: 0, block_src: 0,
    };
    p.run(src);
    let mut doc = p.doc;
    doc.blocks = p.sinks.pop().unwrap();
    normalize_size(&mut doc);
    doc
}

/// Publishers often set body text to an absolute size. Rescale so running text equals the reader's chosen size.
fn normalize_size(doc: &mut Doc) {
    let mut sizes: HashMap<u32, u32> = HashMap::new();
    let mut total = 0;
    doc.each_text(&mut |b| for s in &b.spans {
        *sizes.entry((s.st.size * 100.0).round() as u32).or_default() += s.end - s.start;
        total += s.end - s.start;
    });
    let Some((&k, &n)) = sizes.iter().max_by_key(|e| e.1) else { return };
    if total < 1500 || n * 2 < total || k == 100 || k == 0 { return }
    let f = 100.0 / k as f32;
    fn go(b: &mut [Block], f: f32) {
        for b in b {
            for s in &mut b.spans { s.st.size *= f; s.st.baseline *= f }
            if let Kind::Table(r) = &mut b.kind { for c in r.iter_mut().flatten() { go(c, f) } }
        }
    }
    go(&mut doc.blocks, f);
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(s: &str) -> Doc { parse(s, false, vec![], &|_| vec![]) }
    fn texts(d: &Doc) -> Vec<&str> { let mut v = vec![]; d.each_text(&mut |b| v.push(&b.text[..])); v }

    #[test] fn collapses_whitespace_and_decodes() {
        let d = p("<p>Don&rsquo;t  <i>stop</i>\n now&#8212;ok &bogus;</p><p>Two</p>");
        assert_eq!(texts(&d), ["Don\u{2019}t stop now\u{2014}ok &bogus;", "Two"]);
        assert!(d.blocks[0].spans.iter().any(|s| s.st.italic));
    }
    #[test] fn survives_unclosed_and_mismatched_tags() {
        assert_eq!(texts(&p("<p>a<p>b</div><ul><li>c<li>d</ul>e < f")), ["a", "b", "c", "d", "e < f"]);
    }
    #[test] fn cascade_respects_specificity_and_siblings() {
        let d = p("<style>p{text-indent:2em} h1 + p{text-indent:0} .x p.y{font-weight:bold} .hide{display:none}</style>\
            <h1>T</h1><p>a</p><p>b</p><div class=x><p class='y z'>c</p></div><p class=hide>no</p>");
        assert_eq!(texts(&d), ["T", "a", "b", "c"]);
        assert_eq!((d.blocks[1].indent, d.blocks[2].indent), (0.0, 2.0));
        assert!(d.blocks[3].spans[0].st.bold);
    }
    #[test] fn anchors_and_links() {
        let d = p("<p>one</p><p id='n1'>two <a href='x.html#q'>go</a></p>");
        assert_eq!(d.anchors["n1"], d.blocks[1].off);
        assert_eq!(d.links, ["x.html#q"]);
    }
    #[test] fn data_table_kept_layout_table_flattened() {
        let d = p("<table><tr><td>a</td><td>b</td></tr><tr><td>c</td><td>d</td></tr></table>");
        assert!(matches!(&d.blocks[0].kind, Kind::Table(r) if r.len() == 2 && r[0].len() == 2));
        assert_eq!(texts(&p("<table><tr><td><p>a</p><p>b</p></td></tr></table>")), ["a", "b"]);
    }
    #[test] fn giant_paragraph_is_split_at_line_breaks() {
        let d = p(&format!("<p>{}</p>", "some <i>words</i> here<br/>".repeat(300)));
        assert_eq!(d.blocks.len(), 300);
        assert_eq!(d.blocks[1].spans.len(), 3);
        assert_eq!(d.blocks[1].off, 16);
    }
    #[test] fn switch_shows_one_alternative() {
        let sw = |ns: &str| texts(&p(&format!("<epub:switch><epub:case required-namespace='http://www.w3.org/{ns}'><p>a</p></epub:case><epub:default><p>b</p></epub:default></epub:switch><p>c</p>"))).join("");
        assert_eq!(sw("2000/svg"), "ac");
        assert_eq!(sw("1998/Math/MathML"), "bc");
    }
    #[test] fn absolute_body_size_is_normalised() {
        let d = p(&format!("<p style='font-size:10px'>{}</p>", "word ".repeat(500)));
        assert!((d.blocks[0].spans[0].st.size - 1.0).abs() < 0.02);
    }
}
