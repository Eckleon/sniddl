//! Small helpers: colours, names, times, badges and link/mention detection.
use egui::Color32;

pub const DEFAULT_COLORS: [[u8; 3]; 15] = [
    [0xFF, 0x00, 0x00], [0x00, 0x00, 0xFF], [0x00, 0xFF, 0x00], [0xB2, 0x22, 0x22], [0xFF, 0x7F, 0x50],
    [0x9A, 0xCD, 0x32], [0xFF, 0x45, 0x00], [0x2E, 0x8B, 0x57], [0xDA, 0xA5, 0x20], [0xD2, 0x69, 0x1E],
    [0x5F, 0x9E, 0xA0], [0x1E, 0x90, 0xFF], [0xFF, 0x69, 0xB4], [0x8A, 0x2B, 0xE2], [0x00, 0xFF, 0x7F],
];

/// Same colour Twitch-less users got in the web version (h = h*31 + code unit).
pub fn hash_color(s: &str) -> [u8; 3] {
    let mut h: i32 = 0;
    for c in s.encode_utf16() {
        h = h.wrapping_mul(31).wrapping_add(c as i32);
    }
    DEFAULT_COLORS[((h as i64).unsigned_abs() % DEFAULT_COLORS.len() as u64) as usize]
}

pub fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let s = s.strip_prefix('#')?;
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// Keep user colours readable on the current background (clamp lightness, cap saturation).
pub fn readable(rgb: [u8; 3], light: bool) -> Color32 {
    let (r, g, b) = (rgb[0] as f32 / 255.0, rgb[1] as f32 / 255.0, rgb[2] as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let mut l = (max + min) / 2.0;
    let (mut h, mut s) = (0.0, 0.0);
    if max != min {
        let d = max - min;
        s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
        h = if max == r {
            (g - b) / d + if g < b { 6.0 } else { 0.0 }
        } else if max == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        h /= 6.0;
    }
    l = if light { l.clamp(0.25, 0.42) } else { l.clamp(0.58, 0.82) };
    s = s.min(0.9);
    let (r, g, b) = hsl_to_rgb(h, s, l);
    Color32::from_rgb((r * 255.0).round() as u8, (g * 255.0).round() as u8, (b * 255.0).round() as u8)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    if s == 0.0 {
        return (l, l, l);
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue = |mut t: f32| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    (hue(h + 1.0 / 3.0), hue(h), hue(h - 1.0 / 3.0))
}

pub fn fmt_time(ms: Option<i64>) -> String {
    use chrono::TimeZone;
    let t = ms
        .and_then(|m| chrono::Local.timestamp_millis_opt(m).single())
        .unwrap_or_else(chrono::Local::now);
    t.format("%-I:%M %p").to_string()
}

pub fn fmt_dur(s: u64) -> String {
    if s < 60 {
        format!("{s} seconds")
    } else if s < 3600 {
        format!("{} minutes", (s as f64 / 60.0).round())
    } else if s < 86400 {
        format!("{} hours", (s as f64 / 3600.0).round())
    } else {
        format!("{} days", (s as f64 / 86400.0).round())
    }
}

/// "xQc", "#xqc", "https://twitch.tv/xqc?foo" -> "xqc". None if it can't be a channel name.
pub fn normalize(input: &str) -> Option<String> {
    let mut s = input.trim().to_lowercase();
    for p in ["https://", "http://"] {
        if let Some(r) = s.strip_prefix(p) {
            s = r.to_string();
        }
    }
    for p in ["www.", "m."] {
        if let Some(r) = s.strip_prefix(p) {
            s = r.to_string();
        }
    }
    if let Some(r) = s.strip_prefix("twitch.tv/") {
        s = r.to_string();
    }
    if let Some(r) = s.strip_prefix('#').or_else(|| s.strip_prefix('@')) {
        s = r.to_string();
    }
    let s: String = s.chars().take_while(|c| !matches!(c, '/' | '?' | '#') && !c.is_whitespace()).collect();
    let ok = (2..=25).contains(&s.len()) && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    ok.then_some(s)
}

fn is_word(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'
}

/// True when `lower_text` mentions `me` as a whole word (optionally with @).
pub fn is_mention(lower_text: &str, login: &str, me: &str) -> bool {
    if me.is_empty() || login == me {
        return false;
    }
    for (i, _) in lower_text.match_indices(me) {
        let before_ok = lower_text[..i].chars().next_back().map_or(true, |c| !is_word(c));
        let after_ok = lower_text[i + me.len()..].chars().next().map_or(true, |c| !is_word(c));
        if before_ok && after_ok {
            return true;
        }
    }
    false
}

pub fn link_url(token: &str) -> Option<String> {
    let lower = token.to_ascii_lowercase();
    let dotted = |rest: &str| {
        let t = rest.trim_end_matches('.');
        t.find('.').map_or(false, |i| i > 0 && i + 1 < t.len())
    };
    for p in ["https://", "http://"] {
        if let Some(rest) = lower.strip_prefix(p) {
            return dotted(rest).then(|| token.to_string());
        }
    }
    if let Some(rest) = lower.strip_prefix("www.") {
        return dotted(rest).then(|| format!("https://{token}"));
    }
    None
}

pub struct Badge {
    pub glyph: &'static str,
    pub color: [u8; 3],
    pub title: String,
}

fn badge_def(name: &str) -> Option<(&'static str, u32, &'static str)> {
    Some(match name {
        "broadcaster" => ("🎥", 0xe91916, "Streamer"),
        "moderator" => ("🛡", 0x00ad03, "Moderator"),
        "vip" => ("💎", 0xe005b9, "VIP"),
        "subscriber" => ("⭐", 0x8205b4, "Subscriber"),
        "founder" => ("🏅", 0x8205b4, "Founder"),
        "partner" => ("✔", 0x9146ff, "Verified"),
        "staff" => ("🔧", 0x000000, "Twitch staff"),
        "premium" => ("👑", 0x0e9dd9, "Prime Gaming"),
        "turbo" => ("⚡", 0x59399a, "Turbo"),
        "sub-gifter" => ("🎁", 0x8205b4, "Gift sub giver"),
        "bits" => ("💠", 0x9146ff, "Cheerer"),
        "artist-badge" | "artist" => ("🎨", 0x1f69ff, "Artist"),
        _ => return None,
    })
}

pub fn sub_months(badge_info: Option<&str>) -> Option<String> {
    badge_info?
        .split(',')
        .find_map(|b| b.strip_prefix("subscriber/"))
        .filter(|m| m.chars().all(|c| c.is_ascii_digit()) && !m.is_empty())
        .map(str::to_string)
}

pub fn parse_badges(tag: Option<&str>, months: Option<&str>) -> Vec<Badge> {
    let Some(tag) = tag.filter(|t| !t.is_empty()) else { return Vec::new() };
    tag.split(',')
        .filter_map(|b| {
            let (name, ver) = b.split_once('/').unwrap_or((b, ""));
            let (glyph, c, title) = badge_def(name)?;
            let mut title = title.to_string();
            let mo = months.unwrap_or(ver);
            if name == "subscriber" && !mo.is_empty() {
                title += &format!(" ({mo} month{})", if mo == "1" { "" } else { "s" });
            }
            Some(Badge { glyph, color: [(c >> 16) as u8, (c >> 8) as u8, c as u8], title })
        })
        .collect()
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
