//! Windows bits: one window at a time, opening links, and system fonts.
use crate::util::wide;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, POINT};
use windows_sys::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONULL};
use windows_sys::Win32::System::Threading::{CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE, INFINITE};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const MUTEX: &str = "Local\\Sniddl.Native.Instance";
const SHOW_EVENT: &str = "Local\\Sniddl.Native.Show";

/// True if we're the only Sniddl. Otherwise asks the open one to come to the front.
/// After an update the old copy is still closing, so `wait` retries for a few seconds.
pub fn claim_single_instance(wait: bool) -> bool {
    let name = wide(MUTEX);
    let tries = if wait { 40 } else { 1 };
    for _ in 0..tries {
        unsafe {
            let h = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
            if h.is_null() {
                return true;
            }
            if GetLastError() != ERROR_ALREADY_EXISTS {
                return true; // keep the handle open for the life of the process
            }
            CloseHandle(h);
        }
        if wait {
            std::thread::sleep(Duration::from_millis(150));
        }
    }
    unsafe {
        let ev = OpenEventW(EVENT_MODIFY_STATE, 0, wide(SHOW_EVENT).as_ptr());
        if !ev.is_null() {
            SetEvent(ev);
            CloseHandle(ev);
        }
    }
    false
}

/// Brings the window forward when someone launches Sniddl again.
pub fn listen_for_show(ctx: egui::Context) {
    std::thread::Builder::new()
        .name("show".into())
        .stack_size(64 * 1024)
        .spawn(move || unsafe {
            let ev = CreateEventW(std::ptr::null(), 0, 0, wide(SHOW_EVENT).as_ptr());
            if ev.is_null() {
                return;
            }
            loop {
                WaitForSingleObject(ev, INFINITE);
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                ctx.request_repaint();
            }
        })
        .ok();
}

/// The overlay hotkey, Ctrl+Shift+O. It works while a game has focus, which matters because a
/// locked overlay lets every click through to the game and can't be clicked itself.
/// Returns false if another app already uses that key.
pub fn listen_for_hotkey(ctx: egui::Context, hit: Arc<AtomicBool>) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("hotkey".into())
        .stack_size(64 * 1024)
        .spawn(move || unsafe {
            // A hotkey belongs to the thread that registers it, so this thread also waits for it.
            let ok = RegisterHotKey(std::ptr::null_mut(), 1, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, b'O' as u32) != 0;
            let _ = tx.send(ok);
            if !ok {
                return;
            }
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                if msg.message == WM_HOTKEY {
                    hit.store(true, Ordering::SeqCst);
                    ctx.request_repaint();
                }
            }
        })
        .is_ok();
    spawned && rx.recv_timeout(Duration::from_secs(2)).unwrap_or(false)
}

/// Encrypts bytes so only this Windows user can read them back.
pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
    crypt(data, true)
}

pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    crypt(data, false)
}

fn crypt(data: &[u8], lock: bool) -> Option<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    unsafe {
        let ok = if lock {
            CryptProtectData(&input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        if ok == 0 || out.pbData.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        Some(v)
    }
}

pub fn open_url(url: &str) {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return;
    }
    unsafe {
        ShellExecuteW(std::ptr::null_mut(), wide("open").as_ptr(), wide(url).as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL);
    }
}

/// Windows' Open dialog for picking a sound (or a video to take the sound from). Blocks until it closes,
/// so call it from its own thread.
pub fn pick_sound_file(exts: &[&str]) -> Option<std::path::PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW};
    let pattern = exts.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(";");
    // pairs of (label, pattern), each ending in a nul, and an extra nul at the very end
    let filter: Vec<u16> = format!("Sounds and videos\0{pattern}\0All files\0*.*\0\0").encode_utf16().collect();
    let title = wide("Pick a sound for Sniddl");
    let mut buf = vec![0u16; 4096];
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.nFilterIndex = 1;
    ofn.lpstrFile = buf.as_mut_ptr();
    ofn.nMaxFile = buf.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    ofn.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    if unsafe { GetOpenFileNameW(&mut ofn) } == 0 {
        return None; // cancelled
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(std::path::PathBuf::from(String::from_utf16_lossy(&buf[..len])))
}

pub fn point_on_screen(x: f32, y: f32) -> bool {
    unsafe { !MonitorFromPoint(POINT { x: x as i32 + 40, y: y as i32 + 10 }, MONITOR_DEFAULTTONULL).is_null() }
}

/// Maps a font file from C:\Windows\Fonts. Mapped (not copied) so it costs almost no private memory.
fn map_font(file: &str, index: u32) -> Option<egui::FontData> {
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let f = std::fs::File::open(format!("{dir}\\Fonts\\{file}")).ok()?;
    let map = unsafe { memmap2::Mmap::map(&f) }.ok()?;
    let bytes: &'static [u8] = Box::leak(Box::new(map));
    Some(egui::FontData { index, ..egui::FontData::from_static(bytes) })
}

pub fn install_fonts(ctx: &egui::Context) {
    use egui::{FontFamily, FontTweak};
    let mut fonts = egui::FontDefinitions::default();
    let defaults = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let tweak = FontTweak { y_offset_factor: 0.0, ..Default::default() };
    let mut main = Vec::new();
    let mut bold = Vec::new();
    if let Some(mut f) = map_font("segoeui.ttf", 0) {
        f.tweak = tweak;
        fonts.font_data.insert("segoe".into(), Arc::new(f));
        main.push("segoe".to_string());
    }
    if let Some(mut f) = map_font("seguisb.ttf", 0) {
        f.tweak = tweak;
        fonts.font_data.insert("segoe-sb".into(), Arc::new(f));
        bold.push("segoe-sb".to_string());
    }
    // Fallbacks for symbols, emoji and other scripts (Chinese, Japanese, Korean, Indic, Thai).
    let mut fallback = Vec::new();
    for (name, file, idx) in [("symbols", "seguisym.ttf", 0)] {
        if let Some(f) = map_font(file, idx) {
            fonts.font_data.insert(name.into(), Arc::new(f));
            fallback.push(name.to_string());
        }
    }
    fallback.extend(defaults.iter().filter(|n| n.as_str() != "Ubuntu-Light").cloned());
    for (name, file, idx) in [
        ("emoji", "seguiemj.ttf", 0),
        ("cjk-sc", "msyh.ttc", 0),
        ("jp", "YuGothM.ttc", 0),
        ("kr", "malgun.ttf", 0),
        ("indic", "Nirmala.ttc", 0),
        ("thai", "LeelawUI.ttf", 0),
    ] {
        if let Some(f) = map_font(file, idx) {
            fonts.font_data.insert(name.into(), Arc::new(f));
            fallback.push(name.to_string());
        }
    }
    if main.is_empty() {
        main = defaults.clone();
    }
    if bold.is_empty() {
        bold = main.clone();
    }
    main.extend(fallback.iter().cloned());
    bold.extend(fallback.iter().cloned());
    fonts.families.insert(FontFamily::Proportional, main);
    fonts.families.insert(FontFamily::Name("bold".into()), bold);
    ctx.set_fonts(fonts);
}
