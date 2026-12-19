use std::{
    io::{self, PipeReader, PipeWriter, Read, Write},
    sync::mpsc::{Receiver, SyncSender, sync_channel},
    thread,
};

pub(super) struct Pipes {
    pub input: SyncSender<Vec<u8>>,
    pub output: Receiver<Vec<u8>>,
}

enum Startup {
    Identify,
    Prompt,
}

#[derive(Default)]
struct Probe {
    requested: bool,
}

impl vt100::Callbacks for Probe {
    fn unhandled_csi(
        &mut self,
        _: &mut vt100::Screen,
        prefix: Option<u8>,
        _: Option<u8>,
        params: &[&[u16]],
        command: char,
    ) {
        if prefix.is_none() && command == 'c' && matches!(params, [] | [[0]]) {
            self.requested = true;
        }
    }
}

pub(super) fn connect(mut reader: PipeReader, mut write: PipeWriter) -> io::Result<Pipes> {
    let (tx, output) = sync_channel(16);
    let (startup, events) = sync_channel(2);
    thread::Builder::new()
        .name("terminal-output".into())
        .spawn(move || {
            // ConPTY can ask for terminal attributes before the UI starts
            // pumping. Parse only through cmd's first $P$G prompt here.
            let mut probe = Some(vt100::Parser::new_with_callbacks(
                vt100::Parser::DEFAULT_ROWS,
                vt100::Parser::DEFAULT_COLS,
                0,
                Probe::default(),
            ));
            let mut answered = false;
            let mut bytes = [0; 8192];
            while let Ok(n) = reader.read(&mut bytes) {
                if n == 0 {
                    break;
                }
                if let Some(parser) = &mut probe {
                    parser.process(&bytes[..n]);
                    if parser.callbacks().requested && !answered {
                        let _ = startup.send(Startup::Identify);
                        answered = true;
                    }
                    if parser.screen().contents().contains('>') {
                        let _ = startup.send(Startup::Prompt);
                        probe = None;
                    }
                }
                if tx.send(bytes[..n].to_vec()).is_err() {
                    break;
                }
            }
        })?;
    let (input, rx) = sync_channel::<Vec<u8>>(16);
    thread::Builder::new()
        .name("terminal-input".into())
        .spawn(move || {
            // Keep early keystrokes in the bounded queue until the console
            // has finished negotiating. An aborted startup discards them.
            loop {
                match events.recv() {
                    Ok(Startup::Identify) => {
                        if write.write_all(b"\x1b[?61;22c").is_err() {
                            return;
                        }
                    }
                    Ok(Startup::Prompt) => break,
                    Err(_) => return,
                }
            }
            while let Ok(data) = rx.recv() {
                if write.write_all(&data).is_err() {
                    break;
                }
            }
        })?;
    Ok(Pipes { input, output })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn exchange(chunks: &[&[u8]]) -> Vec<u8> {
        let (reader, mut console) = io::pipe().unwrap();
        let (mut input, writer) = io::pipe().unwrap();
        let pipes = connect(reader, writer).unwrap();
        pipes.input.send(b"type README.md\r".to_vec()).unwrap();
        for chunk in chunks {
            console.write_all(chunk).unwrap();
            let out = pipes.output.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(out, *chunk);
        }
        drop(console);
        drop(pipes.input);
        let mut delivered = Vec::new();
        input.read_to_end(&mut delivered).unwrap();
        delivered
    }

    #[test]
    fn answer_startup_probe_before_forwarding_the_first_command() {
        assert_eq!(
            exchange(&[
                b"\x1b[",
                b"c\x1b[?1004h\x1b[?9001h",
                b"C:\\work>",
                b"\x1b[c"
            ]),
            b"\x1b[?61;22ctype README.md\r"
        );
        assert_eq!(exchange(&[b"C:\\work>"]), b"type README.md\r");
    }

    #[test]
    fn closing_before_a_prompt_does_not_deliver_queued_input() {
        assert!(exchange(&[b"\x1b[?9001h", b"Microsoft Windows\r\n"]).is_empty());
        assert_eq!(
            exchange(&[b"\x1b[0c\x1b[c", b"\x1b]0;title >\x07\x1b[>c"]),
            b"\x1b[?61;22c"
        );
    }
}
