# Axio for iPhone

The phone app's SwiftUI shell (mobile design step 5). It is a remote for
Axio sessions on your own computer: pair, see threads, read and answer,
approve permissions, start a task.

Today it runs only against demo data, and only in a Debug build.
`DemoRemote` replays the JSON-lines fixtures in `Axio/Fixtures/`: protocol
v1 frames in the shapes `crates/axio-protocol` writes, read by the same
decoders that `AxioTests/GoldenWireTests` hold to that crate's golden
`fixtures/sessions.jsonl` (a copy is in `AxioTests/Golden/`). It opens no
socket and reads nothing but its own bundle. Every screen that names a
computer marks it "Demo".

A Release build has no demo: the `DEMO` compilation condition is set for
Debug only, and the Release configuration leaves `DemoRemote.swift` and the
fixtures out of the app. With no core yet it runs `NoRemote`, so it opens
on the empty add-a-computer screen.

## Build and test

Xcode 27 and an iOS 18 or later simulator. No signing, no Apple account,
no XcodeGen, no Swift packages: the project in `Axio.xcodeproj` is checked
in, and its folders are synchronised groups, so new files need no project
edit.

```sh
DEST='platform=iOS Simulator,name=iPhone 18 Pro'
xcodebuild -project Axio.xcodeproj -scheme Axio -sdk iphonesimulator \
  -destination "$DEST" CODE_SIGNING_ALLOWED=NO build
xcodebuild -project Axio.xcodeproj -scheme Axio -sdk iphonesimulator \
  -destination "$DEST" -parallel-testing-enabled NO CODE_SIGNING_ALLOWED=NO test
# The Release build, without the demo:
xcodebuild -project Axio.xcodeproj -scheme Axio -configuration Release \
  -sdk iphonesimulator -destination "$DEST" CODE_SIGNING_ALLOWED=NO build
```

When `crates/axio-protocol/fixtures/sessions.jsonl` changes, copy it to
`AxioTests/Golden/sessions.jsonl`; `GoldenWireTests` fails until you do
(and skips while the crate is not in the checkout).

On the shared Mac, run these through the heavy lane
(`cd ~/umbral && just heavy run --label "axio-app: ios …" -- …`).

`apps/ios` is not part of the Cargo workspace.

## Layout

- `Axio/Remote/AxioRemote.swift`: the `AxioRemote` protocol and its
  records, mirroring the UniFFI API in mobile design §1.6.
- `Axio/Remote/DemoRemote.swift`, `Wire.swift`, `ThreadReducer.swift`: the
  demo stand-in and the bits of the protocol and reducer it needs.
  `NoRemote` (in `RemoteStore.swift`) is what Release runs.
- `Axio/Models/`: `RemoteStore` (the one `@Observable` store) and a small
  model per screen.
- `Axio/Views/`: threads, thread, permission sheet, pair (with the
  identity-changed warning), computers, new task.
- `Axio/Theme/Tokens.swift`: the GUI design's token names over iOS system
  colours. `TokenContrastTests` holds them to the design's contrast rules.
- `AxioTests/`: the screen models driven by `DemoRemote` with manual
  pacing. `AxioUITests/`: open a thread and answer its permission.

## What comes next

- **The real core.** When `crates/axio-remote-ffi` lands, the generated
  UniFFI `Remote` takes the place of `DemoRemote` and `NoRemote`. That is
  more than a constructor: the generated records replace the hand-written
  ones in `AxioRemote.swift` (and their Swift names must match what the
  views use, or the views change); the app gets a real build configuration
  for it in `AxioApp.swift`; the device key comes from the Keychain;
  `Wire.swift`, `ThreadReducer.swift`, `DemoRemote.swift` and the fixtures
  go away, since the Rust core owns the protocol and the reducer; and the
  tests that drive `DemoRemote` move onto the core's own fixtures. The
  checks the phone makes today stay with the screen models: an answer goes
  only to the question its sheet reviewed, once, and only with an option
  the phone may pick.
- **Pairing, keys, Face ID.** The pair screen is all there, but its button
  stays off ("Pairing arrives after the security review") until the
  pairing and TLS code passes the review. The device key in the Keychain,
  Face ID before allow answers, and QR scanning come with it.
- **Dictation.** The mic buttons say plainly that dictation is not available
  yet. It will be on-device only, and its text lands in the composer for
  you to check; nothing is sent by itself.

The pull request stays a draft until the app talks to a real `axio serve`.
