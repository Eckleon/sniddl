//! Ready-made Chaos Keys games, and codes for sharing one's own.
//!
//! Setups only use keys each game's published list of defaults gives; leave out any that aren't sure.
//! Valorant's has no clicks: Riot bans auto-clickers.
use crate::chaos::{key_name, Extra, Game, Kind, Rule, MAX_COMBO};

const SPACE: u16 = 0x20;
const TAB: u16 = 0x09;
const F5: u16 = 0x74;
const L_SHIFT: u16 = 0xA0;
const L_CTRL: u16 = 0xA2;
const CLICK: u16 = 0x01;
const fn k(c: char) -> u16 {
    c as u16
}

pub struct Setup {
    pub name: &'static str,
    exe: &'static str,
    /// Part of the window's title, used when the program's name isn't given
    window: &'static str,
    /// Rule name, what sets it off, at least how much, key, seconds held, cooldown
    rules: &'static [(&'static str, Kind, f64, u16, f32, u32)],
}

use Kind::{Bits, Gift, Money, Raid, Sub};
pub const SETUPS: [Setup; 7] = [
    Setup {
        name: "Valorant",
        exe: "VALORANT-Win64-Shipping.exe",
        window: "VALORANT",
        rules: &[
            ("Jump", Bits, 25.0, SPACE, 0.0, 5),
            ("Reload", Bits, 50.0, k('R'), 0.0, 10),
            ("Knife out", Bits, 100.0, k('3'), 0.0, 10),
            ("Drop weapon", Bits, 200.0, k('G'), 0.0, 20),
            ("Crouch", Bits, 300.0, L_CTRL, 3.0, 20),
            ("Use ultimate", Bits, 1000.0, k('X'), 0.0, 60),
            ("Drop weapon", Money, 5.0, k('G'), 0.0, 20),
            ("Crouch", Sub, 0.0, L_CTRL, 3.0, 10),
            ("Drop weapon", Raid, 5.0, k('G'), 0.0, 20),
        ],
    },
    Setup {
        name: "Minecraft",
        exe: "",
        window: "Minecraft",
        rules: &[
            ("Jump", Bits, 25.0, SPACE, 0.0, 5),
            ("Swap hands", Bits, 50.0, k('F'), 0.0, 10),
            ("Flip the camera", Bits, 100.0, F5, 0.0, 15),
            ("Drop your item", Bits, 200.0, k('Q'), 0.0, 20),
            ("Open inventory", Bits, 300.0, k('E'), 0.0, 20),
            ("Swing", Bits, 500.0, CLICK, 3.0, 30),
            ("Drop your item", Money, 5.0, k('Q'), 0.0, 20),
            ("Sneak", Sub, 0.0, L_SHIFT, 5.0, 10),
            ("Open inventory", Raid, 5.0, k('E'), 0.0, 20),
        ],
    },
    Setup {
        name: "Rust",
        exe: "RustClient.exe",
        window: "Rust",
        rules: &[
            ("Jump", Bits, 25.0, SPACE, 0.0, 5),
            ("Reload", Bits, 50.0, k('R'), 0.0, 10),
            ("Swap to slot 6", Bits, 100.0, k('6'), 0.0, 15),
            ("Open inventory", Bits, 200.0, TAB, 0.0, 20),
            ("Fire", Bits, 500.0, CLICK, 2.0, 30),
            ("Open inventory", Money, 5.0, TAB, 0.0, 20),
            ("Crouch", Sub, 0.0, L_CTRL, 5.0, 10),
            ("Fire", Raid, 5.0, CLICK, 2.0, 30),
        ],
    },
    Setup {
        name: "Fortnite",
        exe: "",
        window: "Fortnite",
        rules: &[
            ("Jump", Bits, 25.0, SPACE, 0.0, 5),
            ("Crouch", Bits, 100.0, L_CTRL, 0.0, 10),
            ("Open inventory", Bits, 200.0, TAB, 0.0, 20),
            ("Fire", Bits, 500.0, CLICK, 2.0, 30),
            ("Open inventory", Money, 5.0, TAB, 0.0, 20),
            ("Jump", Sub, 0.0, SPACE, 0.0, 5),
            ("Fire", Raid, 5.0, CLICK, 2.0, 30),
        ],
    },
    Setup {
        name: "Counter-Strike 2",
        exe: "cs2.exe",
        window: "Counter-Strike 2",
        rules: &[
            ("Jump", Bits, 25.0, SPACE, 0.0, 5),
            ("Inspect weapon", Bits, 50.0, k('F'), 0.0, 10),
            ("Reload", Bits, 75.0, k('R'), 0.0, 10),
            ("Knife out", Bits, 100.0, k('3'), 0.0, 10),
            ("Drop weapon", Bits, 200.0, k('G'), 0.0, 20),
            ("Spray", Bits, 500.0, CLICK, 2.0, 30),
            ("Drop weapon", Money, 5.0, k('G'), 0.0, 20),
            ("Crouch", Sub, 0.0, L_CTRL, 3.0, 10),
            ("Drop weapon", Raid, 5.0, k('G'), 0.0, 20),
        ],
    },
    Setup {
        name: "Apex Legends",
        exe: "",
        window: "Apex Legends",
        rules: &[
            ("Jump", Bits, 25.0, SPACE, 0.0, 5),
            ("Inspect weapon", Bits, 50.0, k('N'), 0.0, 10),
            ("Reload", Bits, 75.0, k('R'), 0.0, 10),
            ("Holster weapon", Bits, 150.0, k('3'), 0.0, 15),
            ("Use tactical", Bits, 300.0, k('Q'), 0.0, 30),
            ("Use ultimate", Bits, 1000.0, k('Z'), 0.0, 60),
            ("Holster weapon", Money, 5.0, k('3'), 0.0, 15),
            ("Crouch", Sub, 0.0, L_CTRL, 3.0, 10),
            ("Use tactical", Raid, 5.0, k('Q'), 0.0, 30),
        ],
    },
    Setup {
        name: "GTA V",
        exe: "",
        window: "Grand Theft Auto V",
        rules: &[
            ("Jump or handbrake", Bits, 50.0, SPACE, 1.0, 10),
            ("Change camera", Bits, 100.0, k('V'), 0.0, 15),
            ("Look behind you", Bits, 200.0, k('C'), 3.0, 20),
            ("Get out of the car", Bits, 500.0, k('F'), 0.0, 30),
            ("Get out of the car", Money, 5.0, k('F'), 0.0, 30),
            ("Look behind you", Sub, 0.0, k('C'), 3.0, 10),
            ("Get out of the car", Gift, 5.0, k('F'), 0.0, 30),
        ],
    },
];

impl Setup {
    pub fn game(&self) -> Game {
        let rules = self.rules.iter().zip(1..).map(|(&(name, kind, min, vk, hold, cooldown), id)| Rule { id, name: name.into(), kind, min, vk, key: key_name(vk), hold, cooldown, ..Rule::default() }).collect();
        Game { name: self.name.into(), window: self.window.into(), exe: self.exe.into(), rules, ..Game::default() }
    }
}

const TAG: &str = "SNIDDL1-";
const MAX_CODE: usize = 40_000;
const MAX_RULES: usize = 60;

/// A game as a code that can be pasted into a chat and back into another Sniddl.
pub fn to_code(game: &Game) -> String {
    format!("{TAG}{}", b64(&serde_json::to_vec(game).unwrap_or_default()))
}

/// The game in a code. It comes from someone else, so nothing in it is taken as it is.
pub fn from_code(code: &str) -> Option<Game> {
    let code: String = code.chars().filter(|c| !c.is_whitespace() && *c != '`').take(MAX_CODE + 1).collect();
    if code.len() > MAX_CODE {
        return None;
    }
    let g: Game = serde_json::from_slice(&unb64(code.strip_prefix(TAG)?)?).ok()?;
    // the name of a program, never a path to one
    let exe = if g.exe.contains(['/', '\\', ':']) { String::new() } else { clean(&g.exe, 80) };
    let rules: Vec<Rule> = g.rules.iter().take(MAX_RULES).zip(1..).filter_map(|(r, id)| rule(r, id)).collect();
    (!rules.is_empty()).then(|| Game { id: 0, name: clean(&g.name, 40), window: clean(&g.window, 80), exe, rules })
}

fn rule(r: &Rule, id: u32) -> Option<Rule> {
    let keys = r.keys();
    if keys.is_empty() || !keys.iter().all(|vk| allowed(*vk)) {
        return None;
    }
    let within = |v: f32, lo: f32, hi: f32| if v.is_finite() { v.clamp(lo, hi) } else { lo };
    Some(Rule {
        id,
        // rewards belong to the channel that made them: off until one is picked, as none means any
        on: r.on && r.kind != Kind::Points,
        name: clean(&r.name, 40),
        kind: r.kind,
        min: if r.min.is_finite() { r.min.clamp(0.0, 1_000_000.0) } else { r.kind.default_min() },
        reward: String::new(),
        reward_name: String::new(),
        vk: keys[0],
        // named here, so a code can't call a key something it isn't
        key: key_name(keys[0]),
        more: keys[1..].iter().take(MAX_COMBO - 1).map(|vk| Extra { vk: *vk, key: key_name(*vk) }).collect(),
        then: r.then,
        gap: within(r.gap, 0.0, 10.0),
        hold: within(r.hold, 0.0, 30.0),
        again: r.again,
        cooldown: r.cooldown.min(3600),
    })
}

/// Keys that can be picked by hand, without the ones that reach outside a game (Windows,
/// menu, sleep, browser and media keys).
fn allowed(vk: u16) -> bool {
    matches!(vk, 0x01 | 0x02 | 0x04..=0x06 | 0x08 | 0x09 | 0x0D | 0x14 | 0x1B | 0x20..=0x28 | 0x2D | 0x2E | 0x30..=0x39 | 0x41..=0x5A | 0x60..=0x87 | 0x90 | 0x91 | 0xA0..=0xA5 | 0xBA..=0xC0 | 0xDB..=0xDF | 0xE2)
}

fn clean(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_string()
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn b64(data: &[u8]) -> String {
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            out.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

fn unb64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for c in s.as_bytes().chunks(4) {
        if c.len() == 1 {
            return None;
        }
        let mut n = 0u32;
        for i in 0..4 {
            let v = match c.get(i) {
                Some(b) => B64.iter().position(|x| x == b)? as u32,
                None => 0,
            };
            n = n << 6 | v;
        }
        out.extend_from_slice(&n.to_be_bytes()[1..c.len()]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setups_are_ready_to_use() {
        for s in &SETUPS {
            let g = s.game();
            assert!(!g.is_valorant() || !g.clicks(), "clicking can get a Valorant account banned");
            assert!(g.guard() != Default::default(), "{} would press keys in any window", s.name);
            for r in &g.rules {
                assert!(allowed(r.vk) && !r.key.is_empty(), "{}: {}", s.name, r.name);
                // two rules with the same price would leave one that never runs
                assert_eq!(g.rules.iter().filter(|o| o.kind == r.kind && o.min == r.min).count(), 1, "{}: {}", s.name, r.name);
            }
        }
    }

    #[test]
    fn a_code_brings_a_game_back() {
        for s in &SETUPS {
            let g = s.game();
            assert!(from_code(&to_code(&g)).unwrap() == g, "{}", s.name);
        }
        let mut g = SETUPS[0].game();
        g.name = "Ma partie 🎮 é".into();
        g.rules[0].more = vec![Extra { vk: 0x43, key: "C".into() }];
        let code = to_code(&g);
        // pasted from Discord, wrapped and in backticks
        let (a, b) = code.split_at(50);
        assert!(from_code(&format!(" `{a}\n{b}` ")).unwrap() == g);
        assert!(from_code("").is_none() && from_code("hello").is_none() && from_code(&code[..code.len() - 9]).is_none());
    }

    #[test]
    fn a_code_is_not_trusted() {
        let mut g = SETUPS[0].game();
        g.exe = r"C:\Windows\cmd.exe".into();
        g.rules.truncate(4);
        g.rules[0].key = "Harmless".into();
        g.rules[0].hold = 9999.0;
        g.rules[1].vk = 0x5B; // the Windows key
        g.rules[2].more = vec![Extra { vk: 0x5F, key: "Sleep".into() }];
        g.rules[3].kind = Kind::Points;
        g.rules[3].reward = "someone else's".into();
        let got = from_code(&to_code(&g)).unwrap();
        assert_eq!((got.exe.as_str(), got.rules.len()), ("", 2));
        assert_eq!((got.rules[0].key.as_str(), got.rules[0].hold), ("Space", 30.0));
        assert!(!got.rules[1].on && got.rules[1].reward.is_empty());
    }
}
