//! What is installed, as the Start menu lists it, and finding an app again after
//! it has moved. Everything here can be slow and belongs on a background thread.

use crate::{
    config::{self, Pin},
    ident::{self, steady},
    note,
    shell::{from_wide, link_target, take_text, APPS},
    wins::wide,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};
use windows::Win32::{
    Storage::{
        EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_Link_Arguments, PKEY_Link_TargetParsingPath},
        FileSystem::GetDriveTypeW,
    },
    System::Environment::ExpandEnvironmentStringsW,
    UI::Shell::*,
};

pub struct App {
    pub id: String,
    pub name: String,
    /// Empty for Store apps.
    exe: String,
    has_args: bool,
}

static LIST: Mutex<Option<(Instant, Arc<Vec<App>>)>> = Mutex::new(None);

/// At most half a minute old. Empty while Windows is still putting it together,
/// which after signing in can take it several seconds.
pub fn installed() -> Arc<Vec<App>> {
    let mut list = LIST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, apps)) = list.as_ref() {
        if at.elapsed() < Duration::from_secs(30) && !apps.is_empty() {
            return apps.clone();
        }
    }
    let apps = Arc::new(read());
    *list = Some((Instant::now(), apps.clone()));
    apps
}

fn read() -> Vec<App> {
    let mut apps = vec![];
    unsafe {
        let Ok(folder) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) else {
            return apps;
        };
        let Ok(items) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return apps };
        loop {
            let mut one = [None];
            if items.Next(&mut one, None).is_err() {
                break;
            }
            let Some(item) = one[0].take() else { break };
            let Ok(item) = windows::core::Interface::cast::<IShellItem2>(&item) else { continue };
            let text = |key| item.GetString(key).ok().and_then(take_text);
            let Some(id) = text(&PKEY_AppUserModel_ID) else { continue };
            let Some(name) = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok().and_then(take_text) else { continue };
            let exe = text(&PKEY_Link_TargetParsingPath).map(|t| steady(&t)).unwrap_or_default();
            apps.push(App { id, name, exe, has_args: text(&PKEY_Link_Arguments).is_some() });
        }
    }
    apps
}

pub fn by_id(id: &str) -> Option<String> {
    installed().iter().find(|a| a.id.eq_ignore_ascii_case(id)).map(|a| format!("{APPS}{}", a.id))
}

/// The Start menu's entry for a program. One that passes it arguments may well
/// be for something else, such as uninstalling it.
pub fn by_program(exe: &str) -> Option<(String, String)> {
    let exe = steady(exe);
    if exe.is_empty() {
        return None;
    }
    let list = installed();
    let found = list.iter().find(|a| a.exe == exe && !a.has_args)?;
    Some((format!("{APPS}{}", found.id), found.name.clone()))
}

/// A path that is certainly gone. Things on sticks and servers may come back.
fn missing(path: &str) -> bool {
    const FIXED: u32 = 3;
    let root = path.get(..3).filter(|r| r.ends_with(":\\"));
    root.is_some_and(|r| unsafe { GetDriveTypeW(&wide(r)) } == FIXED) && !Path::new(path).exists()
}

pub fn is_file(path: &str) -> bool {
    Path::new(path).is_file()
}

pub fn expand(text: &str) -> String {
    let mut buf = [0u16; 2048];
    unsafe { ExpandEnvironmentStringsW(&wide(text), Some(&mut buf)) };
    from_wide(&buf)
}

/// Where a program went that lived in a folder named after its version:
/// `…\app-1.0\Discord.exe` → `…\app-1.1\Discord.exe`.
fn newest_version(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('\\').collect();
    let at = parts.iter().position(|p| ident::is_version(p))?;
    let (home, rest) = (parts[..at].join("\\"), parts[at + 1..].join("\\"));
    let changed = |p: &PathBuf| p.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
    let found = fs::read_dir(home)
        .ok()?
        .flatten()
        .filter(|d| ident::is_version(&d.file_name().to_string_lossy()))
        .map(|d| d.path().join(&rest))
        .filter(|p| p.is_file())
        .max_by_key(changed)?;
    Some(found.to_string_lossy().into_owned())
}

fn taskbar_folder() -> PathBuf {
    let appdata = std::env::var_os("APPDATA").unwrap_or_default();
    Path::new(&appdata).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar")
}

/// The shortcuts behind the taskbar's pins.
pub fn taskbar_links() -> Vec<PathBuf> {
    let is_link = |p: &PathBuf| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk"));
    let inside = |dir: PathBuf| fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    let mut links: Vec<PathBuf> = inside(taskbar_folder()).filter(is_link).collect();
    // Apps without a Start menu entry get a shortcut made for them, one folder each.
    links.sort();
    if let Some(implicit) = taskbar_folder().parent().map(|p| p.join("ImplicitAppShortcuts")) {
        links.extend(inside(implicit).filter(|p| p.is_dir()).flat_map(inside).filter(is_link));
    }
    links
}

/// Finds what a pin should point at when it no longer leads anywhere. `None` if
/// it is fine, or if nothing better turned up.
pub fn mend(pin: &Pin) -> Option<Pin> {
    let to = |target: String| Some(Pin { target, args: String::new(), ..pin.clone() });
    let lower = pin.target.to_lowercase();
    let found = if let Some(id) = pin.target.strip_prefix(APPS) {
        let list = installed();
        if list.is_empty() || list.iter().any(|a| a.id.eq_ignore_ascii_case(id)) || ident::is_store_id(id) {
            return None;
        }
        list.iter().find(|a| a.name == pin.name).and_then(|a| to(format!("{APPS}{}", a.id)))
    } else if lower.ends_with(".lnk") {
        let file = Path::new(&pin.target).file_name()?;
        let ours = Path::new(&pin.target).starts_with(config::pins());
        let gone = |link: &Path| {
            link_target(link).is_none_or(|(exe, args)| missing(&exe) && ident::squirrel_target(&args).is_none())
        };
        if ours {
            // Installers keep the taskbar's shortcuts up to date, but not our copy.
            let theirs = taskbar_folder().join(file);
            if theirs.is_file() && !gone(&theirs) && link_target(&theirs) != link_target(Path::new(&pin.target)) {
                note!("{} moved, following its shortcut", pin.name);
                let _ = fs::copy(theirs, &pin.target);
            }
        }
        if !gone(Path::new(&pin.target)) {
            return None;
        }
        let exe = link_target(Path::new(&pin.target)).map(|t| t.0).unwrap_or_default();
        let name = |a: &&App| a.name == pin.name;
        newest_version(&exe).and_then(&to).or_else(|| {
            by_program(&exe).map(|p| p.0).or_else(|| installed().iter().find(name).map(|a| format!("{APPS}{}", a.id))).and_then(&to)
        })
    } else if missing(&pin.target) {
        newest_version(&pin.target)
            .map(|target| Pin { target, ..pin.clone() })
            .or_else(|| by_program(&pin.target).and_then(|p| to(p.0)))
    } else {
        None
    };
    match &found {
        Some(f) => note!("{} is gone from {}, now {}", pin.name, pin.target, f.target),
        None if missing(&pin.target) => note!("{} is gone from {}", pin.name, pin.target),
        None => {}
    }
    found
}
