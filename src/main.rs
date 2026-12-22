#![cfg_attr(windows, windows_subsystem = "windows")]
#![cfg_attr(not(windows), allow(dead_code))]

mod art;
mod config;
mod ident;
mod layout;
mod pixels;
mod tiles;
mod weather;

#[cfg(windows)]
mod dock;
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
mod taskbar;
#[cfg(windows)]
mod wins;

#[cfg(windows)]
fn main() {
    use windows::{
        core::w,
        Win32::{
            Foundation::{GetLastError, ERROR_ALREADY_EXISTS},
            System::{Com::*, Threading::CreateMutexW},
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
                taskbar::guard(pid);
            }
            Ok(())
        }
        Some("--restore") => {
            taskbar::restore();
            Ok(())
        }
        Some("--settings") => settings::run(args.get(1).cloned()),
        Some("--quit") => {
            setup::quit_running();
            Ok(())
        }
        Some("--install") => {
            setup::quit_running();
            setup::install().and_then(|_| setup::start()).map_err(|e| e.to_string())
        }
        Some("--uninstall") => setup::uninstall().map_err(|e| e.to_string()),
        _ => unsafe {
            let _only = CreateMutexW(None, false, taskbar::MUTEX);
            if GetLastError() == ERROR_ALREADY_EXISTS {
                return;
            }
            dock::run().map_err(|e| e.to_string())
        },
    };
    if let Err(e) = result {
        if args.is_empty() {
            taskbar::restore();
        }
        unsafe { MessageBoxW(None, &wins::wide(&e), w!("Dock"), MB_ICONERROR) };
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Dock only runs on Windows.");
}
