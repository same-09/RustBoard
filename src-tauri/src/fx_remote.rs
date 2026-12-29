//! Optional: run the mic effect on your own server (see `server/`). Off by default.
//! Until the server answers, the app keeps using the effect on this PC.

use std::collections::VecDeque;
use std::io::ErrorKind;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

type Block = (u32, Vec<f32>);

#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub url: String,
    pub key: String,
}

pub struct Remote {
    tx: SyncSender<Block>,
    out: Arc<Mutex<VecDeque<f32>>>,
    ok: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

impl Remote {
    pub fn start(server: Server, rate: u32) -> Remote {
        let (tx, rx) = mpsc::sync_channel::<Block>(16);
        let out = Arc::new(Mutex::new(VecDeque::new()));
        let ok = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let (o, k, s) = (Arc::clone(&out), Arc::clone(&ok), Arc::clone(&stop));
        std::thread::spawn(move || {
            while !s.load(Ordering::Relaxed) {
                if let Err(e) = session(&server, rate, &rx, &o, &k, &s) {
                    eprintln!("fx server: {e}");
                }
                k.store(false, Ordering::Relaxed);
                std::thread::sleep(Duration::from_secs(3));
            }
        });
        Remote { tx, out, ok, stop }
    }

    pub fn ready(&self) -> bool {
        self.ok.load(Ordering::Relaxed)
    }

    pub fn send(&self, fx: u32, block: Vec<f32>) {
        let _ = self.tx.try_send((fx, block));
    }

    pub fn take_output(&self, into: &mut Vec<f32>) {
        if let Ok(mut q) = self.out.try_lock() {
            into.extend(q.drain(..));
        }
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn set_timeout(ws: &WebSocket<MaybeTlsStream<TcpStream>>, t: Duration) -> std::io::Result<()> {
    match ws.get_ref() {
        MaybeTlsStream::Plain(s) => s.set_read_timeout(Some(t)),
        MaybeTlsStream::NativeTls(s) => s.get_ref().set_read_timeout(Some(t)),
        _ => Ok(()),
    }
}

fn session(
    server: &Server,
    rate: u32,
    rx: &Receiver<Block>,
    out: &Mutex<VecDeque<f32>>,
    ok: &AtomicBool,
    stop: &AtomicBool,
) -> Result<(), String> {
    let err = |e: tungstenite::Error| e.to_string();
    let (mut ws, _) = tungstenite::connect(server.url.as_str()).map_err(err)?;
    set_timeout(&ws, Duration::from_secs(10)).map_err(|e| e.to_string())?;
    let hello = serde_json::json!({ "key": server.key, "rate": rate }).to_string();
    ws.send(Message::Text(hello)).map_err(err)?;
    if ws.read().map_err(err)?.to_text().map_err(err)? != "ok" {
        return Err("The server refused the key.".into());
    }
    set_timeout(&ws, Duration::from_millis(5)).map_err(|e| e.to_string())?;
    while rx.try_recv().is_ok() {} // drop audio from before we were connected
    ok.store(true, Ordering::Relaxed);

    while !stop.load(Ordering::Relaxed) {
        loop {
            match rx.try_recv() {
                Ok((fx, block)) => {
                    let mut data = fx.to_le_bytes().to_vec();
                    data.extend(block.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()));
                    ws.send(Message::Binary(data)).map_err(err)?;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        }
        match ws.read() {
            Ok(Message::Binary(data)) => {
                if let Ok(mut q) = out.lock() {
                    q.extend(data.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32767.0));
                    while q.len() > rate as usize {
                        q.pop_front();
                    }
                }
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}
