import SwiftUI

struct ThreadScreen: View {
    @State private var model: ThreadModel
    @FocusState private var composerFocused: Bool

    init(store: RemoteStore, session: String) {
        _model = State(initialValue: ThreadModel(store: store, session: session))
    }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: Space.items) {
                    if model.view?.hasOlder == true {
                        Button("Load earlier messages") { model.loadOlder() }
                            .font(TypeToken.label)
                    }
                    ForEach(Array((model.view?.items ?? []).enumerated()), id: \.offset) { _, item in
                        ItemView(item: item)
                    }
                    if let q = model.question {
                        AskCard(question: q) { model.review() }
                    } else if let status = model.status {
                        WorkingLine(text: status)
                    }
                    if !model.unsent.isEmpty {
                        UnsentCard(count: model.unsent.count, send: model.sendUnsent,
                                   dismiss: { model.store.dismissUnsent(model.session) })
                    }
                    Color.clear.frame(height: 1).id("end")
                }
                .padding(.horizontal, Space.xl)
                .padding(.vertical, Space.lg)
            }
            .defaultScrollAnchor(.bottom)
            .scrollDismissesKeyboard(.interactively)
            .onChange(of: model.view?.items.count) { _, _ in
                withAnimation(.easeOut(duration: 0.2)) { proxy.scrollTo("end", anchor: .bottom) }
            }
            .onChange(of: model.question?.id) { _, _ in proxy.scrollTo("end", anchor: .bottom) }
            .onChange(of: model.view?.items.last) { _, _ in proxy.scrollTo("end", anchor: .bottom) }
        }
        .background(Color(token: Tokens.background))
        .safeAreaInset(edge: .top, spacing: 0) { header }
        .safeAreaInset(edge: .bottom, spacing: 0) { dock }
        .navigationTitle(model.view?.title ?? "")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if model.canStop {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Stop", role: .destructive) { model.stop() }
                        .accessibilityLabel("Stop this turn")
                        .accessibilityIdentifier("stop")
                }
            }
        }
        .sheet(item: $model.reviewing, onDismiss: model.reviewClosed) { q in
            PermissionSheet(model: PermissionModel(store: model.store, session: model.session, question: q))
        }
        .alert(Dictation.title, isPresented: $model.dictationNotice) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(Dictation.message)
        }
        .onAppear { model.appear() }
        .onDisappear { model.disappear() }
    }

    private var header: some View {
        HStack(spacing: Space.sm) {
            if model.running {
                Image(systemName: "circle.dotted.circle")
                    .foregroundStyle(Color(token: Tokens.accent))
                    .accessibilityHidden(true)
            }
            Text(model.subtitle)
                .font(TypeToken.label)
                .foregroundStyle(Color(token: Tokens.muted))
                .lineLimit(1)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, Space.xl)
        .padding(.vertical, Space.sm)
        .background(.bar)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel([model.running ? "Running" : "Idle", model.subtitle].joined(separator: ", "))
    }

    @ViewBuilder
    private var dock: some View {
        if let note = model.readOnlyNote {
            Label(note, systemImage: "lock.fill")
                .font(TypeToken.label)
                .foregroundStyle(Color(token: Tokens.muted))
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(Space.xl)
                .background(.bar)
        } else {
            HStack(alignment: .bottom, spacing: Space.md) {
                TextField(model.placeholder, text: $model.composer, axis: .vertical)
                    .lineLimit(1...6)
                    .font(TypeToken.body)
                    .focused($composerFocused)
                    .padding(.horizontal, Space.lg)
                    .padding(.vertical, Space.md)
                    .background(Color(token: Tokens.surface), in: RoundedRectangle(cornerRadius: Radius.xl))
                    .overlay(RoundedRectangle(cornerRadius: Radius.xl)
                        .strokeBorder(Color(token: composerFocused ? Tokens.accent : Tokens.border), lineWidth: 1))
                    .accessibilityIdentifier("composer")
                Button { model.dictationNotice = true } label: {
                    Image(systemName: "mic")
                        .frame(minWidth: 44, minHeight: 44)
                }
                .foregroundStyle(Color(token: Tokens.textSecondary))
                .accessibilityLabel("Dictate, not available yet")
                Button { model.send() } label: {
                    Image(systemName: "arrow.up")
                        .font(.body.weight(.semibold))
                        .foregroundStyle(Color(token: Tokens.onPrimary))
                        .frame(width: 36, height: 36)
                        .background(Color(token: model.canSend ? Tokens.text : Tokens.disabled), in: Circle())
                        .frame(minWidth: 44, minHeight: 44)
                }
                .disabled(!model.canSend)
                .accessibilityLabel(model.running ? "Add to this turn" : "Send")
                .accessibilityIdentifier("send")
            }
            .padding(.horizontal, Space.xl)
            .padding(.vertical, Space.md)
            .background(.bar)
        }
    }
}

// MARK: Items

struct ItemView: View {
    let item: Item

    var body: some View {
        switch item {
        case .user(let text, let from):
            UserBubble(text: text, from: from)
        case .assistant(let text):
            Text(Markdown.inline(text))
                .font(TypeToken.body)
                .foregroundStyle(Color(token: Tokens.text))
                .tint(Color(token: Tokens.link))
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
        case .thinking(let text):
            ThinkingView(text: text)
        case .tool(let tool):
            ToolCard(tool: tool)
        case .plan(let entries):
            PlanView(entries: entries)
        case .notice(let text):
            Label(text, systemImage: "info.circle")
                .font(TypeToken.label)
                .foregroundStyle(Color(token: Tokens.info))
        case .compacted:
            Label("Earlier messages were summarised", systemImage: "rectangle.compress.vertical")
                .font(TypeToken.label)
                .foregroundStyle(Color(token: Tokens.muted))
        }
    }
}

enum Markdown {
    /// Inline Markdown (code, emphasis, links); block syntax stays as text.
    static func inline(_ s: String) -> AttributedString {
        (try? AttributedString(markdown: s, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)))
            ?? AttributedString(s)
    }
}

struct UserBubble: View {
    let text: String
    let from: String

    var body: some View {
        VStack(alignment: .trailing, spacing: Space.xs) {
            Text("You · \(from)")
                .font(TypeToken.label)
                .foregroundStyle(Color(token: Tokens.muted))
            Text(text)
                .font(TypeToken.body)
                .foregroundStyle(Color(token: Tokens.text))
                .padding(.horizontal, Space.lg)
                .padding(.vertical, Space.md)
                .background(Color(token: Tokens.active), in: RoundedRectangle(cornerRadius: Radius.bubble))
                .textSelection(.enabled)
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("You, from \(from): \(text)")
    }
}

struct ThinkingView: View {
    let text: String
    @State private var open = false

    var body: some View {
        DisclosureGroup(isExpanded: $open) {
            Text(text)
                .font(TypeToken.label)
                .foregroundStyle(Color(token: Tokens.muted))
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.top, Space.xs)
        } label: {
            Text("Thinking")
                .font(TypeToken.labelStrong)
                .foregroundStyle(Color(token: Tokens.thinking))
        }
        .tint(Color(token: Tokens.muted))
        .accessibilityHint(open ? "" : "Shows the model's reasoning")
    }
}

struct ToolCard: View {
    let tool: ToolItem
    @State private var open = false

    var body: some View {
        VStack(alignment: .leading, spacing: Space.sm) {
            // Only a card with something to show is a button; one with no
            // output is a plain header, not a control that does nothing.
            if expandable {
                Button { open.toggle() } label: { header.contentShape(Rectangle()) }
                    .buttonStyle(.plain)
                    .accessibilityLabel(spoken)
                    .accessibilityValue(open ? "Expanded" : "Collapsed")
                    .accessibilityHint(open ? "Hides the output" : "Shows the output")
                    .accessibilityIdentifier("tool-\(tool.id)")
            } else {
                header
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(spoken)
                    .accessibilityIdentifier("tool-\(tool.id)")
            }
            if open {
                if let diff = tool.diff { DiffView(diff: diff) }
                if !tool.output.isEmpty {
                    Text(VisibleText.make(tool.output))
                        .font(TypeToken.mono)
                        .foregroundStyle(Color(token: Tokens.textSecondary))
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(Space.md)
                        .background(Color(token: Tokens.sunken), in: RoundedRectangle(cornerRadius: Radius.md))
                        .textSelection(.enabled)
                }
            }
        }
        .padding(Space.md)
        .background(Color(token: Tokens.surface), in: RoundedRectangle(cornerRadius: Radius.md))
        .accessibilityElement(children: .contain)
    }

    private var header: some View {
        HStack(alignment: .firstTextBaseline, spacing: Space.sm) {
            ToolStatusGlyph(status: tool.status)
            Text(Self.verb(tool.kind))
                .font(TypeToken.labelStrong)
                .foregroundStyle(Color(token: Tokens.textSecondary))
            Text(Self.target(tool))
                .font(TypeToken.mono)
                .foregroundStyle(Color(token: Tokens.text))
                .lineLimit(open ? nil : 1)
                .frame(maxWidth: .infinity, alignment: .leading)
            if expandable {
                Image(systemName: open ? "chevron.up" : "chevron.down")
                    .font(.caption)
                    .foregroundStyle(Color(token: Tokens.muted))
            }
        }
    }

    private var spoken: String { "\(Self.verb(tool.kind)) \(Self.target(tool)), \(ToolStatusGlyph.word(tool.status))" }

    private var expandable: Bool { !tool.output.isEmpty || tool.diff != nil }

    static func verb(_ kind: String) -> String {
        switch kind {
        case "read": "Read"
        case "edit": "Edit"
        case "execute": "Run"
        case "search": "Search"
        case "fetch": "Fetch"
        case "delete": "Delete"
        case "move": "Move"
        default: "Tool"
        }
    }

    /// The title without the verb the card already shows.
    static func target(_ t: ToolItem) -> String {
        for prefix in ["Read ", "Edit ", "Write ", "Grep ", "Bash: "] where t.title.hasPrefix(prefix) {
            return String(t.title.dropFirst(prefix.count))
        }
        return t.title
    }
}

struct ToolStatusGlyph: View {
    let status: ToolStatus

    var body: some View {
        Group {
            switch status {
            case .done: Image(systemName: "checkmark").foregroundStyle(Color(token: Tokens.success))
            case .failed: Image(systemName: "xmark").foregroundStyle(Color(token: Tokens.danger))
            case .running: ProgressView().controlSize(.mini)
            case .pending: Image(systemName: "questionmark").foregroundStyle(Color(token: Tokens.warning))
            }
        }
        .font(.footnote.weight(.semibold))
        .accessibilityHidden(true)
    }

    static func word(_ s: ToolStatus) -> String {
        switch s {
        case .done: "done"
        case .failed: "failed"
        case .running: "running"
        case .pending: "waiting"
        }
    }
}

struct DiffView: View {
    let diff: Diff

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(diff.path)
                .font(TypeToken.mono)
                .foregroundStyle(Color(token: Tokens.muted))
                .padding(.bottom, Space.xs)
            ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                Text(VisibleText.make(line.text))
                    .font(TypeToken.mono)
                    .foregroundStyle(Color(token: line.added ? Tokens.successText : Tokens.error))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityLabel((line.added ? "Added: " : "Removed: ") + line.text)
            }
        }
        .padding(Space.md)
        .background(Color(token: Tokens.sunken), in: RoundedRectangle(cornerRadius: Radius.md))
        .textSelection(.enabled)
    }

    private var lines: [(added: Bool, text: String)] {
        diff.oldText.split(separator: "\n", omittingEmptySubsequences: false).map { (false, "- " + $0) }
            + diff.newText.split(separator: "\n", omittingEmptySubsequences: false).map { (true, "+ " + $0) }
    }
}

struct PlanView: View {
    let entries: [PlanEntry]

    var body: some View {
        VStack(alignment: .leading, spacing: Space.xs) {
            Text("Plan")
                .font(TypeToken.labelStrong)
                .foregroundStyle(Color(token: Tokens.muted))
                .accessibilityAddTraits(.isHeader)
            ForEach(Array(entries.enumerated()), id: \.offset) { _, e in
                Label {
                    Text(e.content)
                        .font(TypeToken.label)
                        .foregroundStyle(Color(token: e.status == "completed" ? Tokens.muted : Tokens.text))
                        .strikethrough(e.status == "completed")
                } icon: {
                    Image(systemName: e.status == "completed" ? "checkmark.circle.fill"
                          : e.status == "in_progress" ? "circle.lefthalf.filled" : "circle")
                        .foregroundStyle(Color(token: e.status == "in_progress" ? Tokens.accent : Tokens.muted))
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("\(e.content), \(e.status.replacingOccurrences(of: "_", with: " "))")
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct AskCard: View {
    let question: Question
    let review: () -> Void

    var body: some View {
        HStack(alignment: .center, spacing: Space.md) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(Color(token: Tokens.warning))
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: Space.xxs) {
                Text("Waiting for you")
                    .font(TypeToken.labelStrong)
                    .foregroundStyle(Color(token: Tokens.warningText))
                Text(question.title)
                    .font(TypeToken.mono)
                    .foregroundStyle(Color(token: Tokens.text))
                    .lineLimit(2)
            }
            Spacer(minLength: Space.sm)
            Button("Review", action: review)
                .buttonStyle(.bordered)
                .accessibilityLabel("Review the request")
                .accessibilityIdentifier("review")
        }
        .padding(Space.lg)
        .background(Color(token: Tokens.warningBackground), in: RoundedRectangle(cornerRadius: Radius.xl))
        .overlay(RoundedRectangle(cornerRadius: Radius.xl).strokeBorder(Color(token: Tokens.warningBorder)))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Waiting for you: \(question.title)")
    }
}

struct WorkingLine: View {
    let text: String

    var body: some View {
        HStack(spacing: Space.sm) {
            ProgressView().controlSize(.small)
            Text(text)
                .font(TypeToken.label)
                .foregroundStyle(Color(token: Tokens.muted))
        }
        .accessibilityElement(children: .combine)
    }
}

struct UnsentCard: View {
    let count: Int
    let send: () -> Void
    let dismiss: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: Space.sm) {
            Text(count == 1 ? "One message came too late for that turn." : "\(count) messages came too late for that turn.")
                .font(TypeToken.label)
                .foregroundStyle(Color(token: Tokens.textSecondary))
            HStack {
                Button("Send now", action: send).buttonStyle(.bordered)
                Button("Discard", role: .destructive, action: dismiss)
            }
        }
        .padding(Space.lg)
        .background(Color(token: Tokens.surface), in: RoundedRectangle(cornerRadius: Radius.xl))
    }
}
