import Foundation

// Just enough of protocol v1 (mobile design §2) to read the demo fixtures.
// The real decoding lives in `crates/axio-protocol` and arrives with the
// UniFFI bindings; this file goes away with `DemoRemote`.

/// A JSON value that keeps unknown fields, so new protocol fields pass
/// through untouched.
enum JSON: Sendable, Equatable, Decodable {
    case null
    case bool(Bool)
    case number(Double)
    case string(String)
    case array([JSON])
    case object([String: JSON])

    init(from decoder: Decoder) throws {
        let c = try decoder.singleValueContainer()
        if c.decodeNil() { self = .null }
        else if let b = try? c.decode(Bool.self) { self = .bool(b) }
        else if let n = try? c.decode(Double.self) { self = .number(n) }
        else if let s = try? c.decode(String.self) { self = .string(s) }
        else if let a = try? c.decode([JSON].self) { self = .array(a) }
        else { self = .object(try c.decode([String: JSON].self)) }
    }

    static func parse(_ line: some StringProtocol) throws -> JSON {
        try JSONDecoder().decode(JSON.self, from: Data(line.utf8))
    }

    subscript(key: String) -> JSON {
        if case .object(let o) = self { return o[key] ?? .null }
        return .null
    }

    var string: String? { if case .string(let s) = self { return s }; return nil }
    var int: Int? { if case .number(let n) = self { return Int(n) }; return nil }
    var uint64: UInt64? { if case .number(let n) = self, n >= 0 { return UInt64(n) }; return nil }
    var bool: Bool? { if case .bool(let b) = self { return b }; return nil }
    var array: [JSON] { if case .array(let a) = self { return a }; return [] }
    var isNull: Bool { self == .null }
}

/// One `sessionUpdate`, from a snapshot or a live `session/update`.
enum Update: Sendable, Equatable {
    case userChunk(text: String, from: String)
    case turnStart(turnId: String)
    case agentChunk(text: String)
    case thoughtChunk(text: String)
    case status(state: String, text: String?)
    case toolCall(JSON)
    case toolCallUpdate(JSON)
    case plan([PlanEntry])
    case usage(Usage)
    case notice(String)
    case permissionRequest(JSON)
    case permissionResolved(questionId: String, optionId: String?, by: String)
    case modeUpdate(String)
    case turnEnd(stopReason: String, error: String?, unsteered: [String])
    /// Kept and not shown, as §2.3 asks of unknown kinds.
    case unknown(kind: String, JSON)

    init(_ j: JSON) {
        let kind = j["sessionUpdate"].string ?? ""
        switch kind {
        case "user_message_chunk":
            let from = j["_meta"]["axio"]["from"]
            let who = from["name"].string ?? (from["kind"].string == "terminal" ? "terminal" : "you")
            self = .userChunk(text: j["content"]["text"].string ?? "", from: who)
        case "turn_start":
            self = .turnStart(turnId: j["turnId"].string ?? "")
        case "agent_message_chunk":
            self = .agentChunk(text: j["content"]["text"].string ?? "")
        case "agent_thought_chunk":
            self = .thoughtChunk(text: j["content"]["text"].string ?? "")
        case "status":
            self = .status(state: j["state"].string ?? "", text: j["text"].string)
        case "tool_call":
            self = .toolCall(j)
        case "tool_call_update":
            self = .toolCallUpdate(j)
        case "plan":
            self = .plan(j["entries"].array.map {
                PlanEntry(content: $0["content"].string ?? "", status: $0["status"].string ?? "pending")
            })
        case "usage_update":
            self = .usage(Usage(used: j["used"].uint64 ?? 0, size: j["size"].uint64 ?? 0))
        case "notice":
            self = .notice(j["text"].string ?? "")
        case "permission_request":
            self = .permissionRequest(j)
        case "permission_resolved":
            let by = j["by"]
            self = .permissionResolved(
                questionId: j["questionId"].string ?? "",
                optionId: j["outcome"]["optionId"].string,
                by: by["name"].string ?? by["kind"].string ?? "another screen")
        case "current_mode_update":
            self = .modeUpdate(j["currentModeId"].string ?? "")
        case "turn_end":
            self = .turnEnd(
                stopReason: j["stopReason"].string ?? "end_turn",
                error: j["error"].string,
                unsteered: j["unsteered"].array.compactMap(\.string))
        default:
            self = .unknown(kind: kind, j)
        }
    }
}

/// Reads JSON lines, skipping blank ones. A line that does not parse is a
/// fixture bug, so it throws rather than being skipped.
func jsonLines(_ text: String) throws -> [JSON] {
    try text.split(separator: "\n", omittingEmptySubsequences: true)
        .filter { !$0.allSatisfy(\.isWhitespace) }
        .map { try JSON.parse($0) }
}

func wireDate(_ j: JSON) -> Date? { j.string.flatMap { try? Date($0, strategy: .iso8601) } }

/// `/Users/me/code/app` → `~/code/app`, as the phone shows paths.
func homeRelative(_ path: String) -> String {
    let parts = path.split(separator: "/", omittingEmptySubsequences: false)
    if parts.count >= 3, parts[0].isEmpty, parts[1] == "Users" || parts[1] == "home" {
        return (["~"] + parts.dropFirst(3)).joined(separator: "/")
    }
    return path
}
