//! Pressing keys for Chaos Keys: which window is in front, the presses waiting their turn, and
//! the thread that presses them. Keys are always let go: when the game leaves the front, when
//! Chaos Keys is paused or turned off, and when Sniddl closes.
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Presses waiting their turn. With this many, new ones are turned down (and chat says so).
pub const MAX_QUEUE: usize = 20;
/// Pause between two presses.
const GAP: Duration = Duration::from_millis(300);
/// How long a press waits for its game to come to the front.
const MAX_BLOCKED: Duration = Duration::from_secs(5 * 60);
/// How often a held key checks that it should still be held.
const TICK: Duration = Duration::from_millis(15);
/// How long a click or tap stays down.
const CLICK: Duration = Duration::from_millis(50);

// ---------- which window is in front ----------

/// A window: its title and its program's file name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Win {
    pub title: String,
    pub exe: String,
}

/// Programs that show a game's name in their title without being the game.
const NOT_GAMES: [&str; 11] =
    ["chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "opera.exe", "vivaldi.exe", "arc.exe", "discord.exe", "obs64.exe", "explorer.exe", "steamwebhelper.exe"];

/// Which windows a game's keys may be pressed in: its program, or else part of its title.
/// With neither, any window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Guard {
    exe: String,
    title: String,
}

impl Guard {
    pub fn new(exe: &str, title: &str) -> Self {
        Self { exe: exe.trim().to_lowercase(), title: title.trim().to_lowercase() }
    }
    pub fn any(&self) -> bool {
        self.exe.is_empty() && self.title.is_empty()
    }
    pub fn allows(&self, w: &Win) -> bool {
        if !self.exe.is_empty() {
            return w.exe.eq_ignore_ascii_case(&self.exe);
        }
        self.title.is_empty() || (w.title.to_lowercase().contains(&self.title) && !NOT_GAMES.iter().any(|n| w.exe.eq_ignore_ascii_case(n)))
    }
}

/// The window in front. Empty for Sniddl's own: asking for its title would wait for the
/// interface thread, which may itself be waiting for whoever is asking.
pub fn front() -> Win {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    unsafe { window(GetForegroundWindow()) }.unwrap_or_default()
}

unsafe fn window(h: windows_sys::Win32::Foundation::HWND) -> Option<Win> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowTextW, GetWindowThreadProcessId};
    if h.is_null() {
        return None;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, &mut pid);
    if pid == 0 || pid == GetCurrentProcessId() {
        return None;
    }
    let mut buf = [0u16; 512];
    let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
    let title = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
    let mut exe = String::new();
    let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if !p.is_null() {
        let mut len = buf.len() as u32;
        if QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut len) != 0 {
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            exe = path.rsplit('\\').next().unwrap_or("").to_string();
        }
        CloseHandle(p);
    }
    Some(Win { title, exe })
}

/// The windows open right now, for picking a game from.
pub fn open_windows() -> Vec<Win> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, IsWindowVisible};
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        if IsWindowVisible(h) != 0 {
            if let Some(w) = window(h) {
                let hidden = ["applicationframehost.exe", "textinputhost.exe", "systemsettings.exe"];
                if !w.title.trim().is_empty() && !NOT_GAMES.iter().chain(&hidden).any(|n| w.exe.eq_ignore_ascii_case(n)) {
                    (*(out as *mut Vec<Win>)).push(w);
                }
            }
        }
        1
    }
    let mut out: Vec<Win> = Vec::new();
    unsafe { EnumWindows(Some(each), &mut out as *mut Vec<Win> as LPARAM) };
    out.sort_by_key(|w| w.title.to_lowercase());
    out.dedup();
    out
}

// ---------- presses waiting their turn ----------

#[derive(Clone)]
pub struct Press {
    /// (game, rule)
    pub rule: (u32, u32),
    pub keys: Vec<u16>,
    /// Some: one after another, with this wait in between. None: all together.
    pub gap: Option<Duration>,
    pub hold: Duration,
    /// The last key is pressed again and again for `hold` instead of held.
    pub again: bool,
    pub cooldown: Duration,
    pub guard: Guard,
    /// The keys and the game, for showing: "C + Left click", "Valorant"
    pub label: String,
    pub game: String,
    pub due: Instant,
    /// The channel to tell and what happened there. None for the Test button.
    pub report: Option<(String, String)>,
    /// What the on-stream alert says: the rule ("Drop weapon") and why ("Joey tipped $5")
    pub alert: (String, String),
    /// When it could have run but its game wasn't in front.
    pub blocked: Option<Instant>,
}

#[derive(Default)]
pub struct Queue {
    pub jobs: Vec<Press>,
    /// When each rule last pressed its keys
    last: HashMap<(u32, u32), Instant>,
}

pub enum Step {
    Press(Press),
    /// Waited too long for its game
    GiveUp(Press),
    Wait,
}

impl Queue {
    /// Takes the next press that can run now. One that has to wait doesn't hold up the others.
    pub fn next(&mut self, now: Instant, front: &Win) -> Step {
        for i in 0..self.jobs.len() {
            let j = &mut self.jobs[i];
            let cooling = j.report.is_some() && self.last.get(&j.rule).is_some_and(|t| now < *t + j.cooldown);
            if now < j.due || cooling {
                continue;
            }
            if j.guard.allows(front) {
                let j = self.jobs.remove(i);
                if j.report.is_some() {
                    self.last.insert(j.rule, now);
                }
                return Step::Press(j);
            }
            // a test is for right now
            let patience = if j.report.is_some() { MAX_BLOCKED } else { Duration::ZERO };
            if now >= *j.blocked.get_or_insert(now) + patience {
                return Step::GiveUp(self.jobs.remove(i));
            }
        }
        Step::Wait
    }

    /// When this rule is done cooling down, if it isn't yet.
    pub fn cooling(&self, rule: (u32, u32), cooldown: Duration, now: Instant) -> Option<Instant> {
        self.last.get(&rule).map(|t| *t + cooldown).filter(|end| *end > now)
    }

    /// Roughly how long until a new press of this rule would run.
    pub fn wait_for(&self, rule: (u32, u32), cooldown: Duration, now: Instant) -> Duration {
        let ahead = self.jobs.iter().filter(|j| j.rule == rule && j.report.is_some()).count() as u32;
        let left = self.last.get(&rule).map_or(Duration::ZERO, |t| (*t + cooldown).saturating_duration_since(now));
        left + cooldown * ahead
    }
}

/// Shared by the chat readers (which queue presses), the interface and the pressing thread.
#[derive(Default)]
pub struct Ctl {
    pub queue: Mutex<Queue>,
    wake: Condvar,
    paused: AtomicBool,
    /// A press is running
    pressing: AtomicBool,
    /// Goes up to stop the press that's running
    stop: AtomicUsize,
    /// The key that pauses and resumes; 0 while Chaos Keys is off
    pub pause_key: AtomicU32,
    /// The last thing that happened, for the panel
    pub status: Mutex<String>,
    /// Lines for chat: (channel, text)
    pub reports: Mutex<Vec<(String, String)>>,
    pub ctx: OnceLock<egui::Context>,
    /// On-stream alerts, shown as a press starts
    pub alerts: Arc<crate::alert::Alerts>,
    /// The game last seen in front (its id), so tabbing out for a moment doesn't change the rules
    pub playing: AtomicU32,
}

impl Ctl {
    pub fn paused(&self) -> bool {
        self.paused.load(SeqCst)
    }

    /// Stops pressing at once and lets go of every key. Presses that are waiting stay for later.
    pub fn pause(&self, on: bool) {
        let mut q = self.queue.lock().unwrap();
        self.paused.store(on, SeqCst);
        if on {
            self.stop.fetch_add(1, SeqCst);
        }
        if on {
            q.jobs.retain(|j| j.report.is_some()); // a test isn't kept for later
        }
        for j in &mut q.jobs {
            j.blocked = None;
        }
        self.wake.notify_all();
        drop(q);
        self.say(if on { "Paused." } else { "Running again." }.into());
    }

    /// Drops the presses `keep` says no to.
    pub fn retain(&self, keep: impl Fn(&Press) -> bool) {
        self.queue.lock().unwrap().jobs.retain(|j| keep(j));
    }

    /// Lets go of whatever is being held right now.
    pub fn stop_now(&self) {
        self.stop.fetch_add(1, SeqCst);
    }

    /// Before Sniddl closes: stop, and wait a moment for the keys to come up.
    pub fn shut_down(&self) {
        self.pause(true);
        let start = Instant::now();
        while self.pressing.load(SeqCst) && start.elapsed() < Duration::from_millis(500) {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn push(&self, p: Press) -> bool {
        let mut q = self.queue.lock().unwrap();
        if q.jobs.len() >= MAX_QUEUE {
            return false;
        }
        q.jobs.push(p);
        self.wake.notify_all();
        true
    }

    pub fn say(&self, text: String) {
        *self.status.lock().unwrap() = text;
        if let Some(c) = self.ctx.get() {
            c.request_repaint();
        }
    }

    fn report(&self, p: &Press, mark: &str, end: &str) {
        if let Some((channel, text)) = &p.report {
            self.reports.lock().unwrap().push((channel.clone(), format!("{mark} {text}{end}")));
        }
    }
}

/// The thread that presses keys, one press at a time.
pub fn spawn_presser(ctl: Arc<Ctl>) {
    let _ = std::thread::Builder::new().name("chaos".into()).stack_size(128 * 1024).spawn(move || loop {
        let front = front(); // before taking the lock
        let (step, turn) = {
            let mut q = ctl.queue.lock().unwrap();
            if ctl.paused() || q.jobs.is_empty() {
                drop(ctl.wake.wait_timeout(q, Duration::from_secs(5)).unwrap());
                continue;
            }
            let step = q.next(Instant::now(), &front);
            if matches!(step, Step::Wait) {
                drop(ctl.wake.wait_timeout(q, Duration::from_millis(100)).unwrap());
                continue;
            }
            ctl.pressing.store(matches!(step, Step::Press(_)), SeqCst);
            (step, ctl.stop.load(SeqCst))
        };
        match step {
            Step::Press(p) => {
                let go = || ctl.stop.load(SeqCst) == turn && (p.guard.any() || p.guard.allows(&self::front()));
                let ok = press(&p.keys, p.hold, p.gap, p.again, &go, &|| ctl.alerts.show(&p.alert.0, &p.alert.1));
                ctl.pressing.store(false, SeqCst);
                if ok {
                    ctl.report(&p, "🎲", "");
                    ctl.say(format!("Pressed {}.", p.label));
                } else {
                    ctl.report(&p, "⚠", ": Windows didn't let Sniddl press it");
                    ctl.say(format!("Windows didn't let Sniddl press {}.", p.label));
                }
                std::thread::sleep(GAP);
            }
            Step::GiveUp(p) => {
                ctl.report(&p, "⏭", &format!(" was skipped: {} wasn't in front", p.game));
                ctl.say(format!("Skipped {}: {} wasn't the window in front.", p.label, p.game));
            }
            Step::Wait => {}
        }
    });
}

/// Watches the pause key. It's read rather than registered, so it still works in the game too,
/// and while Shift or Ctrl is held.
pub fn spawn_pause_key(ctl: Arc<Ctl>) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    let _ = std::thread::Builder::new().name("chaos-pause".into()).stack_size(64 * 1024).spawn(move || {
        let (mut key, mut was) = (0, true);
        loop {
            let k = ctl.pause_key.load(SeqCst);
            if k == 0 {
                key = 0;
                std::thread::sleep(Duration::from_millis(300));
                continue;
            }
            let down = unsafe { GetAsyncKeyState(k as i32) } as u16 & 0x8000 != 0;
            if k != key {
                (key, was) = (k, true); // just picked, so probably still held
            }
            if down && !was {
                ctl.pause(!ctl.paused());
            }
            was = down;
            std::thread::sleep(Duration::from_millis(20));
        }
    });
}

// ---------- pressing ----------

/// The mouse buttons a rule can press instead of a key: (virtual-key code, name).
pub const MOUSE: [(u16, &str); 5] = [(0x01, "Left click"), (0x02, "Right click"), (0x04, "Middle click"), (0x05, "Mouse 4"), (0x06, "Mouse 5")];

/// Pushes one mouse button down, or lets it go, where the pointer is.
fn send_button(vk: u16, up: bool) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN,
        MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT,
    };
    // (button down, button up, which side button)
    let (down, release, data) = match vk {
        0x01 => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
        0x02 => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
        0x04 => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
        0x05 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 1),
        0x06 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 2),
        _ => return false,
    };
    let flags = if up { release } else { down };
    let input = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: data, dwFlags: flags, time: 0, dwExtraInfo: 0 } } };
    unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) == 1 }
}

/// Pushes one key down, or lets it go, by scan code, which is what games read.
fn send_key(vk: u16, up: bool) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MAPVK_VK_TO_VSC_EX,
    };
    #[cfg(test)]
    if tests::SENT.with_borrow_mut(|s| s.as_mut().map(|s| s.push((vk, up)))).is_some() {
        return true;
    }
    if MOUSE.iter().any(|(m, _)| *m == vk) {
        return send_button(vk, up);
    }
    let sc = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC_EX) };
    if sc == 0 {
        return false;
    }
    // Arrows, Insert/Delete, Home/End, Page Up/Down and the right-hand Ctrl and Alt share scan
    // codes with number-pad keys and are told apart by an "extended" flag.
    let ext = sc & 0xff00 != 0 || matches!(vk, 0x21..=0x28 | 0x2D | 0x2E | 0x5B | 0x5C | 0x5D | 0x6F | 0x90 | 0xA3 | 0xA5);
    let mut flags = KEYEVENTF_SCANCODE;
    if ext {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    let input = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: 0, wScan: (sc & 0xff) as u16, dwFlags: flags, time: 0, dwExtraInfo: 0 } } };
    unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) == 1 }
}

/// Waits, for as long as `go` allows. False when it was cut short.
fn nap(d: Duration, go: &dyn Fn() -> bool) -> bool {
    let end = Instant::now() + d;
    loop {
        if !go() {
            return false;
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        std::thread::sleep(left.min(TICK));
    }
}

/// Clicks a key again and again for this long, about as fast as a person does.
fn click_on(vk: u16, time: Duration, go: &dyn Fn() -> bool) -> bool {
    let end = Instant::now() + time;
    let mut ok = true;
    while ok && nap(CLICK * 2, go) && Instant::now() + CLICK <= end {
        ok &= send_key(vk, false);
        nap(CLICK, go);
        ok &= send_key(vk, true);
    }
    ok
}

/// Presses keys and mouse buttons. With a gap, one after another, each held and let go before
/// the next: E, wait, Left click. Without one, together: each goes down in order, they're held,
/// then let go in reverse, the way a person presses C + Left click.
/// With `again` the last key is clicked over and over for as long as it would be held.
/// Stops as soon as `go` says no, and always lets go of what it pressed.
fn press(keys: &[u16], hold: Duration, gap: Option<Duration>, again: bool, go: &dyn Fn() -> bool, started: &dyn Fn()) -> bool {
    let hold = hold.max(CLICK);
    let mut ok = !keys.is_empty();
    let last = keys.len().saturating_sub(1);
    if let Some(gap) = gap {
        for (i, vk) in keys.iter().enumerate() {
            if i > 0 && !nap(gap, go) {
                break;
            }
            ok &= send_key(*vk, false);
            if i == 0 && ok {
                started();
            }
            let on = nap(if again { CLICK } else { hold }, go);
            ok &= send_key(*vk, true);
            if again && i == last && on {
                ok &= click_on(*vk, hold.saturating_sub(CLICK), go);
            }
            if !on {
                break;
            }
        }
        return ok;
    }
    let mut down = 0;
    for vk in keys {
        ok &= send_key(*vk, false);
        down += 1;
        if down == 1 && ok {
            started();
        }
        if !nap(TICK, go) {
            break;
        }
    }
    if again && down == keys.len() && down > 0 {
        down = last;
        let on = nap(CLICK, go);
        ok &= send_key(keys[last], true);
        if on {
            ok &= click_on(keys[last], hold.saturating_sub(CLICK), go);
        }
    } else {
        nap(hold, go);
    }
    for vk in keys[..down].iter().rev() {
        ok &= send_key(*vk, true);
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// Set: keys this thread presses are written down here (key, let go) instead of sent.
        pub static SENT: std::cell::RefCell<Option<Vec<(u16, bool)>>> = const { std::cell::RefCell::new(None) };
    }

    #[test]
    fn keeps_clicking() {
        let run = |keys: &[u16], gap, again, go: &dyn Fn() -> bool| {
            SENT.set(Some(Vec::new()));
            assert!(press(keys, ms(1000), gap, again, go, &|| {}));
            SENT.take().unwrap()
        };
        let clicks = |s: &[(u16, bool)]| s.iter().filter(|x| **x == (1, false)).count();
        // every press is let go before the next one, and nothing stays down
        let clean = |s: &[(u16, bool)]| {
            let mut held = Vec::new();
            for (vk, up) in s {
                assert_eq!(held.contains(vk), *up, "{s:?}");
                if *up { held.retain(|k| k != vk) } else { held.push(*vk) }
            }
            assert!(held.is_empty(), "{s:?}");
        };
        let s = run(&[1], None, true, &ON);
        clean(&s);
        assert!((4..=7).contains(&clicks(&s)), "{s:?}");
        // held as before without it
        assert_eq!(run(&[1], None, false, &ON), [(1, false), (1, true)]);
        // E, then clicks
        let s = run(&[0x45, 1], Some(ms(50)), true, &ON);
        clean(&s);
        assert_eq!(s[..3], [(0x45, false), (0x45, true), (1, false)]);
        assert!(clicks(&s) >= 4);
        // C held while clicking
        let s = run(&[0x43, 1], None, true, &ON);
        clean(&s);
        assert_eq!((s[0], *s.last().unwrap()), ((0x43, false), (0x43, true)));
        assert!(clicks(&s) >= 4);
        // paused, or the game left the front
        for keys in [&[1][..], &[0x43, 1]] {
            for gap in [None, Some(ms(50))] {
                let end = Instant::now() + ms(300);
                let s = run(keys, gap, true, &|| Instant::now() < end);
                clean(&s);
                assert!((1..=3).contains(&clicks(&s)), "{s:?}");
            }
        }
    }

    fn job(rule: u32, cooldown: u64, guard: Guard, now: Instant) -> Press {
        Press {
            rule: (1, rule), keys: vec![0x47], gap: None, hold: Duration::ZERO, again: false, cooldown: Duration::from_secs(cooldown), guard,
            label: "G".into(), game: "Valorant".into(), due: now, report: Some(("me".into(), format!("r{rule}"))), alert: Default::default(), blocked: None,
        }
    }
    fn win(title: &str, exe: &str) -> Win {
        Win { title: title.into(), exe: exe.into() }
    }
    fn what(s: Step) -> String {
        match s {
            Step::Press(p) => format!("press {}", p.rule.1),
            Step::GiveUp(p) => format!("skip {}", p.rule.1),
            Step::Wait => "wait".into(),
        }
    }

    #[test]
    fn only_the_game_itself_matches() {
        let by_title = Guard::new("", "Valorant");
        assert!(by_title.allows(&win("VALORANT  ", "VALORANT-Win64-Shipping.exe")));
        assert!(!by_title.allows(&win("Valorant tips - Google Chrome", "chrome.exe")));
        assert!(!by_title.allows(&win("Notepad", "notepad.exe")));
        let by_exe = Guard::new("VALORANT-Win64-Shipping.exe", "ignored");
        assert!(by_exe.allows(&win("anything", "valorant-win64-shipping.exe")));
        assert!(!by_exe.allows(&win("ignored", "notepad.exe")));
        assert!(!by_exe.allows(&Win::default()));
        assert!(Guard::new(" ", "").any() && Guard::default().allows(&Win::default()));
    }

    #[test]
    fn a_cooldown_delays_and_never_drops() {
        let (mut q, t) = (Queue::default(), Instant::now());
        let s = Duration::from_secs;
        q.jobs = vec![job(1, 10, Guard::default(), t), job(1, 10, Guard::default(), t), job(2, 0, Guard::default(), t)];
        assert_eq!(q.wait_for((1, 1), s(10), t), s(20));
        assert_eq!(what(q.next(t, &Win::default())), "press 1");
        assert_eq!(what(q.next(t, &Win::default())), "press 2"); // the cooling one doesn't block it
        assert_eq!(what(q.next(t + s(9), &Win::default())), "wait");
        assert_eq!(what(q.next(t + s(10), &Win::default())), "press 1");
        assert!(q.jobs.is_empty());
    }

    #[test]
    fn waits_for_its_game_then_gives_up() {
        let (mut q, t) = (Queue::default(), Instant::now());
        let g = Guard::new("game.exe", "");
        q.jobs = vec![job(1, 0, g.clone(), t), job(2, 0, g, t)];
        assert_eq!(what(q.next(t, &win("", "discord.exe"))), "wait");
        assert_eq!(what(q.next(t + Duration::from_secs(60), &win("", "game.exe"))), "press 1");
        assert_eq!(what(q.next(t + MAX_BLOCKED, &win("", "discord.exe"))), "skip 2");
    }

    #[test]
    fn a_full_queue_says_no() {
        let c = Ctl::default();
        let t = Instant::now();
        assert!((0..MAX_QUEUE).all(|_| c.push(job(1, 0, Guard::default(), t))));
        assert!(!c.push(job(1, 0, Guard::default(), t)));
        c.retain(|j| j.rule.1 != 1);
        assert!(c.push(job(1, 0, Guard::default(), t)));
    }

    /// Asking which window is in front must never wait on Sniddl's own interface.
    #[test]
    fn lists_windows() {
        front();
        assert!(open_windows().iter().all(|w| !w.title.is_empty()));
    }

    fn down(vk: i32) -> bool {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
        unsafe { GetAsyncKeyState(vk) as u16 & 0x8000 != 0 }
    }
    const ON: fn() -> bool = || true;
    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    // The tests below really press F23 and F24, which nothing uses. Run them by hand:
    // cargo test presses_ -- --ignored --test-threads=1

    #[test]
    #[ignore]
    fn presses_together() {
        let t = std::thread::spawn(|| press(&[0x87, 0x86], ms(400), None, false, &ON, &|| {}));
        std::thread::sleep(ms(200));
        assert!(down(0x87) && down(0x86));
        assert!(t.join().unwrap());
        assert!(!down(0x87) && !down(0x86));
    }

    #[test]
    #[ignore]
    fn presses_one_after_another() {
        let t = std::thread::spawn(|| press(&[0x86, 0x87], ms(300), Some(ms(300)), false, &ON, &|| {}));
        std::thread::sleep(ms(150));
        assert!(down(0x86) && !down(0x87));
        std::thread::sleep(ms(300));
        assert!(!down(0x86) && !down(0x87));
        std::thread::sleep(ms(300));
        assert!(!down(0x86) && down(0x87));
        assert!(t.join().unwrap());
        assert!(!down(0x86) && !down(0x87));
    }

    /// Counts how often a key goes down while a rule keeps clicking it.
    #[test]
    #[ignore = "presses F23 and F24 for real"]
    fn presses_again_and_again() {
        for gap in [None, Some(ms(100))] {
            let t = std::thread::spawn(move || press(&[0x86, 0x87], ms(1500), gap, true, &ON, &|| {}));
            let (mut clicks, mut was, mut first_held) = (0, false, 0);
            while !t.is_finished() {
                let now = down(0x87);
                clicks += (now && !was) as u32;
                first_held += (now && down(0x86)) as u32;
                was = now;
                std::thread::sleep(ms(5));
            }
            assert!(t.join().unwrap());
            assert!((7..=11).contains(&clicks), "{clicks} clicks");
            assert_eq!(first_held > 0, gap.is_none(), "only held along when pressed together");
            assert!(!down(0x86) && !down(0x87));
        }
    }

    /// A 30-second hold is let go at once by a pause, and by closing Sniddl.
    #[test]
    #[ignore]
    fn presses_stop_when_paused() {
        let c = Arc::new(Ctl::default());
        spawn_presser(c.clone());
        let mut j = job(1, 0, Guard::default(), Instant::now());
        (j.keys, j.hold) = (vec![0x87], Duration::from_secs(30));
        c.push(j.clone());
        std::thread::sleep(ms(200));
        assert!(down(0x87));
        c.pause(true);
        std::thread::sleep(ms(80));
        assert!(!down(0x87), "pausing lets go");
        c.push(j);
        std::thread::sleep(ms(500));
        assert!(!down(0x87), "nothing is pressed while paused");
        c.pause(false);
        std::thread::sleep(ms(200));
        assert!(down(0x87), "it runs after resuming");
        c.shut_down();
        assert!(!down(0x87), "closing lets go");
    }

    /// The whole way from a waiting press to the page in OBS, before the keys are let go.
    #[test]
    #[ignore = "presses F24 for real"]
    fn presses_show_an_alert() {
        use crate::alert::tests::{ask, read_to, server};
        let (alerts, port) = server();
        let mut page = ask(port, "/events", &format!("127.0.0.1:{port}"));
        read_to(&mut page, ":\n\n");
        let ctl = Arc::new(Ctl { alerts, ..Ctl::default() });
        spawn_presser(ctl.clone());
        let mut j = job(1, 0, Guard::default(), Instant::now());
        (j.keys, j.hold, j.alert) = (vec![0x87], Duration::from_secs(1), ("Drop weapon".into(), "Joey tipped $5".into()));
        ctl.push(j);
        let got = read_to(&mut page, "}\n\n");
        assert!(got.contains("Drop weapon") && got.contains("Joey tipped $5"), "{got}");
        assert!(ctl.pressing.load(SeqCst), "shown while the key is down, not after");
        ctl.shut_down();
        assert!(!ctl.pressing.load(SeqCst));
    }
}
