mod app; mod book; mod css; mod engine; mod entities; mod epub; mod html; mod layout; mod mac; mod mobi; mod other; mod pdf; mod selftest; mod state; mod text; mod zip;

fn main() {
    let mut a = std::env::args_os().skip(1);
    match a.next().as_ref().and_then(|s| s.to_str()) {
        Some("--test") => selftest::run(),
        // The app starts itself this way to convert a document at arm's length; see `other::rich_text`.
        Some("--convert") => if let (Some(i), Some(o)) = (a.next(), a.next()) && let Some(h) = mac::rich_text_to_html(i.as_ref()) { let _ = std::fs::write(o, h); },
        _ => app::run(),
    }
}
