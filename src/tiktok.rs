//! TikTok LIVE chat ("tt:name"), read-only.
//!
//! TikTok only hands live chat to its own web page: every chat request has to carry a signature
//! that the page's code makes. So while a channel is live, Sniddl opens that page in a hidden
//! WebView2 window (Microsoft Edge's engine, part of Windows) and reads each new message as the
//! page shows it. Video, sound and pictures are switched off in that page, and it's closed as soon
//! as the stream ends or the tab is closed.
//!
//! Whether someone is live, their viewer count and title come from TikTok's public room lookup,
//! which needs no signature, so offline channels cost nothing but a check every two minutes.
//!
//! Like YouTube and Kick, this is TikTok's own website, not an official API, so it can change
//! without notice. Everything fails softly: a note in the chat, then another try later.
use crate::model::{ChatIn, Emote, LiveInfo, Seg, Shared};
use crate::util::{self, Badge};
use serde_json::Value;
use std::cell::Cell;
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Where to get WebView2 if a PC doesn't have it (Windows 11 always does; most Windows 10 PCs do).
const RUNTIME_URL: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

/// Starts reading a TikTok channel. Set the flag to stop it.
pub fn spawn(key: String, shared: Arc<Mutex<Shared>>, ctx: egui::Context) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let s = stop.clone();
    let _ = std::thread::Builder::new().name(format!("chat-{key}")).spawn(move || watch(key, shared, ctx, s));
    stop
}

fn agent() -> &'static ureq::Agent {
    static A: OnceLock<ureq::Agent> = OnceLock::new();
    A.get_or_init(|| {
        let mut b = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout_read(Duration::from_secs(20)).user_agent(UA);
        if let Ok(tls) = native_tls::TlsConnector::new() {
            b = b.tls_connector(Arc::new(tls));
        }
        b.build()
    })
}

enum Room {
    NoSuchUser,
    Info(LiveInfo),
}

/// Whether someone is live, from the same lookup tiktok.com uses for its LIVE badges.
fn room(user: &str) -> Result<Room, String> {
    let url = format!("https://www.tiktok.com/api-live/user/room/?aid=1988&sourceType=54&uniqueId={user}");
    let v: Value = agent()
        .get(&url)
        .set("Accept", "application/json")
        .set("Referer", "https://www.tiktok.com/")
        .call()
        .map_err(crate::net::err)?
        .into_json()
        .map_err(|e| e.to_string())?;
    match v["statusCode"].as_i64() {
        Some(0) => {}
        Some(19881007) => return Ok(Room::NoSuchUser),
        _ => return Err(v["message"].as_str().filter(|m| !m.is_empty()).unwrap_or("unexpected answer").to_string()),
    }
    let d = &v["data"];
    // 2 means live; 4 is offline
    let live = d["liveRoom"]["status"].as_i64().or_else(|| d["user"]["status"].as_i64()) == Some(2);
    if !live {
        return Ok(Room::Info(LiveInfo::default()));
    }
    let r = &d["liveRoom"];
    Ok(Room::Info(LiveInfo {
        live: true,
        viewers: r["liveRoomStats"]["userCount"].as_u64(),
        title: r["title"].as_str().unwrap_or("").trim().to_string(),
        since: r["startTime"].as_i64().filter(|t| *t > 0),
    }))
}

/// Checks the channel every minute or two, and keeps the hidden chat page open while it's live.
fn watch(key: String, shared: Arc<Mutex<Shared>>, ctx: egui::Context, stop: Arc<AtomicBool>) {
    let user = key.trim_start_matches("tt:").to_string();
    let say = |text: String| {
        shared.lock().unwrap().add_sys_key(&key, text);
        ctx.request_repaint();
    };
    let mut last_note = String::new();
    let mut note_once = |t: String| {
        if t != last_note {
            say(t.clone());
            last_note = t;
        }
    };
    let wait = |d: Duration| {
        let until = Instant::now() + d;
        while Instant::now() < until {
            if stop.load(Ordering::Relaxed) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        stop.load(Ordering::Relaxed)
    };
    // the page reader running now, if any: (its stop flag, set when it has finished)
    let mut page: Option<(Arc<AtomicBool>, Arc<AtomicBool>)> = None;
    let mut page_fails = 0u32;
    let mut next_page = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        let delay = match room(&user) {
            Ok(Room::NoSuchUser) => {
                say(format!("🤔 Can't find a TikTok account called “{user}”. Double-check the spelling."));
                shared.lock().unwrap().set_joined(&key, true);
                break;
            }
            Err(e) => {
                note_once(format!("Couldn't reach TikTok ({e}). Trying again in 30 seconds…"));
                Duration::from_secs(30)
            }
            Ok(Room::Info(info)) => {
                let live = info.live;
                {
                    let mut sh = shared.lock().unwrap();
                    sh.set_live(&key, info);
                    if !live {
                        sh.set_joined(&key, true);
                    }
                }
                ctx.request_repaint();
                if live {
                    if page.as_ref().map_or(false, |(_, done)| done.load(Ordering::Relaxed)) {
                        page = None;
                        page_fails += 1;
                        // an hour-long stream can outlast a page now and then; a page that keeps failing waits longer
                        next_page = Instant::now() + Duration::from_secs(if page_fails > 3 { 300 } else { 20 });
                    }
                    if page.is_none() && Instant::now() >= next_page {
                        let (s, d) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
                        let (k, sh, c, u, s2, d2) = (key.clone(), shared.clone(), ctx.clone(), user.clone(), s.clone(), d.clone());
                        let ok = std::thread::Builder::new().name(format!("page-{key}")).spawn(move || read_page(&u, &k, &sh, &c, &s2, &d2)).is_ok();
                        if ok {
                            page = Some((s, d));
                        }
                    }
                    Duration::from_secs(if page.is_some() { 60 } else { 20 })
                } else {
                    if let Some((s, _)) = page.take() {
                        s.store(true, Ordering::Relaxed);
                        note_once(format!("{user}'s TikTok LIVE ended. Sniddl checks again every 2 minutes."));
                    } else {
                        note_once(format!("{user} isn't live on TikTok right now. Sniddl checks again every 2 minutes."));
                    }
                    page_fails = 0;
                    Duration::from_secs(120)
                }
            }
        };
        if wait(delay) {
            break;
        }
    }
    if let Some((s, _)) = page {
        s.store(true, Ordering::Relaxed);
    }
}

// ---------------- the hidden page ----------------

/// Runs in the hidden page. Watches for chat lines as TikTok adds them and passes each one on.
const PAGE_SCRIPT: &str = r#"
(() => {
  if (window.top !== window) return;
  const post = o => { try { window.chrome.webview.postMessage(JSON.stringify(o)); } catch (e) {} };
  const seen = new WeakSet();
  // the message text: plain text, and emotes (pictures) by their address
  const parts = (node, out) => {
    for (const c of node.childNodes) {
      if (c.nodeType === 3) { if (c.nodeValue) out.push([0, c.nodeValue]); }
      else if (c.nodeType === 1) {
        if (c.tagName === 'IMG') { if (c.src) out.push([1, c.src, c.alt || '']); }
        else if (c.tagName !== 'svg' && c.tagName !== 'SVG') parts(c, out);
      }
    }
    return out;
  };
  const read = el => {
    const name = el.querySelector('[data-e2e="message-owner-name"]');
    if (!name) return;
    // badges (like a top gifter's "No. 2") sit right beside the name
    const badges = [];
    for (const b of name.parentElement ? name.parentElement.children : []) {
      if (b !== name) { const t = (b.textContent || '').trim(), i = b.querySelector('img'); if (t) badges.push([t, i ? i.src : '']); }
    }
    // the text is in the next block down: the first block (not a badge) after the one holding the name
    let box = name, body = null;
    while (box && box !== el) {
      const next = box.nextElementSibling;
      if (next && next.tagName === 'DIV' && !next.matches('[data-e2e="more-action-button"]')) { body = next; break; }
      box = box.parentElement;
    }
    if (!body) return;
    const p = parts(body, []);
    if (!p.length) return;
    post({ t: 'chat', n: (name.getAttribute('title') || name.textContent || '').trim(), p, b: badges });
  };
  const look = n => {
    if (n.nodeType !== 1) return;
    const found = n.matches('[data-e2e="chat-message"]') ? [n] : n.querySelectorAll('[data-e2e="chat-message"]');
    for (const el of found) if (!seen.has(el)) { seen.add(el); read(el); }
  };
  new MutationObserver(ms => { for (const m of ms) for (const n of m.addedNodes) look(n); })
    .observe(document, { childList: true, subtree: true });
  let ready = false, tick = 0;
  setInterval(() => {
    for (const v of document.querySelectorAll('video')) { if (!v.paused) v.pause(); v.muted = true; }
    if (!ready && document.querySelector('[data-e2e="live-chat-container"]')) { ready = true; post({ t: 'ready' }); }
    if (++tick % 5 === 0 && /LIVE has ended/i.test(document.body ? document.body.innerText : '')) post({ t: 'ended' });
  }, 1000);
})();
"#;


/// A badge beside a name: its text and its little picture's address. TikTok shows a viewer's
/// level as a number ("7") and the stream's top gifters as "No. 1", "No. 2"…
fn tiktok_badge(b: &Value) -> Option<Badge> {
    let text = b[0].as_str()?.trim();
    let pic = b[1].as_str().unwrap_or("");
    let num = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    if let Some(n) = text.strip_prefix("No.").map(str::trim).filter(|n| num(n)) {
        return Some(Badge { glyph: "🏆", color: [0xfe, 0x2c, 0x55], title: format!("Top gifter No. {n}") });
    }
    if pic.contains("grade_badge") || num(text) {
        return Some(Badge { glyph: "Lv", color: [0x5f, 0x90, 0xef], title: format!("Viewer level {text}") });
    }
    (!text.is_empty()).then(|| Badge { glyph: "★", color: [0x25, 0xf4, 0xee], title: text.to_string() })
}

/// One chat line from the page: the name, then text pieces [0, "text"] and emotes [1, "url", "alt"].
fn chat_line(sh: &Shared, key: &str, v: &Value) -> Option<ChatIn> {
    let display = v["n"].as_str()?.trim().to_string();
    if display.is_empty() {
        return None;
    }
    let mut text = String::new();
    let mut body = Vec::new();
    for p in v["p"].as_array()? {
        match p[0].as_i64() {
            Some(0) => {
                let t = p[1].as_str().unwrap_or("");
                text.push_str(t);
                body.extend(sh.text_segs(key, t));
            }
            Some(1) => {
                let Some(url) = p[1].as_str().filter(|u| u.starts_with("https://")) else { continue };
                let name = p[2].as_str().filter(|a| !a.trim().is_empty()).unwrap_or("emote").to_string();
                text.push_str(&format!("[{name}]"));
                let url: Arc<str> = url.into();
                body.push(Seg::Emote(Emote { name, url: url.clone(), big: url, source: "TikTok" }));
            }
            _ => {}
        }
    }
    if text.trim().is_empty() {
        return None;
    }
    // TikTok's page shows display names only; they double as the name Sniddl highlights and hides by
    let login = display.to_lowercase();
    let badges = v["b"].as_array().map(Vec::as_slice).unwrap_or(&[]).iter().filter_map(tiktok_badge).collect();
    Some(ChatIn {
        color: util::hash_color(&login),
        login,
        display,
        badges,
        time: util::fmt_time(None),
        text,
        body,
        msg_id: None,
        action: false,
        quiet: false,
    })
}

type Ptr = *mut c_void;
/// CreateCoreWebView2EnvironmentWithOptions(browserFolder, userDataFolder, options, handler)
type CreateEnv = unsafe extern "system" fn(*const u16, *const u16, Ptr, Ptr) -> i32;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn local_dir() -> std::path::PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("Sniddl")
}

/// Microsoft's small WebView2 loader, kept inside the exe so Sniddl stays one file.
/// It's written next to Sniddl's other files the first time a TikTok chat opens.
fn loader() -> Result<CreateEnv, String> {
    static L: OnceLock<Result<usize, String>> = OnceLock::new();
    let r = L.get_or_init(|| {
        const DLL: &[u8] = include_bytes!("../assets/WebView2Loader.dll");
        let dir = local_dir();
        let path = dir.join("WebView2Loader.dll");
        if std::fs::metadata(&path).map_or(true, |m| m.len() != DLL.len() as u64) {
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let tmp = dir.join(format!("WebView2Loader.{}.tmp", std::process::id()));
            std::fs::write(&tmp, DLL).map_err(|e| e.to_string())?;
            if std::fs::rename(&tmp, &path).is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }
        let p = wide(&path.to_string_lossy());
        unsafe {
            let lib = LoadLibraryW(p.as_ptr());
            if lib.is_null() {
                return Err("couldn't load the WebView2 loader".into());
            }
            match GetProcAddress(lib, c"CreateCoreWebView2EnvironmentWithOptions".as_ptr().cast()) {
                Some(f) => Ok(f as usize),
                None => Err("the WebView2 loader is missing a function".into()),
            }
        }
    });
    match r {
        Ok(f) => Ok(unsafe { std::mem::transmute::<usize, CreateEnv>(*f) }),
        Err(e) => Err(e.clone()),
    }
}

// ---- WebView2, called directly. Its objects are COM objects: a pointer to a table of functions.
// Slots 0–2 are IUnknown's (QueryInterface, AddRef, Release); the rest follow WebView2.idl's order.

/// Calls function `slot` of a COM object's table.
macro_rules! call {
    ($obj:expr, $slot:expr, fn($($t:ty),*) $(, $a:expr)*) => {{
        let o: Ptr = $obj;
        let table = *(o as *const *const usize);
        let f: unsafe extern "system" fn(Ptr $(, $t)*) -> i32 = std::mem::transmute(*table.add($slot));
        f(o $(, $a)*)
    }};
}

unsafe fn add_ref(o: Ptr) {
    if !o.is_null() {
        call!(o, 1, fn());
    }
}

unsafe fn release(o: Ptr) {
    if !o.is_null() {
        call!(o, 2, fn());
    }
}

// slots used below
const ENV_CREATE_CONTROLLER: usize = 3;
const ENV_CREATE_RESPONSE: usize = 4;
const CTRL_SET_VISIBLE: usize = 4;
const CTRL_SET_BOUNDS: usize = 6;
const CTRL_CLOSE: usize = 24;
const CTRL_WEBVIEW: usize = 25;
const WV_SETTINGS: usize = 3;
const WV_NAVIGATE: usize = 5;
const WV_ADD_PROCESS_FAILED: usize = 25;
const WV_ADD_SCRIPT: usize = 27;
const WV_ADD_MESSAGE: usize = 34;
const WV_ADD_RESOURCE: usize = 55;
const WV_ADD_RESOURCE_FILTER: usize = 57;
const SET_SCRIPT_DIALOGS: usize = 8;
const SET_STATUS_BAR: usize = 10;
const SET_DEVTOOLS: usize = 12;
const SET_CONTEXT_MENUS: usize = 14;
const MSG_AS_STRING: usize = 5;
const RESOURCE_SET_RESPONSE: usize = 5;
const CONTEXT_ALL: i32 = 0;
const CONTEXT_MEDIA: i32 = 4;

/// The callbacks WebView2 calls us back on. Every one has the same shape: Invoke(this, a, b).
#[repr(C)]
struct Handler {
    table: *const HandlerTable,
    refs: AtomicU32,
    f: Box<dyn FnMut(usize, usize) -> i32>,
}

#[repr(C)]
struct HandlerTable {
    query: unsafe extern "system" fn(*mut Handler, *const GUID, *mut Ptr) -> i32,
    add_ref: unsafe extern "system" fn(*mut Handler) -> u32,
    release: unsafe extern "system" fn(*mut Handler) -> u32,
    invoke: unsafe extern "system" fn(*mut Handler, usize, usize) -> i32,
}

static HANDLER_TABLE: HandlerTable = HandlerTable { query: h_query, add_ref: h_add_ref, release: h_release, invoke: h_invoke };

unsafe extern "system" fn h_query(this: *mut Handler, iid: *const GUID, out: *mut Ptr) -> i32 {
    // Say no to the threading-related interfaces (IMarshal, IAgileObject, INoMarshal): these callbacks
    // stay on this thread. Anything else is the callback interface WebView2 asked for, or IUnknown.
    const E_NOINTERFACE: i32 = 0x80004002u32 as i32;
    let d1 = if iid.is_null() { 0 } else { (*iid).data1 };
    if out.is_null() || matches!(d1, 0x0000_0003 | 0x94ea_2b94 | 0xecc8_691b) {
        if !out.is_null() {
            *out = std::ptr::null_mut();
        }
        return E_NOINTERFACE;
    }
    *out = this.cast();
    h_add_ref(this);
    0
}

unsafe extern "system" fn h_add_ref(this: *mut Handler) -> u32 {
    (*this).refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn h_release(this: *mut Handler) -> u32 {
    let n = (*this).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 {
        drop(Box::from_raw(this));
    }
    n
}

unsafe extern "system" fn h_invoke(this: *mut Handler, a: usize, b: usize) -> i32 {
    ((*this).f)(a, b)
}

/// A new callback object holding `f`. The caller releases it once it has handed it over.
fn handler(f: impl FnMut(usize, usize) -> i32 + 'static) -> Ptr {
    Box::into_raw(Box::new(Handler { table: &HANDLER_TABLE, refs: AtomicU32::new(1), f: Box::new(f) })).cast()
}

/// Handles this thread's window messages (WebView2 delivers its callbacks through them)
/// until `done` says so or `limit` runs out. Returns whether `done` said so.
unsafe fn pump_until(done: impl Fn() -> bool, limit: Duration) -> bool {
    let until = Instant::now() + limit;
    let mut msg: wm::MSG = std::mem::zeroed();
    loop {
        while wm::PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, wm::PM_REMOVE) != 0 {
            wm::TranslateMessage(&msg);
            wm::DispatchMessageW(&msg);
        }
        if done() {
            return true;
        }
        let now = Instant::now();
        if now >= until {
            return false;
        }
        let ms = (until - now).as_millis().min(250) as u32;
        wm::MsgWaitForMultipleObjects(0, std::ptr::null(), 0, ms, wm::QS_ALLINPUT);
    }
}

/// Opens the live page hidden and reads chat until `stop` is set or the page gives up.
/// Sets `done` when it returns.
fn read_page(user: &str, key: &str, shared: &Arc<Mutex<Shared>>, ctx: &egui::Context, stop: &Arc<AtomicBool>, done: &Arc<AtomicBool>) {
    unsafe {
        CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let hwnd = hidden_window();
        let r = if hwnd.is_null() { Err("Couldn't start TikTok chat (no window).".to_string()) } else { page_in(hwnd, user, key, shared, ctx, stop) };
        if !hwnd.is_null() {
            wm::DestroyWindow(hwnd);
        }
        if let Err(e) = r {
            shared.lock().unwrap().add_sys_key(key, e);
            ctx.request_repaint();
        }
        CoUninitialize();
    }
    done.store(true, Ordering::Relaxed);
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    wm::DefWindowProcW(h, m, w, l)
}

/// A window that's never shown; the chat page only needs somewhere to live.
unsafe fn hidden_window() -> HWND {
    static CLASS: OnceLock<()> = OnceLock::new();
    let inst = GetModuleHandleW(std::ptr::null());
    let name = wide("SniddlTikTokChat");
    CLASS.get_or_init(|| {
        let wc = wm::WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: inst, lpszClassName: name.as_ptr(), ..std::mem::zeroed() };
        wm::RegisterClassW(&wc);
    });
    let style_ex = wm::WS_EX_TOOLWINDOW | wm::WS_EX_NOACTIVATE;
    wm::CreateWindowExW(style_ex, name.as_ptr(), name.as_ptr(), wm::WS_POPUP, -32000, -32000, 420, 900, std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null())
}

/// Extra switches for the hidden browser: no sound, and full speed although it's never on screen.
const BROWSER_ARGS: &str = "--mute-audio --autoplay-policy=document-user-activation-required \
    --disable-backgrounding-occluded-windows --disable-renderer-backgrounding --disable-background-timer-throttling \
    --blink-settings=imagesEnabled=false     --disable-gpu --disable-gpu-compositing --in-process-gpu     --renderer-process-limit=1 --disable-site-isolation-trials --disable-features=site-per-process,IsolateOrigins     --js-flags=--lite-mode";

unsafe fn page_in(hwnd: HWND, user: &str, key: &str, shared: &Arc<Mutex<Shared>>, ctx: &egui::Context, stop: &Arc<AtomicBool>) -> Result<(), String> {
    let fail = |what: &str| format!("Couldn't open TikTok chat ({what}). Trying again in a bit…");
    let create = loader().map_err(|e| format!("Couldn't start TikTok chat ({e})."))?;

    // ---- the browser engine, with its own folder so it never touches Edge's
    // (no pictures: emote addresses still come through, but nothing is downloaded)
    std::env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", BROWSER_ARGS);
    let data = wide(&local_dir().join("WebView2").to_string_lossy());
    let got: Rc<Cell<Option<(i32, Ptr)>>> = Rc::new(Cell::new(None));
    let g = got.clone();
    let h = handler(move |hr, env| {
        add_ref(env as Ptr);
        g.set(Some((hr as i32, env as Ptr)));
        0
    });
    let hr = create(std::ptr::null(), data.as_ptr(), std::ptr::null_mut(), h);
    release(h);
    // 0x80070002: no WebView2 runtime on this PC
    let missing = |hr: i32| hr as u32 == 0x8007_0002;
    if hr < 0 {
        return Err(if missing(hr) { no_runtime() } else { fail(&format!("browser, {:#x}", hr as u32)) });
    }
    if !pump_until(|| got.get().is_some(), Duration::from_secs(30)) {
        return Err(fail("browser didn't start"));
    }
    let (hr, env) = got.get().unwrap();
    if hr < 0 || env.is_null() {
        release(env);
        return Err(if missing(hr) { no_runtime() } else { fail(&format!("browser, {:#x}", hr as u32)) });
    }
    let r = with_env(env, hwnd, user, key, shared, ctx, stop);
    release(env);
    r
}

fn no_runtime() -> String {
    format!("TikTok chat needs Microsoft's WebView2 Runtime, which this PC doesn't have yet. It's free from Microsoft: {RUNTIME_URL}")
}

unsafe fn with_env(env: Ptr, hwnd: HWND, user: &str, key: &str, shared: &Arc<Mutex<Shared>>, ctx: &egui::Context, stop: &Arc<AtomicBool>) -> Result<(), String> {
    let fail = |what: &str| format!("Couldn't open TikTok chat ({what}). Trying again in a bit…");
    let got: Rc<Cell<Option<(i32, Ptr)>>> = Rc::new(Cell::new(None));
    let g = got.clone();
    let h = handler(move |hr, c| {
        add_ref(c as Ptr);
        g.set(Some((hr as i32, c as Ptr)));
        0
    });
    let hr = call!(env, ENV_CREATE_CONTROLLER, fn(HWND, Ptr), hwnd, h);
    release(h);
    if hr < 0 || !pump_until(|| got.get().is_some(), Duration::from_secs(30)) {
        return Err(fail("page didn't open"));
    }
    let (hr, ctrl) = got.get().unwrap();
    if hr < 0 || ctrl.is_null() {
        release(ctrl);
        return Err(fail(&format!("page, {:#x}", hr as u32)));
    }
    call!(ctrl, CTRL_SET_BOUNDS, fn(RECT), RECT { left: 0, top: 0, right: 420, bottom: 900 });
    call!(ctrl, CTRL_SET_VISIBLE, fn(i32), 1);
    let mut web: Ptr = std::ptr::null_mut();
    call!(ctrl, CTRL_WEBVIEW, fn(*mut Ptr), &mut web);
    let r = if web.is_null() { Err(fail("page")) } else { read_chat(env, web, user, key, shared, ctx, stop) };
    call!(ctrl, CTRL_CLOSE, fn());
    release(web);
    release(ctrl);
    // let WebView2 finish closing before the window goes away
    pump_until(|| false, Duration::from_millis(300));
    r
}

unsafe fn read_chat(env: Ptr, web: Ptr, user: &str, key: &str, shared: &Arc<Mutex<Shared>>, ctx: &egui::Context, stop: &Arc<AtomicBool>) -> Result<(), String> {
    let mut settings: Ptr = std::ptr::null_mut();
    call!(web, WV_SETTINGS, fn(*mut Ptr), &mut settings);
    if !settings.is_null() {
        for slot in [SET_SCRIPT_DIALOGS, SET_STATUS_BAR, SET_DEVTOOLS, SET_CONTEXT_MENUS] {
            call!(settings, slot, fn(i32), 0);
        }
        release(settings);
    }

    // skip the video stream: it's the one big download on the page, and nobody sees it
    let mut token = 0i64;
    for f in ["*://pull-*", "*.flv*", "*.m3u8*"] {
        call!(web, WV_ADD_RESOURCE_FILTER, fn(*const u16, i32), wide(f).as_ptr(), CONTEXT_ALL);
    }
    call!(web, WV_ADD_RESOURCE_FILTER, fn(*const u16, i32), wide("*").as_ptr(), CONTEXT_MEDIA);
    let (blocked, nothing) = (wide("Blocked"), wide(""));
    let h = handler(move |_sender, args| {
        let mut resp: Ptr = std::ptr::null_mut();
        let ok = call!(env, ENV_CREATE_RESPONSE, fn(Ptr, i32, *const u16, *const u16, *mut Ptr), std::ptr::null_mut(), 403, blocked.as_ptr(), nothing.as_ptr(), &mut resp);
        if ok >= 0 && !resp.is_null() {
            call!(args as Ptr, RESOURCE_SET_RESPONSE, fn(Ptr), resp);
            release(resp);
        }
        0
    });
    call!(web, WV_ADD_RESOURCE, fn(Ptr, *mut i64), h, &mut token);
    release(h);

    let h = handler(|_, _| 0);
    call!(web, WV_ADD_SCRIPT, fn(*const u16, Ptr), wide(PAGE_SCRIPT).as_ptr(), h);
    release(h);

    // ---- chat lines from the page
    let ready_at: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));
    let finished = Rc::new(Cell::new(false));
    {
        let (shared, ctx, key, user) = (shared.clone(), ctx.clone(), key.to_string(), user.to_string());
        let (ready_at, finished) = (ready_at.clone(), finished.clone());
        let h = handler(move |_sender, args| {
            let mut p: *mut u16 = std::ptr::null_mut();
            if call!(args as Ptr, MSG_AS_STRING, fn(*mut *mut u16), &mut p) < 0 || p.is_null() {
                return 0;
            }
            let len = (0..).take_while(|&i| *p.add(i) != 0).count();
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            CoTaskMemFree(p as *const c_void);
            let Ok(v) = serde_json::from_str::<Value>(&s) else { return 0 };
            match v["t"].as_str() {
                Some("chat") => {
                    let mut sh = shared.lock().unwrap();
                    if let Some(mut c) = chat_line(&sh, &key, &v) {
                        // the page shows recent messages on opening: those don't play sounds
                        c.quiet = ready_at.get().map_or(true, |t| t.elapsed() < Duration::from_secs(4));
                        sh.add_chat(&key, c);
                        drop(sh);
                        ctx.request_repaint_after(Duration::from_millis(40));
                    }
                }
                Some("ready") if ready_at.get().is_none() => {
                    ready_at.set(Some(Instant::now()));
                    let mut sh = shared.lock().unwrap();
                    sh.set_joined(&key, true);
                    sh.add_sys_key(&key, format!("Connected to {user}'s TikTok LIVE chat."));
                    drop(sh);
                    ctx.request_repaint();
                }
                Some("ended") => finished.set(true),
                _ => {}
            }
            0
        });
        call!(web, WV_ADD_MESSAGE, fn(Ptr, *mut i64), h, &mut token);
        release(h);
    }
    {
        let finished = finished.clone();
        let h = handler(move |_, _| {
            finished.set(true);
            0
        });
        call!(web, WV_ADD_PROCESS_FAILED, fn(Ptr, *mut i64), h, &mut token);
        release(h);
    }

    let url = wide(&format!("https://www.tiktok.com/@{user}/live"));
    if call!(web, WV_NAVIGATE, fn(*const u16), url.as_ptr()) < 0 {
        return Err("Couldn't open TikTok chat (page). Trying again in a bit…".into());
    }

    // ---- read until we're told to stop, the stream ends, or the chat never shows up
    let shown = pump_until(|| stop.load(Ordering::Relaxed) || finished.get() || ready_at.get().is_some(), Duration::from_secs(45));
    if !shown {
        return Err("TikTok's page didn't show the chat. Trying again in a bit…".into());
    }
    while !stop.load(Ordering::Relaxed) && !finished.get() {
        pump_until(|| stop.load(Ordering::Relaxed) || finished.get(), Duration::from_secs(3600));
    }
    Ok(())
}
