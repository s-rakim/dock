//! Taking the Windows taskbar away and, above all, giving it back.
//!
//! The taskbar is switched to auto-hide (so it stops reserving space) and its
//! windows are hidden. Explorer remembers the auto-hide setting across reboots,
//! so the original value goes to disk first and only leaves once it is restored.

use crate::config;
use std::{fs, mem::size_of, os::windows::process::CommandExt, path::PathBuf, process::Command};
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
    for h in windows() {
        unsafe {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        }
    }
}

pub fn restore() {
    let Ok(text) = fs::read_to_string(state_file()) else { return };
    set_state(text.trim().parse().unwrap_or(0));
    reveal();
    let _ = fs::remove_file(state_file());
}

/// A second copy of the program that outlives this one, however it ends.
pub fn spawn_guard() {
    if let Ok(exe) = std::env::current_exe() {
        let pid = std::process::id().to_string();
        let _ = Command::new(exe).args(["--guard", &pid]).creation_flags(DETACHED).spawn();
    }
}

pub fn guard(pid: u32) {
    unsafe {
        if let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(p, INFINITE);
            let _ = CloseHandle(p);
        }
        // Another dock may already have taken over, for instance after an update.
        if let Ok(m) = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, MUTEX) {
            let _ = CloseHandle(m);
            return;
        }
    }
    restore();
}

/// The strip along the bottom that maximised windows keep clear of.
pub struct Reserve {
    host: HWND,
    active: Option<RECT>,
}

impl Reserve {
    pub fn new(host: HWND) -> Self {
        Reserve { host, active: None }
    }

    fn data(&self) -> APPBARDATA {
        APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: self.host,
            uCallbackMessage: crate::dock::MSG_APPBAR,
            uEdge: ABE_BOTTOM,
            ..Default::default()
        }
    }

    pub fn set(&mut self, monitor: RECT, height: i32) {
        let want = RECT { top: monitor.bottom - height, ..monitor };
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
        if asked.is_ok() && work.bottom > want.top {
            self.clear();
            self.set(monitor, monitor.bottom - want.top);
        }
    }
}
