// Swift wrappers for the Rust engine.
import UIKit

private func take(_ p: UnsafeMutablePointer<CChar>?) -> String {
    guard let p else { return "" }
    defer { rv_string_free(p) }
    return String(cString: p)
}

struct Failure: LocalizedError { let errorDescription: String? }

struct Contents: Identifiable { let id: Int, title: String, depth: Int }

/// An open book. The engine locks what it shares, so any thread may call it.
final class Book: @unchecked Sendable {
    let raw: OpaquePointer
    let title: String, author: String, fixed: Bool, rtl: Bool, sections: Int

    init(_ url: URL) throws {
        var error: UnsafeMutablePointer<CChar>?
        guard let p = rv_open(url.path, &error) else { throw Failure(errorDescription: take(error)) }
        raw = p
        (title, author, fixed, rtl, sections) = (take(rv_title(p)), take(rv_author(p)), rv_fixed(p), rv_rtl(p), rv_sections(p))
    }
    deinit { rv_book_free(raw) }

    func cover(_ px: Double) -> CGImage? { rv_cover(raw, px) }

    /// May read the whole book when it has no contents list, so keep it off the main thread.
    func contents() -> [Contents] {
        (0..<rv_toc_count(raw)).map { i in
            var depth = 0
            return Contents(id: i, title: take(rv_toc(raw, i, &depth)), depth: depth)
        }
    }
}

/// A book laid out at one size and style.
final class Engine: @unchecked Sendable {
    let raw: OpaquePointer, book: Book

    init(_ book: Book, _ look: Look, dark: Bool, page: CGSize, scale: CGFloat, top: CGFloat, bottom: CGFloat) {
        self.book = book
        raw = look.font.withCString { font in
            var s = RvStyle(font: font, size: look.size, leading: look.leading, justify: look.justify, theme: Int32(look.theme), system_dark: dark,
                            w: page.width, h: page.height, scale: scale, top: top, bottom: bottom)
            return rv_engine(book.raw, &s)
        }
    }
    deinit { rv_engine_free(raw) }

    private func some(_ l: RvLoc) -> RvLoc? { l.ok ? l : nil }
    func locate(_ sec: Int, _ off: UInt32) -> RvLoc? { some(rv_locate(raw, sec, off)) }
    func next(_ l: RvLoc) -> RvLoc? { some(rv_next(raw, l)) }
    func prev(_ l: RvLoc) -> RvLoc? { some(rv_prev(raw, l)) }
    func at(_ progress: Double) -> RvLoc? { some(rv_at_progress(raw, progress)) }
    func off(_ l: RvLoc) -> UInt32 { rv_off(raw, l) }
    func progress(_ l: RvLoc) -> Double { rv_progress(raw, l) }
    func text(_ l: RvLoc) -> String { take(rv_page_text(raw, l)) }
    func shot(_ l: RvLoc, _ side: Int32, _ hit: RvPos?) -> CGImage? { rv_shot(raw, l, side, hit ?? RvPos()) }
    func position(of c: Contents) -> RvPos? { let p = rv_toc_pos(book.raw, raw, c.id); return p.ok ? p : nil }
    func chapter(_ l: RvLoc) -> Int? { let i = rv_chapter(book.raw, raw, l); return i < 0 ? nil : i }
    func find(_ q: String, _ sec: Int, _ off: UInt32, forward: Bool) -> RvPos? { let p = rv_find(raw, q, sec, off, forward); return p.ok ? p : nil }

    enum Link { case place(RvPos), web(URL), dead }
    func link(_ l: RvLoc, _ p: CGPoint) -> Link? {
        var pos = RvPos(), url: UnsafeMutablePointer<CChar>?
        guard rv_link(raw, l, p.x, p.y, &pos, &url) else { return nil }
        if pos.ok { return .place(pos) }
        return URL(string: take(url)).map { .web($0) } ?? .dead
    }
}

/// How pages look and turn.
struct Look: Codable, Equatable {
    enum Turn: Int, Codable, CaseIterable { case flip, slide, none }
    var font = "Iowan Old Style", size = UIDevice.current.userInterfaceIdiom == .phone ? 18.0 : 19, leading = 1.45, theme = 0, justify = true, turn = Turn.flip

    static let fonts = ["Iowan Old Style", "Charter", "Georgia", "Palatino", "Baskerville", "Hoefler Text", "Times New Roman", "Avenir Next", "Helvetica Neue", "Verdana"]
    static let themes = ["Match System", "Paper", "White", "Sepia", "Dark"]
    static let leadings = [("Tight", 1.3), ("Normal", 1.45), ("Loose", 1.65)]

    static func colors(_ theme: Int, dark: Bool) -> (paper: UIColor, ink: UIColor) {
        var v = [Double](repeating: 0, count: 6)
        rv_theme(Int32(theme), dark, &v)
        return (UIColor(red: v[0], green: v[1], blue: v[2], alpha: 1), UIColor(red: v[3], green: v[4], blue: v[5], alpha: 1))
    }
}
