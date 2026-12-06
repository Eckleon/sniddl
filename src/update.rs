//! In-app updates from GitHub Releases. Sniddl is one .exe, so updating means:
//! download the new .exe, swap it in for the running one, and restart.
use crate::net;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const OWNER: &str = "Eckleon";
pub const REPO: &str = "sniddl";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone)]
pub enum State {
    Idle,
    Checking,
    UpToDate,
    Available { version: String, url: String },
    Downloading { version: String, pct: u8 },
    Ready { version: String, path: PathBuf },
    Error { msg: String, download: bool },
}

pub type Shared = Arc<Mutex<State>>;

/// True when this copy was installed from the Microsoft Store (it runs from an MSIX package).
/// The Store keeps those copies up to date, and their exe sits in a read-only folder, so
/// Sniddl's own updater stays off.
pub fn from_store() -> bool {
    static STORE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *STORE.get_or_init(|| {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentPackageFullName(len: *mut u32, name: *mut u16) -> i32;
        }
        const APPMODEL_ERROR_NO_PACKAGE: i32 = 15700;
        let mut len = 0u32;
        // with no buffer it fails either way; the error says whether there is a package
        unsafe { GetCurrentPackageFullName(&mut len, std::ptr::null_mut()) != APPMODEL_ERROR_NO_PACKAGE }
    })
}

fn parse_ver(v: &str) -> (u32, u32, u32) {
    let mut it = v.trim_start_matches('v').split(|c: char| c == '.' || c == '-').map(|p| p.parse().unwrap_or(0));
    (it.next().unwrap_or(0), it.next().unwrap_or(0), it.next().unwrap_or(0))
}

fn friendly(e: &str, download: bool) -> String {
    if e.contains("HTTP 404") {
        "No updates have been published yet.".into()
    } else if e.contains("HTTP") {
        if download { "The update couldn't be downloaded. Please try again." } else { "Couldn't check for updates right now." }.into()
    } else {
        "Couldn't reach the update server. Check your internet connection.".into()
    }
}

fn set(st: &Shared, ctx: &egui::Context, s: State) {
    *st.lock().unwrap() = s;
    ctx.request_repaint();
}

pub fn check(st: Shared, ctx: egui::Context) {
    {
        let mut s = st.lock().unwrap();
        if matches!(*s, State::Checking | State::Downloading { .. } | State::Ready { .. }) {
            return;
        }
        *s = State::Checking;
    }
    ctx.request_repaint();
    std::thread::spawn(move || {
        let url = format!("https://api.github.com/repos/{OWNER}/{REPO}/releases/latest");
        let next = match net::get_json(&url) {
            Err(e) => State::Error { msg: friendly(&e, false), download: false },
            Ok(v) => {
                let tag = v["tag_name"].as_str().unwrap_or("");
                let asset = v["assets"].as_array().and_then(|a| {
                    a.iter().find(|x| x["name"].as_str().map_or(false, |n| n.starts_with("Sniddl-") && n.ends_with("-win64.exe")))
                });
                match asset {
                    Some(a) if parse_ver(tag) > parse_ver(VERSION) => State::Available {
                        version: tag.trim_start_matches('v').to_string(),
                        url: a["browser_download_url"].as_str().unwrap_or("").to_string(),
                    },
                    _ => State::UpToDate,
                }
            }
        };
        set(&st, &ctx, next);
    });
}

pub fn download(st: Shared, ctx: egui::Context) {
    let (version, url) = match &*st.lock().unwrap() {
        State::Available { version, url } => (version.clone(), url.clone()),
        _ => return,
    };
    set(&st, &ctx, State::Downloading { version: version.clone(), pct: 0 });
    std::thread::spawn(move || {
        let fail = |st: &Shared, ctx: &egui::Context, e: String| set(st, ctx, State::Error { msg: friendly(&e, true), download: true });
        let resp = match net::agent().get(&url).timeout(Duration::from_secs(600)).call() {
            Ok(r) => r,
            Err(e) => return fail(&st, &ctx, net::err(e)),
        };
        let total: u64 = resp.header("Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0);
        let path = std::env::temp_dir().join(format!("Sniddl-{version}-update.exe"));
        let Ok(mut out) = std::fs::File::create(&path) else { return fail(&st, &ctx, "file".into()) };
        let mut r = resp.into_reader();
        let mut buf = vec![0u8; 64 * 1024];
        let (mut got, mut last_pct) = (0u64, 0u8);
        loop {
            match r.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if out.write_all(&buf[..n]).is_err() {
                        return fail(&st, &ctx, "write".into());
                    }
                    got += n as u64;
                    let pct = if total > 0 { (got * 100 / total).min(100) as u8 } else { 0 };
                    if pct != last_pct {
                        last_pct = pct;
                        set(&st, &ctx, State::Downloading { version: version.clone(), pct });
                    }
                }
                Err(e) => return fail(&st, &ctx, e.to_string()),
            }
        }
        drop(out);
        // sanity check: a Windows program starts with "MZ"
        let ok = (total == 0 || got == total) && std::fs::read(&path).map_or(false, |b| b.starts_with(b"MZ"));
        if !ok {
            let _ = std::fs::remove_file(&path);
            return fail(&st, &ctx, "HTTP damaged".into());
        }
        set(&st, &ctx, State::Ready { version, path });
    });
}

/// Swap the new .exe in and restart. Only returns if something went wrong.
pub fn install(path: &PathBuf) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let old = exe.with_extension("old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::copy(path, &exe) {
        let _ = std::fs::rename(&old, &exe);
        return Err(e.to_string());
    }
    let _ = std::fs::remove_file(path);
    std::process::Command::new(&exe).arg("--updated").spawn().map_err(|e| e.to_string())?;
    std::process::exit(0);
}

/// Removes the previous version left behind by an update.
pub fn cleanup_old() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(exe.with_extension("old"));
    }
}

/// Quietly check shortly after start-up, then every few hours.
pub fn start_background_checks(st: Shared, ctx: egui::Context) {
    if from_store() {
        return;
    }
    std::thread::Builder::new()
        .name("updates".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            std::thread::sleep(Duration::from_secs(8));
            loop {
                check(st.clone(), ctx.clone());
                std::thread::sleep(Duration::from_secs(6 * 3600));
            }
        })
        .ok();
}
