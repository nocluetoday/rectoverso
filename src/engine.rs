//! One book at one size and theme: lays out sections on demand, draws pages, caches both.
use crate::book::{Book, Content, Frag};
use crate::layout::{Cfg, Item, Laid, Theme, lay_out, make_font};
use objc2_core_foundation::*;
use objc2_core_graphics::*;
use objc2_core_text::*;
use objc2_image_io::*;
use std::collections::HashMap;
use std::ptr::null_mut;
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord, Hash)]
pub struct Loc { pub sec: usize, pub page: usize }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Side { Single, Left, Right }

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Hit { pub sec: usize, pub off: u32, pub len: u32 }

type Cell = Arc<OnceLock<Arc<Laid>>>;
pub type Pic = CFRetained<CGImage>;

pub struct Engine {
    pub book: Arc<Book>, pub cfg: Cfg,
    secs: Mutex<HashMap<usize, Cell>>,
    shots: Mutex<Vec<((Loc, Side), Pic)>>,
    dims: Mutex<HashMap<(usize, String), Option<(f64, f64)>>>,
}

unsafe extern "C-unwind" {
    fn CGBitmapContextCreate(data: *mut u8, w: usize, h: usize, bpc: usize, row: usize, space: Option<&CGColorSpace>, info: u32) -> Option<std::ptr::NonNull<CGContext>>;
}

fn cf_dict(kv: &[(&CFString, &CFType)]) -> CFRetained<CFDictionary<CFString, CFType>> {
    let (k, v): (Vec<_>, Vec<_>) = kv.iter().copied().unzip();
    CFDictionary::from_slices(&k, &v)
}

fn is_svg(d: &[u8]) -> bool {
    let h = String::from_utf8_lossy(&d[..d.len().min(600)]).to_lowercase();
    h.trim_start_matches('\u{FEFF}').trim_start().starts_with('<') && h.contains("<svg") || h.starts_with("<svg:svg")
}

fn image_dims(d: &[u8]) -> Option<(f64, f64)> {
    if is_svg(d) { return crate::native::svg_size(d) }
    unsafe {
        let s = CGImageSource::with_data(&CFData::from_bytes(d), None)?;
        let p = s.properties_at_index(0, None)?;
        let get = |k: &CFString| (p.value(k as *const _ as *const _) as *const CFNumber).as_ref().and_then(|n| n.as_f64());
        let (w, h) = (get(kCGImagePropertyPixelWidth)?, get(kCGImagePropertyPixelHeight)?);
        Some(if get(kCGImagePropertyOrientation).unwrap_or(1.0) >= 5.0 { (h, w) } else { (w, h) })
    }
}

/// Decodes at the size it will be shown, which is much cheaper than full size for scans and photos.
fn decode_image(d: &[u8], px: f64) -> Option<Pic> {
    if is_svg(d) { return crate::native::svg_image(d, px) }
    unsafe {
        let s = CGImageSource::with_data(&CFData::from_bytes(d), None)?;
        let yes = CFBoolean::new(true);
        let max = CFNumber::new_f64(px.max(1.0).ceil());
        let o = cf_dict(&[(kCGImageSourceCreateThumbnailFromImageAlways, yes), (kCGImageSourceCreateThumbnailWithTransform, yes), (kCGImageSourceThumbnailMaxPixelSize, &max)]);
        s.thumbnail_at_index(0, Some(o.as_opaque())).or_else(|| s.image_at_index(0, None))
    }
}

/// The cover: the first picture near the start of the book, or its first page.
pub fn cover(book: &Arc<Book>, px: f64) -> Option<Pic> {
    match &book.content {
        Content::Reflow(_) => {
            let get = |sec, src: &str| decode_image(&book.resource(sec, src)?, px).filter(|p| CGImage::width(Some(p)) > 60 && CGImage::height(Some(p)) > 60);
            // Without a named cover, the first picture near the front is usually it.
            book.cover.as_ref().and_then(|c| get(0, c)).or_else(|| (0..book.weights.len().min(3)).find_map(|sec| get(sec, &book.doc(sec).images.first()?.src)))
        }
        Content::Images(f) => decode_image(&f(0)?, px),
        Content::Pdf(p) => {
            let (w, h) = p.lock().unwrap().size(0);
            let k = px / w.max(h);
            let c = canvas((w * k).round() as usize, (h * k).round() as usize)?;
            p.lock().unwrap().draw(0, &c, rect(0.0, 0.0, (w * k).round(), (h * k).round()));
            CGBitmapContextCreateImage(Some(&c))
        }
    }
}

/// A 32-bit little-endian bitmap, alpha ignored: the display's native layout.
fn canvas(w: usize, h: usize) -> Option<CFRetained<CGContext>> {
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }));
    unsafe { CGBitmapContextCreate(null_mut(), w, h, 8, 0, space.as_deref(), 6 | (2 << 12)).map(|c| CFRetained::from_raw(c)) }
}

impl Engine {
    pub fn new(book: Arc<Book>, cfg: Cfg) -> Engine {
        Engine { book, cfg, secs: Default::default(), shots: Default::default(), dims: Default::default() }
    }

    pub fn laid(&self, sec: usize) -> Arc<Laid> {
        let cell = {
            let mut m = self.secs.lock().unwrap();
            if m.len() > 6 && !m.contains_key(&sec) { m.retain(|k, _| k.abs_diff(sec) <= 2) }
            m.entry(sec).or_default().clone()
        };
        cell.get_or_init(|| {
            let make = || {
                let measure = |i: &crate::html::Image| {
                    let key = (sec, i.src.clone());
                    if let Some(d) = self.dims.lock().unwrap().get(&key) { return *d }
                    let d = self.book.resource(sec, &i.src).and_then(|d| image_dims(&d));
                    self.dims.lock().unwrap().insert(key, d);
                    d
                };
                lay_out(self.book.doc(sec), &self.cfg, &self.book.lang, &measure)
            };
            // A chapter that defeats the parser becomes empty instead of taking the app down.
            Arc::new(std::panic::catch_unwind(std::panic::AssertUnwindSafe(make))
                .unwrap_or_else(|_| Laid { doc: Default::default(), rows: vec![], pages: vec![] }))
        }).clone()
    }

    pub fn pages(&self, sec: usize) -> usize { if self.book.fixed() { 1 } else { self.laid(sec).pages.len() } }

    pub fn next(&self, l: Loc) -> Option<Loc> {
        if l.page + 1 < self.pages(l.sec) { return Some(Loc { page: l.page + 1, ..l }) }
        (l.sec + 1..self.book.weights.len()).find(|&s| self.pages(s) > 0).map(|sec| Loc { sec, page: 0 })
    }
    pub fn prev(&self, l: Loc) -> Option<Loc> {
        if l.page > 0 { return Some(Loc { page: l.page - 1, ..l }) }
        (0..l.sec).rev().find_map(|sec| { let n = self.pages(sec); (n > 0).then(|| Loc { sec, page: n - 1 }) })
    }
    /// The page showing a position, or the nearest one with content.
    pub fn locate(&self, sec: usize, off: u32) -> Option<Loc> {
        let sec = sec.min(self.book.weights.len().checked_sub(1)?);
        if self.book.fixed() { return Some(Loc { sec, page: 0 }) }
        let l = self.laid(sec);
        if l.pages.is_empty() { let at = Loc { sec, page: 0 }; return self.next(at).or_else(|| self.prev(at)) }
        Some(Loc { sec, page: l.pages.partition_point(|p| p.off <= off).saturating_sub(1) })
    }
    pub fn off(&self, l: Loc) -> u32 { if self.book.fixed() { 0 } else { self.laid(l.sec).pages.get(l.page).map_or(0, |p| p.off) } }

    pub fn frag_off(&self, sec: usize, f: &Frag) -> u32 {
        if self.book.fixed() { return 0 }
        match f {
            Frag::Top => 0,
            Frag::Off(o) => *o,
            Frag::Id(i) => self.laid(sec).doc.anchors.get(i).copied().unwrap_or(0),
            Frag::Byte(b) => self.laid(sec).doc.offset_of_byte(*b),
        }
    }

    pub fn progress(&self, l: Loc) -> f64 {
        let w = &self.book.weights;
        let total: usize = w.iter().sum::<usize>().max(1);
        let before: usize = w[..l.sec].iter().sum();
        let last = self.next(l).is_none();
        if last { return 1.0 }
        (before as f64 + w[l.sec] as f64 * l.page as f64 / self.pages(l.sec).max(1) as f64) / total as f64
    }
    pub fn at_progress(&self, f: f64) -> Option<Loc> {
        let w = &self.book.weights;
        let mut left = f.clamp(0.0, 1.0) * w.iter().sum::<usize>() as f64;
        for (sec, &n) in w.iter().enumerate() {
            if left <= n as f64 {
                let p = self.pages(sec);
                if p > 0 { return Some(Loc { sec, page: ((left / n.max(1) as f64 * p as f64) as usize).min(p - 1) }) }
            }
            left = (left - n as f64).max(0.0);
        }
        self.prev(Loc { sec: w.len(), page: 0 })
    }

    /// Index of the contents entry that covers a page.
    pub fn chapter(&self, l: Loc) -> Option<usize> {
        let end = if self.book.fixed() { u32::MAX } else {
            self.laid(l.sec).pages.get(l.page + 1).map_or(u32::MAX, |p| p.off)
        };
        let mut best: Option<((usize, u32), usize)> = None;
        for (i, t) in self.book.toc.iter().enumerate() {
            if t.sec > l.sec { continue }
            let off = if t.sec == l.sec { self.frag_off(t.sec, &t.frag) } else if best.is_some_and(|b| b.0.0 > t.sec) { continue } else { 0 };
            if t.sec == l.sec && off > 0 && off >= end { continue }
            if best.is_none_or(|b| (t.sec, off) >= b.0) { best = Some(((t.sec, off), i)) }
        }
        best.map(|b| b.1)
    }

    pub fn find(&self, query: &str, from: (usize, u32), forward: bool) -> Option<Hit> {
        let fold = |s: &str| s.to_lowercase().replace(['\u{2019}', '\u{2018}'], "'").replace(['\u{201C}', '\u{201D}'], "\"").replace('\u{A0}', " ");
        let q = fold(query);
        if q.is_empty() || self.book.fixed() { return None }
        let len = q.encode_utf16().count() as u32;
        let n = self.book.weights.len();
        let hits = |sec: usize| {
            let mut v = vec![];
            self.book.doc(sec).each_text(&mut |b| {
                let t = fold(&b.text);
                let mut at = 0;
                while let Some(i) = t[at..].find(&q) {
                    v.push(b.off + t[..at + i].encode_utf16().count() as u32);
                    at += i + q.len();
                }
            });
            v
        };
        // Visit every section once and the starting one twice, so the search wraps around.
        for k in 0..=n {
            let sec = if forward { (from.0 + k) % n } else { (from.0 + n - k % n) % n };
            let v = hits(sec);
            let ok = |o: &&u32| if k == 0 { if forward { **o > from.1 } else { **o < from.1 } } else { true };
            let h = if forward { v.iter().find(ok) } else { v.iter().rev().find(ok) };
            if let Some(&off) = h { return Some(Hit { sec, off, len }) }
        }
        None
    }

    /// The link under a point in page coordinates (origin top left).
    pub fn link_at(&self, l: Loc, x: f64, y: f64) -> Option<String> {
        if self.book.fixed() { return None }
        let laid = self.laid(l.sec);
        let (x, y) = (x - self.cfg.left(), y - self.cfg.top);
        for &(ry, r) in &laid.pages.get(l.page)?.rows {
            let row = &laid.rows[r as usize];
            if y < ry - 3.0 || y > ry + row.h + 3.0 { continue }
            for it in &row.items {
                let off = match it {
                    Item::Line { x: lx, line, base, .. } => unsafe {
                        // Small targets such as note numbers deserve some slop.
                        let w = line.typographic_bounds(null_mut(), null_mut(), null_mut());
                        if x < lx - 6.0 || x > lx + w + 6.0 || *base < 0 { continue }
                        let near = |d: f64| *base + line.string_index_for_position(CGPoint::new((x - lx + d).clamp(0.0, w), 0.0)) as i64;
                        let mut hit = None;
                        for d in [0.0, -4.0, 4.0] { hit = hit.or_else(|| link_of(&laid, near(d))) }
                        if hit.is_some() { return hit }
                        continue;
                    },
                    Item::Image { x: ix, w, image, .. } if x >= *ix && x <= ix + w => *image,
                    _ => continue,
                };
                let mut found = None;
                laid.doc.each_text(&mut |b| for s in &b.spans { if s.st.image == Some(off) { found = s.st.link } });
                if let Some(i) = found { return Some(laid.doc.links[i as usize].clone()) }
            }
        }
        None
    }

    /// The words on a page, for screen readers.
    #[cfg(target_os = "ios")]
    pub fn page_text(&self, l: Loc) -> String {
        if self.book.fixed() { return String::new() }
        let laid = self.laid(l.sec);
        let (from, to) = (self.off(l), laid.pages.get(l.page + 1).map_or(u32::MAX, |p| p.off));
        let mut out = String::new();
        laid.doc.each_text(&mut |b| {
            if b.off >= to || b.off + b.len <= from { return }
            let t: Vec<u16> = b.text.encode_utf16().collect();
            let (s, e) = (from.saturating_sub(b.off) as usize, ((to - b.off) as usize).min(t.len()));
            if s < e { out.push_str(&String::from_utf16_lossy(&t[s..e]).replace(['\u{FFFC}', '\u{AD}'], "")); out.push('\n') }
        });
        out
    }

    pub fn shot(&self, l: Loc, side: Side, hit: Option<Hit>) -> Option<Pic> {
        let hit = hit.filter(|h| h.sec == l.sec);
        if hit.is_none() {
            let mut s = self.shots.lock().unwrap();
            if let Some(i) = s.iter().position(|e| e.0 == (l, side)) { let e = s.remove(i); let p = e.1.clone(); s.push(e); return Some(p) }
        }
        let p = objc2::rc::autoreleasepool(|_| self.draw(l, side, hit))?;
        if hit.is_none() {
            let mut s = self.shots.lock().unwrap();
            if s.len() >= 8 { s.remove(0); }
            s.push(((l, side), p.clone()));
        }
        Some(p)
    }

    fn draw(&self, l: Loc, side: Side, hit: Option<Hit>) -> Option<Pic> {
        let Cfg { w, h, scale, theme, .. } = self.cfg;
        let c = canvas((w * scale).round() as usize, (h * scale).round() as usize)?;
        let cx = Some(&*c);
        CGContext::scale_ctm(cx, scale, scale);
        fill(cx, theme.bg, 1.0);
        CGContext::fill_rect(cx, rect(0.0, 0.0, w, h));
        CGContext::set_interpolation_quality(cx, CGInterpolationQuality::High);
        if self.book.fixed() { self.draw_fixed(&c, l, side) } else { self.draw_text(&c, l, side, hit) }
        CGBitmapContextCreateImage(cx)
    }

    fn draw_fixed(&self, c: &CGContext, l: Loc, side: Side) {
        let Cfg { w, h, scale, top, bottom, .. } = self.cfg;
        // Pictures may come closer to the title bar and the page number than text does.
        let (top, bottom, m) = (top - 14.0, bottom - 20.0, if side == Side::Single { 8.0 } else { 0.0 });
        let place = |iw: f64, ih: f64| {
            let s = ((w - m * 2.0) / iw).min((h - top - bottom) / ih);
            let (dw, dh) = ((iw * s).round(), (ih * s).round());
            let x = match side { Side::Single => (w - dw) / 2.0, Side::Left => w - dw, Side::Right => 0.0 };
            rect(x.round(), (bottom + (h - top - bottom - dh) / 2.0).round(), dw, dh)
        };
        match &self.book.content {
            Content::Pdf(p) => {
                let p = p.lock().unwrap();
                let (pw, ph) = p.size(l.sec);
                p.draw(l.sec, c, place(pw, ph));
            }
            Content::Images(f) => {
                if let Some(i) = f(l.sec).and_then(|d| decode_image(&d, w.max(h) * scale)) {
                    let (iw, ih) = (CGImage::width(Some(&i)) as f64, CGImage::height(Some(&i)) as f64);
                    CGContext::draw_image(Some(c), place(iw, ih), Some(&i));
                }
            }
            _ => {}
        }
        if side != Side::Right { self.footer(c, l, &format!("{} of {}", l.sec + 1, self.book.weights.len()), 0.5, self.cfg.bottom - 37.0) }
    }

    fn footer(&self, c: &CGContext, _l: Loc, s: &str, flush: f64, y: f64) {
        unsafe {
            let f = make_font("Helvetica Neue", 11.0, 0);
            let a = cf_dict(&[(kCTFontAttributeName, &f), (kCTForegroundColorFromContextAttributeName, CFBoolean::new(true))]);
            let Some(s) = CFAttributedString::new(None, Some(&CFString::from_str(s)), Some(a.as_opaque())) else { return };
            let line = CTLine::with_attributed_string(&s);
            let (x, col) = (self.cfg.left(), self.cfg.col());
            let line = line.truncated_line(col, CTLineTruncationType::End, None).unwrap_or(line);
            let w = line.typographic_bounds(null_mut(), null_mut(), null_mut());
            fill(Some(c), self.cfg.theme.dim, 1.0);
            CGContext::set_text_position(Some(c), x + (col - w).max(0.0) * flush, y);
            line.draw(c);
        }
    }

    fn draw_text(&self, c: &CGContext, l: Loc, side: Side, hit: Option<Hit>) {
        let laid = self.laid(l.sec);
        let Some(page) = laid.pages.get(l.page) else { return };
        let cfg = &self.cfg;
        let Theme { dim, dark, .. } = cfg.theme;
        let cx = Some(c);
        let (left, top) = (cfg.left(), cfg.h - cfg.top);
        for &(ry, r) in &page.rows {
            for it in &laid.rows[r as usize].items {
                match it {
                    Item::Line { x, y, line, base } => unsafe {
                        let (px, py) = (left + x, top - ry - y);
                        if let Some(hit) = hit { self.highlight(c, line, *base, hit, px, py) }
                        CGContext::set_text_position(cx, px, py);
                        line.draw(c);
                    },
                    Item::Image { x, y, w, h, image } => {
                        let src = &laid.doc.images[*image as usize].src;
                        let Some(i) = self.book.resource(l.sec, src).and_then(|d| decode_image(&d, w.max(*h) * cfg.scale)) else { continue };
                        let r = rect(left + x, top - ry - y - h, *w, *h);
                        let a = CGImage::alpha_info(Some(&i));
                        let opaque = [CGImageAlphaInfo::None, CGImageAlphaInfo::NoneSkipFirst, CGImageAlphaInfo::NoneSkipLast].contains(&a);
                        // Black line art on a clear background would vanish on a dark page.
                        if dark && !opaque { fill(cx, [0.85, 0.85, 0.83], 1.0); CGContext::fill_rect(cx, r) }
                        CGContext::draw_image(cx, r, Some(&i));
                    }
                    Item::Rule { x, y, w } => {
                        fill(cx, dim, 0.5);
                        CGContext::fill_rect(cx, rect(left + x, top - ry - y - 1.0, *w, 0.5));
                    }
                }
            }
        }
        let pct = format!("{:.0}%", self.progress(l) * 100.0);
        let name = self.chapter(l).map(|i| self.book.toc[i].title.clone()).unwrap_or_default();
        let count = format!("{} of {}", l.page + 1, laid.pages.len());
        let y = cfg.bottom - 28.0;
        match side {
            Side::Left => { self.footer(c, l, &name, 0.0, y) }
            Side::Right => { self.footer(c, l, &format!("{count}   \u{00B7}   {pct}"), 1.0, y) }
            Side::Single => {
                // Leave space for the page count on a narrow page.
                let room = (((cfg.col() - 110.0) / 5.8) as usize).clamp(4, 48);
                let name: String = if name.chars().count() > room { name.chars().take(room - 2).chain("\u{2026}".chars()).collect() } else { name };
                self.footer(c, l, &name, 0.0, y);
                self.footer(c, l, &format!("{count}   \u{00B7}   {pct}"), 1.0, y)
            }
        }
    }

    unsafe fn highlight(&self, c: &CGContext, line: &CTLine, base: i64, hit: Hit, px: f64, py: f64) {
        unsafe {
            let r = line.string_range();
            let (a, b) = (hit.off as i64 - base, hit.off as i64 + hit.len as i64 - base);
            let (s, e) = (a.max(r.location as i64), b.min((r.location + r.length) as i64));
            if s >= e { return }
            let (x0, x1) = (line.offset_for_string_index(s as isize, null_mut()), line.offset_for_string_index(e as isize, null_mut()));
            let sz = self.cfg.size;
            fill(Some(c), if self.cfg.theme.dark { [0.5, 0.42, 0.1] } else { [1.0, 0.86, 0.35] }, 1.0);
            CGContext::fill_rect(Some(c), rect(px + x0.min(x1) - 1.0, py - sz * 0.28, (x1 - x0).abs() + 2.0, sz * 1.25));
        }
    }
}

fn link_of(laid: &Laid, off: i64) -> Option<String> {
    let mut found = None;
    laid.doc.each_text(&mut |b| {
        let o = off - b.off as i64;
        if o >= 0 && o < b.len as i64 && let Some(s) = b.spans.iter().find(|s| (s.start as i64..s.end as i64).contains(&o)) { found = s.st.link }
    });
    found.map(|i| laid.doc.links[i as usize].clone())
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> CGRect { CGRect::new(CGPoint::new(x, y), CGSize::new(w, h)) }
fn fill(c: Option<&CGContext>, k: [f64; 3], a: f64) { CGContext::set_rgb_fill_color(c, k[0], k[1], k[2], a) }

/// Writes a page to a PNG file; used by the self-test mode.
pub fn save_png(p: &CGImage, path: &std::path::Path) -> bool {
    unsafe {
        let Some(url) = CFURL::from_file_path(path) else { return false };
        let Some(d) = CGImageDestination::with_url(&url, &CFString::from_static_str("public.png"), 1, None) else { return false };
        d.add_image(p, None);
        d.finalize()
    }
}
