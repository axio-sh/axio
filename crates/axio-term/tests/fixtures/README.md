# Replay fixtures

Each `.stream` file is a synthetic recording of transcript events.
[`replay.rs`](../replay.rs) plays it through the renderer, feeds every
byte the renderer writes into the `vt100` terminal emulator and compares
the screens and scrollback with the `.golden` file of the same name.

Every fixture also runs with synchronized output, which must not change
any screen. Unless it resizes or uses plain mode, it runs through a
writer that accepts 7 bytes per frame, which must reach the same final
screen and scrollback. Each run fails if the renderer writes anything but
text, carriage returns, line feeds and its own small set of sequences,
or if the emulator sees a title, clipboard, bell or other request.

## Format

One command per line. `#` starts a comment. Strings are in double quotes
and take `\n`, `\r`, `\t`, `\a`, `\e` (ESC), `\\`, `\"` and `\u{…}`.
The renderer draws a frame after every command that changes the
transcript, and after every piece of `chunks` and `lines`.

| Command | Effect |
| --- | --- |
| `size COLS ROWS` | The terminal's starting size; 80 by 24 if absent |
| `caps plain no-colour` | Plain mode, no colour, or both |
| `shell "TEXT"` | Output from before the renderer started |
| `shell-lines FROM TO "TEXT"` | `shell` once for each number, with `{n}` replaced |
| `prompt ID "TEXT"` | Adds the user's prompt |
| `text ID` | Starts assistant text |
| `activity ID "TEXT"` | Starts an activity row |
| `output ID "TEXT"` | Starts a tool result |
| `notice ID info\|failure "TEXT"` | Adds a notice |
| `append ID "TEXT"` | Appends text or tool output |
| `chunks ID BYTES "TEXT"` | Appends in pieces of about BYTES bytes |
| `lines ID FROM TO "TEXT" [BYTES]` | Appends `TEXT` once for each number, with `{n}` replaced, one piece per number or in BYTES-byte pieces |
| `title ID "TEXT"` | Replaces an activity's sentence |
| `finish ID`, `fail ID` | Ends a block |
| `resize COLS ROWS` | Resizes the emulator, then tells the renderer |
| `footer "TEXT"…` | Sets the host's rows below the transcript; none clears them |
| `snapshot` | Records the screen at this point in the golden file |

A golden file holds each snapshot's screen and cursor, then the final
scrollback, screen and cursor. Rows start with `|` and lose trailing
spaces.

The emulator measures each code point on its own and truncates rows
when the window narrows, where most terminals reflow them. Fixtures
therefore keep lines narrower than any later width, and ZWJ sequences
appear only in committed rows with room to spare, since the emulator
counts them wider than the renderer does. The renderer's own widths
for them are covered by unit tests.

## Updating a golden file

Golden files change only by hand. When a replay differs, the test prints
the first differing line and the full replay. Review it, then rewrite
the golden files and review the diff before committing:

```sh
AXIO_UPDATE_GOLDEN=1 cargo test --locked -p axio-term --test replay
git diff crates/axio-term/tests/fixtures
```

A missing golden file fails the test. The update refuses to run when the
`CI` variable is set, so CI only ever compares.

## Key tapes

Each `keys/*.tape` file is a synthetic recording of the bytes a terminal
sends as keys, pastes and replies. [`keys.rs`](../keys.rs) decodes each
tape whole, split in two at every byte and one byte at a time, and every
way must give the same events. A tape needs a test of the same name.

`#` starts a comment. `input "BYTES"` adds bytes; strings take `\e`,
`\a`, `\r`, `\n`, `\t`, `\\`, `\"` and `\xNN` for any byte. Each indented
line after it is one expected event:

| Line | Event |
| --- | --- |
| `a`, `Ctrl+Shift+Enter`, `Space`, `F5` | A key press, as `Key` displays it |
| `paste "TEXT"` | A bracketed paste, with Rust string escapes |
| `keyboard FLAGS` | The terminal's keyboard protocol flags |
| `attributes` | The primary device attributes reply |
| `mode MODE STATE` | A mode report |
| `resize COLSxROWS` | An in-band resize report |

A `timeout` line ends the bytes so far: they must leave the decoder
waiting, and the indented lines after it are what the escape timeout
produces.
