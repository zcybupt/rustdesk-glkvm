mod capture;
mod hid;
mod keymap;
mod session;
mod transport;

#[allow(dead_code, clippy::enum_variant_names, clippy::doc_lazy_continuation)]
mod pb {
    include!(concat!(env!("OUT_DIR"), "/hbb.rs"));
}

use anyhow::{Context, Result, bail};
use std::{
    env,
    io::ErrorKind,
    net::{IpAddr, Ipv4Addr, TcpListener},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

fn main() -> Result<()> {
    let mut listen = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let mut port = 21118;
    let mut password: Option<PathBuf> = None;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--listen" => listen = args.next().context("missing listen IP")?.parse()?,
            "--port" => port = args.next().context("missing port")?.parse()?,
            "--password-file" => {
                password = Some(args.next().context("missing password path")?.into())
            }
            "-h" | "--help" => {
                println!("rustdesk-glkvm [--listen IP] [--port PORT] --password-file PATH");
                return Ok(());
            }
            _ => bail!("unknown argument: {arg}"),
        }
    }
    let host = Arc::new(session::Host::new(
        &password.context("--password-file is required")?,
    )?);
    let stop = Arc::new(AtomicBool::new(false));
    for sig in [libc::SIGTERM, libc::SIGINT] {
        signal_hook::flag::register(sig, stop.clone())?;
    }
    let server = TcpListener::bind((listen, port))?;
    server.set_nonblocking(true)?;
    eprintln!("listening on {}", server.local_addr()?);
    let mut clients: Vec<JoinHandle<()>> = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        clients.retain(|t| !t.is_finished());
        match server.accept() {
            Ok((s, _)) if clients.len() < 8 => {
                let (host, stop) = (host.clone(), stop.clone());
                clients.push(thread::Builder::new().spawn(move || {
                    let result =
                        transport::Connection::new(s).and_then(|conn| host.serve(conn, &stop));
                    if let Err(e) = result {
                        eprintln!("connection ended: {e:#}");
                    }
                })?);
            }
            Ok(_) => (),
            Err(e) if e.kind() == ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(50)),
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        }
    }
    drop(server);
    for task in clients {
        let _ = task.join();
    }
    Ok(())
}
