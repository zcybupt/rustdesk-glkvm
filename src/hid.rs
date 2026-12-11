use crate::{
    keymap,
    pb::{ControlKey, KeyEvent, KeyboardMode, MouseEvent, key_event::Union},
    transport::ready,
};
use anyhow::{Result, ensure};
use std::{
    collections::BTreeSet,
    fs::{File, OpenOptions},
    io::Write,
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
};

pub struct Hid {
    keyboard: File,
    mouse: File,
    keys: BTreeSet<u8>,
    buttons: u8,
    x: u16,
    y: u16,
    keyboard_active: bool,
}

fn report(mut fd: &File, bytes: &[u8]) -> Result<()> {
    ensure!(
        ready(fd.as_raw_fd(), libc::POLLOUT, 250)?,
        "USB host is not accepting HID reports"
    );
    ensure!(fd.write(bytes)? == bytes.len(), "incomplete HID report");
    Ok(())
}

fn lookup<T: Copy>(table: &[(u32, T)], key: u32) -> Option<T> {
    table
        .binary_search_by_key(&key, |entry| entry.0)
        .ok()
        .map(|i| table[i].1)
}

impl Hid {
    pub fn open() -> Result<Self> {
        let mut flags = OpenOptions::new();
        flags.write(true).custom_flags(libc::O_NONBLOCK);
        Ok(Self {
            keyboard: flags.open("/dev/hidg0")?,
            mouse: flags.open("/dev/hidg1")?,
            keys: BTreeSet::new(),
            buttons: 0,
            x: 0,
            y: 0,
            keyboard_active: false,
        })
    }

    fn keyboard_report(&mut self, extra: Option<u8>, mods: u8) -> Result<()> {
        let mut buf = [0u8; 8];
        buf[0] = mods;
        let mut n = 0;
        for code in self
            .keys
            .iter()
            .copied()
            .chain(extra.filter(|k| !self.keys.contains(k)))
        {
            if (224..232).contains(&code) {
                buf[0] |= 1 << (code - 224);
            } else {
                if n < 6 {
                    buf[n + 2] = code;
                }
                n += 1;
            }
        }
        if n > 6 {
            buf[2..].fill(1)
        }
        report(&self.keyboard, &buf)?;
        self.keyboard_active = buf != [0; 8];
        Ok(())
    }

    fn symbol(&mut self, value: u32) -> Result<()> {
        if let Some((key, mods)) = lookup(keymap::SYMBOL, value) {
            self.keyboard_report(Some(key), mods)?;
            self.keyboard_report(None, 0)?;
        }
        Ok(())
    }

    pub fn key(&mut self, event: KeyEvent) -> Result<()> {
        let mode = event.mode();
        let code = match event.union {
            Some(Union::Chr(code))
                if matches!(mode, KeyboardMode::Map | KeyboardMode::Translate) =>
            {
                code.checked_sub(8).and_then(|k| lookup(keymap::EVDEV, k))
            }
            Some(Union::ControlKey(key)) => ControlKey::try_from(key)
                .ok()
                .and_then(|k| keymap::control(k.as_str_name())),
            Some(Union::Chr(c)) if event.down || event.press => return self.symbol(c),
            Some(Union::Unicode(c)) => return self.symbol(c),
            Some(Union::Seq(s)) => {
                ensure!(s.len() <= 4096, "keyboard text event too long");
                for c in s.chars() {
                    self.symbol(c as u32)?;
                }
                return Ok(());
            }
            _ => None,
        };
        if let Some(code) = code {
            if event.press {
                self.keyboard_report(Some(code), 0)?;
            } else if event.down {
                self.keys.insert(code);
            } else {
                self.keys.remove(&code);
            }
            self.keyboard_report(None, 0)?;
        }
        Ok(())
    }

    fn mouse_report(&self, wheel: i8, pan: i8) -> Result<()> {
        let [xl, xh] = self.x.to_le_bytes();
        let [yl, yh] = self.y.to_le_bytes();
        report(
            &self.mouse,
            &[self.buttons, xl, xh, yl, yh, wheel as u8, pan as u8],
        )
    }

    pub fn mouse(&mut self, event: MouseEvent, size: (i32, i32)) -> Result<()> {
        let kind = event.mask & 7;
        let button = ((event.mask >> 3) & 31) as u8;
        match kind {
            0 | 5 => {
                let axis = |pixel, extent: i32, previous| {
                    let value = (pixel as f64) * 32767.0 / f64::from((extent - 1).max(1));
                    (value + if kind == 5 { previous as f64 } else { 0.0 })
                        .round()
                        .clamp(0., 32767.) as u16
                };
                self.x = axis(event.x, size.0, self.x);
                self.y = axis(event.y, size.1, self.y);
            }
            1 => self.buttons |= button,
            2 => self.buttons &= !button,
            3 | 4 => {
                return self.mouse_report(
                    event.y.clamp(-127, 127) as i8,
                    -event.x.clamp(-127, 127) as i8,
                );
            }
            _ => return Ok(()),
        }
        self.mouse_report(0, 0)
    }
}

impl Drop for Hid {
    fn drop(&mut self) {
        if self.keyboard_active {
            let _ = report(&self.keyboard, &[0; 8]);
        }
        if self.buttons != 0 {
            self.buttons = 0;
            let _ = self.mouse_report(0, 0);
        }
    }
}
