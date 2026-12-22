//! The chat model shared by the IRC thread (writer) and the UI (reader).
use crate::irc::IrcMsg;
use crate::net::Job;
use crate::util::{self, Badge};
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const KEEP_LIVE: usize = 400; // lines kept while following live chat
pub const KEEP_PAUSED: usize = 3000; // lines kept while scrolled up reading

/// Every channel has a key: "xqc" (Twitch), "yt:@handle", "yt:v:VIDEOID", "yt:c:UC…" (YouTube),
/// "kick:name" (Kick), "tt:name" (TikTok), or ALL_KEY for the tab that combines every open chat.
pub const ALL_KEY: &str = "*all";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Platform {
    Twitch,
    YouTube,
    Kick,
    TikTok,
    All,
}

impl Platform {
    pub fn of(key: &str) -> Platform {
        if key == ALL_KEY {
            Platform::All
        } else if key.starts_with("yt:") {
            Platform::YouTube
        } else if key.starts_with("kick:") {
            Platform::Kick
        } else if key.starts_with("tt:") {
            Platform::TikTok
        } else {
            Platform::Twitch
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Platform::Twitch => "Twitch",
            Platform::YouTube => "YouTube",
            Platform::Kick => "Kick",
            Platform::TikTok => "TikTok",
            Platform::All => "All chats",
        }
    }
    pub fn glyph(self) -> &'static str {
        match self {
            Platform::Twitch => "T",
            Platform::YouTube => "▶",
            Platform::Kick => "K",
            Platform::TikTok => "♪",
            Platform::All => "∑",
        }
    }
    pub fn color(self) -> [u8; 3] {
        match self {
            Platform::Twitch => [0x91, 0x46, 0xff],
            Platform::YouTube => [0xff, 0x22, 0x22],
            Platform::Kick => [0x53, 0xfc, 0x18],
            Platform::TikTok => [0xfe, 0x2c, 0x55],
            Platform::All => [0x8a, 0x8f, 0x98],
        }
    }
}

/// The name shown for a channel key: "yt:@lofigirl" -> "@lofigirl", "kick:xqc" -> "xqc", "tt:name" -> "@name".
pub fn short_name(key: &str) -> String {
    if key == ALL_KEY {
        return "All chats".into();
    }
    if let Some(v) = key.strip_prefix("yt:v:") {
        return format!("video {v}");
    }
    if let Some(c) = key.strip_prefix("yt:c:") {
        return format!("channel {}", &c[..c.len().min(10)]);
    }
    if let Some(t) = key.strip_prefix("tt:") {
        return format!("@{t}");
    }
    key.strip_prefix("yt:").or_else(|| key.strip_prefix("kick:")).unwrap_or(key).to_string()
}

/// A chat message from any platform, ready to add to a channel.
pub struct ChatIn {
    pub login: String,
    pub display: String,
    pub color: [u8; 3],
    pub badges: Vec<Badge>,
    pub time: String,
    pub text: String,
    pub body: Vec<Seg>,
    pub msg_id: Option<String>,
    pub action: bool,
    pub quiet: bool, // older messages shown on joining: no sound
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Conn {
    Connecting,
    Online,
    Offline,
}

#[derive(Clone)]
pub struct EmoteDef {
    pub url: Arc<str>,
    pub big: Arc<str>,
    pub source: &'static str,
}

#[derive(Clone)]
pub struct Emote {
    pub name: String,
    pub url: Arc<str>,
    pub big: Arc<str>,
    pub source: &'static str,
}

pub enum Seg {
    Text(String),
    Link(String, String),
    At(String),
    Emote(Emote),
}

pub type Body = Arc<Vec<Seg>>;

#[derive(Clone)]
pub enum LineKind {
    Chat {
        time: String,
        badges: Vec<Badge>,
        display: String,
        login_note: Option<String>,
        color: [u8; 3],
        action: bool,
        body: Body,
    },
    Notice {
        title: String,
        who: Option<(String, String, [u8; 3])>,
        body: Option<Body>,
    },
    Sys(String),
}

#[derive(Clone)]
pub struct Line {
    pub uid: u64,
    /// In the combined tab: the channel key the line came from.
    pub from: Option<Arc<str>>,
    pub kind: LineKind,
    pub msg_id: Option<String>,
    pub login: String,
    pub search: String,
    pub text_lower: String,
    pub removed: bool,
    pub mention: bool,
    pub hl: bool,
    pub height: f32,
}

pub struct UserInfo {
    pub display: String,
    pub color: [u8; 3],
    pub badges: Option<String>,
    pub months: Option<String>,
    pub msgs: VecDeque<(String, Body)>,
    pub last_seen: Instant,
}

/// Whether a channel is streaming, from the platform's own site. Refreshed about once a minute.
#[derive(Clone, Default, PartialEq)]
pub struct LiveInfo {
    pub live: bool,
    pub viewers: Option<u64>,
    pub title: String,
    pub since: Option<i64>, // when the stream started, in Unix seconds
}

pub struct Channel {
    pub name: String,
    pub live: Option<LiveInfo>, // None until the first check
    pub lines: VecDeque<Line>,
    pub emotes: HashMap<String, EmoteDef>,
    pub users: HashMap<String, UserInfo>,
    pub room_id: Option<String>,
    pub joined: bool,
    pub join_at: Option<Instant>,
    pub mode_shown: bool,
    pub unread: u32,
    pub mention: bool,
    pub at_bottom: bool,
    pub new_count: u32,
    pub jump: bool,
    pub last_off: f32,
    // how busy the chat is, for sound alerts
    times: VecDeque<Instant>, // messages in the last minute
    pub rate: u32,            // messages a minute
    pub chatters: u32,        // people who chatted in the last 5 minutes
    stats_at: Option<Instant>,
    last_sound: Option<Instant>,
}

impl Channel {
    fn new(name: String) -> Self {
        Self {
            name,
            live: None,
            lines: VecDeque::new(),
            emotes: HashMap::new(),
            users: HashMap::new(),
            room_id: None,
            joined: false,
            join_at: None,
            mode_shown: false,
            unread: 0,
            mention: false,
            at_bottom: true,
            new_count: 0,
            jump: false,
            last_off: 0.0,
            times: VecDeque::new(),
            rate: 0,
            chatters: 0,
            stats_at: None,
            last_sound: None,
        }
    }
}

impl Channel {
    /// Keeps `rate` and `chatters` current, and forgets people who left long ago
    /// (otherwise a big chat's list of people would grow all day).
    pub fn update_stats(&mut self) {
        let now = Instant::now();
        while self.times.front().is_some_and(|t| now - *t > Duration::from_secs(60)) {
            self.times.pop_front();
        }
        self.rate = self.times.len() as u32;
        if self.stats_at.is_some_and(|t| now - t < Duration::from_secs(5)) {
            return;
        }
        self.stats_at = Some(now);
        self.users.retain(|_, u| now - u.last_seen < Duration::from_secs(30 * 60));
        self.chatters = self.users.values().filter(|u| now - u.last_seen < Duration::from_secs(5 * 60)).count() as u32;
    }

    /// How busy the chat is, in "people chatting". Right after joining, the count of people
    /// is still low, so a fast stream of messages counts too: messages in the last
    /// 10 seconds, as a rate a minute, divided by 3.
    pub fn busyness(&self) -> u32 {
        let now = Instant::now();
        let recent = self.times.iter().rev().take_while(|t| now - **t < Duration::from_secs(10)).count() as u32;
        self.chatters.max(recent * 6 / 3)
    }
}

/// How sound alerts thin out when a chat gets busy.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    Auto,      // fewer sounds the more people are chatting
    Every,     // a sound for every message
    Fewer,     // at most 10 a minute per channel
    MuchFewer, // at most 3 a minute per channel
}

/// Most "any message" sounds a minute for one channel; None means every message.
pub fn busy_limit(busy: Busy, chatters: u32) -> Option<u32> {
    match busy {
        Busy::Every => None,
        Busy::Fewer => Some(10),
        Busy::MuchFewer => Some(3),
        Busy::Auto => match chatters {
            0..=14 => None,
            15..=49 => Some(20),
            50..=199 => Some(10),
            200..=999 => Some(5),
            _ => Some(3),
        },
    }
}

/// Volume factor for "softer in busy chats": full volume up to 15 people chatting,
/// easing down to half at 1000 or more.
pub fn softness(chatters: u32) -> f32 {
    let x = ((chatters.max(1) as f32 / 15.0).log10() / (1000.0f32 / 15.0).log10()).clamp(0.0, 1.0);
    1.0 - 0.5 * x
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SoundWhen {
    Off,
    Mentions,
    Highlights,
    All,
}

#[derive(Clone)]
pub struct ChatCfg {
    pub username: String,
    pub highlights: Vec<String>,
    pub highlight_users: Vec<String>,
    pub hidden_users: Vec<String>,
    pub sound_when: SoundWhen,
    pub sound: String,
    pub volume: f32,
    pub muted: bool,
    pub busy: Busy,
    pub softer: bool,
    pub muted_channels: Vec<String>,
}

pub struct Shared {
    pub channels: Vec<Channel>,
    pub active: Option<String>,
    pub global_emotes: HashMap<String, EmoteDef>,
    pub cfg: ChatCfg,
    pub conn: Conn,
    /// The Chaos Keys add-on
    pub chaos: crate::chaos::Engine,
    /// The streamer's own Twitch account, if they connected it
    pub twitch: crate::twitch::Twitch,
    follows: Vec<Instant>,
    was_online: bool,
    last_alert: Option<Instant>,
    next_uid: u64,
    jobs: Sender<Job>,
}

fn twitch_emote(id: &str, size: &str) -> Arc<str> {
    format!("https://static-cdn.jtvnw.net/emoticons/v2/{id}/default/dark/{size}").into()
}

impl Shared {
    pub fn new(jobs: Sender<Job>) -> Self {
        Self {
            channels: Vec::new(),
            active: None,
            global_emotes: HashMap::new(),
            cfg: ChatCfg {
                username: String::new(),
                highlights: Vec::new(),
                highlight_users: Vec::new(),
                hidden_users: Vec::new(),
                sound_when: SoundWhen::Mentions,
                sound: "chime".into(),
                volume: 0.6,
                muted: false,
                busy: Busy::Auto,
                softer: true,
                muted_channels: Vec::new(),
            },
            conn: Conn::Connecting,
            chaos: crate::chaos::Engine::new(),
            twitch: crate::twitch::Twitch::new(),
            follows: Vec::new(),
            was_online: false,
            last_alert: None,
            next_uid: 1,
            jobs,
        }
    }

    pub fn idx(&self, name: &str) -> Option<usize> {
        self.channels.iter().position(|c| c.name == name)
    }

    /// Returns true when the channel is new.
    pub fn open(&mut self, name: &str) -> bool {
        if self.idx(name).is_some() {
            return false;
        }
        let mut ch = Channel::new(name.to_string());
        let plat = Platform::of(name);
        if self.conn == Conn::Online || plat != Platform::Twitch {
            ch.join_at = Some(Instant::now());
        }
        if plat == Platform::All {
            ch.joined = true;
            self.channels.insert(0, ch); // the combined tab comes first
        } else {
            self.channels.push(ch);
        }
        true
    }

    /// Removes a channel and returns the one that should become active, if any.
    pub fn close(&mut self, name: &str) -> Option<String> {
        let i = self.idx(name)?;
        self.channels.remove(i);
        if self.active.as_deref() == Some(name) {
            self.active = None;
            return self.channels.get(i.min(self.channels.len().saturating_sub(1))).map(|c| c.name.clone());
        }
        self.active.clone()
    }

    pub fn select(&mut self, name: &str) {
        if let Some(i) = self.idx(name) {
            let ch = &mut self.channels[i];
            ch.unread = 0;
            ch.mention = false;
            self.active = Some(name.to_string());
        }
    }

    pub fn on_connecting(&mut self) {
        if self.conn != Conn::Online {
            self.conn = Conn::Connecting;
        }
    }

    pub fn on_disconnected(&mut self) {
        let was = self.conn == Conn::Online;
        self.conn = Conn::Offline;
        if was {
            for i in 0..self.channels.len() {
                if Platform::of(&self.channels[i].name) != Platform::Twitch {
                    continue;
                }
                self.channels[i].joined = false;
                self.add_sys(i, "Lost connection — reconnecting…".into());
            }
        }
    }

    fn uid(&mut self) -> u64 {
        self.next_uid += 1;
        self.next_uid
    }

    pub fn handle(&mut self, m: &IrcMsg) {
        if m.command == "001" {
            self.conn = Conn::Online;
            self.was_online = true;
            for ch in self.channels.iter_mut().filter(|c| Platform::of(&c.name) == Platform::Twitch) {
                ch.join_at = Some(Instant::now());
            }
            return;
        }
        let Some(i) = m.channel().and_then(|c| self.idx(c)) else { return };
        match m.command.as_str() {
            "PRIVMSG" => self.on_privmsg(i, m),
            "USERNOTICE" => self.on_usernotice(i, m),
            "ROOMSTATE" => self.on_roomstate(i, m),
            "CLEARCHAT" => self.on_clearchat(i, m),
            "CLEARMSG" => {
                if let Some(id) = m.tag("target-msg-id") {
                    let key = self.channels[i].name.clone();
                    self.remove_msg(&key, id);
                }
            }
            "NOTICE" => {
                let t = m.params.get(1).cloned().unwrap_or_else(|| "Notice from Twitch".into());
                self.add_sys(i, t);
            }
            _ => {}
        }
    }

    /// Text with links, @names and the third-party emotes known for this channel.
    pub fn text_segs(&self, key: &str, text: &str) -> Vec<Seg> {
        let empty = HashMap::new();
        let ch = self.idx(key).map_or(&empty, |i| &self.channels[i].emotes);
        let mut out = Vec::new();
        append_text(&mut out, text, ch, &self.global_emotes);
        out
    }

    fn body(&self, i: usize, text: &str, emotes_tag: Option<&str>) -> Body {
        Arc::new(build_body(text, emotes_tag, &self.channels[i].emotes, &self.global_emotes))
    }

    fn on_privmsg(&mut self, i: usize, m: &IrcMsg) {
        let login = m.login();
        let mut text = m.params.get(1).cloned().unwrap_or_default();
        let mut action = false;
        if text.starts_with("\u{1}ACTION ") && text.ends_with('\u{1}') && text.len() >= 9 {
            action = true;
            text = text[8..text.len() - 1].to_string();
        }
        let display = m.tag("display-name").unwrap_or(&login).to_string();
        let color = m.tag("color").and_then(util::parse_hex).unwrap_or_else(|| util::hash_color(&login));
        let time = util::fmt_time(m.tag("tmi-sent-ts").and_then(|t| t.parse().ok()));
        let months = util::sub_months(m.tag("badge-info"));
        let body = build_body(&text, m.tag("emotes"), &self.channels[i].emotes, &self.global_emotes);
        let badges = util::parse_badges(m.tag("badges"), months.as_deref());
        let c = ChatIn { login, display, color, badges, time, text, body, msg_id: m.tag("id").map(str::to_string), action, quiet: false };
        let (bits, who, said) = (m.tag("bits").and_then(|b| b.parse::<f64>().ok()), c.display.clone(), c.text.clone());
        self.add_chat_at(i, c);
        if let Some(u) = self.channels[i].users.get_mut(&m.login()) {
            u.badges = m.tag("badges").map(str::to_string);
            u.months = months;
        }
        let key = self.channels[i].name.clone();
        if let Some(bits) = bits {
            self.chaos_event(&key, crate::chaos::Kind::Bits, bits, &who, &format!("cheered {bits:.0} bits"));
        } else if let Some((tipper, amount)) = self.chaos.tip(&m.login(), &said) {
            self.chaos_event(&key, crate::chaos::Kind::Money, self.chaos.worth(amount), &tipper, &format!("tipped {amount}"));
        } else if let Some(follower) = self.chaos.follow(&m.login(), &said) {
            // straight from Twitch is quicker and surer than a bot's word
            if !self.twitch.covers(&key) && self.chaos.first_follow(&key, &follower) {
                self.chaos_event(&key, crate::chaos::Kind::Follow, 1.0, &follower, "followed");
            }
        }
    }

    /// Something a Chaos Keys rule can react to happened in this channel. When a rule matches,
    /// a line in chat says so: here if its keys have to wait, or once they're pressed.
    pub fn chaos_event(&mut self, key: &str, kind: crate::chaos::Kind, amount: f64, who: &str, what: &str) {
        self.chaos_run(key, kind, amount, "", &format!("{who} {what}"));
    }

    fn chaos_run(&mut self, key: &str, kind: crate::chaos::Kind, amount: f64, reward: &str, what: &str) {
        if let Some(title) = self.chaos.event(key, kind, amount, reward, what) {
            self.add_notice(key, title, None, None);
        }
    }

    /// Twitch says someone followed the signed-in channel.
    pub fn twitch_follow(&mut self, key: &str, login: &str, name: &str) {
        if !self.chaos.first_follow(key, login) {
            return;
        }
        // a wave of fake followers doesn't get to bury the chat
        let now = Instant::now();
        self.follows.retain(|t| now - *t < Duration::from_secs(10));
        if self.follows.len() < 10 {
            self.follows.push(now);
            self.add_notice(key, format!("💜 {name} followed"), None, None);
        }
        self.chaos_run(key, crate::chaos::Kind::Follow, 1.0, "", &format!("{name} followed"));
    }

    /// Twitch says someone spent channel points in the signed-in channel.
    pub fn twitch_redeem(&mut self, key: &str, name: &str, r: &crate::twitch::Reward) {
        self.add_notice(key, format!("✨ {name} redeemed {} ({} points)", r.title, r.cost), None, None);
        self.chaos_run(key, crate::chaos::Kind::Points, r.cost as f64, &r.id, &format!("{name} redeemed {}", r.title));
    }

    /// Lines from the key presser: what it pressed, or why it didn't.
    pub fn chaos_reports(&mut self) {
        let lines = std::mem::take(&mut *self.chaos.ctl.reports.lock().unwrap());
        for (key, title) in lines {
            self.add_notice(&key, title, None, None);
        }
    }

    /// Adds a chat message from any platform to the channel with this key.
    pub fn add_chat(&mut self, key: &str, c: ChatIn) {
        if let Some(i) = self.idx(key) {
            self.add_chat_at(i, c);
        }
    }

    fn add_chat_at(&mut self, i: usize, c: ChatIn) {
        let ChatIn { login, display, color, badges, time, text, body, msg_id, action, quiet } = c;
        let body: Body = Arc::new(body);
        let ch = &mut self.channels[i];
        ch.joined = true;
        let u = ch.users.entry(login.clone()).or_insert_with(|| UserInfo {
            display: display.clone(),
            color,
            badges: None,
            months: None,
            msgs: VecDeque::new(),
            last_seen: Instant::now(),
        });
        u.last_seen = Instant::now();
        u.display = display.clone();
        u.color = color;
        u.msgs.push_back((time.clone(), body.clone()));
        if u.msgs.len() > 50 {
            u.msgs.pop_front();
        }
        if !quiet {
            ch.times.push_back(Instant::now());
        }
        ch.update_stats();

        if self.cfg.hidden_users.iter().any(|h| *h == login) {
            return;
        }
        let lt = text.to_lowercase();
        let mention = util::is_mention(&lt, &login, &self.cfg.username);
        let hl = !mention && self.is_hl(&login, &lt);
        let login_note = (display.to_lowercase() != login && !display.starts_with('@')).then(|| format!(" ({login})"));
        let uid = self.uid();
        let line = Line {
            uid,
            from: None,
            kind: LineKind::Chat { time, badges, display: display.clone(), login_note, color, action, body },
            msg_id,
            search: format!("{display} {login} {text}").to_lowercase(),
            text_lower: lt,
            login,
            removed: false,
            mention,
            hl,
            height: 0.0,
        };
        self.push(i, line);
        if !quiet {
            self.alert(i, if mention { 3 } else if hl { 2 } else { 1 });
        }
    }

    /// Adds an event line (Super Chat, membership, sub…) from YouTube or Kick.
    pub fn add_notice(&mut self, key: &str, title: String, who: Option<(String, String, [u8; 3])>, text: Option<(String, Vec<Seg>)>) {
        let Some(i) = self.idx(key) else { return };
        let login = who.as_ref().map(|w| w.1.clone()).unwrap_or_default();
        let (text_s, body) = match text {
            Some((t, b)) => (t, Some(Arc::new(b))),
            None => (String::new(), None),
        };
        let uid = self.uid();
        let line = Line {
            uid,
            from: None,
            search: format!("{title} {text_s} {login}").to_lowercase(),
            text_lower: text_s.to_lowercase(),
            kind: LineKind::Notice { title, who, body },
            msg_id: None,
            login,
            removed: false,
            mention: false,
            hl: false,
            height: 0.0,
        };
        self.push(i, line);
    }

    pub fn add_sys_key(&mut self, key: &str, text: String) {
        if let Some(i) = self.idx(key) {
            self.add_sys(i, text);
        }
    }

    pub fn set_live(&mut self, key: &str, info: LiveInfo) {
        if let Some(i) = self.idx(key) {
            self.channels[i].live = Some(info);
        }
    }

    pub fn set_joined(&mut self, key: &str, joined: bool) {
        if let Some(i) = self.idx(key) {
            self.channels[i].joined = joined;
        }
    }

    /// Marks one message as removed by a moderator, here and in the combined tab.
    pub fn remove_msg(&mut self, key: &str, id: &str) {
        for ch in self.channels.iter_mut().filter(|c| c.name == key || c.name == ALL_KEY) {
            for l in ch.lines.iter_mut().filter(|l| l.msg_id.as_deref() == Some(id)) {
                l.removed = true;
            }
        }
    }

    /// Marks everything one person said as removed (timeout or ban), here and in the combined tab.
    pub fn remove_user(&mut self, key: &str, login: &str) {
        for ch in self.channels.iter_mut() {
            let all = ch.name == ALL_KEY;
            if ch.name != key && !all {
                continue;
            }
            for l in ch.lines.iter_mut() {
                if l.login == login && matches!(l.kind, LineKind::Chat { .. }) && (!all || l.from.as_deref() == Some(key)) {
                    l.removed = true;
                }
            }
        }
    }

    fn is_hl(&self, login: &str, lower_text: &str) -> bool {
        self.cfg.highlight_users.iter().any(|u| u == login) || self.cfg.highlights.iter().any(|w| !w.is_empty() && lower_text.contains(w.as_str()))
    }

    fn on_usernotice(&mut self, i: usize, m: &IrcMsg) {
        let kind = m.tag("msg-id").unwrap_or("");
        let icon = match kind {
            "sub" | "resub" => "⭐",
            "subgift" | "submysterygift" | "anonsubgift" | "giftpaidupgrade" => "🎁",
            "raid" => "🚀",
            "announcement" => "📣",
            "bitsbadgetier" => "💠",
            "primepaidupgrade" => "👑",
            _ => "✨",
        };
        let sys = m.tag("system-msg");
        let title = if kind == "announcement" && sys.is_none() {
            format!("📣 Announcement from {}", m.tag("display-name").unwrap_or("a moderator"))
        } else {
            format!("{icon} {}", sys.unwrap_or(if kind.is_empty() { "Event" } else { kind }))
        };
        let login = m.tag("login").unwrap_or("").to_string();
        let text = m.params.get(1).cloned();
        let (who, body) = match &text {
            Some(t) => {
                let color = m.tag("color").and_then(util::parse_hex).unwrap_or_else(|| util::hash_color(&login));
                let disp = m.tag("display-name").unwrap_or(&login).to_string();
                (Some((disp, login.clone(), color)), Some(self.body(i, t, m.tag("emotes"))))
            }
            None => (None, None),
        };
        let uid = self.uid();
        let line = Line {
            uid,
            from: None,
            kind: LineKind::Notice { title, who, body },
            msg_id: None,
            search: format!("{} {} {}", sys.unwrap_or(""), text.as_deref().unwrap_or(""), login).to_lowercase(),
            text_lower: text.as_deref().unwrap_or("").to_lowercase(),
            login,
            removed: false,
            mention: false,
            hl: false,
            height: 0.0,
        };
        self.push(i, line);

        use crate::chaos::Kind;
        let key = self.channels[i].name.clone();
        let who = m.tag("display-name").or(m.tag("login")).unwrap_or("Someone").to_string();
        let count = |tag: &str| m.tag(tag).and_then(|v| v.parse::<u32>().ok());
        match kind {
            "sub" | "resub" => self.chaos_event(&key, Kind::Sub, 1.0, &who, "subscribed"),
            "submysterygift" | "subgift" | "anonsubgift" => {
                let mass = if kind == "submysterygift" { Some(count("msg-param-mass-gift-count").unwrap_or(1)) } else { None };
                let gifter = m.tag("login").unwrap_or("").to_string();
                if let Some(n) = self.chaos.gift(&gifter, mass) {
                    self.chaos_event(&key, Kind::Gift, n as f64, &who, &format!("gifted {n} sub{}", if n == 1 { "" } else { "s" }));
                }
            }
            "raid" => {
                let n = count("msg-param-viewerCount").unwrap_or(0);
                self.chaos_event(&key, Kind::Raid, n as f64, &who, &format!("raided with {n}"));
            }
            _ => {}
        }
    }

    fn on_roomstate(&mut self, i: usize, m: &IrcMsg) {
        let ch = &mut self.channels[i];
        ch.joined = true;
        if ch.room_id.is_none() {
            if let Some(id) = m.tag("room-id") {
                ch.room_id = Some(id.to_string());
                let _ = self.jobs.send(Job::ChannelEmotes { channel: ch.name.clone(), room_id: id.to_string() });
            }
        }
        let mut modes = Vec::new();
        if m.tag("emote-only") == Some("1") {
            modes.push("emote-only".to_string());
        }
        if m.tag("subs-only") == Some("1") {
            modes.push("subscribers-only".to_string());
        }
        if m.tag("followers-only").map_or(false, |v| v != "-1") {
            modes.push("followers-only".to_string());
        }
        if let Some(s) = m.tag("slow").filter(|s| *s != "0") {
            modes.push(format!("slow mode ({s}s)"));
        }
        let ch = &mut self.channels[i];
        if !modes.is_empty() && !ch.mode_shown {
            ch.mode_shown = true;
            self.add_sys(i, format!("This chat is in {} mode.", modes.join(", ")));
        }
    }

    fn on_clearchat(&mut self, i: usize, m: &IrcMsg) {
        let Some(target) = m.params.get(1).cloned() else {
            self.add_sys(i, "A moderator cleared the chat.".into());
            return;
        };
        let key = self.channels[i].name.clone();
        self.remove_user(&key, &target);
        let msg = match m.tag("ban-duration").and_then(|d| d.parse::<u64>().ok()) {
            Some(d) => format!("{target} was timed out for {}.", util::fmt_dur(d)),
            None => format!("{target} was banned from this chat."),
        };
        self.add_sys(i, msg);
    }

    pub fn add_sys(&mut self, i: usize, text: String) {
        let uid = self.uid();
        let line = Line {
            uid,
            from: None,
            search: text.to_lowercase(),
            kind: LineKind::Sys(text),
            msg_id: None,
            login: String::new(),
            text_lower: String::new(),
            removed: false,
            mention: false,
            hl: false,
            height: 0.0,
        };
        self.push(i, line);
    }

    fn push(&mut self, i: usize, line: Line) {
        // The combined tab gets a copy of every chat message and event from the other tabs.
        if self.channels[i].name != ALL_KEY && !matches!(line.kind, LineKind::Sys(_)) {
            if let Some(a) = self.idx(ALL_KEY) {
                let mut copy = line.clone();
                copy.uid = self.uid();
                copy.from = Some(self.channels[i].name.as_str().into());
                copy.height = 0.0;
                self.push_one(a, copy);
            }
        }
        self.push_one(i, line);
    }

    fn push_one(&mut self, i: usize, line: Line) {
        let is_active = self.active.as_deref() == Some(self.channels[i].name.as_str());
        let ch = &mut self.channels[i];
        let mention = line.mention;
        ch.lines.push_back(line);
        let limit = if ch.at_bottom { KEEP_LIVE } else { KEEP_PAUSED };
        while ch.lines.len() > limit {
            ch.lines.pop_front();
        }
        if is_active {
            if !ch.at_bottom {
                ch.new_count += 1;
            }
        } else {
            ch.unread += 1;
            ch.mention |= mention;
        }
    }

    /// level: 1 = any message, 2 = highlighted, 3 = mentions you
    fn alert(&mut self, i: usize, level: u8) {
        let c = &self.cfg;
        if c.muted || c.sound_when == SoundWhen::Off {
            return;
        }
        if level == 1 && c.sound_when != SoundWhen::All {
            return;
        }
        if level == 2 && c.sound_when == SoundWhen::Mentions {
            return;
        }
        let ch = &self.channels[i];
        if c.muted_channels.iter().any(|m| *m == ch.name) {
            return;
        }
        let now = Instant::now();
        // closer than this, sounds would cut each other off
        if self.last_alert.is_some_and(|t| now - t < Duration::from_millis(250)) {
            return;
        }
        // Plain messages thin out in busy chats; mentions and highlights always play.
        let busy = ch.busyness();
        if level == 1 {
            if let Some(per_min) = busy_limit(c.busy, busy) {
                let gap = Duration::from_millis(60_000 / per_min.max(1) as u64);
                if ch.last_sound.is_some_and(|t| now - t < gap) {
                    return;
                }
            }
        }
        let volume = if c.softer && level == 1 { c.volume * softness(busy) } else { c.volume };
        if cfg!(debug_assertions) && std::env::var_os("SNIDDL_TRACE").is_some() {
            eprintln!("{:?} {} level {level} volume {volume:.2} chatters {} busy {busy} rate {}", now, ch.name, ch.chatters, ch.rate);
        }
        self.last_alert = Some(now);
        self.channels[i].last_sound = Some(now);
        crate::sound::play(&self.cfg.sound, volume);
    }

    /// Re-apply highlight words/people after settings change.
    pub fn rehighlight(&mut self) {
        let cfg = self.cfg.clone();
        for ch in &mut self.channels {
            for l in &mut ch.lines {
                if l.mention || !matches!(l.kind, LineKind::Chat { .. }) {
                    continue;
                }
                l.hl = cfg.highlight_users.iter().any(|u| *u == l.login)
                    || cfg.highlights.iter().any(|w| !w.is_empty() && l.text_lower.contains(w.as_str()));
            }
        }
    }

    pub fn apply_hidden(&mut self) {
        let hidden = self.cfg.hidden_users.clone();
        for ch in &mut self.channels {
            ch.lines.retain(|l| !(matches!(l.kind, LineKind::Chat { .. }) && hidden.contains(&l.login)));
        }
    }

    pub fn add_emotes(&mut self, channel: Option<&str>, list: Vec<(String, EmoteDef)>) {
        let map = match channel {
            None => &mut self.global_emotes,
            Some(c) => match self.channels.iter_mut().find(|ch| ch.name == c) {
                Some(ch) => &mut ch.emotes,
                None => return,
            },
        };
        map.extend(list);
    }
}

/// Text with links and @names picked out, and no emotes.
pub fn plain_segs(text: &str) -> Vec<Seg> {
    let none = HashMap::new();
    let mut out = Vec::new();
    append_text(&mut out, text, &none, &none);
    out
}

pub fn build_body(text: &str, emotes_tag: Option<&str>, ch: &HashMap<String, EmoteDef>, global: &HashMap<String, EmoteDef>) -> Vec<Seg> {
    let chars: Vec<char> = text.chars().collect(); // Twitch emote positions count Unicode code points
    let mut ranges: Vec<(usize, usize, &str)> = Vec::new();
    if let Some(tag) = emotes_tag {
        for part in tag.split('/') {
            let Some((id, pos)) = part.split_once(':') else { continue };
            for r in pos.split(',') {
                if let Some((s, e)) = r.split_once('-') {
                    if let (Ok(s), Ok(e)) = (s.parse::<usize>(), e.parse::<usize>()) {
                        ranges.push((s, e, id));
                    }
                }
            }
        }
        ranges.sort_by_key(|r| r.0);
    }
    let mut out = Vec::new();
    let mut i = 0;
    for (s, e, id) in ranges {
        if s < i || e >= chars.len() || e < s {
            continue;
        }
        if s > i {
            append_text(&mut out, &chars[i..s].iter().collect::<String>(), ch, global);
        }
        out.push(Seg::Emote(Emote {
            name: chars[s..=e].iter().collect(),
            url: twitch_emote(id, "1.0"),
            big: twitch_emote(id, "3.0"),
            source: "Twitch",
        }));
        i = e + 1;
    }
    if i < chars.len() {
        append_text(&mut out, &chars[i..].iter().collect::<String>(), ch, global);
    }
    out
}

fn append_text(out: &mut Vec<Seg>, text: &str, ch: &HashMap<String, EmoteDef>, global: &HashMap<String, EmoteDef>) {
    let mut buf = String::new();
    let flush = |buf: &mut String, out: &mut Vec<Seg>| {
        if !buf.is_empty() {
            out.push(Seg::Text(std::mem::take(buf)));
        }
    };
    let mut rest = text;
    while !rest.is_empty() {
        let ws = rest.chars().next().map_or(false, char::is_whitespace);
        let end = rest.find(|c: char| c.is_whitespace() != ws).unwrap_or(rest.len());
        let (tok, r) = rest.split_at(end);
        rest = r;
        if ws {
            buf.push_str(tok);
            continue;
        }
        if let Some(em) = ch.get(tok).or_else(|| global.get(tok)) {
            flush(&mut buf, out);
            out.push(Seg::Emote(Emote { name: tok.to_string(), url: em.url.clone(), big: em.big.clone(), source: em.source }));
        } else if let Some(url) = util::link_url(tok) {
            flush(&mut buf, out);
            out.push(Seg::Link(tok.to_string(), url));
        } else if tok.len() > 1 && tok.starts_with('@') && tok[1..].starts_with(|c: char| c.is_alphanumeric() || c == '_') {
            flush(&mut buf, out);
            out.push(Seg::At(tok.to_string()));
        } else {
            buf.push_str(tok);
        }
    }
    flush(&mut buf, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chaos::{Cfg, Kind, Rule};

    /// Real Twitch chat lines, all the way to the presses they queue. (Tests press nothing.)
    #[test]
    fn chat_lines_reach_chaos_keys() {
        let (jobs, _rx) = std::sync::mpsc::channel();
        let mut sh = Shared::new(jobs);
        sh.open("me");
        let mut cfg = Cfg { enabled: true, channels: vec!["me".into()], ..Cfg::default() };
        cfg.add_game();
        let rule = |id, name: &str, kind, min| Rule { id, name: name.into(), kind, min, vk: 0x87, key: "F24".into(), cooldown: 10, ..Rule::default() };
        cfg.games[0].rules = vec![rule(1, "drop", Kind::Money, 5.0), rule(2, "nade", Kind::Bits, 100.0)];
        sh.chaos.set_cfg(cfg);
        let queued = |sh: &Shared| sh.chaos.ctl.queue.lock().unwrap().jobs.iter().filter_map(|j| j.report.clone()).map(|r| r.1).collect::<Vec<_>>();
        let say = |sh: &mut Shared, who: &str, tags: &str, text: &str| {
            sh.handle(&crate::irc::parse(&format!("@display-name={who}{tags} :{who}!{who}@{who}.tmi.twitch.tv PRIVMSG #me :{text}")));
        };

        say(&mut sh, "joey", "", "Joey just tipped $5.00!"); // not a bot
        say(&mut sh, "streamelements", "", "Joey just tipped ¥500!"); // about $3
        say(&mut sh, "streamelements", "", "Multiple winners get $50");
        assert!(queued(&sh).is_empty());
        say(&mut sh, "streamelements", "", "Joey just tipped $5.00!");
        say(&mut sh, "Anna", ";bits=100", "Cheer100 hi");
        assert_eq!(queued(&sh), ["Joey tipped $5 → drop (F24)", "Anna cheered 100 bits → nade (F24)"]);
        // during the cooldown it waits, and chat says so
        say(&mut sh, "streamelements", "", "Sam just tipped €20!");
        assert_eq!(queued(&sh).len(), 3);
        let last = |sh: &Shared| match &sh.channels[0].lines.back().unwrap().kind {
            LineKind::Notice { title, .. } => title.clone(),
            _ => String::new(),
        };
        assert_eq!(last(&sh), "⏳ Sam tipped 20 EUR → drop, in about 10 seconds");
        sh.chaos.ctl.reports.lock().unwrap().push(("me".into(), "🎲 done".into()));
        sh.chaos_reports();
        assert_eq!(last(&sh), "🎲 done");
    }
}
