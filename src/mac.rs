//! Small bridges to macOS services.
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_app_kit::*;
use objc2_foundation::*;
use std::path::Path;

pub fn rich_text_to_html(path: &Path) -> Option<String> {
    unsafe {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let opts = NSDictionary::new();
        let s = NSAttributedString::initWithURL_options_documentAttributes_error(NSAttributedString::alloc(), &url, &opts, None).ok()?;
        let val: Retained<objc2::runtime::AnyObject> = NSHTMLTextDocumentType.to_owned().into();
        let attrs = NSDictionary::from_retained_objects(&[NSDocumentTypeDocumentAttribute], &[val]);
        let d = s.dataFromRange_documentAttributes_error(NSRange::new(0, s.length()), &attrs).ok()?;
        Some(crate::text::decode(&d.to_vec()))
    }
}

fn svg(d: &[u8]) -> Option<Retained<NSImage>> {
    let s = crate::text::svg_source(d);
    let i = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(s.as_bytes()))?;
    (i.size().width > 0.0 && i.size().height > 0.0).then_some(i)
}

pub fn svg_size(d: &[u8]) -> Option<(f64, f64)> { svg(d).map(|i| (i.size().width, i.size().height)) }

pub fn svg_image(d: &[u8], px: f64) -> Option<objc2_core_foundation::CFRetained<objc2_core_graphics::CGImage>> {
    let i = svg(d)?;
    let s = i.size();
    let k = px / s.width.max(s.height);
    let mut r = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(s.width * k, s.height * k));
    let img = unsafe { i.CGImageForProposedRect_context_hints(&mut r, None, None) }?;
    Some(img.into())
}
