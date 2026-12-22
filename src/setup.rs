//! Installing for the current user, and leaving without a trace.

use crate::{config, dock, taskbar, wins::wide};
use std::{fs, io, os::windows::process::CommandExt, path::PathBuf, process::Command, thread, time::Duration};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::*,
        System::{Registry::*, Threading::*},
        UI::WindowsAndMessaging::*,
    },
};

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const UNINSTALL: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Dock");
const NO_WINDOW: u32 = 0x0800_0000;

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join(r"Programs\Dock")
}

fn program() -> PathBuf {
    home().join("Dock.exe")
}

fn set(key: PCWSTR, name: PCWSTR, value: &str) -> io::Result<()> {
    let v = wide(value);
    let bytes = (v.len() as u32 + 1) * 2;
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_SZ.0, Some(v.as_ptr() as _), bytes) }
        .ok()
        .map_err(|e| io::Error::other(e.message()))
}

pub fn opens_at_login() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, w!("Dock"), RRF_RT_REG_SZ, None, None, None).is_ok() }
}

pub fn forget_login() -> io::Result<()> {
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, w!("Dock"));
    }
    Ok(())
}

/// Copies the program somewhere permanent and has Windows start it at login.
pub fn install() -> io::Result<()> {
    let (from, to) = (std::env::current_exe()?, program());
    if from != to {
        fs::create_dir_all(home())?;
        fs::copy(&from, &to)?;
    }
    let exe = to.display();
    set(RUN, w!("Dock"), &format!("\"{exe}\""))?;
    set(UNINSTALL, w!("DisplayName"), "Dock")?;
    set(UNINSTALL, w!("DisplayVersion"), env!("CARGO_PKG_VERSION"))?;
    set(UNINSTALL, w!("Publisher"), "s-rakim")?;
    set(UNINSTALL, w!("DisplayIcon"), &exe.to_string())?;
    set(UNINSTALL, w!("UninstallString"), &format!("\"{exe}\" --uninstall"))
}

pub fn start() -> io::Result<()> {
    Command::new(program()).spawn().map(|_| ())
}

fn running() -> bool {
    unsafe {
        OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, taskbar::MUTEX).is_ok_and(|m| {
            let _ = CloseHandle(m);
            true
        })
    }
}

/// Asks a running dock to leave, and waits until it has.
pub fn quit_running() {
    unsafe {
        if let Ok(h) = FindWindowW(dock::HOST_CLASS, None) {
            let _ = PostMessageW(Some(h), dock::MSG_QUIT, WPARAM(0), LPARAM(0));
        }
    }
    for _ in 0..50 {
        if !running() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    // The guard still holds the file open for a moment.
    thread::sleep(Duration::from_millis(300));
}

pub fn uninstall() -> io::Result<()> {
    quit_running();
    taskbar::restore();
    forget_login()?;
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, UNINSTALL);
    }
    if let Ok(h) = unsafe { FindWindowW(w!("DockSettings"), None) } {
        unsafe {
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        thread::sleep(Duration::from_millis(1500));
    }
    let _ = fs::remove_dir_all(config::dir());
    let _ = fs::remove_dir_all(config::cache());
    // A program can't delete itself, so leave that to a shell that outlives it.
    let (exe, dir) = (program(), home());
    let script = format!("/c ping -n 3 127.0.0.1 >nul & del \"{}\" & rd \"{}\"", exe.display(), dir.display());
    Command::new("cmd").raw_arg(script).creation_flags(NO_WINDOW).spawn().map(|_| ())
}
