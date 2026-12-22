//! The windows a taskbar would list, and what can be done to them.

use crate::ident::Ident;
use std::{cell::RefCell, collections::HashMap, ffi::c_void, mem::size_of};
use windows::{
    core::{w, BOOL, HSTRING, PWSTR},
    Win32::{
        Foundation::*,
        Graphics::Dwm::*,
        Storage::EnhancedStorage::PKEY_AppUserModel_ID,
        System::{Com::CoTaskMemFree, Com::StructuredStorage::*, Threading::*},
        UI::{
            Shell::PropertiesSystem::*,
            WindowsAndMessaging::*,
        },
    },
};

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetApplicationUserModelId(process: HANDLE, len: *mut u32, id: *mut u16) -> i32;
}

#[derive(Clone, Debug)]
pub struct Win {
    pub hwnd: isize,
    pub title: String,
    pub ident: Ident,
    pub exe: Option<String>,
    pub aumid: Option<String>,
}

pub fn hwnd(h: isize) -> HWND {
    HWND(h as *mut c_void)
}

pub fn class(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

pub fn title(h: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn listed(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() {
            return false;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
        if !ex.contains(WS_EX_APPWINDOW) {
            let owned = GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid());
            if owned || ex.contains(WS_EX_TOOLWINDOW) || ex.contains(WS_EX_NOACTIVATE) {
                return false;
            }
        }
        // Cloaked: suspended store apps and windows on other virtual desktops.
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
        cloaked == 0
            && GetPropW(h, w!("ITaskList_Deleted")).is_invalid()
            && GetWindowTextLengthW(h) > 0
            && !matches!(class(h).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Windows.UI.Core.CoreWindow")
    }
}

fn window_aumid(h: HWND) -> Option<String> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(h).ok()?;
        let value = store.GetValue(&PKEY_AppUserModel_ID).ok()?;
        text(&value)
    }
}

pub fn text(value: &PROPVARIANT) -> Option<String> {
    unsafe {
        let p = PropVariantToStringAlloc(value).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.filter(|s| !s.is_empty())
    }
}

type Process = (Option<String>, Option<String>);

/// Exe path and package identity.
fn process(pid: u32) -> Process {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return (None, None) };
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let exe = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n)
            .is_ok()
            .then(|| String::from_utf16_lossy(&buf[..n as usize]));
        let mut n = buf.len() as u32;
        let id = (GetApplicationUserModelId(p, &mut n, buf.as_mut_ptr()) == 0 && n > 1)
            .then(|| String::from_utf16_lossy(&buf[..n as usize - 1]));
        let _ = CloseHandle(p);
        (exe, id)
    }
}

thread_local! {
    static PROCESSES: RefCell<HashMap<u32, Process>> = RefCell::default();
}

/// Front to back.
pub fn list() -> Vec<Win> {
    extern "system" fn collect(h: HWND, out: LPARAM) -> BOOL {
        let out = unsafe { &mut *(out.0 as *mut Vec<HWND>) };
        if listed(h) {
            out.push(h);
        }
        true.into()
    }
    let mut handles: Vec<HWND> = vec![];
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut handles as *mut _ as isize));
    }
    let own = std::process::id();
    let mut alive = HashMap::new();
    let wins = handles
        .into_iter()
        .filter_map(|h| {
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
            if pid == own {
                return None;
            }
            let known = PROCESSES.with_borrow(|c| c.get(&pid).cloned());
            let (exe, package) = known.unwrap_or_else(|| process(pid));
            alive.insert(pid, (exe.clone(), package.clone()));
            let aumid = window_aumid(h).or(package);
            Some(Win {
                hwnd: h.0 as isize,
                title: title(h),
                ident: Ident::new(aumid.clone(), exe.clone()),
                exe,
                aumid,
            })
        })
        .collect();
    // Dropping the dead ones keeps a recycled pid from inheriting an old name.
    PROCESSES.set(alive);
    wins
}

/// How the app asked to be started again, if it said.
pub fn relaunch(h: isize) -> Option<(String, Option<String>)> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd(h)).ok()?;
        let get = |id| {
            let key = PROPERTYKEY { fmtid: PKEY_AppUserModel_ID.fmtid, pid: id };
            store.GetValue(&key).ok().as_ref().and_then(text)
        };
        Some((get(2)?, get(4).filter(|n| !n.starts_with('@'))))
    }
}

pub fn activate(h: isize) {
    let h = hwnd(h);
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindowAsync(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
    }
}

pub fn minimize(h: isize) {
    unsafe {
        let _ = PostMessageW(Some(hwnd(h)), WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0));
    }
}

pub fn close(h: isize) {
    unsafe {
        let _ = PostMessageW(Some(hwnd(h)), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0));
    }
}

pub fn hung(h: isize) -> bool {
    unsafe { IsHungAppWindow(hwnd(h)).as_bool() }
}

pub fn kill(h: isize) {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd(h), Some(&mut pid));
        if let Ok(p) = OpenProcess(PROCESS_TERMINATE, false, pid) {
            let _ = TerminateProcess(p, 1);
            let _ = CloseHandle(p);
        }
    }
}

/// What shows of a window, without the invisible borders it is resized by.
/// `None` while it is minimised.
pub fn bounds(h: isize) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe {
        if IsIconic(hwnd(h)).as_bool() {
            return None;
        }
        let size = size_of::<RECT>() as u32;
        DwmGetWindowAttribute(hwnd(h), DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as _, size).ok()?;
    }
    Some(r)
}

/// Width and height a window has, or will have once it is brought back.
pub fn shape(h: isize) -> (f32, f32) {
    let r = bounds(h).unwrap_or_else(|| unsafe {
        let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        let _ = GetWindowPlacement(hwnd(h), &mut p);
        p.rcNormalPosition
    });
    ((r.right - r.left) as f32, (r.bottom - r.top) as f32)
}

pub fn foreground() -> HWND {
    unsafe { GetForegroundWindow() }
}

pub fn foreground_is_fullscreen(monitor: RECT) -> bool {
    let h = foreground();
    if h.is_invalid() || matches!(class(h).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
        return false;
    }
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let mut r = RECT::default();
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, size_of::<u32>() as u32);
        if pid == std::process::id() || cloaked != 0 || GetWindowRect(h, &mut r).is_err() {
            return false;
        }
        let style = WINDOW_STYLE(GetWindowLongPtrW(h, GWL_STYLE) as u32);
        // Shell flyouts (Start, search, task view) are full-size and see-through.
        if class(h).starts_with("Windows.UI.Core") || class(h).starts_with("XamlExplorerHost") {
            return false;
        }
        crate::ident::is_fullscreen(
            [r.left, r.top, r.right, r.bottom],
            [monitor.left, monitor.top, monitor.right, monitor.bottom],
            style.contains(WS_CAPTION),
            style.contains(WS_THICKFRAME),
            IsZoomed(h).as_bool(),
        )
    }
}

pub fn wide(s: &str) -> HSTRING {
    HSTRING::from(s)
}
