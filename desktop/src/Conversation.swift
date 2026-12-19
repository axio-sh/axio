import AVFoundation
import Foundation
import FoundationModels

// Only explicit question/answer pairs from this chat cross the bridge.
// The system model receives no tools, attachments or project contents.
@MainActor final class LocalConversation {
  enum Failure: Error { case malformed }

  static func context(_ history: Data) throws -> [Transcript.Entry] {
    let pairs = try JSONDecoder().decode([[String]].self, from: history)
    func text(_ value: String) -> [Transcript.Segment] {
      [.text(.init(content: value))]
    }
    var instructions = """
      You are Axio. Have a warm, natural conversation with the user.
      Use the details they give you, including names and fictional settings, in your replies.
      Answer directly in a few short sentences of plain text suitable for reading aloud.
      You can discuss ideas, explain and write. Be honest about uncertainty.
      You have no tools, live data, project files or screen access. Never claim you took an action.
      """
    if pairs.isEmpty {
      instructions += """

        This is the first message. There is no earlier conversation available.
        If the user asks you to recall a missing detail, ask them to remind you. Never guess it.
        """
    }
    var entries: [Transcript.Entry] = [
      .instructions(.init(segments: text(instructions), toolDefinitions: []))
    ]
    for pair in pairs {
      guard pair.count == 2 else { throw Failure.malformed }
      entries.append(.prompt(.init(segments: text(pair[0]))))
      entries.append(.response(.init(assetIDs: [], segments: text(pair[1]))))
    }
    return entries
  }

  let id: UInt64
  var task: Task<Void, Never>?
  var text = ""
  var state: Int32 = 0

  init(_ id: UInt64) { self.id = id }

  func begin(_ history: Data, question: String) {
    guard SystemLanguageModel.default.availability == .available else {
      state = -2
      return
    }
    task = Task { [weak self] in
      guard let self, !Task.isCancelled else { return }
      do {
        let transcript = try Self.context(history)
        let session = LanguageModelSession(
          model: SystemLanguageModel.default, transcript: Transcript(entries: transcript))
        let stream = session.streamResponse(
          to: question, options: GenerationOptions(maximumResponseTokens: 320))
        for try await part in stream {
          try Task.checkCancellation()
          self.text = part.content
          self.state = 1
        }
        try Task.checkCancellation()
        self.state = self.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? -1 : 2
      } catch {
        self.state = -1
      }
    }
  }
}

@MainActor private var reply: LocalConversation?

@_cdecl("axio_reply_start")
@MainActor func startReply(
  _ id: UInt64, _ history: UnsafeRawPointer, _ length: Int, _ question: UnsafePointer<CChar>
) {
  reply?.task?.cancel()
  let next = LocalConversation(id)
  reply = next
  next.begin(Data(bytes: history, count: length), question: String(cString: question))
}

@_cdecl("axio_reply_cancel")
@MainActor func cancelReply(_ id: UInt64) {
  guard let current = reply, current.id == id else { return }
  current.task?.cancel()
  reply = nil
}

// Negative is an error. Zero is pending, one a cumulative snapshot, two the final.
@_cdecl("axio_reply_poll")
@MainActor func pollReply(_ id: UInt64, _ bytes: UnsafeMutablePointer<UInt8>, _ capacity: Int)
  -> Int32
{
  guard let current = reply, current.id == id else { return -1 }
  let state = current.state
  if state != 0 && state != 1 { reply = nil }
  guard state > 0 else { return state }
  let data = Array(current.text.utf8)
  guard data.count < capacity, !data.contains(0) else {
    cancelReply(id)
    return -1
  }
  bytes.update(from: data, count: data.count)
  bytes[data.count] = 0
  current.state = 0
  return state
}

@MainActor enum ReplyVoice {
  static let synth = AVSpeechSynthesizer()
  static func english(_ voices: [AVSpeechSynthesisVoice]) -> AVSpeechSynthesisVoice? {
    let installed = voices.filter {
      $0.language.hasPrefix("en-") && $0.identifier.hasPrefix("com.apple.voice.")
    }
    return installed.first { $0.language == "en-\(Locale.current.region?.identifier ?? "")" }
      ?? installed.first { $0.language == "en-US" } ?? installed.first
  }
  static func utterance(_ text: String) -> AVSpeechUtterance? {
    guard !text.isEmpty, let voice = english(AVSpeechSynthesisVoice.speechVoices()) else {
      return nil
    }
    let words = AVSpeechUtterance(string: text)
    words.voice = voice
    return words
  }
}

@_cdecl("axio_speak")
@MainActor func speakReply(_ value: UnsafePointer<CChar>) -> Bool {
  silenceReply()
  guard let utterance = ReplyVoice.utterance(String(cString: value)) else { return false }
  ReplyVoice.synth.speak(utterance)
  return true
}

@_cdecl("axio_silence")
@MainActor func silenceReply() {
  ReplyVoice.synth.stopSpeaking(at: .immediate)
}

@_cdecl("axio_pause_reply")
@MainActor func pauseReply(_ pause: Bool) -> Bool {
  let synth = ReplyVoice.synth
  if pause { return synth.isSpeaking && synth.pauseSpeaking(at: .immediate) }
  return synth.isPaused && synth.continueSpeaking()
}

@_cdecl("axio_speaking")
@MainActor func isSpeaking() -> Bool {
  ReplyVoice.synth.isSpeaking || ReplyVoice.synth.isPaused
}
