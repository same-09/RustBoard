//! Rustboard voice effect server. Same effects as the app (src-tauri/src/fx.rs).
//! Protocol: text {"key":..,"rate":..} -> "ok"; then binary [u32 fx][i16 samples] -> [i16 samples].

#[path = "../../src-tauri/src/fx.rs"]
#[allow(dead_code)]
mod fx;

use std::net::{TcpListener, TcpStream};
use std::time::Duration;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::Message;

fn handle(stream: TcpStream, key: &str) -> Option<()> {
    stream.set_read_timeout(Some(Duration::from_secs(60))).ok()?;
    let mut conf = WebSocketConfig::default();
    conf.max_message_size = Some(256 * 1024);
    conf.max_frame_size = Some(256 * 1024);
    let mut ws = tungstenite::accept_with_config(stream, Some(conf)).ok()?;

    let hello: serde_json::Value = serde_json::from_str(ws.read().ok()?.to_text().ok()?).ok()?;
    if hello["key"].as_str() != Some(key) {
        let _ = ws.close(None);
        return None;
    }
    let rate = hello["rate"].as_u64()?.clamp(8000, 192_000) as u32;
    ws.send(Message::Text("ok".into())).ok()?;

    let mut now = 0u32;
    let mut chain = fx::build(0, rate);
    loop {
        let msg = ws.read().ok()?;
        let Message::Binary(data) = msg else { continue };
        if data.len() < 4 {
            continue;
        }
        let want = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
        if want != now {
            now = want;
            chain = fx::build(want, rate);
        }
        let mut x: Vec<f32> = data[4..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32767.0).collect();
        chain.process(&mut x);
        let out: Vec<u8> = x.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
        ws.send(Message::Binary(out)).ok()?;
    }
}

fn main() {
    let key = std::env::var("RB_KEY").unwrap_or_default();
    if key.len() < 16 {
        eprintln!("Set RB_KEY (16 characters or more).");
        std::process::exit(1);
    }
    let port = std::env::var("RB_PORT").unwrap_or_else(|_| "8000".into());
    let listener = TcpListener::bind(format!("0.0.0.0:{port}")).expect("port is busy");
    println!("Rustboard fx server on port {port}");
    for stream in listener.incoming().flatten() {
        let key = key.clone();
        std::thread::spawn(move || handle(stream, &key));
    }
}
