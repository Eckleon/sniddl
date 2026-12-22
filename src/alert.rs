//! On-stream alerts: "Joey tipped $5 / Drop weapon" in OBS when a Chaos Keys rule presses its keys.
//!
//! OBS shows a web page (a Browser source) that Sniddl serves on this PC only. The page keeps a
//! line open and Sniddl sends each alert down it.
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PAGE: &str = include_str!("alert.html");
pub const STYLES: [(&str, &str); 3] = [("card", "Card"), ("bold", "Bold"), ("neon", "Neon")];
pub const SOUNDS: [(&str, &str); 4] = [("chime", "Chime"), ("pop", "Pop"), ("boom", "Boom"), ("none", "No sound")];
/// More pages than this at once is a mistake somewhere.
const MAX_PAGES: usize = 8;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AlertCfg {
    pub on: bool,
    pub style: String,
    pub sound: String,
    pub volume: f32,
    pub secs: f32,
    /// Part of the link pasted into OBS, so it stays the same once it works.
    pub port: u16,
}

impl Default for AlertCfg {
    fn default() -> Self {
        Self { on: false, style: "card".into(), sound: "chime".into(), volume: 0.5, secs: 5.0, port: 47331 }
    }
}

impl AlertCfg {
    pub fn link(&self) -> String {
        format!("http://127.0.0.1:{}/alert", self.port)
    }
}

#[derive(Default)]
pub struct Alerts {
    cfg: Mutex<AlertCfg>,
    /// The sending thread, once it runs
    tx: Mutex<Option<Sender<String>>>,
    pages: Mutex<Vec<TcpStream>>,
    /// How many there are, readable without waiting for a send to finish
    count: AtomicUsize,
    /// Another program uses the port
    blocked: Mutex<bool>,
}

impl Alerts {
    pub fn set(self: &Arc<Self>, cfg: AlertCfg) {
        let on = cfg.on;
        *self.cfg.lock().unwrap() = cfg;
        if on {
            self.start();
        } else {
            self.pages.lock().unwrap().clear();
            self.count.store(0, SeqCst);
        }
    }

    /// How many pages (OBS, or a preview) are showing alerts.
    pub fn pages(&self) -> usize {
        self.count.load(SeqCst)
    }

    pub fn blocked(&self) -> bool {
        *self.blocked.lock().unwrap()
    }

    /// Shows an alert: a big line and a small one above it. Never waits.
    pub fn show(&self, big: &str, small: &str) {
        let c = self.cfg.lock().unwrap().clone();
        if !c.on {
            return;
        }
        let v = serde_json::json!({ "big": big, "small": small, "style": c.style, "sound": c.sound, "volume": c.volume.clamp(0.0, 1.0), "secs": c.secs.clamp(1.0, 30.0) });
        if let Some(tx) = &*self.tx.lock().unwrap() {
            let _ = tx.send(format!("data: {v}\n\n"));
        }
    }

    fn start(self: &Arc<Self>) {
        let mut tx = self.tx.lock().unwrap();
        if tx.is_some() {
            return;
        }
        let (t, rx) = mpsc::channel::<String>();
        *tx = Some(t);
        drop(tx);
        let me = self.clone();
        let _ = std::thread::Builder::new().name("alert-send".into()).stack_size(128 * 1024).spawn(move || loop {
            let text = match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(t) => t,
                Err(RecvTimeoutError::Timeout) => ":\n\n".into(), // finds pages that have gone
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let mut pages = me.pages.lock().unwrap();
            pages.retain_mut(|s| s.write_all(text.as_bytes()).is_ok());
            me.count.store(pages.len(), SeqCst);
        });
        let me = self.clone();
        let _ = std::thread::Builder::new().name("alert-page".into()).stack_size(128 * 1024).spawn(move || {
            let (l, port) = loop {
                let port = me.cfg.lock().unwrap().port;
                match TcpListener::bind(("127.0.0.1", port)) {
                    Ok(l) => break (l, port),
                    Err(_) => *me.blocked.lock().unwrap() = true,
                }
                std::thread::sleep(Duration::from_secs(1));
            };
            *me.blocked.lock().unwrap() = false;
            for s in l.incoming().flatten() {
                let me = me.clone();
                let _ = std::thread::Builder::new().name("alert-ask".into()).stack_size(128 * 1024).spawn(move || me.answer(s, port));
            }
        });
    }

    fn answer(&self, mut s: TcpStream, port: u16) {
        let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
        let _ = s.set_write_timeout(Some(Duration::from_secs(1)));
        let (mut got, mut buf) = (Vec::new(), [0u8; 1024]);
        while !got.windows(4).any(|w| w == b"\r\n\r\n") {
            match s.read(&mut buf) {
                Ok(n) if n > 0 && got.len() < 16 * 1024 => got.extend_from_slice(&buf[..n]),
                _ => return,
            }
        }
        let head = String::from_utf8_lossy(&got).to_lowercase();
        let path = head.strip_prefix("get ").and_then(|r| r.split([' ', '?']).next()).unwrap_or("");
        let host = head.lines().find_map(|l| l.strip_prefix("host:")).map_or("", str::trim);
        // Only when asked for by this address, so a website can't reach in under a name of its own.
        // Nor put the page inside its own.
        let outside = head.contains("\nsec-fetch-site: cross-site");
        let here = !outside && (host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}"));
        let on = self.cfg.lock().unwrap().on;
        match path {
            "/alert" if here && on => {
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{PAGE}", PAGE.len());
            }
            "/events" if here && on => {
                let mut pages = self.pages.lock().unwrap();
                if pages.len() < MAX_PAGES && s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\n\r\n:\n\n").is_ok() {
                    pages.push(s);
                    self.count.store(pages.len(), SeqCst);
                }
            }
            _ => {
                let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::time::Instant;

    /// A running alert server on a free port.
    pub fn server() -> (Arc<Alerts>, u16) {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let a = Arc::new(Alerts::default());
        a.set(AlertCfg { on: true, port, ..AlertCfg::default() });
        (a, port)
    }

    pub fn ask(port: u16, path: &str, host: &str) -> TcpStream {
        let start = Instant::now();
        let mut s = loop {
            match TcpStream::connect(("127.0.0.1", port)) {
                Ok(s) => break s,
                Err(e) => assert!(start.elapsed() < Duration::from_secs(5), "{e}"),
            }
        };
        s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        write!(s, "GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
        s
    }

    /// Reads until the text has come by, or fails.
    pub fn read_to(s: &mut TcpStream, want: &str) -> String {
        let (mut got, mut buf) = (String::new(), [0u8; 4096]);
        while !got.contains(want) {
            let n = s.read(&mut buf).unwrap_or(0);
            assert!(n > 0, "{want:?} never came: {got}");
            got.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
        got
    }

    #[test]
    fn serves_the_page_and_alerts() {
        let (a, port) = server();
        let here = format!("127.0.0.1:{port}");
        read_to(&mut ask(port, "/alert", &here), "</html>");
        read_to(&mut ask(port, "/alert", "evil.example"), "404");
        read_to(&mut ask(port, "/events", "evil.example"), "404");
        read_to(&mut ask(port, "/", &here), "404");

        let mut page = ask(port, "/events", &here);
        read_to(&mut page, ":\n\n");
        while a.pages() == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        a.show("Drop\nweapon", "<b>Joey</b> tipped $5");
        let got = read_to(&mut page, "}\n\n");
        let v: serde_json::Value = serde_json::from_str(got.trim().strip_prefix("data: ").unwrap()).unwrap();
        assert_eq!((v["big"].as_str(), v["small"].as_str(), v["style"].as_str()), (Some("Drop\nweapon"), Some("<b>Joey</b> tipped $5"), Some("card")));

        a.set(AlertCfg { port, ..AlertCfg::default() }); // off
        assert_eq!(a.pages(), 0);
        read_to(&mut ask(port, "/alert", &here), "404");
    }

    #[test]
    fn a_taken_port_is_noticed() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let a = Arc::new(Alerts::default());
        a.set(AlertCfg { on: true, port: l.local_addr().unwrap().port(), ..AlertCfg::default() });
        let start = Instant::now();
        while !a.blocked() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(l);
        while a.blocked() {
            assert!(start.elapsed() < Duration::from_secs(8));
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
