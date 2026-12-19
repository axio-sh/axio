import AVFoundation
import Foundation
import FoundationModels

@main struct ConversationTest {
  @MainActor static func main() async {
    do { try await exercise() } catch {
      print(error)
      exit(1)
    }
  }
  @MainActor static func exercise() async throws {
    try await checkPlayback()
    let history = [["What shall we call the island?", "Let's call it Topaz."]]
    let payload = try JSONEncoder().encode(history)
    let entries = try LocalConversation.context(payload)
    precondition(entries.count == 3)
    precondition((try? LocalConversation.context(Data("[[]]".utf8))) == nil)
    precondition(ReplyVoice.english([]) == nil)
    guard SystemLanguageModel.default.availability == .available else {
      print("Skipped local generation. On-device model unavailable.")
      return
    }
    guard await LocalSpeech.available() != nil else {
      print("Skipped speech conversation. English recognition unavailable.")
      return
    }
    let question = try await sampleQuestion()
    guard question.lowercased().contains("island") else { throw TestError.recognition }
    func start(_ id: UInt64) {
      payload.withUnsafeBytes { history in
        question.withCString { prompt in
          startReply(id, history.baseAddress!, payload.count, prompt)
        }
      }
    }
    start(10)
    cancelReply(10)
    start(11)
    cancelReply(10)
    var bytes = [UInt8](repeating: 0, count: 16384)
    precondition(pollReply(10, &bytes, 16384) < 0)
    for _ in 0..<600 {
      try await Task.sleep(for: .milliseconds(50))
      let state = pollReply(11, &bytes, 16384)
      if state < 0 { throw TestError.generation }
      if state == 2 {
        let answer = String(decoding: bytes.prefix(while: { $0 != 0 }), as: UTF8.self)
        guard answer.localizedCaseInsensitiveContains("Topaz") else { throw TestError.memory }
        precondition(pollReply(11, &bytes, 16384) < 0)
        guard let words = ReplyVoice.utterance(answer) else { throw TestError.voice }
        // Render the actual answer to memory, without playing audio during checks.
        let (frames, stream) = AsyncStream<Int>.makeStream()
        ReplyVoice.synth.write(words) { buffer in
          if let audio = buffer as? AVAudioPCMBuffer, audio.frameLength > 1 {
            stream.yield(Int(audio.frameLength))
          } else {
            stream.finish()
          }
        }
        var total = 0
        for await count in frames { total += count }
        guard total > 1000 else { throw TestError.voice }
        print(
          "Recognized follow-up, remembered the island, rejected a duplicate final and rendered",
          total, "speech frames.")
        return
      }
    }
    throw TestError.timeout
  }
  @MainActor static func checkPlayback() async throws {
    guard let reply = ReplyVoice.utterance("The light in the tower can be seen for many miles.")
    else { throw TestError.voice }
    reply.volume = 0
    ReplyVoice.synth.speak(reply)
    defer { silenceReply() }
    try await Task.sleep(for: .milliseconds(500))
    guard isSpeaking(), pauseReply(true) else { throw TestError.voice }
    try await Task.sleep(for: .milliseconds(100))
    guard ReplyVoice.synth.isPaused, isSpeaking(), pauseReply(false) else { throw TestError.voice }
    try await Task.sleep(for: .milliseconds(100))
    guard !ReplyVoice.synth.isPaused, isSpeaking(), pauseReply(true) else { throw TestError.voice }
    silenceReply()
    try await Task.sleep(for: .milliseconds(100))
    guard !isSpeaking(), !pauseReply(false) else { throw TestError.voice }
    print("Silent playback paused, resumed and stayed stopped after cancellation.")
  }
  @MainActor static func sampleQuestion() async throws -> String {
    var bytes = [UInt8](repeating: 0, count: 4096)
    startTrial(30, 4)
    defer { endTrial(30, false) }
    endTrial(30, true)
    for _ in 0..<200 {
      let count = pollTrial(30, &bytes, 4096)
      if count < 0 { throw TestError.recognition }
      if count > 1 {
        return String(decoding: bytes.prefix(Int(count - 1)), as: UTF8.self)
      }
      try await Task.sleep(for: .milliseconds(40))
    }
    throw TestError.timeout
  }
  enum TestError: Error { case generation, memory, timeout, recognition, voice }
}
