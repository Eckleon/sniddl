//! Chaos Keys, an add-on: Bits, tips, subs, gifted subs and raids in your own chat press a key
//! in your game ("Joey cheered 500 bits, drop your gun").
//!
//! Events come from the chat Sniddl already reads, and from Twitch itself once the streamer
//! connects it (twitch.rs), for followers and channel points. Keys are
//! pressed with Windows' ordinary SendInput, the same as any macro tool: nothing is hidden from
//! a game or its anti-cheat, and a game is free to ignore them.
use crate::money::{self, Money};
pub use crate::press::{open_windows, MOUSE};
use crate::press::{Ctl, Guard, Press, Win};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashMap;
use serde_json::{json, Value};
use std::sync::atomic::Ordering::SeqCst;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A donation that would have to wait longer than this for a cooldown is turned down.
const MAX_WAIT: Duration = Duration::from_secs(30 * 60);
/// F8 pauses and resumes until another key is picked.
const PAUSE_KEY: u16 = 0x77;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Bits,
    /// Tips announced in chat by a tip bot, and YouTube Super Chats
    Money,
    Sub,
    Gift,
    Raid,
    /// A new follower: on Twitch once it's connected or when a chat bot announces it, on Kick by itself
    Follow,
    /// A channel point reward on Twitch (once it's connected)
    Points,
}

impl Kind {
    pub const ALL: [Kind; 7] = [Kind::Bits, Kind::Money, Kind::Sub, Kind::Gift, Kind::Raid, Kind::Follow, Kind::Points];
    pub fn label(self) -> &'static str {
        match self {
            Kind::Bits => "Bits",
            Kind::Money => "Tip",
            Kind::Sub => "Sub",
            Kind::Gift => "Gift subs",
            Kind::Raid => "Raid",
            Kind::Follow => "Follow",
            Kind::Points => "Points",
        }
    }
    /// What the "at least" number counts; None when there's nothing to count.
    pub fn unit(self) -> Option<&'static str> {
        match self {
            Kind::Bits => Some("bits"),
            Kind::Money => Some("money"), // the panel shows the currency instead
            Kind::Sub => None,
            Kind::Gift => Some("subs"),
            Kind::Raid => Some("viewers"),
            Kind::Follow | Kind::Points => None,
        }
    }
    pub fn default_min(self) -> f64 {
        match self {
            Kind::Bits => 100.0,
            Kind::Money => 5.0,
            Kind::Sub => 0.0,
            Kind::Gift => 1.0,
            Kind::Raid => 10.0,
            Kind::Follow | Kind::Points => 0.0,
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Rule {
    pub id: u32,
    pub on: bool,
    pub name: String,
    pub kind: Kind,
    /// Smallest amount that counts: bits, money, gifted subs or raid viewers.
    pub min: f64,
    /// For channel points: which reward, by Twitch's id (empty: any), and its title for showing.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reward: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reward_name: String,
    /// Windows virtual-key code; 0 until a key is picked.
    pub vk: u16,
    /// The key's name, for showing.
    pub key: String,
    /// More keys or mouse buttons pressed together with the first: "C + Left click".
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<Extra>,
    /// With more than one key: press them one after another ("E, then Left click") instead of
    /// all together.
    pub then: bool,
    /// Seconds to wait between one key and the next when they're pressed one after another.
    pub gap: f32,
    /// Seconds to hold the key down; 0 is a tap.
    pub hold: f32,
    /// Press the last key again and again for that long instead of holding it: a pistol fires once
    /// per click.
    pub again: bool,
    /// Seconds before this rule can run again.
    pub cooldown: u32,
}

/// One more key in a rule's combo.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Extra {
    pub vk: u16,
    pub key: String,
}

/// Most keys and buttons one rule presses together.
pub const MAX_COMBO: usize = 4;

impl Rule {
    /// Seconds to hold, or to keep clicking: that needs a time, so it's 3 s until one is set.
    pub fn hold_time(&self) -> f32 {
        if self.again && self.hold <= 0.0 { 3.0 } else { self.hold }
    }

    /// Adds a key to pick. The second one makes the rule press them one after another: a game
    /// needs a moment to pull out a weapon or an ability before it takes the next key. Shortcuts
    /// like Ctrl + C are held together.
    pub fn add_key(&mut self) {
        if self.more.is_empty() {
            self.then = !matches!(self.vk, 0x10..=0x12 | 0xA0..=0xA5);
        }
        self.more.push(Extra::default());
    }

    /// Everything this rule presses, in order.
    pub fn keys(&self) -> Vec<u16> {
        std::iter::once(self.vk).chain(self.more.iter().map(|e| e.vk)).filter(|vk| *vk != 0).take(MAX_COMBO).collect()
    }
    /// What a viewer does to set it off: "100 bits", "$5", "Raid of 10+".
    pub fn price(&self, currency: &str) -> String {
        let n = self.min.round();
        let some = self.min > 0.0;
        match self.kind {
            Kind::Bits if some => format!("{n} bit{}", if self.min == 1.0 { "" } else { "s" }),
            Kind::Bits => "Any bits".into(),
            Kind::Money if some => money::price(self.min, currency),
            Kind::Money => "Any tip".into(),
            Kind::Sub => "Sub".into(),
            Kind::Gift => if self.min > 1.0 { format!("{n} gift subs") } else { "Gift sub".into() },
            Kind::Raid if self.min > 1.0 => format!("Raid of {n}+"),
            Kind::Raid => "Raid".into(),
            Kind::Follow => "Follow".into(),
            Kind::Points if self.reward.is_empty() => "Channel points".into(),
            Kind::Points => format!("Reward: {}", self.reward_name),
        }
    }
    /// "G", "C + Left click", or "E → Left click"
    pub fn label(&self) -> String {
        let sep = if self.then { " → " } else { " + " };
        std::iter::once((self.vk, &self.key)).chain(self.more.iter().map(|e| (e.vk, &e.key))).filter(|(vk, _)| *vk != 0).take(MAX_COMBO).map(|(_, k)| k.as_str()).collect::<Vec<_>>().join(sep)
    }
}

impl Default for Rule {
    fn default() -> Self {
        Self { id: 0, on: true, name: "Drop weapon".into(), kind: Kind::Bits, min: 100.0, reward: String::new(), reward_name: String::new(), vk: 0, key: String::new(), more: Vec::new(), then: false, gap: 1.0, hold: 0.0, again: false, cooldown: 5 }
    }
}

/// One game's set of rules: Valorant, Minecraft, Rust… each with its own keys.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Game {
    pub id: u32,
    pub name: String,
    /// Part of the game's window title. With it set, keys are pressed only while that window
    /// is in front, and this game's rules are used whenever it is. Empty: any window.
    pub window: String,
    /// The game's program, like "VALORANT-Win64-Shipping.exe". Used instead of the title when set.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub exe: String,
    #[serde(deserialize_with = "known_rules")]
    pub rules: Vec<Rule>,
}

/// Skips rules this version can't read (made by a newer Sniddl) instead of refusing the whole file.
fn known_rules<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Rule>, D::Error> {
    Ok(Vec::<serde_json::Value>::deserialize(d)?.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect())
}

impl Game {
    pub fn add_rule(&mut self) -> u32 {
        let id = self.rules.iter().map(|r| r.id).max().unwrap_or(0) + 1;
        let name = if self.rules.is_empty() { "Drop weapon".to_string() } else { format!("Rule {id}") };
        self.rules.push(Rule { id, name, ..Rule::default() });
        id
    }
    pub fn guard(&self) -> Guard {
        Guard::new(&self.exe, &self.window)
    }
    /// Riot bans accounts for auto-clicking, so the panel warns about it.
    pub fn is_valorant(&self) -> bool {
        [&self.name, &self.window, &self.exe].iter().any(|s| s.to_lowercase().contains("valorant"))
    }
    /// Whether a rule that's on presses a mouse button.
    #[cfg(test)]
    pub fn clicks(&self) -> bool {
        self.rules.iter().any(|r| r.on && r.keys().iter().any(|vk| MOUSE.iter().any(|(m, _)| m == vk)))
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Cfg {
    pub enabled: bool,
    /// Channel keys whose events count: your own channel, not every chat you have open.
    pub channels: Vec<String>,
    /// Chat bots that announce tips ("Joey just tipped $5.00!").
    pub tip_bots: Vec<String>,
    pub games: Vec<Game>,
    /// The game whose rules run when no game's window is in front.
    pub selected: u32,
    /// The currency rule amounts are in; tips in others are converted, roughly.
    pub currency: String,
    /// The key that pauses and resumes everything, from inside the game.
    pub pause_vk: u16,
    pub pause_key: String,
    /// The alert viewers see in OBS
    pub alert: crate::alert::AlertCfg,
    /// Before games: one list of rules and one window. Moved into a game by `migrate`.
    #[serde(skip_serializing_if = "Vec::is_empty", deserialize_with = "known_rules")]
    pub rules: Vec<Rule>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub window: String,
}

impl Default for Cfg {
    fn default() -> Self {
        Self { enabled: false, channels: Vec::new(), tip_bots: vec!["streamelements".into(), "streamlabs".into()], games: Vec::new(), selected: 0, currency: "USD".into(), pause_vk: PAUSE_KEY, pause_key: "F8".into(), alert: Default::default(), rules: Vec::new(), window: String::new() }
    }
}

impl Cfg {
    pub fn add_game(&mut self) -> u32 {
        let id = self.games.iter().map(|g| g.id).max().unwrap_or(0) + 1;
        let name = if self.games.is_empty() { "My game".to_string() } else { format!("Game {id}") };
        self.games.push(Game { id, name, ..Game::default() });
        self.selected = id;
        id
    }

    /// Adds a ready-made or shared game and picks it.
    pub fn add_ready(&mut self, mut game: Game) {
        let id = self.add_game();
        let name = if game.name.is_empty() { "Shared game".to_string() } else { game.name.clone() };
        // a second set for the same game: "Valorant 2"
        let taken = |n: &str| self.games.iter().any(|g| g.name.trim().eq_ignore_ascii_case(n));
        game.name = std::iter::once(name.clone()).chain((2..).map(|i| format!("{name} {i}"))).find(|n| !taken(n)).unwrap();
        game.id = id;
        *self.games.last_mut().unwrap() = game;
    }

    /// Settings saved before games existed had one list of rules: they become the first game.
    pub fn migrate(&mut self) {
        if !self.rules.is_empty() || !self.window.is_empty() {
            let (rules, window) = (std::mem::take(&mut self.rules), std::mem::take(&mut self.window));
            if self.games.is_empty() {
                let id = self.add_game();
                let g = self.games.iter_mut().find(|g| g.id == id).unwrap();
                g.window = window;
                g.rules = rules;
            }
        }
        if !self.games.iter().any(|g| g.id == self.selected) {
            self.selected = self.games.first().map_or(0, |g| g.id);
        }
    }

    /// The game whose window this is: the selected one, if there are several sets for it.
    fn game_in(&self, front: &Win) -> Option<&Game> {
        let is_it = |g: &&Game| !g.guard().any() && g.guard().allows(front);
        self.games.iter().find(|g| g.id == self.selected).filter(is_it).or_else(|| self.games.iter().find(is_it))
    }

    /// The game whose rules run right now: the one whose window is in front, else the one that
    /// last was (`playing`), else the selected one. A selected game that takes any window is
    /// in front whenever no other game is.
    pub fn game_for(&self, front: &Win, playing: u32) -> Option<&Game> {
        let by_id = |id| self.games.iter().find(|g| g.id == id);
        let selected = by_id(self.selected);
        let anywhere = selected.is_some_and(|g| g.guard().any());
        self.game_in(front).or_else(|| by_id(playing).filter(|_| !anywhere)).or(selected)
    }
}

/// Notices which game is being played, and keeps the on-stream menu up to date.
fn spawn_watch(ctl: Arc<Ctl>, cfg: Arc<Mutex<Cfg>>) {
    let _ = std::thread::Builder::new().name("chaos-watch".into()).stack_size(128 * 1024).spawn(move || {
        let start = Instant::now();
        let mut shown = Value::Null;
        loop {
            std::thread::sleep(Duration::from_millis(400));
            let front = crate::press::front();
            let cfg = cfg.lock().unwrap();
            if !cfg.enabled && !cfg.alert.menu {
                continue;
            }
            if let Some(g) = cfg.game_in(&front) {
                ctl.playing.store(g.id, SeqCst);
            }
            if !cfg.alert.menu || ctl.alerts.menu_pages() == 0 {
                continue;
            }
            // with the times cooldowns end, so it only changes when something happened
            let menu = menu(&cfg, &ctl, &front, Instant::now(), start);
            drop(cfg);
            if ctl.alerts.take_fresh_menu() || menu != shown {
                let now = start.elapsed().as_millis() as u64;
                let mut send = menu.clone();
                for r in send["rules"].as_array_mut().into_iter().flatten() {
                    r["left"] = r["end"].as_u64().unwrap_or(0).saturating_sub(now).into();
                }
                ctl.alerts.send_menu(&send);
                shown = menu;
            }
        }
    });
}

/// What the on-stream menu says: the rules a donation would run right now, cheapest first.
/// `end` is when a cooldown ends, in milliseconds since `start` (0: it isn't cooling down).
fn menu(cfg: &Cfg, ctl: &Ctl, front: &Win, now: Instant, start: Instant) -> Value {
    let game = cfg.game_for(front, ctl.playing.load(SeqCst)).filter(|_| cfg.enabled);
    let mut rules: Vec<&Rule> = game.iter().flat_map(|g| &g.rules).filter(|r| r.on && !r.keys().is_empty()).collect();
    let order = |r: &Rule| Kind::ALL.iter().position(|k| *k == r.kind);
    rules.sort_by(|a, b| order(a).cmp(&order(b)).then(a.min.total_cmp(&b.min)));
    let q = ctl.queue.lock().unwrap();
    let rules: Vec<Value> = rules
        .iter()
        .map(|r| {
            let cooldown = Duration::from_secs(r.cooldown as u64);
            let end = q.cooling((game.map_or(0, |g| g.id), r.id), cooldown, now).map_or(0, |t| t.saturating_duration_since(start).as_millis() as u64);
            let name = r.name.trim();
            json!({ "name": if name.is_empty() { r.label() } else { name.into() }, "price": r.price(&cfg.currency), "end": end, "total": cooldown.as_millis() as u64 })
        })
        .collect();
    json!({ "title": cfg.alert.menu_title.trim(), "style": cfg.alert.menu_style, "shape": cfg.alert.menu_shape, "paused": ctl.paused(), "rules": rules })
}

/// What happened to an event that reached a rule.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// Its keys are waiting their turn: rule name, and how long for (about)
    Queued(String, Duration),
    /// Not run: rule name, and why
    Refused(String, &'static str),
}

pub struct Engine {
    pub cfg: Cfg,
    /// Gifted subs still to arrive one by one after a "gifted N subs" line, per gifter.
    gifts: HashMap<String, (u32, Instant)>,
    /// Who has followed since Sniddl started, per channel, so unfollowing and following again
    /// (or a bot announcing twice) doesn't press keys twice.
    followed: std::collections::HashSet<(String, String)>,
    pub ctl: Arc<Ctl>,
    /// The pressing threads are running
    started: bool,
    /// The settings, for the thread that watches which game is played
    watched: Arc<Mutex<Cfg>>,
}

impl Engine {
    pub fn new() -> Self {
        Self { cfg: Cfg::default(), gifts: HashMap::new(), followed: Default::default(), ctl: Default::default(), started: false, watched: Default::default() }
    }

    /// Takes new settings. Presses still waiting for a rule that's gone or off are dropped, and
    /// turning Chaos Keys off lets go of everything.
    pub fn set_cfg(&mut self, cfg: Cfg) {
        if cfg.enabled {
            self.start();
        } else if self.cfg.enabled {
            self.ctl.stop_now();
        }
        self.ctl.pause_key.store(if cfg.enabled { cfg.pause_vk as u32 } else { 0 }, SeqCst);
        if !cfg.enabled && self.ctl.paused() {
            self.ctl.pause(false);
        }
        self.ctl.retain(|j| j.report.is_none() || (cfg.enabled && cfg.games.iter().any(|g| g.id == j.rule.0 && g.rules.iter().any(|r| r.id == j.rule.1 && r.on))));
        if cfg.alert != self.cfg.alert {
            self.ctl.alerts.set(cfg.alert.clone());
        }
        if cfg.selected != self.cfg.selected {
            self.ctl.playing.store(0, SeqCst); // picked by hand
        }
        *self.watched.lock().unwrap() = cfg.clone();
        self.cfg = cfg;
    }

    fn start(&mut self) {
        if !std::mem::replace(&mut self.started, true) && !cfg!(test) {
            crate::press::spawn_presser(self.ctl.clone());
            crate::press::spawn_pause_key(self.ctl.clone());
            spawn_watch(self.ctl.clone(), self.watched.clone());
        }
    }

    /// The rule an event reaches: the one with the biggest "at least" it meets, so a $10 tip
    /// runs the $10 rule and not the $5 one as well.
    fn pick(&self, channel: &str, kind: Kind, amount: f64, reward: &str, front: &Win) -> Option<(&Game, &Rule)> {
        if !self.cfg.enabled || !self.cfg.channels.iter().any(|c| c == channel) {
            return None;
        }
        let game = self.cfg.game_for(front, self.ctl.playing.load(SeqCst))?;
        game.rules
            .iter()
            // a hair under still counts, so rounding can't cost anyone their $5 rule
            .filter(|r| r.on && r.kind == kind && !r.keys().is_empty() && (matches!(kind, Kind::Sub | Kind::Follow | Kind::Points) || amount + 0.005 >= r.min))
            .filter(|r| kind != Kind::Points || r.reward.is_empty() || r.reward == reward)
            // a rule for this very reward goes before one for any reward
            .max_by(|a, b| (!a.reward.is_empty()).cmp(&!b.reward.is_empty()).then(a.min.total_cmp(&b.min)))
            .map(|r| (game, r))
    }

    /// An event happened in a channel ("Joey cheered 500 bits"). Returns a line for chat when its
    /// keys can't be pressed right away; the pressing thread reports the rest.
    /// `reward` is the channel point reward's id, for `Kind::Points`.
    pub fn event(&mut self, channel: &str, kind: Kind, amount: f64, reward: &str, what: &str) -> Option<String> {
        if !self.cfg.enabled {
            return None;
        }
        let front = crate::press::front();
        let game = self.cfg.game_for(&front, self.ctl.playing.load(SeqCst)).map(|g| (g.guard().allows(&front), g.name.clone()));
        Some(match self.event_in(channel, kind, amount, reward, what, &front)? {
            Outcome::Refused(rule, why) => format!("⏳ {what}, but {rule} {why}"),
            Outcome::Queued(rule, _) if self.ctl.paused() => format!("⏸ {what} → {rule}, when you resume Chaos Keys"),
            Outcome::Queued(rule, w) if w >= Duration::from_secs(1) => format!("⏳ {what} → {rule}, in about {}", crate::util::fmt_dur(w.as_secs())),
            Outcome::Queued(rule, _) => match game {
                Some((false, name)) => format!("⏳ {what} → {rule}, when {name} is in front"),
                _ => return None,
            },
        })
    }

    /// `event`, told which window is in front.
    fn event_in(&mut self, channel: &str, kind: Kind, amount: f64, reward: &str, what: &str, front: &Win) -> Option<Outcome> {
        let (game, rule) = self.pick(channel, kind, amount, reward, front)?;
        let (id, now) = ((game.id, rule.id), Instant::now());
        let mut p = make_press(game, rule, now);
        p.alert.1 = what.to_string();
        p.report = Some((channel.to_string(), format!("{what} → {} ({})", rule.name, rule.label())));
        let name = rule.name.clone();
        let wait = self.ctl.queue.lock().unwrap().wait_for(id, p.cooldown, now);
        // following is free, so a wave of followers doesn't get to queue up
        if kind == Kind::Follow && !wait.is_zero() {
            return Some(Outcome::Refused(name, "is cooling down"));
        }
        if wait > MAX_WAIT {
            return Some(Outcome::Refused(name, "is cooling down for too long"));
        }
        Some(if self.ctl.push(p) { Outcome::Queued(name, wait) } else { Outcome::Refused(name, "has too many others waiting") })
    }

    /// The Test button: presses the rule's keys after a few seconds, time enough to switch to the game.
    pub fn test(&mut self, game: &Game, rule: &Rule, delay: Duration) {
        self.start();
        self.ctl.push(make_press(game, rule, Instant::now() + delay));
    }

    /// A tip's size in the currency the rules use.
    pub fn worth(&self, m: Money) -> f64 {
        m.to(&self.cfg.currency)
    }

    /// Twitch says "X is gifting 5 subs" and then lists each gift. Counts the first line as 5
    /// and returns None for the five that follow; a single gift on its own counts as 1.
    pub fn gift(&mut self, gifter: &str, mass: Option<u32>) -> Option<u32> {
        let now = Instant::now();
        self.gifts.retain(|_, (n, t)| *n > 0 && now - *t < Duration::from_secs(60));
        match mass {
            Some(n) => {
                self.gifts.insert(gifter.to_string(), (n, now));
                Some(n)
            }
            None => match self.gifts.get_mut(gifter) {
                Some((n, _)) => {
                    *n -= 1;
                    None
                }
                None => Some(1),
            },
        }
    }

    /// A tip announced by a tip bot: (who tipped, how much).
    pub fn tip(&self, login: &str, text: &str) -> Option<(String, Money)> {
        if !self.cfg.tip_bots.iter().any(|b| b.eq_ignore_ascii_case(login)) {
            return None;
        }
        let words: Vec<String> = text.split(|c: char| !c.is_alphanumeric()).map(str::to_lowercase).collect();
        let has = |list: &[&str]| words.iter().any(|w| list.contains(&w.as_str()));
        // "the donation goal is $500" is about tips without being one
        let talk = has(&["goal", "giveaway", "prize", "winner", "winners", "minimum"]);
        if !has(&["tipped", "donated"]) && (talk || !has(&["tip", "donation"])) {
            return None;
        }
        let amount = money::parse(text)?;
        // "Joey just tipped $5.00!" or "Thank you @Joey for the donation of $5.00"
        let name = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '_').to_string();
        let who = text.split_whitespace().find(|w| w.starts_with('@')).or_else(|| text.split_whitespace().next()).map(name).filter(|n| !n.is_empty()).unwrap_or_else(|| "Someone".into());
        Some((who, amount))
    }
}

fn make_press(game: &Game, rule: &Rule, due: Instant) -> Press {
    let secs = |s: f32, max: f32| Duration::from_millis((s.clamp(0.0, max) * 1000.0) as u64);
    Press {
        rule: (game.id, rule.id),
        keys: rule.keys(),
        gap: rule.then.then(|| secs(rule.gap, 10.0)),
        hold: secs(rule.hold_time(), 30.0),
        again: rule.again,
        cooldown: Duration::from_secs(rule.cooldown as u64),
        guard: game.guard(),
        label: rule.label(),
        game: if game.name.trim().is_empty() { "the game".into() } else { game.name.trim().to_string() },
        due,
        report: None,
        alert: (rule.name.trim().to_string(), "Test".into()),
        blocked: None,
    }
}

impl Engine {
    /// A new follower announced by a chat bot (the same bots as tips): who followed.
    /// "Thanks for the follow @Joey!", "Joey just followed!", "Welcome new follower Joey"
    pub fn follow(&self, login: &str, text: &str) -> Option<String> {
        if !self.cfg.tip_bots.iter().any(|b| b.eq_ignore_ascii_case(login)) {
            return None;
        }
        let lower = text.to_lowercase();
        // not "don't forget to follow!" or "follow me on twitter"
        if !["followed", "for the follow", "for following", "new follower"].iter().any(|w| lower.contains(w)) || money::parse(text).is_some() {
            return None;
        }
        let name = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '_').to_string();
        let words: Vec<&str> = text.split_whitespace().collect();
        let after_new_follower = words.windows(3).find(|w| w[0].eq_ignore_ascii_case("new") && name(w[1]).eq_ignore_ascii_case("follower")).map(|w| w[2]);
        let who = words.iter().copied().find(|w| w.starts_with('@')).or(after_new_follower).or_else(|| words.first().copied()).map(name).filter(|n| !n.is_empty())?;
        Some(who)
    }

    /// True the first time this person follows this channel since Sniddl started.
    pub fn first_follow(&mut self, channel: &str, who: &str) -> bool {
        self.followed.insert((channel.to_string(), who.to_lowercase()))
    }
}

// ---------- picking a key ----------

/// The key being held down right now, if any (mouse buttons don't count).
/// Left/right Shift, Ctrl and Alt are reported as themselves, not as the generic key.
pub fn key_down() -> Option<u16> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    (0x08u16..=0xFE).filter(|vk| !matches!(vk, 0x10..=0x12)).find(|vk| unsafe { GetAsyncKeyState(*vk as i32) } as u16 & 0x8000 != 0)
}

pub fn key_name(vk: u16) -> String {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyNameTextW, MapVirtualKeyW, MAPVK_VK_TO_VSC};
    let fixed = match vk {
        0x08 => "Backspace",
        0x09 => "Tab",
        0x0D => "Enter",
        0x14 => "Caps Lock",
        0x1B => "Esc",
        0x20 => "Space",
        0x21 => "Page Up",
        0x22 => "Page Down",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "Left",
        0x26 => "Up",
        0x27 => "Right",
        0x28 => "Down",
        0x2D => "Insert",
        0x2E => "Delete",
        0xA0 => "Left Shift",
        0xA1 => "Right Shift",
        0xA2 => "Left Ctrl",
        0xA3 => "Right Ctrl",
        0xA4 => "Left Alt",
        0xA5 => "Right Alt",
        _ => "",
    };
    if !fixed.is_empty() {
        return fixed.into();
    }
    if let Some((_, name)) = MOUSE.iter().find(|(m, _)| *m == vk) {
        return name.to_string();
    }
    match vk {
        0x30..=0x39 | 0x41..=0x5A => return (vk as u8 as char).to_string(),
        0x60..=0x69 => return format!("Num {}", vk - 0x60),
        0x70..=0x87 => return format!("F{}", vk - 0x6F),
        _ => {}
    }
    let mut buf = [0u16; 64];
    let n = unsafe {
        let sc = MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC);
        GetKeyNameTextW((sc << 16) as i32, buf.as_mut_ptr(), buf.len() as i32)
    };
    if n > 0 {
        String::from_utf16_lossy(&buf[..n as usize])
    } else {
        format!("Key {vk}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine(rules: &[(u32, Kind, f64, u32)]) -> Engine {
        let mut e = Engine::new();
        e.cfg.enabled = true;
        e.cfg.channels = vec!["me".into()];
        let id = e.cfg.add_game();
        let g = &mut e.cfg.games[0];
        assert_eq!(g.id, id);
        // nothing in front has this title, so tests never press a real key
        g.window = NOWHERE.into();
        g.rules = rules.iter().map(|&(id, kind, min, cooldown)| Rule { id, kind, min, cooldown, vk: 0x47, key: "G".into(), name: format!("r{id}"), ..Rule::default() }).collect();
        e
    }
    const NOWHERE: &str = "sniddl-test-no-such-window";

    #[test]
    fn old_settings_become_a_game() {
        let mut c: Cfg = serde_json::from_str(r#"{"enabled":true,"channels":["me"],"window":"VALORANT","rules":[{"id":1,"name":"Drop weapon","kind":"bits","min":10,"vk":71,"key":"G"}]}"#).unwrap();
        c.migrate();
        assert_eq!((c.games.len(), c.selected), (1, c.games[0].id));
        assert_eq!((c.games[0].window.as_str(), c.games[0].rules.len(), c.games[0].rules[0].vk), ("VALORANT", 1, 71));
        assert!(c.rules.is_empty() && c.window.is_empty());
        let saved = serde_json::to_string(&c).unwrap();
        assert!(!saved.contains("\"rules\":[]") || saved.contains("\"games\""));
        let mut again: Cfg = serde_json::from_str(&saved).unwrap();
        again.migrate();
        assert!(again == c);
    }

    #[test]
    fn mouse_buttons_have_names() {
        assert_eq!(key_name(0x01), "Left click");
        assert_eq!(key_name(0x02), "Right click");
        assert_eq!(key_name(0x47), "G");
    }

    #[test]
    fn combos() {
        let mut r = Rule { vk: 0x43, key: "C".into(), ..Rule::default() };
        assert_eq!((r.keys(), r.label()), (vec![0x43], "C".to_string()));
        r.more = vec![Extra { vk: 0x01, key: "Left click".into() }, Extra::default()]; // an empty slot is skipped
        assert_eq!((r.keys(), r.label()), (vec![0x43, 0x01], "C + Left click".to_string()));
        r.then = true;
        assert_eq!(r.label(), "C → Left click");
        // rules saved before combos load unchanged, and a rule without one saves no "more"
        let old: Rule = serde_json::from_str(r#"{"id":1,"name":"Drop weapon","kind":"bits","min":10,"vk":71,"key":"G"}"#).unwrap();
        assert!(old.more.is_empty() && !serde_json::to_string(&old).unwrap().contains("more"));
    }

    #[test]
    fn mass_gifts_count_once() {
        let mut e = Engine::new();
        assert_eq!(e.gift("joey", Some(3)), Some(3));
        assert_eq!(e.gift("joey", None), None);
        assert_eq!(e.gift("joey", None), None);
        assert_eq!(e.gift("joey", None), None);
        assert_eq!(e.gift("joey", None), Some(1));
        assert_eq!(e.gift("anna", None), Some(1));
    }

    #[test]
    fn follows_from_bots_once_each() {
        let mut e = Engine::new();
        assert_eq!(e.follow("streamelements", "Thanks for the follow @Joey!"), Some("Joey".into()));
        assert_eq!(e.follow("StreamLabs", "Joey just followed! Welcome!"), Some("Joey".into()));
        assert_eq!(e.follow("streamelements", "Welcome new follower Joey_99 <3"), Some("Joey_99".into()));
        assert_eq!(e.follow("streamelements", "Don't forget to follow the channel!"), None);
        assert_eq!(e.follow("joey", "Joey just followed!"), None); // only from a bot
        assert_eq!(e.follow("streamelements", "Joey followed and tipped $5"), None); // that's a tip
        assert!(e.first_follow("eckleontv", "Joey"));
        assert!(!e.first_follow("eckleontv", "joey"));
        assert!(e.first_follow("kick:other", "joey"));
    }

    /// The rule an event reaches, by name.
    fn hit(e: &mut Engine, kind: Kind, amount: f64, front: &str) -> Option<String> {
        match e.event_in("me", kind, amount, "", "x", &Win { title: front.into(), exe: "g.exe".into() })? {
            Outcome::Queued(n, _) => Some(n),
            Outcome::Refused(n, why) => Some(format!("{n} {why}")),
        }
    }

    #[test]
    fn the_game_in_front_wins() {
        let mut e = engine(&[(1, Kind::Bits, 100.0, 0)]);
        let id = e.cfg.add_game(); // selects it
        let g = e.cfg.games.iter_mut().find(|g| g.id == id).unwrap();
        g.window = "sniddl-test-minecraft".into();
        g.rules = vec![Rule { id: 1, name: "jump".into(), vk: 0x20, key: "Space".into(), ..Rule::default() }];
        assert_eq!(hit(&mut e, Kind::Bits, 100.0, "Notepad").as_deref(), Some("jump")); // nothing recognised: the selected game
        assert_eq!(hit(&mut e, Kind::Bits, 100.0, &format!("x {NOWHERE} x")).as_deref(), Some("r1"));
    }

    #[test]
    fn biggest_rule_wins() {
        let mut e = engine(&[(1, Kind::Money, 5.0, 0), (2, Kind::Money, 10.0, 0), (3, Kind::Bits, 100.0, 0)]);
        assert_eq!(hit(&mut e, Kind::Money, 4.0, ""), None);
        assert_eq!(hit(&mut e, Kind::Money, 4.999, "").as_deref(), Some("r1"));
        assert_eq!(hit(&mut e, Kind::Money, 25.0, "").as_deref(), Some("r2"));
        assert_eq!(hit(&mut e, Kind::Bits, 99.0, ""), None);
    }

    #[test]
    fn only_your_channel_and_only_when_on() {
        let mut e = engine(&[(1, Kind::Bits, 100.0, 0)]);
        assert_eq!(e.event_in("someone_else", Kind::Bits, 500.0, "", "x", &Win::default()), None);
        e.cfg.enabled = false;
        assert_eq!(hit(&mut e, Kind::Bits, 500.0, ""), None);
    }

    #[test]
    fn donations_wait_and_follows_dont() {
        let mut e = engine(&[(1, Kind::Bits, 100.0, 30), (2, Kind::Follow, 0.0, 30), (3, Kind::Sub, 0.0, 3600)]);
        for n in 0..3 {
            assert_eq!(e.event_in("me", Kind::Bits, 100.0, "", "x", &Win::default()), Some(Outcome::Queued("r1".into(), Duration::from_secs(30 * n))));
        }
        assert_eq!(hit(&mut e, Kind::Follow, 1.0, "").as_deref(), Some("r2"));
        assert_eq!(hit(&mut e, Kind::Follow, 1.0, "").as_deref(), Some("r2 is cooling down"));
        assert_eq!(hit(&mut e, Kind::Sub, 1.0, "").as_deref(), Some("r3"));
        assert_eq!(hit(&mut e, Kind::Sub, 1.0, "").as_deref(), Some("r3 is cooling down for too long"));
    }

    #[test]
    fn changing_settings_drops_what_was_waiting() {
        let mut e = engine(&[(1, Kind::Bits, 100.0, 0), (2, Kind::Sub, 0.0, 0)]);
        hit(&mut e, Kind::Bits, 100.0, "");
        hit(&mut e, Kind::Sub, 1.0, "");
        let mut cfg = e.cfg.clone();
        cfg.games[0].rules.remove(0);
        e.set_cfg(cfg.clone());
        assert_eq!(e.ctl.queue.lock().unwrap().jobs.len(), 1);
        cfg.enabled = false;
        e.set_cfg(cfg);
        assert_eq!(e.ctl.queue.lock().unwrap().jobs.len(), 0);
    }

    #[test]
    fn a_rule_from_a_newer_version_is_skipped() {
        let g: Game = serde_json::from_str(r#"{"id":1,"name":"V","rules":[{"id":1,"kind":"channel-points"},{"id":2,"kind":"bits"}]}"#).unwrap();
        assert_eq!(g.rules.iter().map(|r| r.id).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn tips_from_bots_only() {
        let mut e = Engine::new();
        let tip = |e: &Engine, who: &str, t: &str| e.tip(who, t).map(|(w, m)| (w, m.amount));
        assert_eq!(tip(&e, "streamelements", "Joey just tipped $5.00 PogChamp"), Some(("Joey".into(), 5.0)));
        assert_eq!(tip(&e, "StreamLabs", "Thank you @Joey! for the donation of £10"), Some(("Joey".into(), 10.0)));
        assert_eq!(tip(&e, "streamelements", "Joey tipped $5 for your goal"), Some(("Joey".into(), 5.0)));
        assert_eq!(tip(&e, "joey", "Joey just tipped $500.00"), None);
        assert_eq!(tip(&e, "streamelements", "the giveaway prize is $50"), None);
        assert_eq!(tip(&e, "streamelements", "Multiple winners get $50"), None);
        assert_eq!(tip(&e, "streamelements", "Our donation goal is $500"), None);
        let yen = e.tip("streamelements", "Joey just tipped ¥500").unwrap().1;
        assert!(e.worth(yen) < 5.0);
        e.cfg.currency = "JPY".into();
        assert_eq!(e.worth(yen), 500.0);
    }

    fn names(m: &Value) -> Vec<String> {
        m["rules"].as_array().unwrap().iter().map(|r| format!("{} = {}", r["price"].as_str().unwrap(), r["name"].as_str().unwrap())).collect()
    }

    #[test]
    fn the_menu_lists_what_would_run() {
        let mut e = engine(&[(1, Kind::Money, 5.0, 0), (2, Kind::Bits, 500.0, 10), (3, Kind::Bits, 100.0, 0), (4, Kind::Points, 0.0, 0), (5, Kind::Raid, 10.0, 0), (6, Kind::Bits, 50.0, 0), (7, Kind::Bits, 60.0, 0), (8, Kind::Gift, 5.0, 0)]);
        let rules = &mut e.cfg.games[0].rules;
        rules[3].reward = "a".into();
        rules[3].reward_name = "Boo".into();
        rules[5].on = false;
        rules[6].vk = 0; // no key yet, so it can't do anything
        let now = Instant::now();
        let see = |e: &Engine| menu(&e.cfg, &e.ctl, &Win::default(), now, now);
        assert_eq!(names(&see(&e)), ["100 bits = r3", "500 bits = r2", "$5 = r1", "5 gift subs = r8", "Raid of 10+ = r5", "Reward: Boo = r4"]);

        // running a rule starts its countdown
        assert_eq!(see(&e)["rules"][1]["end"], 0);
        e.event_in("me", Kind::Bits, 500.0, "", "x", &Win::default());
        let there = Win { title: NOWHERE.into(), exe: String::new() };
        assert!(matches!(e.ctl.queue.lock().unwrap().next(now + Duration::from_secs(1), &there), crate::press::Step::Press(_)));
        assert_eq!(see(&e)["rules"][1]["end"], 11_000);

        e.cfg.enabled = false;
        assert!(names(&see(&e)).is_empty(), "off: nothing to offer");
    }

    #[test]
    fn tabbing_out_keeps_the_game() {
        let mut e = engine(&[(1, Kind::Bits, 10.0, 0)]);
        let first = e.cfg.selected;
        let second = e.cfg.add_game();
        e.cfg.games[1].window = "other game".into();
        e.cfg.selected = first;
        let there = Win { title: "Other Game".into(), exe: String::new() };
        let id = |e: &Engine, w: &Win| e.cfg.game_for(w, e.ctl.playing.load(SeqCst)).unwrap().id;
        assert_eq!((id(&e, &Win::default()), id(&e, &there)), (first, second));
        e.ctl.playing.store(second, SeqCst);
        assert_eq!(id(&e, &Win::default()), second);
        // unless the selected game takes any window
        e.cfg.games[0].window.clear();
        assert_eq!(id(&e, &Win::default()), first);
        e.cfg.games[0].window = NOWHERE.into();
        // picking a game in the panel wins over the one played before
        let mut cfg = e.cfg.clone();
        cfg.enabled = false;
        cfg.selected = second;
        e.set_cfg(cfg.clone());
        cfg.selected = first;
        e.set_cfg(cfg);
        assert_eq!(id(&e, &Win::default()), first);
    }

    /// Changing a rule changes the menu on the page, without touching the alert's page.
    #[test]
    fn the_menu_updates_itself() {
        use crate::alert::{tests::{ask, read_to, server}, AlertCfg};
        let (alerts, port) = server();
        alerts.set(AlertCfg { on: true, menu: true, port, ..AlertCfg::default() });
        let mut e = engine(&[(1, Kind::Bits, 100.0, 0)]);
        e.cfg.alert.menu = true;
        let mut ctl = Ctl::default();
        ctl.alerts = alerts;
        let ctl = Arc::new(ctl);
        let cfg = Arc::new(Mutex::new(e.cfg.clone()));
        spawn_watch(ctl.clone(), cfg.clone());
        let here = format!("127.0.0.1:{port}");
        read_to(&mut ask(port, "/menu", &here), "</html>");
        let mut page = ask(port, "/menu-events", &here);
        read_to(&mut page, "100 bits");
        cfg.lock().unwrap().games[0].rules[0].min = 250.0;
        read_to(&mut page, "250 bits");
        // one opened later gets the menu too, though nothing changed
        read_to(&mut ask(port, "/menu-events", &here), "250 bits");
        assert_eq!((ctl.alerts.pages(), ctl.alerts.menu_pages() >= 1), (0, true));
        cfg.lock().unwrap().enabled = false;
        read_to(&mut page, "\"rules\":[]");
    }

    #[test]
    fn two_sets_for_one_game() {
        let mut c = Cfg::default();
        let ready = || crate::setups::SETUPS[0].game();
        c.add_ready(ready());
        c.add_ready(ready());
        assert_eq!(c.games.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Valorant", "Valorant 2"]);
        let there = Win { title: "VALORANT  ".into(), exe: "VALORANT-Win64-Shipping.exe".into() };
        assert_eq!(c.game_for(&there, 0).unwrap().name, "Valorant 2");
        c.selected = c.games[0].id;
        assert_eq!(c.game_for(&there, 0).unwrap().name, "Valorant");
    }

    #[test]
    fn keep_clicking_always_has_a_time() {
        let g = Game::default();
        let held = |again, hold| {
            let p = make_press(&g, &Rule { vk: 1, again, hold, ..Rule::default() }, Instant::now());
            (p.again, p.hold.as_millis())
        };
        assert_eq!([held(true, 0.0), held(true, 1.5), held(false, 0.0), held(false, 2.0)], [(true, 3000), (true, 1500), (false, 0), (false, 2000)]);
    }

    #[test]
    fn a_second_key_waits_for_the_first() {
        let mut r = Rule { vk: 0x45, ..Rule::default() };
        r.add_key();
        assert!(r.then && r.gap == 1.0);
        // put back to together by hand: a third key doesn't undo that
        r.then = false;
        r.add_key();
        assert!(!r.then);
        let mut ctrl = Rule { vk: 0xA2, ..Rule::default() };
        ctrl.add_key();
        assert!(!ctrl.then);
    }

    #[test]
    fn knows_when_valorant_rules_click() {
        let mut g = Game { exe: "VALORANT-Win64-Shipping.exe".into(), ..Game::default() };
        assert!(g.is_valorant() && !g.clicks() && !Game { name: "Rust".into(), ..Game::default() }.is_valorant());
        g.rules.push(Rule { vk: 0x45, more: vec![Extra { vk: 0x01, key: "Left click".into() }], ..Rule::default() });
        assert!(g.clicks());
        g.rules[0].on = false;
        assert!(!g.clicks());
    }
}
