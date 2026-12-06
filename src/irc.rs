//! Anonymous read-only Twitch chat over WebSocket, on its own thread.
//! Parsed messages go straight into the shared chat model, so chat (and sound alerts)
//! keep flowing even while the window is minimized and not painting.
use crate::model::Shared;
use std::collections::{BTreeSet, HashMap};
use std::net::TcpStream;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

pub struct IrcMsg {
    pub tags: HashMap<String, String>,
    pub prefix: Option<String>,
    pub command: String,
    pub params: Vec<String>,
}

impl IrcMsg {
    pub fn tag(&self, k: &str) -> Option<&str> {
        self.tags.get(k).map(String::as_str).filter(|v| !v.is_empty())
    }
    pub fn channel(&self) -> Option<&str> {
        self.params.first().and_then(|p| p.strip_prefix('#'))
    }
    pub fn login(&self) -> String {
        self.prefix.as_deref().unwrap_or("").split('!').next().unwrap_or("").to_string()
    }
}

fn unescape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut it = v.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('s') => out.push(' '),
                Some(':') => out.push(';'),
                Some('\\') => out.push('\\'),
                Some('r') => out.push('\r'),
                Some('n') => out.push('\n'),
                Some(o) => out.push(o),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn parse(mut line: &str) -> IrcMsg {
    let mut tags = HashMap::new();
    let mut prefix = None;
    if let Some(rest) = line.strip_prefix('@') {
        let (t, r) = rest.split_once(' ').unwrap_or((rest, ""));
        for kv in t.split(';') {
            match kv.split_once('=') {
                Some((k, v)) => tags.insert(k.to_string(), unescape(v)),
                None => tags.insert(kv.to_string(), String::new()),
            };
        }
        line = r;
    }
    if let Some(rest) = line.strip_prefix(':') {
        let (p, r) = rest.split_once(' ').unwrap_or((rest, ""));
        prefix = Some(p.to_string());
        line = r;
    }
    let (head, trailing) = match line.find(" :") {
        Some(i) => (&line[..i], Some(&line[i + 2..])),
        None => (line, None),
    };
    let mut params: Vec<String> = head.split(' ').filter(|s| !s.is_empty()).map(str::to_string).collect();
    let command = if params.is_empty() { String::new() } else { params.remove(0) };
    if let Some(t) = trailing {
        params.push(t.to_string());
    }
    IrcMsg { tags, prefix, command, params }
}

pub enum IrcCmd {
    Join(String),
    Part(String),
}

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

pub fn spawn(shared: Arc<Mutex<Shared>>, ctx: egui::Context) -> Sender<IrcCmd> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("irc".into())
        .spawn(move || run(rx, shared, ctx))
        .expect("irc thread");
    tx
}

fn send(ws: &mut Ws, s: String) -> bool {
    ws.send(Message::Text(s.into())).is_ok()
}

fn nick() -> String {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(7);
    format!("justinfan{}", 10000 + n % 80000)
}

fn run(rx: Receiver<IrcCmd>, shared: Arc<Mutex<Shared>>, ctx: egui::Context) {
    let mut wanted: BTreeSet<String> = BTreeSet::new();
    let mut backoff = Duration::from_secs(1);
    loop {
        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                IrcCmd::Join(c) => wanted.insert(c),
                IrcCmd::Part(c) => wanted.remove(&c),
            };
        }
        shared.lock().unwrap().on_connecting();
        ctx.request_repaint();
        if let Ok((mut ws, _)) = tungstenite::connect("wss://irc-ws.chat.twitch.tv:443") {
            let tcp: Option<&TcpStream> = match ws.get_ref() {
                MaybeTlsStream::Plain(s) => Some(s),
                MaybeTlsStream::NativeTls(t) => Some(t.get_ref()),
                _ => None,
            };
            if let Some(t) = tcp {
                let _ = t.set_read_timeout(Some(Duration::from_millis(250)));
                let _ = t.set_nodelay(true);
            }
            send(&mut ws, "CAP REQ :twitch.tv/tags twitch.tv/commands".into());
            send(&mut ws, "PASS SCHMOOPIIE".into());
            send(&mut ws, format!("NICK {}", nick()));
            let mut welcomed = false;
            let mut last_rx = Instant::now();
            let mut pinged = false;
            'conn: loop {
                while let Ok(cmd) = rx.try_recv() {
                    match cmd {
                        IrcCmd::Join(c) => {
                            if welcomed {
                                send(&mut ws, format!("JOIN #{c}"));
                            }
                            wanted.insert(c);
                        }
                        IrcCmd::Part(c) => {
                            if welcomed {
                                send(&mut ws, format!("PART #{c}"));
                            }
                            wanted.remove(&c);
                        }
                    }
                }
                match ws.read() {
                    Ok(Message::Text(t)) => {
                        last_rx = Instant::now();
                        pinged = false;
                        let mut out: Vec<String> = Vec::new();
                        let mut reconnect = false;
                        {
                            let mut sh = shared.lock().unwrap();
                            for line in t.as_str().split("\r\n").filter(|l| !l.is_empty()) {
                                let m = parse(line);
                                match m.command.as_str() {
                                    "PING" => out.push(format!("PONG :{}", m.params.first().map_or("tmi.twitch.tv", |s| s.as_str()))),
                                    "RECONNECT" => reconnect = true,
                                    "001" => {
                                        welcomed = true;
                                        backoff = Duration::from_secs(1);
                                        out.extend(wanted.iter().map(|c| format!("JOIN #{c}")));
                                        sh.handle(&m);
                                    }
                                    _ => sh.handle(&m),
                                }
                            }
                        }
                        for l in out {
                            send(&mut ws, l);
                        }
                        ctx.request_repaint_after(Duration::from_millis(40));
                        if reconnect {
                            break 'conn;
                        }
                    }
                    Ok(Message::Close(_)) => break 'conn,
                    Ok(_) => last_rx = Instant::now(),
                    Err(tungstenite::Error::Io(e))
                        if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                    Err(_) => break 'conn,
                }
                // Twitch pings every ~5 min; if the line goes quiet for longer, check it's still alive.
                let quiet = last_rx.elapsed();
                if quiet > Duration::from_secs(330) && !pinged {
                    pinged = send(&mut ws, "PING :sniddl".into());
                }
                if quiet > Duration::from_secs(360) {
                    break 'conn;
                }
            }
            let _ = ws.close(None);
        }
        shared.lock().unwrap().on_disconnected();
        ctx.request_repaint();
        let until = Instant::now() + backoff;
        while Instant::now() < until {
            std::thread::sleep(Duration::from_millis(200));
        }
        backoff = (backoff * 2).min(Duration::from_secs(30));
    }
}
