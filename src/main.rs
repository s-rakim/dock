#![cfg_attr(windows, windows_subsystem = "windows")]
#![cfg_attr(not(windows), allow(dead_code))]

mod art;
mod config;
mod ident;
mod layout;
mod pixels;
mod release;
mod symbols;
mod tiles;
mod weather;

#[cfg(windows)]
mod apps;
#[cfg(windows)]
mod bar;
#[cfg(windows)]
mod dock;
#[cfg(windows)]
mod flyout;
#[cfg(windows)]
mod glass;
#[cfg(windows)]
mod island;
#[cfg(windows)]
mod log;
#[cfg(windows)]
mod media;
#[cfg(windows)]
mod menu;
#[cfg(windows)]
mod net;
#[cfg(windows)]
mod render;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod setup;
#[cfg(windows)]
mod shell;
#[cfg(windows)]
mod status;
#[cfg(windows)]
mod taskbar;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod update;
#[cfg(windows)]
mod wins;

#[cfg(windows)]
fn main() {
    use windows::{
        core::w,
        Win32::{
            System::Com::*,
            UI::{HiDpi::*, WindowsAndMessaging::*},
        },
    };

    let args: Vec<String> = std::env::args().skip(1).collect();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let result = match args.first().map(String::as_str) {
        Some("--guard") => {
            if let Some(pid) = args.get(1).and_then(|p| p.parse().ok()) {
                taskbar::guard(pid, args.get(2).and_then(|n| n.parse().ok()).unwrap_or(0));
            }
            Ok(())
        }
        Some("--restore") => {
            taskbar::restore();
            Ok(())
        }
        Some("--settings") => settings::run(args.get(1).cloned()),
        Some("--report") => {
            dock::ask_for_report();
            Ok(())
        }
        Some("--quit") => {
            setup::quit_running();
            Ok(())
        }
        Some("--uninstall") => setup::uninstall().map_err(|e| e.to_string()),
        Some("--try-glass") => std::process::exit(glass::try_out().is_err() as i32),
        // Puts a program file in place of this one, as an update does.
        Some("--apply") => match args.get(1) {
            Some(new) => setup::apply(std::path::Path::new(new)).map_err(|e| e.to_string()),
            None => Ok(()),
        },
        // Whether an update can be had: fetches it as if this were that version.
        Some("--fetch-update") => {
            let than = args.get(1).and_then(|v| release::version(v)).unwrap_or_else(update::current);
            let got = update::look(than).ok().flatten().and_then(|r| update::fetch(&r));
            std::process::exit(got.is_none() as i32)
        }
        _ => start(&args),
    };
    if let Err(e) = result {
        if args.first().is_none_or(|a| a != "--settings") {
            taskbar::restore();
        }
        unsafe { MessageBoxW(None, &wins::wide(&e), w!("Dock"), MB_ICONERROR) };
    }
}

/// `--portable` stays where it is and leaves Windows' settings alone.
/// `--replace` takes over from whichever dock is running.
/// `--after-crash n` comes from the guard.
#[cfg(windows)]
fn start(args: &[String]) -> Result<(), String> {
    use windows::{
        core::w,
        Win32::{
            Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS},
            System::Threading::CreateMutexW,
            UI::WindowsAndMessaging::FindWindowW,
        },
    };

    let has = |flag: &str| args.iter().any(|a| a == flag);
    let crashes = args.iter().skip_while(|a| *a != "--after-crash").nth(1).and_then(|n| n.parse().ok()).unwrap_or(0);
    let settings = config::Config::load().and_then(Result::ok).unwrap_or_default();
    if !has("--portable") {
        if setup::move_in(&settings) {
            return Ok(());
        }
        // Fetched, but there was no quiet moment before the computer went off.
        if let Some(new) = setup::pending().filter(|_| settings.auto_update && crashes == 0) {
            if setup::apply(&new).is_ok() {
                return Ok(());
            }
        }
    }
    unsafe {
        let mut only = CreateMutexW(None, false, taskbar::MUTEX);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Opening it again is most likely meant to do something.
            if !has("--replace") && !setup::may_replace_running() {
                settings::open(None);
                return Ok(());
            }
            if let Ok(m) = only {
                let _ = CloseHandle(m);
            }
            taskbar::keep_away();
            setup::relieve_running();
            only = CreateMutexW(None, false, taskbar::MUTEX);
        }
        let _only = only;
        // Right after signing in there may not be a taskbar to take over from yet.
        for _ in 0..300 {
            if FindWindowW(w!("Shell_TrayWnd"), None).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let code = dock::run(crashes).map_err(|e| e.to_string())?;
        std::process::exit(code)
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Dock only runs on Windows.");
}
