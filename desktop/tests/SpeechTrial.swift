import AVFoundation
import Foundation

@main struct LocalSpeechTest {
  @MainActor static func main() async {
    do { try await run() } catch {
      print(error)
      exit(1)
    }
  }
  @MainActor static func run() async throws {
    precondition(LocalSpeech.english([]) == nil)
    precondition(LocalSpeech.english([Locale(identifier: "fr_FR")]) == nil)
    precondition(!LocalSpeech.permitted(.notDetermined, held: true))
    precondition(!LocalSpeech.permitted(.denied, held: true))
    precondition(!LocalSpeech.permitted(.authorized, held: false))
    precondition(LocalSpeech.permitted(.authorized, held: true))
    var pause = SpeechPause()
    let now = ContinuousClock.now
    precondition(!pause.ready(at: now + .seconds(20)))
    pause.heard(final: false, at: now)
    precondition(!pause.ready(at: now + .seconds(1)))
    pause.heard(final: true, at: now + .seconds(1))
    precondition(!pause.ready(at: now + .milliseconds(1250)))
    pause.heard(final: false, at: now + .milliseconds(1300))
    precondition(!pause.ready(at: now + .seconds(2)))
    precondition(pause.ready(at: now + .seconds(3)))
    checkEcho()
    checkOnset()
    precondition(LocalSpeech.tapFrames(48000) == 4800)
    precondition(LocalSpeech.tapFrames(16000) == 1600)
    guard #available(macOS 26, *), await LocalSpeech.available() != nil else {
      print("Skipped recognition. No installed English recognizer.")
      return
    }
    try await checkCancellation()
    try await checkDelivery()
    try await checkPause()
    try await checkOpenInput()
    try await checkInterruption()
    try await checkLoopback()
    try await checkLiveOverlap()
    try await checkLiveOverlap(batched: true)
    for phrase in [
      "What are my agents doing?", "Explain how this project handles cancellation.",
      "Stop this turn.",
    ] {
      let start = ContinuousClock.now
      let words = try await LocalSpeech.sample(phrase)
      let letters: (String) -> String = { $0.lowercased().filter { $0.isLetter } }
      print("Generated speech", words, start.duration(to: .now))
      guard letters(words) == letters(phrase) else { throw LocalSpeech.Failure.unrecognized }
    }
  }
}

@MainActor func checkOnset() {
  var onset = VoiceOnset()
  var seed: UInt32 = 811
  for i in 0..<16000 {
    seed = seed &* 1_664_525 &+ 1_013_904_223
    let noise = Float(seed) / Float(UInt32.max) - 0.5
    let sample: Float = i < 8000 ? (i == 4321 ? 1 : 0) : noise
    precondition(!onset.push(sample))
  }
  let now = ContinuousClock.now
  let candidate = Interruption("The first boat arrives at dusk.")
  candidate.possibleSpeech()
  precondition(candidate.playbackChange(at: now) == -9)
  precondition(candidate.playbackChange(at: now + .seconds(1)) == nil)
  precondition(candidate.filter("at dusk", final: true).isEmpty)
  precondition(!candidate.take())
  precondition(candidate.playbackChange(at: now + .seconds(2)) == -10)
  precondition(candidate.playbackChange(at: now + .seconds(3)) == nil)
  candidate.possibleSpeech()
  precondition(candidate.playbackChange(at: now + .seconds(4)) == -9)
  precondition(candidate.filter("Wait", final: false) == "Wait")
  precondition(candidate.take())
  precondition(candidate.playbackChange(at: now + .seconds(6)) == nil)
  let ended = Interruption("Another answer.")
  ended.possibleSpeech()
  ended.playbackFinished(at: now)
  precondition(ended.playbackChange(at: now) == nil)
}

@MainActor func checkEcho() {
  let light = ReplyEcho("The lighthouse has a tall tower.")
  precondition(light.userWords("The light", partial: true).isEmpty)
  precondition(light.userWords("The light", partial: false) == "The light")
  let echo = ReplyEcho("Our island is called Topaz. The next boat arrives at sunset.")
  for fragment in [
    "", "…", "OUR ISLAND", "called Topaz", "next boat arrives at sunset!",
    "Our island was called Topaz.", "The next boat arrives at sunset.",
  ] {
    precondition(echo.userWords(fragment).isEmpty, fragment)
  }
  for phrase in ["Wait", "Stop listening.", "How about a train?", "The next boat is late."] {
    precondition(echo.userWords(phrase) == phrase)
  }
  precondition(echo.userWords("boat arrives at sunset. Wait, what time?") == "Wait, what time?")
  let finished = Interruption("The lighthouse has a tall tower.")
  let now = ContinuousClock.now
  finished.playbackFinished(at: now)
  precondition(finished.filter("a tall tower", final: true).isEmpty)
  precondition(finished.filter("Wait", final: true) == "Wait")
  precondition(!finished.take())
  finished.playbackFinished(at: now + .seconds(2))
  precondition(finished.filter("a tall tower", final: true) == "a tall tower")
  precondition(!finished.take())
}

@MainActor func checkInterruption() async throws {
  var bytes = [UInt8](repeating: 0, count: 4096)
  let spoken = "The lighthouse has a tall tower and a bright lamp."
  spoken.withCString { startTrial(51, 9, $0) }
  endTrial(51, false)
  spoken.withCString { startTrial(52, 9, $0) }
  defer { endTrial(52, false) }
  var interrupted = false
  var finished = false
  for _ in 0..<200 {
    try await Task.sleep(for: .milliseconds(24))
    precondition(pollTrial(51, &bytes, 4096) < 0)
    let status = pollTrial(52, &bytes, 4096)
    if status == -9 {
      precondition(!interrupted && !finished)
    } else if status == -7 {
      precondition(!interrupted && !finished)
      interrupted = true
    } else if status == -6 {
      precondition(interrupted && !finished)
      finished = true
      endTrial(52, true)
    } else if status > 1 {
      let text = String(decoding: bytes.prefix(Int(status - 1)), as: UTF8.self).lowercased()
      guard finished && text.hasPrefix("wait") && text.contains("snow") else {
        throw LocalSpeech.Failure.unrecognized
      }
      precondition(pollTrial(52, &bytes, 4096) < 0)
      print("Interrupted once and delivered one complete follow-up with the first word intact")
      return
    } else if status < 0 {
      throw LocalSpeech.Failure.unrecognized
    }
  }
  throw Delivery.timeout
}

// A microphone never signals end of file while we're waiting for a pause.
// Deliver words and silent frames, keeping the input open until detection.
@MainActor func checkOpenInput() async throws {
  let synth = AVSpeechSynthesizer()
  let phrase = AVSpeechUtterance(string: "What did we name the island?")
  phrase.voice = AVSpeechSynthesisVoice(language: "en-US")
  let (stream, feed) = LocalSpeech.Audio.makeStream()
  var pause = SpeechPause()
  let recognition = Task {
    try await LocalSpeech.recognize(
      stream,
      progress: { final in
        pause.heard(final: final, at: .now)
      })
  }
  defer {
    synth.stopSpeaking(at: .immediate)
    feed.finish()
    recognition.cancel()
  }
  synth.write(phrase) { audio in
    guard let pcm = audio as? AVAudioPCMBuffer else { return }
    if pcm.frameLength > 1 {
      feed.yield(pcm)
    } else {
      guard let silence = AVAudioPCMBuffer(pcmFormat: pcm.format, frameCapacity: 2048) else {
        return
      }
      silence.frameLength = silence.frameCapacity
      let data = silence.mutableAudioBufferList.pointee.mBuffers
      memset(data.mData, 0, Int(data.mDataByteSize))
      for _ in 0..<36 { feed.yield(silence) }
    }
  }
  for _ in 0..<160 {
    try await Task.sleep(for: .milliseconds(50))
    if pause.ready(at: .now) {
      feed.finish()
      let words = try await recognition.value
      guard words.lowercased().contains("island") else { throw LocalSpeech.Failure.unrecognized }
      print("Detected a pause before closing the audio input")
      return
    }
  }
  throw Delivery.timeout
}

@MainActor func checkPause() async throws {
  startTrial(40, 6)
  defer { endTrial(40, false) }
  var bytes = [UInt8](repeating: 0, count: 4096)
  var ended = false
  for _ in 0..<200 {
    try await Task.sleep(for: .milliseconds(50))
    let status = pollTrial(40, &bytes, 4096)
    if status == -6 {
      precondition(!ended)
      ended = true
      endTrial(40, true)
    } else if status > 1 {
      let text = String(decoding: bytes.prefix(Int(status - 1)), as: UTF8.self)
      guard ended, text.lowercased().contains("island") else {
        throw LocalSpeech.Failure.unrecognized
      }
      precondition(pollTrial(40, &bytes, 4096) < 0)
      print("Generated speech triggered one hands-free pause and one final")
      return
    } else if status < 0 {
      throw LocalSpeech.Failure.unrecognized
    }
  }
  throw Delivery.timeout
}

@MainActor func checkCancellation() async throws {
  startTrial(12, 1)
  endTrial(12, false)
  startTrial(13, 2)
  endTrial(12, true)
  precondition(pollTrial(12, nil, 0) < 0)
  precondition(pollTrial(13, nil, 0) == 0)
  endTrial(13, false)
  precondition(pollTrial(13, nil, 0) < 0)
}

@MainActor func checkDelivery() async throws {
  var bytes = [UInt8](repeating: 0, count: 65536)
  startTrial(20, 1)
  try await Task.sleep(for: .milliseconds(40))
  endTrial(20, false)
  startTrial(21, 2)
  try await Task.sleep(for: .seconds(1))
  let capacity = bytes.count
  precondition(pollTrial(20, &bytes, capacity) < 0)
  precondition(pollTrial(21, &bytes, capacity) == 0)
  endTrial(21, true)
  for _ in 0..<200 {
    let status = pollTrial(21, &bytes, capacity)
    if status > 1 {
      let value = String(decoding: bytes.prefix(Int(status - 1)), as: UTF8.self)
      guard value.lowercased().contains("agents") else { throw LocalSpeech.Failure.unrecognized }
      guard pollTrial(21, &bytes, capacity) < 0 else { throw Delivery.duplicate }
      print("Cancelled input discarded and released result delivered once")
      return
    }
    if status < 0 { throw LocalSpeech.Failure.unrecognized }
    try await Task.sleep(for: .milliseconds(40))
  }
  throw Delivery.timeout
}
private enum Delivery: Error { case duplicate, timeout }

@MainActor func checkLoopback() async throws {
  for reply in [
    "The lighthouse has a tall tower and a bright lamp.",
    "The island is called Topaz. There are three boats on the water.",
    "You can say stop listening to finish the conversation.",
    "Wait, tell me about snow and the mountains instead.",
  ] {
    let detector = Interruption(reply)
    var heard = false
    do {
      _ = try await LocalSpeech.sample(
        reply, interruption: detector, progress: { _ in heard = true })
      throw Overlap.echo
    } catch LocalSpeech.Failure.unrecognized {
      guard !heard, !detector.take() else { throw Overlap.echo }
    }
  }
  print("Four synthesized replies produced no confirmed interruption and no follow-up")
}

@MainActor func checkLiveOverlap(batched: Bool = false) async throws {
  let detector = Interruption("The lighthouse has a tall tower and a bright lamp.")
  let synth = AVSpeechSynthesizer()
  let phrase = AVSpeechUtterance(string: "Wait, tell me about snow and the mountains instead.")
  phrase.voice = AVSpeechSynthesisVoice(language: "en-US")
  let (stream, feed) = LocalSpeech.Audio.makeStream()
  let recognition = Task {
    try await LocalSpeech.recognize(stream, interruption: detector, progress: { _ in })
  }
  defer {
    synth.stopSpeaking(at: .immediate)
    feed.finish()
    recognition.cancel()
  }
  let (chunks, output) = AsyncStream<AVAudioPCMBuffer>.makeStream()
  synth.write(phrase) { buffer in
    if let pcm = buffer as? AVAudioPCMBuffer, pcm.frameLength > 1 {
      output.yield(pcm)
    } else {
      output.finish()
    }
  }
  // Exercise the actual synthesizer at zero volume. Time the observed
  // playback pause independently of the transcript that commits the turn.
  guard let answer = ReplyVoice.utterance("The lighthouse has a tall tower and a bright lamp.")
  else {
    throw LocalSpeech.Failure.unavailable
  }
  answer.volume = 0
  ReplyVoice.synth.speak(answer)
  defer { silenceReply() }
  try await Task.sleep(for: .milliseconds(450))
  guard isSpeaking() else { throw Overlap.late }
  var sent = Duration.zero
  let start = ContinuousClock.now
  var nextBatch = Duration.milliseconds(100)
  var nextPoll = Duration.milliseconds(24)
  var elapsed: Duration?
  var paused: Duration?
  var observed: Duration?
  for await pcm in chunks {
    // Exercise both fine-grained generated frames and input arriving
    // in batches, with the window checking playback every 24 ms.
    sent += .seconds(Double(pcm.frameLength) / pcm.format.sampleRate)
    if sent > nextBatch { nextBatch += .milliseconds(100) }
    let due = batched ? nextBatch : sent
    while batched && nextPoll < due {
      try await Task.sleep(until: start + nextPoll, clock: .continuous)
      try poll()
      nextPoll += .milliseconds(24)
    }
    try await Task.sleep(until: start + due, clock: .continuous)
    feed.yield(pcm)
    if !batched { try poll() }
  }
  func poll() throws {
    if let change = detector.playbackChange(at: .now) {
      guard change == -9, paused == nil else { throw Delivery.duplicate }
      paused = start.duration(to: .now)
      guard pauseReply(true) else { throw Overlap.late }
    }
    if observed == nil && ReplyVoice.synth.isPaused { observed = start.duration(to: .now) }
    if detector.take() {
      silenceReply()
      guard elapsed == nil else { throw Delivery.duplicate }
      elapsed = start.duration(to: .now)
    }
  }
  guard let elapsed, let paused, let observed,
    paused < .milliseconds(400), observed < .milliseconds(400), observed < elapsed
  else {
    throw Overlap.late
  }
  print(
    batched ? "100 ms batches." : "Individual frames.",
    "Reversible pause requested after", paused, "and observed on silent playback after", observed)
  feed.finish()
  let text = try await recognition.value.lowercased()
  guard text.hasPrefix("wait"), text.contains("mountains"), !detector.take() else {
    throw LocalSpeech.Failure.unrecognized
  }
  print(
    "Detected interruption after", elapsed, "during", sent,
    "of paced input. Preserved the question.")
}

private enum Overlap: Error { case echo, late }
