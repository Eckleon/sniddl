//! Settings saved as JSON in %APPDATA%\Sniddl. On first run they're carried over
//! from the old (Electron) Sniddl if it was used on this PC.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub theme: String, // dark | light | system
    pub font_size: f32,
    pub timestamps: bool,
    pub badges: bool,
    pub animate_emotes: bool,
    pub username: String,
    pub highlights: Vec<String>,
    pub highlight_users: Vec<String>,
    pub hidden_users: Vec<String>,
    pub recent: Vec<String>,
    pub open: Vec<String>,
    pub sound_when: String, // off | mentions | highlights | all
    pub sound: String,
    pub volume: f32,
    pub sound_muted: bool,
    pub sound_busy: String, // auto | every | fewer | much-fewer
    pub sound_softer: bool, // quieter sounds in busy chats
    pub muted_channels: Vec<String>,
    pub pinned: bool,
    pub window: Option<[f32; 4]>,
    /// Game overlay: a small see-through window on top of a game.
    pub overlay: bool,
    pub overlay_opacity: f32, // background, 0..1
    pub overlay_compact: bool, // hide time and badges
    pub overlay_window: Option<[f32; 4]>,
    /// The Chaos Keys add-on: donations press keys in your game.
    pub chaos: crate::chaos::Cfg,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "dark".into(),
            font_size: 14.0,
            timestamps: true,
            badges: true,
            animate_emotes: true,
            username: String::new(),
            highlights: Vec::new(),
            highlight_users: Vec::new(),
            hidden_users: Vec::new(),
            recent: Vec::new(),
            open: Vec::new(),
            sound_when: "all".into(),
            sound: "chime".into(),
            volume: 0.6,
            sound_muted: false,
            sound_busy: "auto".into(),
            sound_softer: true,
            muted_channels: Vec::new(),
            pinned: false,
            window: None,
            overlay: false,
            overlay_opacity: 0.45,
            overlay_compact: true,
            overlay_window: None,
            chaos: Default::default(),
        }
    }
}

fn electron_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("Sniddl")
}

/// Where settings are saved. SNIDDL_DATA_DIR overrides it (used by tests).
fn dir() -> PathBuf {
    std::env::var_os("SNIDDL_DATA_DIR").map(PathBuf::from).unwrap_or_else(electron_dir)
}

/// Custom alert sounds, converted to .wav when they're added.
pub fn sounds_dir() -> PathBuf {
    dir().join("sounds")
}

/// The Twitch sign-in, encrypted (see twitch.rs). Kept apart from the settings.
pub fn twitch_file() -> PathBuf {
    dir().join("twitch.bin")
}

fn file() -> PathBuf {
    dir().join("sniddl-native.json")
}

/// The last settings this version saved. An older Sniddl can't read newer settings and starts
/// over, but it doesn't touch this file.
fn backup() -> PathBuf {
    dir().join("sniddl-native.backup.json")
}

fn parse(text: &str) -> Option<Settings> {
    // a text editor may have added a byte-order mark
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

fn rule_count(v: &serde_json::Value) -> usize {
    v["chaos"]["games"].as_array().map_or(0, |g| g.iter().filter_map(|g| g["rules"].as_array()).map(Vec::len).sum())
}

/// Settings from the saved file and its backup, and whether to keep a copy of the saved file
/// because something in it couldn't be read.
fn restore(saved: Option<&str>, backup: Option<&str>) -> (Option<Settings>, bool) {
    let back = backup.and_then(parse);
    let Some(text) = saved else { return (back, false) };
    let Some(mut s) = parse(text) else { return (back, true) };
    let lost = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')).is_ok_and(|v| rule_count(&v) > s.chaos.games.iter().map(|g| g.rules.len()).sum());
    // An older version saved over them without the Chaos Keys rules. (Deleting every game in
    // this version empties the backup too.)
    if s.chaos.games.is_empty() && s.chaos.rules.is_empty() {
        if let Some(b) = back.filter(|b| !b.chaos.games.is_empty()) {
            s.chaos = b.chaos;
        }
    }
    (Some(s), lost)
}

pub fn load() -> Settings {
    let (saved, back) = (std::fs::read_to_string(file()).ok(), std::fs::read_to_string(backup()).ok());
    let (found, keep) = restore(saved.as_deref(), back.as_deref());
    if keep {
        let _ = std::fs::copy(file(), dir().join("sniddl-native.unreadable.json"));
    }
    if let Some(mut s) = found {
        s.chaos.migrate();
        return s;
    }
    migrate_from_electron().unwrap_or_default()
}

pub fn save(s: &Settings) {
    let _ = std::fs::create_dir_all(dir());
    if let Ok(json) = serde_json::to_vec_pretty(s) {
        for path in [file(), backup()] {
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, &json).is_ok() {
                let _ = std::fs::rename(&tmp, path);
            }
        }
    }
}

/// The Electron app kept its settings in Chromium's localStorage (LevelDB).
/// Recent writes sit uncompressed in its .log files, so look for the latest settings JSON there.
fn migrate_from_electron() -> Option<Settings> {
    let ls = electron_dir().join("Local Storage").join("leveldb");
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(ls)
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().map_or(false, |x| x == "log" || x == "ldb"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort();
    let mut found = None;
    for (_, p) in files {
        let Ok(bytes) = std::fs::read(&p) else { continue };
        let text: String = bytes.iter().map(|&b| b as char).collect(); // Latin-1 view
        let mut from = 0;
        while let Some(i) = text[from..].find("{\"theme\":") {
            let start = from + i;
            if let Some(json) = balanced(&text[start..]) {
                if let Ok(s) = serde_json::from_str::<Settings>(json) {
                    found = Some(s);
                }
            }
            from = start + 1;
        }
    }
    let mut s = found?;
    if s.font_size < 11.0 || s.font_size > 20.0 {
        s.font_size = 14.0;
    }
    s.window = None;
    s.overlay = false;
    Some(s)
}

fn balanced(s: &str) -> Option<&str> {
    let (mut depth, mut in_str, mut esc) = (0i32, false, false);
    for (i, c) in s.char_indices() {
        if in_str {
            match c {
                _ if esc => esc = false,
                '\\' => esc = true,
                '"' => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&s[..=i]);
                }
            }
            _ if (c as u32) < 0x20 => return None,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_survive_other_versions() {
        let mut s = Settings { username: "me".into(), ..Settings::default() };
        s.chaos.add_game();
        s.chaos.games[0].add_rule();
        let good = serde_json::to_string(&s).unwrap();
        let games = |r: &(Option<Settings>, bool)| r.0.as_ref().map(|s| s.chaos.games.len());

        // saved and read normally
        let r = restore(Some(&good), Some(&good));
        assert_eq!((games(&r), r.1), (Some(1), false));
        // an older version started over: the rules come back, its other settings stay
        let r = restore(Some(r#"{"username":"other"}"#), Some(&good));
        assert_eq!((games(&r), r.1, r.0.unwrap().username.as_str()), (Some(1), false, "other"));
        // damaged: use the backup and keep a copy
        let r = restore(Some("{oops"), Some(&good));
        assert_eq!((games(&r), r.1), (Some(1), true));
        assert!(restore(Some("{oops"), None).0.is_none());
        // a newer version's rule is skipped, and a copy kept
        let r = restore(Some(&good.replace("\"bits\"", "\"channel-points\"")), None);
        assert_eq!((r.0.unwrap().chaos.games[0].rules.len(), r.1), (0, true));
        // every game deleted here: they stay deleted
        let none = serde_json::to_string(&Settings::default()).unwrap();
        assert_eq!(games(&restore(Some(&none), Some(&none))), Some(0));
    }
}
