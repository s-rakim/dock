//! The tray icons that were set to always show, which sit on the taskbar itself
//! instead of among the hidden ones.
//!
//! UI Automation lists them and presses them, hidden taskbar or not, but has no
//! pictures. Windows keeps those in the registry, by program, so the two are
//! matched by where on the screen each says it is. The approach is Muelle's (see
//! THIRD-PARTY.md).

use crate::{flyout, pixels::Image, shell, wins};
use std::{collections::HashMap, sync::mpsc::{channel, Sender}, time::Duration};
use windows::{
    core::{w, Interface, Result, BOOL, GUID, PCWSTR, PWSTR},
    Win32::{
        Foundation::*,
        System::{Com::*, Registry::*},
        UI::{Accessibility::*, Shell::*, WindowsAndMessaging::*},
    },
};

const LIST: PCWSTR = w!("Control Panel\\NotifyIconSettings");

#[derive(Clone, Debug)]
pub struct Icon {
    pub id: u64,
    pub name: String,
    pub image: Image,
}

enum Event {
    Look,
    Press(u64, bool),
}

pub struct Tray(Sender<Event>);

impl Tray {
    /// `menu`: as if with the right button.
    pub fn press(&self, id: u64, menu: bool) {
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }
        let _ = self.0.send(Event::Press(id, menu));
    }

    pub fn look(&self) {
        let _ = self.0.send(Event::Look);
    }
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

impl Key {
    fn open(at: HKEY, name: PCWSTR) -> Option<Self> {
        let mut key = HKEY::default();
        unsafe { RegOpenKeyExW(at, name, None, KEY_READ, &mut key).is_ok() }.then_some(Key(key))
    }

    fn value(&self, name: PCWSTR, kind: REG_ROUTINE_FLAGS) -> Option<Vec<u8>> {
        let mut size = 0;
        unsafe {
            RegGetValueW(self.0, None, name, kind, None, None, Some(&mut size)).ok().ok()?;
            let mut data = vec![0u8; size.min(1 << 20) as usize];
            RegGetValueW(self.0, None, name, kind, None, Some(data.as_mut_ptr() as _), Some(&mut size)).ok().ok()?;
            data.truncate(size as usize);
            Some(data)
        }
    }

    fn text(&self, name: PCWSTR) -> Option<String> {
        let data = self.value(name, RRF_RT_REG_SZ)?;
        let wide: Vec<u16> = data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        Some(shell::from_wide(&wide))
    }
}

/// What Windows remembers of every icon there ever was.
struct Record {
    id: u64,
    guid: Option<GUID>,
    number: Option<u32>,
    program: String,
}

fn records() -> Vec<Record> {
    let Some(list) = Key::open(HKEY_CURRENT_USER, LIST) else { return vec![] };
    let mut out = vec![];
    for i in 0..1000 {
        let (mut name, mut len) = ([0u16; 64], 64);
        let next = unsafe { RegEnumKeyExW(list.0, i, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None) };
        if next.is_err() {
            break;
        }
        let Ok(id) = shell::from_wide(&name).parse() else { continue };
        let Some(key) = Key::open(list.0, PCWSTR(name.as_ptr())) else { continue };
        let guid = key.text(w!("IconGuid")).and_then(|g| GUID::try_from(g.trim_matches(['{', '}'])).ok());
        out.push(Record {
            id,
            guid: guid.filter(|g| *g != GUID::zeroed()),
            number: key.value(w!("UID"), RRF_RT_REG_DWORD).and_then(|v| Some(u32::from_le_bytes(v.try_into().ok()?))),
            program: program(&key.text(w!("ExecutablePath")).unwrap_or_default()).to_lowercase(),
        });
    }
    out
}

/// Some paths start with the ID of a folder Windows knows.
fn program(path: &str) -> String {
    let known = || {
        let end = path.strip_prefix('{')?.find('}')? + 1;
        let id = GUID::try_from(&path[1..end]).ok()?;
        let folder = unsafe {
            let p = SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as _));
            s?
        };
        Some(format!("{folder}{}", &path[end + 1..]))
    };
    known().unwrap_or_else(|| path.to_owned())
}

/// The windows of these programs, those nobody ever sees included.
fn owners(wanted: &[&str]) -> HashMap<String, Vec<HWND>> {
    unsafe extern "system" fn each(h: HWND, all: LPARAM) -> BOOL {
        unsafe { (*(all.0 as *mut Vec<HWND>)).push(h) };
        true.into()
    }
    let mut all: Vec<HWND> = vec![];
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize));
        let mut last = None;
        while let Ok(h) = FindWindowExW(Some(HWND_MESSAGE), last, None, None) {
            all.push(h);
            last = Some(h);
        }
    }
    let mut paths: HashMap<u32, String> = HashMap::new();
    let mut out: HashMap<String, Vec<HWND>> = HashMap::new();
    for h in all {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        let path = paths.entry(pid).or_insert_with(|| wins::program_of(h).unwrap_or_default().to_lowercase());
        if wanted.contains(&path.as_str()) {
            out.entry(path.clone()).or_default().push(h);
        }
    }
    out
}

fn place(r: &Record, owners: &HashMap<String, Vec<HWND>>) -> Option<RECT> {
    let mut id = NOTIFYICONIDENTIFIER { cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32, ..Default::default() };
    if let Some(guid) = r.guid {
        id.guidItem = guid;
        return unsafe { Shell_NotifyIconGetRect(&id) }.ok();
    }
    id.uID = r.number?;
    owners.get(&r.program)?.iter().find_map(|&h| {
        id.hWnd = h;
        unsafe { Shell_NotifyIconGetRect(&id) }.ok()
    })
}

struct Button {
    element: IUIAutomationElement,
    name: String,
    rect: RECT,
}

fn buttons(ui: &IUIAutomation2) -> Result<Vec<Button>> {
    unsafe {
        let icon = ui.CreatePropertyCondition(UIA_AutomationIdPropertyId, &"NotifyItemIcon".into())?;
        for h in flyout::inside_taskbar()? {
            let list = ui.ElementFromHandle(h)?.FindAll(TreeScope_Descendants, &icon)?;
            let found: Vec<Button> = (0..list.Length()?.min(24))
                .filter_map(|i| {
                    let element = list.GetElement(i).ok()?;
                    let name = element.CurrentName().ok()?.to_string();
                    Some(Button { name, rect: element.CurrentBoundingRectangle().ok()?, element })
                })
                .collect();
            if !found.is_empty() {
                return Ok(found);
            }
        }
        Ok(vec![])
    }
}

fn press(b: &Button, menu: bool) -> Result<()> {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        if menu {
            b.element.cast::<IUIAutomationElement3>()?.ShowContextMenu()
        } else {
            b.element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?.Invoke()
        }
    }
}

fn holds(b: &RECT, r: &RECT) -> bool {
    let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    r.right > r.left && x >= b.left && x < b.right && y >= b.top && y < b.bottom && r.right - r.left <= b.right - b.left + 8
}

/// `tell` is called from another thread, and only when something is different.
pub fn watch(tell: impl Fn(Vec<Icon>) + Send + 'static) -> Tray {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let ui: Result<IUIAutomation2> = unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER) };
        let Ok(ui) = ui else { return };
        unsafe {
            let _ = (ui.SetConnectionTimeout(800), ui.SetTransactionTimeout(800), ui.SetAutoSetFocus(false));
        }
        let mut live: Vec<(u64, Button)> = vec![];
        let mut last: Vec<(String, RECT)> = vec![];
        let mut looks = 0u32;
        loop {
            // Nothing tells when an icon comes or goes, except by ways that have
            // crashed others. A look now and then is cheap.
            let wait = Duration::from_secs(if looks < 5 { 3 } else { 20 });
            looks += 1;
            if let Ok(now) = buttons(&ui) {
                let sum: Vec<_> = now.iter().map(|b| (b.name.clone(), b.rect)).collect();
                if sum != last {
                    last = sum;
                    let icons;
                    (live, icons) = pair(now);
                    tell(icons);
                }
            }
            match rx.recv_timeout(wait) {
                Ok(Event::Press(id, menu)) => {
                    if let Some((_, b)) = live.iter().find(|l| l.0 == id) {
                        if press(b, menu).is_err() {
                            last.clear();
                        }
                    }
                }
                Ok(Event::Look) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return,
            }
        }
    });
    Tray(tx)
}

/// Finds the picture for each button. Better none than somebody else's.
fn pair(buttons: Vec<Button>) -> (Vec<(u64, Button)>, Vec<Icon>) {
    if buttons.is_empty() {
        return (vec![], vec![]);
    }
    let records = records();
    let programs: Vec<&str> = records.iter().filter(|r| r.guid.is_none()).map(|r| r.program.as_str()).collect();
    let owners = owners(&programs);
    let places: Vec<(u64, RECT)> = records.iter().filter_map(|r| Some((r.id, place(r, &owners)?))).collect();
    let (mut live, mut icons) = (vec![], vec![]);
    for b in buttons {
        let mut fits = places.iter().filter(|p| holds(&b.rect, &p.1));
        let (Some(&(id, _)), None) = (fits.next(), fits.next()) else { continue };
        let picture = Key::open(HKEY_CURRENT_USER, LIST)
            .and_then(|k| Key::open(k.0, PCWSTR(wins::wide(&id.to_string()).as_ptr())))
            .and_then(|k| k.value(w!("IconSnapshot"), RRF_RT_REG_BINARY))
            .and_then(|png| shell::picture_from(&png));
        let Some(image) = picture else { continue };
        icons.push(Icon { id, name: b.name.lines().next().unwrap_or_default().to_owned(), image });
        live.push((id, b));
    }
    (live, icons)
}
