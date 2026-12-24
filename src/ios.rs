//! The C interface that the iPhone and iPad app calls; see `ios/Bookstacker.h`. Also draws SVG, which iOS does not.
//! Strings returned here are freed with `rv_string_free`; images follow Core Foundation's "create" rule.
use crate::book::{Book, Content, Toc};
use crate::engine::{self, Engine, Hit, Loc, Pic, Side};
use crate::layout::{self, Cfg};
use objc2_core_foundation::{CFRetained, CFString, CFURL};
use objc2_core_graphics::*;
use objc2_core_text::{CTFont, kCTFontURLAttribute};
use std::ffi::{CStr, CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::{Arc, LazyLock, OnceLock};

pub struct RvBook { book: Arc<Book>, toc: OnceLock<Vec<Toc>> }

#[repr(C)] #[derive(Clone, Copy, Default)]
pub struct RvLoc { sec: usize, page: usize, ok: bool }
impl From<Option<Loc>> for RvLoc { fn from(l: Option<Loc>) -> Self { l.map_or(RvLoc::default(), |l| RvLoc { sec: l.sec, page: l.page, ok: true }) } }
impl RvLoc { fn loc(self) -> Loc { Loc { sec: self.sec, page: self.page } } }

#[repr(C)] #[derive(Clone, Copy, Default)]
pub struct RvPos { sec: usize, off: u32, len: u32, ok: bool }

#[repr(C)]
pub struct RvStyle { font: *const c_char, size: f64, leading: f64, justify: bool, theme: i32, system_dark: bool, w: f64, h: f64, scale: f64, top: f64, bottom: f64 }

/// A panic must not cross into Swift.
fn guard<T>(other: T, f: impl FnOnce() -> T) -> T { catch_unwind(AssertUnwindSafe(f)).unwrap_or(other) }
unsafe fn str<'a>(s: *const c_char) -> std::borrow::Cow<'a, str> { if s.is_null() { "".into() } else { unsafe { CStr::from_ptr(s) }.to_string_lossy() } }
fn give(s: &str) -> *mut c_char { CString::new(s.replace('\0', "")).unwrap().into_raw() }
fn image(p: Option<Pic>) -> *mut CGImage { p.map_or(null_mut(), |p| CFRetained::into_raw(p).as_ptr()) }

impl RvBook {
    /// The book's own contents list, or one guessed from its headings.
    fn toc(&self) -> &[Toc] {
        self.toc.get_or_init(|| {
            let own = &self.book.toc;
            if own.len() >= 3 || self.book.fixed() { return own.clone() }
            let g = guard(vec![], || self.book.guess_toc());
            if g.len() > own.len() { g } else { own.clone() }
        })
    }
}

#[unsafe(no_mangle)] unsafe extern "C" fn rv_string_free(s: *mut c_char) { if !s.is_null() { drop(unsafe { CString::from_raw(s) }) } }

#[unsafe(no_mangle)] unsafe extern "C" fn rv_open(path: *const c_char, error: *mut *mut c_char) -> *mut RvBook {
    match Book::open(Path::new(&*unsafe { str(path) })) {
        Ok(b) => Box::into_raw(Box::new(RvBook { book: Arc::new(b), toc: OnceLock::new() })),
        Err(e) => { unsafe { *error = give(&e) }; null_mut() }
    }
}
#[unsafe(no_mangle)] unsafe extern "C" fn rv_book_free(b: *mut RvBook) { drop(unsafe { Box::from_raw(b) }) }
#[unsafe(no_mangle)] extern "C" fn rv_title(b: &RvBook) -> *mut c_char { give(&b.book.title) }
#[unsafe(no_mangle)] extern "C" fn rv_author(b: &RvBook) -> *mut c_char { give(&b.book.author) }
#[unsafe(no_mangle)] extern "C" fn rv_fixed(b: &RvBook) -> bool { b.book.fixed() }
#[unsafe(no_mangle)] extern "C" fn rv_rtl(b: &RvBook) -> bool { b.book.rtl }
#[unsafe(no_mangle)] extern "C" fn rv_sections(b: &RvBook) -> usize { b.book.weights.len() }
#[unsafe(no_mangle)] extern "C" fn rv_cover(b: &RvBook, px: f64) -> *mut CGImage { image(guard(None, || engine::cover(&b.book, px))) }
#[unsafe(no_mangle)] extern "C" fn rv_toc_count(b: &RvBook) -> usize { b.toc().len() }
#[unsafe(no_mangle)] unsafe extern "C" fn rv_toc(b: &RvBook, i: usize, depth: *mut usize) -> *mut c_char {
    let Some(t) = b.toc().get(i) else { return null_mut() };
    unsafe { *depth = t.depth }
    give(&t.title)
}

#[unsafe(no_mangle)] unsafe extern "C" fn rv_engine(b: &RvBook, s: &RvStyle) -> *mut Engine {
    let cfg = Cfg { font: unsafe { str(s.font) }.into_owned(), size: s.size, leading: s.leading, justify: s.justify, theme: layout::theme(s.theme.max(0) as usize, s.system_dark),
        w: s.w, h: s.h, scale: s.scale, top: s.top, bottom: s.bottom };
    Box::into_raw(Box::new(Engine::new(b.book.clone(), cfg)))
}
#[unsafe(no_mangle)] unsafe extern "C" fn rv_engine_free(e: *mut Engine) { drop(unsafe { Box::from_raw(e) }) }
/// Red, green, blue of the paper, then of the text.
#[unsafe(no_mangle)] unsafe extern "C" fn rv_theme(theme: i32, system_dark: bool, out: *mut f64) {
    let t = layout::theme(theme.max(0) as usize, system_dark);
    for (i, v) in t.bg.iter().chain(&t.fg).enumerate() { unsafe { *out.add(i) = *v } }
}

#[unsafe(no_mangle)] extern "C" fn rv_locate(e: &Engine, sec: usize, off: u32) -> RvLoc { guard(None, || e.locate(sec, off)).into() }
#[unsafe(no_mangle)] extern "C" fn rv_next(e: &Engine, l: RvLoc) -> RvLoc { guard(None, || e.next(l.loc())).into() }
#[unsafe(no_mangle)] extern "C" fn rv_prev(e: &Engine, l: RvLoc) -> RvLoc { guard(None, || e.prev(l.loc())).into() }
#[unsafe(no_mangle)] extern "C" fn rv_at_progress(e: &Engine, f: f64) -> RvLoc { guard(None, || e.at_progress(f)).into() }
#[unsafe(no_mangle)] extern "C" fn rv_off(e: &Engine, l: RvLoc) -> u32 { guard(0, || e.off(l.loc())) }
#[unsafe(no_mangle)] extern "C" fn rv_progress(e: &Engine, l: RvLoc) -> f64 { guard(0.0, || e.progress(l.loc())) }
#[unsafe(no_mangle)] extern "C" fn rv_page_text(e: &Engine, l: RvLoc) -> *mut c_char { give(&guard(String::new(), || e.page_text(l.loc()))) }

/// `side`: 0 a page on its own, 1 the left of two, 2 the right of two.
#[unsafe(no_mangle)] extern "C" fn rv_shot(e: &Engine, l: RvLoc, side: i32, hit: RvPos) -> *mut CGImage {
    let side = match side { 1 => Side::Left, 2 => Side::Right, _ => Side::Single };
    image(guard(None, || e.shot(l.loc(), side, hit.ok.then_some(Hit { sec: hit.sec, off: hit.off, len: hit.len }))))
}

#[unsafe(no_mangle)] extern "C" fn rv_toc_pos(b: &RvBook, e: &Engine, i: usize) -> RvPos {
    b.toc().get(i).map_or(RvPos::default(), |t| RvPos { sec: t.sec, off: guard(0, || e.frag_off(t.sec, &t.frag)), len: 0, ok: true })
}
/// The contents entry for a page, or -1.
#[unsafe(no_mangle)] extern "C" fn rv_chapter(b: &RvBook, e: &Engine, l: RvLoc) -> isize {
    let at = (l.sec, rv_off(e, l));
    guard(None, || if b.toc().len() == e.book.toc.len() { e.chapter(l.loc()) } else {
        b.toc().iter().rposition(|t| t.sec < at.0 || t.sec == at.0 && e.frag_off(t.sec, &t.frag) <= at.1)
    }).map_or(-1, |i| i as isize)
}

#[unsafe(no_mangle)] unsafe extern "C" fn rv_find(e: &Engine, q: *const c_char, sec: usize, off: u32, forward: bool) -> RvPos {
    let q = unsafe { str(q) };
    guard(None, || e.find(&q, (sec, off), forward)).map_or(RvPos::default(), |h| RvPos { sec: h.sec, off: h.off, len: h.len, ok: true })
}

/// A link under a point: a place in the book in `pos`, or a web address in `url`.
#[unsafe(no_mangle)] unsafe extern "C" fn rv_link(e: &Engine, l: RvLoc, x: f64, y: f64, pos: *mut RvPos, url: *mut *mut c_char) -> bool {
    let Some(h) = guard(None, || e.link_at(l.loc(), x, y)) else { return false };
    if let Content::Reflow(src) = &e.book.content && let Some((sec, f)) = guard(None, || src.resolve(l.sec, &h)) {
        let off = guard(0, || e.frag_off(sec, &f));
        unsafe { *pos = RvPos { sec, off, len: 0, ok: true } }
        return true;
    }
    if h.starts_with("http://") || h.starts_with("https://") { unsafe { *url = give(&h) } }
    true
}

fn svg(d: &[u8]) -> Option<resvg::usvg::Tree> {
    use resvg::usvg::{FontdbResolver, ImageHrefResolver, Options, Resolvers, Tree, fontdb::Database};
    // Fonts load only if a picture holds text.
    static FONTS: LazyLock<FontdbResolver> = LazyLock::new(|| FontdbResolver::new(|| {
        let mut db = Database::new();
        // Core Text knows where the fonts are; in the simulator it is not /System/Library/Fonts.
        let times = unsafe { CTFont::with_name(&CFString::from_static_str("Times New Roman"), 12.0, null()).attribute(kCTFontURLAttribute) };
        if let Some(fonts) = times.and_then(|u| u.downcast::<CFURL>().ok()?.to_file_path()).as_deref().and_then(|p| p.parent()?.parent()) {
            for d in ["Core", "CoreAddition", "CoreUI"] { db.load_fonts_dir(fonts.join(d)) }
        }
        db.set_serif_family("Times New Roman");
        db.set_sans_serif_family("Helvetica");
        db
    }));
    let s = crate::text::svg_source(d);
    // A picture may embed other pictures, but must not name files on the device.
    let images = ImageHrefResolver { resolve_string: Box::new(|_, _, _| None), ..Default::default() };
    let r = Resolvers { font: &*FONTS, image_href: images };
    guard(None, || Tree::from_str(&s, &Options::default(), &r).ok())
}
pub fn svg_size(d: &[u8]) -> Option<(f64, f64)> { svg(d).map(|t| (t.size().width() as f64, t.size().height() as f64)) }
pub fn svg_image(d: &[u8], px: f64) -> Option<Pic> {
    use resvg::tiny_skia::{Pixmap, Transform};
    let t = svg(d)?;
    let (w, h) = (t.size().width(), t.size().height());
    let k = (px.min(4096.0) as f32) / w.max(h);
    let mut p = Pixmap::new((w * k).round().max(1.0) as u32, (h * k).round().max(1.0) as u32)?;
    guard((), || resvg::render(&t, Transform::from_scale(k, k), &mut p.as_mut()));
    let (w, h) = (p.width() as usize, p.height() as usize);
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }));
    unsafe {
        let c = CGBitmapContextCreate(p.data_mut().as_mut_ptr() as *mut c_void, w, h, 8, w * 4, space.as_deref(), CGImageAlphaInfo::PremultipliedLast.0)?;
        CGBitmapContextCreateImage(Some(&c)) // copies the pixels
    }
}
