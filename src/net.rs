//! HTTP (emote lists, emote images) on a small pool of worker threads.
use crate::model::{EmoteDef, Shared};
use egui::{ColorImage, TextureHandle, TextureOptions};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Read;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub enum Job {
    GlobalEmotes,
    ChannelEmotes { channel: String, room_id: String },
    Image(Arc<str>),
}

static AGENT: OnceLock<ureq::Agent> = OnceLock::new();

pub fn agent() -> &'static ureq::Agent {
    AGENT.get_or_init(|| {
        let mut b = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(30))
            .user_agent(concat!("Sniddl/", env!("CARGO_PKG_VERSION")));
        if let Ok(tls) = native_tls::TlsConnector::new() {
            b = b.tls_connector(Arc::new(tls));
        }
        b.build()
    })
}

pub fn err(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, _) => format!("HTTP {code}"),
        ureq::Error::Transport(t) => t.to_string(),
    }
}

pub fn get_json(url: &str) -> Result<Value, String> {
    agent().get(url).call().map_err(err)?.into_json::<Value>().map_err(|e| e.to_string())
}

pub fn get_bytes(url: &str, max: u64) -> Result<Vec<u8>, String> {
    let resp = agent().get(url).call().map_err(err)?;
    let mut v = Vec::new();
    resp.into_reader().take(max).read_to_end(&mut v).map_err(|e| e.to_string())?;
    Ok(v)
}

// ---------- emote lists ----------

type List = Vec<(String, EmoteDef)>;

fn add_7tv(out: &mut List, e: &Value) {
    let (Some(url), Some(name)) = (e["data"]["host"]["url"].as_str(), e["name"].as_str()) else { return };
    let base = format!("https:{url}");
    out.push((name.to_string(), EmoteDef { url: format!("{base}/1x.webp").into(), big: format!("{base}/4x.webp").into(), source: "7TV" }));
}

fn add_bttv(out: &mut List, e: &Value) {
    let (Some(id), Some(code)) = (e["id"].as_str(), e["code"].as_str()) else { return };
    out.push((
        code.to_string(),
        EmoteDef {
            url: format!("https://cdn.betterttv.net/emote/{id}/1x").into(),
            big: format!("https://cdn.betterttv.net/emote/{id}/3x").into(),
            source: "BTTV",
        },
    ));
}

fn add_ffz(out: &mut List, e: &Value) {
    let (Some(code), Some(x1)) = (e["code"].as_str(), e["images"]["1x"].as_str()) else { return };
    let big = e["images"]["4x"].as_str().or(e["images"]["2x"].as_str()).unwrap_or(x1);
    out.push((code.to_string(), EmoteDef { url: x1.into(), big: big.into(), source: "FFZ" }));
}

fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

fn global_emotes() -> List {
    let mut out = Vec::new();
    if let Ok(v) = get_json("https://api.betterttv.net/3/cached/frankerfacez/emotes/global") {
        arr(&v).iter().for_each(|e| add_ffz(&mut out, e));
    }
    if let Ok(v) = get_json("https://api.betterttv.net/3/cached/emotes/global") {
        arr(&v).iter().for_each(|e| add_bttv(&mut out, e));
    }
    if let Ok(v) = get_json("https://7tv.io/v3/emote-sets/global") {
        arr(&v["emotes"]).iter().for_each(|e| add_7tv(&mut out, e));
    }
    out
}

fn channel_emotes(id: &str) -> List {
    let mut out = Vec::new();
    if let Ok(v) = get_json(&format!("https://api.betterttv.net/3/cached/frankerfacez/users/twitch/{id}")) {
        arr(&v).iter().for_each(|e| add_ffz(&mut out, e));
    }
    if let Ok(v) = get_json(&format!("https://api.betterttv.net/3/cached/users/twitch/{id}")) {
        arr(&v["channelEmotes"]).iter().chain(arr(&v["sharedEmotes"])).for_each(|e| add_bttv(&mut out, e));
    }
    if let Ok(v) = get_json(&format!("https://7tv.io/v3/users/twitch/{id}")) {
        arr(&v["emote_set"]["emotes"]).iter().for_each(|e| add_7tv(&mut out, e));
    }
    out
}

// ---------- images ----------

/// An emote. All frames of an animated one share one texture (a sprite sheet): thousands of
/// tiny textures cost far more memory in the graphics driver than a few larger ones.
pub struct Anim {
    tex: TextureHandle,
    cols: u32,
    sheet: [u32; 2],
    pub ends: Vec<u32>, // cumulative end time of each frame, ms
    pub size: [u32; 2],
}

impl Anim {
    /// Frame to show at `now_ms`, and ms until it changes (None when static).
    pub fn frame_at(&self, now_ms: u64, animate: bool) -> (usize, Option<u32>) {
        let total = *self.ends.last().unwrap_or(&0);
        if !animate || self.ends.len() < 2 || total == 0 {
            return (0, None);
        }
        let t = (now_ms % total as u64) as u32;
        let i = self.ends.partition_point(|&e| e <= t).min(self.ends.len() - 1);
        (i, Some(self.ends[i].saturating_sub(t).max(1)))
    }

    /// Texture and the part of it holding frame `i`, ready for `egui::Image`.
    pub fn frame(&self, i: usize, size: egui::Vec2) -> egui::Image<'static> {
        let (c, r) = (i as u32 % self.cols, i as u32 / self.cols);
        let (cw, ch) = (self.size[0] + GAP, self.size[1] + GAP);
        let (sw, sh) = (self.sheet[0] as f32, self.sheet[1] as f32);
        let min = egui::pos2((c * cw) as f32 / sw, (r * ch) as f32 / sh);
        let max = egui::pos2((c * cw + self.size[0]) as f32 / sw, (r * ch + self.size[1]) as f32 / sh);
        egui::Image::new((self.tex.id(), size)).uv(egui::Rect::from_min_max(min, max))
    }
}

/// Transparent pixels between frames on a sheet, so smooth scaling doesn't bleed into the next frame.
const GAP: u32 = 1;
const MAX_SHEET: u32 = 4096;

enum ImgState {
    Loading,
    Ready(Arc<Anim>),
    Failed,
}

struct ImgEntry {
    state: ImgState,
    last_used: Instant,
    big: bool, // a hover preview: large, so it's freed sooner
}

pub struct Images {
    map: HashMap<Arc<str>, ImgEntry>,
    jobs: Sender<Job>,
}

impl Images {
    pub fn new(jobs: Sender<Job>) -> Self {
        Self { map: HashMap::new(), jobs }
    }

    /// The image if it's ready; otherwise starts loading it (once).
    pub fn get(&mut self, url: &Arc<str>) -> Option<Arc<Anim>> {
        let now = Instant::now();
        match self.map.get_mut(url) {
            Some(e) => {
                e.last_used = now;
                match &e.state {
                    ImgState::Ready(a) => Some(a.clone()),
                    _ => None,
                }
            }
            None => {
                self.map.insert(url.clone(), ImgEntry { state: ImgState::Loading, last_used: now, big: false });
                let _ = self.jobs.send(Job::Image(url.clone()));
                None
            }
        }
    }

    /// Like `get`, for a large hover preview (freed soon after the mouse leaves).
    pub fn get_big(&mut self, url: &Arc<str>) -> Option<Arc<Anim>> {
        let a = self.get(url);
        if let Some(e) = self.map.get_mut(url) {
            e.big = true;
        }
        a
    }

    /// Frees emotes nobody has looked at for a while (they reload if they show up again).
    pub fn prune(&mut self, unused_for: Duration, big_unused_for: Duration) {
        self.map.retain(|_, e| {
            matches!(e.state, ImgState::Loading) || e.last_used.elapsed() < if e.big { big_unused_for } else { unused_for }
        });
    }
}

const MAX_FRAMES: usize = 150;

fn decode(bytes: &[u8]) -> Result<(Vec<ColorImage>, Vec<u32>), String> {
    use image::codecs::{gif::GifDecoder, webp::WebPDecoder};
    use image::{AnimationDecoder, ImageFormat};
    use std::io::Cursor;
    let e = |e: image::ImageError| e.to_string();
    let frames: Vec<image::Frame> = match image::guess_format(bytes).map_err(e)? {
        ImageFormat::Gif => GifDecoder::new(Cursor::new(bytes)).map_err(e)?.into_frames().take(MAX_FRAMES).collect::<Result<_, _>>().map_err(e)?,
        ImageFormat::WebP => {
            let d = WebPDecoder::new(Cursor::new(bytes)).map_err(e)?;
            if d.has_animation() {
                d.into_frames().take(MAX_FRAMES).collect::<Result<_, _>>().map_err(e)?
            } else {
                vec![image::Frame::new(image::DynamicImage::from_decoder(d).map_err(e)?.to_rgba8())]
            }
        }
        _ => vec![image::Frame::new(image::load_from_memory(bytes).map_err(e)?.to_rgba8())],
    };
    if frames.is_empty() {
        return Err("no frames".into());
    }
    let mut imgs = Vec::with_capacity(frames.len());
    let mut delays = Vec::with_capacity(frames.len());
    for f in frames {
        let (n, d) = f.delay().numer_denom_ms();
        let ms = if d == 0 { 100 } else { n / d };
        delays.push(if ms <= 10 { 100 } else { ms }); // same rule browsers use
        let buf = f.into_buffer();
        let size = [buf.width() as usize, buf.height() as usize];
        imgs.push(ColorImage::from_rgba_unmultiplied(size, buf.as_raw()));
    }
    Ok((imgs, delays))
}

fn load_image(url: &Arc<str>, ctx: &egui::Context) -> Option<Anim> {
    let bytes = get_bytes(url, 8 << 20).ok()?;
    let (mut imgs, mut delays) = decode(&bytes).ok()?;
    let [w, h] = imgs[0].size;
    let (w, h) = (w as u32, h as u32);
    if w == 0 || h == 0 || w > MAX_SHEET || h > MAX_SHEET {
        return None;
    }
    let (cw, ch) = (w + GAP, h + GAP);
    let cols = ((MAX_SHEET + GAP) / cw).max(1);
    let fit = cols * ((MAX_SHEET + GAP) / ch).max(1);
    if imgs.len() as u32 > fit {
        // Too many frames for one sheet: keep every n-th frame and stretch its time to match.
        let step = (imgs.len() as u32).div_ceil(fit) as usize;
        imgs = imgs.into_iter().step_by(step).collect();
        delays = delays.chunks(step).map(|c| c.iter().sum()).collect();
    }
    let n = imgs.len() as u32;
    let cols = cols.min(n);
    let rows = n.div_ceil(cols);
    let sheet = [cols * cw - GAP, rows * ch - GAP];
    let mut px = vec![egui::Color32::TRANSPARENT; (sheet[0] * sheet[1]) as usize];
    for (i, img) in imgs.iter().enumerate() {
        if img.size != [w as usize, h as usize] {
            continue;
        }
        let (x0, y0) = ((i as u32 % cols) * cw, (i as u32 / cols) * ch);
        for y in 0..h {
            let dst = ((y0 + y) * sheet[0] + x0) as usize;
            let src = (y * w) as usize;
            px[dst..dst + w as usize].copy_from_slice(&img.pixels[src..src + w as usize]);
        }
    }
    drop(imgs);
    let image = ColorImage { size: [sheet[0] as usize, sheet[1] as usize], pixels: px };
    let tex = ctx.load_texture(url.to_string(), image, TextureOptions::LINEAR);
    let mut acc = 0;
    let ends = delays.iter().map(|d| {
        acc += d;
        acc
    }).collect();
    Some(Anim { tex, cols, sheet, ends, size: [w, h] })
}

pub fn spawn_workers(n: usize, rx: Receiver<Job>, shared: Arc<Mutex<Shared>>, images: Arc<Mutex<Images>>, ctx: egui::Context) {
    let rx = Arc::new(Mutex::new(rx));
    for k in 0..n {
        let (rx, shared, images, ctx) = (rx.clone(), shared.clone(), images.clone(), ctx.clone());
        std::thread::Builder::new()
            .name(format!("net{k}"))
            .stack_size(1 << 20)
            .spawn(move || loop {
                let job = match rx.lock().unwrap().recv() {
                    Ok(j) => j,
                    Err(_) => return,
                };
                match job {
                    Job::GlobalEmotes => {
                        let list = global_emotes();
                        shared.lock().unwrap().add_emotes(None, list);
                    }
                    Job::ChannelEmotes { channel, room_id } => {
                        let list = channel_emotes(&room_id);
                        shared.lock().unwrap().add_emotes(Some(&channel), list);
                    }
                    Job::Image(url) => {
                        let state = match load_image(&url, &ctx) {
                            Some(a) => ImgState::Ready(Arc::new(a)),
                            None => ImgState::Failed,
                        };
                        let mut im = images.lock().unwrap();
                        let big = im.map.get(&url).is_some_and(|e| e.big);
                        im.map.insert(url, ImgEntry { state, last_used: Instant::now(), big });
                        ctx.request_repaint();
                    }
                }
            })
            .expect("net thread");
    }
}
