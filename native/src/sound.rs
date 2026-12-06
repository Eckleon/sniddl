//! Alert sounds, played by Windows itself (PlaySound), so there's no audio thread or audio
//! library running in the background. Five are baked into the .exe; people can add their own
//! (mp3, mp4/m4a, wav, ogg, flac), which are decoded once into a short .wav when added.
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

pub const SOUNDS: [(&str, &str, &[u8]); 5] = [
    ("pop", "Pop", include_bytes!("../assets/sounds/pop.wav")),
    ("chime", "Chime", include_bytes!("../assets/sounds/chime.wav")),
    ("ding", "Ding", include_bytes!("../assets/sounds/ding.wav")),
    ("bubble", "Bubble", include_bytes!("../assets/sounds/bubble.wav")),
    ("blip", "Blip", include_bytes!("../assets/sounds/blip.wav")),
];

/// Custom sounds are saved as "file:<name>.wav" in the settings.
const CUSTOM: &str = "file:";
/// Longer files are cut here: an alert, not a song.
pub const MAX_SECS: f32 = 10.0;
/// File types the picker offers.
pub const EXTS: &[&str] = &["mp3", "mp4", "m4a", "aac", "wav", "ogg", "oga", "flac", "mka", "mkv", "webm"];

/// The last sound at the last volume, ready to play. Windows reads straight from this buffer.
static READY: Mutex<Option<(String, u32, Vec<u8>)>> = Mutex::new(None);

/// Where a 16-bit PCM .wav keeps its samples, as (start, end) byte offsets.
fn data_range(wav: &[u8]) -> Option<(usize, usize)> {
    let mut p = 12;
    while p + 8 <= wav.len() {
        let len = u32::from_le_bytes([wav[p + 4], wav[p + 5], wav[p + 6], wav[p + 7]]) as usize;
        if &wav[p..p + 4] == b"data" {
            return Some((p + 8, (p + 8 + len).min(wav.len())));
        }
        p += 8 + len + (len & 1);
    }
    None
}

fn scaled(wav: &[u8], vol: f32) -> Vec<u8> {
    let mut out = wav.to_vec();
    if let Some((a, b)) = data_range(&out) {
        for s in out[a..b].chunks_exact_mut(2) {
            let v = (i16::from_le_bytes([s[0], s[1]]) as f32 * vol).round().clamp(-32768.0, 32767.0) as i16;
            s.copy_from_slice(&v.to_le_bytes());
        }
    }
    out
}

/// The loudest sample of a built-in sound, so custom ones can be brought to the same level.
fn builtin_peak() -> f32 {
    let wav = SOUNDS[1].2;
    data_range(wav)
        .map(|(a, b)| wav[a..b].chunks_exact(2).map(|s| (i16::from_le_bytes([s[0], s[1]]) as f32).abs()).fold(0.0, f32::max))
        .filter(|&p| p > 0.0)
        .unwrap_or(20000.0)
}

/// The .wav bytes for a sound id. A custom sound whose file has gone missing falls back to Chime.
fn bytes_for(id: &str) -> Vec<u8> {
    if let Some(path) = custom_path(id) {
        if let Ok(b) = std::fs::read(path) {
            if data_range(&b).is_some() {
                return b;
            }
        }
    }
    let idx = SOUNDS.iter().position(|s| s.0 == id).unwrap_or(1);
    SOUNDS[idx].2.to_vec()
}

pub fn play(id: &str, volume: f32) {
    let vol = (volume.clamp(0.0, 1.0) * 100.0).round() as u32;
    if vol == 0 {
        return;
    }
    let mut ready = READY.lock().unwrap();
    if !matches!(&*ready, Some((i, v, _)) if i == id && *v == vol) {
        // stop anything still playing from the old buffer before replacing it
        unsafe { PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0) };
        *ready = Some((id.to_string(), vol, scaled(&bytes_for(id), vol as f32 / 100.0)));
    }
    if let Some((_, _, buf)) = &*ready {
        unsafe { PlaySoundW(buf.as_ptr() as *const u16, std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT) };
    }
}

/// Forget the prepared buffer, e.g. before its file is deleted.
fn stop() {
    unsafe { PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0) };
    *READY.lock().unwrap() = None;
}

// ---------------- custom sounds ----------------

fn custom_path(id: &str) -> Option<PathBuf> {
    let name = id.strip_prefix(CUSTOM)?;
    // only a plain file name inside the sounds folder
    if name.is_empty() || name.contains(['/', '\\', ':']) || name.contains("..") {
        return None;
    }
    Some(crate::settings::sounds_dir().join(name))
}

/// The custom sounds that have been added, as (id, name), sorted by name.
pub fn custom() -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = std::fs::read_dir(crate::settings::sounds_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let file = e.file_name().into_string().ok()?;
            let stem = file.strip_suffix(".wav")?.to_string();
            Some((format!("{CUSTOM}{file}"), stem))
        })
        .collect();
    v.sort_by_key(|(_, n)| n.to_lowercase());
    v
}

pub fn remove(id: &str) {
    if let Some(p) = custom_path(id) {
        stop();
        let _ = std::fs::remove_file(p);
    }
}

/// Decodes an audio file (or the sound of a video) into a short alert and saves it.
/// Returns the new sound's id, or a message saying what went wrong.
pub fn import(src: &Path) -> Result<String, String> {
    let (rate, channels, mut samples) = decode(src)?;
    let ch = channels as usize;
    // skip the quiet lead-in many files have, keeping a few milliseconds before the sound starts
    let first = samples.iter().position(|s| s.unsigned_abs() > 300).ok_or("That file seems to be silent.")?;
    let lead = (rate as usize / 100) * ch; // 10 ms
    let start = (first / ch * ch).saturating_sub(lead);
    samples.drain(..start);
    let max = (MAX_SECS * rate as f32) as usize * ch;
    if samples.len() > max {
        samples.truncate(max);
        // fade the cut over the last 0.3 s instead of stopping mid-sound
        let fade = (rate as usize * 3 / 10).min(samples.len() / ch);
        let n = samples.len() / ch;
        for f in 0..fade {
            let g = f as f32 / fade as f32;
            for c in 0..ch {
                let i = (n - 1 - f) * ch + c;
                samples[i] = (samples[i] as f32 * g) as i16;
            }
        }
    }
    // bring it to the same loudness as the built-in sounds (at most 4x louder, so quiet hiss stays quiet)
    let peak = samples.iter().map(|s| (*s as f32).abs()).fold(0.0, f32::max);
    if peak > 0.0 {
        let gain = (builtin_peak() / peak).min(4.0);
        for s in samples.iter_mut() {
            *s = (*s as f32 * gain).round().clamp(-32768.0, 32767.0) as i16;
        }
    }

    let dir = crate::settings::sounds_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't make the sounds folder ({e})."))?;
    let stem: String = src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .chars()
        .map(|c| if c.is_alphanumeric() || " -_()".contains(c) { c } else { '_' })
        .take(40)
        .collect::<String>()
        .trim()
        .to_string();
    let stem = if stem.is_empty() { "My sound".to_string() } else { stem };
    let mut name = format!("{stem}.wav");
    let mut n = 2;
    while dir.join(&name).exists() {
        name = format!("{stem} {n}.wav");
        n += 1;
    }
    std::fs::write(dir.join(&name), wav(rate, channels, &samples)).map_err(|e| format!("Couldn't save the sound ({e})."))?;
    Ok(format!("{CUSTOM}{name}"))
}

/// A 16-bit PCM .wav file.
fn wav(rate: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * channels as u32 * 2).to_le_bytes());
    out.extend_from_slice(&(channels * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// Reads the first playable audio track, up to a little past MAX_SECS. Returns (rate, channels, interleaved samples);
/// anything with more than two channels is cut down to the front left and right.
fn decode(src: &Path) -> Result<(u32, u16, Vec<i16>), String> {
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::DecoderOptions;
    use symphonia::core::errors::Error;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;

    let file = std::fs::File::open(src).map_err(|e| format!("Couldn't open that file ({e})."))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = src.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let unknown = "Sniddl can't read that kind of file. Try an mp3, mp4, m4a, wav, ogg or flac.";
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|_| unknown.to_string())?;
    let mut format = probed.format;
    // a video file has a picture track too: use the first track we can actually decode
    let mut found = None;
    for t in format.tracks() {
        if let Ok(d) = symphonia::default::get_codecs().make(&t.codec_params, &DecoderOptions::default()) {
            found = Some((t.id, d));
            break;
        }
    }
    let (track, mut dec) = found.ok_or("That file has no sound Sniddl can play (it might use a format like Opus that isn't supported).")?;

    let mut rate = 0u32;
    let mut chans = 0usize;
    let mut out: Vec<i16> = Vec::new();
    let mut buf: Option<SampleBuffer<i16>> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(_) => break, // end of file (or a broken tail: keep what we have)
        };
        if packet.track_id() != track {
            continue;
        }
        let decoded = match dec.decode(&packet) {
            Ok(d) => d,
            Err(Error::DecodeError(_)) => continue,
            Err(_) => break,
        };
        let spec = *decoded.spec();
        let n = spec.channels.count();
        if rate == 0 {
            rate = spec.rate;
            chans = n;
        }
        if spec.rate != rate || n != chans {
            break; // the stream changed shape partway; what we have is plenty for an alert
        }
        if buf.as_ref().map_or(true, |b| b.capacity() < decoded.capacity() * n) {
            buf = Some(SampleBuffer::new(decoded.capacity() as u64, spec));
        }
        let b = buf.as_mut().unwrap();
        b.copy_interleaved_ref(decoded);
        if n <= 2 {
            out.extend_from_slice(b.samples());
        } else {
            for frame in b.samples().chunks_exact(n) {
                out.extend_from_slice(&frame[..2]);
            }
        }
        // a few seconds of slack past the cut-off, for the silence that gets trimmed from the start
        if out.len() > ((MAX_SECS + 5.0) * rate as f32) as usize * chans.min(2) {
            break;
        }
    }
    if out.is_empty() || rate == 0 {
        return Err("Couldn't find any sound in that file.".into());
    }
    Ok((rate, chans.min(2) as u16, out))
}

#[cfg(test)]
mod tests {
    /// Imports every file in SNIDDL_TEST_SOUNDS (run with SNIDDL_DATA_DIR pointing somewhere disposable).
    #[test]
    fn import_files() {
        let Some(dir) = std::env::var_os("SNIDDL_TEST_SOUNDS") else { return };
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let r = super::import(&e.path());
            match &r {
                Ok(id) => {
                    let b = std::fs::read(super::custom_path(id).unwrap()).unwrap();
                    let ch = u16::from_le_bytes([b[22], b[23]]);
                    let rate = u32::from_le_bytes([b[24], b[25], b[26], b[27]]);
                    let (a, z) = super::data_range(&b).unwrap();
                    let secs = (z - a) as f32 / (rate as f32 * ch as f32 * 2.0);
                    let first = b[a..z].chunks_exact(2).position(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs() > 300).unwrap() / ch as usize;
                    println!("{:?} -> {id}: {rate} Hz, {ch} ch, {secs:.2} s, sound starts at {:.3} s", e.file_name(), first as f32 / rate as f32);
                }
                Err(err) => println!("{:?} -> error: {err}", e.file_name()),
            }
        }
        println!("custom list: {:?}", super::custom());
    }
}
