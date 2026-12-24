//! Taking the Windows taskbar away and, above all, giving it back.
//!
//! The taskbar is switched to auto-hide (so it stops reserving space) and its
//! windows are hidden. Explorer remembers the auto-hide setting across reboots,
//! so the original value goes to disk first and only leaves once it is restored.

use crate::config;
use std::{fs, mem::size_of, os::windows::process::CommandExt, path::PathBuf, process::Command, sync::Mutex, thread, time::{Duration, Instant}};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::*,
        System::Threading::*,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

const DETACHED: u32 = 0x0000_0008 | 0x0000_0200;
pub const MUTEX: PCWSTR = w!("Local\\s-rakim.Dock");

fn state_file() -> PathBuf {
    config::dir().join("taskbar.state")
}

pub fn windows() -> Vec<HWND> {
    let mut found = vec![];
    for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
        let mut after = None;
        while let Ok(h) = unsafe { FindWindowExW(None, after, class, None) } {
            found.push(h);
            after = Some(h);
        }
    }
    found
}

pub fn is_taskbar(hwnd: HWND) -> bool {
    matches!(crate::wins::class(hwnd).as_str(), "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
}

fn bar_data() -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: windows().first().copied().unwrap_or_default(),
        ..Default::default()
    }
}

fn set_state(state: u32) {
    let mut d = bar_data();
    d.lParam = LPARAM(state as isize);
    unsafe { SHAppBarMessage(ABM_SETSTATE, &mut d) };
}

pub fn hide() {
    let file = state_file();
    // A file left behind means the last run never got to restore. Its value is
    // the user's; whatever the taskbar says now is ours.
    if !file.exists() {
        // Explorer isn't up yet. It announces the taskbar when it is.
        if windows().is_empty() {
            return;
        }
        let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut bar_data()) } as u32;
        let _ = fs::create_dir_all(config::dir());
        if fs::write(&file, state.to_string()).is_err() {
            return;
        }
    }
    set_state(ABS_AUTOHIDE);
    conceal();
    // From here on the dock itself notices when Explorer brings it back.
    let mut hold = HOLD.lock().unwrap_or_else(|e| e.into_inner());
    *hold = hold.map(|_| Instant::now() + Duration::from_secs(2));
}

/// Until when `keep_away` goes on, if it does.
static HOLD: Mutex<Option<Instant>> = Mutex::new(None);

/// While one dock takes over from another there is a moment when neither is
/// watching, and Explorer uses it to put the taskbar back. Not with this.
pub fn keep_away() {
    *HOLD.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now() + Duration::from_secs(15));
    thread::spawn(|| loop {
        {
            // Held while hiding, so that nothing gets hidden after `let_go`.
            let hold = HOLD.lock().unwrap_or_else(|e| e.into_inner());
            if hold.is_none_or(|until| Instant::now() > until) {
                return;
            }
            if windows().iter().any(|&h| unsafe { IsWindowVisible(h) }.as_bool()) {
                conceal();
            }
        }
        thread::sleep(Duration::from_millis(5));
    });
}

fn let_go() {
    *HOLD.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Just the windows, for when Explorer puts them back on its own.
pub fn conceal() {
    for h in windows() {
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
}

/// Bring it on screen without giving up the dock's hold on it.
pub fn reveal() {
    let_go();
    for h in windows() {
        unsafe {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        }
    }
}

pub fn restore() {
    let_go();
    let Ok(text) = fs::read_to_string(state_file()) else { return };
    set_state(text.trim().parse().unwrap_or(0));
    reveal();
    let _ = fs::remove_file(state_file());
}

/// The dock left on purpose and another is about to take its place.
pub const HANDED_OVER: i32 = 7;

/// A second copy of the program that outlives this one, however it ends.
/// `crashes`: how often it has just been brought back.
pub fn spawn_guard(crashes: u32) {
    if let Ok(exe) = std::env::current_exe() {
        let (pid, crashes) = (std::process::id().to_string(), crashes.to_string());
        let _ = Command::new(exe).args(["--guard", &pid, &crashes]).creation_flags(DETACHED).spawn();
    }
}

fn dock_is_running() -> bool {
    unsafe {
        OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, MUTEX).is_ok_and(|m| {
            let _ = CloseHandle(m);
            true
        })
    }
}

pub fn guard(pid: u32, crashes: u32) {
    let since = Instant::now();
    let mut code = 0u32;
    unsafe {
        if let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            WaitForSingleObject(p, INFINITE);
            let _ = GetExitCodeProcess(p, &mut code);
            let _ = CloseHandle(p);
        }
    }
    if code == HANDED_OVER as u32 {
        for _ in 0..100 {
            if dock_is_running() {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
    if dock_is_running() {
        return;
    }
    restore();
    // Windows gives programs that crash a code like 0xC0000005. Being ended from
    // Task Manager is not a crash, and nobody who does that wants it back.
    let crashed = code >> 28 == 0xC;
    let crashes = if since.elapsed() < Duration::from_secs(60) { crashes + 1 } else { 1 };
    if crashed && crashes <= 3 {
        if let Ok(exe) = std::env::current_exe() {
            let _ = Command::new(exe).args(["--after-crash", &crashes.to_string()]).spawn();
        }
    }
}

/// A strip along the bottom or the top that maximised windows keep clear of.
pub struct Reserve {
    host: HWND,
    top: bool,
    active: Option<RECT>,
}

impl Reserve {
    /// Windows wants a window for each strip.
    pub fn new(host: HWND, top: bool) -> Self {
        Reserve { host, top, active: None }
    }

    fn data(&self) -> APPBARDATA {
        APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: self.host,
            uCallbackMessage: crate::dock::MSG_APPBAR,
            uEdge: if self.top { ABE_TOP } else { ABE_BOTTOM },
            ..Default::default()
        }
    }

    pub fn set(&mut self, monitor: RECT, height: i32) {
        let want = if self.top {
            RECT { bottom: monitor.top + height, ..monitor }
        } else {
            RECT { top: monitor.bottom - height, ..monitor }
        };
        if self.active == Some(want) {
            return;
        }
        let mut d = self.data();
        unsafe {
            if self.active.is_none() {
                SHAppBarMessage(ABM_NEW, &mut d);
            }
            d.rc = want;
            SHAppBarMessage(ABM_SETPOS, &mut d);
        }
        self.active = Some(want);
    }

    pub fn clear(&mut self) {
        if self.active.take().is_some() {
            unsafe { SHAppBarMessage(ABM_REMOVE, &mut self.data()) };
        }
    }

    /// Explorer can lose track of the strip, most of all while it is starting up
    /// after a crash.
    pub fn renew_if_lost(&mut self, monitor: RECT) {
        let Some(want) = self.active else { return };
        let mut work = RECT::default();
        let asked = unsafe {
            SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut work as *mut _ as _), Default::default())
        };
        let lost = if self.top { work.top < want.bottom } else { work.bottom > want.top };
        if asked.is_ok() && lost {
            self.clear();
            self.set(monitor, want.bottom - want.top);
        }
    }
}
