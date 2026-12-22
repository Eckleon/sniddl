//! The window: header with tabs, chat view, user cards, settings drawer, welcome screen.
//! egui only redraws when something changes (new chat, mouse, an animated emote on screen),
//! so a quiet Sniddl uses almost no CPU.
use crate::irc::IrcCmd;
use crate::model::{self, short_name, Busy, ChatCfg, Conn, Line, LineKind, Platform, Seg, Shared, SoundWhen, ALL_KEY};
use crate::net::{self, Images, Job};
use crate::settings::{self, Settings};
use crate::update::{self, State as Upd};
use crate::{platform, sound, util};
use egui::{
    pos2, vec2, Align, Align2, Area, Button, CentralPanel, Color32, Context, CornerRadius, CursorIcon, FontFamily, FontId, Frame, Id, Key,
    Label, Layout, Margin, Order, Pos2, Rect, Response, RichText, ScrollArea, Sense, Shadow, Slider, Stroke, StrokeKind, TextEdit, TextStyle,
    TextureHandle, TextureOptions, Theme, TopBottomPanel, Ui, UiBuilder, Visuals,
};
use egui::{ResizeDirection, ViewportCommand, WindowLevel};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Smallest the game overlay can be.
pub const OVERLAY_MIN: [f32; 2] = [220.0, 160.0];
const OVERLAY_DEFAULT: [f32; 2] = [340.0, 420.0];

#[derive(Clone, Copy)]
struct Pal {
    light: bool,
    bg: Color32,
    panel: Color32,
    panel2: Color32,
    border: Color32,
    text: Color32,
    muted: Color32,
    accent: Color32,
    accent_weak: Color32,
    hl: Color32,
    hl_border: Color32,
    mention: Color32,
    mention_border: Color32,
    notice: Color32,
}

fn rgb(h: u32) -> Color32 {
    Color32::from_rgb((h >> 16) as u8, (h >> 8) as u8, h as u8)
}
fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(r, g, b, (a * 255.0).round() as u8)
}

impl Pal {
    fn dark() -> Self {
        Self {
            light: false,
            bg: rgb(0x0f1115),
            panel: rgb(0x171a21),
            panel2: rgb(0x1f232c),
            border: rgb(0x2a2f3a),
            text: rgb(0xe7e9ee),
            muted: rgb(0x8b93a3),
            accent: rgb(0x8b5cf6),
            accent_weak: rgba(139, 92, 246, 0.16),
            hl: rgba(250, 204, 21, 0.10),
            hl_border: rgb(0xfacc15),
            mention: rgba(239, 68, 68, 0.13),
            mention_border: rgb(0xef4444),
            notice: rgba(139, 92, 246, 0.10),
        }
    }
    fn light() -> Self {
        Self {
            light: true,
            bg: rgb(0xf5f6fa),
            panel: rgb(0xffffff),
            panel2: rgb(0xeef0f5),
            border: rgb(0xe1e4eb),
            text: rgb(0x1b1e25),
            muted: rgb(0x677083),
            accent: rgb(0x7c3aed),
            accent_weak: rgba(124, 58, 237, 0.10),
            hl: rgba(250, 204, 21, 0.22),
            hl_border: rgb(0xfacc15),
            mention: rgba(239, 68, 68, 0.10),
            mention_border: rgb(0xef4444),
            notice: rgba(124, 58, 237, 0.07),
        }
    }
}

enum Action {
    Select(String),
    Close(String),
    Open(String),
    ToggleHl(String),
    ToggleHide(String),
    Overlay(bool),
    Lock(bool),
    ToggleChannelSound(String),
    ChaosTest(crate::chaos::Rule, crate::chaos::Game),
}

struct Card {
    channel: String,
    login: String,
    pos: Pos2,
    frame: u64,
}

pub struct App {
    shared: Arc<Mutex<Shared>>,
    images: Arc<Mutex<Images>>,
    irc: Sender<IrcCmd>,
    settings: Settings,
    saved: Settings,
    last_save: Instant,
    logo: TextureHandle,
    /// Twitch, YouTube and Kick logos, for marking messages in the combined tab
    plat_icons: [TextureHandle; 4],
    pal: Pal,
    style_key: Option<(bool, i32)>,
    started: Instant,
    frame_no: u64,
    next_anim: Option<u32>,
    last_prune: Instant,
    title: String,
    actions: Vec<Action>,
    cfg_dirty: bool,
    need_rehl: bool,
    need_hidden: bool,
    // panels and inputs
    drawer: bool,
    add_open: bool,
    add_text: String,
    add_err: bool,
    focus_add: bool,
    welcome_text: String,
    welcome_err: String,
    search_open: bool,
    search: String,
    focus_search: bool,
    search_counts: (usize, usize),
    card: Option<Card>,
    username_input: String,
    hl_input: String,
    hide_input: String,
    upd: update::Shared,
    upd_dismissed: Option<String>,
    upd_hide_ready: bool,
    // game overlay
    ctx: Context,
    locked: bool, // clicks pass through to the game
    lock_hint_until: Option<Instant>,
    mode_changed: Instant,
    hotkey_hit: Arc<AtomicBool>,
    hotkey_ok: bool,
    was_focused: bool,
    live: Option<(String, u32, u32, u32)>, // active channel: name, people chatting, messages a minute, busyness
    // YouTube, Kick and TikTok chats each have a reader thread; setting the flag stops it
    readers: std::collections::HashMap<String, Arc<AtomicBool>>,
    add_platform: Platform,
    // custom alert sounds: the ones added so far, an import running on its own thread, and its outcome
    custom_sounds: Vec<(String, String)>,
    sound_import: Option<Arc<Mutex<Option<Result<String, String>>>>>,
    sound_msg: Option<(String, bool)>, // text, is an error
    // Chaos Keys add-on: what the key presser did last, and the rule waiting for a key to be
    // picked (its id, which key of its combo, and whether every key has been let go since the click)
    chaos_ctl: Arc<crate::press::Ctl>,
    twitch: crate::twitch::Twitch,
    /// Picking the pause key; true once every key has been let go
    chaos_pause_pick: Option<bool>,
    /// Open windows for the game menu, and the frame they were last shown in
    chaos_windows: (u64, Vec<crate::press::Win>),
    chaos_capture: Option<(u32, usize, bool)>,
    chaos_bots_input: String,
    chaos_open: bool, // the Chaos Keys panel
    chaos_adding: bool, // choosing what game to add
    chaos_code: String,
}

const BOLD: &str = "bold";
fn bold() -> FontFamily {
    FontFamily::Name(BOLD.into())
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, settings: Settings) -> Self {
        let ctx = cc.egui_ctx.clone();
        platform::install_fonts(&ctx);
        platform::listen_for_show(ctx.clone());

        let (jobs, jobs_rx) = mpsc::channel();
        let shared = Arc::new(Mutex::new(Shared::new(jobs.clone())));
        let images = Arc::new(Mutex::new(Images::new(jobs.clone())));
        net::spawn_workers(4, jobs_rx, shared.clone(), images.clone(), ctx.clone());
        let _ = jobs.send(Job::GlobalEmotes);
        let irc = crate::irc::spawn(shared.clone(), ctx.clone());
        if !crate::demo::on() {
            crate::live::spawn_twitch_status(shared.clone(), ctx.clone());
        }

        let (px, w, h) = crate::logo_rgba();
        let logo = ctx.load_texture("logo", egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px), TextureOptions::LINEAR);
        let plat_icons = [("twitch", crate::TWITCH_PNG), ("youtube", crate::YOUTUBE_PNG), ("kick", crate::KICK_PNG), ("tiktok", crate::TIKTOK_PNG)].map(|(n, png)| {
            let (px, w, h) = crate::png_rgba(png);
            ctx.load_texture(n, egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px), TextureOptions::LINEAR)
        });

        let upd: update::Shared = Arc::new(Mutex::new(Upd::Idle));
        update::start_background_checks(upd.clone(), ctx.clone());
        let hotkey_hit = Arc::new(AtomicBool::new(false));
        let hotkey_ok = platform::listen_for_hotkey(ctx.clone(), hotkey_hit.clone());

        let chaos_ctl = shared.lock().unwrap().chaos.ctl.clone();
        let _ = chaos_ctl.ctx.set(ctx.clone());
        let twitch = shared.lock().unwrap().twitch.clone();
        if !crate::demo::on() {
            twitch.resume(&shared, &ctx);
        }
        let mut app = Self {
            chaos_ctl,
            twitch,
            chaos_pause_pick: None,
            chaos_windows: Default::default(),
            chaos_capture: None,
            chaos_adding: false,
            chaos_code: if cfg!(debug_assertions) { std::env::var("SNIDDL_CHAOS_CODE").unwrap_or_default() } else { String::new() },
            chaos_open: cfg!(debug_assertions) && std::env::var_os("SNIDDL_OPEN_CHAOS").is_some(),
            chaos_bots_input: settings.chaos.tip_bots.join(", "),
            shared: shared.clone(),
            images,
            irc,
            saved: settings.clone(),
            username_input: settings.username.clone(),
            settings,
            last_save: Instant::now(),
            logo,
            plat_icons,
            pal: Pal::dark(),
            style_key: None,
            started: Instant::now(),
            frame_no: 0,
            next_anim: None,
            last_prune: Instant::now(),
            title: String::new(),
            actions: Vec::new(),
            cfg_dirty: true,
            need_rehl: false,
            need_hidden: false,
            // debug builds can start with settings open, for testing (SNIDDL_OPEN_SETTINGS)
            drawer: cfg!(debug_assertions) && std::env::var_os("SNIDDL_OPEN_SETTINGS").is_some(),
            add_open: false,
            add_text: String::new(),
            add_err: false,
            focus_add: false,
            welcome_text: String::new(),
            welcome_err: String::new(),
            search_open: false,
            search: String::new(),
            focus_search: false,
            search_counts: (0, 0),
            card: None,
            hl_input: String::new(),
            hide_input: String::new(),
            upd,
            upd_dismissed: None,
            upd_hide_ready: false,
            ctx: ctx.clone(),
            locked: false,
            lock_hint_until: None,
            mode_changed: Instant::now(),
            hotkey_hit,
            hotkey_ok,
            was_focused: false,
            live: None,
            readers: Default::default(),
            add_platform: Platform::Twitch,
            custom_sounds: sound::custom(),
            sound_import: None,
            sound_msg: None,
        };
        if crate::demo::on() {
            crate::demo::settings(&mut app.settings);
        }
        let mut sh = shared.lock().unwrap();
        app.sync_cfg(&mut sh);
        if crate::demo::on() {
            crate::demo::start(&mut sh, shared.clone(), ctx.clone());
        }
        for name in app.settings.open.clone() {
            app.open_channel(&mut sh, &name, false);
        }
        drop(sh);
        app
    }

    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    fn note_anim(&mut self, wait: Option<u32>) {
        if let Some(w) = wait {
            self.next_anim = Some(self.next_anim.map_or(w, |n| n.min(w)));
        }
    }

    // ---------- settings <-> model ----------

    fn sync_cfg(&mut self, sh: &mut Shared) {
        let s = &self.settings;
        sh.cfg = ChatCfg {
            username: s.username.to_lowercase(),
            highlights: s.highlights.iter().map(|w| w.to_lowercase()).filter(|w| !w.is_empty()).collect(),
            highlight_users: s.highlight_users.clone(),
            hidden_users: s.hidden_users.clone(),
            sound_when: match s.sound_when.as_str() {
                "off" => SoundWhen::Off,
                "highlights" => SoundWhen::Highlights,
                "all" => SoundWhen::All,
                _ => SoundWhen::Mentions,
            },
            sound: s.sound.clone(),
            volume: s.volume,
            muted: s.sound_muted,
            busy: match s.sound_busy.as_str() {
                "every" => Busy::Every,
                "fewer" => Busy::Fewer,
                "much-fewer" => Busy::MuchFewer,
                _ => Busy::Auto,
            },
            softer: s.sound_softer,
            muted_channels: s.muted_channels.clone(),
        };
        sh.chaos.set_cfg(s.chaos.clone());
        if std::mem::take(&mut self.need_rehl) {
            sh.rehighlight();
        }
        if std::mem::take(&mut self.need_hidden) {
            sh.apply_hidden();
        }
        self.cfg_dirty = false;
    }

    fn open_channel(&mut self, sh: &mut Shared, input: &str, focus: bool) -> bool {
        let Some(name) = util::channel_key(input, Platform::Twitch) else { return false };
        if sh.open(&name) {
            match Platform::of(&name) {
                Platform::Twitch => {
                    let _ = self.irc.send(IrcCmd::Join(name.clone()));
                }
                Platform::YouTube | Platform::Kick => {
                    let stop = crate::live::spawn(name.clone(), self.shared.clone(), self.ctx.clone());
                    self.readers.insert(name.clone(), stop);
                }
                Platform::TikTok => {
                    let stop = crate::tiktok::spawn(name.clone(), self.shared.clone(), self.ctx.clone());
                    self.readers.insert(name.clone(), stop);
                }
                Platform::All => {}
            }
        }
        if name != ALL_KEY {
            self.settings.recent.retain(|r| *r != name);
            self.settings.recent.insert(0, name.clone());
            self.settings.recent.truncate(8);
        }
        if focus || sh.active.is_none() {
            sh.select(&name);
        }
        self.settings.open = sh.channels.iter().map(|c| c.name.clone()).collect();
        true
    }

    fn apply(&mut self, a: Action, sh: &mut Shared) {
        match a {
            Action::Select(n) => sh.select(&n),
            Action::Close(n) => {
                match Platform::of(&n) {
                    Platform::Twitch => {
                        let _ = self.irc.send(IrcCmd::Part(n.clone()));
                    }
                    _ => {
                        if let Some(stop) = self.readers.remove(&n) {
                            stop.store(true, Ordering::Relaxed);
                        }
                    }
                }
                if let Some(next) = sh.close(&n) {
                    sh.select(&next);
                }
                self.settings.open = sh.channels.iter().map(|c| c.name.clone()).collect();
                if self.card.as_ref().map_or(false, |c| c.channel == n) {
                    self.card = None;
                }
            }
            Action::Open(input) => {
                self.open_channel(sh, &input, true);
            }
            Action::ToggleHl(login) => {
                toggle(&mut self.settings.highlight_users, &login);
                self.cfg_dirty = true;
                self.need_rehl = true;
            }
            Action::ToggleHide(login) => {
                toggle(&mut self.settings.hidden_users, &login);
                self.cfg_dirty = true;
                self.need_hidden = true;
                self.card = None;
            }
            Action::Overlay(on) => self.set_overlay(sh, on),
            Action::ToggleChannelSound(name) => {
                toggle(&mut self.settings.muted_channels, &name);
                self.cfg_dirty = true;
            }
            Action::Lock(on) => self.set_locked(sh, on),
            Action::ChaosTest(rule, game) => {
                self.chaos_ctl.say(format!("Pressing {} in 3 seconds. Switch to your game…", rule.label()));
                sh.chaos.test(&game, &rule, Duration::from_secs(3));
            }
        }
    }

    // ---------- game overlay ----------

    /// Switches between the normal window and the small see-through overlay.
    fn set_overlay(&mut self, sh: &mut Shared, on: bool) {
        if self.settings.overlay == on {
            return;
        }
        let ctx = self.ctx.clone();
        self.settings.overlay = on;
        self.mode_changed = Instant::now();
        self.set_locked(sh, false);
        self.drawer = false;
        self.card = None;
        self.add_open = false;
        self.search_open = false;
        self.search.clear();
        if on {
            let cur = ctx.input(|i| i.viewport().outer_rect);
            let [x, y, w, h] = self.settings.overlay_window.unwrap_or_else(|| {
                // first time: same top-right corner as the normal window
                let r = cur.unwrap_or(Rect::from_min_size(pos2(80.0, 80.0), vec2(460.0, 760.0)));
                [r.right() - OVERLAY_DEFAULT[0] - 16.0, r.top() + 40.0, OVERLAY_DEFAULT[0], OVERLAY_DEFAULT[1]]
            });
            ctx.send_viewport_cmd(ViewportCommand::Decorations(false));
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(OVERLAY_MIN.into()));
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(w.max(OVERLAY_MIN[0]), h.max(OVERLAY_MIN[1]))));
            if platform::point_on_screen(x, y) {
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos2(x, y)));
            }
        } else {
            ctx.send_viewport_cmd(ViewportCommand::Decorations(true));
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(if self.settings.pinned { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal }));
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(vec2(340.0, 400.0)));
            let [x, y, w, h] = self.settings.window.unwrap_or([80.0, 80.0, 460.0, 760.0]);
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(w.max(340.0), h.max(400.0))));
            if platform::point_on_screen(x, y) {
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos2(x, y)));
            }
        }
        jump_to_live(sh);
        ctx.request_repaint();
    }

    /// Locked: the overlay can't be clicked; mouse clicks go to the game underneath.
    fn set_locked(&mut self, sh: &mut Shared, on: bool) {
        let on = on && self.settings.overlay;
        if on == self.locked {
            return;
        }
        self.locked = on;
        self.ctx.send_viewport_cmd(ViewportCommand::MousePassthrough(on));
        self.lock_hint_until = Some(Instant::now() + Duration::from_secs(if on { 4 } else { 2 }));
        if on {
            self.card = None;
            jump_to_live(sh);
        }
        self.ctx.request_repaint();
    }

    /// The bar along the top of the overlay (only while the mouse is over it), the resize grip,
    /// and the "locked" note.
    fn overlay_controls(&mut self, ctx: &Context, sh: &Shared) {
        let p = Pal::dark();
        let screen = ctx.screen_rect();
        let hovered = !self.locked && ctx.input(|i| i.pointer.has_pointer());
        let fresh = self.mode_changed.elapsed() < Duration::from_secs(3);
        if fresh {
            ctx.request_repaint_after(Duration::from_millis(3100).saturating_sub(self.mode_changed.elapsed()));
        }
        if !self.locked && (hovered || fresh) {
            let tabs: Vec<(String, u32, bool, Option<model::LiveInfo>)> = sh.channels.iter().map(|c| (c.name.clone(), c.unread, c.mention, tab_live(sh, &c.name, c.live.as_ref()))).collect();
            let active = sh.active.clone();
            Area::new(Id::new("ov-bar")).order(Order::Foreground).fixed_pos(screen.min + vec2(4.0, 4.0)).show(ctx, |ui| {
                Frame::new().fill(p.panel.gamma_multiply(0.94)).corner_radius(9).inner_margin(Margin::symmetric(6, 4)).show(ui, |ui| {
                    ui.set_width(screen.width() - 8.0 - 12.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        // the logo is the handle for moving the overlay
                        let (r, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click_and_drag());
                        ui.painter().image(self.logo.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                        if resp.drag_started() {
                            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                        }
                        resp.on_hover_cursor(CursorIcon::Grab).on_hover_text("Drag to move");
                        let right_w = 3.0 * 30.0 + 64.0 + 4.0 * 4.0;
                        let tabs_w = (ui.available_width() - right_w).max(20.0);
                        ui.allocate_ui_with_layout(vec2(tabs_w, 24.0), Layout::left_to_right(Align::Center), |ui| {
                            ScrollArea::horizontal()
                                .id_salt("ov-tabs")
                                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 3.0;
                                        for (name, unread, mention, live) in &tabs {
                                            let on = active.as_deref() == Some(name.as_str());
                                            let g = Platform::of(name).glyph();
                                            let short = short_name(name);
                                            let dot = if live.as_ref().map_or(false, |l| l.live) { " 🔴" } else { "" };
                                            let label = if *unread > 0 && !on { format!("{g} {short}{dot} · {}", unread.min(&99)) } else { format!("{g} {short}{dot}") };
                                            let col = if *mention && !on { p.mention_border } else { p.text };
                                            let b = Button::new(RichText::new(label).size(12.5).color(col)).selected(on).min_size(vec2(0.0, 22.0));
                                            if ui.add(b).clicked() {
                                                self.actions.push(Action::Select(name.clone()));
                                            }
                                        }
                                    });
                                });
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if icon_btn(ui, &p, "🗗", false, "Back to the normal window").clicked() {
                                self.actions.push(Action::Overlay(false));
                            }
                            let tip = if self.hotkey_ok {
                                "Lock: clicks go through to your game.\nPress Ctrl+Shift+O to unlock."
                            } else {
                                "Lock: clicks go through to your game.\nCtrl+Shift+O is taken by another app, so to unlock, switch to Sniddl with Alt+Tab or the taskbar."
                            };
                            if icon_btn(ui, &p, "🔒", false, tip).clicked() {
                                self.actions.push(Action::Lock(true));
                            }
                            ui.spacing_mut().slider_width = 64.0;
                            ui.visuals_mut().widgets.inactive.bg_fill = p.muted.gamma_multiply(0.45);
                            let mut v = (self.settings.overlay_opacity * 100.0).round();
                            if ui.add(Slider::new(&mut v, 0.0..=100.0).show_value(false).trailing_fill(true)).on_hover_text("Background: see-through ↔ solid").changed() {
                                self.settings.overlay_opacity = v / 100.0;
                            }
                        });
                    });
                });
            });
            // resize grip, bottom-right corner
            Area::new(Id::new("ov-grip")).order(Order::Foreground).fixed_pos(screen.max - vec2(18.0, 18.0)).show(ctx, |ui| {
                let (r, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::drag());
                let c = if resp.hovered() { Color32::WHITE } else { p.text };
                ui.painter().rect_filled(r, 5.0, Color32::from_black_alpha(150));
                for k in 0..3 {
                    let o = 4.0 + k as f32 * 4.0;
                    ui.painter().line_segment([pos2(r.right() - 3.0, r.bottom() - o), pos2(r.right() - o, r.bottom() - 3.0)], Stroke::new(1.5f32, c));
                }
                if resp.drag_started() {
                    ctx.send_viewport_cmd(ViewportCommand::BeginResize(ResizeDirection::SouthEast));
                }
                resp.on_hover_cursor(CursorIcon::ResizeNwSe);
            });
        }
        // shown whether the overlay is locked or not; a dark pill keeps it readable over any game
        if show_watermark() {
            Area::new(Id::new("ov-watermark")).order(Order::Foreground).anchor(Align2::LEFT_BOTTOM, vec2(6.0, -4.0)).interactable(false).show(ctx, |ui| {
                Frame::new().fill(Color32::from_black_alpha(110)).corner_radius(6).inner_margin(Margin::symmetric(6, 1)).show(ui, |ui| {
                    ui.label(RichText::new("Powered by sniddl.com").size(10.5).color(Color32::from_white_alpha(190)));
                });
            });
        }
        if let Some(until) = self.lock_hint_until {
            let now = Instant::now();
            if now >= until {
                self.lock_hint_until = None;
            } else {
                ctx.request_repaint_after(until - now);
                let text = match (self.locked, self.hotkey_ok) {
                    (true, true) => "🔒 Locked · Ctrl+Shift+O to unlock",
                    (true, false) => "🔒 Locked · Alt+Tab to Sniddl to unlock",
                    (false, _) => "🔓 Unlocked",
                };
                Area::new(Id::new("ov-hint")).order(Order::Tooltip).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -10.0)).interactable(false).show(ctx, |ui| {
                    Frame::new().fill(Color32::from_black_alpha(200)).corner_radius(12).inner_margin(Margin::symmetric(10, 4)).show(ui, |ui| {
                        ui.label(RichText::new(text).size(12.5).color(Color32::WHITE));
                    });
                });
            }
        }
    }

    // ---------- look ----------

    fn apply_style(&mut self, ctx: &Context) {
        let light = match self.settings.theme.as_str() {
            "light" => true,
            "system" => ctx.system_theme() == Some(Theme::Light),
            _ => false,
        } && !self.settings.overlay; // the overlay is always dark: easier to read over a game
        let key = (light, (self.settings.font_size * 10.0).round() as i32);
        if self.style_key == Some(key) {
            return;
        }
        self.style_key = Some(key);
        self.pal = if light { Pal::light() } else { Pal::dark() };
        let p = self.pal;
        let theme = if light { Theme::Light } else { Theme::Dark };
        let mut v = if light { Visuals::light() } else { Visuals::dark() };
        v.panel_fill = p.bg;
        v.window_fill = p.panel;
        v.extreme_bg_color = p.panel2;
        v.faint_bg_color = p.panel2;
        v.window_stroke = Stroke::new(1.0f32, p.border);
        v.override_text_color = Some(p.text);
        v.hyperlink_color = p.accent;
        v.selection.bg_fill = p.accent;
        v.selection.stroke = Stroke::new(1.0f32, Color32::WHITE);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0f32, p.border);
        v.widgets.noninteractive.fg_stroke.color = p.text;
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = CornerRadius::same(8);
        }
        v.widgets.inactive.weak_bg_fill = p.panel2;
        v.widgets.inactive.bg_fill = p.panel2;
        v.widgets.inactive.bg_stroke = Stroke::NONE;
        v.widgets.hovered.weak_bg_fill = p.border;
        v.widgets.hovered.bg_fill = p.border;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0f32, p.accent);
        v.widgets.active.weak_bg_fill = p.accent_weak;
        v.widgets.active.bg_fill = p.accent;
        v.popup_shadow = Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(if light { 40 } else { 120 }) };
        ctx.set_theme(theme);
        ctx.set_visuals_of(theme, v);
        let fs = self.settings.font_size;
        ctx.all_styles_mut(|s| {
            s.text_styles = [
                (TextStyle::Heading, FontId::proportional(fs * 1.45)),
                (TextStyle::Body, FontId::proportional(fs)),
                (TextStyle::Button, FontId::proportional(fs)),
                (TextStyle::Small, FontId::proportional((fs * 0.82).max(10.0))),
                (TextStyle::Monospace, FontId::monospace(fs * 0.92)),
            ]
            .into();
            s.spacing.item_spacing = vec2(6.0, 4.0);
            s.spacing.button_padding = vec2(8.0, 4.0);
            s.interaction.selectable_labels = false;
            s.interaction.tooltip_delay = 0.2;
        });
    }

    // ---------- frame ----------

    fn keys(&mut self, ctx: &Context, sh: &Shared) {
        const NUMS: [Key; 9] = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
        let (esc, f, t, num) = ctx.input(|i| {
            let c = i.modifiers.command;
            (i.key_pressed(Key::Escape), c && i.key_pressed(Key::F), c && i.key_pressed(Key::T), NUMS.iter().position(|k| c && i.key_pressed(*k)))
        });
        // while a Chaos Keys rule waits for its key, Esc only cancels that
        if esc && self.chaos_capture.is_none() && self.chaos_pause_pick.is_none() {
            if self.card.is_some() {
                self.card = None;
            } else if self.drawer || self.chaos_open {
                self.drawer = false;
                self.chaos_open = false;
            } else if self.add_open {
                self.add_open = false;
            } else if self.search_open {
                self.search_open = false;
                self.search.clear();
            }
        }
        let ov = self.settings.overlay;
        if f && !ov && sh.active.is_some() {
            self.search_open = true;
            self.focus_search = true;
        }
        if t && !ov {
            self.add_open = true;
            self.focus_add = true;
        }
        if let Some(n) = num {
            if let Some(c) = sh.channels.get(n) {
                self.actions.push(Action::Select(c.name.clone()));
            }
        }
    }

    fn header(&mut self, ctx: &Context, sh: &Shared) {
        let p = self.pal;
        let tabs: Vec<(String, u32, bool, Option<model::LiveInfo>)> = sh.channels.iter().map(|c| (c.name.clone(), c.unread, c.mention, tab_live(sh, &c.name, c.live.as_ref()))).collect();
        let active = sh.active.clone();
        TopBottomPanel::top("header")
            .frame(Frame::new().fill(p.panel).inner_margin(Margin::symmetric(8, 6)))
            .show_separator_line(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    self.logo_img(ui, 24.0);
                    if ui.available_width() > 560.0 {
                        ui.label(RichText::new("Sniddl").family(bold()).size(16.0));
                    }
                    let tabs_w = (ui.available_width() - 7.0 * 34.0).max(30.0);
                    ui.allocate_ui_with_layout(vec2(tabs_w, 30.0), Layout::left_to_right(Align::Center), |ui| {
                        ScrollArea::horizontal()
                            .id_salt("tabs")
                            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    for (name, unread, mention, live) in &tabs {
                                        self.tab(ui, name, *unread, *mention, active.as_deref() == Some(name.as_str()), live.as_ref());
                                    }
                                });
                            });
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if icon_btn(ui, &p, "⚙", self.drawer, "Settings").clicked() {
                            self.drawer = !self.drawer;
                            self.chaos_open = false;
                        }
                        let chaos_on = self.settings.chaos.enabled;
                        let tip = if chaos_on { "Chaos Keys is on: donations press keys in your game" } else { "Chaos Keys: let donations press a key in your game" };
                        let (glyph, tip) = if self.chaos_ctl.paused() { ("⏸", "Chaos Keys is paused. Open it to resume.") } else { ("🎲", tip) };
                        if icon_btn(ui, &p, glyph, self.chaos_open || chaos_on, tip).clicked() {
                            self.chaos_open = !self.chaos_open;
                            self.drawer = false;
                        }
                        if icon_btn(ui, &p, "🎮", false, "Game overlay: a small see-through chat on top of your game (Ctrl+Shift+O)").clicked() {
                            self.actions.push(Action::Overlay(true));
                        }
                        let pinned = self.settings.pinned;
                        if icon_btn(ui, &p, "📌", pinned, if pinned { "Pinned on top — click to unpin" } else { "Keep Sniddl on top of other windows" }).clicked() {
                            self.settings.pinned = !pinned;
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::WindowLevel(if self.settings.pinned {
                                egui::WindowLevel::AlwaysOnTop
                            } else {
                                egui::WindowLevel::Normal
                            }));
                        }
                        let on = !self.settings.sound_muted && self.settings.sound_when != "off";
                        if icon_btn(ui, &p, if on { "🔔" } else { "🔕" }, on, if on { "Sound alerts on — click to mute" } else { "Sound alerts off — click to turn on" }).clicked() {
                            if on {
                                self.settings.sound_muted = true;
                            } else {
                                self.settings.sound_muted = false;
                                if self.settings.sound_when == "off" {
                                    self.settings.sound_when = "mentions".into();
                                }
                                sound::play(&self.settings.sound, self.settings.volume);
                            }
                            self.cfg_dirty = true;
                        }
                        if active.is_some() && icon_btn(ui, &p, "🔍", self.search_open, "Search this chat (Ctrl+F)").clicked() {
                            self.search_open = !self.search_open;
                            self.focus_search = self.search_open;
                            if !self.search_open {
                                self.search.clear();
                            }
                        }
                        if icon_btn(ui, &p, "➕", self.add_open, "Open another channel (Ctrl+T)").clicked() {
                            self.add_open = !self.add_open;
                            self.focus_add = self.add_open;
                        }
                    });
                });
            });
    }

    fn logo_img(&self, ui: &mut Ui, size: f32) {
        let img = egui::Image::new((self.logo.id(), vec2(size, size)));
        if self.pal.light {
            // the purple-on-dark logo sits on a dark tile in the light theme
            Frame::new().fill(rgb(0x0f1115)).corner_radius(CornerRadius::same((size / 4.0) as u8)).inner_margin(Margin::same((size / 12.0) as i8)).show(ui, |ui| {
                ui.add(img);
            });
        } else {
            ui.add(img);
        }
    }

    fn tab(&mut self, ui: &mut Ui, name: &str, unread: u32, mention: bool, active: bool, live: Option<&model::LiveInfo>) {
        let p = self.pal;
        let silent = self.settings.muted_channels.iter().any(|m| m == name);
        let plat = Platform::of(name);
        let short = short_name(name);
        let label = if silent { format!("🔕 {short}") } else { short.clone() };
        let g = ui.painter().layout_no_wrap(label, FontId::proportional(13.5), if active { p.text } else { p.muted });
        let count = (unread > 0 && !active).then(|| if unread > 99 { "99+".to_string() } else { unread.to_string() });
        let cg = count.map(|c| ui.painter().layout_no_wrap(c, FontId::proportional(11.0), Color32::WHITE));
        let cw = cg.as_ref().map_or(0.0, |g| g.size().x.max(8.0) + 10.0 + 6.0);
        // a small platform mark before the name, so "xqc" on Twitch and on Kick can be told apart
        let pg = ui.painter().layout_no_wrap(plat.glyph().to_string(), FontId::proportional(10.0), Color32::WHITE);
        let pw = pg.size().x.max(8.0) + 8.0;
        // live: a red dot and how many are watching
        let on_air = live.filter(|l| l.live);
        let vg = on_air.map(|l| ui.painter().layout_no_wrap(l.viewers.map(compact).unwrap_or_default(), FontId::proportional(11.0), p.muted));
        let lw = vg.as_ref().map_or(0.0, |g| 7.0 + if g.size().x > 0.0 { 3.0 + g.size().x } else { 0.0 } + 6.0);
        let w = 8.0 + pw + 5.0 + g.size().x + 6.0 + lw + cw + 16.0 + 4.0;
        let (rect, resp) = ui.allocate_exact_size(vec2(w, 28.0), Sense::click());
        let x_rect = Rect::from_center_size(pos2(rect.right() - 12.0, rect.center().y), vec2(18.0, 18.0));
        let x_resp = ui.interact(x_rect, Id::new(("tab-x", name)), Sense::click());
        let painter = ui.painter();
        let fill = if active {
            p.accent_weak
        } else if resp.hovered() {
            p.panel2
        } else {
            Color32::TRANSPARENT
        };
        painter.rect_filled(rect, 8.0, fill);
        if active {
            painter.rect_stroke(rect, 8.0, Stroke::new(1.0f32, p.accent.gamma_multiply(0.7)), StrokeKind::Inside);
        }
        let [pr, pgc, pb] = plat.color();
        let mark = Rect::from_min_size(pos2(rect.left() + 8.0, rect.center().y - 8.0), vec2(pw, 16.0));
        let offline = live.map_or(false, |l| !l.live) && plat != Platform::All;
        let strength = match (active, offline) {
            (_, true) => 0.3,
            (true, false) => 0.9,
            (false, false) => 0.6,
        };
        painter.rect_filled(mark, 4.0, Color32::from_rgb(pr, pgc, pb).gamma_multiply(strength));
        painter.galley(pos2(mark.center().x - pg.size().x / 2.0, mark.center().y - pg.size().y / 2.0), pg, Color32::WHITE);
        let ty = rect.center().y - g.size().y / 2.0;
        let mut x = mark.right() + 5.0;
        let gw = g.size().x;
        painter.galley(pos2(x, ty), g, p.text);
        x += gw + 6.0;
        if let Some(vg) = vg {
            painter.circle_filled(pos2(x + 3.5, rect.center().y), 3.5, rgb(0xef4444));
            x += 7.0;
            if vg.size().x > 0.0 {
                x += 3.0;
                let vw = vg.size().x;
                painter.galley(pos2(x, rect.center().y - vg.size().y / 2.0), vg, p.muted);
                x += vw;
            }
            x += 6.0;
        }
        if let Some(cg) = cg {
            let pill = Rect::from_min_size(pos2(x, rect.center().y - 8.0), vec2(cg.size().x.max(8.0) + 10.0, 16.0));
            painter.rect_filled(pill, 8.0, if mention { p.mention_border } else { p.accent });
            painter.galley(pos2(pill.center().x - cg.size().x / 2.0, pill.center().y - cg.size().y / 2.0), cg, Color32::WHITE);
        }
        let xc = if x_resp.hovered() { p.text } else { p.muted };
        if x_resp.hovered() {
            painter.rect_filled(x_rect, 5.0, p.panel2);
        }
        let c = x_rect.center();
        let s = Stroke::new(1.4f32, xc);
        painter.line_segment([c + vec2(-4.0, -4.0), c + vec2(4.0, 4.0)], s);
        painter.line_segment([c + vec2(4.0, -4.0), c + vec2(-4.0, 4.0)], s);
        if x_resp.clicked() || resp.middle_clicked() {
            self.actions.push(Action::Close(name.to_string()));
        } else if resp.clicked() {
            self.actions.push(Action::Select(name.to_string()));
        }
        let mut tip = if plat == Platform::All {
            "Every open chat in one place".to_string()
        } else {
            format!("{short} on {}", plat.name())
        };
        match live {
            Some(l) if plat == Platform::All => {
                if !l.title.is_empty() {
                    tip.push_str(&format!("\n{}", l.title));
                }
            }
            Some(l) if l.live => {
                let mut s = String::from("\n🔴 Live");
                if let Some(v) = l.viewers {
                    s.push_str(&format!(" · {} watching", grouped(v)));
                }
                if let Some(since) = l.since {
                    s.push_str(&format!(" · for {}", how_long(since)));
                }
                tip.push_str(&s);
                if !l.title.is_empty() {
                    let t: String = if l.title.chars().count() > 90 { l.title.chars().take(89).chain(['…']).collect() } else { l.title.clone() };
                    tip.push_str(&format!("\n{t}"));
                }
            }
            Some(_) => tip.push_str("\nOffline"),
            None => {}
        }
        tip.push_str("\nMiddle-click to close, right-click for sound");
        resp.on_hover_text(tip).context_menu(|ui| {
            let text = if silent { "🔔  Play sounds for this channel" } else { "🔕  Mute sounds for this channel" };
            if ui.button(text).clicked() {
                self.actions.push(Action::ToggleChannelSound(name.to_string()));
                ui.close_menu();
            }
        });
    }

    fn add_bar(&mut self, ctx: &Context, sh: &Shared) {
        let p = self.pal;
        TopBottomPanel::top("addbar").frame(Frame::new().fill(p.panel).inner_margin(Margin::symmetric(10, 6))).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for plat in [Platform::Twitch, Platform::YouTube, Platform::Kick, Platform::TikTok] {
                    let on = self.add_platform == plat;
                    let [r, g, b] = plat.color();
                    let col = Color32::from_rgb(r, g, b);
                    let btn = Button::new(RichText::new(format!("{} {}", plat.glyph(), plat.name())).color(if on { Color32::WHITE } else { p.text }))
                        .fill(if on { col.gamma_multiply(0.75) } else { p.panel2 })
                        .corner_radius(6);
                    if ui.add(btn).on_hover_text(format!("Open a {} channel", plat.name())).clicked() {
                        self.add_platform = plat;
                        self.add_err = false;
                        self.focus_add = true;
                    }
                }
                ui.add_space(6.0);
                let all_open = sh.idx(ALL_KEY).is_some();
                let tip = if all_open { "Close the tab that combines every chat" } else { "Add a tab that shows every open chat together, each message marked with its platform" };
                if ui.add(Button::new("∑ All in one tab").selected(all_open).corner_radius(6)).on_hover_text(tip).clicked() {
                    self.actions.push(if all_open { Action::Close(ALL_KEY.into()) } else { Action::Open(ALL_KEY.into()) });
                    self.add_open = false;
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let hint = match self.add_platform {
                    Platform::YouTube => "@handle or youtube.com link",
                    Platform::Kick => "Kick name or kick.com link",
                    Platform::TikTok => "@name or tiktok.com link",
                    _ => "Channel name or twitch.tv link",
                };
                let w = (ui.available_width() - 120.0).max(80.0);
                let r = ui.add(TextEdit::singleline(&mut self.add_text).hint_text(hint).desired_width(w));
                if std::mem::take(&mut self.focus_add) {
                    r.request_focus();
                }
                if r.changed() {
                    self.add_err = false;
                }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if ui.add(Button::new(RichText::new("Open").color(Color32::WHITE)).fill(p.accent)).clicked() || enter {
                    match util::channel_key(&self.add_text, self.add_platform) {
                        Some(key) => {
                            self.add_text.clear();
                            self.actions.push(Action::Open(key));
                            self.add_open = false;
                        }
                        None => self.add_err = true,
                    }
                }
                if ui.add(Button::new("✕").frame(false)).on_hover_text("Close").clicked() {
                    self.add_open = false;
                }
            });
            if self.add_err {
                let msg = match self.add_platform {
                    Platform::YouTube => "That doesn't look like a YouTube channel. Try their @handle, or paste a youtube.com link.",
                    Platform::Kick => "That doesn't look like a Kick channel name.",
                    Platform::TikTok => "That doesn't look like a TikTok name. Try their @name, or paste a tiktok.com link.",
                    _ => "That doesn't look like a Twitch channel name.",
                };
                ui.label(RichText::new(msg).color(p.mention_border).small());
            }
        });
    }

    fn update_bar(&mut self, ctx: &Context) {
        let p = self.pal;
        let st = self.upd.lock().unwrap().clone();
        let show = match &st {
            Upd::Available { version, .. } => self.upd_dismissed.as_deref() != Some(version.as_str()),
            Upd::Downloading { .. } => true,
            Upd::Ready { .. } => !self.upd_hide_ready,
            Upd::Error { download, .. } => *download,
            _ => false,
        };
        if !show {
            return;
        }
        TopBottomPanel::top("updbar").frame(Frame::new().fill(p.accent_weak).inner_margin(Margin::symmetric(10, 6))).show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| match &st {
                Upd::Available { version, .. } => {
                    ui.label(format!("🎉 Sniddl {version} is available."));
                    if ui.add(Button::new(RichText::new("Update now").color(Color32::WHITE)).fill(p.accent)).clicked() {
                        update::download(self.upd.clone(), ctx.clone());
                    }
                    if ui.button("Later").clicked() {
                        self.upd_dismissed = Some(version.clone());
                    }
                }
                Upd::Downloading { pct, .. } => {
                    ui.label(format!("Downloading update… {pct}%"));
                    ui.add(egui::ProgressBar::new(*pct as f32 / 100.0).desired_width(120.0).desired_height(6.0));
                }
                Upd::Ready { version, path } => {
                    ui.label(format!("✅ Sniddl {version} is ready."));
                    if ui.add(Button::new(RichText::new("Restart to update").color(Color32::WHITE)).fill(p.accent)).clicked() {
                        settings::save(&self.settings);
                        self.chaos_ctl.shut_down();
                        if let Err(e) = update::install(path) {
                            self.chaos_ctl.pause(false);
                            *self.upd.lock().unwrap() = Upd::Error { msg: format!("Couldn't install the update ({e})."), download: true };
                        }
                    }
                    if ui.button("Later").clicked() {
                        self.upd_hide_ready = true;
                    }
                }
                Upd::Error { msg, .. } => {
                    ui.label(format!("⚠ {msg}"));
                    if ui.button("Try again").clicked() {
                        update::check(self.upd.clone(), ctx.clone());
                    }
                    if ui.button("Dismiss").clicked() {
                        *self.upd.lock().unwrap() = Upd::Idle;
                    }
                }
                _ => {}
            });
        });
    }

    fn search_bar(&mut self, ctx: &Context) {
        let p = self.pal;
        TopBottomPanel::top("search").frame(Frame::new().fill(p.panel).inner_margin(Margin::symmetric(10, 6))).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("🔍").color(p.muted));
                let w = (ui.available_width() - 130.0).max(80.0);
                let r = ui.add(TextEdit::singleline(&mut self.search).hint_text("Search this chat (names and messages)").desired_width(w));
                if std::mem::take(&mut self.focus_search) {
                    r.request_focus();
                }
                if !self.search.trim().is_empty() {
                    ui.label(RichText::new(format!("{} of {}", self.search_counts.0, self.search_counts.1)).small().color(p.muted));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(Button::new("✕").frame(false)).on_hover_text("Close search (Esc)").clicked() {
                        self.search_open = false;
                        self.search.clear();
                    }
                });
            });
        });
    }

    fn footer(&mut self, ctx: &Context, sh: &Shared) {
        let p = self.pal;
        TopBottomPanel::bottom("footer").frame(Frame::new().fill(p.panel).inner_margin(Margin::symmetric(10, 4))).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let (c, t) = match sh.conn {
                    Conn::Online => (rgb(0x22c55e), "Connected"),
                    Conn::Connecting => (rgb(0xf59e0b), "Connecting…"),
                    Conn::Offline => (rgb(0xef4444), "Offline — retrying"),
                };
                let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, c);
                ui.label(RichText::new(t).small().color(p.muted));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if show_watermark() {
                        let link = ui
                            .add(Label::new(RichText::new("sniddl.com").small().color(p.accent)).sense(Sense::click()))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text("Open sniddl.com");
                        if link.clicked() {
                            platform::open_url("https://sniddl.com");
                        }
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.label(RichText::new("Read-only · Powered by ").small().color(p.muted));
                    } else {
                        ui.label(RichText::new("Read-only").small().color(p.muted));
                    }
                });
            });
        });
    }

    fn overlay_empty(&mut self, ui: &mut Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.3);
            ui.label("No chat open yet.");
            if ui.button("Back to the normal window").clicked() {
                self.actions.push(Action::Overlay(false));
            }
        });
    }

    // ---------- welcome ----------

    fn welcome(&mut self, ui: &mut Ui, sh: &Shared) {
        let p = self.pal;
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() * 0.16).max(24.0));
                self.logo_img(ui, 96.0);
                ui.add_space(10.0);
                ui.label(RichText::new("Sniddl").family(bold()).size(28.0));
                ui.label(RichText::new("Friendly, lightweight Twitch, YouTube, Kick and TikTok chat.").color(p.muted));
                ui.label(RichText::new("Type a Twitch channel, or paste a YouTube, Kick or TikTok link.").color(p.muted));
                ui.add_space(16.0);
                let r = ui.add(
                    TextEdit::singleline(&mut self.welcome_text)
                        .hint_text("Channel name or link")
                        .desired_width(260.0)
                        .margin(Margin::symmetric(10, 7)),
                );
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                ui.add_space(6.0);
                let open = ui
                    .add(Button::new(RichText::new("Open chat").color(Color32::WHITE)).fill(p.accent).min_size(vec2(260.0, 34.0)).corner_radius(8))
                    .clicked();
                if open || enter {
                    if self.welcome_text.trim().is_empty() {
                        self.welcome_err = "Type a channel name first.".into();
                    } else if let Some(key) = util::channel_key(&self.welcome_text, Platform::Twitch) {
                        self.welcome_text.clear();
                        self.actions.push(Action::Open(key));
                        self.welcome_err.clear();
                    } else {
                        self.welcome_err = "That doesn't look like a channel. Twitch names use letters, numbers and underscores; for YouTube, Kick or TikTok, paste a link (or type yt:@handle, kick:name or tt:name).".into();
                    }
                }
                if !self.welcome_err.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new(&self.welcome_err).color(p.mention_border).small());
                }
                let recent: Vec<String> = self.settings.recent.iter().filter(|n| sh.idx(n).is_none()).cloned().collect();
                if !recent.is_empty() {
                    ui.add_space(18.0);
                    ui.label(RichText::new("Recently opened").small().color(p.muted));
                    ui.add_space(4.0);
                    ui.allocate_ui_with_layout(vec2(300.0, 0.0), Layout::left_to_right(Align::Center).with_main_wrap(true).with_main_align(Align::Center), |ui| {
                        for n in recent {
                            let label = format!("{} {}", Platform::of(&n).glyph(), short_name(&n));
                            if ui.add(Button::new(label).fill(p.panel2).corner_radius(14)).on_hover_text(Platform::of(&n).name()).clicked() {
                                self.actions.push(Action::Open(n));
                            }
                        }
                    });
                }
            });
        });
    }

    // ---------- chat ----------

    fn chat(&mut self, ui: &mut Ui, sh: &mut Shared, im: &mut Images, i: usize) {
        let p = self.pal;
        let fs = self.settings.font_size;
        let ch = &mut sh.channels[i];
        if ch.lines.is_empty() {
            let plat = Platform::of(&ch.name);
            let short = short_name(&ch.name);
            let msg = if plat == Platform::All {
                "Messages from every open chat show up here, each marked with the logo of the site it came from.\nOpen more channels with ➕.".to_string()
            } else if ch.joined {
                format!("Connected to {short}.\nWaiting for someone to say something…")
            } else if plat != Platform::Twitch {
                format!("Connecting to {short}'s {} chat…", plat.name())
            } else if ch.join_at.map_or(false, |t| t.elapsed() > Duration::from_secs(7)) {
                format!("🤔 Can't find “{short}”.\nDouble-check the spelling. The channel may not exist, or may be banned.")
            } else {
                format!("Joining {short}…")
            };
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new(msg).color(p.muted));
            });
            if !ch.joined {
                ui.ctx().request_repaint_after(Duration::from_secs(1));
            }
            return;
        }
        let query = if self.search_open { self.search.trim().to_lowercase() } else { String::new() };
        let name = ch.name.clone();
        let est = (fs * 1.45 + 6.0).round();
        let mut sa = ScrollArea::vertical().id_salt(("chat", name.as_str())).auto_shrink([false, false]).stick_to_bottom(true);
        if std::mem::take(&mut ch.jump) {
            sa = sa.vertical_scroll_offset(1.0e9);
        }
        let total_n = ch.lines.len();
        let mut shown = 0usize;
        let lines = &mut ch.lines;
        let layer = ui.layer_id();
        let first_shape = self.settings.overlay.then(|| ui.ctx().graphics(|g| g.get(layer).map_or(0, |l| l.next_idx().0)));
        let out = sa.show_viewport(ui, |ui, vp| {
            let width = ui.available_width();
            // Only lines near the visible part are laid out; the rest use their measured height.
            let mut tops = Vec::with_capacity(lines.len());
            let mut y = 0.0f32;
            for l in lines.iter() {
                let vis = query.is_empty() || l.search.contains(&query);
                tops.push((y, vis));
                if vis {
                    shown += 1;
                    y += if l.height > 0.0 { l.height } else { est };
                }
            }
            ui.set_height(y);
            let origin = ui.max_rect().min;
            let mut changed = false;
            for (k, l) in lines.iter_mut().enumerate() {
                let (top, vis) = tops[k];
                if !vis {
                    continue;
                }
                let h = if l.height > 0.0 { l.height } else { est };
                if top + h < vp.min.y - 150.0 {
                    continue;
                }
                if top > vp.max.y + 150.0 {
                    break;
                }
                let rect = Rect::from_min_size(origin + vec2(0.0, top), vec2(width, 4000.0));
                let r = ui.scope_builder(UiBuilder::new().id_salt(l.uid).max_rect(rect), |ui| self.draw_line(ui, l, im, &name));
                let mh = r.response.rect.height();
                if (mh - l.height).abs() > 0.5 {
                    l.height = mh;
                    changed = true;
                }
            }
            if changed {
                ui.ctx().request_repaint();
            }
        });
        self.search_counts = (shown, total_n);
        if let Some(start) = first_shape {
            outline_text(ui.ctx(), layer, start);
        }
        let ch = &mut sh.channels[i];
        let max_off = (out.content_size.y - out.inner_rect.height()).max(0.0);
        let off = out.state.offset.y;
        if max_off - off < 40.0 {
            ch.at_bottom = true;
            ch.new_count = 0;
        } else if off < ch.last_off - 2.0 {
            ch.at_bottom = false; // only a real scroll up pauses
        }
        ch.last_off = off;
        if !ch.at_bottom {
            let r = out.inner_rect;
            let text = if ch.new_count > 0 {
                let n = if ch.new_count > 999 { "999+".to_string() } else { ch.new_count.to_string() };
                format!("⬇  {n} new message{}", if ch.new_count == 1 { "" } else { "s" })
            } else {
                "⬇  Back to live chat".to_string()
            };
            let rect = Rect::from_center_size(pos2(r.center().x, r.bottom() - 26.0), vec2(210.0, 32.0));
            if ui.put(rect, Button::new(RichText::new(text).color(Color32::WHITE)).fill(p.accent).corner_radius(16)).clicked() {
                ch.jump = true;
                ch.at_bottom = true;
                ch.new_count = 0;
            }
            let tag = Rect::from_min_size(pos2(r.right() - 92.0, r.top() + 8.0), vec2(80.0, 22.0));
            ui.painter().rect_filled(tag, 11.0, p.panel2);
            ui.painter().text(tag.center(), Align2::CENTER_CENTER, "⏸ Paused", FontId::proportional(12.0), p.muted);
        }
    }

    fn draw_line(&mut self, ui: &mut Ui, line: &Line, im: &mut Images, channel: &str) {
        let p = self.pal;
        let fs = self.settings.font_size;
        // in the combined tab, names open the card of the chat the message came from
        let channel = line.from.as_deref().unwrap_or(channel);
        let source = line.from.as_deref().map(|f| {
            let plat = Platform::of(f);
            (plat, format!("{} on {}", short_name(f), plat.name()))
        });
        let (fill, bar) = if line.mention {
            (p.mention, Some(p.mention_border))
        } else if line.hl {
            (p.hl, Some(p.hl_border))
        } else if matches!(line.kind, LineKind::Notice { .. }) {
            (p.notice, Some(p.accent))
        } else {
            (Color32::TRANSPARENT, None)
        };
        let resp = Frame::new().fill(fill).inner_margin(Margin { left: 12, right: 10, top: 3, bottom: 3 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if line.removed {
                ui.multiply_opacity(0.45);
            }
            match &line.kind {
                LineKind::Sys(t) => {
                    ui.add(Label::new(RichText::new(t).italics().color(p.muted)).wrap());
                }
                LineKind::Chat { time, badges, display, login_note, color, action, body } => {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                        let compact = self.settings.overlay && self.settings.overlay_compact;
                        if self.settings.timestamps && !compact {
                            ui.label(RichText::new(time).color(p.muted).size((fs * 0.8).max(10.0)));
                            ui.add_space(7.0);
                        }
                        if let Some((plat, title)) = &source {
                            self.platform_mark(ui, *plat, title);
                        }
                        if self.settings.badges && !compact {
                            for b in badges {
                                self.badge(ui, b);
                            }
                        }
                        let c = util::readable(*color, p.light);
                        let r = ui.add(Label::new(RichText::new(display).color(c).family(bold())).sense(Sense::click())).on_hover_cursor(CursorIcon::PointingHand);
                        if r.clicked() {
                            self.open_card(channel, &line.login, r.interact_pointer_pos());
                        }
                        if let Some(n) = login_note {
                            ui.label(RichText::new(n).color(p.muted).size(fs * 0.85));
                        }
                        ui.label(if *action { " " } else { ": " });
                        self.body(ui, body, action.then_some(c), im);
                        if line.removed {
                            ui.add_space(8.0);
                            ui.label(RichText::new("removed by a mod").italics().color(p.muted).size(fs * 0.8));
                        }
                    });
                }
                LineKind::Notice { title, who, body } => {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                        if let Some((plat, title)) = &source {
                            self.platform_mark(ui, *plat, title);
                        }
                        ui.add(Label::new(RichText::new(title).family(bold())).wrap());
                    });
                    if let (Some((disp, login, col)), Some(body)) = (who, body) {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                            let c = util::readable(*col, p.light);
                            let r = ui.add(Label::new(RichText::new(disp).color(c).family(bold())).sense(Sense::click())).on_hover_cursor(CursorIcon::PointingHand);
                            if r.clicked() {
                                self.open_card(channel, login, r.interact_pointer_pos());
                            }
                            ui.label(": ");
                            self.body(ui, body, None, im);
                        });
                    }
                }
            }
        });
        if let Some(c) = bar {
            let r = resp.response.rect;
            ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(3.0, r.height())), 0.0, c);
        }
    }

    /// The Twitch / YouTube / Kick / TikTok logo on messages in the combined tab.
    fn platform_mark(&self, ui: &mut Ui, plat: Platform, title: &str) {
        let tex = match plat {
            Platform::Twitch => &self.plat_icons[0],
            Platform::YouTube => &self.plat_icons[1],
            Platform::Kick => &self.plat_icons[2],
            Platform::TikTok => &self.plat_icons[3],
            Platform::All => return,
        };
        let side = (self.settings.font_size * 1.1).round();
        ui.add(egui::Image::new(tex).fit_to_exact_size(vec2(side, side)).sense(Sense::hover())).on_hover_text(title);
        ui.add_space(5.0);
    }

    fn badge(&self, ui: &mut Ui, b: &util::Badge) {
        let [r, g, bl] = b.color;
        Frame::new()
            .fill(Color32::from_rgba_unmultiplied(r, g, bl, 60))
            .corner_radius(4)
            .inner_margin(Margin::symmetric(2, 0))
            .show(ui, |ui| {
                ui.label(RichText::new(b.glyph).size(self.settings.font_size * 0.85));
            })
            .response
            .on_hover_text(&b.title);
        ui.add_space(3.0);
    }

    fn body(&mut self, ui: &mut Ui, segs: &[Seg], tint: Option<Color32>, im: &mut Images) {
        let p = self.pal;
        for s in segs {
            match s {
                Seg::Text(t) => {
                    let mut rt = RichText::new(t);
                    if let Some(c) = tint {
                        rt = rt.color(c).italics();
                    }
                    ui.add(Label::new(rt).wrap());
                }
                Seg::Link(t, url) => {
                    let r = ui
                        .add(Label::new(RichText::new(t).color(p.accent).underline()).wrap().sense(Sense::click()))
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(url);
                    if r.clicked() {
                        platform::open_url(url);
                    }
                }
                Seg::At(t) => {
                    ui.add(Label::new(RichText::new(t).family(bold()).color(tint.unwrap_or(p.text))).wrap());
                }
                Seg::Emote(e) => self.emote(ui, e, im),
            }
        }
    }

    fn emote(&mut self, ui: &mut Ui, e: &model::Emote, im: &mut Images) {
        let h = (self.settings.font_size * 2.0).round();
        let Some(a) = im.get(&e.url) else {
            ui.add(Label::new(RichText::new(&e.name).color(self.pal.muted)).wrap());
            return;
        };
        let now = self.now_ms();
        let animate = self.settings.animate_emotes;
        let (i, wait) = a.frame_at(now, animate);
        self.note_anim(wait);
        let w = (h * a.size[0] as f32 / a.size[1].max(1) as f32).min(h * 4.0);
        let r = ui.add(a.frame(i, vec2(w, h)).sense(Sense::hover()));
        if r.hovered() {
            let big = im.get_big(&e.big);
            let muted = self.pal.muted;
            let mut next = None;
            r.on_hover_ui(|ui| {
                ui.vertical_centered(|ui| {
                    let img = match &big {
                        Some(b) => {
                            let (j, wt) = b.frame_at(now, animate);
                            next = wt;
                            let bh = (b.size[1] as f32).min(112.0);
                            b.frame(j, vec2(bh * b.size[0] as f32 / b.size[1].max(1) as f32, bh))
                        }
                        None => a.frame(i, vec2(w * 2.5, h * 2.5)),
                    };
                    ui.add(img);
                    ui.label(RichText::new(&e.name).family(bold()));
                    ui.label(RichText::new(format!("{} emote", e.source)).small().color(muted));
                });
            });
            self.note_anim(next);
        }
    }

    fn open_card(&mut self, channel: &str, login: &str, pos: Option<Pos2>) {
        if login.is_empty() {
            return;
        }
        self.card = Some(Card { channel: channel.to_string(), login: login.to_string(), pos: pos.unwrap_or(pos2(40.0, 80.0)), frame: self.frame_no });
    }

    fn card_ui(&mut self, ctx: &Context, sh: &Shared, im: &mut Images) {
        let Some((chn, login, pos, opened)) = self.card.as_ref().map(|c| (c.channel.clone(), c.login.clone(), c.pos, c.frame)) else { return };
        let Some(ci) = sh.idx(&chn) else {
            self.card = None;
            return;
        };
        let p = self.pal;
        let u = sh.channels[ci].users.get(&login);
        let display = u.map_or(login.clone(), |u| u.display.clone());
        let color = u.map_or_else(|| util::hash_color(&login), |u| u.color);
        let badges = u.map(|u| util::parse_badges(u.badges.as_deref(), u.months.as_deref())).unwrap_or_default();
        let msgs: Vec<(String, model::Body)> = u.map(|u| u.msgs.iter().rev().cloned().collect()).unwrap_or_default();
        let is_hl = self.settings.highlight_users.contains(&login);
        let is_hidden = self.settings.hidden_users.contains(&login);
        let screen = ctx.screen_rect();
        let w = 320.0f32.min(screen.width() - 16.0);
        let x = (pos.x + 12.0).min(screen.right() - w - 8.0).max(8.0);
        let y = (pos.y - 20.0).min(screen.bottom() - 430.0).max(8.0);
        let area = Area::new(Id::new("usercard")).order(Order::Foreground).fixed_pos(pos2(x, y)).show(ctx, |ui| {
            Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1.0f32, p.border))
                .corner_radius(12)
                .inner_margin(Margin::same(14))
                .shadow(Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(if p.light { 50 } else { 130 }) })
                .show(ui, |ui| {
                    ui.set_width(w - 28.0);
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 20.0, Color32::from_rgb(color[0], color[1], color[2]));
                        let initial = display.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into());
                        ui.painter().text(r.center(), Align2::CENTER_CENTER, initial, FontId::new(18.0, bold()), Color32::WHITE);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&display).family(bold()).size(16.0).color(util::readable(color, p.light)));
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                for b in &badges {
                                    self.badge(ui, b);
                                }
                                let n = msgs.len();
                                ui.label(
                                    RichText::new(if n > 0 { format!("{n} message{} since you opened this chat", if n == 1 { "" } else { "s" }) } else { "No messages seen yet".into() })
                                        .small()
                                        .color(p.muted),
                                );
                            });
                        });
                    });
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        let hl = Button::new(if is_hl { "★ Highlighted" } else { "☆ Highlight" }).fill(if is_hl { p.accent_weak } else { p.panel2 });
                        if ui.add(hl).on_hover_text("Make their messages stand out").clicked() {
                            self.actions.push(Action::ToggleHl(login.clone()));
                        }
                        if ui.add(Button::new(if is_hidden { "👁 Show again" } else { "🙈 Hide" }).fill(p.panel2)).on_hover_text("Stop seeing their messages").clicked() {
                            self.actions.push(Action::ToggleHide(login.clone()));
                        }
                        let plat = Platform::of(&chn);
                        let url = match plat {
                            Platform::YouTube => format!("https://www.youtube.com/@{login}"),
                            Platform::Kick => format!("https://kick.com/{login}"),
                            // TikTok's page only shows display names, so look the person up
                            Platform::TikTok => format!("https://www.tiktok.com/search/user?q={}", util::url_encode(&login)),
                            _ => format!("https://www.twitch.tv/{login}"),
                        };
                        if ui.add(Button::new(format!("{} profile ↗", plat.name())).fill(p.panel2)).clicked() {
                            platform::open_url(&url);
                        }
                    });
                    ui.add_space(6.0);
                    ui.separator();
                    ScrollArea::vertical().max_height(230.0).auto_shrink([false, true]).show(ui, |ui| {
                        if msgs.is_empty() {
                            ui.label(RichText::new("Nothing yet.").color(p.muted));
                        }
                        for (t, b) in &msgs {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                                ui.label(RichText::new(t).small().color(p.muted));
                                ui.add_space(7.0);
                                self.body(ui, b, None, im);
                            });
                            ui.add_space(3.0);
                        }
                    });
                });
        });
        let still_same = self.card.as_ref().map(|c| c.frame) == Some(opened);
        if area.response.clicked_elsewhere() && self.frame_no > opened && still_same {
            self.card = None;
        }
    }

    // ---------- settings drawer ----------

    fn drawer_ui(&mut self, ctx: &Context) {
        if !self.drawer && !self.chaos_open {
            self.chaos_capture = None;
            self.chaos_pause_pick = None;
            return;
        }
        let chaos = self.chaos_open && !self.drawer;
        if !chaos {
            self.chaos_capture = None;
            self.chaos_pause_pick = None;
        }
        let p = self.pal;
        let screen = ctx.screen_rect();
        Area::new(Id::new("scrim")).order(Order::Middle).fixed_pos(screen.min).show(ctx, |ui| {
            let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha(if p.light { 60 } else { 110 }));
            if resp.clicked() {
                self.drawer = false;
                self.chaos_open = false;
            }
        });
        let w = 360.0f32.min(screen.width() - 12.0);
        Area::new(Id::new("drawer")).order(Order::Foreground).fixed_pos(pos2(screen.right() - w, screen.top())).show(ctx, |ui| {
            Frame::new().fill(p.panel).stroke(Stroke::new(1.0f32, p.border)).inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
                ui.set_width(w - 32.0);
                ui.set_height(screen.height() - 24.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(if chaos { "🎲  Chaos Keys" } else { "Settings" }).family(bold()).size(17.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(Button::new("✕").frame(false)).on_hover_text("Close (Esc)").clicked() {
                            self.drawer = false;
                            self.chaos_open = false;
                        }
                    });
                });
                ui.add_space(4.0);
                ScrollArea::vertical().id_salt(chaos).auto_shrink([false, false]).show(ui, |ui| if chaos { self.chaos_ui(ui) } else { self.settings_body(ui) });
            });
        });
    }

    /// The sounds people added themselves, and the button to add one.
    fn custom_sounds_ui(&mut self, ui: &mut Ui, p: &Pal) {
        // an import finished on its thread
        let done = self.sound_import.as_ref().and_then(|slot| slot.lock().unwrap().take());
        if let Some(result) = done {
            self.sound_import = None;
            self.custom_sounds = sound::custom();
            match result {
                Ok(id) => {
                    let name = self.custom_sounds.iter().find(|(i, _)| *i == id).map(|(_, n)| n.clone()).unwrap_or_default();
                    self.settings.sound = id.clone();
                    self.cfg_dirty = true;
                    sound::play(&id, self.settings.volume);
                    self.sound_msg = Some((format!("Added “{name}” and picked it."), false));
                }
                Err(e) => self.sound_msg = Some((e, true)),
            }
        }

        let mut remove = None;
        if !self.custom_sounds.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for (id, name) in &self.custom_sounds {
                    let on = self.settings.sound == *id;
                    let short: String = if name.chars().count() > 18 { name.chars().take(17).chain(['…']).collect() } else { name.clone() };
                    let b = Button::new(format!("{short}  ▶")).selected(on).min_size(vec2(92.0, 28.0));
                    let r = ui.add(b).on_hover_text(format!("Use your sound “{name}” (plays a preview). Right-click to remove it."));
                    if r.clicked() {
                        self.settings.sound = id.clone();
                        self.cfg_dirty = true;
                        sound::play(id, self.settings.volume);
                    }
                    r.context_menu(|ui| {
                        if ui.button("Remove this sound").clicked() {
                            remove = Some(id.clone());
                            ui.close_menu();
                        }
                    });
                }
            });
        }
        if let Some(id) = remove {
            sound::remove(&id);
            self.custom_sounds = sound::custom();
            if self.settings.sound == id {
                self.settings.sound = "chime".into();
                self.cfg_dirty = true;
            }
            self.sound_msg = Some(("Removed it.".into(), false));
        }

        ui.horizontal(|ui| {
            let busy = self.sound_import.is_some();
            let label = if busy { "Adding…" } else { "+ Add your own sound…" };
            let r = ui
                .add_enabled(!busy, Button::new(label).min_size(vec2(0.0, 28.0)))
                .on_hover_text(format!("Pick an mp3, mp4, m4a, wav, ogg or flac. Long files are cut to the first {} seconds.", sound::MAX_SECS as u32));
            if r.clicked() {
                let slot = Arc::new(Mutex::new(None));
                self.sound_import = Some(slot.clone());
                self.sound_msg = None;
                let ctx = self.ctx.clone();
                let _ = std::thread::Builder::new().name("sound-import".into()).spawn(move || {
                    let result = match platform::pick_sound_file(sound::EXTS) {
                        Some(path) => sound::import(&path),
                        None => Err(String::new()), // cancelled: say nothing
                    };
                    *slot.lock().unwrap() = Some(result);
                    ctx.request_repaint();
                });
            }
            if busy {
                ui.spinner();
            }
        });
        if let Some((text, err)) = &self.sound_msg {
            if !text.is_empty() {
                let color = if *err { rgb(0xef4444) } else { p.muted };
                ui.label(RichText::new(text).small().color(color));
            }
        }
    }

    /// The Chaos Keys panel: games, each with rules that press a key when someone donates.
    fn chaos_ui(&mut self, ui: &mut Ui) {
        use crate::chaos::{self, Kind};
        let p = &self.pal.clone();
        let warn = rgb(0xf59e0b);
        ui.set_max_width(ui.available_width() - 12.0); // keep clear of the scroll bar
        let before = self.settings.chaos.clone();
        let mut cfg = before.clone();
        let mut test = None;

        // A rule is waiting for its key: take the first key pressed once every key has been let go.
        if let Some((id, slot, armed)) = self.chaos_capture {
            ui.ctx().request_repaint();
            let sel = cfg.selected;
            let rule = cfg.games.iter_mut().find(|g| g.id == sel).and_then(|g| g.rules.iter_mut().find(|r| r.id == id)).filter(|r| slot <= r.more.len());
            match (rule, armed, chaos::key_down()) {
                (None, ..) => self.chaos_capture = None,
                (_, false, None) => self.chaos_capture = Some((id, slot, true)),
                (_, true, Some(0x1B)) => self.chaos_capture = None,
                (Some(r), true, Some(vk)) => {
                    if slot == 0 {
                        r.vk = vk;
                        r.key = chaos::key_name(vk);
                    } else {
                        r.more[slot - 1] = chaos::Extra { vk, key: chaos::key_name(vk) };
                    }
                    self.chaos_capture = None;
                }
                _ => {}
            }
        }

        // The same for the pause key.
        if let Some(armed) = self.chaos_pause_pick {
            ui.ctx().request_repaint();
            match (armed, chaos::key_down()) {
                (false, None) => self.chaos_pause_pick = Some(true),
                (true, Some(vk)) => {
                    if vk != 0x1B {
                        cfg.pause_vk = vk;
                        cfg.pause_key = chaos::key_name(vk);
                    }
                    self.chaos_pause_pick = None;
                }
                _ => {}
            }
        }
        let paused = self.chaos_ctl.paused();

        Frame::new().fill(p.panel2).corner_radius(10).inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let title = if !cfg.enabled { "Chaos Keys is off" } else if paused { "Chaos Keys is paused" } else { "Chaos Keys is on" };
                ui.label(RichText::new(title).family(bold()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.checkbox(&mut cfg.enabled, "On");
                });
            });
            hint(ui, p, "Bits, tips, subs and raids in your chat press a key in your game. Like: 500 bits makes you drop your weapon.");
            if cfg.enabled {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let b = if paused { "▶  Resume" } else { "⏸  Pause" };
                    if ui.add(Button::new(RichText::new(b).family(bold())).min_size(vec2(0.0, 26.0))).on_hover_text("Pausing lets go of every key at once. Donations wait until you resume.").clicked() {
                        self.chaos_ctl.pause(!paused);
                    }
                    ui.label(RichText::new("or press").color(p.muted));
                    let picking = self.chaos_pause_pick.is_some();
                    let text = if picking { RichText::new("Press a key…").color(p.accent) } else { RichText::new(cfg.pause_key.as_str()) };
                    if ui.button(text.family(bold())).on_hover_text("Works from inside your game. Click to pick another key.").clicked() {
                        self.chaos_pause_pick = Some(false);
                        self.chaos_capture = None;
                    }
                    ui.label(RichText::new("in game").color(p.muted));
                });
                if cfg.games.iter().any(|g| g.rules.iter().any(|r| r.keys().contains(&cfg.pause_vk))) {
                    ui.label(RichText::new("A rule presses this key too, so it would pause Chaos Keys. Pick another one.").small().color(warn));
                }
            }
        });

        section(ui, p, "YOUR CHANNEL");
        let mut names: Vec<String> = self.settings.open.iter().filter(|n| *n != ALL_KEY).cloned().collect();
        names.extend(cfg.channels.iter().filter(|c| !self.settings.open.contains(c)).cloned());
        if names.is_empty() {
            ui.label(RichText::new("Open your own channel's chat first, then pick it here.").small().color(warn));
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for n in &names {
                    let label = format!("{} {}", Platform::of(n).glyph(), short_name(n));
                    if ui.add(Button::new(label).selected(cfg.channels.contains(n))).clicked() {
                        toggle(&mut cfg.channels, n);
                    }
                }
            });
            if cfg.channels.is_empty() {
                ui.label(RichText::new("Pick your channel. Nothing is pressed until you do.").small().color(warn));
            } else {
                hint(ui, p, "Only donations in the picked chat press keys.");
            }
        }

        section(ui, p, "TWITCH");
        let twitch = self.twitch.info.lock().unwrap().clone();
        self.twitch_ui(ui, &twitch);

        section(ui, p, "GAMES");
        let mut select = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for g in &cfg.games {
                let name = if g.name.trim().is_empty() { "Untitled" } else { g.name.trim() };
                let b = Button::new(format!("🎮 {name}")).selected(g.id == cfg.selected).min_size(vec2(0.0, 28.0));
                if ui.add(b).on_hover_text(format!("{} rule{}", g.rules.len(), if g.rules.len() == 1 { "" } else { "s" })).clicked() {
                    select = Some(g.id);
                }
            }
            if !cfg.games.is_empty() && ui.add(Button::new("+ Add a game").selected(self.chaos_adding).min_size(vec2(0.0, 28.0))).clicked() {
                self.chaos_adding = !self.chaos_adding;
            }
        });
        if let Some(id) = select {
            cfg.selected = id;
            self.chaos_capture = None;
            self.chaos_adding = false;
        }
        if self.chaos_adding || cfg.games.is_empty() {
            self.add_game_ui(ui, &mut cfg);
        } else if cfg.games.len() > 1 {
            hint(ui, p, "The picked game's rules run. A game with its window picked takes over by itself while it's in front.");
        }

        let sel = cfg.selected;
        let mut delete_game = false;
        if let Some(game) = cfg.games.iter_mut().find(|g| g.id == sel) {
            ui.add_space(8.0);
            row(ui, "Name", |ui| {
                ui.add(TextEdit::singleline(&mut game.name).hint_text("Game name").desired_width(210.0));
            });
            row(ui, "Game window", |ui| {
                let text = if !game.exe.is_empty() { short_exe(&game.exe) } else if !game.window.trim().is_empty() { "By title".into() } else { "Any window".into() };
                let frame = self.frame_no;
                let windows = &mut self.chaos_windows;
                ui.menu_button(format!("{text}  ▾"), |ui| {
                    if windows.0 + 1 < frame {
                        windows.1 = chaos::open_windows(); // the menu was just opened
                    }
                    windows.0 = frame;
                    ui.set_max_width(260.0);
                    ui.label(RichText::new("Start your game, then pick it here").small().color(p.muted));
                    ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        for w in &windows.1 {
                            let title: String = w.title.chars().take(34).collect();
                            if ui.button(title).on_hover_text(&w.exe).clicked() {
                                if game.name.trim().is_empty() || game.name == "My game" || game.name == format!("Game {}", game.id) {
                                    game.name = w.title.trim().chars().take(24).collect();
                                }
                                game.exe = w.exe.clone();
                                game.window = w.title.trim().to_string();
                                ui.close_menu();
                            }
                        }
                    });
                    ui.separator();
                    if ui.button("Any window").clicked() {
                        game.exe.clear();
                        game.window.clear();
                        ui.close_menu();
                    }
                })
                .response
                .on_hover_text("With your game picked, keys are pressed only while it's in front, so a donation can't type into Discord or your browser.");
            });
            if game.exe.is_empty() {
                row(ui, "Or by its title", |ui| {
                    ui.add(TextEdit::singleline(&mut game.window).hint_text("Like VALORANT").desired_width(210.0)).on_hover_text("Part of the game's window title.");
                });
                if game.window.trim().is_empty() {
                    ui.label(RichText::new("Keys go to whatever window is in front. Pick your game to keep them out of other apps.").small().color(warn));
                }
            }

            if game.is_valorant() {
                ui.add_space(4.0);
                let text = if game.clicks() {
                    "Turn off rules that click: Riot permanently bans accounts for auto-clicking, and Valorant may ignore the clicks anyway. Key rules can be a risk too, so use them at your own risk."
                } else {
                    "Riot can suspend or ban accounts for programs that press keys for you. Use this at your own risk, and not in Ranked."
                };
                ui.label(RichText::new(text).small().color(warn));
                ui.hyperlink_to(RichText::new("Riot's rules").small(), "https://support.riotgames.com/en-us/valorant/account/third-party-applications");
            }

            let mut delete = None;
            let for_test = chaos::Game { rules: Vec::new(), ..game.clone() };
            for rule in &mut game.rules {
                ui.add_space(6.0);
                Frame::new().fill(p.bg).stroke(Stroke::new(1.0f32, p.border)).corner_radius(10).inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut rule.on, "").on_hover_text("Turn this rule on or off");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add(Button::new("✕").frame(false)).on_hover_text("Delete this rule").clicked() {
                                delete = Some(rule.id);
                            }
                            ui.add(TextEdit::singleline(&mut rule.name).hint_text("What happens").desired_width(f32::INFINITY));
                        });
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("When").color(p.muted));
                        egui::ComboBox::from_id_salt(("chaos-kind", sel, rule.id)).selected_text(rule.kind.label()).width(92.0).show_ui(ui, |ui| {
                            for k in Kind::ALL {
                                if ui.selectable_value(&mut rule.kind, k, k.label()).changed() {
                                    rule.min = k.default_min();
                                }
                            }
                        });
                        if let Some(unit) = rule.kind.unit() {
                            ui.label(RichText::new("≥").color(p.muted)).on_hover_text("At least this much");
                            let decimals = if rule.kind == Kind::Money { 2 } else { 0 };
                            ui.add(egui::DragValue::new(&mut rule.min).range(0.0..=1_000_000.0).speed(1.0).max_decimals(decimals));
                            if rule.kind == Kind::Money {
                                egui::ComboBox::from_id_salt(("chaos-money", sel, rule.id)).selected_text(cfg.currency.as_str()).width(58.0).show_ui(ui, |ui| {
                                    for c in crate::money::MAIN {
                                        ui.selectable_value(&mut cfg.currency, c.to_string(), c);
                                    }
                                }).response.on_hover_text("For all your tip rules. Tips in other currencies are converted, roughly.");
                            } else {
                                ui.label(RichText::new(unit).color(p.muted));
                            }
                        }
                        if rule.kind == Kind::Points {
                            let any = "Any reward";
                            let shown: String = if rule.reward.is_empty() { any.into() } else { rule.reward_name.chars().take(18).collect() };
                            egui::ComboBox::from_id_salt(("chaos-reward", sel, rule.id)).selected_text(shown).width(150.0).show_ui(ui, |ui| {
                                if ui.selectable_label(rule.reward.is_empty(), any).clicked() {
                                    rule.reward.clear();
                                    rule.reward_name.clear();
                                }
                                for r in twitch.rewards.iter().flatten() {
                                    if ui.selectable_label(rule.reward == r.id, format!("{} ({})", r.title, r.cost)).clicked() {
                                        rule.reward = r.id.clone();
                                        rule.reward_name = r.title.clone();
                                    }
                                }
                            });
                        }
                        if rule.kind == Kind::Follow {
                            ui.label(RichText::new("ⓘ").color(p.muted)).on_hover_text(
                                "Connect Twitch above and follows count by themselves. Without it, one counts when a chat bot below announces it, like “Thanks for the follow @Joey!”.\nKick follows count by themselves.\nEach person counts once, even if they unfollow and follow again.",
                            );
                        }
                    });
                    if rule.kind == Kind::Points && twitch.login.is_empty() {
                        ui.label(RichText::new("Connect Twitch above to use channel points.").small().color(warn));
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Press").color(p.muted));
                        // the first key, then any pressed together with it: C + Left click
                        let slots = 1 + rule.more.len();
                        let mut remove = None;
                        for slot in 0..slots {
                            if slot > 0 {
                                let (mark, tip) = if rule.then {
                                    ("→", "One after another: each is pressed and let go before the next.\nClick to press them all together instead.")
                                } else {
                                    ("+", "Together: all held down at once.\nClick to press them one after another instead, like E, then Left click.")
                                };
                                if ui.add(Button::new(RichText::new(mark).family(bold())).min_size(vec2(22.0, 22.0))).on_hover_text(tip).clicked() {
                                    rule.then = !rule.then;
                                }
                            }
                            let (vk, name) = if slot == 0 { (rule.vk, rule.key.clone()) } else { (rule.more[slot - 1].vk, rule.more[slot - 1].key.clone()) };
                            let picking = self.chaos_capture.is_some_and(|(id, s, _)| id == rule.id && s == slot);
                            let text = if picking {
                                RichText::new("Press a key…").family(bold()).color(p.accent)
                            } else if vk == 0 {
                                RichText::new("Pick a key").family(bold()).color(warn)
                            } else {
                                RichText::new(name).family(bold())
                            };
                            let rule_id = rule.id;
                            let mut set = None;
                            ui.menu_button(text, |ui| {
                                if ui.button("⌨  Press a key…").clicked() {
                                    self.chaos_capture = Some((rule_id, slot, false));
                                    ui.close_menu();
                                }
                                ui.separator();
                                for (m, n) in chaos::MOUSE {
                                    if ui.button(format!("🖱  {n}")).clicked() {
                                        set = Some(chaos::Extra { vk: m, key: n.to_string() });
                                        ui.close_menu();
                                    }
                                }
                                if slot > 0 {
                                    ui.separator();
                                    if ui.button("Remove").clicked() {
                                        remove = Some(slot - 1);
                                        ui.close_menu();
                                    }
                                }
                            })
                            .response
                            .on_hover_text("Click to pick a key or a mouse button.");
                            if let Some(e) = set {
                                if slot == 0 {
                                    rule.vk = e.vk;
                                    rule.key = e.key;
                                } else {
                                    rule.more[slot - 1] = e;
                                }
                                self.chaos_capture = None;
                            }
                        }
                        if let Some(i) = remove {
                            rule.more.remove(i);
                            self.chaos_capture = None;
                        }
                        if rule.vk != 0 && slots < chaos::MAX_COMBO {
                            let r = ui.add(Button::new("Add").min_size(vec2(0.0, 22.0))).on_hover_text("Add another key or mouse button to this rule: together (C + Left click) or one after another (E → Left click).");
                            if r.clicked() {
                                rule.add_key();
                                self.chaos_capture = None;
                            }
                        }
                        if slots > 1 {
                            ui.end_row(); // keep "wait" and "hold" beside their numbers
                        }
                        if rule.then && slots > 1 {
                            ui.label(RichText::new("wait").color(p.muted));
                            ui.add(egui::DragValue::new(&mut rule.gap).range(0.0..=10.0).speed(0.05).max_decimals(2).suffix(" s"))
                                .on_hover_text("How long to wait between one press and the next. Give the game time to react, like pulling out a grenade before throwing it.");
                        }
                        rule.hold = rule.hold_time();
                        ui.label(RichText::new(if rule.again { "for" } else { "hold" }).color(p.muted));
                        ui.add(egui::DragValue::new(&mut rule.hold).range(if rule.again { 0.5..=30.0 } else { 0.0..=30.0 }).speed(0.1).max_decimals(1).suffix(" s"))
                            .on_hover_text(if rule.again { "How long to keep clicking." } else { "How long the keys and mouse buttons are held down. 0 is a quick tap or click." });
                        if rule.vk != 0 {
                            let click = rule.keys().last().is_some_and(|vk| chaos::MOUSE.iter().any(|(m, _)| m == vk));
                            ui.checkbox(&mut rule.again, if click { "Keep clicking" } else { "Keep pressing" })
                                .on_hover_text("Clicks again and again instead of holding.\nSome games ban this as an auto-clicker, Valorant among them: check your game's rules first.");
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Cooldown").color(p.muted));
                        ui.add(egui::DragValue::new(&mut rule.cooldown).range(0..=3600).speed(1.0).suffix(" s"))
                            .on_hover_text("How long before this rule can run again. Donations in between wait their turn; follows in between are skipped.");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add_enabled(rule.vk != 0 && !paused, Button::new("Test in 3s")).on_hover_text("Presses the key 3 seconds from now, so you have time to switch to your game.").clicked() {
                                test = Some((rule.clone(), for_test.clone()));
                            }
                        });
                    });
                });
            }
            if let Some(id) = delete {
                game.rules.retain(|r| r.id != id);
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.add(Button::new("+ Add a rule").min_size(vec2(0.0, 28.0))).clicked() {
                    let id = game.add_rule();
                    self.chaos_capture = Some((id, 0, false));
                }
                if game.rules.iter().any(|r| r.vk != 0) {
                    let key = egui::Id::new("chaos-shared");
                    let now = ui.input(|i| i.time);
                    let copied = ui.data(|d| d.get_temp::<f64>(key)).is_some_and(|t| now - t < 2.0);
                    let b = Button::new(if copied { "Copied" } else { "Share" }).min_size(vec2(0.0, 28.0));
                    if ui.add(b).on_hover_text("Copies this game's rules as a code. Another streamer can paste it under Add a game.").clicked() {
                        ui.ctx().copy_text(crate::setups::to_code(game));
                        ui.data_mut(|d| d.insert_temp(key, now));
                        ui.ctx().request_repaint_after(Duration::from_millis(2100));
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let r = ui.add(Button::new(RichText::new("Delete game").color(p.muted)).frame(false)).on_hover_text("Double-click to delete this game and its rules.");
                    if r.double_clicked() {
                        delete_game = true;
                    }
                });
            });
            if game.rules.len() > 1 {
                hint(ui, p, "When a donation is big enough for several rules of one kind, only the biggest runs.");
            }
            let status = self.chaos_ctl.status.lock().unwrap().clone();
            if !status.is_empty() {
                hint(ui, p, &status);
            }
        }
        if delete_game {
            cfg.games.retain(|g| g.id != sel);
            cfg.selected = cfg.games.first().map_or(0, |g| g.id);
            self.chaos_capture = None;
        }

        section(ui, p, "STREAM ALERT");
        self.alert_ui(ui, &mut cfg.alert);

        section(ui, p, "STREAM MENU");
        self.menu_ui(ui, &mut cfg.alert);

        section(ui, p, "CHAT BOTS");
        let r = ui
            .add(TextEdit::singleline(&mut self.chaos_bots_input).hint_text("streamelements, streamlabs").desired_width(f32::INFINITY))
            .on_hover_text("Tips count when one of these bots announces them in your chat, like “Joey just tipped $5.00!”. So do follows while Twitch isn't connected. Rough exchange rates turn other currencies into yours.");
        if r.changed() {
            cfg.tip_bots = self.chaos_bots_input.split(',').filter_map(util::normalize).collect();
        }
        ui.add_space(8.0);
        hint(ui, p, "Keys are pressed the ordinary Windows way. Games with anti-cheat may ignore them, and some forbid tools like this: check your game's rules first.");
        ui.add_space(20.0);

        if let Some((rule, game)) = test {
            self.actions.push(Action::ChaosTest(rule, game));
        }
        if cfg != before {
            self.settings.chaos = cfg;
            self.cfg_dirty = true;
        }
    }

    /// The alert viewers see in OBS.
    fn alert_ui(&mut self, ui: &mut Ui, a: &mut crate::alert::AlertCfg) {
        let p = &self.pal.clone();
        let alerts = self.chaos_ctl.alerts.clone();
        ui.checkbox(&mut a.on, "Show an alert on stream");
        if !a.on {
            hint(ui, p, "Viewers see who did it and what happened, like “Joey tipped $5 · Drop weapon”, when the keys are pressed.");
            return;
        }
        let test = ("Test alert", "Shows an alert without pressing anything");
        let Some(clicked) = obs_link(ui, p, a, a.link(), alerts.pages(), alerts.blocked(), "800 × 300", test) else { return };
        if clicked {
            alerts.show("Drop weapon", "Joey tipped $5");
        }
        ui.add_space(4.0);
        seg(ui, &mut a.style, &crate::alert::STYLES);
        seg(ui, &mut a.sound, &crate::alert::SOUNDS);
        if a.sound != "none" {
            row(ui, "Volume", |ui| {
                ui.add(Slider::new(&mut a.volume, 0.0..=1.0).show_value(false));
            });
        }
        row(ui, "Stays for", |ui| {
            ui.add(egui::DragValue::new(&mut a.secs).range(2.0..=15.0).speed(0.1).max_decimals(0).suffix(" s"));
        });
    }

    /// Choosing a game to add: a ready-made one, a shared one, or an empty one.
    fn add_game_ui(&mut self, ui: &mut Ui, cfg: &mut crate::chaos::Cfg) {
        let p = &self.pal.clone();
        let mut done = false;
        ui.add_space(4.0);
        hint(ui, p, "Pick a game to start with ready-made rules. They use the game's default keys, and you can change anything.");
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            for s in &crate::setups::SETUPS {
                if ui.add(Button::new(s.name).min_size(vec2(0.0, 28.0))).clicked() {
                    cfg.add_ready(s.game());
                    done = true;
                }
            }
            if ui.add(Button::new("Empty game").min_size(vec2(0.0, 28.0))).on_hover_text("No rules yet: add your own").clicked() {
                cfg.add_game();
                done = true;
            }
        });
        ui.add(TextEdit::singleline(&mut self.chaos_code).hint_text(RichText::new("Or paste a code someone shared").color(p.muted)).desired_width(f32::INFINITY));
        if !self.chaos_code.trim().is_empty() {
            match crate::setups::from_code(&self.chaos_code) {
                Some(game) => {
                    let n = game.rules.len();
                    ui.horizontal(|ui| {
                        if ui.add(Button::new("Add it").min_size(vec2(0.0, 28.0))).clicked() {
                            cfg.add_ready(game.clone());
                            done = true;
                        }
                        let name = if game.name.is_empty() { "Shared game" } else { &game.name };
                        ui.add(egui::Label::new(RichText::new(format!("{name}, {n} rule{}", if n == 1 { "" } else { "s" })).color(p.muted)).truncate());
                    });
                    hint(ui, p, "Look over its rules and keys before you go live.");
                }
                None => {
                    ui.label(RichText::new("That isn't a complete Sniddl code. Copy all of it and try again.").small().color(rgb(0xf59e0b)));
                }
            }
        }
        if done {
            self.chaos_adding = false;
            self.chaos_code.clear();
            self.chaos_capture = None;
        }
    }

    /// The list of rules viewers see in OBS.
    fn menu_ui(&mut self, ui: &mut Ui, a: &mut crate::alert::AlertCfg) {
        let p = &self.pal.clone();
        let alerts = self.chaos_ctl.alerts.clone();
        ui.checkbox(&mut a.menu, "Show a menu on stream");
        if !a.menu {
            hint(ui, p, "Viewers see what they can set off, like “100 bits · Drop weapon”. It follows your rules, so there's no picture to update.");
            return;
        }
        let size = if a.menu_shape == "tall" { "540 × 960" } else { "400 × 600" };
        let see = ("See it", "Opens the menu in your browser");
        let Some(clicked) = obs_link(ui, p, a, a.menu_link(), alerts.menu_pages(), alerts.blocked(), size, see) else { return };
        if clicked {
            platform::open_url(&a.menu_link());
        }
        ui.add_space(4.0);
        seg(ui, &mut a.menu_shape, &crate::alert::SHAPES);
        seg(ui, &mut a.menu_style, &crate::alert::STYLES);
        row(ui, "Title", |ui| {
            ui.add(TextEdit::singleline(&mut a.menu_title).hint_text("No title").char_limit(60).desired_width(210.0));
        });
        hint(ui, p, &format!("Set the source to {size} in OBS. Shows the rules that are on for the game you're playing. Rules count down while they cool off."));
    }

    /// Connect Twitch: signing in, and what it found.
    fn twitch_ui(&mut self, ui: &mut Ui, info: &crate::twitch::Info) {
        use crate::twitch::Phase;
        let p = &self.pal.clone();
        let warn = rgb(0xf59e0b);
        let mut connect = false;
        match &info.phase {
            Phase::Off | Phase::Failed(_) => {
                if let Phase::Failed(why) = &info.phase {
                    ui.label(RichText::new(why).small().color(warn));
                }
                let b = Button::new(RichText::new("Connect Twitch").family(bold()).color(Color32::WHITE)).fill(rgb(0x9147ff)).min_size(vec2(0.0, 28.0));
                connect = ui.add(b).on_hover_text("Opens twitch.tv to approve it. Sniddl never sees your password, and can only read followers and channel point rewards.").clicked();
                hint(ui, p, "For your own channel: new followers and channel point rewards can press keys.");
            }
            Phase::Starting => {
                ui.horizontal(|ui| {
                    ui.label("Connecting to Twitch…");
                    if ui.button("Cancel").clicked() {
                        self.twitch.disconnect();
                    }
                });
            }
            Phase::Approve { code, url } => {
                ui.label("Approve Sniddl Chat on the Twitch page that opened.");
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Code").color(p.muted));
                    ui.label(RichText::new(code).family(bold()).size(17.0));
                });
                ui.horizontal(|ui| {
                    if ui.button("Open the page again").clicked() {
                        platform::open_url(url);
                    }
                    if ui.button("Cancel").clicked() {
                        self.twitch.disconnect();
                    }
                });
                hint(ui, p, "Check that the page shows the same code. If you share your screen, you may want to hide it.");
            }
            Phase::On | Phase::Offline => {
                ui.horizontal(|ui| {
                    let on = info.phase == Phase::On;
                    ui.label(RichText::new(if on { "●" } else { "○" }).color(if on { rgb(0x22c55e) } else { warn }));
                    ui.label(RichText::new(&info.login).family(bold()));
                    if !on {
                        ui.label(RichText::new("reconnecting…").color(p.muted));
                    } else if let Some(n) = info.followers {
                        ui.label(RichText::new(format!("{n} follower{}", if n == 1 { "" } else { "s" })).color(p.muted));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(Button::new(RichText::new("Disconnect").color(p.muted)).frame(false)).clicked() {
                            self.twitch.disconnect();
                        }
                    });
                });
                match &info.rewards {
                    None => hint(ui, p, "Follows are read straight from Twitch. Channel points need an Affiliate or Partner channel."),
                    Some(r) if r.is_empty() => hint(ui, p, "Follows are read straight from Twitch. Make a channel point reward on Twitch to use it in a rule."),
                    Some(r) => hint(ui, p, &format!("Follows and {} channel point reward{} are read straight from Twitch.", r.len(), if r.len() == 1 { "" } else { "s" })),
                };
            }
        }
        if connect {
            self.twitch.connect(&self.shared, ui.ctx());
        }
    }

    fn settings_body(&mut self, ui: &mut Ui) {
        let p = self.pal;
        let ctx = ui.ctx().clone();
        // keep clear of the scroll bar
        ui.set_max_width(ui.available_width() - 12.0);

        section(ui, &p, "UPDATES");
        ui.horizontal(|ui| {
            ui.label(format!("Sniddl v{}", update::VERSION));
            if update::from_store() {
                return;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let busy = matches!(*self.upd.lock().unwrap(), Upd::Checking | Upd::Downloading { .. });
                if ui.add_enabled(!busy, Button::new("Check for updates")).clicked() {
                    self.upd_dismissed = None;
                    self.upd_hide_ready = false;
                    if matches!(*self.upd.lock().unwrap(), Upd::Error { .. } | Upd::UpToDate) {
                        *self.upd.lock().unwrap() = Upd::Idle;
                    }
                    update::check(self.upd.clone(), ctx.clone());
                }
            });
        });
        let status = match &*self.upd.lock().unwrap() {
            Upd::Idle => String::new(),
            Upd::Checking => "Checking…".into(),
            Upd::UpToDate => "Up to date ✓".into(),
            Upd::Available { version, .. } => format!("Version {version} is available."),
            Upd::Downloading { version, pct } => format!("Downloading {version}… {pct}%"),
            Upd::Ready { version, .. } => format!("Version {version} is ready. Restart to finish."),
            Upd::Error { msg, .. } => msg.clone(),
        };
        if update::from_store() {
            hint(ui, &p, "Updates come from the Microsoft Store.");
        } else if !status.is_empty() {
            hint(ui, &p, &status);
        }

        section(ui, &p, "LOOK");
        row(ui, "Theme", |ui| {
            seg(ui, &mut self.settings.theme, &[("dark", "Dark"), ("light", "Light"), ("system", "Auto")]);
        });
        row(ui, "Text size", |ui| {
            ui.add(Slider::new(&mut self.settings.font_size, 11.0..=20.0).step_by(1.0).show_value(false));
        });
        ui.checkbox(&mut self.settings.timestamps, "Timestamps");
        ui.checkbox(&mut self.settings.badges, "Badges");
        ui.checkbox(&mut self.settings.animate_emotes, "Animated emotes")
            .on_hover_text("Turn off to use less of your GPU while you play.");

        section(ui, &p, "GAME OVERLAY");
        if ui
            .add(Button::new(RichText::new("🎮  Start game overlay").color(Color32::WHITE)).fill(p.accent).min_size(vec2(0.0, 30.0)).corner_radius(8))
            .on_hover_text("Shows chat in a small see-through window on top of your game.\nYour game needs to run in Borderless or Windowed fullscreen.")
            .clicked()
        {
            self.actions.push(Action::Overlay(true));
        }
        ui.add_space(2.0);
        row(ui, "Background", |ui| {
            let mut v = (self.settings.overlay_opacity * 100.0).round();
            if ui.add(Slider::new(&mut v, 0.0..=100.0).suffix("%")).changed() {
                self.settings.overlay_opacity = v / 100.0;
            }
        });
        ui.checkbox(&mut self.settings.overlay_compact, "Compact").on_hover_text("Hide timestamps and badges in the overlay.");
        if self.hotkey_ok {
            hint(ui, &p, "Ctrl+Shift+O starts or locks the overlay.")
                .on_hover_text("Locked, your clicks go through to the game. Press Ctrl+Shift+O again to unlock it.");
        } else {
            hint(ui, &p, "Ctrl+Shift+O is taken by another app. Use the 🔒 button instead.");
        }

        section(ui, &p, "ADD-ONS");
        row(ui, "🎲  Chaos Keys", |ui| {
            if ui.button("Open").on_hover_text("Donations press a key in your game. It has its own 🎲 button at the top.").clicked() {
                self.drawer = false;
                self.chaos_open = true;
            }
            ui.label(RichText::new(if self.settings.chaos.enabled { "On" } else { "Off" }).small().color(p.muted));
        });

        section(ui, &p, "SOUNDS");
        row(ui, "Play for", |ui| {
            if seg(ui, &mut self.settings.sound_when, &[("all", "All"), ("highlights", "Highlights"), ("mentions", "Mentions"), ("off", "Off")]) {
                if self.settings.sound_when != "off" {
                    self.settings.sound_muted = false;
                }
                self.cfg_dirty = true;
            }
        });
        if self.settings.sound_when == "mentions" && self.settings.username.is_empty() {
            hint(ui, &p, "Add your name below so Sniddl knows when you're mentioned.");
        }
        if self.settings.sound_when == "all" {
            row(ui, "Busy chats", |ui| {
                if seg(ui, &mut self.settings.sound_busy, &[("much-fewer", "Rare"), ("fewer", "Fewer"), ("auto", "Auto"), ("every", "All")]) {
                    self.cfg_dirty = true;
                }
            });
            let busy_hint = match self.settings.sound_busy.as_str() {
                "every" => "A sound for every message.",
                "fewer" => "Up to 10 sounds a minute per channel.",
                "much-fewer" => "Up to 3 sounds a minute per channel.",
                _ => "Fewer sounds the faster chat moves.",
            };
            hint(ui, &p, busy_hint);
            if ui.checkbox(&mut self.settings.sound_softer, "Quieter in busy chats").changed() {
                self.cfg_dirty = true;
            }
            if let Some((key, chatters, rate, busyness)) = self.live.clone() {
                let name = short_name(&key);
                let busy = match self.settings.sound_busy.as_str() {
                    "every" => Busy::Every,
                    "fewer" => Busy::Fewer,
                    "much-fewer" => Busy::MuchFewer,
                    _ => Busy::Auto,
                };
                let sounds = match model::busy_limit(busy, busyness) {
                    None => "every message".to_string(),
                    Some(n) => format!("up to {n}/min"),
                };
                let vol = if self.settings.sound_softer { (model::softness(busyness) * 100.0).round() as u32 } else { 100 };
                let text = if self.settings.muted_channels.contains(&key) {
                    format!("{name} is muted.")
                } else {
                    format!("{name}: {rate} msgs/min → {sounds}{}", if vol < 100 { format!(", {vol}% volume") } else { String::new() })
                };
                Frame::new().fill(p.panel2).corner_radius(8).inner_margin(Margin::symmetric(8, 5)).show(ui, |ui| {
                    ui.label(RichText::new(text).small()).on_hover_text(format!(
                        "{chatters} {} chatting right now",
                        if chatters == 1 { "person" } else { "people" }
                    ));
                });
            }
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            for (id, name, _) in sound::SOUNDS {
                let on = self.settings.sound == id;
                let b = Button::new(format!("{name}  ▶")).selected(on).min_size(vec2(92.0, 28.0));
                if ui.add(b).on_hover_text("Use this sound (plays a preview)").clicked() {
                    self.settings.sound = id.to_string();
                    self.cfg_dirty = true;
                    sound::play(id, self.settings.volume);
                }
            }
        });
        self.custom_sounds_ui(ui, &p);
        row(ui, "Volume", |ui| {
            let mut v = (self.settings.volume * 100.0).round();
            let r = ui.add(Slider::new(&mut v, 0.0..=100.0).show_value(false));
            if r.changed() {
                self.settings.volume = v / 100.0;
                self.cfg_dirty = true;
            }
            if r.drag_stopped() || (r.changed() && !r.dragged()) {
                sound::play(&self.settings.sound, self.settings.volume);
            }
        });
        hint(ui, &p, "Right-click a tab to mute that channel.");

        section(ui, &p, "YOUR NAME");
        let r = ui
            .add(TextEdit::singleline(&mut self.username_input).hint_text("Your Twitch name").desired_width(f32::INFINITY))
            .on_hover_text("Messages that mention you get a red highlight.");
        if r.lost_focus() {
            let v = util::normalize(&self.username_input).unwrap_or_default();
            self.username_input = v.clone();
            if v != self.settings.username {
                self.settings.username = v;
                self.cfg_dirty = true;
            }
        }

        section(ui, &p, "HIGHLIGHT WORDS");
        let r = ui
            .add(TextEdit::singleline(&mut self.hl_input).hint_text("Add a word, then press Enter").desired_width(f32::INFINITY))
            .on_hover_text("Messages with these words get a yellow highlight.");
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            let v = self.hl_input.trim().to_string();
            if !v.is_empty() && !self.settings.highlights.contains(&v) {
                self.settings.highlights.push(v);
                self.cfg_dirty = true;
                self.need_rehl = true;
            }
            self.hl_input.clear();
            r.request_focus();
        }
        if chips(ui, &p, &mut self.settings.highlights, None) {
            self.cfg_dirty = true;
            self.need_rehl = true;
        }

        section(ui, &p, "HIGHLIGHTED PEOPLE");
        if chips(ui, &p, &mut self.settings.highlight_users, Some("None yet. Click a name in chat to add someone.")) {
            self.cfg_dirty = true;
            self.need_rehl = true;
        }

        section(ui, &p, "HIDDEN PEOPLE");
        let r = ui
            .add(TextEdit::singleline(&mut self.hide_input).hint_text("Add a name, then press Enter").desired_width(f32::INFINITY))
            .on_hover_text("You won't see messages from these people.");
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            if let Some(v) = util::normalize(&self.hide_input) {
                if !self.settings.hidden_users.contains(&v) {
                    self.settings.hidden_users.push(v);
                    self.cfg_dirty = true;
                    self.need_hidden = true;
                }
            }
            self.hide_input.clear();
            r.request_focus();
        }
        if chips(ui, &p, &mut self.settings.hidden_users, None) {
            self.cfg_dirty = true;
        }
        ui.add_space(20.0);
    }

    fn track_window(&mut self, ctx: &Context) {
        let (outer, inner, min, max) = ctx.input(|i| {
            let v = i.viewport();
            (v.outer_rect, v.inner_rect, v.minimized, v.maximized)
        });
        // right after switching to/from the overlay the window is still changing size
        if min == Some(true) || max == Some(true) || self.mode_changed.elapsed() < Duration::from_millis(1500) {
            if self.mode_changed.elapsed() < Duration::from_millis(1600) {
                ctx.request_repaint_after(Duration::from_millis(1600));
            }
            return;
        }
        if let (Some(o), Some(inr)) = (outer, inner) {
            let w = Some([o.min.x.round(), o.min.y.round(), inr.width().round(), inr.height().round()]);
            let slot = if self.settings.overlay { &mut self.settings.overlay_window } else { &mut self.settings.window };
            if *slot != w {
                *slot = w;
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.frame_no += 1;
        self.next_anim = None;
        self.apply_style(ctx);
        let shared = self.shared.clone();
        let images = self.images.clone();
        let mut sh = shared.lock().unwrap();
        if self.cfg_dirty {
            self.sync_cfg(&mut sh);
        }
        sh.chaos_reports();
        // Just connected: this is the streamer's channel, so open it and count its events.
        let me = {
            let mut i = self.twitch.info.lock().unwrap();
            std::mem::take(&mut i.fresh).then(|| i.login.clone())
        };
        if let Some(me) = me {
            self.open_channel(&mut sh, &me, false);
            if !self.settings.chaos.channels.contains(&me) {
                self.settings.chaos.channels.push(me);
            }
            self.cfg_dirty = true;
        }
        // While a key is being picked, the pause key is just another key.
        let picking = self.chaos_capture.is_some() || self.chaos_pause_pick.is_some();
        let pause_key = if self.settings.chaos.enabled && !picking { self.settings.chaos.pause_vk } else { 0 };
        self.chaos_ctl.pause_key.store(pause_key as u32, Ordering::SeqCst);
        // Ctrl+Shift+O, from anywhere: start the overlay, or lock/unlock it.
        if self.hotkey_hit.swap(false, Ordering::SeqCst) {
            if self.settings.overlay {
                self.set_locked(&mut sh, !self.locked);
            } else {
                self.set_overlay(&mut sh, true);
            }
        }
        // Switching to a locked overlay (Alt+Tab, taskbar) unlocks it.
        let focused = ctx.input(|i| i.focused);
        if focused && !self.was_focused && self.locked {
            self.set_locked(&mut sh, false);
        }
        self.was_focused = focused;

        let overlay = self.settings.overlay;
        self.keys(ctx, &sh);
        if !overlay {
            self.header(ctx, &sh);
            if self.add_open {
                self.add_bar(ctx, &sh);
            }
            self.update_bar(ctx);
            if self.search_open && sh.active.is_some() {
                self.search_bar(ctx);
            }
            self.footer(ctx, &sh);
        }
        {
            let mut im = images.lock().unwrap();
            let frame = if overlay {
                let a = (self.settings.overlay_opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
                let [r, g, b, _] = self.pal.bg.to_array();
                // room at the bottom for the watermark, so it never covers chat
                let bottom = if show_watermark() { 20 } else { 4 };
                Frame::new().fill(Color32::from_rgba_unmultiplied(r, g, b, a)).corner_radius(10).inner_margin(Margin { left: 0, right: 0, top: 4, bottom })
            } else {
                Frame::new().fill(self.pal.bg)
            };
            CentralPanel::default().frame(frame).show(ctx, |ui| {
                match sh.active.clone().and_then(|a| sh.idx(&a)) {
                    Some(i) => self.chat(ui, &mut sh, &mut im, i),
                    None if overlay => self.overlay_empty(ui),
                    None => self.welcome(ui, &sh),
                }
            });
            self.card_ui(ctx, &sh, &mut im);
            if self.last_prune.elapsed() > Duration::from_secs(10) {
                self.last_prune = Instant::now();
                im.prune(Duration::from_secs(120), Duration::from_secs(15));
            }
        }
        if overlay {
            self.overlay_controls(ctx, &sh);
        } else {
            if self.chaos_open {
                ctx.request_repaint_after(Duration::from_secs(1)); // show what the key presser did
            }
            if self.drawer {
                self.live = sh.active.clone().and_then(|a| sh.idx(&a)).map(|i| {
                    let ch = &mut sh.channels[i];
                    ch.update_stats();
                    (ch.name.clone(), ch.chatters, ch.rate, ch.busyness())
                });
                ctx.request_repaint_after(Duration::from_secs(2)); // keep the live numbers fresh
            }
            self.drawer_ui(ctx);
        }
        for a in std::mem::take(&mut self.actions) {
            self.apply(a, &mut sh);
        }
        if self.cfg_dirty {
            self.sync_cfg(&mut sh);
        }
        let title = match &sh.active {
            Some(a) => format!("{} — Sniddl", short_name(a)),
            None => "Sniddl".to_string(),
        };
        drop(sh);
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        self.track_window(ctx);
        if self.last_save.elapsed() > Duration::from_secs(1) && self.settings != self.saved {
            settings::save(&self.settings);
            self.saved = self.settings.clone();
            self.last_save = Instant::now();
        }
        if let Some(ms) = self.next_anim {
            // cap animation at ~30 fps, ~15 fps when Sniddl isn't the focused window
            let floor = if ctx.input(|i| i.focused) { 33 } else { 66 };
            ctx.request_repaint_after(Duration::from_millis(ms.max(floor) as u64));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.chaos_ctl.shut_down();
        settings::save(&self.settings);
    }

    fn clear_color(&self, _visuals: &Visuals) -> [f32; 4] {
        if self.settings.overlay {
            [0.0; 4] // see-through; the chat panel paints its own (adjustable) background
        } else {
            self.pal.bg.to_normalized_gamma_f32()
        }
    }
}

// ---------- small widgets ----------

/// "VALORANT-Win64-Shipping.exe" -> "VALORANT-Win64-Sh…"
fn short_exe(exe: &str) -> String {
    let name = exe.strip_suffix(".exe").unwrap_or(exe);
    if name.chars().count() <= 20 {
        return name.to_string();
    }
    name.chars().take(18).chain(['…']).collect()
}

fn toggle(list: &mut Vec<String>, v: &str) {
    if let Some(i) = list.iter().position(|x| x == v) {
        list.remove(i);
    } else {
        list.push(v.to_string());
    }
}

/// Gives every piece of text painted since shape `start` a thin dark outline, so the overlay
/// stays readable over bright parts of a game.
fn outline_text(ctx: &Context, layer: egui::LayerId, start: usize) {
    use egui::epaint::{Shape, TextShape};
    ctx.graphics_mut(|g| {
        let list = g.entry(layer);
        let end = list.next_idx().0;
        for idx in start..end {
            list.mutate_shape(egui::layers::ShapeIdx(idx), |cs| {
                if let Shape::Text(t) = &cs.shape {
                    let shade = Color32::from_black_alpha((170.0 * t.opacity_factor) as u8);
                    let mut parts: Vec<Shape> = [vec2(1.0, 1.0), vec2(-1.0, 1.0), vec2(1.0, -1.0), vec2(-1.0, -1.0)]
                        .into_iter()
                        .map(|o| Shape::Text(TextShape { pos: t.pos + o, underline: Stroke::NONE, ..t.clone() }.with_override_text_color(shade)))
                        .collect();
                    parts.push(cs.shape.clone());
                    cs.shape = Shape::Vec(parts);
                }
            });
        }
    });
}

fn jump_to_live(sh: &mut Shared) {
    if let Some(i) = sh.active.clone().and_then(|a| sh.idx(&a)) {
        let ch = &mut sh.channels[i];
        ch.jump = true;
        ch.at_bottom = true;
        ch.new_count = 0;
    }
}

fn icon_btn(ui: &mut Ui, p: &Pal, glyph: &str, on: bool, tip: &str) -> Response {
    let b = Button::new(RichText::new(glyph).size(15.0).color(if on { p.accent } else { p.muted }))
        .fill(if on { p.accent_weak } else { Color32::TRANSPARENT })
        .stroke(Stroke::NONE)
        .corner_radius(8)
        .min_size(vec2(30.0, 28.0));
    ui.add(b).on_hover_text(tip)
}

/// The row that gets a page into OBS: its link, another button, and whether OBS shows it.
/// Returns whether that other button was clicked, or None when there's no link to give.
#[allow(clippy::too_many_arguments)]
fn obs_link(ui: &mut Ui, p: &Pal, a: &mut crate::alert::AlertCfg, link: String, pages: usize, blocked: bool, size: &str, (label, tip): (&str, &str)) -> Option<bool> {
    if blocked {
        ui.label(RichText::new("Another program uses this link's address. Pick a new one, then paste it into OBS again.").small().color(rgb(0xf59e0b)));
        if ui.button("New link").clicked() {
            a.port = if a.port < 47400 { a.port + 1 } else { 47331 };
        }
        return None;
    }
    let mut clicked = false;
    ui.horizontal(|ui| {
        if ui.button("Copy link for OBS").on_hover_text(&link).clicked() {
            ui.ctx().copy_text(link);
        }
        clicked = ui.button(label).on_hover_text(tip).clicked();
        let (dot, text, color) = if pages > 0 { ("●", "Connected", rgb(0x22c55e)) } else { ("○", "Not in OBS yet", p.muted) };
        ui.label(RichText::new(dot).color(color));
        ui.label(RichText::new(text).color(p.muted));
    });
    if pages == 0 {
        hint(ui, p, &format!("In OBS: Sources → + → Browser, paste the link as the URL, and set the size to {size}. Keep Sniddl open while you stream."));
    }
    ui.ctx().request_repaint_after(Duration::from_secs(1)); // to notice OBS coming and going
    Some(clicked)
}

fn section(ui: &mut Ui, p: &Pal, title: &str) {
    ui.add_space(18.0);
    ui.label(RichText::new(title).size(11.5).family(bold()).color(p.muted));
    ui.add_space(4.0);
}

/// A short grey line under a setting.
fn hint(ui: &mut Ui, p: &Pal, text: &str) -> egui::Response {
    ui.label(RichText::new(text).small().color(p.muted))
}

fn row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::left_to_right(Align::Center), |ui| {
        ui.label(label);
        ui.with_layout(Layout::right_to_left(Align::Center), add);
    });
}

fn seg(ui: &mut Ui, cur: &mut String, opts: &[(&str, &str)]) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (v, label) in opts {
            if ui.add(Button::new(*label).selected(cur == v)).clicked() && cur != v {
                *cur = v.to_string();
                changed = true;
            }
        }
    });
    changed
}

fn chips(ui: &mut Ui, p: &Pal, list: &mut Vec<String>, empty: Option<&str>) -> bool {
    let mut remove = None;
    ui.horizontal_wrapped(|ui| {
        if list.is_empty() {
            if let Some(t) = empty {
                ui.label(RichText::new(t).small().color(p.muted));
            }
        }
        for (i, v) in list.iter().enumerate() {
            Frame::new().fill(p.panel2).corner_radius(12).inner_margin(Margin::symmetric(8, 2)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(v);
                    if ui.add(Button::new("×").frame(false).small()).on_hover_text("Remove").clicked() {
                        remove = Some(i);
                    }
                });
            });
        }
    });
    match remove {
        Some(i) => {
            list.remove(i);
            true
        }
        None => false,
    }
}

/// What a tab shows about being live. The All chats tab adds up its channels.
fn tab_live(sh: &Shared, name: &str, own: Option<&model::LiveInfo>) -> Option<model::LiveInfo> {
    if name != ALL_KEY {
        return own.cloned();
    }
    let others: Vec<&model::Channel> = sh.channels.iter().filter(|c| c.name != ALL_KEY).collect();
    let on: Vec<(&str, Option<u64>)> = others.iter().filter_map(|c| c.live.as_ref().filter(|l| l.live).map(|l| (c.name.as_str(), l.viewers))).collect();
    if on.is_empty() {
        return None;
    }
    let total: u64 = on.iter().filter_map(|(_, v)| *v).sum();
    let list: Vec<String> = on.iter().map(|(n, v)| format!("{} {}{}", Platform::of(n).glyph(), short_name(n), v.map(|v| format!(" ({})", compact(v))).unwrap_or_default())).collect();
    let title = format!("🔴 {} of {} live · {} watching in all\n{}", on.len(), others.len(), grouped(total), list.join("\n"));
    Some(model::LiveInfo { live: true, viewers: Some(total), title, since: None })
}

/// 842, 1.2K, 12K, 1.3M
fn compact(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=9_999 => format!("{:.1}K", n as f64 / 1_000.0).replace(".0K", "K"),
        10_000..=999_999 => format!("{}K", n / 1_000),
        _ => format!("{:.1}M", n as f64 / 1_000_000.0).replace(".0M", "M"),
    }
}

/// 12,345
fn grouped(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// How long since a Unix time, like "3h 12m" or "45m".
fn how_long(since: i64) -> String {
    let m = ((chrono::Utc::now().timestamp() - since).max(0) / 60) as u64;
    match (m / 60, m % 60) {
        (0, m) => format!("{m}m"),
        (h, m) if h < 24 => format!("{h}h {m}m"),
        (h, _) => format!("{}d {}h", h / 24, h % 24),
    }
}

/// Whether to show "Powered by sniddl.com" (in the status bar, and in the game overlay).
/// Always on for now; this is where a paid copy will turn it off.
fn show_watermark() -> bool {
    true
}
