//! YouTube and Kick chat, read the same way their websites read it (read-only, no account).
//! Each open YouTube or Kick channel gets its own thread; messages go straight into the
//! shared chat model, like Twitch's, so sounds keep working while the window is hidden.
//!
//! These are the sites' own web connections, not official APIs, so they can change without
//! notice. Everything here fails softly: a note in the chat, then another try later.
use crate::model::{ChatIn, Emote, LiveInfo, Platform, Seg, Shared};
use crate::util::{self, Badge};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tungstenite::client::IntoClientRequest;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::Message;

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
/// Kick's bot filter turns away a browser name that doesn't behave exactly like that browser, so say who we are.
const KICK_UA: &str = concat!("Sniddl/", env!("CARGO_PKG_VERSION"), " (+https://github.com/Eckleon/sniddl)");

/// Starts reading a YouTube ("yt:…") or Kick ("kick:…") channel. Set the flag to stop it.
pub fn spawn(key: String, shared: Arc<Mutex<Shared>>, ctx: egui::Context) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let s = stop.clone();
    let name = format!("chat-{key}");
    let _ = std::thread::Builder::new().name(name).spawn(move || {
        let r = Reader { key, shared, ctx, stop: s };
        if r.key.starts_with("yt:") {
            r.youtube();
        } else if r.key.starts_with("kick:") {
            r.kick();
        }
    });
    stop
}

fn agent() -> &'static ureq::Agent {
    static A: OnceLock<ureq::Agent> = OnceLock::new();
    A.get_or_init(|| {
        let mut b = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout_read(Duration::from_secs(20)).user_agent(UA);
        if let Ok(tls) = native_tls::TlsConnector::new() {
            b = b.tls_connector(Arc::new(tls));
        }
        b.build()
    })
}

struct Reader {
    key: String,
    shared: Arc<Mutex<Shared>>,
    ctx: egui::Context,
    stop: Arc<AtomicBool>,
}

impl Reader {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Waits, waking early if the channel is closed. Returns true if it was closed.
    fn wait(&self, d: Duration) -> bool {
        let until = Instant::now() + d;
        while Instant::now() < until {
            if self.stopped() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        self.stopped()
    }

    fn with<R>(&self, f: impl FnOnce(&mut Shared) -> R) -> R {
        let r = f(&mut self.shared.lock().unwrap());
        self.ctx.request_repaint_after(Duration::from_millis(40));
        r
    }

    fn note(&self, text: String) {
        let key = self.key.clone();
        self.with(|sh| sh.add_sys_key(&key, text));
    }

    // ---------------- YouTube ----------------

    fn youtube(&self) {
        let what = self.key.trim_start_matches("yt:").to_string();
        let shown = crate::model::short_name(&self.key);
        let mut last_note = String::new();
        let mut note_once = |me: &Reader, t: String| {
            if t != last_note {
                me.note(t.clone());
                last_note = t;
            }
        };
        let mut ids: HashMap<String, String> = HashMap::new(); // YouTube channel id -> login, for bans
        while !self.stopped() {
            let video = if let Some(v) = what.strip_prefix("v:") {
                Ok(Some((v.to_string(), LiveInfo { live: true, ..Default::default() })))
            } else {
                let url = match what.strip_prefix("c:") {
                    Some(c) => format!("https://www.youtube.com/channel/{c}/live"),
                    None => format!("https://www.youtube.com/{what}/live"),
                };
                yt_live_video(&url)
            };
            let video = match video {
                Ok(Some((v, info))) => {
                    let key = self.key.clone();
                    self.with(|sh| sh.set_live(&key, info));
                    v
                }
                Ok(None) => {
                    note_once(self, format!("{shown} isn't live on YouTube right now. Sniddl checks again every 2 minutes."));
                    let key = self.key.clone();
                    self.with(|sh| {
                        sh.set_joined(&key, true);
                        sh.set_live(&key, LiveInfo::default());
                    });
                    if self.wait(Duration::from_secs(120)) {
                        return;
                    }
                    continue;
                }
                Err(e) => {
                    note_once(self, format!("Couldn't reach YouTube ({e}). Trying again in 30 seconds…"));
                    if self.wait(Duration::from_secs(30)) {
                        return;
                    }
                    continue;
                }
            };
            let (mut cont, version) = match yt_chat_start(&video) {
                Ok(Some(x)) => x,
                Ok(None) => {
                    note_once(self, format!("{shown}'s stream has chat turned off. Sniddl checks again every 2 minutes."));
                    if self.wait(Duration::from_secs(120)) {
                        return;
                    }
                    continue;
                }
                Err(e) => {
                    note_once(self, format!("Couldn't open YouTube chat ({e}). Trying again in 30 seconds…"));
                    if self.wait(Duration::from_secs(30)) {
                        return;
                    }
                    continue;
                }
            };
            note_once(self, format!("Connected to {shown}'s YouTube chat."));
            let mut first = true;
            let mut fails = 0;
            let mut status_at = Instant::now();
            loop {
                if self.stopped() {
                    return;
                }
                // viewer count and title, about once a minute (the /live page gave the first ones)
                if status_at.elapsed() >= Duration::from_secs(60) || (first && what.starts_with("v:")) {
                    status_at = Instant::now();
                    if let Some((viewers, title, live)) = yt_status(&video, &version) {
                        let key = self.key.clone();
                        self.with(|sh| {
                            let mut info = sh.idx(&key).and_then(|i| sh.channels[i].live.clone()).unwrap_or_default();
                            info.live = live;
                            if viewers.is_some() {
                                info.viewers = viewers;
                            }
                            if let Some(t) = title {
                                info.title = t;
                            }
                            sh.set_live(&key, info);
                        });
                    }
                }
                let resp = agent()
                    .post("https://www.youtube.com/youtubei/v1/live_chat/get_live_chat?prettyPrint=false")
                    .set("Origin", "https://www.youtube.com")
                    .send_json(json!({"context": {"client": {"clientName": "WEB", "clientVersion": version, "hl": "en"}}, "continuation": cont}));
                let v: Value = match resp.map_err(crate::net::err).and_then(|r| r.into_json().map_err(|e| e.to_string())) {
                    Ok(v) => v,
                    Err(e) => {
                        fails += 1;
                        if fails >= 5 {
                            note_once(self, format!("Lost YouTube chat ({e}). Reconnecting…"));
                            break;
                        }
                        if self.wait(Duration::from_secs(3)) {
                            return;
                        }
                        continue;
                    }
                };
                fails = 0;
                let lc = &v["continuationContents"]["liveChatContinuation"];
                let acts = lc["actions"].as_array().map(Vec::as_slice).unwrap_or(&[]);
                // On joining, YouTube sends the last half hour or so: show only the latest few.
                let skip = if first { acts.len().saturating_sub(15) } else { 0 };
                let got = acts.len();
                if got > 0 {
                    let key = self.key.clone();
                    self.with(|sh| {
                        for a in &acts[skip..] {
                            yt_action(sh, &key, a, first, &mut ids);
                        }
                    });
                }
                first = false;
                let c = &lc["continuations"][0];
                let next = ["invalidationContinuationData", "timedContinuationData", "reloadContinuationData"]
                    .iter()
                    .find_map(|k| c[*k]["continuation"].as_str().map(|s| (s.to_string(), c[*k]["timeoutMs"].as_u64(), *k)));
                let Some((n, timeout, kind)) = next else {
                    note_once(self, format!("{shown}'s YouTube stream ended."));
                    let key = self.key.clone();
                    self.with(|sh| sh.set_live(&key, LiveInfo::default()));
                    if self.wait(Duration::from_secs(60)) {
                        return;
                    }
                    break;
                };
                cont = n;
                let delay = if kind == "timedContinuationData" {
                    timeout.unwrap_or(2000).clamp(1000, 8000)
                } else if got > 0 {
                    1500
                } else {
                    2500
                };
                if self.wait(Duration::from_millis(delay)) {
                    return;
                }
            }
        }
    }

    // ---------------- Kick ----------------

    fn kick(&self) {
        let slug = self.key.trim_start_matches("kick:").to_string();
        let mut last_note = String::new();
        let mut note_once = |me: &Reader, t: String| {
            if t != last_note {
                me.note(t.clone());
                last_note = t;
            }
        };
        let mut backoff = Duration::from_secs(2);
        while !self.stopped() {
            let info: Value = match kick_channel(&slug) {
                Ok(r) => match r.into_json() {
                    Ok(v) => v,
                    Err(e) => {
                        note_once(self, format!("Kick sent something unexpected ({e}). Trying again in 30 seconds…"));
                        if self.wait(Duration::from_secs(30)) {
                            return;
                        }
                        continue;
                    }
                },
                Err(ureq::Error::Status(404, _)) => {
                    self.note(format!("🤔 Can't find a Kick channel called “{slug}”. Double-check the spelling."));
                    let key = self.key.clone();
                    self.with(|sh| sh.set_joined(&key, true));
                    return;
                }
                Err(e) => {
                    note_once(self, format!("Couldn't reach Kick ({}). Trying again in 30 seconds…", crate::net::err(e)));
                    if self.wait(Duration::from_secs(30)) {
                        return;
                    }
                    continue;
                }
            };
            let (Some(channel_id), Some(room)) = (info["id"].as_u64(), info["chatroom"]["id"].as_u64()) else {
                note_once(self, "Kick didn't say where this channel's chat is. Trying again in a minute…".into());
                if self.wait(Duration::from_secs(60)) {
                    return;
                }
                continue;
            };
            let name = info["user"]["username"].as_str().unwrap_or(&slug).to_string();
            let status = kick_live(&info);
            let live = status.live;
            let key = self.key.clone();
            self.with(|sh| sh.set_live(&key, status));
            let (app_key, cluster) = kick_pusher(channel_id);
            let url = format!("wss://ws-{cluster}.pusher.com/app/{app_key}?protocol=7&client=js&version=8.4.0&flash=false");
            let mut req = match url.into_client_request() {
                Ok(r) => r,
                Err(_) => return,
            };
            req.headers_mut().insert("Origin", "https://kick.com".parse().unwrap());
            let mut ws = match tungstenite::connect(req) {
                Ok((ws, _)) => ws,
                Err(e) => {
                    note_once(self, format!("Couldn't connect to Kick chat ({e}). Trying again…"));
                    if self.wait(backoff) {
                        return;
                    }
                    backoff = (backoff * 2).min(Duration::from_secs(60));
                    continue;
                }
            };
            let tcp: Option<&TcpStream> = match ws.get_ref() {
                MaybeTlsStream::Plain(s) => Some(s),
                MaybeTlsStream::NativeTls(t) => Some(t.get_ref()),
                _ => None,
            };
            if let Some(t) = tcp {
                let _ = t.set_read_timeout(Some(Duration::from_millis(250)));
            }
            let sub = json!({"event": "pusher:subscribe", "data": {"auth": "", "channel": format!("chatrooms.{room}.v2")}});
            let _ = ws.send(Message::Text(sub.to_string().into()));
            // the channel's own events, which include new followers
            let sub = json!({"event": "pusher:subscribe", "data": {"auth": "", "channel": format!("channel.{channel_id}")}});
            let _ = ws.send(Message::Text(sub.to_string().into()));
            let mut said = false;
            let mut last_rx = Instant::now();
            let mut pinged = false;
            let mut status_at = Instant::now();
            loop {
                if self.stopped() {
                    let _ = ws.close(None);
                    return;
                }
                // live, viewers and title, about once a minute
                if status_at.elapsed() >= Duration::from_secs(60) {
                    status_at = Instant::now();
                    if let Ok(v) = kick_channel(&slug).map_err(|_| ()).and_then(|r| r.into_json::<Value>().map_err(|_| ())) {
                        let key = self.key.clone();
                        let status = kick_live(&v);
                        self.with(|sh| sh.set_live(&key, status));
                    }
                }
                match ws.read() {
                    Ok(Message::Text(t)) => {
                        last_rx = Instant::now();
                        pinged = false;
                        let Ok(v) = serde_json::from_str::<Value>(t.as_str()) else { continue };
                        let ev = v["event"].as_str().unwrap_or("");
                        let data: Value = v["data"].as_str().and_then(|d| serde_json::from_str(d).ok()).unwrap_or_else(|| v["data"].clone());
                        match ev {
                            "pusher:ping" => {
                                let _ = ws.send(Message::Text(r#"{"event":"pusher:pong","data":{}}"#.into()));
                            }
                            "pusher_internal:subscription_succeeded" if !said => {
                                said = true;
                                backoff = Duration::from_secs(2);
                                let off = if live { "" } else { " They're offline right now, so it may be quiet." };
                                note_once(self, format!("Connected to {name}'s Kick chat.{off}"));
                                let key = self.key.clone();
                                self.with(|sh| sh.set_joined(&key, true));
                            }
                            "pusher:error" => {
                                let m = data["message"].as_str().unwrap_or("error").to_string();
                                note_once(self, format!("Kick chat said: {m}. Reconnecting…"));
                                break;
                            }
                            _ => {
                                let key = self.key.clone();
                                self.with(|sh| kick_event(sh, &key, ev, &data));
                            }
                        }
                    }
                    Ok(Message::Close(_)) => break,
                    Ok(_) => last_rx = Instant::now(),
                    Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                    Err(_) => break,
                }
                let quiet = last_rx.elapsed();
                if quiet > Duration::from_secs(100) && !pinged {
                    pinged = ws.send(Message::Text(r#"{"event":"pusher:ping","data":{}}"#.into())).is_ok();
                }
                if quiet > Duration::from_secs(160) {
                    break;
                }
            }
            let _ = ws.close(None);
            if self.wait(backoff) {
                return;
            }
            backoff = (backoff * 2).min(Duration::from_secs(60));
        }
    }
}

// ---------------- Twitch live status ----------------

/// Twitch's own web player key; twitch.tv sends it with every page view.
const TWITCH_WEB_CLIENT: &str = "kimne78kx3ncx6brgo4mv6wki5h1ko";

/// One thread checks every open Twitch channel: new tabs right away, then all of them about once a minute.
/// (Twitch chat itself doesn't say whether a channel is live or how many are watching.)
pub fn spawn_twitch_status(shared: Arc<Mutex<Shared>>, ctx: egui::Context) {
    let _ = std::thread::Builder::new().name("twitch-status".into()).spawn(move || {
        let mut last: Option<Instant> = None;
        let mut quiet_until = Instant::now();
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let (keys, unknown) = {
                let sh = shared.lock().unwrap();
                let twitch = sh.channels.iter().filter(|c| Platform::of(&c.name) == Platform::Twitch);
                let keys: Vec<String> = twitch.clone().map(|c| c.name.clone()).collect();
                (keys, twitch.into_iter().any(|c| c.live.is_none()))
            };
            let due = last.map_or(true, |t| t.elapsed() >= Duration::from_secs(60));
            if keys.is_empty() || Instant::now() < quiet_until || !(unknown || due) {
                continue;
            }
            last = Some(Instant::now());
            for chunk in keys.chunks(30) {
                match twitch_status(chunk) {
                    Some(got) => {
                        let mut sh = shared.lock().unwrap();
                        for (k, info) in got {
                            sh.set_live(&k, info);
                        }
                        drop(sh);
                        ctx.request_repaint();
                    }
                    // Twitch didn't answer: don't keep asking every two seconds
                    None => quiet_until = Instant::now() + Duration::from_secs(30),
                }
            }
        }
    });
}

fn twitch_status(keys: &[String]) -> Option<Vec<(String, LiveInfo)>> {
    let mut q = String::from("query {");
    for (i, k) in keys.iter().enumerate() {
        let login: String = k.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        q.push_str(&format!(" c{i}: user(login: \"{login}\") {{ stream {{ viewersCount title createdAt }} }}"));
    }
    q.push_str(" }");
    let v: Value = agent()
        .post("https://gql.twitch.tv/gql")
        .set("Client-Id", TWITCH_WEB_CLIENT)
        .send_json(json!({ "query": q }))
        .ok()?
        .into_json()
        .ok()?;
    let data = v.get("data")?;
    Some(
        keys.iter()
            .enumerate()
            .map(|(i, k)| {
                let s = &data[format!("c{i}")]["stream"];
                let info = if s.is_object() {
                    LiveInfo {
                        live: true,
                        viewers: s["viewersCount"].as_u64(),
                        title: s["title"].as_str().unwrap_or("").trim().to_string(),
                        since: s["createdAt"].as_str().and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()).map(|d| d.timestamp()),
                    }
                } else {
                    LiveInfo::default() // offline, or no such channel
                };
                (k.clone(), info)
            })
            .collect(),
    )
}
// ---------------- YouTube details ----------------

fn yt_get(url: &str) -> Result<String, String> {
    agent()
        .get(url)
        .set("Accept-Language", "en-US,en;q=0.9")
        .set("Cookie", "CONSENT=YES+1; SOCS=CAI")
        .call()
        .map_err(crate::net::err)?
        .into_string()
        .map_err(|e| e.to_string())
}

/// The video that's live on a channel's /live page, if any, with its title, start time and viewers.
fn yt_live_video(url: &str) -> Result<Option<(String, LiveInfo)>, String> {
    let html = yt_get(url)?;
    if !html.contains("\"isLiveNow\":true") {
        return Ok(None);
    }
    let Some(i) = html.find("<link rel=\"canonical\" href=\"https://www.youtube.com/watch?v=") else { return Ok(None) };
    let rest = &html[i + "<link rel=\"canonical\" href=\"https://www.youtube.com/watch?v=".len()..];
    let id: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    if id.len() != 11 {
        return Ok(None);
    }
    let info = LiveInfo {
        live: true,
        viewers: quoted_after(&html, "\"originalViewCount\":\"").and_then(|v| v.parse().ok()),
        title: quoted_after(&html, "<meta property=\"og:title\" content=\"").map(html_text).unwrap_or_default(),
        since: quoted_after(&html, "\"startTimestamp\":\"").and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map(|d| d.timestamp()),
    };
    Ok(Some((id, info)))
}

/// Viewers, title and whether it's still live, as YouTube's player refreshes them.
fn yt_status(video: &str, version: &str) -> Option<(Option<u64>, Option<String>, bool)> {
    let v: Value = agent()
        .post("https://www.youtube.com/youtubei/v1/updated_metadata?prettyPrint=false")
        .set("Origin", "https://www.youtube.com")
        .send_json(json!({"context": {"client": {"clientName": "WEB", "clientVersion": version, "hl": "en"}}, "videoId": video}))
        .ok()?
        .into_json()
        .ok()?;
    let mut viewers = None;
    let mut title = None;
    let mut live = true;
    for a in v["actions"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
        let r = &a["updateViewershipAction"]["viewCount"]["videoViewCountRenderer"];
        if !r.is_null() {
            viewers = r["originalViewCount"].as_str().and_then(|s| s.parse().ok()).or_else(|| {
                let s = r["viewCount"]["simpleText"].as_str()?;
                s.chars().filter(char::is_ascii_digit).collect::<String>().parse().ok()
            });
            if let Some(l) = r["isLive"].as_bool() {
                live = l;
            }
        }
        let t = &a["updateTitleAction"]["title"];
        if !t.is_null() {
            let s = runs_text(t);
            if !s.is_empty() {
                title = Some(s);
            }
        }
    }
    Some((viewers, title, live))
}

/// The few HTML escapes YouTube uses in page titles.
fn html_text(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&#39;", "'").replace("&#x27;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

fn quoted_after<'a>(s: &'a str, marker: &str) -> Option<&'a str> {
    let i = s.find(marker)? + marker.len();
    let rest = &s[i..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

/// The chat's first page: the "Live chat" (every message) continuation and the web client version.
fn yt_chat_start(video: &str) -> Result<Option<(String, String)>, String> {
    let html = yt_get(&format!("https://www.youtube.com/live_chat?is_popout=1&v={video}"))?;
    let version = quoted_after(&html, "\"INNERTUBE_CLIENT_VERSION\":\"").unwrap_or("2.20251201.00.00").to_string();
    // "Top chat" hides some messages; "Live chat" has them all.
    let cont = html
        .find("\"title\":\"Live chat\"")
        .and_then(|i| quoted_after(&html[i..], "\"continuation\":\""))
        .or_else(|| quoted_after(&html, "\"continuation\":\""));
    Ok(cont.map(|c| (c.to_string(), version)))
}

fn runs_text(v: &Value) -> String {
    if let Some(s) = v["simpleText"].as_str() {
        return s.to_string();
    }
    v["runs"].as_array().map_or(String::new(), |r| r.iter().filter_map(|x| x["text"].as_str().or_else(|| x["emoji"]["emojiId"].as_str())).collect())
}

/// A YouTube message's runs as text plus segments (custom emoji become images).
fn yt_body(runs: &Value) -> (String, Vec<Seg>) {
    let mut text = String::new();
    let mut segs = Vec::new();
    for r in runs["runs"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
        if let Some(t) = r["text"].as_str() {
            text.push_str(t);
            if let Some(url) = r["navigationEndpoint"]["urlEndpoint"]["url"].as_str() {
                segs.push(Seg::Link(t.to_string(), url.to_string()));
            } else {
                segs.extend(crate::model::plain_segs(t));
            }
        } else if let Some(e) = r.get("emoji") {
            let id = e["emojiId"].as_str().unwrap_or("");
            let custom = e["isCustomEmoji"].as_bool().unwrap_or(false);
            let thumbs = e["image"]["thumbnails"].as_array().map(Vec::as_slice).unwrap_or(&[]);
            match (custom, thumbs.last().and_then(|t| t["url"].as_str())) {
                (true, Some(url)) => {
                    let name = e["shortcuts"][0].as_str().unwrap_or(id).to_string();
                    text.push_str(&name);
                    let url: Arc<str> = url.into();
                    segs.push(Seg::Emote(Emote { name, url: url.clone(), big: url, source: "YouTube" }));
                }
                _ => {
                    text.push_str(id);
                    segs.push(Seg::Text(id.to_string()));
                }
            }
        }
    }
    (text, segs)
}

fn yt_badges(r: &Value) -> Vec<Badge> {
    let mut out = Vec::new();
    for b in r["authorBadges"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
        let b = &b["liveChatAuthorBadgeRenderer"];
        let tip = b["tooltip"].as_str().unwrap_or("").to_string();
        let (glyph, color, title) = match b["icon"]["iconType"].as_str() {
            Some("OWNER") => ("🎥", [0xe9, 0x19, 0x16], "Streamer".to_string()),
            Some("MODERATOR") => ("🛡", [0x5e, 0x84, 0xf1], "Moderator".to_string()),
            Some("VERIFIED") => ("✔", [0x99, 0x99, 0x99], "Verified".to_string()),
            _ if b.get("customThumbnail").is_some() => ("⭐", [0x2b, 0xa6, 0x40], if tip.is_empty() { "Member".into() } else { tip }),
            _ => continue,
        };
        out.push(Badge { glyph, color, title });
    }
    out
}

fn yt_author(r: &Value) -> (String, String, [u8; 3]) {
    let display = runs_text(&r["authorName"]);
    let chan = r["authorExternalChannelId"].as_str().unwrap_or("");
    let login = {
        let l = display.trim_start_matches('@').to_lowercase();
        if l.is_empty() { chan.to_lowercase() } else { l }
    };
    let color = util::hash_color(&login);
    (if display.is_empty() { login.clone() } else { display }, login, color)
}

fn yt_action(sh: &mut Shared, key: &str, a: &Value, quiet: bool, ids: &mut HashMap<String, String>) {
    if let Some(item) = a.get("addChatItemAction").map(|x| &x["item"]) {
        if let Some(r) = item.get("liveChatTextMessageRenderer") {
            let (display, login, color) = yt_author(r);
            if let Some(c) = r["authorExternalChannelId"].as_str() {
                ids.insert(c.to_string(), login.clone());
            }
            let (text, body) = yt_body(&r["message"]);
            let ms = r["timestampUsec"].as_str().and_then(|t| t.parse::<i64>().ok()).map(|u| u / 1000);
            let c = ChatIn {
                login,
                display,
                color,
                badges: yt_badges(r),
                time: util::fmt_time(ms),
                text,
                body,
                msg_id: r["id"].as_str().map(str::to_string),
                action: false,
                quiet,
            };
            sh.add_chat(key, c);
        } else if let Some(r) = item.get("liveChatPaidMessageRenderer").or_else(|| item.get("liveChatPaidStickerRenderer")) {
            let (display, login, color) = yt_author(r);
            let amount = runs_text(&r["purchaseAmountText"]);
            let sticker = item.get("liveChatPaidStickerRenderer").is_some();
            let title = format!("💰 {display} sent a Super {} · {amount}", if sticker { "Sticker" } else { "Chat" });
            let body = r.get("message").map(yt_body).filter(|(t, _)| !t.is_empty());
            sh.add_notice(key, title, body.is_some().then(|| (display.clone(), login.clone(), color)), body);
            if let (false, Some(v)) = (quiet, crate::money::parse(&amount)) {
                let v = sh.chaos.worth(v);
                sh.chaos_event(key, crate::chaos::Kind::Money, v, &display, &format!("sent {amount}"));
            }
        } else if let Some(r) = item.get("liveChatMembershipItemRenderer") {
            let (display, login, color) = yt_author(r);
            let what = [runs_text(&r["headerPrimaryText"]), runs_text(&r["headerSubtext"])].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
            let title = format!("⭐ {display}: {}", if what.is_empty() { "new member".to_string() } else { what });
            let body = r.get("message").map(yt_body).filter(|(t, _)| !t.is_empty());
            sh.add_notice(key, title, body.is_some().then(|| (display.clone(), login, color)), body);
            if !quiet {
                sh.chaos_event(key, crate::chaos::Kind::Sub, 1.0, &display, "became a member");
            }
        } else if let Some(r) = item.get("liveChatSponsorshipsGiftPurchaseAnnouncementRenderer") {
            let h = &r["header"]["liveChatSponsorshipsHeaderRenderer"];
            let (display, _, _) = yt_author(h);
            let title = format!("🎁 {display} {}", runs_text(&h["primaryText"]).trim_start_matches(&display).trim());
            let n = crate::money::number(&runs_text(&h["primaryText"])).unwrap_or(1.0);
            sh.add_notice(key, title, None, None);
            if !quiet {
                sh.chaos_event(key, crate::chaos::Kind::Gift, n, &display, &format!("gifted {n:.0} membership{}", if n == 1.0 { "" } else { "s" }));
            }
        }
    } else if let Some(id) = a["markChatItemAsDeletedAction"]["targetItemId"].as_str().or_else(|| a["removeChatItemAction"]["targetItemId"].as_str()) {
        sh.remove_msg(key, id);
    } else if let Some(c) = a["markChatItemsByAuthorAsDeletedAction"]["externalChannelId"].as_str().or_else(|| a["removeChatItemByAuthorAction"]["externalChannelId"].as_str()) {
        if let Some(login) = ids.get(c) {
            sh.remove_user(key, login);
        }
    }
}

// ---------------- Kick details ----------------

fn kick_channel(slug: &str) -> Result<ureq::Response, ureq::Error> {
    agent().get(&format!("https://kick.com/api/v2/channels/{slug}")).set("User-Agent", KICK_UA).set("Accept", "application/json").call()
}

/// Live status from Kick's channel info. Kick gives times as "2026-12-06 01:34:29", in UTC.
fn kick_live(info: &Value) -> LiveInfo {
    let s = &info["livestream"];
    if s.is_null() || s["is_live"].as_bool() == Some(false) {
        return LiveInfo::default();
    }
    let since = ["start_time", "created_at"].iter().find_map(|k| {
        let t = s[*k].as_str()?;
        chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%d %H:%M:%S").ok().map(|d| d.and_utc().timestamp())
    });
    LiveInfo { live: true, viewers: s["viewer_count"].as_u64(), title: s["session_title"].as_str().unwrap_or("").trim().to_string(), since }
}

/// Kick's chat server and key. Kick hands these out on request; if that fails, use the last known ones.
fn kick_pusher(channel_id: u64) -> (String, String) {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let body = json!({"client": {"id": format!("sniddl-{n:x}"), "type": "web"}, "capabilities": {"accepted_providers": [{"provider": "pusher"}]}});
    let got = agent()
        .post(&format!("https://web.kick.com/api/v1/realtime/channels/{channel_id}/chat/connection"))
        .set("User-Agent", KICK_UA)
        .set("Origin", "https://kick.com")
        .set("Accept", "application/json")
        .send_json(body)
        .ok()
        .and_then(|r| r.into_json::<Value>().ok());
    if let Some(v) = got {
        for c in v["data"]["connections"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
            if c["provider"] == "pusher" {
                if let (Some(k), Some(cl)) = (c["credentials"]["app_key"].as_str(), c["credentials"]["cluster"].as_str()) {
                    return (k.to_string(), cl.to_string());
                }
            }
        }
    }
    ("34bf7a0ff419a2a775b9".into(), "us2".into())
}

fn kick_badges(identity: &Value) -> Vec<Badge> {
    let mut out = Vec::new();
    for b in identity["badges"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
        let count = b["count"].as_u64();
        let (glyph, c, title): (&'static str, u32, String) = match b["type"].as_str().unwrap_or("") {
            "broadcaster" => ("🎥", 0xe91916, "Streamer".into()),
            "moderator" => ("🛡", 0x00ad03, "Moderator".into()),
            "vip" => ("💎", 0xe005b9, "VIP".into()),
            "og" => ("🏆", 0x2ab3d6, "OG".into()),
            "founder" => ("🏅", 0xd4a017, "Founder".into()),
            "verified" => ("✔", 0x53fc18, "Verified".into()),
            "staff" => ("🔧", 0x53fc18, "Kick staff".into()),
            "sub_gifter" => ("🎁", 0x8205b4, "Gift sub giver".into()),
            "subscriber" => ("⭐", 0x8205b4, match count {
                Some(n) => format!("Subscriber ({n} month{})", if n == 1 { "" } else { "s" }),
                None => "Subscriber".into(),
            }),
            _ => continue,
        };
        out.push(Badge { glyph, color: [(c >> 16) as u8, (c >> 8) as u8, c as u8], title });
    }
    out
}

/// Kick message text, with its [emote:ID:NAME] codes turned into emote images.
fn kick_body(sh: &Shared, key: &str, content: &str) -> (String, Vec<Seg>) {
    let mut text = String::new();
    let mut segs = Vec::new();
    let mut rest = content;
    while let Some(i) = rest.find("[emote:") {
        let (before, after) = rest.split_at(i);
        let Some(end) = after.find(']') else { break };
        let inner = &after[7..end];
        let mut parts = inner.splitn(2, ':');
        let (id, name) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            text.push_str(&after[..end + 1]);
            segs.extend(sh.text_segs(key, &format!("{before}{}", &after[..end + 1])));
            rest = &after[end + 1..];
            continue;
        }
        if !before.is_empty() {
            text.push_str(before);
            segs.extend(sh.text_segs(key, before));
        }
        text.push_str(name);
        let url: Arc<str> = format!("https://files.kick.com/emotes/{id}/fullsize").into();
        segs.push(Seg::Emote(Emote { name: name.to_string(), url: url.clone(), big: url, source: "Kick" }));
        rest = &after[end + 1..];
    }
    if !rest.is_empty() {
        text.push_str(rest);
        segs.extend(sh.text_segs(key, rest));
    }
    (text, segs)
}

fn kick_time(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s).ok().map(|t| t.timestamp_millis())
}

fn kick_event(sh: &mut Shared, key: &str, ev: &str, d: &Value) {
    match ev {
        "App\\Events\\ChatMessageEvent" => {
            let s = &d["sender"];
            let display = s["username"].as_str().unwrap_or("").to_string();
            if display.is_empty() {
                return;
            }
            let login = display.to_lowercase();
            let color = s["identity"]["color"].as_str().and_then(util::parse_hex).unwrap_or_else(|| util::hash_color(&login));
            let (mut text, mut body) = kick_body(sh, key, d["content"].as_str().unwrap_or(""));
            if d["type"] == "reply" {
                if let Some(to) = d["metadata"]["original_sender"]["username"].as_str() {
                    text = format!("@{to} {text}");
                    body.insert(0, Seg::Text(" ".into()));
                    body.insert(0, Seg::At(format!("@{to}")));
                }
            }
            let c = ChatIn {
                login,
                display,
                color,
                badges: kick_badges(&s["identity"]),
                time: util::fmt_time(d["created_at"].as_str().and_then(kick_time)),
                text,
                body,
                msg_id: d["id"].as_str().map(str::to_string),
                action: false,
                quiet: false,
            };
            sh.add_chat(key, c);
        }
        "App\\Events\\MessageDeletedEvent" => {
            if let Some(id) = d["message"]["id"].as_str() {
                sh.remove_msg(key, id);
            }
        }
        "App\\Events\\UserBannedEvent" => {
            if let Some(u) = d["user"]["username"].as_str() {
                sh.remove_user(key, &u.to_lowercase());
                let msg = if d["permanent"].as_bool() == Some(true) {
                    format!("{u} was banned from this chat.")
                } else {
                    match d["duration"].as_u64() {
                        Some(m) => format!("{u} was timed out for {}.", util::fmt_dur(m * 60)),
                        None => format!("{u} was timed out."),
                    }
                };
                sh.add_sys_key(key, msg);
            }
        }
        "App\\Events\\ChatroomClearEvent" => sh.add_sys_key(key, "A moderator cleared the chat.".into()),
        "App\\Events\\SubscriptionEvent" => {
            let u = d["username"].as_str().unwrap_or("Someone");
            let months = d["months"].as_u64().unwrap_or(1);
            sh.add_notice(key, format!("⭐ {u} subscribed{}", if months > 1 { format!(" for {months} months") } else { String::new() }), None, None);
            sh.chaos_event(key, crate::chaos::Kind::Sub, 1.0, u, "subscribed");
        }
        "App\\Events\\GiftedSubscriptionsEvent" => {
            let u = d["gifter_username"].as_str().unwrap_or("Someone");
            let n = d["gifted_usernames"].as_array().map_or(1, Vec::len);
            sh.add_notice(key, format!("🎁 {u} gifted {n} sub{}", if n == 1 { "" } else { "s" }), None, None);
            sh.chaos_event(key, crate::chaos::Kind::Gift, n as f64, u, &format!("gifted {n} sub{}", if n == 1 { "" } else { "s" }));
        }
        "App\\Events\\FollowersUpdated" => {
            // also sent on an unfollow, with "followed": false
            if let (Some(true), Some(u)) = (d["followed"].as_bool(), d["username"].as_str().filter(|u| !u.is_empty())) {
                if sh.chaos.first_follow(key, u) {
                    sh.chaos_event(key, crate::chaos::Kind::Follow, 1.0, u, "followed");
                }
            }
        }
        "App\\Events\\StreamHostEvent" => {
            let u = d["host_username"].as_str().unwrap_or("Someone");
            let n = d["number_viewers"].as_u64().unwrap_or(0);
            sh.add_notice(key, format!("🚀 {u} is hosting with {n} viewers"), None, None);
            sh.chaos_event(key, crate::chaos::Kind::Raid, n as f64, u, &format!("is hosting with {n}"));
        }
        _ => {}
    }
}
