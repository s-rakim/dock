//! Starting things, pressing Windows' own shortcuts, icons and the Recycle Bin.

use crate::{
    apps,
    note,
    config::{self, Pin},
    ident::{self, Ident, Mention},
    pixels::Image,
    wins::{self, text, wide, Win},
};
use std::{
    ffi::c_void,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    mem::size_of,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};
use windows::{
    core::{w, Interface, GUID, HSTRING, PCWSTR},
    Win32::{
        Foundation::*,
        Globalization::GetUserDefaultGeoName,
        Graphics::{Gdi::*, Imaging::*},
        Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_FileDescription},
        System::{Com::*, Registry::*},
        UI::{
            Input::KeyboardAndMouse::*,
            Shell::{PropertiesSystem::IPropertyStore, *},
            WindowsAndMessaging::*,
        },
    },
};

pub const APPS: &str = r"shell:AppsFolder\";
pub const BIN: &str = "shell:RecycleBinFolder";

/// Runs `f` on a thread that is ready for shell calls, which can take a while.
pub fn background(f: impl FnOnce() + Send + 'static) {
    thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        f();
        CoUninitialize();
    });
}

pub fn open(target: &str, args: &str) {
    let (target, args) = (target.to_owned(), args.to_owned());
    background(move || {
        let _ = run(&target, &args, false);
    });
}

/// Starts what is pinned. If it isn't there any more, looks for where it went
/// and tells `moved` before bothering anyone with an error.
pub fn start(pin: &Pin, extra: &str, moved: impl FnOnce(Pin) + Send + 'static) {
    let (pin, extra) = (pin.clone(), extra.to_owned());
    background(move || {
        let args = |p: &Pin| format!("{} {extra}", p.args).trim().to_owned();
        let mended = apps::mend(&pin);
        let now = mended.clone().unwrap_or_else(|| pin.clone());
        if let Some(p) = mended {
            moved(p);
        }
        if run(&now.target, &args(&now), true).is_ok() {
            return;
        }
        // Started by path, a Store app says "not found" or "no access". The
        // Start menu's entry works for those, and for most else.
        let program = link_target(Path::new(&now.target)).map_or(now.target.clone(), |l| l.0);
        match apps::by_program(&program) {
            Some((target, _)) if target != now.target => {
                let _ = run(&target, &extra, false);
            }
            // Let Windows explain what is wrong.
            _ => {
                let _ = run(&now.target, &args(&now), false);
            }
        }
    });
}

fn run(target: &str, args: &str, quietly: bool) -> windows::core::Result<()> {
    // A shortcut knows the folder to start in. A program expects its own.
    let own_folder = target.to_lowercase().ends_with(".exe").then(|| Path::new(target).parent()).flatten();
    let folder = own_folder.filter(|p| p.is_dir()).map(|p| HSTRING::from(p.as_os_str()));
    let (file, params) = (wide(target), wide(args));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | if quietly { SEE_MASK_FLAG_NO_UI } else { 0 },
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        lpDirectory: folder.as_ref().map_or(PCWSTR::null(), |f| PCWSTR(f.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    match unsafe { ShellExecuteExW(&mut info) } {
        Ok(()) => {
            note!("opened {target} {args}");
            Ok(())
        }
        // Said no when Windows asked for permission. That is an answer, not a fault.
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Ok(()),
        Err(e) => {
            note!("could not open {target} {args}: {e}");
            Err(e)
        }
    }
}

pub fn show_in_explorer(path: &str) {
    open("explorer.exe", &format!("/select,\"{path}\""));
}

/// Presses a shortcut, e.g. Win+A.
pub fn press(keys: &[VIRTUAL_KEY]) {
    let event = |vk: VIRTUAL_KEY, up: bool| {
        let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
        if vk == VK_LWIN {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: flags, ..Default::default() } },
        }
    };
    let mut seq: Vec<INPUT> = keys.iter().map(|&k| event(k, false)).collect();
    seq.extend(keys.iter().rev().map(|&k| event(k, true)));
    unsafe { SendInput(&seq, size_of::<INPUT>() as i32) };
}

/// Takes over a string the shell allocated. `None` if there is nothing in it.
pub fn take_text(p: windows::core::PWSTR) -> Option<String> {
    unsafe {
        let s = p.to_string().unwrap_or_default().trim().to_owned();
        CoTaskMemFree(Some(p.0 as _));
        (!s.is_empty()).then_some(s)
    }
}

fn item(path: &str) -> Option<IShellItem2> {
    unsafe { SHCreateItemFromParsingName(&wide(path), None).ok() }
}

/// A name fit for a label.
pub fn display_name(path: &str) -> Option<String> {
    let it = item(path)?;
    unsafe {
        if path.to_lowercase().ends_with(".exe") {
            if let Some(s) = it.GetString(&PKEY_FileDescription).ok().and_then(take_text) {
                return Some(s);
            }
        }
        let name = it.GetDisplayName(SIGDN_NORMALDISPLAY).ok().and_then(take_text)?;
        let cut = [".lnk", ".exe", ".url"].iter().find_map(|e| name.to_lowercase().ends_with(e).then_some(e.len()));
        Some(name[..name.len() - cut.unwrap_or(0)].to_owned())
    }
}

/// The logo of a Store app. Windows 10 has the shell put it on a square in the
/// accent colour, though most apps bring one that is meant to stand alone.
fn store_logo(path: &str) -> Option<Image> {
    let app = path.get(..APPS.len()).is_some_and(|p| p.eq_ignore_ascii_case(APPS));
    if !app || crate::dock::is_windows_11() {
        return None;
    }
    let it = item(path)?;
    let read = |set: u128, pid| unsafe {
        let key = PROPERTYKEY { fmtid: GUID::from_u128(set), pid };
        it.GetString(&key).ok().and_then(take_text)
    };
    // PackageInstallPath and the small logo.
    let folder = read(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3, 15)?;
    let logo = Path::new(&folder).join(read(0x86d40b4d_9069_443c_819a_2a54090dccec, 2)?);
    let names = fs::read_dir(logo.parent()?).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned());
    let names: Vec<String> = names.collect();
    let file = ident::bare_logo(&logo.to_string_lossy(), &names)?;
    picture(&logo.with_file_name(file).to_string_lossy())
}

pub fn icon(path: &str) -> Option<Image> {
    if let Some(logo) = store_logo(path) {
        return Some(logo);
    }
    unsafe {
        let factory: IShellItemImageFactory = item(path)?.cast().ok()?;
        let bmp = factory.GetImage(SIZE { cx: 256, cy: 256 }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()?;
        let img = read_bitmap(bmp);
        let _ = DeleteObject(bmp.into());
        img
    }
}

/// From the contents of a file.
pub fn picture_from(data: &[u8]) -> Option<Image> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = wic.CreateStream().ok()?;
        stream.InitializeFromMemory(data).ok()?;
        let file = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        decode(&wic, &file)
    }
}

/// The picture for an icon: a file, or the one that comes with the dock.
pub fn picture(path: &str) -> Option<Image> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        if path == config::FINDER {
            return picture_from(include_bytes!("../assets/finder.png"));
        }
        let file = wic.CreateDecoderFromFilename(&wide(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        decode(&wic, &file)
    }
}

/// Any picture Windows can decode, scaled down to a size worth keeping around.
fn decode(wic: &IWICImagingFactory, file: &IWICBitmapDecoder) -> Option<Image> {
    unsafe {
        let frame = file.GetFrame(0).ok()?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h).ok()?;
        let k = (512.0 / w.max(h).max(1) as f32).min(1.0);
        let (w, h) = (((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1));
        let convert = wic.CreateFormatConverter().ok()?;
        convert
            .Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)
            .ok()?;
        let scaled = wic.CreateBitmapScaler().ok()?;
        scaled.Initialize(&convert, w, h, WICBitmapInterpolationModeFant).ok()?;
        let mut data = vec![0; (w * h * 4) as usize];
        scaled.CopyPixels(std::ptr::null(), w * 4, &mut data).ok()?;
        Some(Image { width: w, height: h, data })
    }
}

/// The icon a window shows in its own title bar.
pub fn window_icon(h: isize) -> Option<Image> {
    unsafe {
        let h = crate::wins::hwnd(h);
        let mut r = 0usize;
        for kind in [ICON_BIG, ICON_SMALL2] {
            SendMessageTimeoutW(h, WM_GETICON, WPARAM(kind as usize), LPARAM(0), SMTO_ABORTIFHUNG, 200, Some(&mut r));
            if r != 0 {
                break;
            }
        }
        if r == 0 {
            r = GetClassLongPtrW(h, GCLP_HICON);
        }
        (r != 0).then(|| from_hicon(HICON(r as *mut c_void))).flatten()
    }
}

pub fn generic_icon() -> Option<Image> {
    unsafe {
        let mut info = SHSTOCKICONINFO { cbSize: size_of::<SHSTOCKICONINFO>() as u32, ..Default::default() };
        SHGetStockIconInfo(SIID_APPLICATION, SHGSI_ICON | SHGSI_LARGEICON, &mut info).ok()?;
        let img = from_hicon(info.hIcon);
        let _ = DestroyIcon(info.hIcon);
        img
    }
}

unsafe fn from_hicon(icon: HICON) -> Option<Image> {
    let mut info = ICONINFO::default();
    GetIconInfo(icon, &mut info).ok()?;
    let mut img = read_bitmap(info.hbmColor);
    let _ = DeleteObject(info.hbmColor.into());
    let _ = DeleteObject(info.hbmMask.into());
    if let Some(i) = &mut img {
        for p in i.data.chunks_exact_mut(4) {
            for c in 0..3 {
                p[c] = (p[c] as u16 * p[3] as u16 / 255) as u8;
            }
        }
    }
    img
}

unsafe fn read_bitmap(bmp: HBITMAP) -> Option<Image> {
    let mut b = BITMAP::default();
    if GetObjectW(bmp.into(), size_of::<BITMAP>() as i32, Some(&mut b as *mut _ as _)) == 0 {
        return None;
    }
    let (w, h) = (b.bmWidth, b.bmHeight.abs());
    let mut data = vec![0u8; (w * h * 4) as usize];
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let dc = GetDC(None);
    let rows = GetDIBits(dc, bmp, 0, h as u32, Some(data.as_mut_ptr() as _), &mut info, DIB_RGB_COLORS);
    ReleaseDC(None, dc);
    if rows == 0 {
        return None;
    }
    if data.chunks_exact(4).all(|p| p[3] == 0) {
        data.chunks_exact_mut(4).for_each(|p| p[3] = 255);
    }
    Some(Image { width: w as u32, height: h as u32, data })
}

/// One row of what is on screen right now.
pub fn screen_row(x: i32, y: i32, width: i32) -> Option<Image> {
    unsafe {
        let screen = GetDC(None);
        let (dc, bmp) = (CreateCompatibleDC(Some(screen)), CreateCompatibleBitmap(screen, width, 1));
        let old = SelectObject(dc, bmp.into());
        let copied = BitBlt(dc, 0, 0, width, 1, Some(screen), x, y, SRCCOPY);
        SelectObject(dc, old);
        let row = copied.is_ok().then(|| read_bitmap(bmp)).flatten();
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        row
    }
}

/// The few countries that measure warmth their own way.
pub fn uses_fahrenheit() -> bool {
    let mut buf = [0u16; 16];
    unsafe { GetUserDefaultGeoName(&mut buf) };
    ["US", "BS", "BZ", "KY", "LR", "PW", "FM", "MH"].contains(&from_wide(&buf).as_str())
}

pub fn bin_is_empty() -> bool {
    let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    unsafe { SHQueryRecycleBinW(None, &mut info).is_err() || info.i64NumItems == 0 }
}

/// Has the shell send `msg` whenever something enters or leaves the bin. Asking
/// it over and over instead would keep every hard drive in the machine awake.
pub fn watch_bin(host: HWND, msg: u32) {
    unsafe {
        let Ok(list) = SHGetKnownFolderIDList(&FOLDERID_RecycleBinFolder, 0, None) else { return };
        let entry = SHChangeNotifyEntry { pidl: list, fRecursive: true.into() };
        let how = SHCNRF_ShellLevel | SHCNRF_InterruptLevel | SHCNRF_RecursiveInterrupt;
        SHChangeNotifyRegister(host, how, SHCNE_ALLEVENTS.0 as i32, msg, 1, &entry);
        CoTaskMemFree(Some(list as _));
    }
}

pub fn empty_bin() {
    background(|| unsafe {
        let _ = SHEmptyRecycleBinW(None, None, 0);
    });
}

pub fn recycle(paths: Vec<String>) {
    background(move || unsafe {
        let from: Vec<u16> = paths.iter().flat_map(|p| p.encode_utf16().chain([0])).chain([0]).collect();
        let mut op = SHFILEOPSTRUCTW {
            wFunc: FO_DELETE,
            pFrom: PCWSTR(from.as_ptr()),
            fFlags: (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_WANTNUKEWARNING.0) as u16,
            ..Default::default()
        };
        SHFileOperationW(&mut op);
    });
}

// ---- Pins ----------------------------------------------------------------

/// What windows started from this pin will look like.
pub fn identify(pin: &Pin) -> Ident {
    if let Some(app) = pin.target.strip_prefix(APPS) {
        return Ident::new(Some(app.into()), None);
    }
    if !pin.target.to_lowercase().ends_with(".lnk") {
        return Ident::new(None, Some(pin.target.clone()));
    }
    let Ok((mut exe, args, id)) = read_link(Path::new(&pin.target)) else { return Ident::default() };
    // Explorer is also used to open folders and Store apps. Those aren't it.
    if ident::file_name(&exe).eq_ignore_ascii_case("explorer.exe") && !args.is_empty() {
        let app = args.to_lowercase().find(&APPS.to_lowercase()).map(|i| args[i + APPS.len()..].trim_matches('"'));
        return Ident::new(app.map(str::to_owned), None);
    }
    if let Some(name) = ident::squirrel_target(&args) {
        exe = newest_squirrel(&exe, name).unwrap_or(exe);
    }
    Ident::new(id, Some(exe))
}

/// What an app is filed under in the settings.
pub fn key_of(pin: &Pin) -> String {
    identify(pin).key().map_or_else(|| pin.target.to_lowercase(), str::to_owned)
}

/// `…\Discord\Update.exe` + `Discord.exe` → `…\Discord\app-1.0.9\Discord.exe`
fn newest_squirrel(updater: &str, name: &str) -> Option<String> {
    let mut found: Vec<_> = fs::read_dir(Path::new(updater).parent()?)
        .ok()?
        .flatten()
        .map(|e| e.path().join(name))
        .filter(|p| p.is_file())
        .collect();
    found.sort_by_key(|p| p.metadata().and_then(|m| m.modified()).ok());
    Some(found.pop()?.to_string_lossy().into_owned())
}

pub fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// What to call a running app, how to start it again, and its icon.
pub fn describe(win: &Win) -> (Option<Pin>, Option<Image>) {
    let pin = |name: Option<String>, target: String, args: String| {
        let name = name.or_else(|| display_name(&target)).unwrap_or_else(|| win.title.clone());
        Pin { name, target, args }
    };
    // Best is the app's own entry in the Start menu: it has the right name and
    // icon, and goes on working when the app updates itself. A Store app is
    // taken at its word, as that list may not be complete yet.
    let listed = || {
        let id = win.aumid.as_ref()?;
        let target = apps::by_id(id).or_else(|| ident::is_store_id(id).then(|| format!("{APPS}{id}")))?;
        Some(pin(None, target, String::new()))
    };
    let told = || {
        let (cmd, name) = wins::relaunch(win.hwnd)?;
        let (target, args) = ident::split_command(&apps::expand(&cmd), apps::is_file)?;
        Some(pin(name.filter(|n| !n.is_empty()), target, args))
    };
    let program = || {
        let exe = win.exe.clone()?;
        let entry = (!win.ident.is_runtime()).then(|| apps::by_program(&exe)).flatten();
        Some(entry.map_or_else(|| pin(None, exe, String::new()), |(target, name)| pin(Some(name), target, String::new())))
    };
    let launch = listed().or_else(told).or_else(program);

    let own = win.ident.is_runtime() || launch.as_ref().is_some_and(|l| !l.args.is_empty());
    let from_target = || launch.as_ref().and_then(|l| icon(&l.target));
    let from_window = || window_icon(win.hwnd);
    let image = if own { from_window().or_else(from_target) } else { from_target().or_else(from_window) };
    (launch, image.or_else(generic_icon))
}

/// A pin's icon, from last time if there is one, then as it is now. Right after
/// signing in Windows doesn't know its own apps yet, so this doesn't give up at
/// the first try. `show` is only called when there is something new to show.
pub fn watch_icon(pin: &Pin, mut show: impl FnMut(Image)) {
    let kept = config::cache().join("Icons").join(format!("{:016x}", {
        let mut h = DefaultHasher::new();
        pin.target.to_lowercase().hash(&mut h);
        h.finish()
    }));
    let mut shown = fs::read(&kept).ok().and_then(|d| {
        let side = |at: usize| Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?));
        let (width, height, data) = (side(0)?, side(4)?, d.get(8..)?.to_vec());
        (data.len() as u64 == width as u64 * height as u64 * 4).then_some(Image { width, height, data })
    });
    if let Some(i) = &shown {
        show(i.clone());
    }
    for wait in [0, 1, 2, 4, 8, 15, 30] {
        thread::sleep(Duration::from_secs(wait));
        if let Some(now) = icon(&pin.target) {
            if shown.as_ref() != Some(&now) {
                let head = [now.width.to_le_bytes(), now.height.to_le_bytes()].concat();
                let _ = fs::create_dir_all(kept.parent().unwrap_or(&kept));
                let _ = fs::write(&kept, [head, now.data.clone()].concat());
                show(now);
            }
            return;
        }
        if shown.is_none() {
            shown = generic_icon();
            if let Some(i) = &shown {
                show(i.clone());
            }
        }
    }
    note!("no icon for {} at {}", pin.name, pin.target);
}

/// What the taskbar has pinned that isn't in `seen`: the pins, and what to
/// remember them by. Only what could be read counts as seen.
pub fn taskbar_pins(seen: &[String]) -> Vec<(String, Pin)> {
    let links = apps::taskbar_links();
    let names: Vec<String> =
        links.iter().map(|l| l.file_name().unwrap_or_default().to_string_lossy().into_owned()).collect();
    let mut order = ident::mentions(&favorites(), &names);
    // Those the list doesn't mention still go on, at the end. Leftovers in the
    // folder for made-up shortcuts don't: Windows never cleans it out.
    let (made_up, unlisted) = ("implicitappshortcuts", 0..links.len());
    let rest = unlisted.filter(|&i| !links[i].to_string_lossy().to_lowercase().contains(made_up)).map(Mention::Link);
    for m in rest {
        if !order.contains(&m) {
            order.push(m);
        }
    }
    let known = |key: &str| seen.iter().any(|s| s.eq_ignore_ascii_case(key));
    let read = |m: Mention| match m {
        Mention::Link(i) => {
            let key = names[i].to_lowercase();
            (!known(&key)).then(|| Some((key, adopt(&links[i].to_string_lossy())?))).flatten()
        }
        Mention::App(id) => (!known(&id)).then(|| {
            let target = format!("{APPS}{id}");
            Some((id, Pin { name: display_name(&target)?, target, args: String::new() }))
        })?,
    };
    order.into_iter().filter_map(read).collect()
}

/// The same, without those that are on the dock already in some other form.
pub fn new_taskbar_pins(seen: &[String], have: &[Pin]) -> (Vec<Pin>, Vec<String>) {
    let mut ids: Vec<(String, Ident)> = have.iter().map(|p| (p.target.to_lowercase(), identify(p))).collect();
    let (mut pins, mut keys) = (vec![], vec![]);
    for (key, pin) in taskbar_pins(seen) {
        keys.push(key);
        let (target, id) = (pin.target.to_lowercase(), identify(&pin));
        // Up to 1.1.0 pins weren't remembered, so go by what they lead to.
        let same = |(t, i): &(String, Ident)| *t == target || (id.aumid.is_some() && i.aumid == id.aumid);
        if !ids.iter().any(same) {
            ids.push((target, id));
            pins.push(pin);
        }
    }
    (pins, keys)
}

/// For the report.
pub fn taskbar_report() -> String {
    let links: Vec<String> = apps::taskbar_links().iter().map(|l| l.to_string_lossy().into_owned()).collect();
    let list = favorites();
    format!("shortcuts: {}\r\nlist, {} bytes: {:?}", links.join(" | "), list.len(), ident::mentions(&list, &[]))
}

/// Sends `msg` whenever something is pinned to the taskbar or taken off it.
pub fn watch_taskbar_pins(host: HWND, msg: u32) {
    let host = host.0 as isize;
    thread::spawn(move || unsafe {
        let mut key = HKEY::default();
        let path = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Taskband");
        if RegOpenKeyExW(HKEY_CURRENT_USER, path, None, KEY_NOTIFY, &mut key).is_err() {
            return;
        }
        while RegNotifyChangeKeyValue(key, false, REG_NOTIFY_CHANGE_LAST_SET, None, false).is_ok() {
            let _ = PostMessageW(Some(wins::hwnd(host)), msg, WPARAM(0), LPARAM(0));
        }
    });
}

/// Explorer deletes its shortcut when an app is unpinned, so keep our own copy.
pub fn adopt(path: &str) -> Option<Pin> {
    let file = Path::new(path);
    let name = display_name(path).or_else(|| Some(file.file_stem()?.to_string_lossy().into_owned()))?;
    let pin = |target: String| Some(Pin { name: name.clone(), target, args: String::new() });
    if !path.to_lowercase().ends_with(".lnk") || file.starts_with(config::pins()) {
        return pin(path.into());
    }
    let stem = file.file_stem()?.to_string_lossy().into_owned();
    // Two shortcuts can share a name and still lead to different things.
    // The same one, perhaps from before an update, is to be replaced.
    let leads = |p: &Path| link_target(p).map(|(exe, args)| (ident::steady(&exe), args));
    let free = |p: &PathBuf| !p.exists() || leads(p) == leads(file);
    let copy = (1..100)
        .map(|n| config::pins().join(if n == 1 { format!("{stem}.lnk") } else { format!("{stem} ({n}).lnk") }))
        .find(free)?;
    let copied = fs::create_dir_all(config::pins()).and_then(|_| fs::copy(file, &copy));
    pin(if copied.is_ok() { copy.to_string_lossy().into_owned() } else { path.into() })
}

/// The program a shortcut opens, and with what. The program is empty for those
/// that lead to a Store app or a place in the shell. `None` if it can't be read.
pub fn link_target(link: &Path) -> Option<(String, String)> {
    if !link.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
        return None;
    }
    let (exe, args, _) = read_link(link).ok()?;
    Some((exe, args))
}

fn read_link(path: &Path) -> windows::core::Result<(String, String, Option<String>)> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?.Load(&HSTRING::from(path.as_os_str()), STGM_READ)?;
        let (mut exe, mut args) = ([0u16; 1024], [0u16; 1024]);
        let _ = link.GetPath(&mut exe, std::ptr::null_mut(), 0);
        let _ = link.GetArguments(&mut args);
        let id = link.cast::<IPropertyStore>()?.GetValue(&PKEY_AppUserModel_ID).ok().as_ref().and_then(text);
        Ok((from_wide(&exe), from_wide(&args), id))
    }
}

/// The value the taskbar keeps its list of pins in.
fn favorites() -> Vec<u8> {
    let mut size = 0u32;
    let mut data = vec![];
    unsafe {
        let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Taskband");
        let get = |ptr: Option<*mut c_void>, size: &mut u32| {
            RegGetValueW(HKEY_CURRENT_USER, key, w!("Favorites"), RRF_RT_REG_BINARY, None, ptr, Some(size))
        };
        if get(None, &mut size).is_err() {
            return data;
        }
        data.resize(size as usize, 0u8);
        if get(Some(data.as_mut_ptr() as _), &mut size).is_err() {
            return vec![];
        }
        data.truncate(size as usize);
    }
    data
}

/// For a taskbar with nothing on it.
pub fn starter_pins() -> Vec<Pin> {
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    [
        format!(r"{}\explorer.exe", env("WINDIR")),
        format!(r"{}\Microsoft\Edge\Application\msedge.exe", env("ProgramFiles(x86)")),
        format!("{APPS}Microsoft.WindowsStore_8wekyb3d8bbwe!App"),
        format!("{APPS}windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel"),
    ]
    .into_iter()
    .filter_map(|target| {
        let name = if target.ends_with("explorer.exe") { "File Explorer".into() } else { display_name(&target)? };
        Some(Pin { name, target, args: String::new() })
    })
    .collect()
}

pub fn lock() {
    unsafe {
        let _ = windows::Win32::System::Shutdown::LockWorkStation();
    }
}

pub fn sleep() {
    // Off this thread: it only returns once the computer is awake again.
    thread::spawn(|| unsafe {
        let _ = windows::Win32::System::Power::SetSuspendState(false, false, false);
    });
}

/// Asks first. Apps with unsaved work still get their say after that.
pub fn end_session(question: &str, how: &'static str) {
    let question = wide(question);
    thread::spawn(move || unsafe {
        let style = MB_OKCANCEL | MB_ICONQUESTION | MB_SETFOREGROUND | MB_TOPMOST | MB_DEFBUTTON1;
        if MessageBoxW(None, &question, w!("Dock"), style) == IDOK {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("shutdown.exe")
                .args(how.split(' '))
                .creation_flags(0x0800_0000)
                .spawn();
        }
    });
}
