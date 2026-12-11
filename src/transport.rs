use crate::pb::{Message, message::Union};
use anyhow::{Result, ensure};
use prost::Message as _;
use std::{
    io::{self, Read, Write},
    net::TcpStream,
    os::fd::{AsRawFd, RawFd},
    time::Duration,
};

pub fn ready(fd: RawFd, events: i16, ms: i32) -> io::Result<bool> {
    let mut p = libc::pollfd {
        fd,
        events,
        revents: 0,
    };
    // poll only borrows this descriptor and array for the duration of the call.
    let n = unsafe { libc::poll(&mut p, 1, ms) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(n != 0)
}

pub struct Connection {
    stream: TcpStream,
    pending: Vec<u8>,
}

impl Connection {
    pub fn new(stream: TcpStream) -> Result<Self> {
        stream.set_nodelay(true)?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        Ok(Self {
            stream,
            pending: Vec::new(),
        })
    }

    fn parse(&mut self) -> Result<Option<Message>> {
        let Some(first) = self.pending.first() else {
            return Ok(None);
        };
        let width = (first & 3) as usize + 1;
        if self.pending.len() < width {
            return Ok(None);
        }
        let mut header = [0u8; 4];
        header[..width].copy_from_slice(&self.pending[..width]);
        let len = (u32::from_le_bytes(header) >> 2) as usize;
        ensure!(len <= 256 * 1024, "control message too large");
        if self.pending.len() < width + len {
            return Ok(None);
        }
        let msg = Message::decode(&self.pending[width..width + len])?;
        self.pending.drain(..width + len);
        Ok(Some(msg))
    }

    pub fn receive(&mut self, wait_ms: i32) -> Result<Option<Message>> {
        if let Some(msg) = self.parse()? {
            return Ok(Some(msg));
        }
        if !ready(self.stream.as_raw_fd(), libc::POLLIN, wait_ms)? {
            return Ok(None);
        }
        let mut chunk = [0; 8192];
        let n = self.stream.read(&mut chunk)?;
        ensure!(n != 0, "controller disconnected");
        self.pending.extend_from_slice(&chunk[..n]);
        self.parse()
    }

    pub fn send(&mut self, body: Union) -> Result<()> {
        let msg = Message { union: Some(body) };
        let len = msg.encoded_len();
        ensure!(len < 1 << 30, "outgoing frame too large");
        let width = match len {
            0..=63 => 1,
            64..=16383 => 2,
            16384..=4194303 => 3,
            _ => 4,
        };
        let header = ((len as u32) << 2) | (width as u32 - 1);
        let mut packet = Vec::with_capacity(width + len);
        packet.extend_from_slice(&header.to_le_bytes()[..width]);
        msg.encode(&mut packet)?;
        self.stream.write_all(&packet)?;
        Ok(())
    }
}
