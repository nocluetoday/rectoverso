//! Turns parsed blocks into lines with Core Text, then lines into pages.
use crate::css::{Align, Len};
use crate::html::{Block, Doc, Image, Kind};
use objc2_core_foundation::*;
use objc2_core_graphics::CGColor;
use objc2_core_text::*;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::{NonNull, null, null_mut};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Theme { pub bg: [f64; 3], pub fg: [f64; 3], pub dim: [f64; 3], pub link: [f64; 3], pub dark: bool }

#[derive(Clone, PartialEq, Debug)]
pub struct Cfg {
    pub font: String, pub size: f64, pub leading: f64, pub justify: bool, pub theme: Theme,
    /// One page, in points, and pixels per point.
    pub w: f64, pub h: f64, pub scale: f64,
    /// Space above and below the text. The page number sits in the lower one.
    pub top: f64, pub bottom: f64,
}

/// Built-in color themes. 0 follows the system.
pub fn theme(i: usize, system_dark: bool) -> Theme {
    match i {
        2 => Theme { bg: [1.0; 3], fg: [0.07; 3], dim: [0.55; 3], link: [0.1, 0.35, 0.7], dark: false },
        3 => Theme { bg: [0.957, 0.922, 0.847], fg: [0.24, 0.18, 0.12], dim: [0.57, 0.49, 0.39], link: [0.5, 0.27, 0.1], dark: false },
        4 => Theme { bg: [0.095, 0.095, 0.105], fg: [0.8, 0.79, 0.77], dim: [0.45, 0.45, 0.46], link: [0.52, 0.69, 0.9], dark: true },
        0 if system_dark => theme(4, true),
        _ => Theme { bg: [0.985, 0.98, 0.965], fg: [0.11, 0.1, 0.09], dim: [0.55, 0.53, 0.5], link: [0.16, 0.36, 0.6], dark: false },
    }
}

impl Cfg {
    pub const TOP: f64 = 44.0;
    pub const BOTTOM: f64 = 46.0;
    /// Text column: comfortable margins, and never wider than is easy to read.
    pub fn col(&self) -> f64 { (self.w - if cfg!(target_os = "ios") && self.w < 500.0 { 44.0 } else { (self.w * 0.16).clamp(48.0, 180.0) }).min(self.size * 38.0).max(80.0).floor() }
    pub fn left(&self) -> f64 { ((self.w - self.col()) / 2.0).floor() }
    pub fn text_h(&self) -> f64 { (self.h - self.top - self.bottom).max(80.0) }
}

pub enum Item {
    /// Global offset of a glyph is `base` plus its index in the line.
    Line { x: f64, y: f64, line: CFRetained<CTLine>, base: i64 },
    Image { x: f64, y: f64, w: f64, h: f64, image: u32 },
    Rule { x: f64, y: f64, w: f64 },
}

pub struct Row {
    pub h: f64, gap: f64, pub items: Vec<Item>, pub off: u32, block: u32, first: bool, last: bool, many: bool,
    break_before: bool, keep_next: bool, picture: bool,
}

pub struct Page { pub rows: Vec<(f64, u32)>, pub off: u32 }

pub struct Laid { pub doc: Doc, pub rows: Vec<Row>, pub pages: Vec<Page> }
// Safety: CTLine and CTFont are immutable after creation, and Core Text documents them as thread-safe.
unsafe impl Send for Laid {}
unsafe impl Sync for Laid {}

struct Rows(Vec<Row>);
unsafe impl Send for Rows {}

pub type Measure<'a> = dyn Fn(&Image) -> Option<(f64, f64)> + Sync + 'a;

struct Ctx<'a> {
    cfg: &'a Cfg, doc: &'a Doc, measure: &'a Measure<'a>, fonts: HashMap<(u8, u32), CFRetained<CTFont>>,
    locale: Option<CFRetained<CFLocale>>, link: CFRetained<CGColor>, ink: CFRetained<CGColor>, block: u32,
}

struct Delegate { asc: f64, desc: f64, w: f64 }
unsafe extern "C-unwind" fn d_free(p: NonNull<c_void>) { drop(unsafe { Box::from_raw(p.as_ptr() as *mut Delegate) }) }
unsafe extern "C-unwind" fn d_asc(p: NonNull<c_void>) -> f64 { unsafe { p.cast::<Delegate>().as_ref() }.asc }
unsafe extern "C-unwind" fn d_desc(p: NonNull<c_void>) -> f64 { unsafe { p.cast::<Delegate>().as_ref() }.desc }
unsafe extern "C-unwind" fn d_w(p: NonNull<c_void>) -> f64 { unsafe { p.cast::<Delegate>().as_ref() }.w }

fn delegate(asc: f64, desc: f64, w: f64) -> Option<CFRetained<CTRunDelegate>> {
    let mut cb = CTRunDelegateCallbacks { version: 1, dealloc: Some(d_free), getAscent: Some(d_asc), getDescent: Some(d_desc), getWidth: Some(d_w) };
    unsafe { CTRunDelegate::new(NonNull::from(&mut cb), Box::into_raw(Box::new(Delegate { asc, desc, w })) as *mut c_void) }
}

const BOLD: u8 = 1;
const ITALIC: u8 = 2;
const MONO: u8 = 4;

pub fn make_font(name: &str, size: f64, flags: u8) -> CFRetained<CTFont> {
    unsafe {
        let name = if flags & MONO != 0 { "Menlo" } else { name };
        let f = CTFont::with_name(&CFString::from_str(name), size, null());
        let mut t = CTFontSymbolicTraits(0);
        if flags & BOLD != 0 { t |= CTFontSymbolicTraits::BoldTrait }
        if flags & ITALIC != 0 { t |= CTFontSymbolicTraits::ItalicTrait }
        if t.0 == 0 { return f }
        f.copy_with_symbolic_traits(size, null(), t, t).unwrap_or(f)
    }
}

fn range(a: usize, n: usize) -> CFRange { CFRange { location: a as isize, length: n as isize } }
fn space(c: u16) -> bool { matches!(c, 0x20 | 0x0A | 0x09 | 0x2028) }
fn strong_rtl(s: &str) -> bool {
    s.chars().find(|c| c.is_alphabetic()).is_some_and(|c| matches!(c as u32, 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF))
}

impl<'a> Ctx<'a> {
    fn new(cfg: &'a Cfg, doc: &'a Doc, lang: &str, measure: &'a Measure<'a>) -> Self {
        let (l, f) = (cfg.theme.link, cfg.theme.fg);
        let id = CFString::from_str(lang.trim());
        let locale = CFLocale::new(None, Some(&id)).filter(|l| CFString::is_hyphenation_available_for_locale(Some(l)));
        Ctx { cfg, doc, measure, fonts: HashMap::new(), locale, link: CGColor::new_srgb(l[0], l[1], l[2], 1.0), ink: CGColor::new_srgb(f[0], f[1], f[2], 1.0), block: 0 }
    }

    fn font(&mut self, flags: u8, size: f64) -> CFRetained<CTFont> {
        let cfg = self.cfg;
        self.fonts.entry((flags, (size * 8.0).round() as u32)).or_insert_with(|| make_font(&cfg.font, size, flags)).clone()
    }

    fn image_size(&self, i: u32, col: f64, inline: bool) -> (f64, f64) {
        let img = &self.doc.images[i as usize];
        let Some((iw, ih)) = (self.measure)(img).filter(|s| s.0 > 0.0 && s.1 > 0.0) else { return (0.0, 0.0) };
        let px = |l: Len, whole: f64| match l {
            Len::Em(n) => n as f64 * self.cfg.size, Len::Rem(n) => n as f64 * 16.0, Len::Pct(p) => p as f64 * whole };
        let max_h = self.cfg.text_h();
        let w = match (img.width, img.height) {
            (Some(w), _) => px(w, col),
            (None, Some(h)) if !matches!(h, Len::Pct(_)) => px(h, max_h) * iw / ih,
            _ => iw,
        };
        let w = if w < 1.0 { iw } else { w };
        // Percentages are written for pictures larger than the column; do not blow up small ones.
        let grow = if inline { 1.0 } else { 1.6 };
        let w = if matches!(img.width, Some(Len::Pct(_))) { w.min(iw * grow) } else { w };
        let w = w.min(col).min(max_h * if inline { 0.85 } else { 1.0 } * iw / ih);
        (w, w * ih / iw)
    }

    /// How far an inline picture hangs below the baseline. Formulas are centered on the text; small icons sit on it.
    fn drop(&self, h: f64) -> f64 { let s = self.cfg.size; if h > s * 1.2 { (h / 2.0 - s * 0.25).round() } else { 0.0 } }

    fn row(&self, b: &Block) -> Row {
        Row { h: 0.0, gap: 0.0, items: vec![], off: b.off, block: self.block, first: false, last: false, many: false,
            break_before: false, keep_next: b.keep_next, picture: false }
    }

    fn block(&mut self, b: &Block, width: f64, out: &mut Vec<Row>) {
        let start = out.len();
        self.block += 1;
        match &b.kind {
            Kind::Text => self.text(b, width, out),
            Kind::Rule => {
                let mut r = self.row(b);
                let w = (width * 0.3).round();
                r.h = 1.0;
                r.items.push(Item::Rule { x: ((width - w) / 2.0).round(), y: 0.0, w });
                out.push(r);
            }
            Kind::Table(rows) => self.table(b, rows, width, out),
        }
        let n = out.len() - start;
        if n == 0 { return }
        out[start].gap += b.before as f64 * self.cfg.size;
        out[start].break_before |= b.break_before;
        out[start].first = true;
        out[start + n - 1].last = true;
        for r in &mut out[start..] { r.many = n > 3 }
    }

    fn table(&mut self, b: &Block, rows: &[Vec<Vec<Block>>], width: f64, out: &mut Vec<Row>) {
        let n = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
        let gap = self.cfg.size * 0.9;
        let mut need = vec![4.0f64; n];
        for r in rows { for (i, c) in r.iter().enumerate() {
            let len = c.iter().map(|b| b.len).sum::<u32>() as f64;
            need[i] = need[i].max(len.min(70.0));
        } }
        let total: f64 = need.iter().sum();
        let avail = (width - gap * (n - 1) as f64).max(40.0);
        // Narrow tables keep their natural width; wide ones share the column.
        let scale = (avail / total).min(self.cfg.size * 0.62);
        let widths: Vec<f64> = need.iter().map(|w| w * scale).collect();
        for r in rows {
            let mut row = self.row(b);
            row.off = r.iter().flatten().map(|b| b.off).min().unwrap_or(b.off);
            let (mut x, mut cells) = (0.0, vec![]);
            for (i, c) in r.iter().enumerate() {
                let mut sub = vec![];
                for b in c { self.block(b, widths[i], &mut sub) }
                let mut y = 0.0;
                for (k, mut s) in sub.into_iter().enumerate() {
                    if k > 0 { y += s.gap }
                    for it in &mut s.items { match it {
                        Item::Line { x: ix, y: iy, .. } | Item::Image { x: ix, y: iy, .. } | Item::Rule { x: ix, y: iy, .. } => { *ix += x; *iy += y }
                    } }
                    y += s.h;
                    cells.push(s);
                }
                row.h = row.h.max(y);
                x += widths[i] + gap;
            }
            if row.h > self.cfg.text_h() * 0.9 {
                // Too tall for a page: fall back to stacked paragraphs.
                for b in r.iter().flatten() { self.block(b, width, out) }
                continue;
            }
            row.items = cells.into_iter().flat_map(|c| c.items).collect();
            row.h += self.cfg.size * 0.4;
            row.items.push(Item::Rule { x: 0.0, y: row.h - 1.0, w: (x - gap).max(0.0) });
            row.gap = self.cfg.size * 0.3;
            row.keep_next = false;
            out.push(row);
        }
    }

    fn picture(&mut self, b: &Block, image: u32, width: f64, out: &mut Vec<Row>) {
        let (w, h) = self.image_size(image, width, false);
        if w == 0.0 { return }
        let mut r = self.row(b);
        let x = match b.align { Some(Align::Left) if w < width * 0.5 => 0.0, Some(Align::Right) => width - w, _ => (width - w) / 2.0 };
        r.h = h;
        r.picture = true;
        r.gap = if out.last().is_some_and(|p| p.block == r.block) { self.cfg.size * 0.5 } else { 0.0 };
        r.items.push(Item::Image { x: x.round(), y: 0.0, w, h, image });
        out.push(r);
    }

    fn text(&mut self, b: &Block, width: f64, out: &mut Vec<Row>) {
        let size = self.cfg.size;
        let u: Vec<u16> = b.text.encode_utf16().collect();
        // A paragraph holding only pictures: give each its own row unless it is icon-sized.
        if u.iter().all(|c| *c == 0xFFFC || space(*c) || *c == 0xA0) && b.marker.is_none() {
            let pics: Vec<u32> = b.spans.iter().filter_map(|s| s.st.image).collect();
            if !pics.is_empty() && (pics.len() == 1 || pics.iter().any(|&p| self.image_size(p, width, true).1 > size * 4.0)) {
                for p in pics { self.picture(b, p, width, out) }
                return;
            }
        }
        let left = (b.left as f64 * size).min(width * 0.35);
        let right = (b.right as f64 * size).min(width * 0.25);
        let w = (width - left - right).max(30.0);
        let indent = (b.indent as f64 * size).clamp(-left, w * 0.5);
        let rtl = b.rtl || strong_rtl(&b.text);
        let align = match b.align {
            None => if self.cfg.justify { Align::Justify } else { Align::Left },
            Some(Align::Justify) if !self.cfg.justify => Align::Left,
            Some(a) => a,
        };
        // Justifying very short measures opens rivers of white space.
        let align = if align == Align::Justify && w < size * 16.0 { Align::Left } else { align };
        let flush = match align { Align::Center => 0.5, Align::Right => 1.0, _ => if rtl { 1.0 } else { 0.0 } };

        unsafe {
            let Some(s) = CFMutableAttributedString::new(None, 0) else { return };
            let sr = Some(&*s);
            CFMutableAttributedString::begin_editing(sr);
            CFMutableAttributedString::replace_string(sr, range(0, 0), Some(&CFString::from_str(&b.text)));
            let all = range(0, u.len());
            CFMutableAttributedString::set_attribute(sr, all, Some(kCTForegroundColorAttributeName), Some(&self.ink));
            if rtl {
                let dir = CTWritingDirection::RightToLeft;
                let set = CTParagraphStyleSetting { spec: CTParagraphStyleSpecifier::BaseWritingDirection, valueSize: 1, value: NonNull::from(&dir).cast() };
                CFMutableAttributedString::set_attribute(sr, all, Some(kCTParagraphStyleAttributeName), Some(&CTParagraphStyle::new(&set, 1)));
            }
            let mut pictures = false;
            for sp in &b.spans {
                let r = range(sp.start as usize, (sp.end - sp.start) as usize);
                let st = &sp.st;
                let flags = (st.bold as u8) * BOLD | (st.italic as u8) * ITALIC | (st.mono as u8) * MONO;
                let f = self.font(flags, size * st.size as f64);
                CFMutableAttributedString::set_attribute(sr, r, Some(kCTFontAttributeName), Some(&f));
                if st.baseline != 0.0 {
                    CFMutableAttributedString::set_attribute(sr, r, Some(kCTBaselineOffsetAttributeName), Some(&CFNumber::new_f64(st.baseline as f64 * size)));
                }
                if st.underline && st.link.is_none() {
                    CFMutableAttributedString::set_attribute(sr, r, Some(kCTUnderlineStyleAttributeName), Some(&CFNumber::new_i32(1)));
                }
                if st.link.is_some() {
                    CFMutableAttributedString::set_attribute(sr, r, Some(kCTForegroundColorAttributeName), Some(&self.link));
                }
                if let Some(i) = st.image {
                    let (iw, ih) = self.image_size(i, w, true);
                    pictures = true;
                    let drop = self.drop(ih);
                    if let Some(d) = delegate(ih - drop, drop, iw) {
                        CFMutableAttributedString::set_attribute(sr, r, Some(kCTRunDelegateAttributeName), Some(&d));
                    }
                }
            }
            CFMutableAttributedString::end_editing(sr);
            let ts = CTTypesetter::with_attributed_string(&s);
            // Each line is as tall as its own largest text, so a big first letter does not spread the whole paragraph.
            let tallest = |from: usize, to: usize| {
                let big = b.spans.iter().filter(|s| s.st.baseline == 0.0 && (s.start as usize) < to && s.end as usize > from).map(|s| s.st.size).fold(0.0, f32::max);
                if big == 0.0 { 1.0 } else { big as f64 }
            };

            let mut at = 0;
            let mut first = true;
            while at < u.len() {
                let ind = if first { indent } else { 0.0 };
                let lw = (w - ind).max(20.0);
                let mut n = ts.suggest_line_break(at as isize, lw).max(1) as usize;
                let mut hyphen = None;
                let mut end = at + n;
                let hard = u[end.min(u.len()) - 1] == 0x0A;
                if !hard && end < u.len() && align == Align::Justify {
                    if u[end - 1] == 0xAD { hyphen = Some(end - 1) }
                    else if let Some(h) = self.hyphenate(&ts, &s, &u, at, end, lw) { hyphen = Some(h); n = h - at; end = at + n }
                }
                let mut vis = end;
                while vis > at && space(u[vis - 1]) { vis -= 1 }
                let (mut line, origin) = match hyphen {
                    // A blank line. Core Text takes a length of 0 to mean all the rest of the text.
                    None if vis == at => (CTLine::with_attributed_string(&CFAttributedString::with_substring(None, Some(&s), range(at, 0)).unwrap()), b.off as i64 + at as i64),
                    None => (ts.line(range(at, vis - at)), b.off as i64),
                    Some(h) => {
                        let sub = CFAttributedString::with_substring(None, Some(&s), range(at, h - at)).unwrap();
                        let m = CFMutableAttributedString::new_copy(None, 0, Some(&sub)).unwrap();
                        CFMutableAttributedString::replace_string(Some(&m), range(h - at, 0), Some(&CFString::from_static_str("-")));
                        (CTLine::with_attributed_string(&m), b.off as i64 + at as i64)
                    }
                };
                let big = tallest(at, end);
                let base = self.font(0, size * big);
                let (asc, desc) = (base.ascent(), base.descent());
                let lead = if big > 1.15 { self.cfg.leading.min(1.25) } else { self.cfg.leading };
                let lh = (size * big * lead).round();
                let (mut la, mut ld) = (0.0, 0.0);
                let nat = line.typographic_bounds(&mut la, &mut ld, null_mut());
                let mut x = left + if rtl { 0.0 } else { ind };
                if align == Align::Justify && !hard && end < u.len() && nat > lw * 0.7 {
                    if let Some(j) = line.justified_line(1.0, lw) { line = j }
                } else { x += (lw - nat).max(0.0) * flush }
                let mut row = self.row(b);
                row.off = b.off + at as u32;
                row.h = if pictures { lh.max((la + ld).ceil() + 2.0) } else { lh };
                let y = if pictures && la > asc * 1.2 { la + 1.0 } else { ((row.h - asc - desc) / 2.0 + asc).round() };
                if pictures {
                    for sp in b.spans.iter().filter(|s| s.st.image.is_some() && (s.start as usize) >= at && (s.start as usize) < end) {
                        let i = sp.st.image.unwrap();
                        let (iw, ih) = self.image_size(i, w, true);
                        let dx = line.offset_for_string_index(sp.start as isize - (origin - b.off as i64) as isize, null_mut());
                        row.items.push(Item::Image { x: x + dx, y: y - ih + self.drop(ih), w: iw, h: ih, image: i });
                    }
                }
                if first && let Some(m) = &b.marker {
                    let ms = CFMutableAttributedString::new(None, 0).unwrap();
                    CFMutableAttributedString::replace_string(Some(&ms), range(0, 0), Some(&CFString::from_str(m)));
                    let r = range(0, m.encode_utf16().count());
                    CFMutableAttributedString::set_attribute(Some(&ms), r, Some(kCTFontAttributeName), Some(&base));
                    CFMutableAttributedString::set_attribute(Some(&ms), r, Some(kCTForegroundColorAttributeName), Some(&self.ink));
                    let ml = CTLine::with_attributed_string(&ms);
                    let mw = ml.typographic_bounds(null_mut(), null_mut(), null_mut());
                    let mx = if rtl { left + w + size * 0.45 } else { (left - mw - size * 0.45).max(-size * 1.5) };
                    row.items.push(Item::Line { x: mx, y, line: ml, base: i64::MIN / 2 });
                }
                row.items.push(Item::Line { x, y, line, base: origin });
                out.push(row);
                at = end;
                first = false;
            }
        }
    }

    /// If the line would be loose, finds a place to split the following word.
    unsafe fn hyphenate(&self, ts: &CTTypesetter, s: &CFMutableAttributedString, u: &[u16], at: usize, end: usize, w: f64) -> Option<usize> {
        let loc = self.locale.as_deref()?;
        unsafe {
            let mut vis = end;
            while vis > at && space(u[vis - 1]) { vis -= 1 }
            let used = ts.line(range(at, vis - at)).typographic_bounds(null_mut(), null_mut(), null_mut());
            if w - used < w * 0.07 { return None }
            let fit = at + ts.suggest_cluster_break(at as isize, w - self.cfg.size * 0.35) as usize;
            // Leave at least two letters before the break and three after.
            let word_end = (end..u.len()).find(|&i| space(u[i]) || u[i] == 0xA0).unwrap_or(u.len());
            if fit <= end + 1 || word_end < end + 6 { return None }
            let text = s.string()?;
            let h = text.hyphenation_location_before_index(fit.min(word_end - 2) as isize, range(end, word_end - end), 0, Some(loc), null_mut());
            (h >= end as isize + 2 && (h as usize) < word_end - 2).then_some(h as usize)
        }
    }
}

fn paginate(rows: &[Row], h: f64) -> Vec<Page> {
    let mut pages = vec![];
    let mut i = 0;
    while i < rows.len() {
        let (start, mut y, mut at) = (i, 0.0, vec![]);
        while i < rows.len() {
            let r = &rows[i];
            if i > start && r.break_before { break }
            let gap = if i == start { 0.0 } else { r.gap };
            if i > start && y + gap + r.h > h { break }
            y += gap;
            at.push((y, i as u32));
            y += r.h;
            i += 1;
        }
        if i < rows.len() && !rows[i].break_before {
            let mut b = i;
            // No last line of a paragraph alone at the top, no first line alone at the bottom, no stranded headings.
            if rows[b].many && rows[b].last && !rows[b].first { b -= 1 }
            if b > start && rows[b].many && !rows[b].first && rows[b - 1].first { b -= 1 }
            while b > start && rows[b - 1].keep_next { b -= 1 }
            if b > start && i - b < 8 { i = b; at.truncate(b - start) }
        }
        // Center a lone picture such as a cover.
        if at.len() == 1 && rows[start].picture && rows[start].h > h * 0.4 { at[0].0 = ((h - rows[start].h) / 2.0).round() }
        pages.push(Page { rows: at, off: rows[start].off });
    }
    pages
}

pub fn lay_out(doc: Doc, cfg: &Cfg, lang: &str, measure: &Measure) -> Laid {
    let col = cfg.col();
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    let total = doc.len as usize + doc.images.len() * 400;
    let parts = (total / 8000 + 1).min(cores);
    let run = |blocks: &[Block], first: u32| {
        let mut c = Ctx::new(cfg, &doc, lang, measure);
        c.block = first;
        let mut out = vec![];
        for b in blocks { objc2::rc::autoreleasepool(|_| c.block(b, col, &mut out)) }
        Rows(out)
    };
    let rows: Vec<Row> = if parts == 1 { run(&doc.blocks, 0).0 } else {
        // Paragraphs are independent, so long chapters are typeset on several cores.
        let (mut cuts, mut acc) = (vec![0], 0);
        for (i, b) in doc.blocks.iter().enumerate() {
            acc += b.len as usize + 40;
            if acc > (total + doc.blocks.len() * 40) / parts { cuts.push(i + 1); acc = 0 }
        }
        cuts.push(doc.blocks.len());
        std::thread::scope(|s| {
            let hs: Vec<_> = cuts.windows(2).map(|w| {
                let (a, b, run, blocks) = (w[0], w[1], &run, &doc.blocks);
                s.spawn(move || run(&blocks[a..b], a as u32 * 100))
            }).collect();
            hs.into_iter().flat_map(|h| h.join().map_or(vec![], |r| r.0)).collect()
        })
    };
    let pages = paginate(&rows, cfg.text_h());
    Laid { doc, rows, pages }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn blank_lines_do_not_repeat_the_text_after_them() {
        let cfg = Cfg { font: "Georgia".into(), size: 19.0, leading: 1.45, justify: true, theme: theme(1, false), w: 440.0, h: 900.0, scale: 1.0, top: Cfg::TOP, bottom: Cfg::BOTTOM };
        let doc = crate::html::parse("<p>one<br><br>two<br>three</p>", false, vec![], &|_| vec![]);
        let l = lay_out(doc, &cfg, "en", &|_| None);
        let glyphs: Vec<isize> = l.rows.iter().flat_map(|r| &r.items).filter_map(|i| match i { Item::Line { line, .. } => Some(unsafe { line.glyph_count() }), _ => None }).collect();
        assert_eq!(glyphs, [3, 0, 3, 5]);
    }
}
