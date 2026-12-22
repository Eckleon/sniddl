//! Connect Twitch: signs in to the streamer's own Twitch account to hear about new followers and
//! channel point rewards, which Twitch doesn't show in chat.
//!
//! Signing in happens on twitch.tv with a short code (the "device code" flow), so Sniddl never
//! sees a password. It asks only to read followers and redemptions. The sign-in is kept on this
//! PC, encrypted for this Windows user. Bits, subs and raids keep coming from chat.
use crate::model::Shared;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::net::TcpStream;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

/// "Sniddl Chat" on dev.twitch.tv. Public by design: it only says which app is asking.
const CLIENT_ID: &str = "f8296l4ja3a9osztumryfchpkpl337";
const SCOPES: &str = "moderator:read:followers channel:read:redemptions";
/// Twitch asks apps to check their sign-in every hour.
const CHECK: Duration = Duration::from_secs(3600);
const REFRESH_INFO: Duration = Duration::from_secs(300);
/// Twitch says something at least this often, or the line is dead.
const KEEPALIVE: u64 = 30;

#[derive(Clone, Default, Debug, PartialEq)]
pub enum Phase {
    #[default]
    Off,
    /// Asking Twitch for a code, or signing in with what was saved
    Starting,
    /// Waiting for the streamer to approve on twitch.tv
    Approve { code: String, url: String },
    On,
    /// Signed in, but the line to Twitch dropped; trying again
    Offline,
    /// Signed out, and why
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reward {
    pub id: String,
    pub title: String,
    pub cost: u64,
}

#[derive(Clone, Default)]
pub struct Info {
    pub phase: Phase,
    /// The channel's name, as its Sniddl tab is keyed
    pub login: String,
    pub followers: Option<u64>,
    /// None when the channel has no channel points (not an Affiliate or Partner)
    pub rewards: Option<Vec<Reward>>,
    /// Just signed in by hand: the panel picks this channel for Chaos Keys
    pub fresh: bool,
}

/// The connection, shared with the interface.
#[derive(Clone)]
pub struct Twitch {
    pub info: Arc<Mutex<Info>>,
    /// Goes up whenever the running connection should end
    turn: Arc<AtomicUsize>,
    api: Arc<Api>,
}

struct Api {
    id: String,
    helix: String,
    ws: String,
    /// The saved sign-in; None in tests
    file: Option<std::path::PathBuf>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Tokens {
    access: String,
    refresh: String,
}

enum Fail {
    /// Signed out: the streamer has to connect again
    SignedOut(&'static str),
    /// Try again in a moment
    Retry,
    /// Disconnected by the streamer
    Stopped,
}

const EXPIRED: &str = "Twitch signed Sniddl out. Connect again to carry on.";

impl Twitch {
    pub fn new() -> Self {
        Self::with(Api {
            id: "https://id.twitch.tv/oauth2".into(),
            helix: "https://api.twitch.tv/helix".into(),
            ws: format!("wss://eventsub.wss.twitch.tv/ws?keepalive_timeout_seconds={KEEPALIVE}"),
            file: Some(crate::settings::twitch_file()),
        })
    }

    fn with(api: Api) -> Self {
        Self { info: Default::default(), turn: Default::default(), api: Arc::new(api) }
    }

    /// Reconnects with the saved sign-in, if there is one.
    pub fn resume(&self, shared: &Arc<Mutex<Shared>>, ctx: &egui::Context) {
        if let Some(t) = self.api.load() {
            self.start(Some(t), shared, ctx);
        }
    }

    /// The Connect button.
    pub fn connect(&self, shared: &Arc<Mutex<Shared>>, ctx: &egui::Context) {
        self.start(None, shared, ctx);
    }

    fn start(&self, tokens: Option<Tokens>, shared: &Arc<Mutex<Shared>>, ctx: &egui::Context) {
        let turn = self.turn.fetch_add(1, SeqCst) + 1;
        *self.info.lock().unwrap() = Info { phase: Phase::Starting, ..Info::default() };
        let run = Run { tw: self.clone(), turn, shared: shared.clone(), ctx: ctx.clone() };
        let _ = std::thread::Builder::new().name("twitch".into()).spawn(move || run.run(tokens));
    }

    /// Cancels signing in, or signs out and tells Twitch to forget the sign-in.
    pub fn disconnect(&self) {
        let mut info = self.info.lock().unwrap();
        self.turn.fetch_add(1, SeqCst);
        *info = Info::default();
        let tokens = self.api.load();
        if let Some(f) = &self.api.file {
            let _ = std::fs::remove_file(f);
        }
        drop(info);
        if let Some(t) = tokens {
            let api = self.api.clone();
            let _ = std::thread::Builder::new().name("twitch-out".into()).spawn(move || {
                let _ = post(&format!("{}/revoke", api.id), &[("client_id", CLIENT_ID), ("token", &t.access)]);
            });
        }
    }

    /// True while followers of this channel come straight from Twitch.
    pub fn covers(&self, channel: &str) -> bool {
        let i = self.info.lock().unwrap();
        i.phase == Phase::On && i.login == channel
    }
}

impl Api {
    fn load(&self) -> Option<Tokens> {
        let bytes = std::fs::read(self.file.as_ref()?).ok()?;
        serde_json::from_slice(&crate::platform::unprotect(&bytes)?).ok()
    }
    fn save(&self, t: &Tokens) {
        let Some(f) = &self.file else { return };
        let Some(bytes) = serde_json::to_vec(t).ok().and_then(|b| crate::platform::protect(&b)) else { return };
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = f.with_extension("tmp");
        if std::fs::write(&tmp, bytes).is_ok() {
            let _ = std::fs::rename(tmp, f);
        }
    }
}

// ---------- talking to Twitch ----------

/// (HTTP status, message); status 0 means Twitch couldn't be reached.
type Reply = Result<Value, (u16, String)>;

fn reply(r: Result<ureq::Response, ureq::Error>) -> Reply {
    match r {
        Ok(r) => Ok(r.into_json().unwrap_or(Value::Null)), // signing out answers with nothing
        Err(ureq::Error::Status(code, r)) => Err((code, r.into_json::<Value>().ok().and_then(|v| v["message"].as_str().map(str::to_lowercase)).unwrap_or_default())),
        Err(e) => Err((0, e.to_string())),
    }
}

fn post(url: &str, form: &[(&str, &str)]) -> Reply {
    reply(crate::net::agent().post(url).send_form(form))
}

fn tokens(v: &Value) -> Option<Tokens> {
    Some(Tokens { access: v["access_token"].as_str()?.into(), refresh: v["refresh_token"].as_str()?.into() })
}

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

struct Run {
    tw: Twitch,
    turn: usize,
    shared: Arc<Mutex<Shared>>,
    ctx: egui::Context,
}

impl Run {
    fn live(&self) -> bool {
        self.tw.turn.load(SeqCst) == self.turn
    }

    /// Changes what the panel shows, unless this connection has been ended.
    fn show(&self, f: impl FnOnce(&mut Info)) {
        let mut i = self.tw.info.lock().unwrap();
        if self.live() {
            f(&mut i);
        }
        drop(i);
        self.ctx.request_repaint();
    }

    /// Waits; false when the connection was ended meanwhile.
    fn wait(&self, d: Duration) -> bool {
        let end = Instant::now() + d;
        while self.live() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(100).min(end.saturating_duration_since(Instant::now())));
        }
        self.live()
    }

    fn keep(&self, t: &Tokens) -> Result<(), Fail> {
        let _i = self.tw.info.lock().unwrap(); // so signing out can't be undone by a late save
        if !self.live() {
            return Err(Fail::Stopped);
        }
        self.tw.api.save(t);
        Ok(())
    }

    fn run(self, saved: Option<Tokens>) {
        let fresh = saved.is_none();
        let end = match saved.map_or_else(|| self.sign_in(), Ok) {
            Ok(t) => self.stay(t, fresh),
            Err(e) => e,
        };
        if let Fail::SignedOut(why) = end {
            let mut i = self.tw.info.lock().unwrap();
            if self.live() {
                if let Some(f) = &self.tw.api.file {
                    let _ = std::fs::remove_file(f);
                }
                *i = Info { phase: Phase::Failed(why.into()), ..Info::default() };
            }
            drop(i);
            self.ctx.request_repaint();
        }
    }

    fn sign_in(&self) -> Result<Tokens, Fail> {
        const TRY: &str = "Couldn't reach Twitch. Check your internet connection and try again.";
        let id = &self.tw.api.id;
        let v = post(&format!("{id}/device"), &[("client_id", CLIENT_ID), ("scopes", SCOPES)]).map_err(|_| Fail::SignedOut(TRY))?;
        let (Some(device), Some(code), Some(url)) = (v["device_code"].as_str(), v["user_code"].as_str(), v["verification_uri"].as_str()) else {
            return Err(Fail::SignedOut(TRY));
        };
        if !url.starts_with("https://www.twitch.tv/") {
            return Err(Fail::SignedOut(TRY));
        }
        self.show(|i| i.phase = Phase::Approve { code: code.into(), url: url.into() });
        if self.live() && self.tw.api.file.is_some() {
            crate::platform::open_url(url);
        }
        let every = Duration::from_millis((v["interval"].as_f64().unwrap_or(5.0) * 1000.0) as u64);
        let end = Instant::now() + Duration::from_secs(v["expires_in"].as_u64().unwrap_or(1800));
        while Instant::now() < end {
            if !self.wait(every) {
                return Err(Fail::Stopped);
            }
            let form = [("client_id", CLIENT_ID), ("scopes", SCOPES), ("device_code", device), ("grant_type", "urn:ietf:params:oauth:grant-type:device_code")];
            match post(&format!("{id}/token"), &form) {
                Ok(v) => {
                    let t = tokens(&v).ok_or(Fail::SignedOut(TRY))?;
                    self.keep(&t)?;
                    return Ok(t);
                }
                Err((0 | 429 | 500.., _)) => {}
                Err((_, m)) if m.contains("pending") || m.contains("slow") => {}
                Err(_) => return Err(Fail::SignedOut("Twitch didn't approve the sign-in. Try again.")),
            }
        }
        Err(Fail::SignedOut("The code ran out. Try again."))
    }

    /// Stays connected until signed out. Returns why it ended.
    fn stay(&self, mut t: Tokens, fresh: bool) -> Fail {
        let mut pause = Duration::from_secs(1);
        let mut seen = VecDeque::new();
        let mut fresh = fresh;
        loop {
            let start = Instant::now();
            match self.session(&mut t, &mut fresh, &mut seen) {
                Fail::Retry => {}
                end => return end,
            }
            self.show(|i| i.phase = if i.login.is_empty() { Phase::Starting } else { Phase::Offline });
            if start.elapsed() > Duration::from_secs(60) {
                pause = Duration::from_secs(1);
            }
            if !self.wait(pause) {
                return Fail::Stopped;
            }
            pause = (pause * 2).min(Duration::from_secs(60));
        }
    }

    /// Who is signed in: (user id, login). Gets a new token when the old one ran out.
    fn check(&self, t: &mut Tokens) -> Result<(String, String), Fail> {
        let url = format!("{}/validate", self.tw.api.id);
        for again in [true, false] {
            match reply(crate::net::agent().get(&url).set("Authorization", &format!("OAuth {}", t.access)).call()) {
                Ok(v) => {
                    let (Some(id), Some(login)) = (v["user_id"].as_str(), v["login"].as_str()) else { return Err(Fail::Retry) };
                    return Ok((id.into(), login.to_lowercase()));
                }
                Err((401, _)) if again => self.renew(t)?,
                Err((401, _)) => return Err(Fail::SignedOut(EXPIRED)),
                Err(_) => return Err(Fail::Retry),
            }
        }
        Err(Fail::Retry)
    }

    fn renew(&self, t: &mut Tokens) -> Result<(), Fail> {
        let form = [("client_id", CLIENT_ID), ("grant_type", "refresh_token"), ("refresh_token", t.refresh.as_str())];
        match post(&format!("{}/token", self.tw.api.id), &form) {
            Ok(v) => {
                *t = tokens(&v).ok_or(Fail::Retry)?; // each one works once, so keep the new one at once
                self.keep(t)
            }
            Err((400 | 401, _)) => Err(Fail::SignedOut(EXPIRED)),
            Err(_) => Err(Fail::Retry),
        }
    }

    fn helix(&self, t: &Tokens, path: &str, body: Option<Value>) -> Reply {
        let url = format!("{}/{path}", self.tw.api.helix);
        let a = crate::net::agent();
        let r = if body.is_some() { a.post(&url) } else { a.get(&url) };
        let r = r.set("Authorization", &format!("Bearer {}", t.access)).set("Client-Id", CLIENT_ID);
        reply(match body {
            Some(b) => r.send_json(b),
            None => r.call(),
        })
    }

    /// The follower count and the channel's rewards, for the panel. A hiccup keeps the old ones.
    fn load_info(&self, t: &Tokens, user: &str) {
        let followers = self.helix(t, &format!("channels/followers?broadcaster_id={user}&first=1"), None).ok().and_then(|v| v["total"].as_u64());
        let rewards = match self.helix(t, &format!("channel_points/custom_rewards?broadcaster_id={user}"), None) {
            Ok(v) => Some(Some(parse_rewards(&v))),
            Err((403, _)) => Some(None),
            Err(_) => None,
        };
        self.show(|i| {
            i.followers = followers.or(i.followers);
            if let Some(r) = rewards {
                i.rewards = r;
            }
        });
    }

    /// One connection, from start to finish.
    fn session(&self, t: &mut Tokens, fresh: &mut bool, seen: &mut VecDeque<String>) -> Fail {
        match self.connected(t, fresh, seen) {
            Ok(never) => match never {},
            Err(e) => e,
        }
    }

    fn connected(&self, t: &mut Tokens, fresh: &mut bool, seen: &mut VecDeque<String>) -> Result<std::convert::Infallible, Fail> {
        let (user, login) = self.check(t)?;
        self.load_info(t, &user);
        let (mut ws, session) = self.open(&self.tw.api.ws)?;
        let me = json!({ "broadcaster_user_id": user, "moderator_user_id": user });
        self.subscribe(t, "channel.follow", "2", me, &session)?;
        // only Affiliates and Partners have channel points, so this one may be refused
        match self.subscribe(t, "channel.channel_points_custom_reward_redemption.add", "1", json!({ "broadcaster_user_id": user }), &session) {
            Err(Fail::Retry) => return Err(Fail::Retry),
            Err(Fail::Stopped) => return Err(Fail::Stopped),
            _ => {}
        }
        let first = std::mem::take(fresh);
        self.show(|i| {
            i.phase = Phase::On;
            i.login = login.clone();
            i.fresh |= first;
        });

        let (mut heard, mut checked, mut looked) = (Instant::now(), Instant::now(), Instant::now());
        loop {
            if !self.live() {
                let _ = ws.close(None);
                return Err(Fail::Stopped);
            }
            match next(&mut ws)? {
                Some(v) => {
                    heard = Instant::now();
                    match v["metadata"]["message_type"].as_str().unwrap_or("") {
                        "notification" => self.notify(&login, &v, seen),
                        "session_reconnect" => {
                            let url = v["payload"]["session"]["reconnect_url"].as_str().filter(|u| self.tw.api.file.is_none() || ours(u)).ok_or(Fail::Retry)?;
                            let (new, _) = self.open(url)?;
                            // whatever was still on its way on the old line
                            let old = Instant::now();
                            while old.elapsed() < Duration::from_millis(600) {
                                match next(&mut ws) {
                                    Ok(Some(v)) if v["metadata"]["message_type"] == "notification" => self.notify(&login, &v, seen),
                                    Ok(_) => {}
                                    Err(_) => break,
                                }
                            }
                            ws = new;
                        }
                        // the streamer removed Sniddl on twitch.tv, or changed their password
                        "revocation" if v["payload"]["subscription"]["status"] == "authorization_revoked" => return Err(Fail::SignedOut(EXPIRED)),
                        "revocation" => return Err(Fail::Retry),
                        _ => {}
                    }
                }
                None if heard.elapsed() > Duration::from_secs(KEEPALIVE + 10) => return Err(Fail::Retry),
                None => {}
            }
            if checked.elapsed() > CHECK {
                self.check(t)?;
                checked = Instant::now();
            }
            if looked.elapsed() > REFRESH_INFO {
                self.load_info(t, &user);
                looked = Instant::now();
            }
        }
    }

    /// Opens a line to Twitch and waits for its welcome: (line, session id).
    fn open(&self, url: &str) -> Result<(Ws, String), Fail> {
        let (mut ws, _) = tungstenite::connect(url).map_err(|_| Fail::Retry)?;
        let tcp: Option<&TcpStream> = match ws.get_ref() {
            MaybeTlsStream::Plain(s) => Some(s),
            MaybeTlsStream::NativeTls(t) => Some(t.get_ref()),
            _ => None,
        };
        if let Some(s) = tcp {
            let _ = s.set_read_timeout(Some(Duration::from_millis(250)));
        }
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(15) && self.live() {
            if let Some(v) = next(&mut ws)? {
                if v["metadata"]["message_type"] == "session_welcome" {
                    return Ok((ws, v["payload"]["session"]["id"].as_str().ok_or(Fail::Retry)?.to_string()));
                }
            }
        }
        Err(Fail::Retry)
    }

    fn subscribe(&self, t: &Tokens, kind: &str, version: &str, condition: Value, session: &str) -> Result<(), Fail> {
        let body = json!({ "type": kind, "version": version, "condition": condition, "transport": { "method": "websocket", "session_id": session } });
        match self.helix(t, "eventsub/subscriptions", Some(body)) {
            Ok(_) | Err((409, _)) => Ok(()),
            Err((403, _)) => Err(Fail::SignedOut("Twitch didn't let Sniddl read your followers. Connect again and approve it.")),
            Err(_) => Err(Fail::Retry),
        }
    }

    fn notify(&self, login: &str, v: &Value, seen: &mut VecDeque<String>) {
        // Twitch may send the same event twice
        let id = v["metadata"]["message_id"].as_str().unwrap_or("").to_string();
        if seen.contains(&id) {
            return;
        }
        seen.push_back(id);
        if seen.len() > 200 {
            seen.pop_front();
        }
        let e = &v["payload"]["event"];
        let who = e["user_name"].as_str().filter(|n| !n.is_empty()).or(e["user_login"].as_str()).unwrap_or("Someone");
        match v["metadata"]["subscription_type"].as_str().unwrap_or("") {
            "channel.follow" => {
                self.show(|i| i.followers = i.followers.map(|n| n + 1));
                // names in chat-bot messages may be written differently, so follows go by login
                self.shared.lock().unwrap().twitch_follow(login, e["user_login"].as_str().unwrap_or(who), who);
            }
            "channel.channel_points_custom_reward_redemption.add" => {
                if let Some(r) = parse_reward(&e["reward"]) {
                    self.shared.lock().unwrap().twitch_redeem(login, who, &r);
                }
            }
            _ => {}
        }
        self.ctx.request_repaint();
    }
}

/// The next message, or None when there was nothing to read for a moment.
fn next(ws: &mut Ws) -> Result<Option<Value>, Fail> {
    match ws.read() {
        Ok(Message::Text(t)) => Ok(serde_json::from_str(t.as_str()).ok()),
        Ok(Message::Close(_)) => Err(Fail::Retry),
        Ok(_) => Ok(None), // pings are answered by the library
        Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Ok(None),
        Err(_) => Err(Fail::Retry),
    }
}

/// A new address from Twitch has to be Twitch's.
fn ours(url: &str) -> bool {
    url.strip_prefix("wss://").and_then(|r| r.split(['/', '?']).next()).is_some_and(|h| h.ends_with(".twitch.tv"))
}

fn parse_reward(v: &Value) -> Option<Reward> {
    Some(Reward { id: v["id"].as_str()?.into(), title: v["title"].as_str()?.into(), cost: v["cost"].as_u64().unwrap_or(0) })
}

fn parse_rewards(v: &Value) -> Vec<Reward> {
    let mut list: Vec<Reward> = v["data"].as_array().into_iter().flatten().filter_map(parse_reward).collect();
    list.sort_by_key(|r| r.cost);
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chaos::{Cfg, Kind, Rule};
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// A pretend Twitch: answers each request by its path, and remembers what was asked.
    fn http(answer: impl Fn(&str, &str) -> (u16, String) + Send + 'static) -> (String, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let log = Arc::new(Mutex::new(Vec::new()));
        let asked = log.clone();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let (mut got, mut buf) = (String::new(), [0u8; 4096]);
                loop {
                    let n = s.read(&mut buf).unwrap_or(0);
                    got.push_str(&String::from_utf8_lossy(&buf[..n]));
                    if let Some((head, body)) = got.split_once("\r\n\r\n") {
                        let len = head.to_lowercase().lines().find_map(|l| l.strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
                        if body.len() >= len && !head.to_lowercase().contains("chunked") || body.ends_with("0\r\n\r\n") {
                            break;
                        }
                    }
                    if n == 0 {
                        break;
                    }
                }
                let path = got.split(' ').nth(1).unwrap_or("").to_string();
                let (code, body) = answer(&path, &got);
                asked.lock().unwrap().push(got);
                let _ = write!(s, "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        (url, log)
    }

    fn until(what: &str, f: impl Fn() -> bool) {
        let start = Instant::now();
        while !f() {
            assert!(start.elapsed() < Duration::from_secs(10), "waited too long: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn event(id: &str, kind: &str, event: Value) -> Message {
        let v = json!({ "metadata": { "message_id": id, "message_type": "notification", "subscription_type": kind }, "payload": { "event": event } });
        Message::Text(v.to_string().into())
    }
    fn welcome(id: &str) -> Message {
        Message::Text(json!({ "metadata": { "message_type": "session_welcome" }, "payload": { "session": { "id": id } } }).to_string().into())
    }

    /// Signs in with a code, renews an old token, hears a follow and a reward, and moves to a new
    /// line when asked to, all against a pretend Twitch.
    #[test]
    fn signs_in_and_hears_events() {
        let polls = AtomicUsize::new(0);
        let (url, log) = http(move |path, got| {
            let ok = |v: Value| (200, v.to_string());
            match path.split('?').next().unwrap() {
                "/device" => ok(json!({ "device_code": "D", "user_code": "ABCD", "verification_uri": "https://www.twitch.tv/activate", "interval": 0.05, "expires_in": 60 })),
                "/token" if got.contains("grant_type=refresh_token") => ok(json!({ "access_token": "new", "refresh_token": "r2" })),
                "/token" if polls.fetch_add(1, SeqCst) < 2 => (400, json!({ "status": 400, "message": "authorization_pending" }).to_string()),
                "/token" => ok(json!({ "access_token": "old", "refresh_token": "r1" })),
                "/validate" if got.contains("OAuth old") => (401, json!({ "message": "invalid access token" }).to_string()),
                "/validate" => ok(json!({ "user_id": "42", "login": "Me" })),
                "/channels/followers" => ok(json!({ "total": 99, "data": [] })),
                "/channel_points/custom_rewards" => ok(json!({ "data": [{ "id": "b", "title": "Big", "cost": 900 }, { "id": "a", "title": "Drop my gun", "cost": 500 }] })),
                "/eventsub/subscriptions" => (202, "{}".into()),
                _ => (404, "{}".into()),
            }
        });

        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let ws_url = format!("ws://{}/ws", l.local_addr().unwrap());
        let again = format!("{ws_url}?again");
        let asked = log.clone();
        std::thread::spawn(move || {
            let mut a = tungstenite::accept(l.accept().unwrap().0).unwrap();
            a.send(welcome("S1")).unwrap();
            until("two subscriptions", || asked.lock().unwrap().iter().filter(|r| r.contains("/eventsub/subscriptions")).count() == 2);
            let follow = json!({ "user_login": "joey", "user_name": "Joey" });
            a.send(event("1", "channel.follow", follow.clone())).unwrap();
            a.send(event("1", "channel.follow", follow.clone())).unwrap(); // sent twice
            a.send(Message::Text(json!({ "metadata": { "message_type": "session_reconnect" }, "payload": { "session": { "reconnect_url": again } } }).to_string().into())).unwrap();
            let mut b = tungstenite::accept(l.accept().unwrap().0).unwrap();
            b.send(welcome("S1")).unwrap();
            b.send(event("2", "channel.channel_points_custom_reward_redemption.add", json!({ "user_name": "Anna", "reward": { "id": "a", "title": "Drop my gun", "cost": 500 } }))).unwrap();
            std::thread::sleep(Duration::from_secs(5));
        });

        let (jobs, _rx) = std::sync::mpsc::channel();
        let mut sh = Shared::new(jobs);
        sh.open("me");
        let mut cfg = Cfg { enabled: true, channels: vec!["me".into()], ..Cfg::default() };
        cfg.add_game();
        let rule = |id, name: &str, kind, reward: &str| Rule { id, name: name.into(), kind, min: 0.0, reward: reward.into(), vk: 0x87, key: "F24".into(), ..Rule::default() };
        cfg.games[0].rules = vec![rule(1, "jump", Kind::Follow, ""), rule(2, "any", Kind::Points, ""), rule(3, "drop", Kind::Points, "a"), rule(4, "big", Kind::Points, "b")];
        sh.chaos.set_cfg(cfg);
        let shared = Arc::new(Mutex::new(sh));

        let tw = Twitch::with(Api { id: url.clone(), helix: url, ws: ws_url, file: None });
        tw.connect(&shared, &egui::Context::default());
        let queued = || shared.lock().unwrap().chaos.ctl.queue.lock().unwrap().jobs.iter().filter_map(|j| j.report.clone()).map(|r| r.1).collect::<Vec<_>>();
        until("both events", || queued().len() >= 2);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(queued(), ["Joey followed → jump (F24)", "Anna redeemed Drop my gun → drop (F24)"]);

        let i = tw.info.lock().unwrap().clone();
        assert_eq!((i.phase, i.login.as_str(), i.followers, i.fresh), (Phase::On, "me", Some(100), true));
        assert_eq!(i.rewards.unwrap().iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        let log = log.lock().unwrap();
        assert!(log.iter().filter(|r| r.contains("/eventsub/")).all(|r| r.contains("Bearer new") && r.contains("S1")));
        assert_eq!(log.iter().filter(|r| r.contains("/eventsub/")).count(), 2, "moving lines doesn't subscribe again");
        drop(log);

        assert!(tw.covers("me"));
        tw.disconnect();
        assert!(!tw.covers("me") && tw.info.lock().unwrap().phase == Phase::Off);
    }

    #[test]
    fn a_refused_sign_in_says_so() {
        let (url, _) = http(|path, _| match path {
            "/device" => (200, json!({ "device_code": "D", "user_code": "ABCD", "verification_uri": "https://www.twitch.tv/activate", "interval": 0.05 }).to_string()),
            _ => (400, json!({ "message": "invalid device code" }).to_string()),
        });
        let (jobs, _rx) = std::sync::mpsc::channel();
        let tw = Twitch::with(Api { id: url, helix: String::new(), ws: String::new(), file: None });
        tw.connect(&Arc::new(Mutex::new(Shared::new(jobs))), &egui::Context::default());
        until("a failure", || matches!(tw.info.lock().unwrap().phase, Phase::Failed(_)));
    }

    #[test]
    fn only_twitch_addresses() {
        assert!(ours("wss://eventsub.wss.twitch.tv/ws?id=1"));
        assert!(!ours("wss://twitch.tv.evil.com/ws") && !ours("ws://eventsub.wss.twitch.tv/") && !ours("wss://evil.com/.twitch.tv"));
    }

    #[test]
    fn the_saved_sign_in_is_encrypted() {
        let f = std::env::temp_dir().join(format!("sniddl-test-{}.bin", std::process::id()));
        let api = Api { id: String::new(), helix: String::new(), ws: String::new(), file: Some(f.clone()) };
        api.save(&Tokens { access: "sesame-open".into(), refresh: "r".into() });
        let raw = std::fs::read(&f).unwrap();
        assert!(!raw.windows(6).any(|w| w == b"sesame"));
        assert_eq!(api.load().unwrap().access, "sesame-open");
        std::fs::write(&f, b"junk").unwrap();
        assert!(api.load().is_none());
        std::fs::remove_file(f).unwrap();
    }
}
