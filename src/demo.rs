//! Demo mode, for screenshots: made-up channels with made-up chat, nothing read from the internet.
//! Only in debug builds, and only with a separate settings folder so real settings are never
//! touched:
//!
//!   $env:SNIDDL_DATA_DIR = "$env:TEMP\sniddl-demo"; $env:SNIDDL_DEMO = "1"; cargo run
//!
//! SNIDDL_DEMO can also name the tab to start on (e.g. "novaplays"), and SNIDDL_OPEN_SETTINGS
//! starts with settings open.
use crate::model::{ChatIn, LiveInfo, Shared, ALL_KEY};
use crate::settings::Settings;
use crate::util::{self, Badge};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const ME: &str = "sam_plays";

/// (key, display name, viewers, stream title)
const CHANNELS: [(&str, u64, &str); 4] = [
    ("novaplays", 21_400, "ranked grind to Diamond, !discord"),
    ("kick:rileyroams", 2_400, "night drive across the map"),
    ("yt:@lofi_lounge", 4_900, "lofi beats to study and relax to"),
    ("tt:mika.makes", 870, "painting a tiny house, ask me anything"),
];

const PEOPLE: [(&str, [u8; 3]); 18] = [
    ("pixelfern", [0x5b, 0xc0, 0xeb]),
    ("quietstorm_42", [0xff, 0x7f, 0x50]),
    ("bytebandit", [0x9a, 0xcd, 0x32]),
    ("lunarmoth", [0xda, 0x70, 0xd6]),
    ("captain_toast", [0xff, 0xd7, 0x00]),
    ("mossy_rocks", [0x3c, 0xb3, 0x71]),
    ("velvetkoi", [0xff, 0x69, 0xb4]),
    ("orbit_otter", [0x1e, 0x90, 0xff]),
    ("saltyspud", [0xff, 0x8c, 0x00]),
    ("nightowl_jen", [0x8a, 0x2b, 0xe2]),
    ("tidewalker", [0x20, 0xb2, 0xaa]),
    ("crumbcake", [0xf4, 0xa4, 0x60]),
    ("glitchgarden", [0x7b, 0x68, 0xee]),
    ("ferngully_fan", [0x6b, 0x8e, 0x23]),
    ("dashwood", [0xcd, 0x5c, 0x5c]),
    ("honeybadge", [0xda, 0xa5, 0x20]),
    ("kitekid", [0x00, 0xce, 0xd1]),
    ("snowpea", [0x90, 0xee, 0x90]),
];

const LINES: [&str; 40] = [
    "that was so clean",
    "GG everyone",
    "how long have you been live?",
    "first time here, love the vibe",
    "what keyboard is that?",
    "no way that worked 😂",
    "clutch!!",
    "hi from Brazil 👋",
    "this song is a bop",
    "can you do the jump again?",
    "hydrate check",
    "the comeback is real",
    "chat is moving so fast today",
    "wait what just happened",
    "lets gooo",
    "I've been here since 2 hours ago lol",
    "is the giveaway still on?",
    "that's what I said!",
    "my dog is watching too 🐶",
    "ok that was actually a clutch play",
    "next round for sure",
    "this is so good",
    "can we get a clip of that",
    "I missed it, what happened?",
    "you got this",
    "the colours in this one are so nice",
    "what's the plan for tomorrow?",
    "brb making tea",
    "back! did I miss anything?",
    "that sky is gorgeous",
    "this is my favourite stream to study to",
    "late night crew where you at",
    "ok one more game",
    "200 IQ move",
    "lol the timing",
    "wow",
    "love this channel",
    "is this a new setup?",
    "the little house is so cute",
    "@sam_plays did you see that??",
];

pub fn on() -> bool {
    cfg!(debug_assertions) && std::env::var_os("SNIDDL_DEMO").is_some() && std::env::var_os("SNIDDL_DATA_DIR").is_some()
}

/// Settings that show off highlights and mentions.
pub fn settings(s: &mut Settings) {
    s.username = ME.into();
    s.highlights = vec!["clutch".into()];
    s.highlight_users = vec!["pixelfern".into()];
    s.open.clear();
}

/// Opens the made-up channels and keeps adding chat to them.
pub fn start(sh: &mut Shared, shared: Arc<Mutex<Shared>>, ctx: egui::Context) {
    *sh.twitch.info.lock().unwrap() = crate::twitch::Info {
        phase: crate::twitch::Phase::On,
        login: "novaplays".into(),
        followers: Some(1284),
        rewards: Some([("a", "Drop my gun", 500), ("b", "Make me jump", 1000)].map(|(id, title, cost)| crate::twitch::Reward { id: id.into(), title: title.into(), cost }).into()),
        fresh: false,
    };
    sh.open(ALL_KEY);
    for (key, viewers, title) in CHANNELS {
        sh.open(key);
        sh.set_joined(key, true);
        let since = chrono::Utc::now().timestamp() - 2 * 3600 - 1260;
        sh.set_live(key, LiveInfo { live: true, viewers: Some(viewers), title: title.into(), since: Some(since) });
    }
    // SNIDDL_DEMO=1 starts on All chats; any other value is the tab to start on
    let first = std::env::var("SNIDDL_DEMO").ok().filter(|v| sh.idx(v).is_some()).unwrap_or_else(|| ALL_KEY.into());
    sh.select(&first);
    // a screenful straight away, then a steady trickle
    let mut n = 0usize;
    for _ in 0..120 {
        add(sh, &mut n, true);
    }
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(700));
        add(&mut shared.lock().unwrap(), &mut n, false);
        ctx.request_repaint();
    });
}

fn add(sh: &mut Shared, n: &mut usize, quiet: bool) {
    // a simple shuffle that never repeats a pairing too soon
    let i = *n;
    *n += 1;
    let (key, _, _) = CHANNELS[(i * 7 + i / 3) % CHANNELS.len()];
    let (login, color) = PEOPLE[(i * 5 + 3) % PEOPLE.len()];
    let text = LINES[(i * 11 + 1) % LINES.len()];
    let mut badges = Vec::new();
    if i % 4 == 0 && !key.contains(':') {
        badges.push(Badge { glyph: "⭐", color: [0x82, 0x05, 0xb4], title: "Subscriber (14 months)".into() });
    }
    if i % 9 == 0 {
        badges.push(Badge { glyph: "🛡", color: [0x00, 0xad, 0x03], title: "Moderator".into() });
    }
    let body = sh.text_segs(key, text);
    sh.add_chat(
        key,
        ChatIn {
            login: login.into(),
            display: login.into(),
            color,
            badges,
            time: util::fmt_time(None),
            text: text.into(),
            body,
            msg_id: None,
            action: false,
            quiet,
        },
    );
}
