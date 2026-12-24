// The books on this device. They are plain files in the app's Documents folder, which the Files app also shows.
import SwiftUI
import UniformTypeIdentifiers

/// What is remembered about a book, by file name.
struct Record: Codable { var title = "", author = "", sec = 0, off: UInt32 = 0, progress = 0.0, opened: Date? }

/// A share of a book as whole percent, rounded as the page footer does.
func percent(_ p: Double) -> Int { Int((p * 100).rounded()) }

struct Item: Identifiable, Hashable { let name: String; var id: String { name } }

@MainActor final class Library: ObservableObject {
    @Published private(set) var items: [Item] = []
    @Published private(set) var records: [String: Record] = [:]
    @Published var look: Look { didSet { if look != oldValue { UserDefaults.standard.set(try? JSONEncoder().encode(look), forKey: "look") } } }
    /// The open book.
    @Published var reading: Item? { didSet { UserDefaults.standard.set(reading?.name, forKey: "reading") } }
    /// The book that was open when the app last ended, unless opening it is what ended the app.
    private var last: Item?
    @Published var problem: String?
    @Published private(set) var importing = 0

    static let documents = URL.documentsDirectory
    private static let file = URL.applicationSupportDirectory.appending(path: "books.json")
    private static let covers = URL.cachesDirectory.appending(path: "covers")
    nonisolated static let extensions = ["epub", "mobi", "azw", "azw3", "prc", "pdf", "fb2", "zip", "cbz", "txt", "md", "markdown", "html", "htm", "xhtml"]

    static var types: [UTType] {
        [.epub, .pdf, .plainText, .html, .zip] + ["mobi", "azw", "azw3", "prc", "fb2", "cbz", "md"].compactMap { UTType(filenameExtension: $0) }
    }

    init() {
        look = UserDefaults.standard.data(forKey: "look").flatMap { try? JSONDecoder().decode(Look.self, from: $0) } ?? Look()
        for d in [URL.applicationSupportDirectory, Self.covers] { try? FileManager.default.createDirectory(at: d, withIntermediateDirectories: true) }
        if let d = try? Data(contentsOf: Self.file), let r = try? JSONDecoder().decode([String: Record].self, from: d) { records = r }
        if !UserDefaults.standard.bool(forKey: "welcomed"), let w = Bundle.main.url(forResource: "Welcome to Bookstacker", withExtension: "md") {
            try? FileManager.default.copyItem(at: w, to: Self.documents.appending(path: w.lastPathComponent))
            UserDefaults.standard.set(true, forKey: "welcomed")
        }
        refresh()
        let d = UserDefaults.standard
        if let n = d.string(forKey: "reading"), !d.bool(forKey: "opening"), items.contains(Item(name: n)) { last = Item(name: n) }
        d.set(false, forKey: "opening")
    }

    /// Goes straight back to the last book, with no animation: the system ignores taps while one plays.
    func resume() {
        guard let i = last else { return }
        last = nil
        var t = Transaction()
        t.disablesAnimations = true
        if reading == nil { withTransaction(t) { reading = i } }
    }

    static func url(_ i: Item) -> URL { documents.appending(path: i.name) }
    func title(_ i: Item) -> String { records[i.name].map(\.title).flatMap { $0.isEmpty ? nil : $0 } ?? (i.name as NSString).deletingPathExtension }

    /// Most recently opened first, then new books by name.
    func refresh() {
        let names = (try? FileManager.default.contentsOfDirectory(atPath: Self.documents.path)) ?? []
        items = names.filter { !$0.hasPrefix(".") && Self.extensions.contains(($0 as NSString).pathExtension.lowercased()) }.map(Item.init)
        sort()
    }
    private func sort() {
        items.sort {
            let (a, b) = (records[$0.name]?.opened ?? .distantPast, records[$1.name]?.opened ?? .distantPast)
            return a == b ? title($0).localizedStandardCompare(title($1)) == .orderedAscending : a > b
        }
    }

    func update(_ i: Item, _ change: (inout Record) -> Void) {
        change(&records[i.name, default: Record()])
        save()
    }
    private func save() { try? JSONEncoder().encode(records).write(to: Self.file, options: .atomic) }

    func add(_ urls: [URL], open: Bool = false) {
        for u in urls {
            importing += 1
            Task {
                let r = await Task.detached { Result { try Self.bring(u) } }.value
                importing -= 1
                switch r {
                case .success(let name):
                    let i = Item(name: name)
                    records[name, default: Record()].opened = .now
                    save()
                    refresh()
                    if open { reading = i }
                case .failure(let e): problem = "\(u.lastPathComponent)\n\n\(e.localizedDescription)"
                }
            }
        }
    }

    /// Copies a file in, waiting for iCloud if need be, and returns its new name.
    nonisolated private static func bring(_ u: URL) throws -> String {
        let fm = FileManager.default, docs = URL.documentsDirectory
        let scoped = u.startAccessingSecurityScopedResource()
        defer { if scoped { u.stopAccessingSecurityScopedResource() } }
        // Files handed over by other apps arrive as copies in an inbox. They are not needed afterwards, even when refused.
        let folder = u.deletingLastPathComponent().resolvingSymlinksInPath().path
        defer { if folder == docs.appending(path: "Inbox").resolvingSymlinksInPath().path { try? fm.removeItem(at: u) } }
        // Opened in place from our own folder: nothing to copy.
        if folder == docs.resolvingSymlinksInPath().path { return u.lastPathComponent }
        guard extensions.contains(u.pathExtension.lowercased()) else { throw Failure(errorDescription: "Bookstacker on iPhone and iPad cannot open this kind of file.") }
        var name = u.lastPathComponent, n = 2, problem: NSError?, result: Result<Void, Error> = .success(())
        NSFileCoordinator().coordinate(readingItemAt: u, options: .withoutChanges, error: &problem) { src in
            result = Result {
                while fm.fileExists(atPath: docs.appending(path: name).path) {
                    if fm.contentsEqual(atPath: src.path, andPath: docs.appending(path: name).path) { return }
                    name = "\(u.deletingPathExtension().lastPathComponent) \(n).\(u.pathExtension)"
                    n += 1
                }
                let to = docs.appending(path: name)
                try fm.copyItem(at: src, to: to)
                // Refuse damaged and protected books now, rather than leaving them on the shelf.
                do { _ = try Book(to) } catch { try? fm.removeItem(at: to); throw error }
            }
        }
        if let problem { throw problem }
        try result.get()
        return name
    }

    func delete(_ i: Item) {
        do { try FileManager.default.removeItem(at: Self.url(i)) } catch { problem = error.localizedDescription; return }
        try? FileManager.default.removeItem(at: Self.coverFile(i))
        records[i.name] = nil
        save()
        refresh()
    }

    nonisolated private static func coverFile(_ i: Item) -> URL {
        URL.cachesDirectory.appending(path: "covers/\(i.name.replacingOccurrences(of: "/", with: "_")).jpg")
    }

    /// Reads a book's cover and names once, then keeps them.
    func cover(_ i: Item) async -> UIImage? {
        let known = records[i.name]?.title.isEmpty == false
        let r = await Task.detached(priority: .utility) { [url = Self.url(i)] () -> (UIImage?, String, String)? in
            let f = Self.coverFile(i)
            // One or two bytes count the tries that never finished. A book that ends the app must not do so at every start.
            let old = try? Data(contentsOf: f), tries = old.map { (1...2).contains($0.count) ? $0.count : 0 } ?? 0
            if tries == 2 { return (nil, "", "") }
            if known, tries == 0, let old { return (UIImage(data: old), "", "") }
            try? Data(count: tries + 1).write(to: f)
            guard let b = try? Book(url) else { try? FileManager.default.removeItem(at: f); return nil }
            let c = b.cover(600).map { UIImage(cgImage: $0) }
            // An empty file records that there is no cover.
            try? (c?.jpegData(compressionQuality: 0.8) ?? Data()).write(to: f)
            return (c, b.title, b.author)
        }.value
        if let r, !r.1.isEmpty, items.contains(i) { update(i) { $0.title = r.1; $0.author = r.2 } }
        return r?.0
    }
}
