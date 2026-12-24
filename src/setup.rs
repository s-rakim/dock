//! Installing for the current user, and leaving without a trace.

use crate::{
    config::{self, Config},
    dock, shell, taskbar,
    wins::{self, wide},
};
use std::{fs, io, os::windows::process::CommandExt, path::{Path, PathBuf}, process::Command, thread, time::Duration};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::*,
        Storage::FileSystem::*,
        System::{Registry::*, Threading::*},
        UI::WindowsAndMessaging::*,
    },
};

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
/// Where Task Manager keeps what it was told about programs in `RUN`.
const APPROVED: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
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

/// Whether Windows will start the dock. It can also be switched off in Task
/// Manager or in Windows' own settings, which note that down elsewhere.
pub fn opens_at_login() -> bool {
    let (mut state, mut size) = ([0u8; 16], 16);
    let judged = unsafe {
        let into = Some(state.as_mut_ptr() as _);
        RegGetValueW(HKEY_CURRENT_USER, APPROVED, w!("Dock"), RRF_RT_REG_BINARY, None, into, Some(&mut size))
    };
    listed() && !(judged.is_ok() && state[0] % 2 == 1)
}

/// Whether Windows has the installed copy down as something to start.
fn listed() -> bool {
    let mut buf = [0u16; 1024];
    let mut size = 2048u32;
    let into = Some(buf.as_mut_ptr() as _);
    let got = unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, w!("Dock"), RRF_RT_REG_SZ, None, into, Some(&mut size)) };
    got.is_ok() && Path::new(shell::from_wide(&buf).trim_matches('"')) == program()
}

/// Has Windows start the dock, or not.
pub fn set_login(on: bool) -> io::Result<()> {
    if on {
        unsafe {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, APPROVED, w!("Dock"));
        }
        let this = std::env::current_exe()?;
        if this != program() {
            swap_in(&this, &program())?;
        }
        register()
    } else {
        unsafe {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, w!("Dock"));
        }
        Ok(())
    }
}

/// Tells Windows about the installed copy: to start it, and how to remove it.
fn register() -> io::Result<()> {
    let exe = program();
    let exe = exe.display();
    set(RUN, w!("Dock"), &format!("\"{exe}\""))?;
    set(UNINSTALL, w!("DisplayName"), "Dock")?;
    set(UNINSTALL, w!("DisplayVersion"), env!("CARGO_PKG_VERSION"))?;
    set(UNINSTALL, w!("Publisher"), "s-rakim")?;
    set(UNINSTALL, w!("DisplayIcon"), &exe.to_string())?;
    set(UNINSTALL, w!("UninstallString"), &format!("\"{exe}\" --uninstall"))
}

/// Puts a program where another is, even if that one is running: Windows won't
/// have it overwritten, but doesn't mind it being renamed.
fn swap_in(from: &Path, to: &Path) -> io::Result<()> {
    let data = fs::read(from)?;
    let home = to.parent().unwrap_or(to);
    fs::create_dir_all(home)?;
    let new = home.join("Dock.new");
    fs::write(&new, data)?;
    let aside = home.join(format!("Dock.old.{}.exe", std::process::id()));
    let was_there = to.exists();
    if was_there {
        config::replace(to, &aside)?;
    }
    config::replace(&new, to).inspect_err(|_| {
        if was_there {
            let _ = fs::rename(&aside, to);
        }
    })
}

/// Clears away what `swap_in` had to leave behind.
pub fn sweep() {
    let Ok(this) = std::env::current_exe() else { return };
    for e in fs::read_dir(this.parent().unwrap_or(&this)).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("Dock.old.") && name.ends_with(".exe") {
            let _ = fs::remove_file(e.path());
        }
    }
}

/// Opened from Downloads or a stick: moves to a place of its own, so that it is
/// there after a restart, and carries on from there. Says whether it did.
pub fn move_in(config: &Config) -> bool {
    let Ok(this) = std::env::current_exe() else { return false };
    let there = program();
    if !config.open_at_login {
        return false;
    }
    if this == there {
        // Someone may have tidied the registry too well. Switched off in Task
        // Manager is a decision, though, and stays that way.
        if !listed() {
            let _ = register();
        }
        return false;
    }
    let same = fs::read(&this).ok() == fs::read(&there).ok();
    let running = || unsafe { FindWindowW(dock::HOST_CLASS, None) }.ok().and_then(wins::program_of);
    if same && running().is_some_and(|r| r.eq_ignore_ascii_case(&there.to_string_lossy())) {
        // Nothing to do. But whoever opened it wanted something: opened again,
        // the installed copy shows its settings.
        return Command::new(&there).spawn().is_ok();
    }
    // An old download, opened by mistake, is no reason to go back.
    let keep = there.is_file() && version_of(&there) > version_of(&this);
    if !keep {
        if (!same && swap_in(&this, &there).is_err()) || register().is_err() {
            return false;
        }
    }
    begin(&there).is_ok()
}

/// Starts a dock that takes the place of the one running, if any.
fn begin(exe: &Path) -> io::Result<()> {
    let portable = std::env::args().filter(|a| a == "--portable");
    Command::new(exe).arg("--replace").args(portable).spawn().map(|_| ())
}

/// Starts over, without the taskbar showing up in between.
pub fn restart() {
    if let Ok(this) = std::env::current_exe() {
        let _ = begin(&this);
    }
}

/// Puts a new version in place of this program and lets it take over.
pub fn apply(new: &Path) -> io::Result<()> {
    let this = std::env::current_exe()?;
    swap_in(new, &this)?;
    let _ = fs::remove_file(new);
    begin(&this)
}

/// A checked update left from last time.
pub fn pending() -> Option<PathBuf> {
    let (new, this) = (config::update(), std::env::current_exe().ok()?);
    (new.is_file() && version_of(&new) > version_of(&this)).then_some(new)
}

/// From the file's own version information.
fn version_of(exe: &Path) -> Option<u64> {
    let path = HSTRING::from(exe.as_os_str());
    unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, None, size, data.as_mut_ptr() as _).ok()?;
        let (mut info, mut len) = (std::ptr::null_mut(), 0);
        VerQueryValueW(data.as_ptr() as _, w!("\\"), &mut info, &mut len).ok().ok()?;
        let v = &*(info as *const VS_FIXEDFILEINFO);
        Some((v.dwFileVersionMS as u64) << 32 | v.dwFileVersionLS as u64)
    }
}

/// Whether to take over from the dock that is running: when this is another
/// copy, and not an older one.
pub fn may_replace_running() -> bool {
    let running = unsafe { FindWindowW(dock::HOST_CLASS, None) }.ok().and_then(wins::program_of);
    let (Some(running), Ok(this)) = (running, std::env::current_exe()) else { return false };
    !running.eq_ignore_ascii_case(&this.to_string_lossy()) && version_of(&this) >= version_of(Path::new(&running))
}

fn running() -> bool {
    unsafe {
        OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, taskbar::MUTEX).is_ok_and(|m| {
            let _ = CloseHandle(m);
            true
        })
    }
}

/// Has a running dock leave the taskbar hidden for its successor. Those up to
/// 1.1.0 don't know how, so they are simply asked to quit.
pub fn relieve_running() {
    unsafe {
        if let Ok(h) = FindWindowW(dock::HOST_CLASS, None) {
            let _ = PostMessageW(Some(h), dock::MSG_HAND_OVER, WPARAM(0), LPARAM(0));
        }
    }
    for _ in 0..30 {
        if !running() {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    quit_running();
}

/// The settings window of an old version would drop what newer ones added.
pub fn close_settings() {
    unsafe {
        if let Ok(h) = FindWindowW(w!("DockSettings"), None) {
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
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
    set_login(false)?;
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, APPROVED, w!("Dock"));
    }
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, UNINSTALL);
    }
    close_settings();
    thread::sleep(Duration::from_millis(1500));
    let _ = fs::remove_dir_all(config::dir());
    let _ = fs::remove_dir_all(config::cache());
    // A program can't delete itself, so leave that to a shell that outlives it.
    let (exe, dir) = (program(), home());
    let old = dir.join("Dock.old.*.exe");
    let script = format!(
        "/c ping -n 3 127.0.0.1 >nul & del \"{}\" \"{}\" & rd \"{}\"",
        exe.display(),
        old.display(),
        dir.display()
    );
    Command::new("cmd").raw_arg(script).creation_flags(NO_WINDOW).spawn().map(|_| ())
}
