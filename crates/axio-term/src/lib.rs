//! Axio's inline terminal renderer.
//!
//! A host translates its events into a [`Transcript`]: the user's
//! prompt, assistant text as it streams, activity rows and tool results.
//! [`Inline`] draws that transcript in the terminal's normal screen, and
//! renders assistant text as Markdown as it streams.
//! Finished lines go into scrollback once, in order, and only a live
//! region at the bottom is redrawn, by changed cells. Text from models and
//! tools is made terminal-safe when it enters the transcript.
//!
//! [`Terminal`] puts the terminal into raw mode with bracketed paste, and
//! enables enhanced keys only when the terminal confirms it. It restores
//! every mode on exit, error, panic and termination signals. [`Decoder`]
//! turns the bytes the terminal sends into key, paste and reply events.
//! [`Editor`] holds the multi-line prompt and draws it as rows for the
//! footer, and [`Control`] decides what Ctrl+C, Esc, Ctrl+D and Enter mean
//! in each state. The host owns the loop: it reads input, feeds events to
//! [`Control`], acts on the [`Command`]s that come out and places the
//! editor's rows below the transcript with [`Inline::set_footer`].
//!
//! The package depends on no other Axio package.

mod appearance;
mod contrast;
pub use contrast::Contrast;
mod control;
mod editor;
mod inline;
mod input;
mod markdown;
mod sanitize;
mod style;
mod terminal;
mod text;
mod transcript;

pub use appearance::{Appearance, FooterLayout, Palette, Theme};
pub use control::{Command, Control, Work};
pub use editor::{Composer, Draft, Editor, View};
pub use inline::{Cursor, Drawn, Inline, Size};
pub use input::{Decoder, ESCAPE_TIMEOUT, Event, Key, KeyCode, Modifiers, PASTE_TIMEOUT, Reply};
pub use markdown::{code_block, code_blocks};
pub use sanitize::{Sanitizer, is_bidi_control, sanitize};
pub use style::{Capabilities, Colour, Colours, Style};
pub use terminal::Terminal;
pub use text::{Span, changed_words, cluster_width, match_ranges, split_at_width, width};
pub use transcript::{BlockId, Notice, Outcome, Transcript};
