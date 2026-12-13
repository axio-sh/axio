//! Axio's inline terminal renderer.
//!
//! A host translates its events into a [`Transcript`]: the user's
//! prompt, assistant text as it streams, activity rows and tool results.
//! [`Inline`] draws that transcript in the terminal's normal screen.
//! Finished lines go into scrollback once, in order, and only a live
//! region at the bottom is redrawn, by changed cells. Text from models and
//! tools is made terminal-safe when it enters the transcript.
//!
//! The package depends on no other Axio package. It reads no input and
//! changes no terminal mode beyond those a frame sets and resets itself:
//! raw mode, key decoding, the prompt editor and restoring the terminal
//! belong to the host, which places its own rows below the transcript
//! with [`Inline::set_footer`].

mod inline;
mod sanitize;
mod style;
mod text;
mod transcript;

pub use inline::{Drawn, Inline, Size};
pub use sanitize::{Sanitizer, sanitize};
pub use style::{Capabilities, Colour, Colours, Style};
pub use text::{Span, cluster_width, width};
pub use transcript::{BlockId, Notice, Outcome, Transcript};
