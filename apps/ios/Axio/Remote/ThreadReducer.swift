import Foundation

/// Folds updates into a thread view: the same fold for a snapshot and for
/// live events (mobile design §1.5, §2.5). A stand-in for the Rust
/// `axio-remote` reducer, which replaces it behind `AxioRemote`.
struct ThreadReducer: Sendable {
    var view: ThreadView

    init(view: ThreadView) { self.view = view }

    /// Applies one update. Returns the lowest item index that changed, or
    /// nil when only the header (running, usage, mode, pending) did.
    @discardableResult
    mutating func apply(_ update: Update) -> Int? {
        switch update {
        case .userChunk(let text, let from):
            return append(.user(text: text, from: from))
        case .turnStart:
            view.running = true
            view.status = nil
            return nil
        case .agentChunk(let text):
            view.status = nil
            if case .assistant(let old)? = view.items.last {
                view.items[view.items.count - 1] = .assistant(text: old + text)
                return view.items.count - 1
            }
            return append(.assistant(text: text))
        case .thoughtChunk(let text):
            if case .thinking(let old)? = view.items.last {
                view.items[view.items.count - 1] = .thinking(text: old + text)
                return view.items.count - 1
            }
            return append(.thinking(text: text))
        case .status(let state, let text):
            view.status = state == "waiting" ? (text ?? "Waiting") : nil
            return nil
        case .toolCall(let j):
            let id = j["toolCallId"].string ?? ""
            let tool = ToolItem(
                id: id,
                kind: j["kind"].string ?? "other",
                title: j["title"].string ?? "Tool",
                status: Self.status(j["status"].string) ?? .pending,
                commandLine: nil,
                output: Self.text(of: j["content"]),
                diff: Self.diff(in: j["content"]))
            if let i = toolIndex(id) {
                view.items[i] = .tool(tool)
                return i
            }
            return append(.tool(tool))
        case .toolCallUpdate(let j):
            let id = j["toolCallId"].string ?? ""
            guard let i = toolIndex(id), case .tool(var tool) = view.items[i] else { return nil }
            if let s = Self.status(j["status"].string) { tool.status = s }
            if let line = j["_meta"]["axio"]["commandLine"].string { tool.commandLine = line }
            if !j["content"].isNull {
                tool.output = Self.text(of: j["content"])
                if let d = Self.diff(in: j["content"]) { tool.diff = d }
            }
            view.items[i] = .tool(tool)
            return i
        case .plan(let entries):
            if let i = view.items.lastIndex(where: { if case .plan = $0 { true } else { false } }),
               !view.items[i...].contains(where: { if case .user = $0 { true } else { false } }) {
                view.items[i] = .plan(entries: entries)
                return i
            }
            return append(.plan(entries: entries))
        case .usage(let u):
            view.usage = u
            return nil
        case .notice(let text):
            return append(.notice(text: text))
        case .permissionRequest(var q):
            q.cwd = homeRelative(view.cwd)
            view.pending = q
            return nil
        case .permissionResolved(let qid, _, _):
            if view.pending?.id == qid { view.pending = nil }
            return nil
        case .modeUpdate(let mode):
            view.mode = mode
            return nil
        case .turnEnd(let stop, let error, _):
            view.running = false
            view.status = nil
            view.pending = nil
            switch stop {
            case "cancelled": return append(.notice(text: "Stopped"))
            case "error": return append(.notice(text: error.map { "Failed: \($0)" } ?? "Failed"))
            case "max_tokens": return append(.notice(text: "Stopped at the output limit"))
            case "refusal": return append(.notice(text: "The model declined"))
            default: return nil
            }
        case .unknown:
            return nil
        }
    }

    private mutating func append(_ item: Item) -> Int {
        view.items.append(item)
        return view.items.count - 1
    }

    private func toolIndex(_ id: String) -> Int? {
        view.items.lastIndex { if case .tool(let t) = $0 { t.id == id } else { false } }
    }

    /// "Allow Bash: npm test" → "Bash"; falls back to the ACP kind.
    static func toolName(title: String, kind: String?) -> String {
        var t = Substring(title)
        if t.hasPrefix("Allow ") { t = t.dropFirst(6) }
        if let colon = t.firstIndex(of: ":") { return String(t[..<colon]) }
        if let space = t.firstIndex(of: " ") { return String(t[..<space]) }
        return t.isEmpty ? (kind ?? "Tool").capitalized : String(t)
    }

    static func status(_ s: String?) -> ToolStatus? {
        switch s {
        case "pending": .pending
        case "in_progress": .running
        case "completed": .done
        case "failed": .failed
        default: nil
        }
    }

    static func text(of content: JSON) -> String {
        content.array.compactMap { c in
            c["type"].string == "content" ? c["content"]["text"].string : nil
        }.joined(separator: "\n")
    }

    static func diff(in content: JSON) -> Diff? {
        guard let d = content.array.first(where: { $0["type"].string == "diff" }) else { return nil }
        return Diff(path: homeRelative(d["path"].string ?? ""),
                    oldText: d["oldText"].string ?? "", newText: d["newText"].string ?? "")
    }

    static func diff(fromInput raw: JSON) -> Diff? {
        guard let path = raw["file_path"].string, let new = raw["new_string"].string else { return nil }
        return Diff(path: homeRelative(path), oldText: raw["old_string"].string ?? "", newText: new)
    }
}
