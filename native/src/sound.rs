//! The five built-in alert sounds, baked into the .exe and played by Windows itself
//! (PlaySound), so there's no audio thread or audio library running in the background.
use std::sync::Mutex;
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

pub const SOUNDS: [(&str, &str, &[u8]); 5] = [
    ("pop", "Pop", include_bytes!("../assets/sounds/pop.wav")),
    ("chime", "Chime", include_bytes!("../assets/sounds/chime.wav")),
    ("ding", "Ding", include_bytes!("../assets/sounds/ding.wav")),
    ("bubble", "Bubble", include_bytes!("../assets/sounds/bubble.wav")),
    ("blip", "Blip", include_bytes!("../assets/sounds/blip.wav")),
];

/// The last sound at the last volume, ready to play. Windows reads straight from this buffer.
static READY: Mutex<Option<(usize, u32, Vec<u8>)>> = Mutex::new(None);

fn scaled(wav: &[u8], vol: f32) -> Vec<u8> {
    let mut out = wav.to_vec();
    // walk RIFF chunks to the "data" chunk and scale its 16-bit samples
    let mut p = 12;
    while p + 8 <= out.len() {
        let id = &out[p..p + 4];
        let len = u32::from_le_bytes([out[p + 4], out[p + 5], out[p + 6], out[p + 7]]) as usize;
        if id == b"data" {
            let end = (p + 8 + len).min(out.len());
            for s in out[p + 8..end].chunks_exact_mut(2) {
                let v = (i16::from_le_bytes([s[0], s[1]]) as f32 * vol).round().clamp(-32768.0, 32767.0) as i16;
                s.copy_from_slice(&v.to_le_bytes());
            }
            break;
        }
        p += 8 + len + (len & 1);
    }
    out
}

pub fn play(id: &str, volume: f32) {
    let idx = SOUNDS.iter().position(|s| s.0 == id).unwrap_or(1);
    let vol = (volume.clamp(0.0, 1.0) * 100.0).round() as u32;
    if vol == 0 {
        return;
    }
    let mut ready = READY.lock().unwrap();
    if !matches!(&*ready, Some((i, v, _)) if *i == idx && *v == vol) {
        // stop anything still playing from the old buffer before replacing it
        unsafe { PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0) };
        *ready = Some((idx, vol, scaled(SOUNDS[idx].2, vol as f32 / 100.0)));
    }
    if let Some((_, _, buf)) = &*ready {
        unsafe { PlaySoundW(buf.as_ptr() as *const u16, std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT) };
    }
}
