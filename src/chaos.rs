//! Chaos Keys, an add-on: Bits, tips, subs, gifted subs and raids in your own chat press a key
//! in your game ("Joey cheered 500 bits, drop your gun").
//!
//! Events come from the chat Sniddl already reads, so there's nothing to sign in to. Keys are
//! pressed with Windows' ordinary SendInput, the same as any macro tool: nothing is hidden from
//! a game or its anti-cheat, and a game is free to ignore them.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Presses waiting their turn. More than this and new ones are dropped, so a burst of
/// donations can't keep pressing keys for minutes.
const MAX_QUEUE: usize = 20;
/// Pause between two presses.
const GAP: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Bits,
    /// Tips announced in chat by a tip bot, and YouTube Super Chats
    Money,
    Sub,
    Gift,
    Raid,
    /// A new follower: on Twitch when a chat bot announces it, on Kick by itself
    Follow,
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Bits, Kind::Money, Kind::Sub, Kind::Gift, Kind::Raid, Kind::Follow];
    pub fn label(self) -> &'static str {
        match self {
            Kind::Bits => "Bits",
            Kind::Money => "Tip",
            Kind::Sub => "Sub",
            Kind::Gift => "Gift subs",
            Kind::Raid => "Raid",
            Kind::Follow => "Follow",
        }
    }
    /// What the "at least" number counts; None when there's nothing to count.
    pub fn unit(self) -> Option<&'static str> {
        match self {
            Kind::Bits => Some("bits"),
            Kind::Money => Some("any currency"),
            Kind::Sub => None,
            Kind::Gift => Some("subs"),
            Kind::Raid => Some("viewers"),
            Kind::Follow => None,
        }
    }
    pub fn default_min(self) -> f64 {
        match self {
            Kind::Bits => 100.0,
            Kind::Money => 5.0,
            Kind::Sub => 0.0,
            Kind::Gift => 1.0,
            Kind::Raid => 10.0,
            Kind::Follow => 0.0,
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
    /// Everything this rule presses, in order.
    pub fn keys(&self) -> Vec<u16> {
        std::iter::once(self.vk).chain(self.more.iter().map(|e| e.vk)).filter(|vk| *vk != 0).take(MAX_COMBO).collect()
    }
    /// "G", "C + Left click", or "E → Left click"
    pub fn label(&self) -> String {
        let sep = if self.then { " → " } else { " + " };
        std::iter::once((self.vk, &self.key)).chain(self.more.iter().map(|e| (e.vk, &e.key))).filter(|(vk, _)| *vk != 0).take(MAX_COMBO).map(|(_, k)| k.as_str()).collect::<Vec<_>>().join(sep)
    }
}

impl Default for Rule {
    fn default() -> Self {
        Self { id: 0, on: true, name: "Drop weapon".into(), kind: Kind::Bits, min: 100.0, vk: 0, key: String::new(), more: Vec::new(), then: false, gap: 0.3, hold: 0.0, cooldown: 5 }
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
    pub rules: Vec<Rule>,
}

impl Game {
    pub fn add_rule(&mut self) -> u32 {
        let id = self.rules.iter().map(|r| r.id).max().unwrap_or(0) + 1;
        let name = if self.rules.is_empty() { "Drop weapon".to_string() } else { format!("Rule {id}") };
        self.rules.push(Rule { id, name, ..Rule::default() });
        id
    }
    fn wants(&self, front_lower: &str) -> bool {
        let w = self.window.trim().to_lowercase();
        !w.is_empty() && front_lower.contains(&w)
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
    /// Before games: one list of rules and one window. Moved into a game by `migrate`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<Rule>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub window: String,
}

impl Default for Cfg {
    fn default() -> Self {
        Self { enabled: false, channels: Vec::new(), tip_bots: vec!["streamelements".into(), "streamlabs".into()], games: Vec::new(), selected: 0, rules: Vec::new(), window: String::new() }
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

    /// The game whose rules run right now: the one whose window is in front, else the selected one.
    pub fn game_for(&self, front: &str) -> Option<&Game> {
        let front = front.to_lowercase();
        self.games.iter().find(|g| g.wants(&front)).or_else(|| self.games.iter().find(|g| g.id == self.selected))
    }
}

struct Press {
    keys: Vec<u16>,
    /// Some: one after another, with this wait in between. None: all together.
    gap: Option<Duration>,
    key: String,
    hold: Duration,
    delay: Duration,
    window: String,
}

/// What happened to an event that reached a rule.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// The key was queued: rule name, key name
    Fired(String, String),
    /// The rule ran too recently: rule name, seconds left
    Cooling(String, u64),
    /// Too many presses are already waiting
    Busy(String),
}

pub struct Engine {
    pub cfg: Cfg,
    /// When each rule last ran, by (game, rule)
    last: HashMap<(u32, u32), Instant>,
    /// Gifted subs still to arrive one by one after a "gifted N subs" line, per gifter.
    gifts: HashMap<String, (u32, Instant)>,
    /// Who has followed since Sniddl started, per channel, so unfollowing and following again
    /// (or a bot announcing twice) doesn't press keys twice.
    followed: std::collections::HashSet<(String, String)>,
    tx: Option<Sender<Press>>,
    waiting: Arc<AtomicUsize>,
    /// The last thing the key presser did, for the settings screen.
    pub status: Arc<Mutex<String>>,
}

impl Engine {
    pub fn new() -> Self {
        Self { cfg: Cfg::default(), last: HashMap::new(), gifts: HashMap::new(), followed: Default::default(), tx: None, waiting: Arc::new(AtomicUsize::new(0)), status: Arc::new(Mutex::new(String::new())) }
    }

    /// The rule an event reaches: the one with the biggest "at least" it meets, so a $10 tip
    /// runs the $10 rule and not the $5 one as well.
    fn pick(&self, channel: &str, kind: Kind, amount: f64, front: &str) -> Option<(&Game, &Rule)> {
        if !self.cfg.enabled || !self.cfg.channels.iter().any(|c| c == channel) {
            return None;
        }
        let game = self.cfg.game_for(front)?;
        game.rules
            .iter()
            .filter(|r| r.on && r.kind == kind && r.vk != 0 && (kind == Kind::Sub || amount >= r.min))
            .max_by(|a, b| a.min.partial_cmp(&b.min).unwrap_or(std::cmp::Ordering::Equal))
            .map(|r| (game, r))
    }

    /// An event happened in a channel. Returns what a matching rule did, if there is one.
    pub fn event(&mut self, channel: &str, kind: Kind, amount: f64) -> Option<Outcome> {
        if !self.cfg.enabled {
            return None;
        }
        self.event_in(channel, kind, amount, &foreground_title())
    }

    /// `event`, told which window is in front.
    fn event_in(&mut self, channel: &str, kind: Kind, amount: f64, front: &str) -> Option<Outcome> {
        let (game, rule) = self.pick(channel, kind, amount, front)?;
        let (gid, window, rule) = (game.id, game.window.clone(), rule.clone());
        let now = Instant::now();
        if let Some(t) = self.last.get(&(gid, rule.id)) {
            let wait = Duration::from_secs(rule.cooldown as u64);
            if now - *t < wait {
                return Some(Outcome::Cooling(rule.name, (wait - (now - *t)).as_secs() + 1));
            }
        }
        if !self.queue(&rule, &window, Duration::ZERO) {
            return Some(Outcome::Busy(rule.name));
        }
        self.last.insert((gid, rule.id), now);
        Some(Outcome::Fired(rule.name.clone(), rule.label()))
    }

    /// The Test button: presses the rule's key after a few seconds, time enough to switch to the game.
    pub fn test(&mut self, rule: &Rule, window: &str, delay: Duration) {
        if rule.vk != 0 {
            self.queue(rule, window, delay);
        }
    }

    fn queue(&mut self, rule: &Rule, window: &str, delay: Duration) -> bool {
        if self.waiting.load(Ordering::SeqCst) >= MAX_QUEUE {
            return false;
        }
        let tx = self.tx.get_or_insert_with(|| spawn_presser(self.waiting.clone(), self.status.clone()));
        let hold = Duration::from_millis((rule.hold.clamp(0.0, 30.0) * 1000.0) as u64);
        self.waiting.fetch_add(1, Ordering::SeqCst);
        if tx.send(Press { keys: rule.keys(), gap: rule.then.then(|| Duration::from_millis((rule.gap.clamp(0.0, 10.0) * 1000.0) as u64)), key: rule.label(), hold, delay, window: window.trim().to_lowercase() }).is_err() {
            self.waiting.fetch_sub(1, Ordering::SeqCst);
            return false;
        }
        true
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
    pub fn tip(&self, login: &str, text: &str) -> Option<(String, f64)> {
        if !self.cfg.tip_bots.iter().any(|b| b.eq_ignore_ascii_case(login)) {
            return None;
        }
        let lower = text.to_lowercase();
        if !["tipped", "donated", "tip", "donation"].iter().any(|w| lower.contains(w)) {
            return None;
        }
        let amount = money(text)?;
        // "Joey just tipped $5.00!" or "Thank you @Joey for the donation of $5.00"
        let name = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '_').to_string();
        let who = text.split_whitespace().find(|w| w.starts_with('@')).or_else(|| text.split_whitespace().next()).map(name).filter(|n| !n.is_empty()).unwrap_or_else(|| "Someone".into());
        Some((who, amount))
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
        if !["followed", "for the follow", "for following", "new follower"].iter().any(|w| lower.contains(w)) || money(text).is_some() {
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

/// The first amount of money in a text: "$5.00", "CA$12", "€5,50", "¥500".
pub fn money(text: &str) -> Option<f64> {
    let at = text.find(|c: char| "$£€¥₩₹₽".contains(c))?;
    number(&text[at..])
}

/// The first number in a text: "5", "5.00", "1,000.50", "5,50".
pub fn number(text: &str) -> Option<f64> {
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let s: String = text[start..].chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',').collect();
    let s = s.trim_end_matches(['.', ',']);
    // The last . or , is a decimal point when one or two digits follow it; any other is a thousands mark.
    let cut = s.rfind(['.', ',']).filter(|i| (1..=2).contains(&(s.len() - i - 1)));
    let (whole, frac) = match cut {
        Some(i) => (&s[..i], &s[i + 1..]),
        None => (s, ""),
    };
    let whole: String = whole.chars().filter(char::is_ascii_digit).collect();
    format!("{whole}.{}", if frac.is_empty() { "0" } else { frac }).parse().ok()
}

/// 5 -> "5", 5.5 -> "5.50"
pub fn amount_text(v: f64) -> String {
    if v.fract().abs() < 0.005 {
        format!("{v:.0}")
    } else {
        format!("{v:.2}")
    }
}

// ---------- pressing keys ----------

fn spawn_presser(waiting: Arc<AtomicUsize>, status: Arc<Mutex<String>>) -> Sender<Press> {
    let (tx, rx) = mpsc::channel::<Press>();
    let _ = std::thread::Builder::new().name("chaos".into()).stack_size(64 * 1024).spawn(move || {
        while let Ok(p) = rx.recv() {
            std::thread::sleep(p.delay);
            let front = foreground_title();
            let msg = if !p.window.is_empty() && !front.to_lowercase().contains(&p.window) {
                format!("Skipped {}: “{}” wasn't the window in front.", p.key, p.window)
            } else if press(&p.keys, p.hold, p.gap) {
                format!("Pressed {}.", p.key)
            } else {
                format!("Windows didn't let Sniddl press {}.", p.key)
            };
            *status.lock().unwrap() = msg;
            waiting.fetch_sub(1, Ordering::SeqCst);
            std::thread::sleep(GAP);
        }
    });
    tx
}

fn foreground_title() -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW};
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(GetForegroundWindow(), buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// The mouse buttons a rule can press instead of a key: (virtual-key code, name).
pub const MOUSE: [(u16, &str); 5] = [(0x01, "Left click"), (0x02, "Right click"), (0x04, "Middle click"), (0x05, "Mouse 4"), (0x06, "Mouse 5")];

/// Pushes one mouse button down, or lets it go, where the pointer is.
fn send_button(vk: u16, up: bool) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN,
        MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT,
    };
    // (button down, button up, which side button)
    let (down, release, data) = match vk {
        0x01 => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
        0x02 => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
        0x04 => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
        0x05 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 1),
        0x06 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 2),
        _ => return false,
    };
    let flags = if up { release } else { down };
    let input = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: data, dwFlags: flags, time: 0, dwExtraInfo: 0 } } };
    unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) == 1 }
}

/// Pushes one key down, or lets it go, by scan code, which is what games read.
fn send_key(vk: u16, up: bool) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MAPVK_VK_TO_VSC_EX,
    };
    if MOUSE.iter().any(|(m, _)| *m == vk) {
        return send_button(vk, up);
    }
    let sc = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC_EX) };
    if sc == 0 {
        return false;
    }
    // Arrows, Insert/Delete, Home/End, Page Up/Down and the right-hand Ctrl and Alt share scan
    // codes with number-pad keys and are told apart by an "extended" flag.
    let ext = sc & 0xff00 != 0 || matches!(vk, 0x21..=0x28 | 0x2D | 0x2E | 0x5B | 0x5C | 0x5D | 0x6F | 0x90 | 0xA3 | 0xA5);
    let mut flags = KEYEVENTF_SCANCODE;
    if ext {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    let input = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: 0, wScan: (sc & 0xff) as u16, dwFlags: flags, time: 0, dwExtraInfo: 0 } } };
    unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) == 1 }
}

/// Presses keys and mouse buttons. With a gap, one after another, each held and let go before
/// the next: E, wait, Left click. Without one, together: each goes down in order, they're held,
/// then let go in reverse, the way a person presses C + Left click.
fn press(keys: &[u16], hold: Duration, gap: Option<Duration>) -> bool {
    let mut ok = !keys.is_empty();
    if let Some(gap) = gap {
        for (i, vk) in keys.iter().enumerate() {
            if i > 0 {
                std::thread::sleep(gap);
            }
            ok &= send_key(*vk, false);
            std::thread::sleep(hold.max(Duration::from_millis(50)));
            ok &= send_key(*vk, true);
        }
        return ok;
    }
    for vk in keys {
        ok &= send_key(*vk, false);
        std::thread::sleep(Duration::from_millis(15));
    }
    std::thread::sleep(hold.max(Duration::from_millis(50)));
    for vk in keys.iter().rev() {
        ok &= send_key(*vk, true); // always let go, even if something failed
    }
    ok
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
    fn the_game_in_front_wins() {
        let mut e = engine(&[(1, Kind::Bits, 100.0, 0)]);
        let id = e.cfg.add_game(); // selects it
        let g = e.cfg.games.iter_mut().find(|g| g.id == id).unwrap();
        g.name = "Minecraft".into();
        g.window = "sniddl-test-minecraft".into();
        g.rules = vec![Rule { id: 1, name: "jump".into(), vk: 0x20, key: "Space".into(), ..Rule::default() }];
        // nothing recognised in front: the selected game
        assert_eq!(e.event_in("me", Kind::Bits, 100.0, "Discord"), Some(Outcome::Fired("jump".into(), "Space".into())));
        // the other game's window in front: its rules, even though it isn't selected
        assert_eq!(e.event_in("me", Kind::Bits, 100.0, &format!("x {NOWHERE} x")), Some(Outcome::Fired("r1".into(), "G".into())));
        // each game keeps its own cooldown
        assert!(matches!(e.event_in("me", Kind::Bits, 100.0, "Discord"), Some(Outcome::Cooling(..))));
    }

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

    /// Really presses F24 (a key nothing uses) and checks Windows saw it go down and come back up.
    /// Run by hand: cargo test presses_a_real_key -- --ignored
    #[test]
    #[ignore]
    fn presses_a_real_key() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
        let down = || unsafe { GetAsyncKeyState(0x87) } as u16 & 0x8000 != 0;
        assert!(!down());
        let t = std::thread::spawn(|| press(&[0x87, 0x86], Duration::from_millis(400), None));
        std::thread::sleep(Duration::from_millis(200));
        assert!(down(), "F24 should be held down");
        assert!(unsafe { GetAsyncKeyState(0x86) } as u16 & 0x8000 != 0, "F23 should be held down with it");
        assert!(t.join().unwrap());
        assert!(!down(), "F24 should be released");
    }

    #[test]
    fn mouse_buttons_have_names() {
        assert_eq!(key_name(0x01), "Left click");
        assert_eq!(key_name(0x02), "Right click");
        assert_eq!(key_name(0x47), "G");
        assert!(!send_button(0x47, false)); // not a mouse button: nothing is sent
    }

    /// Really presses F23 then F24, one after another, and checks they were never down together.
    /// Run by hand: cargo test presses_one_after_another -- --ignored
    #[test]
    #[ignore]
    fn presses_one_after_another() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
        let down = |vk: i32| unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000 != 0;
        let t = std::thread::spawn(|| press(&[0x86, 0x87], Duration::from_millis(300), Some(Duration::from_millis(300))));
        std::thread::sleep(Duration::from_millis(150));
        assert!(down(0x86) && !down(0x87), "first F23 alone");
        std::thread::sleep(Duration::from_millis(300));
        assert!(!down(0x86) && !down(0x87), "then the wait, nothing held");
        std::thread::sleep(Duration::from_millis(300));
        assert!(!down(0x86) && down(0x87), "then F24 alone");
        assert!(t.join().unwrap());
        assert!(!down(0x86) && !down(0x87));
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
    fn numbers() {
        assert_eq!(money("Joey just tipped $5.00!"), Some(5.0));
        assert_eq!(money("CA$12"), Some(12.0));
        assert_eq!(money("€5,50 danke"), Some(5.5));
        assert_eq!(money("$1,000.50"), Some(1000.5));
        assert_eq!(money("¥1,000"), Some(1000.0));
        assert_eq!(money("thanks for 5 bits"), None);
        assert_eq!(number("Gifted 20 memberships"), Some(20.0));
        assert_eq!(amount_text(5.0), "5");
        assert_eq!(amount_text(5.5), "5.50");
    }

    #[test]
    fn biggest_rule_wins() {
        let mut e = engine(&[(1, Kind::Money, 5.0, 0), (2, Kind::Money, 10.0, 0), (3, Kind::Bits, 100.0, 0)]);
        assert_eq!(e.event_in("me", Kind::Money, 4.0, ""), None);
        assert_eq!(e.event_in("me", Kind::Money, 7.0, ""), Some(Outcome::Fired("r1".into(), "G".into())));
        assert_eq!(e.event_in("me", Kind::Money, 25.0, ""), Some(Outcome::Fired("r2".into(), "G".into())));
        assert_eq!(e.event_in("me", Kind::Bits, 99.0, ""), None);
    }

    #[test]
    fn only_your_channel_and_only_when_on() {
        let mut e = engine(&[(1, Kind::Bits, 100.0, 0)]);
        assert_eq!(e.event_in("someone_else", Kind::Bits, 500.0, ""), None);
        e.cfg.enabled = false;
        assert_eq!(e.event_in("me", Kind::Bits, 500.0, ""), None);
    }

    #[test]
    fn cooldown() {
        let mut e = engine(&[(1, Kind::Bits, 100.0, 30)]);
        assert!(matches!(e.event_in("me", Kind::Bits, 100.0, ""), Some(Outcome::Fired(..))));
        assert!(matches!(e.event_in("me", Kind::Bits, 100.0, ""), Some(Outcome::Cooling(_, 1..=30))));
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

    #[test]
    fn tips_from_bots_only() {
        let e = Engine::new();
        assert_eq!(e.tip("streamelements", "Joey just tipped $5.00 PogChamp"), Some(("Joey".into(), 5.0)));
        assert_eq!(e.tip("StreamLabs", "Thank you @Joey! for the donation of £10"), Some(("Joey".into(), 10.0)));
        assert_eq!(e.tip("joey", "Joey just tipped $500.00"), None);
        assert_eq!(e.tip("streamelements", "the giveaway prize is $50"), None);
    }
}
