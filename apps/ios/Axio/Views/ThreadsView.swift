import SwiftUI

struct ThreadsView: View {
    @Environment(RemoteStore.self) private var store
    @Binding var path: [Route]
    @State private var newTask = false

    var body: some View {
        let model = ThreadListModel(store: store)
        List {
            if model.identityChanged, let c = store.computer {
                Section {
                    Button { path.append(.identity(c.id)) } label: {
                        Label("\(c.name)'s identity changed. Review before connecting.", systemImage: "exclamationmark.triangle.fill")
                            .foregroundStyle(Color(token: Tokens.warningText))
                    }
                }
            }
            ForEach(model.sections, id: \.title) { section in
                Section {
                    ForEach(section.rows) { row in
                        NavigationLink(value: Route.thread(row.session)) {
                            ThreadRowView(row: row)
                                .accessibilityElement(children: .ignore)
                                .accessibilityLabel(ThreadListModel.spokenLabel(row))
                        }
                        .accessibilityIdentifier("thread-\(row.session)")
                    }
                } header: {
                    Text(section.title)
                        .font(TypeToken.labelStrong)
                        .foregroundStyle(section.title == "Needs you" ? Color(token: Tokens.warningText) : Color(token: Tokens.muted))
                        .textCase(nil)
                        .accessibilityAddTraits(.isHeader)
                }
            }
            if model.sections.isEmpty && !model.identityChanged {
                ContentUnavailableView("No threads yet", systemImage: "text.bubble",
                                       description: Text("Start a task here, or run axio on \(model.computerName)."))
            }
        }
        .listStyle(.insetGrouped)
        .navigationTitle(model.computerName)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .principal) {
                VStack(spacing: 0) {
                    HStack(spacing: Space.sm) {
                        Text(model.computerName).font(TypeToken.title)
                        if store.isDemo { DemoBadge() }
                    }
                    ConnectionBadge(state: store.computer?.state, text: model.connection)
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel([model.computerName, store.isDemo ? DemoBadge.spoken : nil, model.connection]
                    .compactMap { $0 }.joined(separator: ", "))
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("computer-header")
            }
            ToolbarItem(placement: .topBarTrailing) {
                Button { newTask = true } label: { Image(systemName: "plus") }
                    .accessibilityLabel("New task")
                    .accessibilityIdentifier("new-task")
            }
            ToolbarItem(placement: .bottomBar) {
                Button { path.append(.computers) } label: { Label("Computers", systemImage: "desktopcomputer") }
                    .labelStyle(.titleAndIcon)
                    .accessibilityIdentifier("computers")
            }
        }
        .refreshable { store.refreshRows() }
        .sheet(isPresented: $newTask) {
            NewTaskView(store: store) { session in
                newTask = false
                path.append(.thread(session))
            }
        }
    }
}

struct ThreadRowView: View {
    let row: ThreadRow
    @ScaledMetric(relativeTo: .body) private var glyph: CGFloat = 18

    var body: some View {
        TimelineView(.periodic(from: .now, by: 30)) { context in
            HStack(alignment: .firstTextBaseline, spacing: Space.md) {
                StateGlyph(state: row.state)
                    .frame(width: glyph)
                VStack(alignment: .leading, spacing: Space.xxs) {
                    HStack(alignment: .firstTextBaseline) {
                        Text(row.title)
                            .font(row.state == .waiting ? TypeToken.title : TypeToken.body)
                            .foregroundStyle(Color(token: Tokens.text))
                            .lineLimit(2)
                        Spacer(minLength: Space.md)
                        Text(Age.short(row.updatedAt, now: context.date))
                            .font(TypeToken.label.monospacedDigit())
                            .foregroundStyle(row.state == .running ? Color(token: Tokens.accent) : Color(token: Tokens.muted))
                    }
                    if let word = ThreadListModel.stateWord(row.state) {
                        Text(word)
                            .font(TypeToken.labelStrong)
                            .foregroundStyle(row.state == .waiting ? Color(token: Tokens.warningText) : Color(token: Tokens.muted))
                    }
                    Text([row.project, row.preview].filter { !$0.isEmpty }.joined(separator: " · "))
                        .font(TypeToken.label)
                        .foregroundStyle(Color(token: Tokens.muted))
                        .lineLimit(1)
                }
            }
            .padding(.vertical, Space.xs)
        }
    }
}

/// The state as a symbol; always next to a word, never alone.
struct StateGlyph: View {
    let state: ThreadState
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Group {
            switch state {
            case .waiting:
                Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(Color(token: Tokens.warning))
            case .running:
                Image(systemName: "circle.dotted.circle").foregroundStyle(Color(token: Tokens.accent))
                    .symbolEffect(.rotate, options: .repeating, isActive: !reduceMotion)
            case .elsewhere:
                Image(systemName: "lock.fill").foregroundStyle(Color(token: Tokens.muted))
            case .idle:
                // Keeps the column without drawing: idle has no dot (§5.1).
                Image(systemName: "circle").hidden()
            }
        }
        .accessibilityHidden(true)
    }
}

/// Says that the computer, and everything shown for it, is demo data.
/// Shown next to every computer's name while the app runs on `DemoRemote`.
struct DemoBadge: View {
    static let spoken = "demo data"

    var body: some View {
        Text("Demo")
            .font(TypeToken.labelStrong)
            .foregroundStyle(Color(token: Tokens.warningText))
            .padding(.horizontal, Space.sm)
            .padding(.vertical, Space.xxs)
            .background(Color(token: Tokens.warningBackground), in: Capsule())
            .fixedSize()
            .accessibilityLabel(Self.spoken)
    }
}

struct ConnectionBadge: View {
    let state: ConnState?
    let text: String

    var body: some View {
        HStack(spacing: Space.xs) {
            Circle()
                .fill(color)
                .frame(width: 8, height: 8)
            Text(text)
                .font(TypeToken.label)
                .foregroundStyle(Color(token: Tokens.muted))
                .fixedSize()
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Connection: \(text)")
    }

    private var color: Color {
        switch state {
        case .online: Color(token: Tokens.success)
        case .identityChanged: Color(token: Tokens.danger)
        case .offline: Color(token: Tokens.warning)
        default: Color(token: Tokens.idle)
        }
    }
}
