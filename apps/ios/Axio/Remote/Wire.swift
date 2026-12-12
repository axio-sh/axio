import Foundation

// Just enough of protocol v1 to read the demo fixtures, in the shapes
// `crates/axio-protocol` writes (its `fixtures/sessions.jsonl` is checked
// against these decoders in AxioTests). The real decoding arrives with the
// UniFFI bindings; this file goes away with `DemoRemote`.

/// A JSON value that keeps unknown fields, so new protocol fields pass
/// through untouched. Numbers keep their text, so an integer is read at its
/// declared width and never passes through a `Double`.
enum JSON: Sendable, Equatable {
    case null
    case bool(Bool)
    case number(String)
    case string(String)
    case array([JSON])
    case object([String: JSON])

    static func parse(_ text: some StringProtocol) throws -> JSON {
        var p = JSONParser(bytes: Array(text.utf8))
        return try p.document()
    }

    subscript(key: String) -> JSON {
        if case .object(let o) = self { return o[key] ?? .null }
        return .null
    }

    var string: String? { if case .string(let s) = self { return s }; return nil }
    var int: Int? { if case .number(let n) = self { return Int(n) }; return nil }
    var uint32: UInt32? { if case .number(let n) = self { return UInt32(n) }; return nil }
    var uint64: UInt64? { if case .number(let n) = self { return UInt64(n) }; return nil }
    var bool: Bool? { if case .bool(let b) = self { return b }; return nil }
    var array: [JSON] { if case .array(let a) = self { return a }; return [] }
    var isNull: Bool { self == .null }

    // Required and optional fields, as serde reads them: a missing or
    // mistyped required field, or a mistyped optional one, is an error.

    func field(_ key: String) throws -> JSON {
        let v = self[key]
        if v.isNull { throw WireError("missing \(key)") }
        return v
    }

    func str(_ key: String) throws -> String {
        guard let s = try field(key).string else { throw WireError("\(key) is not a string") }
        return s
    }

    func optStr(_ key: String) throws -> String? {
        let v = self[key]
        if v.isNull { return nil }
        guard let s = v.string else { throw WireError("\(key) is not a string") }
        return s
    }

    func u64(_ key: String) throws -> UInt64 {
        guard let n = try field(key).uint64 else { throw WireError("\(key) is not a u64") }
        return n
    }

    func optU64(_ key: String) throws -> UInt64? {
        let v = self[key]
        if v.isNull { return nil }
        guard let n = v.uint64 else { throw WireError("\(key) is not a u64") }
        return n
    }

    func u32(_ key: String) throws -> UInt32 {
        guard let n = try field(key).uint32 else { throw WireError("\(key) is not a u32") }
        return n
    }

    func flag(_ key: String) throws -> Bool {
        guard let b = try field(key).bool else { throw WireError("\(key) is not a bool") }
        return b
    }

    func list(_ key: String) throws -> [JSON] {
        guard case .array(let a) = try field(key) else { throw WireError("\(key) is not an array") }
        return a
    }

    func optList(_ key: String) throws -> [JSON]? {
        let v = self[key]
        if v.isNull { return nil }
        guard case .array(let a) = v else { throw WireError("\(key) is not an array") }
        return a
    }
}

struct WireError: Error, Equatable, CustomStringConvertible {
    let description: String
    init(_ description: String) { self.description = description }
}

/// RFC 8259, strictly: no trailing commas, no comments, nothing after the
/// value. Number text is checked against the grammar and kept as written.
private struct JSONParser {
    let bytes: [UInt8]
    var i = 0

    mutating func document() throws -> JSON {
        let v = try value(depth: 0)
        skipSpace()
        guard i == bytes.count else { throw WireError("text after the value") }
        return v
    }

    private mutating func skipSpace() {
        while i < bytes.count, [0x20, 0x09, 0x0A, 0x0D].contains(bytes[i]) { i += 1 }
    }

    private mutating func value(depth: Int) throws -> JSON {
        guard depth < 128 else { throw WireError("nested too deep") }
        skipSpace()
        guard i < bytes.count else { throw WireError("unexpected end") }
        switch bytes[i] {
        case UInt8(ascii: "{"):
            i += 1
            var o: [String: JSON] = [:]
            skipSpace()
            if i < bytes.count, bytes[i] == UInt8(ascii: "}") { i += 1; return .object(o) }
            while true {
                skipSpace()
                guard i < bytes.count, bytes[i] == UInt8(ascii: "\"") else { throw WireError("expected a key") }
                let k = try string()
                skipSpace()
                try expect(":")
                o[k] = try value(depth: depth + 1)
                skipSpace()
                if try next(",", or: "}") { continue }
                return .object(o)
            }
        case UInt8(ascii: "["):
            i += 1
            var a: [JSON] = []
            skipSpace()
            if i < bytes.count, bytes[i] == UInt8(ascii: "]") { i += 1; return .array(a) }
            while true {
                a.append(try value(depth: depth + 1))
                skipSpace()
                if try next(",", or: "]") { continue }
                return .array(a)
            }
        case UInt8(ascii: "\""):
            return .string(try string())
        case UInt8(ascii: "t"):
            try literal("true"); return .bool(true)
        case UInt8(ascii: "f"):
            try literal("false"); return .bool(false)
        case UInt8(ascii: "n"):
            try literal("null"); return .null
        default:
            return .number(try number())
        }
    }

    private mutating func expect(_ c: Unicode.Scalar) throws {
        guard i < bytes.count, bytes[i] == UInt8(ascii: c) else { throw WireError("expected \(c)") }
        i += 1
    }

    /// True for the separator, false for the closer.
    private mutating func next(_ sep: Unicode.Scalar, or close: Unicode.Scalar) throws -> Bool {
        guard i < bytes.count else { throw WireError("unexpected end") }
        if bytes[i] == UInt8(ascii: sep) { i += 1; return true }
        if bytes[i] == UInt8(ascii: close) { i += 1; return false }
        throw WireError("expected \(sep) or \(close)")
    }

    private mutating func literal(_ word: String) throws {
        let w = Array(word.utf8)
        guard i + w.count <= bytes.count, Array(bytes[i..<i + w.count]) == w else { throw WireError("bad literal") }
        i += w.count
    }

    private mutating func number() throws -> String {
        let start = i
        func digit(_ b: UInt8) -> Bool { b >= 0x30 && b <= 0x39 }
        func digits() throws {
            guard i < bytes.count, digit(bytes[i]) else { throw WireError("bad number") }
            while i < bytes.count, digit(bytes[i]) { i += 1 }
        }
        if i < bytes.count, bytes[i] == UInt8(ascii: "-") { i += 1 }
        if i < bytes.count, bytes[i] == UInt8(ascii: "0") { i += 1 } else { try digits() }
        if i < bytes.count, bytes[i] == UInt8(ascii: ".") { i += 1; try digits() }
        if i < bytes.count, bytes[i] == UInt8(ascii: "e") || bytes[i] == UInt8(ascii: "E") {
            i += 1
            if i < bytes.count, bytes[i] == UInt8(ascii: "+") || bytes[i] == UInt8(ascii: "-") { i += 1 }
            try digits()
        }
        return String(decoding: bytes[start..<i], as: UTF8.self)
    }

    private mutating func string() throws -> String {
        i += 1
        var out: [UInt8] = []
        while true {
            guard i < bytes.count else { throw WireError("unterminated string") }
            let b = bytes[i]
            i += 1
            switch b {
            case UInt8(ascii: "\""):
                guard let s = String(bytes: out, encoding: .utf8) else { throw WireError("invalid UTF-8") }
                return s
            case UInt8(ascii: "\\"):
                guard i < bytes.count else { throw WireError("unterminated escape") }
                let e = bytes[i]
                i += 1
                switch e {
                case UInt8(ascii: "\""), UInt8(ascii: "\\"), UInt8(ascii: "/"): out.append(e)
                case UInt8(ascii: "b"): out.append(0x08)
                case UInt8(ascii: "f"): out.append(0x0C)
                case UInt8(ascii: "n"): out.append(0x0A)
                case UInt8(ascii: "r"): out.append(0x0D)
                case UInt8(ascii: "t"): out.append(0x09)
                case UInt8(ascii: "u"):
                    var scalar = try hex4()
                    if (0xD800...0xDBFF).contains(scalar) {
                        guard i + 1 < bytes.count, bytes[i] == UInt8(ascii: "\\"), bytes[i + 1] == UInt8(ascii: "u") else {
                            throw WireError("lone surrogate")
                        }
                        i += 2
                        let low = try hex4()
                        guard (0xDC00...0xDFFF).contains(low) else { throw WireError("lone surrogate") }
                        scalar = 0x10000 + ((scalar - 0xD800) << 10) + (low - 0xDC00)
                    } else if (0xDC00...0xDFFF).contains(scalar) {
                        throw WireError("lone surrogate")
                    }
                    guard let u = Unicode.Scalar(scalar) else { throw WireError("bad escape") }
                    out.append(contentsOf: Array(String(Character(u)).utf8))
                default:
                    throw WireError("bad escape")
                }
            case 0x00..<0x20:
                throw WireError("control character in a string")
            default:
                out.append(b)
            }
        }
    }

    private mutating func hex4() throws -> UInt32 {
        guard i + 4 <= bytes.count, let v = UInt32(String(decoding: bytes[i..<i + 4], as: UTF8.self), radix: 16) else {
            throw WireError("bad \\u escape")
        }
        i += 4
        return v
    }
}

// MARK: Frames

/// One protocol frame. `protocolVersion` is on every frame; a live
/// `session/update` carries its `epoch` and `seq` on the envelope.
struct Frame: Sendable {
    var protocolVersion: UInt32
    var id: UInt64?
    var method: String?
    var params: JSON
    var result: JSON
    var epoch: String?
    var seq: UInt64?

    init(_ j: JSON) throws {
        protocolVersion = try j.u32("protocolVersion")
        id = try j.optU64("id")
        method = try j.optStr("method")
        params = j["params"]
        result = j["result"]
        epoch = try j.optStr("epoch")
        seq = try j.optU64("seq")
    }
}

/// A live `session/update`: the update and where it sits in the session's
/// event stream.
struct SessionUpdate: Sendable {
    var session: String
    var epoch: String
    var seq: UInt64
    var update: Update

    init(_ f: Frame) throws {
        guard f.method == "session/update" else { throw WireError("not a session/update") }
        session = try f.params.str("sessionId")
        guard let epoch = f.epoch, let seq = f.seq else { throw WireError("session/update without epoch and seq") }
        self.epoch = epoch
        self.seq = seq
        update = try Update(f.params.field("update"))
    }
}

/// The result of `_axio/session/attach`: the session's state, then either a
/// reset snapshot (`updates`) or the events since the cursor (`events`).
struct Attach: Sendable {
    var session: String
    var epoch: String
    var seq: UInt64
    var resumed: Bool
    var view: ThreadView
    var updates: [Update]
    var events: [(seq: UInt64, update: Update)]

    init(_ r: JSON) throws {
        session = try r.str("sessionId")
        epoch = try r.str("epoch")
        seq = try r.u64("seq")
        resumed = try r.flag("resumed")
        let st = try r.field("_meta").field("axio").field("state")
        let meta = try st.field("_meta").field("axio")
        let usage = st["usage"]
        let cwd = try st.str("cwd")
        var pending: Question?
        if !meta["pending"].isNull {
            pending = try Question(wire: meta["pending"])
            pending?.cwd = homeRelative(cwd)
        }
        view = ThreadView(
            session: session, title: try st.str("title"), project: try meta.str("project"), cwd: cwd,
            mode: try st.str("mode"), model: try st.str("model"), running: try st.flag("running"), status: nil,
            usage: usage.isNull ? nil : Usage(used: try usage.u64("used"), size: try usage.u64("size")),
            items: [], pending: pending, hasOlder: try r.optStr("olderCursor") != nil,
            elsewhere: try st.optStr("elsewhere"), draft: "")
        updates = try (r.optList("updates") ?? []).map(Update.init)
        events = try (r.optList("events") ?? []).map { (seq: try $0.u64("seq"), update: try Update($0.field("update"))) }
    }
}

extension ThreadRow {
    /// A `session/list` row or an `_axio/sessions/changed` notification.
    /// `preview` and `elsewhere` are the demo's own `_meta.axio` fields: the
    /// Rust row does not carry them yet, so a row without them shows none.
    init(wire s: JSON, updatedAt: Date? = nil) throws {
        let axio = s["_meta"]["axio"]
        let word = axio.isNull ? "idle" : try axio.str("state")
        let state: ThreadState = switch word {
        case "idle": .idle
        case "running": .running
        case "waiting": .waiting
        case "elsewhere": .elsewhere(by: try axio.optStr("elsewhere") ?? "terminal")
        default: throw WireError("unknown session state \(word)")
        }
        guard let when = try updatedAt ?? wireDate(s.field("updatedAt")) else { throw WireError("bad updatedAt") }
        _ = try s.str("cwd")
        self.init(session: try s.str("sessionId"), title: try s.str("title"),
                  project: try axio.optStr("project") ?? "", state: state,
                  pending: axio.isNull ? 0 : try axio.u32("pending"),
                  preview: try axio.optStr("preview") ?? "", updatedAt: when)
    }
}

// MARK: Updates

/// One `sessionUpdate`, from a snapshot or a live `session/update`, by the
/// kinds `axio-protocol` names (its `update.rs`).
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
    case permissionRequest(Question)
    case permissionResolved(questionId: String, optionId: String?, by: String)
    case modeUpdate(String)
    case turnEnd(stopReason: String, error: String?, unsteered: [String])
    /// Kept and not shown, as §2.3 asks of unknown kinds.
    case unknown(kind: String, JSON)

    init(_ j: JSON) throws {
        let kind = try j.str("sessionUpdate")
        switch kind {
        case "user_message_chunk":
            let from = j["_meta"]["axio"]["from"]
            let who = from["name"].string ?? (from["kind"].string == "terminal" ? "terminal" : "you")
            self = .userChunk(text: try j.field("content")["text"].string ?? "", from: who)
        case "_axio/turn_start":
            let from = try j.field("from")
            _ = try (from.str("kind"), from.str("name"))
            self = .turnStart(turnId: try j.str("turnId"))
        case "agent_message_chunk":
            self = .agentChunk(text: try j.field("content")["text"].string ?? "")
        case "agent_thought_chunk":
            self = .thoughtChunk(text: try j.field("content")["text"].string ?? "")
        case "_axio/status":
            self = .status(state: try j.field("_meta").field("axio").str("state"), text: try j.optStr("text"))
        case "tool_call":
            _ = try j.str("toolCallId")
            self = .toolCall(j)
        case "tool_call_update":
            _ = try j.str("toolCallId")
            self = .toolCallUpdate(j)
        case "plan":
            self = .plan(try j.list("entries").map {
                PlanEntry(content: try $0.str("content"), status: try $0.str("status"))
            })
        case "usage_update":
            self = .usage(Usage(used: try j.u64("used"), size: try j.u64("size")))
        case "_axio/notice":
            self = .notice(try j.str("text"))
        case "_axio/permission_request":
            self = .permissionRequest(try Question(wire: j))
        case "_axio/permission_resolved":
            let outcome = try j.field("outcome")
            let option: String? = switch try outcome.str("outcome") {
            case "selected": try outcome.str("optionId")
            case "cancelled": nil
            case let other: throw WireError("unknown outcome \(other)")
            }
            let by = try j.field("by")
            _ = try by.str("kind")
            self = .permissionResolved(questionId: try Question.id(j.str("questionId")), optionId: option,
                                       by: try by.str("name"))
        case "current_mode_update":
            self = .modeUpdate(try j.str("currentModeId"))
        case "_axio/turn_end":
            let usage = try j.field("usage")
            for k in ["totalTokens", "inputTokens", "outputTokens", "cachedReadTokens", "cachedWriteTokens"] {
                _ = try usage.u64(k)
            }
            _ = try j.str("turnId")
            self = .turnEnd(stopReason: try j.str("stopReason"), error: try j.optStr("error"),
                            unsteered: try j.list("unsteered").map {
                                guard let s = $0.string else { throw WireError("unsteered is not text") }
                                return s
                            })
        default:
            self = .unknown(kind: kind, j)
        }
    }
}

extension Question {
    /// A question as `axio-protocol` writes it: the tool call it asks about
    /// is embedded, and what the phone needs to know about the request sits
    /// in `_meta.axio`. `cwd` is the session's, filled in by the reader.
    init(wire j: JSON) throws {
        let call = try j.field("toolCall")
        let raw = call["rawInput"]
        let title = try call.str("title")
        let meta = try j.field("_meta").field("axio")
        guard let asked = try wireDate(meta.field("askedAt")) else { throw WireError("bad askedAt") }
        self.init(
            id: try Self.id(j.str("questionId")),
            toolCallId: try call.str("toolCallId"),
            title: title,
            tool: try call.optStr("tool") ?? ThreadReducer.toolName(title: title, kind: call["kind"].string),
            command: raw["command"].string,
            diff: ThreadReducer.diff(in: call["content"]) ?? ThreadReducer.diff(fromInput: raw),
            cwd: "",
            options: try j.list("options").map(QOption.init(wire:)),
            inputTruncated: try meta.flag("inputTruncated"),
            askedAt: asked)
    }

    /// Question ids are 64 random bits as 16 hex digits.
    static func id(_ s: String) throws -> String {
        guard s.utf8.count == 16, s.allSatisfy(\.isHexDigit) else { throw WireError("bad question id \(s)") }
        return s
    }
}

extension QOption {
    init(wire j: JSON) throws {
        let kind: OptionKind = switch try j.str("kind") {
        case "allow_once": .allowOnce
        case "allow_always": .allowAlways
        case "reject_once": .rejectOnce
        case "reject_always": .rejectAlways
        case let other: .unknown(other)
        }
        let scopeWord = try j["_meta"]["axio"].optStr("scope")
        let scope: OptionScope = switch scopeWord {
        case "once": .once
        case "project": .project
        case "session": .session
        case "mode": .mode
        default: .unknown(scopeWord ?? "")
        }
        self.init(id: try j.str("optionId"), name: try j.str("name"), kind: kind, scope: scope)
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

/// `/Users/dev/code/app` → `~/code/app`, as the phone shows paths.
func homeRelative(_ path: String) -> String {
    let parts = path.split(separator: "/", omittingEmptySubsequences: false)
    if parts.count >= 3, parts[0].isEmpty, parts[1] == "Users" || parts[1] == "home" {
        return (["~"] + parts.dropFirst(3)).joined(separator: "/")
    }
    return path
}

// Literals for building frames in code.
extension JSON: ExpressibleByStringLiteral, ExpressibleByIntegerLiteral, ExpressibleByDictionaryLiteral,
                ExpressibleByArrayLiteral {
    init(stringLiteral value: String) { self = .string(value) }
    init(integerLiteral value: Int) { self = .number(String(value)) }
    init(dictionaryLiteral elements: (String, JSON)...) { self = .object(Dictionary(uniqueKeysWithValues: elements)) }
    init(arrayLiteral elements: JSON...) { self = .array(elements) }
}
