import AVFoundation
import AppKit
import Speech

// Voice processing removes the speaker signal. A recognizer may still
// transcribe a fragment, including punctuation or a substituted word.
struct ReplyEcho {
  private let reply: [String]
  private static func tokens(_ text: String) -> [Substring] {
    text.split { !$0.isLetter && !$0.isNumber }
  }

  init(_ text: String) {
    reply = Self.tokens(text).map { $0.lowercased() }
  }

  func userWords(_ text: String, partial: Bool = false) -> String {
    let parts = Self.tokens(text)
    guard !parts.isEmpty else { return "" }
    let words = parts.map { $0.lowercased() }
    var prefix = 0
    for start in reply.indices {
      let available = min(words.count, reply.count - start)
      var differences = 0
      for n in 0..<available {
        // "The light" can be the first update for "the lighthouse".
        let incomplete = partial && n == words.count - 1 && reply[start + n].hasPrefix(words[n])
        if words[n] != reply[start + n] && !incomplete {
          differences += 1
          if differences > words.count / 5 { break }
        } else if differences == 0 && n >= 2 && start + n + 1 == reply.count {
          prefix = max(prefix, n + 1)
        }
      }
      if available == words.count && differences <= words.count / 5 { return "" }
    }
    // Keep the original punctuation and spelling of the new question.
    if prefix > 0 && prefix < parts.count {
      return String(text[parts[prefix].startIndex...])
    }
    return text
  }
}

// Only a hint to pause playback. The transcript still decides whether to
// discard the reply. Analyze 20 ms frames off the audio callback.
struct VoiceOnset {
  private var samples = [Float](repeating: 0, count: 160)
  private var index = 0
  private var recent: UInt8 = 0
  private var armed = true
  private var quiet = 0

  mutating func push(_ sample: Float) -> Bool {
    samples[index] = sample
    index += 1
    guard index == samples.count else { return false }
    index = 0
    let voiced = periodic()
    recent = ((recent << 1) | (voiced ? 1 : 0)) & 31
    quiet = voiced ? 0 : min(20, quiet + 1)
    if quiet == 20 { armed = true }
    guard armed && recent.nonzeroBitCount >= 3 else { return false }
    armed = false
    return true
  }

  private mutating func periodic() -> Bool {
    let mean = samples.reduce(0, +) / Float(samples.count)
    var energy: Float = 0
    for i in samples.indices {
      samples[i] -= mean
      energy += samples[i] * samples[i]
    }
    guard energy > 0.007 * 0.007 * Float(samples.count) else { return false }
    // Require repeated structure in the voice pitch range, rather than
    // treating a loud click or a puff of air as the start of a word.
    for lag in 19...105 {
      var cross: Float = 0
      var power: Float = 0
      for i in lag..<samples.count {
        let a = samples[i]
        let b = samples[i - lag]
        cross += a * b
        power += a * a + b * b
      }
      if power > 0.4 * energy && 2 * cross > 0.62 * power { return true }
    }
    return false
  }

  mutating func detect(_ pcm: AVAudioPCMBuffer) -> Bool {
    let step = max(1, Int((pcm.format.sampleRate / 8000).rounded()))
    let frames = stride(from: 0, to: Int(pcm.frameLength), by: step)
    let channels = pcm.format.isInterleaved ? Int(pcm.format.channelCount) : 1
    var began = false
    if let data = pcm.floatChannelData {
      for i in frames where push(data[0][i * channels]) { began = true }
    } else if let data = pcm.int16ChannelData {
      for i in frames where push(Float(data[0][i * channels]) / 32768) { began = true }
    }
    return began
  }
}

@MainActor final class Interruption {
  private var echo: ReplyEcho?
  private var playbackEnded: ContinuousClock.Instant?
  private var interrupted = false
  private var interruptPending = false
  private var onset = false
  private var resumeAt: ContinuousClock.Instant?

  func possibleSpeech() {
    if resumeAt == nil { onset = true }
  }

  // Poll on the same session as the transcript. Never schedule a delayed
  // resume that could restart playback after cancellation or a chat change.
  func playbackChange(at now: ContinuousClock.Instant) -> Int32? {
    guard !interrupted, playbackEnded == nil else { return nil }
    if let resumeAt, now >= resumeAt {
      self.resumeAt = nil
      return -10
    }
    guard onset else { return nil }
    onset = false
    resumeAt = now + .milliseconds(1450)
    return -9
  }

  init(_ reply: String) { echo = ReplyEcho(reply) }

  func playbackFinished(at now: ContinuousClock.Instant) {
    if let ended = playbackEnded {
      if ended.duration(to: now) > .milliseconds(1250) { echo = nil }
    } else {
      playbackEnded = now
    }
  }

  func take() -> Bool {
    defer { interruptPending = false }
    return interruptPending
  }

  func filter(_ text: String, final: Bool) -> String {
    guard let echo else { return text }
    let words = echo.userWords(text, partial: !final)
    let tokens = words.split { !$0.isLetter && !$0.isNumber }
    guard let first = tokens.first else { return "" }
    if !interrupted && playbackEnded == nil {
      // Isolated, provisional syllables are often corrected on the next update.
      guard final || tokens.count > 1 || ["wait", "stop", "no", "hey"].contains(first.lowercased())
      else { return "" }
      interrupted = true
      interruptPending = true
    }
    return words
  }

}

// The recognizer can batch provisional words about a second apart.
// Its final segment already includes a pause. Allow a little more time
// for the speaker to continue before closing the input stream.
struct SpeechPause {
  private var deadline: ContinuousClock.Instant?

  mutating func heard(final: Bool, at now: ContinuousClock.Instant) {
    deadline = now + .milliseconds(final ? 500 : 1650)
  }

  func ready(at now: ContinuousClock.Instant) -> Bool {
    guard let deadline else { return false }
    return now >= deadline
  }
}

// Compiled only for the on-device trial. Never request permission or assets.
enum LocalSpeech {
  typealias Progress = @MainActor @Sendable (Bool) -> Void
  enum Failure: Error { case unavailable, unrecognized, format, overflow }

  // The tap accepts 100–400 ms. Request its shortest supported interval
  // at the actual input rate. The driver can still choose another size.
  static func tapFrames(_ rate: Double) -> AVAudioFrameCount {
    AVAudioFrameCount((rate / 10).rounded(.up))
  }

  static func permitted(_ status: AVAuthorizationStatus, held: Bool) -> Bool {
    status == .authorized && held
  }

  static func english(_ locales: [Locale]) -> Locale? {
    let english = locales.filter { $0.language.languageCode?.identifier == "en" }
    return english.first { $0.region?.identifier == Locale.current.region?.identifier }
      ?? english.first { $0.region?.identifier == "US" } ?? english.first
  }

  @available(macOS 26, *)
  static func available() async -> Locale? {
    guard SpeechTranscriber.isAvailable else { return nil }
    return english(await SpeechTranscriber.installedLocales)
  }

  // The synthesizer writes only to this stream, never to a file or the speakers.
  @available(macOS 26, *)
  @MainActor static func sample(
    _ phrase: String, interruption: Interruption? = nil, progress: Progress? = nil
  ) async throws -> String {
    let synthesizer = AVSpeechSynthesizer()
    let utterance = AVSpeechUtterance(string: phrase)
    guard
      let voice = AVSpeechSynthesisVoice.speechVoices().first(where: {
        $0.language == "en-US" && $0.identifier.hasPrefix("com.apple.voice.compact.")
      })
    else { throw Failure.unavailable }
    utterance.voice = voice
    let (stream, feed) = Audio.makeStream()
    synthesizer.write(utterance) { audio in
      // Some installed voices end with a one-frame sentinel.
      if let pcm = audio as? AVAudioPCMBuffer, pcm.frameLength > 1 {
        feed.yield(pcm)
      } else {
        feed.finish()
      }
    }
    defer { synthesizer.stopSpeaking(at: .immediate) }
    return try await recognize(stream, interruption: interruption, progress: progress)
  }

  typealias Audio = AsyncThrowingStream<AVAudioPCMBuffer, Error>

  @available(macOS 26, *)
  static func recognize(
    _ audio: Audio, interruption: Interruption? = nil, progress: Progress? = nil
  ) async throws -> String {
    guard let locale = await available() else { throw Failure.unavailable }
    let module = SpeechTranscriber(
      locale: locale, preset: progress == nil ? .transcription : .progressiveTranscription)
    guard let format = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [module])
    else { throw Failure.format }
    let (inputs, feed) = AsyncStream<AnalyzerInput>.makeStream(
      bufferingPolicy: .bufferingOldest(256))
    let analyzer = SpeechAnalyzer(inputSequence: inputs, modules: [module])
    let result = Task {
      var words = ""
      for try await part in module.results {
        var text = String(part.text.characters)
        if let interruption { text = await interruption.filter(text, final: part.isFinal) }
        if let progress, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
          await progress(part.isFinal)
        }
        if part.isFinal { words += text }
      }
      return words.trimmingCharacters(in: .whitespacesAndNewlines)
    }
    do {
      var converter: AVAudioConverter?
      var onset = VoiceOnset()
      for try await pcm in audio {
        try Task.checkCancellation()
        if converter == nil { converter = AVAudioConverter(from: pcm.format, to: format) }
        guard let converter, converter.inputFormat == pcm.format else { throw Failure.format }
        let frames = ceil(Double(pcm.frameLength) * format.sampleRate / pcm.format.sampleRate)
        guard let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: UInt32(frames) + 64)
        else { throw Failure.format }
        var consumed = false
        let status = converter.convert(to: buffer, error: nil) { _, state in
          if consumed {
            state.pointee = .noDataNow
            return nil
          }
          consumed = true
          state.pointee = .haveData
          return pcm
        }
        guard status != .error else { throw Failure.format }
        if let interruption, onset.detect(buffer) { await interruption.possibleSpeech() }
        if buffer.frameLength > 0, case .dropped = feed.yield(AnalyzerInput(buffer: buffer)) {
          throw Failure.overflow
        }
      }
      feed.finish()
      try Task.checkCancellation()
      let words = try await withTaskCancellationHandler {
        try await analyzer.finalizeAndFinishThroughEndOfInput()
        return try await result.value
      } onCancel: {
        result.cancel()
        Task { await analyzer.cancelAndFinishNow() }
      }
      try Task.checkCancellation()
      guard !words.isEmpty else { throw Failure.unrecognized }
      return words
    } catch {
      feed.finish()
      result.cancel()
      await analyzer.cancelAndFinishNow()
      throw error
    }
  }
}

// Owned on AppKit's main thread. The tap only feeds its own bounded stream.
// No reference to an editor, draft or project crosses into the audio callback.
@MainActor private final class Trial {
  let id: UInt64
  let sample: String?
  let automatic: Bool
  var pause = SpeechPause()
  let interruption: Interruption?
  weak var window: NSWindow?
  var task: Task<Void, Never>?
  var engine: AVAudioEngine?
  var feed: LocalSpeech.Audio.Continuation?
  var released = false
  var status: Int32 = 0
  var words = ""

  init(id: UInt64, sample: String?, automatic: Bool, interruption: Interruption?) {
    self.id = id
    self.sample = sample
    self.automatic = automatic
    self.interruption = interruption
    if sample == nil { window = NSApp.keyWindow }
  }

  func stopAudio() {
    if let engine {
      engine.stop()
      engine.inputNode.removeTap(onBus: 0)
      self.engine = nil
    }
    feed?.finish()
    feed = nil
  }

  func cancel() {
    task?.cancel()
    stopAudio()
    words = ""
  }

  var authorizedGesture: Bool {
    NSApp.isActive && window?.isVisible == true && window === NSApp.keyWindow
      && (automatic || NSEvent.pressedMouseButtons & 1 != 0)
  }

  private func installLegacyTap(
    _ input: AVAudioInputNode, _ format: AVAudioFormat,
    _ push: @escaping @Sendable (AVAudioPCMBuffer) -> Void
  ) {
    input.installTap(onBus: 0, bufferSize: LocalSpeech.tapFrames(format.sampleRate), format: format)
    { buffer, _ in
      if let copy = buffer.copy() as? AVAudioPCMBuffer { push(copy) }
    }
  }

  func start() {
    task = Task { [weak self] in
      guard let self, !Task.isCancelled else { return }
      guard #available(macOS 26, *), await LocalSpeech.available() != nil else {
        self.status = -2
        return
      }
      guard !Task.isCancelled else { return }
      do {
        var progress: LocalSpeech.Progress?
        if self.automatic {
          progress = { [weak self] final in self?.pause.heard(final: final, at: .now) }
        }
        if let sample = self.sample {
          // Give the first spoken answer time to begin before the scripted speaker cuts in.
          if self.interruption != nil { try await Task.sleep(for: .seconds(1)) }
          self.words = try await LocalSpeech.sample(
            sample, interruption: self.interruption, progress: progress)
        } else {
          guard !self.released, self.authorizedGesture else {
            self.status = -3
            return
          }
          guard Bundle.main.object(forInfoDictionaryKey: "NSMicrophoneUsageDescription") != nil,
            LocalSpeech.permitted(
              AVCaptureDevice.authorizationStatus(for: .audio), held: self.authorizedGesture)
          else {
            self.status = -4
            return
          }
          let engine = AVAudioEngine()
          let input = engine.inputNode
          if self.interruption != nil {
            try input.setVoiceProcessingEnabled(true)
            guard input.isVoiceProcessingEnabled, !input.isVoiceProcessingBypassed else {
              self.status = -8
              return
            }
            input.voiceProcessingOtherAudioDuckingConfiguration = .init(
              enableAdvancedDucking: false, duckingLevel: .min)
          }
          let format = input.outputFormat(forBus: 0)
          guard format.channelCount > 0, format.sampleRate > 0 else {
            throw LocalSpeech.Failure.format
          }
          let (stream, feed) = LocalSpeech.Audio.makeStream(bufferingPolicy: .bufferingOldest(64))
          self.feed = feed
          let push: @Sendable (AVAudioPCMBuffer) -> Void = { copy in
            if case .dropped = feed.yield(copy) {
              feed.finish(throwing: LocalSpeech.Failure.overflow)
            }
          }
          #if compiler(>=6.4)
            if #available(macOS 27, *) {
              try input.installAudioTap(
                onBus: 0, bufferSize: LocalSpeech.tapFrames(format.sampleRate), format: format
              ) { buffer, _ in
                push(AVAudioPCMBuffer(copying: buffer))
              }
            } else {
              installLegacyTap(input, format, push)
            }
          #else
            installLegacyTap(input, format, push)
          #endif
          self.engine = engine
          guard self.authorizedGesture else {
            self.stopAudio()
            self.status = -3
            return
          }
          try engine.start()
          self.status = 1
          self.words = try await LocalSpeech.recognize(
            stream, interruption: self.interruption, progress: progress)
        }
        self.status = 2
      } catch {
        self.status = self.status == 0 && self.interruption != nil && !self.released ? -8 : -1
      }
      self.stopAudio()
    }
  }
}

@MainActor private var trial: Trial?

@_cdecl("axio_speech_start")
@MainActor func startTrial(_ id: UInt64, _ source: Int32, _ reply: UnsafePointer<CChar>? = nil) {
  trial?.cancel()
  trial = nil
  let phrase: String?
  switch source {
  case 0: phrase = nil
  case 1: phrase = "Explain how this project handles cancellation."
  case 2: phrase = "What are my agents doing?"
  case 3: phrase = "Stop this turn."
  case 4: phrase = "What did we name the island?"
  case 5: phrase = nil
  case 6: phrase = "Let's name our island Topaz."
  case 7: phrase = "What did we name the island?"
  case 8: phrase = nil
  case 9: phrase = "Wait, tell me about snow instead."
  case 10: phrase = "Describe a lighthouse in three sentences."
  default: return
  }
  var interruption: Interruption?
  if source == 8 || source == 9 {
    guard let reply, reply.pointee != 0 else { return }
    interruption = Interruption(String(cString: reply))
  }
  let next = Trial(id: id, sample: phrase, automatic: source >= 5, interruption: interruption)
  trial = next
  next.start()
}

@_cdecl("axio_speech_end")
@MainActor func endTrial(_ id: UInt64, _ release: Bool) {
  guard let active = trial, active.id == id else { return }
  if !release {
    active.cancel()
    trial = nil
  } else {
    active.released = true
    active.stopAudio()
    if active.status == 1 { active.status = 0 }
  }
}

@_cdecl("axio_speech_poll")
@MainActor func pollTrial(
  _ id: UInt64, _ bytes: UnsafeMutablePointer<UInt8>?, _ capacity: Int,
  _ playing: Bool = true
)
  -> Int32
{
  guard let active = trial, active.id == id else { return -1 }
  if active.status == 1 && !active.authorizedGesture {
    active.cancel()
    active.status = -3
  }
  if !playing { active.interruption?.playbackFinished(at: .now) }
  if !active.released && active.status >= 0 && active.interruption?.take() == true {
    return -7
  }
  if playing && !active.released && active.status >= 0,
    let change = active.interruption?.playbackChange(at: .now)
  {
    return change
  }
  // Ask Rust to close the turn. Only a matching release may deliver text.
  if active.automatic && !active.released && active.status > 0 && active.pause.ready(at: .now) {
    return -6
  }
  guard active.status == 2 else { return active.status }
  guard active.released else { return 0 }
  let utf8 = Array(active.words.utf8)
  guard let bytes, !utf8.isEmpty, utf8.count <= capacity else { return -1 }
  // Take the result, even if the next poll arrives before Rust finishes the edit.
  trial = nil
  bytes.update(from: utf8, count: utf8.count)
  return Int32(utf8.count) + 1
}

@_cdecl("axio_microphone_allowed")
@MainActor func microphoneAllowed() -> Bool {
  AVCaptureDevice.authorizationStatus(for: .audio) == .authorized
}
