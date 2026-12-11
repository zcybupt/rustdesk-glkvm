use crate::{
    capture::{Capture, Frame},
    hid::Hid,
    pb::{self, message::Union as Msg, misc::Union as Misc},
    transport::Connection,
};
use anyhow::{Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::Read,
    os::unix::fs::MetadataExt,
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use subtle::ConstantTimeEq;

pub struct Host {
    salt: String,
    verifier: [u8; 32],
    hostname: String,
    desktop: Mutex<()>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Host {
    pub fn new(password_file: &Path) -> Result<Self> {
        let file = File::open(password_file)?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.mode() & 0o077 == 0 && meta.len() <= 258,
            "password file must be a private regular file (chmod 600)"
        );
        let mut password = Vec::new();
        file.take(259).read_to_end(&mut password)?;
        while matches!(password.last(), Some(b'\r' | b'\n')) {
            password.pop();
        }
        ensure!(
            (8..=256).contains(&password.len()),
            "password must contain 8 to 256 bytes"
        );
        let hostname = fs::read_to_string("/proc/sys/kernel/hostname")?
            .trim()
            .to_owned();
        let identity =
            fs::read_to_string("/sys/class/net/wlan0/address").unwrap_or_else(|_| hostname.clone());
        let digest = Sha256::new()
            .chain_update(b"rustdesk-glkvm/")
            .chain_update(identity.trim())
            .finalize();
        let salt = hex(&digest[..8]);
        let verifier = Sha256::new()
            .chain_update(&password)
            .chain_update(&salt)
            .finalize()
            .into();
        Ok(Self {
            salt,
            verifier,
            hostname,
            desktop: Mutex::new(()),
        })
    }

    fn authenticate(&self, conn: &mut Connection, stop: &AtomicBool) -> Result<bool> {
        let mut nonce = [0; 16];
        File::open("/dev/urandom")?.read_exact(&mut nonce)?;
        let challenge = hex(&nonce);
        let expected = Sha256::new()
            .chain_update(self.verifier)
            .chain_update(&challenge)
            .finalize();
        conn.send(Msg::Hash(pb::Hash {
            salt: self.salt.clone(),
            challenge,
        }))?;
        let deadline = Instant::now() + Duration::from_secs(120);
        let mut failures = 0;
        while Instant::now() < deadline && !stop.load(Ordering::Relaxed) && failures < 3 {
            let Some(Msg::LoginRequest(req)) = conn.receive(200)?.and_then(|m| m.union) else {
                continue;
            };
            let err = if req.union.is_some() {
                "Only remote desktop sessions are supported"
            } else if req.password.is_empty() {
                "Empty Password"
            } else if !bool::from(expected.as_slice().ct_eq(&req.password)) {
                failures += 1;
                thread::sleep(Duration::from_secs(failures));
                "Wrong Password"
            } else if req
                .option
                .and_then(|o| o.supported_decoding)
                .is_some_and(|d| d.ability_h264 == 0)
            {
                send_error(conn, "Enable H.264 decoding in RustDesk")?;
                return Ok(false);
            } else {
                return Ok(true);
            };
            send_error(conn, err)?;
        }
        Ok(false)
    }

    pub fn serve(&self, mut conn: Connection, stop: &AtomicBool) -> Result<()> {
        if !self.authenticate(&mut conn, stop)? {
            return Ok(());
        }
        let Ok(_active) = self.desktop.try_lock() else {
            return send_error(&mut conn, "GLKVM is busy");
        };
        let prepared = (|| -> Result<_> {
            let mut capture = Capture::open()?;
            let start = Instant::now();
            loop {
                if let Some(first) = capture.read(true)? {
                    return Ok((capture, first, Hid::open()?));
                }
                ensure!(
                    !stop.load(Ordering::Relaxed) && start.elapsed().as_secs() < 15,
                    "timed out waiting for HDMI keyframe"
                );
                thread::sleep(Duration::from_millis(5));
            }
        })();
        let (capture, first, hid) = match prepared {
            Ok(values) => values,
            Err(e) => {
                send_error(&mut conn, &e.to_string())?;
                return Err(e);
            }
        };
        let display = pb::DisplayInfo {
            name: "HDMI".into(),
            width: first.size.0,
            height: first.size.1,
            online: true,
            scale: 1.,
            ..Default::default()
        };
        let peer = pb::PeerInfo {
            username: "GLKVM".into(),
            hostname: self.hostname.clone(),
            platform: "Linux".into(),
            version: "1.5.5".into(),
            displays: vec![display],
            encoding: Some(pb::SupportedEncoding {
                h264: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        conn.send(Msg::LoginResponse(pb::LoginResponse {
            union: Some(pb::login_response::Union::PeerInfo(peer)),
            ..Default::default()
        }))?;
        use pb::permission_info::Permission::*;
        for p in [Keyboard, Clipboard, Audio, File, Restart, BlockInput] {
            misc(
                &mut conn,
                Misc::PermissionInfo(pb::PermissionInfo {
                    permission: p as i32,
                    enabled: p == Keyboard,
                }),
            )?;
        }
        eprintln!("HDMI session opened at {}x{}", first.size.0, first.size.1);
        stream(conn, capture, first, hid, stop)
    }
}

fn send_error(conn: &mut Connection, error: &str) -> Result<()> {
    conn.send(Msg::LoginResponse(pb::LoginResponse {
        union: Some(pb::login_response::Union::Error(error.into())),
        ..Default::default()
    }))
}

fn misc(conn: &mut Connection, body: Misc) -> Result<()> {
    conn.send(Msg::Misc(pb::Misc { union: Some(body) }))
}

fn video(conn: &mut Connection, frame: Frame, pts: i64) -> Result<()> {
    let frames = vec![pb::EncodedVideoFrame {
        data: frame.data,
        key: frame.key,
        pts,
    }];
    conn.send(Msg::VideoFrame(pb::VideoFrame {
        display: 0,
        union: Some(pb::video_frame::Union::H264s(pb::EncodedVideoFrames {
            frames,
        })),
    }))
}

fn stream(
    mut conn: Connection,
    mut capture: Capture,
    first: Frame,
    mut hid: Hid,
    stop: &AtomicBool,
) -> Result<()> {
    let start = Instant::now();
    let mut size = first.size;
    video(&mut conn, first, 0)?;
    let mut want_key = false;
    let (mut last_input, mut last_frame, mut last_ping) = (start, start, start);
    while !stop.load(Ordering::Relaxed) {
        if let Some(msg) = conn.receive(5)? {
            last_input = Instant::now();
            match msg.union {
                Some(Msg::MouseEvent(event)) => hid.mouse(event, size)?,
                Some(Msg::KeyEvent(event)) => hid.key(event)?,
                Some(Msg::TestDelay(ping)) if ping.from_client => {
                    conn.send(Msg::TestDelay(ping))?
                }
                Some(Msg::Misc(m)) => match m.union {
                    Some(Misc::CloseReason(_)) => return Ok(()),
                    Some(Misc::RefreshVideo(_) | Misc::RefreshVideoDisplay(_)) => want_key = true,
                    _ => (),
                },
                _ => (),
            }
        }
        if let Some(frame) = capture.read(want_key)? {
            last_frame = Instant::now();
            if frame.size != size {
                size = frame.size;
                misc(
                    &mut conn,
                    Misc::SwitchDisplay(pb::SwitchDisplay {
                        width: size.0,
                        height: size.1,
                        ..Default::default()
                    }),
                )?;
                want_key = true;
            }
            if frame.key || !want_key {
                want_key = false;
                video(&mut conn, frame, start.elapsed().as_millis() as i64)?;
            }
        }
        if last_frame.elapsed().as_secs() >= 10 {
            bail!("HDMI stream stalled")
        }
        if last_input.elapsed().as_secs() >= 45 {
            bail!("controller stopped responding")
        }
        if last_ping.elapsed().as_secs() >= 5 {
            let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as i64;
            conn.send(Msg::TestDelay(pb::TestDelay {
                time,
                ..Default::default()
            }))?;
            last_ping = Instant::now();
        }
    }
    Ok(())
}
