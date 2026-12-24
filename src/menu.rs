use crate::wins::wide;
use windows::{
    core::{s, w},
    Win32::{
        Foundation::*,
        System::LibraryLoader::*,
        UI::WindowsAndMessaging::*,
    },
};

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Activate(isize),
    Open,
    NewWindow,
    Keep,
    Unpin,
    /// On the menu bar, or off it again.
    ToggleBar,
    /// The same from the bar, by the place there.
    OpenBarPin(usize),
    OffBar(usize),
    Reveal,
    Quit,
    ForceQuit,
    OpenBin,
    EmptyBin,
    ToggleHiding,
    ToggleMagnify,
    Size(u32),
    ToggleLogin,
    Settings,
    Icon,
    Taskbar,
    Exit,
    BarSettings,
    About,
    System,
    Store,
    TaskManager,
    Lock,
    Sleep,
    SignOut,
    Restart,
    ShutDown,
}

pub enum Entry {
    Line,
    Item { text: String, action: Action, ticked: bool, enabled: bool },
    Sub(String, Vec<Entry>),
}

pub fn item(text: impl Into<String>, action: Action) -> Entry {
    Entry::Item { text: text.into(), action, ticked: false, enabled: true }
}

pub fn tick(text: impl Into<String>, action: Action, ticked: bool) -> Entry {
    Entry::Item { text: text.into(), action, ticked, enabled: true }
}

/// Lets classic menus follow dark mode. Undocumented, but unchanged since 2019
/// and what Explorer itself uses; if it goes away the menus are simply light.
pub fn follow_theme(dark: bool) {
    unsafe {
        let Ok(ux) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else { return };
        let get = |n: usize| GetProcAddress(ux, windows::core::PCSTR(n as *const u8));
        if GetProcAddress(ux, s!("SetWindowTheme")).is_none() {
            return;
        }
        if let (Some(mode), Some(flush)) = (get(135), get(136)) {
            let mode: extern "system" fn(i32) -> i32 = std::mem::transmute(mode);
            let flush: extern "system" fn() = std::mem::transmute(flush);
            mode(if dark { 2 } else { 3 });
            flush();
        }
    }
}

unsafe fn build(entries: Vec<Entry>, actions: &mut Vec<Action>) -> windows::core::Result<HMENU> {
    let menu = CreatePopupMenu()?;
    for e in entries {
        match e {
            Entry::Line => AppendMenuW(menu, MF_SEPARATOR, 0, None)?,
            Entry::Sub(text, inner) => {
                let sub = build(inner, actions)?;
                AppendMenuW(menu, MF_POPUP, sub.0 as usize, &wide(&text))?;
            }
            Entry::Item { text, action, ticked, enabled } => {
                actions.push(action);
                let mut flags = MF_STRING;
                if ticked {
                    flags |= MF_CHECKED;
                }
                if !enabled {
                    flags |= MF_GRAYED;
                }
                AppendMenuW(menu, flags, actions.len(), &wide(&text.replace('&', "&&")))?;
            }
        }
    }
    Ok(menu)
}

/// Blocks until something is picked. `x`, `y`: where the menu's lower middle
/// goes, or its upper left if it hangs down.
pub fn show(owner: HWND, x: i32, y: i32, down: bool, entries: Vec<Entry>) -> Option<Action> {
    unsafe {
        let mut actions = vec![];
        let menu = build(entries, &mut actions).ok()?;
        let before = GetForegroundWindow();
        let _ = SetForegroundWindow(owner);
        let side = if down { TPM_LEFTALIGN | TPM_TOPALIGN } else { TPM_CENTERALIGN | TPM_BOTTOMALIGN };
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | side;
        let picked = TrackPopupMenuEx(menu, flags.0, x, y, owner, None).0 as usize;
        let _ = DestroyMenu(menu);
        let _ = SetForegroundWindow(before);
        picked.checked_sub(1).and_then(|i| actions.get(i).cloned())
    }
}
