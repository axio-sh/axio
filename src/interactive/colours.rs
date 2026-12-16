//! Keep palette queries separate from the initial keyboard negotiation.
//! Input and painting continue while the terminal answers either batch.
use std::io::{self, Write};

use axio_runtime::shell::ColourScheme;
use axio_term::{Colours, Contrast, Inline, Reply};

#[derive(Default)]
enum State {
    #[default]
    Keyboard,
    Reading([Option<[u8; 3]>; 12]),
    Idle,
}

#[derive(Default)]
pub(super) struct Probe {
    state: State,
    pending: Option<bool>,
    pub(super) scheme: ColourScheme,
}

impl Probe {
    pub(super) fn reenter(&mut self) {
        self.state = State::Keyboard;
        self.pending = None;
    }

    pub(super) fn resume(&mut self, inline: &Inline) -> io::Result<()> {
        self.pending = None;
        if inline.capabilities().colours != Colours::None {
            self.query(true)?;
        }
        Ok(())
    }

    fn query(&mut self, enable: bool) -> io::Result<()> {
        self.state = State::Reading([None; 12]);
        let mut out = io::stdout().lock();
        if enable {
            out.write_all(b"\x1b[?2031h")?;
        }
        out.write_all(b"\x1b]10;?\x1b\\\x1b]11;?\x1b\\")?;
        for slot in 1..=6 {
            write!(out, "\x1b]4;{slot};?\x1b\\")?;
        }
        out.write_all(b"\x1b[c")?;
        out.flush()
    }

    pub(super) fn reply(&mut self, reply: Reply, inline: &mut Inline) -> io::Result<()> {
        let mut caps = inline.capabilities();
        if caps.colours == Colours::None {
            return Ok(());
        }
        match (&mut self.state, reply) {
            (State::Keyboard, Reply::DeviceAttributes) => self.query(true)?,
            (State::Reading(entries), Reply::Colour { slot, rgb }) => {
                entries[slot as usize] = Some(rgb);
            }
            (State::Reading(entries), Reply::DeviceAttributes) => {
                if let Some(light) = self.pending.take() {
                    return self.changed(light, inline);
                }
                if let Some(bg) = entries[11] {
                    self.scheme.set_light(Contrast::light(bg));
                    caps.contrast = Contrast::new(
                        caps.colours,
                        bg,
                        entries[10],
                        std::array::from_fn(|i| entries[i + 1]),
                    );
                    inline.set_capabilities(caps);
                }
                self.state = State::Idle;
            }
            (State::Idle, Reply::Scheme { light }) => self.changed(light, inline)?,
            (State::Reading(_), Reply::Scheme { light }) => self.pending = Some(light),
            _ => {}
        }
        Ok(())
    }

    fn changed(&mut self, light: bool, inline: &mut Inline) -> io::Result<()> {
        // Use the notification even if the terminal omits OSC replies.
        self.scheme.set_light(light);
        let mut caps = inline.capabilities();
        let bg = if light { [255; 3] } else { [0; 3] };
        caps.contrast = Contrast::new(caps.colours, bg, None, [None; 6]);
        inline.set_capabilities(caps);
        self.query(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axio_term::{Capabilities, Size};

    #[test]
    fn only_a_fenced_batch_updates_contrast() {
        let mut inline = Inline::new(Size { cols: 80, rows: 24 }, Capabilities::default());
        let mut probe = Probe {
            state: State::Reading([None; 12]),
            ..Default::default()
        };
        let initial = inline.capabilities();
        for (slot, rgb) in [(11, [255; 3]), (6, [255; 3])] {
            probe
                .reply(Reply::Colour { slot, rgb }, &mut inline)
                .unwrap();
            assert_eq!(inline.capabilities(), initial);
        }
        probe.reply(Reply::DeviceAttributes, &mut inline).unwrap();
        let updated = inline.capabilities();
        assert_ne!(updated, initial);
        probe
            .reply(
                Reply::Colour {
                    slot: 11,
                    rgb: [0; 3],
                },
                &mut inline,
            )
            .unwrap();
        probe.reply(Reply::DeviceAttributes, &mut inline).unwrap();
        assert_eq!(inline.capabilities(), updated);
    }
}
