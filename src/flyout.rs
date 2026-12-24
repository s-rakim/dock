//! Windows' own flyouts, opened from the menu bar and hung underneath it: the
//! hidden apps, Quick Settings, and the notifications with their calendar.
//!
//! They belong to the taskbar and open where it is, or would be. The hidden apps
//! are opened by pressing the taskbar's arrow through UI Automation, which works
//! while the taskbar itself is hidden. That idea, and how to tell the arrow from
//! its neighbours in any language, are Muelle's (see THIRD-PARTY.md).

use crate::{note, shell, wins};
use std::{thread, time::{Duration, Instant}};
use windows::{
    core::{w, Result, BOOL},
    Win32::{
        Foundation::*,
        System::Com::*,
        UI::{Accessibility::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

const SETTINGS: &str = "ControlCenterWindow";
const HIDDEN: [&str; 2] = ["TopLevelWindowForOverflowXamlIsland", "NotifyIconOverflowWindow"];

unsafe extern "system" fn each(h: HWND, all: LPARAM) -> BOOL {
    unsafe { (*(all.0 as *mut Vec<HWND>)).push(h) };
    true.into()
}

/// Windows leaves some of its own out when asked for all windows, but finds them
/// when asked by class.
fn candidates() -> Vec<HWND> {
    let mut all: Vec<HWND> = vec![];
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize));
        for class in [w!("ControlCenterWindow"), w!("Windows.UI.Core.CoreWindow")] {
            let mut last = None;
            while let Ok(h) = FindWindowExW(None, last, class, None) {
                all.push(h);
                last = Some(h);
            }
        }
    }
    all
}

fn visible(wanted: impl Fn(&str, HWND) -> bool) -> Option<HWND> {
    let here = |h: &HWND| unsafe { IsWindowVisible(*h) }.as_bool() && !wins::is_cloaked(*h) && wanted(&wins::class(*h), *h);
    candidates().into_iter().find(here)
}

/// How to line a flyout up with the spot it is to hang from.
#[derive(Clone, Copy, PartialEq)]
enum Fit {
    /// Its middle under the spot.
    Middle,
    /// Against the right edge. Its window is as high as the screen, and what it
    /// shows is at the bottom of that.
    Right,
}

/// Opened by the taskbar, a flyout takes the focus and is on top. Opened from
/// here it stays behind whatever window is in front, unseen.
fn bring_forward(h: HWND) {
    unsafe {
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(h);
    }
}

/// Where the things in a window start. `None` while there are none.
fn content_top(ui: &IUIAutomation2, h: HWND, r: &RECT) -> Option<i32> {
    unsafe {
        let all = ui.ElementFromHandle(h).ok()?.FindAll(TreeScope_Descendants, &ui.CreateTrueCondition().ok()?).ok()?;
        (0..all.Length().ok()?.min(80))
            .filter_map(|i| all.GetElement(i).ok()?.CurrentBoundingRectangle().ok())
            .filter(|e| e.bottom - e.top > 8 && e.bottom - e.top < (r.bottom - r.top) * 9 / 10 && e.right > e.left)
            .map(|e| e.top)
            .min()
    }
}

/// Holds a window that is about to open under `at`. Windows likes to put it
/// back, and it can grow, so this goes on for as long as it is open.
fn hang(wanted: impl Fn(&str, HWND) -> bool, at: POINT, screen: RECT, fit: Fit) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let ui: Option<IUIAutomation2> = unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER) }.ok();
    let start = Instant::now();
    let mut seen: Option<Instant> = None;
    loop {
        let found = visible(&wanted);
        let since = seen.map(|s| s.elapsed());
        match (found, since) {
            (None, None) if start.elapsed() > Duration::from_secs(2) => return note!("nothing opened"),
            // Gone, or only blinking while it opens.
            (None, Some(t)) if t > Duration::from_millis(500) => return,
            (_, Some(t)) if fit == Fit::Middle && t > Duration::from_millis(700) => return,
            (_, Some(t)) if t > Duration::from_secs(300) => return,
            _ => {}
        }
        if let Some(h) = found {
            let mut r = RECT::default();
            unsafe {
                let _ = GetWindowRect(h, &mut r);
            }
            let w = r.right - r.left;
            let x = if fit == Fit::Right { screen.right - w } else { at.x - w / 2 };
            let x = x.clamp(screen.left, (screen.right - w).max(screen.left));
            // Its padding is not among its things.
            let pad = if fit == Fit::Right { 12 } else { 0 };
            let top = match (fit, &ui) {
                (Fit::Right, Some(ui)) => content_top(ui, h, &r).map(|t| t - pad),
                _ => Some(r.top),
            };
            if let Some(top) = top {
                if seen.is_none() {
                    note!("{} at {r:?}, with things from {top}, hangs from {}", wins::class(h), at.y);
                    seen = Some(Instant::now());
                    if fit == Fit::Middle {
                        bring_forward(h);
                    }
                }
                let tall = r.bottom - r.top;
                // What it shows may well start at its top. Then it has to fit.
                let y = if top - r.top > tall / 8 { r.top + at.y - top } else { at.y.min(screen.bottom - tall).max(screen.top) };
                if r.left != x || (r.top - y).abs() > 1 {
                    let how = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
                    unsafe {
                        let _ = SetWindowPos(h, None, x, y, 0, 0, how);
                    }
                }
            }
        }
        let hurry = since.is_none_or(|t| t < Duration::from_secs(1));
        thread::sleep(Duration::from_millis(if hurry { 8 } else { 120 }));
    }
}

/// The windows in the taskbar that know what is on it.
pub fn inside_taskbar() -> Result<Vec<HWND>> {
    let mut inside: Vec<HWND> = vec![];
    unsafe {
        let bar = FindWindowW(w!("Shell_TrayWnd"), None)?;
        let _ = EnumChildWindows(Some(bar), Some(each), LPARAM(&mut inside as *mut _ as isize));
    }
    let bridges = ["Windows.UI.Input.InputSite.WindowClass", "Windows.UI.Composition.DesktopWindowContentBridge"];
    inside.retain(|&h| bridges.contains(&wins::class(h).as_str()));
    Ok(inside)
}

/// Presses the arrow that shows the hidden apps.
fn press_arrow() -> Result<bool> {
    unsafe {
        let bar = FindWindowW(w!("Shell_TrayWnd"), None)?;
        let ui: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        ui.SetConnectionTimeout(800)?;
        ui.SetTransactionTimeout(800)?;
        ui.SetAutoSetFocus(false)?;
        let press = |e: &IUIAutomationElement| -> Result<bool> {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?.Invoke()?;
            Ok(true)
        };
        let icon = ui.CreatePropertyCondition(UIA_AutomationIdPropertyId, &"SystemTrayIcon".into())?;
        for h in inside_taskbar()? {
            let icons = ui.ElementFromHandle(h)?.FindAll(TreeScope_Descendants, &icon)?;
            for i in 0..icons.Length()? {
                let e = icons.GetElement(i)?;
                // Its name is in the user's language, but its picture is an arrow
                // everywhere. Only the raw view has the picture.
                let raw = ui.RawViewWalker()?;
                let mut kid = raw.GetFirstChildElement(&e).ok();
                while let Some(k) = kid {
                    let name = k.CurrentName().unwrap_or_default().to_string();
                    if name.contains(['\u{E971}', '\u{E972}', '\u{E70E}', '\u{E70D}']) {
                        return press(&e);
                    }
                    kid = raw.GetNextSiblingElement(&k).ok();
                }
            }
        }
        // Windows 10 has an old-fashioned button there.
        let tray = FindWindowExW(Some(bar), None, w!("TrayNotifyWnd"), None)?;
        let button = FindWindowExW(Some(tray), None, w!("Button"), None)?;
        press(&ui.ElementFromHandle(button)?)
    }
}

/// They close when something else gets the focus. A click on the menu bar gives
/// it to nobody, so the arrow has to be pressed once more. Says whether.
pub fn close_hidden() -> bool {
    let open = visible(|c, _| HIDDEN.contains(&c)).is_some();
    if open {
        thread::spawn(|| {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let _ = press_arrow();
        });
    }
    open
}

/// `at`: the spot under the icon that was clicked.
pub fn hidden_apps(at: POINT, screen: RECT) {
    if close_hidden() {
        return;
    }
    thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        match press_arrow() {
            Ok(true) => hang(|c, _| HIDDEN.contains(&c), at, screen, Fit::Middle),
            other => note!("could not open the hidden apps: {other:?}"),
        }
    });
}

/// Against the right edge, as most of them are. Several things in Windows are of
/// this class.
fn is_side_panel(c: &str, h: HWND, screen: RECT) -> bool {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
    }
    let narrow = (r.right - r.left) * 2 < screen.right - screen.left;
    c == "Windows.UI.Core.CoreWindow" && narrow && r.right >= screen.right - 40
}

/// Windows 10 has a list of networks of its own. Asked for again it opens again,
/// so a second click has to close it.
pub fn networks(at: POINT, screen: RECT) {
    // The other panels on that side are as high as the screen.
    let list = visible(|c, h| {
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(h, &mut r);
        }
        is_side_panel(c, h, screen) && (r.bottom - r.top) * 10 < (screen.bottom - screen.top) * 9
    });
    if list.is_some_and(|h| h == wins::foreground()) {
        return shell::press(&[VK_ESCAPE]);
    }
    shell::open("ms-availablenetworks:", "");
    thread::spawn(move || hang(move |c, h| is_side_panel(c, h, screen), at, screen, Fit::Right));
}

/// And a slider for the volume, which goes away when something else is clicked.
pub fn volume(at: POINT, screen: RECT) {
    let is_it = |c: &str, h: HWND| c == "#32770" && wins::program_of(h).is_some_and(|p| p.to_lowercase().ends_with(r"\sndvol.exe"));
    if let Some(h) = visible(is_it) {
        unsafe {
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        return;
    }
    shell::open("sndvol.exe", &format!("-f {}", (at.y as u32) << 16 | at.x as u32 & 0xFFFF));
    thread::spawn(move || hang(is_it, at, screen, Fit::Middle));
}

pub fn quick_settings(at: POINT, screen: RECT, win11: bool) {
    shell::press(&[VK_LWIN, VK_A]);
    if !win11 {
        // The Action Center is as high as the screen, and in its place.
        return;
    }
    thread::spawn(move || hang(|c, _| c == SETTINGS, at, screen, Fit::Right));
}

pub fn notifications(at: POINT, screen: RECT, win11: bool) {
    if win11 {
        shell::press(&[VK_LWIN, VK_N]);
    } else {
        shell::press(&[VK_LWIN, VK_MENU, VK_D]);
    }
    thread::spawn(move || {
        hang(move |c, h| is_side_panel(c, h, screen), at, screen, Fit::Right);
    });
}
