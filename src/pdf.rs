//! PDF through Core Graphics.
use crate::book::{Book, Content, Frag, Toc};
use objc2_core_foundation::*;
use objc2_core_graphics::*;
use std::path::Path;

pub struct Pdf { pub doc: CFRetained<CGPDFDocument> }
// Safety: every access goes through the Mutex in `Content::Pdf`.
unsafe impl Send for Pdf {}

impl Pdf {
    fn page(&self, i: usize) -> Option<CFRetained<CGPDFPage>> { CGPDFDocument::page(Some(&self.doc), i + 1) }
    /// Page size in points with rotation applied.
    pub fn size(&self, i: usize) -> (f64, f64) {
        let Some(p) = self.page(i) else { return (612.0, 792.0) };
        let r = CGPDFPage::box_rect(Some(&p), CGPDFBox::CropBox).size;
        let (w, h) = if CGPDFPage::rotation_angle(Some(&p)) % 180 != 0 { (r.height, r.width) } else { (r.width, r.height) };
        if w > 1.0 && h > 1.0 { (w, h) } else { (612.0, 792.0) }
    }
    /// Draws into `rect` of an unflipped context, on white.
    pub fn draw(&self, i: usize, c: &CGContext, rect: CGRect) {
        let Some(p) = self.page(i) else { return };
        let c = Some(c);
        CGContext::save_g_state(c);
        CGContext::set_rgb_fill_color(c, 1.0, 1.0, 1.0, 1.0);
        CGContext::fill_rect(c, rect);
        CGContext::clip_to_rect(c, rect);
        // drawing_transform never enlarges, so scale separately.
        let (w, _) = self.size(i);
        let s = rect.size.width / w;
        CGContext::translate_ctm(c, rect.origin.x, rect.origin.y);
        CGContext::scale_ctm(c, s, s);
        let unit = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(rect.size.width / s, rect.size.height / s));
        CGContext::concat_ctm(c, CGPDFPage::drawing_transform(Some(&p), CGPDFBox::CropBox, unit, 0, true));
        CGContext::draw_pdf_page(c, Some(&p));
        CGContext::restore_g_state(c);
    }
}

pub fn open(path: &Path) -> Result<Book, String> {
    let url = CFURL::from_file_path(path).ok_or("Bad file path.")?;
    let doc = CGPDFDocument::with_url(Some(&url)).ok_or("This PDF is damaged.")?;
    let d = Some(&*doc);
    if CGPDFDocument::is_encrypted(d) && !CGPDFDocument::is_unlocked(d)
        && !unsafe { CGPDFDocument::unlock_with_password(d, std::ptr::NonNull::from(c"").cast()) } {
        return Err(if cfg!(target_os = "ios") { "This PDF needs a password, so Bookstacker cannot open it." } else { "This PDF needs a password. Open it in Preview." }.into())
    }
    let n = CGPDFDocument::number_of_pages(d);
    let mut toc = vec![];
    if let Some(o) = doc.outline() { outline(&o, 0, n, &mut toc) }
    let title = unsafe {
        let mut s = std::ptr::null_mut();
        let info = CGPDFDocument::info(d);
        if !info.is_null() && CGPDFDictionary::string(info, std::ptr::NonNull::from(c"Title").cast(), &mut s) {
            CGPDFString::text_string(s).map_or(String::new(), |s| s.to_string())
        } else { String::new() }
    };
    let mut b = Book::new(Content::Pdf(Pdf { doc }.into()), vec![1; n]);
    // Authoring tools leave junk titles such as "Microsoft Word - draft3.doc".
    if !title.contains("Microsoft") && !title.to_lowercase().starts_with("untitled") && !title.contains(".") { b.title = title }
    b.toc = toc;
    Ok(b)
}

fn outline(d: &CFDictionary, depth: usize, n: usize, out: &mut Vec<Toc>) {
    if depth > 6 || out.len() > 3000 { return }
    unsafe {
        let get = |k: &CFString| (d.value(k as *const _ as *const _) as *const CFType).as_ref();
        let page = get(kCGPDFOutlineDestination).and_then(|v| v.downcast_ref::<CFNumber>()).and_then(|v| v.as_i64());
        let title = get(kCGPDFOutlineTitle).and_then(|v| v.downcast_ref::<CFString>()).map(|s| s.to_string());
        if let (Some(p), Some(t)) = (page, title) && p >= 1 && p as usize <= n {
            out.push(Toc { title: t, depth: depth.saturating_sub(1), sec: p as usize - 1, frag: Frag::Top });
        }
        if let Some(kids) = get(kCGPDFOutlineChildren).and_then(|v| v.downcast_ref::<CFArray>()) {
            for i in 0..kids.count() {
                if let Some(k) = (kids.value_at_index(i) as *const CFType).as_ref().and_then(|v| v.downcast_ref::<CFDictionary>()) {
                    outline(k, depth + 1, n, out)
                }
            }
        }
    }
}
