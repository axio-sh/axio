# Axio for iPhone

The phone app's SwiftUI shell (mobile design step 5). It is a remote for
Axio sessions on your own computer: pair, see threads, read and answer,
approve permissions, start a task.

Today it runs only against demo data. `DemoRemote` replays the JSON-lines
fixtures in `Axio/Fixtures/` (protocol v1 frames, mobile design §2). It
opens no socket and reads nothing but its own bundle.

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
  -destination "$DEST" CODE_SIGNING_ALLOWED=NO test
```

On the shared Mac, run these through the heavy lane
(`cd ~/umbral && just heavy run --label "axio-app: ios …" -- …`).

`apps/ios` is not part of the Cargo workspace.

## Layout

- `Axio/Remote/AxioRemote.swift`: the `AxioRemote` protocol and its
  records, mirroring the UniFFI API in mobile design §1.6.
- `Axio/Remote/DemoRemote.swift`, `Wire.swift`, `ThreadReducer.swift`: the
  demo stand-in and the bits of the protocol and reducer it needs.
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
  UniFFI `Remote` replaces `DemoRemote` behind the same `AxioRemote`
  protocol: one constructor call in `AxioApp.swift` changes. `Wire.swift`
  and `ThreadReducer.swift` go away with it; the Rust core owns the
  protocol and the reducer.
- **Pairing, keys, Face ID.** The pair screen is all there, but its button
  stays off ("Pairing arrives after the security review") until the
  pairing and TLS code passes the review. The device key in the Keychain,
  Face ID before allow answers, and QR scanning come with it.
- **Dictation.** The mic buttons say plainly that dictation is not available
  yet. It will be on-device only, and its text lands in the composer for
  you to check; nothing is sent by itself.

The pull request stays a draft until the app talks to a real `axio serve`.
