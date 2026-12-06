#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Sniddl — a light, friendly Twitch chat reader. Native Rust build.

mod irc;
mod live;
mod model;
mod net;
mod platform;
mod settings;
mod sound;
mod ui;
mod update;
mod util;

pub const LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");

pub const TWITCH_PNG: &[u8] = include_bytes!("../assets/platforms/twitch.png");
pub const YOUTUBE_PNG: &[u8] = include_bytes!("../assets/platforms/youtube.png");
pub const KICK_PNG: &[u8] = include_bytes!("../assets/platforms/kick.png");

pub fn logo_rgba() -> (Vec<u8>, u32, u32) {
    png_rgba(LOGO_PNG)
}

pub fn png_rgba(png: &[u8]) -> (Vec<u8>, u32, u32) {
    match image::load_from_memory(png) {
        Ok(img) => {
            let img = img.to_rgba8();
            let (w, h) = img.dimensions();
            (img.into_raw(), w, h)
        }
        Err(_) => (vec![0; 4], 1, 1),
    }
}

fn main() -> eframe::Result<()> {
    let updated = std::env::args().any(|a| a == "--updated");
    // A copy with its own settings folder (SNIDDL_DATA_DIR, used for testing) may run alongside.
    let separate = std::env::var_os("SNIDDL_DATA_DIR").is_some();
    if !separate && !platform::claim_single_instance(updated) {
        return Ok(()); // the open Sniddl was asked to come to the front
    }
    update::cleanup_old();
    let settings = settings::load();

    let (rgba, w, h) = logo_rgba();
    let mut vb = egui::ViewportBuilder::default()
        .with_title("Sniddl")
        .with_app_id("Sniddl")
        .with_inner_size([460.0, 760.0])
        .with_min_inner_size([340.0, 400.0])
        .with_icon(egui::IconData { rgba, width: w, height: h })
        // See-through is only used by the game overlay; the normal window paints a solid background.
        .with_transparent(true);
    let (geom, min) = if settings.overlay { (settings.overlay_window, ui::OVERLAY_MIN) } else { (settings.window, [340.0, 400.0]) };
    if let Some([x, y, ww, hh]) = geom {
        if ww >= min[0] && hh >= min[1] {
            vb = vb.with_inner_size([ww, hh]);
        }
        if platform::point_on_screen(x, y) {
            vb = vb.with_position([x, y]);
        }
    }
    if settings.overlay {
        vb = vb.with_decorations(false).with_min_inner_size(ui::OVERLAY_MIN).with_always_on_top();
    } else if settings.pinned {
        vb = vb.with_always_on_top();
    }
    let options = eframe::NativeOptions { viewport: vb, vsync: true, ..Default::default() };
    eframe::run_native("Sniddl", options, Box::new(move |cc| Ok(Box::new(ui::App::new(cc, settings)))))
}
