// The reading screen: pages, with a menu that appears on a tap in the middle.
import SwiftUI

@MainActor final class Reading: ObservableObject {
    @Published var page: PageView?
    @Published var failure: String?
    @Published var progress = 0.0
    @Published var chapter: Int?
    @Published var contents: [Contents]?
    @Published var canGoBack = false
    private var sleep: Task<Void, Never>?

    func open(_ item: Item, _ library: Library, middle: @escaping () -> Void) async {
        guard page == nil, failure == nil else { return }
        let url = Library.url(item)
        UserDefaults.standard.set(true, forKey: "opening")
        defer { UserDefaults.standard.set(false, forKey: "opening") }
        switch await Task.detached(priority: .userInitiated, operation: { Result { try Book(url) } }).value {
        case .failure(let e): failure = e.localizedDescription
        case .success(let b):
            let r = library.records[item.name]
            let v = PageView(b, library.look, at: (r?.sec ?? 0, r?.off ?? 0))
            v.moved = { [weak self, weak library, weak v] in
                guard let self, let library, let v, let e = v.engine else { return }
                progress = e.progress(v.last)
                // Until the contents are read, asking for the chapter would wait for them here.
                if contents != nil { chapter = e.chapter(v.loc) }
                canGoBack = !v.history.isEmpty
                library.update(item) { ($0.sec, $0.off, $0.progress) = (v.anchor.sec, v.anchor.off, self.progress) }
                stayAwake()
            }
            library.update(item) { ($0.title, $0.author, $0.opened) = (b.title, b.author, .now) }
            v.tappedMiddle = middle
            page = v
            contents = await Task.detached { b.contents() }.value
            // The book may have been closed meanwhile.
            if !Task.isCancelled { v.moved() }
        }
    }

    /// The screen stays on while pages turn, and may sleep five minutes after the last one.
    private func stayAwake() {
        UIApplication.shared.isIdleTimerDisabled = true
        sleep?.cancel()
        sleep = Task { try? await Task.sleep(for: .seconds(300)); if !Task.isCancelled { UIApplication.shared.isIdleTimerDisabled = false } }
    }
    func close() { sleep?.cancel(); UIApplication.shared.isIdleTimerDisabled = false }
}

private struct Pages: UIViewRepresentable {
    let page: PageView, look: Look
    func makeUIView(context: Context) -> PageView { page }
    func updateUIView(_ v: PageView, context: Context) { v.look = look }
}

struct Reader: View {
    @EnvironmentObject var library: Library
    @StateObject private var reading = Reading()
    @State private var menu = false
    @State private var sheet: Sheet?
    @State private var finding = false
    @State private var query = ""
    @State private var nothing = false
    @State private var dragged: Double?
    @FocusState private var typing: Bool
    @Environment(\.colorScheme) private var scheme
    let item: Item

    enum Sheet: String, Identifiable { case contents, look; var id: String { rawValue } }

    private var dark: Bool { library.look.theme == 4 || library.look.theme == 0 && scheme == .dark }

    var body: some View {
        ZStack {
            Color(uiColor: Look.colors(library.look.theme, dark: scheme == .dark).paper).ignoresSafeArea()
            if let p = reading.page {
                Pages(page: p, look: library.look).ignoresSafeArea()
            } else if let f = reading.failure {
                ContentUnavailableView { Label("This book did not open", systemImage: "book.closed") } description: { Text(f) } actions: { Button("Back to Books") { leave() } }.environment(\.colorScheme, dark ? .dark : .light)
            } else { ProgressView().environment(\.colorScheme, dark ? .dark : .light) }
            if menu || finding { chrome.environment(\.colorScheme, dark ? .dark : .light).transition(.opacity) }
        }
        .statusBarHidden(!menu && !finding)
        .persistentSystemOverlays(menu || finding ? .automatic : .hidden)
        .task {
            await reading.open(item, library) { withAnimation(.easeOut(duration: 0.15)) { if finding { stopFinding() } else { menu.toggle() } } }
        }
        .onDisappear { reading.close(); library.refresh() }
        .sheet(item: $sheet) { s in
            switch s {
            case .contents: ContentsList(items: reading.contents, here: reading.chapter) { c in
                sheet = nil
                menu = false
                if let p = reading.page, let to = p.engine?.position(of: c) { p.jump(to.sec, to.off) }
            }
            case .look: LookSheet(look: $library.look, fixed: reading.page?.book.fixed ?? false).presentationDetents([.medium, .large])
            }
        }
    }

    private func leave() { library.reading = nil }
    private func stopFinding() { finding = false; typing = false; nothing = false; reading.page?.clearHit(); reading.page?.becomeFirstResponder() }
    private func find(_ forward: Bool) {
        guard !query.isEmpty else { return }
        nothing = false
        reading.page?.find(query, forward: forward) { nothing = !$0 }
    }

    private var chrome: some View {
        VStack(spacing: 0) {
            Group {
                if finding {
                    HStack(spacing: 14) {
                        TextField("Find in book", text: $query)
                            .textFieldStyle(.roundedBorder).focused($typing).submitLabel(.search).autocorrectionDisabled()
                            .onSubmit { find(true) }
                        Button("Previous Match", systemImage: "chevron.up") { find(false) }.disabled(query.isEmpty)
                        Button("Next Match", systemImage: "chevron.down") { find(true) }.disabled(query.isEmpty)
                        Button("Done") { withAnimation { stopFinding() } }.labelStyle(.titleOnly)
                    }
                    .onAppear { typing = true }
                } else {
                    HStack(spacing: 22) {
                        Button("Books", systemImage: "chevron.left") { leave() }
                        if reading.canGoBack { Button("Go Back", systemImage: "arrow.uturn.backward") { reading.page?.back() } }
                        Text(library.title(item)).font(.subheadline.weight(.semibold)).lineLimit(1).frame(maxWidth: .infinity)
                        if reading.page?.book.fixed == false { Button("Find", systemImage: "magnifyingglass") { menu = false; finding = true } }
                        Button("Contents", systemImage: "list.bullet") { sheet = .contents }
                        Button("Appearance", systemImage: "textformat.size") { sheet = .look }
                    }
                }
            }
            .labelStyle(.iconOnly).font(.title3).padding(.horizontal, 18).padding(.vertical, 12)
            .background(.bar, ignoresSafeAreaEdges: [.top, .horizontal])
            if nothing { Text("No matches").font(.footnote).padding(.horizontal, 14).padding(.vertical, 8).background(.bar, in: .capsule).padding(.top, 10) }
            Spacer()
            if !finding {
                VStack(spacing: 4) {
                    Slider(value: .init(get: { dragged ?? reading.progress }, set: { dragged = $0 }), in: 0...1) { editing in
                        if !editing, let d = dragged { reading.page?.jump(progress: d); dragged = nil }
                    }
                    .accessibilityLabel("Position in book").accessibilityValue("\(percent(reading.progress)) percent")
                    HStack {
                        if let c = reading.chapter, let t = reading.contents, t.indices.contains(c) { Text(t[c].title).lineLimit(1) }
                        Spacer()
                        Text("\(percent(dragged ?? reading.progress))%").monospacedDigit()
                    }
                    .font(.caption).foregroundStyle(.secondary)
                }
                .padding(.horizontal, 22).padding(.vertical, 12)
                .background(.bar, ignoresSafeAreaEdges: [.bottom, .horizontal])
            }
        }
    }
}

struct ContentsList: View {
    let items: [Contents]?, here: Int?
    let go: (Contents) -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            ScrollViewReader { proxy in
                Group {
                    if let items, !items.isEmpty {
                        List(items) { c in
                            Button { go(c) } label: {
                                HStack {
                                    Text(c.title).padding(.leading, CGFloat(min(c.depth, 5)) * 16).fontWeight(c.id == here ? .semibold : .regular)
                                    Spacer()
                                    if c.id == here { Image(systemName: "bookmark.fill").foregroundStyle(.tint).accessibilityLabel("You are here") }
                                }
                            }
                            .foregroundStyle(.primary)
                        }
                        .listStyle(.plain)
                        .onAppear { if let here { proxy.scrollTo(here, anchor: .center) } }
                    } else if items == nil { ProgressView() } else { ContentUnavailableView("No Contents List", systemImage: "list.bullet", description: Text("This book does not have one.")) }
                }
            }
            .navigationTitle("Contents").navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Done") { dismiss() } }
        }
    }
}

struct LookSheet: View {
    @Binding var look: Look
    let fixed: Bool
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    HStack {
                        ForEach(Look.themes.indices, id: \.self) { i in
                            let c = Look.colors(i, dark: scheme == .dark)
                            Button { look.theme = i } label: {
                                VStack(spacing: 6) {
                                    Text("Aa").font(.custom(look.font, fixedSize: 19)).foregroundStyle(Color(uiColor: c.ink))
                                        .frame(width: 46, height: 46).background(Color(uiColor: c.paper), in: .circle)
                                        .overlay { Circle().strokeBorder(look.theme == i ? AnyShapeStyle(.tint) : AnyShapeStyle(.quaternary), lineWidth: look.theme == i ? 3 : 1) }
                                    Text(i == 0 ? "Auto" : Look.themes[i]).font(.caption2)
                                }
                            }
                            .buttonStyle(.plain).frame(maxWidth: .infinity)
                            .accessibilityLabel(Look.themes[i]).accessibilityAddTraits(look.theme == i ? .isSelected : [])
                        }
                    }
                }
                if !fixed {
                    Section {
                        Stepper("Text Size: \(Int(look.size))", value: $look.size, in: 12...40)
                        Picker("Font", selection: $look.font) { ForEach(Look.fonts, id: \.self) { Text($0).font(.custom($0, size: 17)) } }.pickerStyle(.navigationLink)
                        Picker("Line Spacing", selection: $look.leading) { ForEach(Look.leadings, id: \.1) { Text($0.0).tag($0.1) } }
                        Toggle("Justify Text", isOn: $look.justify)
                    }
                }
                Section { Picker("Page Turn", selection: $look.turn) { Text("Flip").tag(Look.Turn.flip); Text("Slide").tag(Look.Turn.slide); Text("None").tag(Look.Turn.none) } }
            }
            .navigationTitle("Appearance").navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Done") { dismiss() } }
        }
    }
}
