//! GLKVM rmq1 uStreamer memsink ABI v8 (32-bit little-endian, 96-byte header).
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Seek, Write},
    os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const FLAG: &str = "/tmp/need_ustreamer";
const SINK: &str = "/dev/shm/kvmd::ustreamer::h264";
const HEADER: usize = 96;
const MAX_FRAME: usize = 3 * 1024 * 1024;

struct Demand {
    file: File,
    old: Option<Vec<u8>>,
    written: fs::Metadata,
}

impl Demand {
    fn acquire() -> Result<Option<Self>> {
        let mut options = OpenOptions::new();
        options
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        let (mut file, created) = match options.clone().create_new(true).mode(0o644).open(FLAG) {
            Ok(f) => (f, true),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => (options.open(FLAG)?, false),
            Err(e) => return Err(e.into()),
        };
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.len() <= 32,
            "invalid streamer demand flag"
        );
        let mut previous = Vec::new();
        file.read_to_end(&mut previous)?;
        match previous.trim_ascii() {
            b"1" => return Ok(None),
            b"0" | b"" => (),
            _ => bail!("unrecognized streamer demand flag"),
        }
        file.rewind()?;
        file.write_all(b"1\n")?;
        file.set_len(2)?;
        let written = file.metadata()?;
        Ok(Some(Self {
            file,
            old: (!created).then_some(previous),
            written,
        }))
    }
}

impl Drop for Demand {
    fn drop(&mut self) {
        let Ok(meta) = fs::symlink_metadata(FLAG) else {
            return;
        };
        let own = &self.written;
        if (meta.dev(), meta.ino(), meta.mtime(), meta.mtime_nsec())
            != (own.dev(), own.ino(), own.mtime(), own.mtime_nsec())
        {
            return;
        }
        if let Some(old) = &self.old {
            let _ = self
                .file
                .write_all_at(old, 0)
                .and_then(|_| self.file.set_len(old.len() as u64));
        } else {
            let _ = fs::remove_file(FLAG);
        }
    }
}

pub struct Frame {
    pub data: Vec<u8>,
    pub size: (i32, i32),
    pub key: bool,
}

pub struct Capture {
    _demand: Option<Demand>,
    file: Option<File>,
    identity: (u64, u64),
    check_path: Instant,
    last_id: Option<u64>,
}

impl Capture {
    pub fn open() -> Result<Self> {
        Ok(Self {
            _demand: Demand::acquire()?,
            file: None,
            identity: (0, 0),
            check_path: Instant::now(),
            last_id: None,
        })
    }

    pub fn read(&mut self, want_key: bool) -> Result<Option<Frame>> {
        // kvmd can recreate the shm object when the producer starts or restarts.
        if Instant::now() >= self.check_path {
            self.check_path = Instant::now() + Duration::from_millis(250);
            match fs::metadata(SINK) {
                Ok(m) if self.identity != (m.dev(), m.ino()) => {
                    let file = OpenOptions::new().read(true).write(true).open(SINK)?;
                    let m = file.metadata()?;
                    self.identity = (m.dev(), m.ino());
                    self.file = Some(file);
                    self.last_id = None;
                }
                Err(e) if e.kind() == ErrorKind::NotFound => {
                    self.file = None;
                    self.identity = (0, 0);
                }
                Err(e) => return Err(e.into()),
                _ => (),
            }
        }
        let Some(f) = &self.file else { return Ok(None) };
        match f.try_lock() {
            Ok(()) => (),
            Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
            Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
        }
        let result = Self::read_locked(f, &mut self.last_id, want_key);
        f.unlock()?;
        result
    }

    fn read_locked(f: &File, last: &mut Option<u64>, want_key: bool) -> Result<Option<Frame>> {
        let mut h = [0; HEADER];
        if f.metadata()?.len() < HEADER as u64 {
            return Ok(None);
        }
        f.read_exact_at(&mut h, 0)?;
        let u32_at = |i: usize| u32::from_le_bytes(h[i..i + 4].try_into().unwrap());
        let u64_at = |i: usize| u64::from_le_bytes(h[i..i + 8].try_into().unwrap());
        if u64_at(0) == 0 {
            return Ok(None);
        }
        ensure!(
            u64_at(0) == 0xcafebabecafebabe && u32_at(8) == 8,
            "unsupported uStreamer shared memory ABI"
        );
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs_f64();
        // This firmware records last_client_ts as wall-clock seconds.
        f.write_all_at(&now.to_le_bytes(), 32)?;
        let previous = last.replace(u64_at(16));
        let key = h[61] != 0;
        if want_key && !key {
            f.write_all_at(&[1], 40)?;
        }
        if previous.is_none() || previous == *last || (want_key && !key) {
            return Ok(None);
        }
        let len = u32_at(24) as usize;
        if len == 0 {
            return Ok(None);
        }
        ensure!(
            len <= MAX_FRAME && (HEADER + len) as u64 <= f.metadata()?.len(),
            "invalid frame size"
        );
        ensure!(
            &h[52..56] == b"H264",
            "select H.264 in the GLKVM video settings"
        );
        let size = (i32::try_from(u32_at(44))?, i32::try_from(u32_at(48))?);
        ensure!(size.0 > 0 && size.1 > 0, "invalid HDMI dimensions");
        let mut data = vec![0; len];
        f.read_exact_at(&mut data, HEADER as u64)
            .context("read HDMI frame")?;
        Ok(Some(Frame { data, size, key }))
    }
}
