use crate::stdio::Destination;
use std::io;
use std::os::windows::io::{AsRawHandle, RawHandle};
use windows_sys::Win32::Foundation::{ERROR_OPERATION_ABORTED, GetLastError, SetLastError};
use windows_sys::Win32::System::Console::{
    CONSOLE_READCONSOLE_CONTROL, GetConsoleMode, ReadConsoleW, WriteConsoleW,
};

pub(super) fn console(handle: RawHandle) -> bool {
    let mut mode = 0;
    unsafe { GetConsoleMode(handle, &mut mode) != 0 }
}

#[derive(Default)]
pub(in crate::stdio) struct Reader {
    high: Option<u16>,
}

impl Reader {
    pub(in crate::stdio) fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let handle = io::stdin().as_raw_handle();
        if !console(handle) {
            return super::read(bytes);
        }
        // Preserve the console's line editing and Ctrl+Z convention. Return to
        // the stop check on every aborted call, including success with no data.
        const SUB: u16 = 26;
        let control = CONSOLE_READCONSOLE_CONTROL {
            nLength: size_of::<CONSOLE_READCONSOLE_CONTROL>() as u32,
            dwCtrlWakeupMask: 1 << SUB,
            ..Default::default()
        };
        let mut units = [0u16; 1024];
        let limit = units.len().min(bytes.len() / 3);
        if limit < 2 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut count = 0;
        let start = usize::from(self.high.is_some());
        #[cfg(test)]
        crate::interrupt::enter(crate::interrupt::Phase::Console);
        unsafe {
            SetLastError(0);
            if ReadConsoleW(
                handle,
                units.as_mut_ptr().cast(),
                (limit - start) as u32,
                &mut count,
                &control,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            if count == 0 && GetLastError() == ERROR_OPERATION_ABORTED {
                return Err(io::ErrorKind::Interrupted.into());
            }
        }
        let input = &units[..count as usize];
        let text = input.strip_suffix(&[SUB]).unwrap_or(input);
        self.decode(text, bytes)
    }

    fn decode(&mut self, input: &[u16], bytes: &mut [u8]) -> io::Result<usize> {
        let previous = self.high.take();
        let body = match input {
            [body @ .., high @ 0xd800..=0xdbff] => {
                self.high = Some(*high);
                body
            }
            _ => input,
        };
        let mut size = 0;
        let units = previous.into_iter().chain(body.iter().copied());
        for decoded in char::decode_utf16(units) {
            let ch = decoded.map_err(|_| io::ErrorKind::InvalidData)?;
            size += ch.encode_utf8(&mut bytes[size..]).len();
        }
        if size == 0 && self.high.is_some() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        Ok(size)
    }
}

pub(super) fn write(
    destination: &Destination<'_>,
    handle: RawHandle,
    bytes: &[u8],
) -> io::Result<usize> {
    write_with(bytes, |units| {
        destination.admit(|| write_units(handle, units))
    })
}

fn write_with(
    bytes: &[u8],
    mut send: impl FnMut(&[u16]) -> io::Result<usize>,
) -> io::Result<usize> {
    let text = str::from_utf8(bytes).map_err(|_| io::ErrorKind::InvalidData)?;
    let units: Vec<_> = text.encode_utf16().collect();
    // A partial UTF-16 write may have no corresponding UTF-8 boundary.
    // Keep the offset in units so even an interrupted retry cannot replay it.
    let mut pending = units.as_slice();
    while !pending.is_empty() {
        match send(pending) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => pending = pending.get(n..).ok_or(io::ErrorKind::InvalidData)?,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(bytes.len())
}

fn write_units(handle: RawHandle, units: &[u16]) -> io::Result<usize> {
    let mut count = 0;
    let ok = unsafe {
        WriteConsoleW(
            handle,
            units.as_ptr(),
            u32::try_from(units.len()).map_err(|_| io::ErrorKind::InvalidInput)?,
            &mut count,
            std::ptr::null(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(count as usize)
}

#[test]
fn short_console_write_finishes_split_surrogate_without_replay() {
    let mut remaining = "🚀X".as_bytes();
    let mut delivered = Vec::new();
    while !remaining.is_empty() {
        let written = write_with(remaining, |units| {
            let count = if delivered.is_empty() { 1 } else { units.len() };
            delivered.extend_from_slice(&units[..count]);
            Ok(count)
        })
        .unwrap();
        assert!(written > 0);
        remaining = &remaining[written..];
    }
    assert_eq!(delivered, [0xd83d, 0xde80, 0x58]);
}

#[test]
fn split_surrogate_never_becomes_eof() {
    let mut reader = Reader::default();
    let mut buf = [0; 8];
    let error = reader.decode(&[0xd83d], &mut buf).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    let n = reader.decode(&[0xde80, 10], &mut buf).unwrap();
    assert_eq!(&buf[..n], "🚀\n".as_bytes());
    assert!(reader.decode(&[0xdc00], &mut buf).is_err());
}

#[cfg(test)]
mod tests;
