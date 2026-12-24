import SwiftUI

@main struct BookstackerApp: App {
    @StateObject private var library = Library()
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        WindowGroup {
            Shelf()
                .environmentObject(library)
                .onAppear { library.resume() }
                .onOpenURL { library.add([$0], open: true) }
                // Books may have been added or removed in the Files app.
                .onChange(of: phase) { if phase == .active { library.refresh() } }
        }
    }
}

struct Shelf: View {
    @EnvironmentObject var library: Library
    @State private var picking = false
    @State private var about = false
    @State private var search = ""
    @State private var doomed: Item?
    @Environment(\.horizontalSizeClass) private var width

    private var shown: [Item] {
        search.isEmpty ? library.items : library.items.filter {
            library.title($0).localizedCaseInsensitiveContains(search) || library.records[$0.name]?.author.localizedCaseInsensitiveContains(search) == true
        }
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: width == .regular ? 150 : 104, maximum: 190), spacing: width == .regular ? 28 : 20, alignment: .top)], spacing: 26) {
                    ForEach(shown) { i in
                        Button { library.reading = i } label: { Tile(item: i) }
                            .buttonStyle(.plain)
                            .contextMenu { Button("Remove Book", systemImage: "trash", role: .destructive) { doomed = i } }
                    }
                }
                .padding(20)
            }
            .overlay {
                if library.items.isEmpty {
                    ContentUnavailableView {
                        Label("No Books", systemImage: "books.vertical")
                    } description: { Text("Add EPUB, MOBI, PDF, comic and text files from the Files app.") } actions: {
                        Button("Add Books") { picking = true }.buttonStyle(.borderedProminent)
                    }
                } else if shown.isEmpty { ContentUnavailableView.search(text: search) }
            }
            .navigationTitle("Books")
            .searchable(text: $search, prompt: "Title or author")
            .toolbar {
                ToolbarItem(placement: .topBarLeading) { Button("About", systemImage: "info.circle") { about = true } }
                ToolbarItem(placement: .topBarTrailing) {
                    if library.importing > 0 { ProgressView() } else { Button("Add Books", systemImage: "plus") { picking = true } }
                }
            }
        }
        .fileImporter(isPresented: $picking, allowedContentTypes: Library.types, allowsMultipleSelection: true) { r in
            switch r { case .success(let u): library.add(u); case .failure(let e): library.problem = e.localizedDescription }
        }
        .sheet(isPresented: $about) { About() }
        .fullScreenCover(item: $library.reading) { Reader(item: $0).environmentObject(library) }
        .alert("This book did not open", isPresented: .init(get: { library.problem != nil && library.reading == nil }, set: { if !$0 { library.problem = nil } })) {
            Button("OK") {}
        } message: { Text(library.problem ?? "") }
        .alert("Remove this book?", isPresented: .init(get: { doomed != nil }, set: { if !$0 { doomed = nil } }), presenting: doomed) { i in
            Button("Remove", role: .destructive) { library.delete(i) }
            Button("Cancel", role: .cancel) {}
        } message: { i in Text("“\(library.title(i))” and your place in it will be deleted from this device.") }
    }
}

struct Tile: View {
    @EnvironmentObject var library: Library
    let item: Item
    @State private var cover: UIImage?

    var body: some View {
        let r = library.records[item.name]
        VStack(alignment: .leading, spacing: 6) {
            ZStack(alignment: .bottom) {
                if let cover { Image(uiImage: cover).resizable().scaledToFit() } else {
                    LinearGradient(colors: [Color(red: 0.13, green: 0.33, blue: 0.40), Color(red: 0.06, green: 0.16, blue: 0.22)], startPoint: .top, endPoint: .bottom)
                        .overlay { Text(library.title(item)).font(.system(.subheadline, design: .serif).weight(.semibold)).foregroundStyle(.white).multilineTextAlignment(.center).padding(10) }
                        .aspectRatio(0.67, contentMode: .fit)
                }
            }
            .clipShape(.rect(cornerRadius: 4))
            .shadow(color: .black.opacity(0.25), radius: 5, y: 3)
            .frame(maxWidth: .infinity)
            .aspectRatio(0.67, contentMode: .fit)
            Text(library.title(item)).font(.footnote.weight(.medium)).lineLimit(2)
            if let a = r?.author, !a.isEmpty { Text(a).font(.caption).foregroundStyle(.secondary).lineLimit(1) }
            if let p = r?.progress, p > 0 { Text(p >= 1 ? "Finished" : "\(percent(p))%").font(.caption2).foregroundStyle(.secondary) }
        }
        .task(id: item) { cover = await library.cover(item) }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel([library.title(item), r?.author ?? ""].filter { !$0.isEmpty }.joined(separator: ", "))
        .accessibilityValue((r?.progress ?? 0) > 0 ? "\(percent(r?.progress ?? 0)) percent read" : "")
        .accessibilityAddTraits(.isButton)
    }
}

struct About: View {
    @Environment(\.dismiss) private var dismiss
    private static let site = "https://github.com/nocluetoday/rectoverso"
    private var licenses: String { Bundle.main.url(forResource: "THIRD-PARTY", withExtension: "txt").flatMap { try? String(contentsOf: $0, encoding: .utf8) } ?? "" }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    LabeledContent("Version", value: Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "")
                    Link("Help and Problem Reports", destination: URL(string: Self.site + "/issues")!)
                    Link("Privacy Policy", destination: URL(string: Self.site + "/blob/main/PRIVACY.md")!)
                    Link("Source Code", destination: URL(string: Self.site)!)
                } footer: { Text("Bookstacker collects nothing and makes no network connections. Your books stay on this device.") }
                NavigationLink("Licenses") {
                    ScrollView { Text(licenses).font(.caption2.monospaced()).padding() }.navigationTitle("Licenses").navigationBarTitleDisplayMode(.inline)
                }
            }
            .navigationTitle("Bookstacker").navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Done") { dismiss() } }
        }
    }
}
